//! Page cropping hides a margin via CropBox. It intentionally retains all
//! page contents and is never a redaction operation. Coordinates in a
//! request are expressed on the rotated page the user is looking at.
use super::*;
use crate::native::Note;
use lopdf::dictionary;
use std::collections::{BTreeMap, HashSet};

#[cfg(test)]
mod tests;

pub(super) const KEY: &[u8] = b"QBPageTrim";

pub(super) fn marked(bytes: &[u8]) -> bool {
    memchr::memmem::find(bytes, b"/QBPageTrim").is_some()
}

#[derive(Clone, Copy, Debug)]
pub enum PageTrim {
    /// Left, top, right, bottom, in points from the current visible edges.
    Margins([f32; 4]),
    Restore,
}

pub struct PageTrimInput {
    base: FormInput,
    notes: Vec<Vec<Note>>,
}

pub struct PageTrimPreview {
    pub points: [f32; 2],
    pub pixels: [usize; 2],
    pub rgba: Vec<u8>,
    pub restorable: bool,
}

struct Change {
    before: Space,
    after: Space,
    notes: Vec<Note>,
}

pub struct PageTrimRevision {
    revision: PdfRevision,
    changes: BTreeMap<usize, Change>,
}

impl Pdf {
    pub fn page_trim_input(&self) -> Result<PageTrimInput> {
        Ok(PageTrimInput {
            base: self.form_input()?,
            notes: self.pages.iter().map(|p| p.notes.clone()).collect(),
        })
    }
}

fn close<const N: usize>(a: [f32; N], b: [f32; N]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02)
}

fn contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && inner[2] <= outer[2] && inner[3] <= outer[3]
}

/// A foreign or stale entry must never be overwritten, nor be used to
/// unmask an area which was already outside the original effective box.
fn recorded(doc: &Document, page: ObjectId, space: Space) -> Result<Option<[f32; 4]>> {
    let Ok(obj) = doc.get_dictionary(page)?.get(KEY) else {
        return Ok(None);
    };
    let d = obj.as_dict().context("页面裁边记录无法识别")?;
    ensure!(
        d.len() == 3 && d.get(b"V")?.as_i64()? == 1,
        "页面裁边记录版本不支持"
    );
    let original = page::box_of(doc, d.get(b"Original")?)?;
    let current = page::box_of(doc, d.get(b"Visible")?)?;
    let media = assembly::inherited(doc, page, b"MediaBox")?.context("PDF 缺少原始纸张")?;
    ensure!(
        close(current, space.crop)
            && contains(page::box_of(doc, &media)?, original)
            && contains(original, current),
        "原始页面范围已变化，无法安全恢复"
    );
    Ok(Some(original))
}

pub(super) fn layer_bounds(doc: &Document, page: ObjectId, space: Space) -> [f32; 4] {
    recorded(doc, page, space)
        .ok()
        .flatten()
        .unwrap_or(space.crop)
}

impl PageTrim {
    pub fn size(self, [w, h]: [f32; 2]) -> Result<[f32; 2]> {
        let Self::Margins([l, t, r, b]) = self else {
            return Ok([w, h]);
        };
        ensure!(
            [l, t, r, b].iter().all(|n| n.is_finite() && *n >= 0.),
            "裁边距离必须为非负数"
        );
        let size = [w - l - r, h - t - b];
        ensure!(
            size.iter().all(|&n| n >= 1.),
            "裁边距离过大，请保留有效页面"
        );
        Ok(size)
    }

    fn change(
        self,
        doc: &mut Document,
        id: ObjectId,
        turns: i32,
    ) -> Result<Option<(Space, Space)>> {
        let page = doc.get_dictionary(id)?;
        if let Ok(unit) = page.get(b"UserUnit") {
            ensure!(
                doc.dereference(unit)?.1.as_float()? == 1.,
                "此页使用特殊长度单位，暂不支持裁边"
            );
        }
        let before = Space::read(doc, id, turns)?;
        let original = recorded(doc, id, before)?;
        let d = doc.get_dictionary_mut(id)?;
        let crop = match self {
            Self::Restore => {
                let Some(original) = original else {
                    return Ok(None);
                };
                d.remove(KEY);
                original
            }
            Self::Margins([left, top, right, bottom]) => {
                let [w, h] = before.size();
                self.size([w, h])?;
                let [a, b] = before.to_pdf([left, top]);
                let [c, e] = before.to_pdf([w - right, h - bottom]);
                let crop = [a.min(c), b.min(e), a.max(c), b.max(e)];
                if close(crop, before.crop) {
                    return Ok(None);
                }
                ensure!(contains(before.crop, crop), "裁边区域超出原页面");
                d.set(
                    KEY.to_vec(),
                    dictionary! {
                        "V" => 1,
                        "Original" => objects::nums(original.unwrap_or(before.crop)),
                        "Visible" => objects::nums(crop),
                    },
                );
                crop
            }
        };
        d.set("CropBox", objects::nums(crop));
        Ok(Some((before, Space { crop, ..before })))
    }
}

impl PageTrimInput {
    fn ids(&self, doc: &Document) -> Result<Vec<ObjectId>> {
        forms::validate_passive(doc)?;
        let ids: Vec<_> = doc.page_iter().take(self.base.pages.len() + 1).collect();
        ensure!(
            ids.len() == self.base.pages.len()
                && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
            "PDF 页序无效，已保留原稿"
        );
        Ok(ids)
    }

    /// Pending notes are normalized to the current page. Materialize their
    /// native annotations before moving any edges so their appearance and
    /// PDF-space anchor survive even if the note is outside the new box.
    fn document(&self, pages: &[usize]) -> Result<Document> {
        let bytes = self.base.bytes.as_ref();
        if pages.iter().all(|&i| self.notes[i].is_empty()) {
            return page::open(bytes);
        }
        let mut pdf = Pdf::read(bytes)?;
        ensure!(pdf.pages.len() == self.base.pages.len(), "PDF 页数发生变化");
        for &i in pages {
            let (ordinal, turns) = self.base.pages[i];
            let p = &mut pdf.pages[ordinal];
            p.notes = self.notes[i].clone();
            for n in &mut p.notes {
                for _ in 0..turns.rem_euclid(4) {
                    (n.x, n.y) = (n.y, 1. - n.x);
                }
            }
        }
        let rendered = pdf.bytes()?;
        let result = if pdf.has_form_hint()
            || pdf.pages.iter().any(|p| p.notes.iter().any(|n| n.inline))
            || marked(bytes)
        {
            rendered
        } else {
            forms::merge_notes(&pdf, rendered)?
        };
        page::open(&result)
    }

    pub fn preview(&self, index: usize, restore: bool, width: usize) -> Result<PageTrimPreview> {
        let &(ordinal, turns) = self.base.pages.get(index).context("页码无效")?;
        let doc = page::open(&self.base.bytes)?;
        let id = self.ids(&doc)?[ordinal];
        let before = Space::read(&doc, id, turns)?;
        let restorable = recorded(&doc, id, before)?.is_some();
        let mut pdf = if restore && restorable {
            drop(doc);
            let mut updated = self.document(&[index])?;
            let id = self.ids(&updated)?[ordinal];
            PageTrim::Restore.change(&mut updated, id, turns)?;
            transaction::reopen(page::write(updated)?)?
        } else {
            drop(doc);
            let mut pdf = Pdf::read(&self.base.bytes)?;
            pdf.pages.get_mut(ordinal).context("页码无效")?.notes = self.notes[index].clone();
            pdf
        };
        let p = pdf.pages.get_mut(ordinal).context("页码无效")?;
        p.turns = turns;
        let points = p.size();
        let (pixels, rgba) = p.render(width.clamp(128, 1200))?;
        Ok(PageTrimPreview {
            points,
            pixels,
            rgba,
            restorable,
        })
    }

    pub fn prepare(&self, pages: &[usize], trim: PageTrim) -> Result<PageTrimRevision> {
        ensure!(
            (1..=crate::printing::MAX_OUTPUT_PAGES).contains(&pages.len())
                && pages.windows(2).all(|p| p[0] < p[1])
                && pages.last().is_some_and(|&i| i < self.base.pages.len()),
            "页码不合法或范围过大"
        );
        let mut doc = page::open(&self.base.bytes)?;
        let ids = self.ids(&doc)?;
        let mut changes = BTreeMap::new();
        for &i in pages {
            let (ordinal, turns) = self.base.pages[i];
            if let Some((before, after)) = trim
                .change(&mut doc, ids[ordinal], turns)
                .with_context(|| format!("第 {} 页", i + 1))?
            {
                changes.insert(
                    i,
                    Change {
                        before,
                        after,
                        notes: self.notes[i].clone(),
                    },
                );
            }
        }
        if changes.is_empty() {
            match trim {
                PageTrim::Margins(_) => bail!("请设置要裁去的边距"),
                PageTrim::Restore => bail!("所选页没有轻办裁边记录"),
            }
        }
        if changes.values().any(|c| !c.notes.is_empty()) {
            drop(doc);
            doc = self.document(&changes.keys().copied().collect::<Vec<_>>())?;
            ensure!(self.ids(&doc)? == ids, "写入批注后页序发生变化");
            for &i in changes.keys() {
                let (ordinal, turns) = self.base.pages[i];
                trim.change(&mut doc, ids[ordinal], turns)?;
            }
        }
        let updated = page::write(doc)?;
        let verify = page::open(&updated)?;
        ensure!(self.ids(&verify)? == ids, "保存后页序发生变化");
        for (&i, c) in &changes {
            let (ordinal, turns) = self.base.pages[i];
            let id = ids[ordinal];
            let got = Space::read(&verify, id, turns)?;
            ensure!(
                close(got.crop, c.after.crop)
                    && got.rotation == c.after.rotation
                    && recorded(&verify, id, got)?.is_some()
                        == matches!(trim, PageTrim::Margins(_)),
                "第 {} 页裁边结果校验失败，已保留原稿",
                i + 1
            );
        }
        Ok(PageTrimRevision {
            revision: PdfRevision {
                original: self.base.bytes.clone(),
                updated,
                pages: self.base.pages.clone(),
            },
            changes,
        })
    }
}

impl PageTrimRevision {
    pub fn apply(self, d: &mut Pdf) -> Result<usize> {
        let changes = self.changes;
        self.revision.apply_checked(d, |i, old, page| {
            if let Some(change) = changes.get(&i) {
                ensure!(
                    close(change.before.size(), old.size())
                        && close(change.after.size(), page.size()),
                    "第 {} 页实际尺寸与预览不一致，已保留原稿",
                    i + 1
                );
                ensure!(
                    old.notes.len() == change.notes.len()
                        && old.notes.iter().zip(&change.notes).all(|(a, b)| {
                            a.text == b.text
                                && a.inline == b.inline
                                && a.size == b.size
                                && a.x == b.x
                                && a.y == b.y
                        }),
                    "批注已变化，请重新裁边"
                );
                page.notes.clear();
            } else {
                ensure!(page.size() == old.size(), "其他页面尺寸变化，已保留原稿");
            }
            Ok(())
        })?;
        Ok(changes.len())
    }
}
