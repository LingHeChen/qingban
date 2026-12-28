//! Standard PDF text markup. One annotation per page, one undo step per gesture.
//! Never paint over the page content stream.
use super::*;
use lopdf::{Dictionary, Object, Stream, dictionary};
use objects::{nums, transparency};
use std::{fmt::Write, ops::Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMark {
    Highlight,
    Underline,
    Strike,
}

pub(super) fn annotations(parsed: &Parsed) -> Result<Vec<Object>> {
    let page = parsed.doc.get_dictionary(parsed.page)?;
    let Ok(annots) = page.get(b"Annots") else {
        return Ok(vec![]);
    };
    let array = parsed.doc.dereference(annots)?.1.as_array()?;
    ensure!(array.len() <= 50_000, "本页批注过多，已保留原稿");
    Ok(array.clone())
}

fn mark_at(parsed: &Parsed, refs: &[Object], point: [f32; 2]) -> Option<usize> {
    let [x, y] = parsed.space.to_pdf(point);
    let at = refs.iter().rposition(|obj| {
        let Ok((_, Object::Dictionary(a))) = parsed.doc.dereference(obj) else {
            return false;
        };
        // Only remove annotations written here, not a third party's comments,
        // a locked review or a thread with a popup attached.
        if !matches!(a.get(b"QBTextMarkup"), Ok(Object::Boolean(true)))
            || !matches!(
                a.get(b"Subtype").and_then(Object::as_name),
                Ok(b"Highlight" | b"Underline" | b"StrikeOut")
            )
            || !matches!(a.get(b"F").and_then(Object::as_i64), Ok(4))
            || a.has(b"Popup")
            || a.has(b"IRT")
        {
            return false;
        }
        let Ok(points) = a.get(b"QuadPoints").and_then(Object::as_array) else {
            return false;
        };
        points.chunks_exact(8).take(4096).any(|p| {
            let (Ok(l), Ok(t), Ok(r), Ok(b)) = (
                p[0].as_float(),
                p[1].as_float(),
                p[6].as_float(),
                p[7].as_float(),
            ) else {
                return false;
            };
            x >= l && x <= r && y >= b && y <= t
        })
    })?;
    // Match the review panel's ownership, reply and lock checks, including
    // direct replies embedded in an indirect /Annots array.
    review::Reader::new(&parsed.doc, true)
        .entry(0, parsed.page, parsed.space, at, &refs[at])
        .ok()??
        .writable
        .then_some(at)
}

impl Page {
    pub fn has_text_mark(&self, point: [f32; 2]) -> bool {
        // Only called on context click. Avoid parsing ordinary documents.
        self.copyable()
            && self
                .source_bytes()
                .is_ok_and(|bytes| memchr::memmem::find(bytes, b"/QBTextMarkup").is_some())
            && Parsed::open(self).ok().is_some_and(|parsed| {
                annotations(&parsed).is_ok_and(|refs| mark_at(&parsed, &refs, point).is_some())
            })
    }
}

fn create(parsed: &mut Parsed, runs: &[[f32; 4]], mark: TextMark) -> Result<Object> {
    let (kind, color) = match mark {
        TextMark::Highlight => ("Highlight", [1., 0.81, 0.12]),
        TextMark::Underline => ("Underline", [0.0, 0.46, 0.38]),
        TextMark::Strike => ("StrikeOut", [0.87, 0.20, 0.16]),
    };
    ensure!(!runs.is_empty() && runs.len() <= 4096, "请缩小文字标记范围");
    let mut bounds = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    let mut quads = Vec::with_capacity(8 * runs.len());
    let mut lines = Vec::with_capacity(runs.len());
    for &[x, y, w, h] in runs {
        let [a, b] = parsed.space.to_pdf([x, y]);
        let [c, d] = parsed.space.to_pdf([x + w, y + h]);
        let [l, b, r, t] = [a.min(c), b.min(d), a.max(c), b.max(d)];
        ensure!(r > l && t > b, "文字标记尺寸无效");
        bounds = [
            bounds[0].min(l),
            bounds[1].min(b),
            bounds[2].max(r),
            bounds[3].max(t),
        ];
        // Z-order supported by PDFKit, PDFium and Acrobat.
        quads.extend([l, t, r, t, l, b, r, b].map(Object::from));
        lines.push([l, b, r, t]);
    }
    let appearance = paint(&mut parsed.doc, mark, color, bounds, lines)?;
    let id = parsed.doc.add_object(dictionary! {
        "Type"=>"Annot","Subtype"=>kind,"P"=>parsed.page,
        "Rect"=>nums(bounds),"QuadPoints"=>quads,"C"=>nums(color),
        "F"=>4, "AP"=>dictionary!{"N"=>appearance},
        "T"=>lopdf::text_string("轻办"),"QBTextMarkup"=>true
    });
    Ok(Object::Reference(id))
}

pub(super) fn paint(
    doc: &mut Document,
    mark: TextMark,
    color: [f32; 3],
    [left, bottom, right, top]: [f32; 4],
    lines: Vec<[f32; 4]>,
) -> Result<ObjectId> {
    let [red, green, blue] = color;
    let mut drawing = format!("q {red} {green} {blue} rg\n");
    let mut resources = Dictionary::new();
    if mark == TextMark::Highlight {
        transparency(doc);
        resources.set(
            "ExtGState",
            dictionary! {
                "H"=>dictionary!{"Type"=>"ExtGState", "ca"=>0.42, "BM"=>"Multiply"}
            },
        );
        drawing.push_str("/H gs\n");
    }
    for [l, b, r, t] in lines {
        let (w, h) = (r - l, t - b);
        let weight = (h * 0.075).clamp(0.6, 2.5).min(h);
        let (y, height) = match mark {
            TextMark::Highlight => (b, h),
            TextMark::Underline => (b, weight),
            TextMark::Strike => (b + (h - weight) * 0.5, weight),
        };
        writeln!(
            drawing,
            "{:.4} {:.4} {w:.4} {height:.4} re f",
            l - left,
            y - bottom
        )?;
    }
    drawing.push_str("Q\n");
    let mut appearance = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","FormType"=>1,
            "BBox"=>nums([0.,0.,right-left,top-bottom]),"Resources"=>resources
        },
        drawing.into_bytes(),
    );
    appearance.compress()?;
    Ok(doc.add_object(appearance))
}

enum MarkEdit<'a> {
    Add(&'a PageText, Range<usize>, TextMark),
    Remove([f32; 2]),
}

fn change(parsed: &mut Parsed, action: &mut MarkEdit<'_>) -> Result<Vec<Object>> {
    let mut refs = annotations(parsed)?;
    match action {
        MarkEdit::Add(text, span, kind) => {
            ensure!(refs.len() < 50_000, "本页批注过多，已保留原稿");
            refs.push(create(parsed, &text.rects(span.clone()), *kind)?);
        }
        MarkEdit::Remove(point) => {
            let at = mark_at(parsed, &refs, *point).context("此处没有可删除的文字标记")?;
            refs.remove(at);
        }
    }
    // /Annots may point at an indirect array shared between pages. Use a
    // private array here and keep all unrelated annotation references.
    let page = parsed.doc.get_dictionary_mut(parsed.page)?;
    if refs.is_empty() {
        page.remove(b"Annots");
    } else {
        page.set("Annots", refs.clone());
    }
    Ok(refs)
}

impl Pdf {
    pub fn mark_text(
        &mut self,
        index: usize,
        text: &PageText,
        span: Range<usize>,
        kind: TextMark,
    ) -> Result<()> {
        self.mark_text_ranges(&[(index, text, span)], kind)
    }

    pub fn mark_text_ranges(
        &mut self,
        ranges: &[(usize, &PageText, Range<usize>)],
        kind: TextMark,
    ) -> Result<()> {
        ensure!(!ranges.is_empty(), "请先选择文字");
        let mut edits = Vec::with_capacity(ranges.len());
        for (i, text, span) in ranges {
            ensure!(
                self.pages.get(*i).is_some_and(|p| text.matches(p)),
                "页面已变化，请重新选择文字"
            );
            edits.push((*i, MarkEdit::Add(text, span.clone(), kind)));
        }
        self.update_marks(&mut edits)
    }

    pub fn remove_text_mark(&mut self, index: usize, point: [f32; 2]) -> Result<()> {
        self.update_marks(&mut [(index, MarkEdit::Remove(point))])
    }

    fn update_marks(&mut self, edits: &mut [(usize, MarkEdit<'_>)]) -> Result<()> {
        self.page_transaction(edits, change, |check, source, next, _, refs| {
            ensure!(
                next.comparison_text()? == source.comparison_text()?,
                "标记后页面文字发生变化，已保留原稿"
            );
            let saved = annotations(check)?;
            ensure!(
                saved.len() == refs.len()
                    && refs.iter().zip(saved.iter()).all(|(a, b)| {
                        a.as_reference().ok() == b.as_reference().ok()
                            && check.doc.dereference(b).is_ok()
                    }),
                "无法验证标记，已保留原稿"
            );

            Ok(())
        })
    }
}
