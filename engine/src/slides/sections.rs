//! Native PowerPoint sections describe contiguous groups in the physical
//! slide list. They are independent of custom playback order and hidden pages.
use super::*;
use std::collections::{BTreeSet, hash_map::RandomState};
use std::hash::BuildHasher;

#[cfg(test)]
mod tests;
mod xml;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub id: String,
    pub name: String,
    pub pages: Range<usize>,
}

#[derive(Clone, Default)]
pub(super) struct Sections {
    items: Vec<Section>,
    locked: bool,
    edited: bool,
}

impl Sections {
    fn make(&self, name: String, pages: Range<usize>) -> Section {
        // Each section ID must be unique in the presentation, including
        // against IDs in imported documents created by other applications.
        let random = RandomState::new();
        loop {
            let a = random.hash_one(links::identity());
            let b = random.hash_one(links::identity());
            let id = format!(
                "{{{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}}}",
                a >> 32,
                (a >> 16) & 0xffff,
                a & 0xfff,
                ((b >> 48) & 0x3fff) | 0x8000,
                b & 0xffff_ffff_ffff
            );
            if !self.items.iter().any(|s| s.id.eq_ignore_ascii_case(&id)) {
                return Section { id, name, pages };
            }
        }
    }

    pub(super) fn inserted(&mut self, index: usize, len: usize) {
        self.items[index].pages.end += len;
        for s in &mut self.items[index + 1..] {
            s.pages.start += len;
            s.pages.end += len;
        }
        self.edited = true;
    }

    fn removed(&mut self, selected: &BTreeSet<usize>) {
        let mut removed = 0;
        for s in &mut self.items {
            let hits = selected.range(s.pages.clone()).count();
            s.pages.start -= removed;
            removed += hits;
            s.pages.end -= removed;
        }
        // Empty sections are valid. Do not discard names or orphan section
        // links just because the last slide was moved out of a group.
        self.edited = true;
    }
}

fn name(text: &str) -> Result<String> {
    let text = text.trim();
    ensure!(
        !text.is_empty()
            && text.encode_utf16().count() <= 255
            && !text
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}')),
        "请填写 1 至 255 个字符的节名称"
    );
    Ok(text.to_string())
}

impl Deck {
    pub fn sections(&self) -> &[Section] {
        &self.sections.items
    }

    pub fn section_at(&self, page: usize) -> Option<usize> {
        let i = self.sections().partition_point(|s| s.pages.end <= page);
        (i < self.sections().len()).then_some(i)
    }

    /// Validate all structure changes before touching the original slide list.
    pub fn check_sections(&self) -> Result<()> {
        ensure!(
            !self.sections.locked
                && self
                    .sections()
                    .last()
                    .is_none_or(|s| s.pages.end == self.slides.len()),
            "此文稿含特殊分节信息，暂不能更改节或页序。原内容已保留"
        );
        Ok(())
    }

    pub fn add_section(&mut self, page: usize, text: &str) -> Result<usize> {
        self.check_sections()?;
        let text = name(text)?;
        ensure!(page < self.slides.len(), "请选择分节起始页");
        let at = self.section_at(page);
        let sections = Arc::make_mut(&mut self.sections);
        ensure!(sections.items.len() < 10_000, "节数量已达上限");
        let end = if let Some(i) = at {
            let range = &mut sections.items[i].pages;
            ensure!(page > range.start, "此页已经是节首页，可直接重命名节");
            std::mem::replace(&mut range.end, page)
        } else {
            if page > 0 {
                sections.items.push(sections.make("默认节".into(), 0..page));
            }
            self.slides.len()
        };
        let i = at.map_or(sections.items.len(), |i| i + 1);
        let new = sections.make(text, page..end);
        sections.items.insert(i, new);
        sections.edited = true;
        Ok(i)
    }

    pub fn rename_section(&mut self, index: usize, text: &str) -> Result<bool> {
        self.check_sections()?;
        let text = name(text)?;
        if self.sections().get(index).context("节已移除")?.name == text {
            return Ok(false);
        }
        let sections = Arc::make_mut(&mut self.sections);
        sections.items[index].name = text;
        sections.edited = true;
        Ok(true)
    }

    /// Remove a heading only. All slides stay in this file at their original
    /// positions, as do their notes, hyperlinks, builds and custom shows.
    pub fn remove_section(&mut self, index: usize) -> Result<()> {
        self.check_sections()?;
        let heading = self.sections().get(index).context("节已移除")?;
        self.check_section_references(&heading.id)?;
        let sections = Arc::make_mut(&mut self.sections);
        let old = sections.items.remove(index);
        if index > 0 {
            sections.items[index - 1].pages.end = old.pages.end;
        } else if let Some(first) = sections.items.first_mut() {
            first.pages.start = 0;
        }
        sections.edited = true;
        Ok(())
    }

    pub fn move_section(&mut self, index: usize, down: bool) -> Result<Range<usize>> {
        self.check_sections()?;
        let left = index
            .checked_sub(usize::from(!down))
            .context("已经是第一节")?;
        ensure!(
            index < self.sections().len() && left + 1 < self.sections().len(),
            "没有相邻节"
        );
        let sections = Arc::make_mut(&mut self.sections);
        let a = sections.items[left].pages.clone();
        let b = sections.items[left + 1].pages.clone();
        self.slides[a.start..b.end].rotate_left(a.len());
        sections.items.swap(left, left + 1);
        let middle = a.start + b.len();
        sections.items[left].pages = a.start..middle;
        sections.items[left + 1].pages = middle..b.end;
        sections.edited = true;
        let moved = sections.items[left + usize::from(down)].pages.clone();
        self.refresh_numbers(a.start..b.end);
        Ok(moved)
    }

    pub(super) fn remove_section_pages(&mut self, selected: &BTreeSet<usize>) {
        if !self.sections().is_empty() {
            Arc::make_mut(&mut self.sections).removed(selected);
        }
    }

    pub fn insert_blank_after(&mut self, after: usize) -> Result<()> {
        self.check_sections()?;
        ensure!(self.slides.len() < 10_000, "幻灯片页数已达上限");
        let blank = self.blank_after(after)?;
        if let Some(i) = self.section_at(after) {
            Arc::make_mut(&mut self.sections).inserted(i, 1);
        }
        self.slides.insert(after + 1, blank);
        self.refresh_numbers(after + 1..self.slides.len());
        Ok(())
    }

    /// Place the ordered selection at a gap in the original page order.
    /// A section ID disambiguates drops at section boundaries and empty sections.
    pub fn place_pages(
        &mut self,
        selected: &BTreeSet<usize>,
        slot: usize,
        target: Option<usize>,
        copy: bool,
    ) -> Result<Option<Range<usize>>> {
        self.check_sections()?;
        let first = *selected.first().context("请先选择要移动的幻灯片")?;
        let last = *selected.last().unwrap();
        let n = selected.len();
        ensure!(
            last < self.slides.len() && slot <= self.slides.len(),
            "所选页已变更"
        );
        let dest = target.or_else(|| self.section_at(slot.min(self.slides.len() - 1)));
        if let Some(i) = dest {
            ensure!(
                self.sections()
                    .get(i)
                    .is_some_and(|s| s.pages.start <= slot && slot <= s.pages.end),
                "放置位置已变更，请重新拖动"
            );
        }
        let start = if copy {
            slot
        } else {
            slot - selected.range(..slot).count()
        };
        let end = start + n;
        let pages = if copy {
            ensure!(
                self.slides.len() + n <= 10_000,
                "复制后超过 10000 页，请减少所选页"
            );
            selected
                .iter()
                .map(|&i| self.slides[i].duplicate())
                .collect::<Vec<_>>()
        } else {
            if first == start
                && last + 1 == end
                && dest.is_none_or(|i| {
                    self.sections()[i].pages.contains(&first)
                        && self.sections()[i].pages.contains(&last)
                })
            {
                return Ok(None);
            }
            self.remove_section_pages(selected);
            let mut keep = Vec::with_capacity(self.slides.len());
            let mut picked = Vec::with_capacity(n);
            for (i, slide) in self.slides.drain(..).enumerate() {
                if selected.contains(&i) {
                    picked.push(slide);
                } else {
                    keep.push(slide);
                }
            }
            self.slides = keep;
            picked
        };
        if let Some(i) = dest {
            Arc::make_mut(&mut self.sections).inserted(i, n);
        }
        self.slides.splice(start..start, pages);
        if copy {
            self.refresh_numbers(start..self.slides.len());
        } else {
            self.refresh_numbers(first.min(start)..(last + 1).max(end));
        }
        Ok(Some(start..end))
    }
}
