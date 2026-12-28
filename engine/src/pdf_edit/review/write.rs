//! Write through the existing reversible PDF transaction. Copy-on-write is
//! deliberate: arrays, appearances and even annotations can be shared.
use super::*;
use lopdf::{Stream, dictionary};
use objects::nums;

fn channels(color: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| ((color >> shift) & 255_u32) as f32 / 255.)
}

fn pdf_box(space: Space, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let [l, b] = space.to_pdf([x, y]);
    let [r, t] = space.to_pdf([x + w, y + h]);
    [l.min(r), b.min(t), l.max(r), b.max(t)]
}

fn note_icon(doc: &mut Document, d: &mut Dictionary, color: [f32; 3]) -> Result<()> {
    let [r, g, b] = color;
    let ink = if r * 0.3 + g * 0.59 + b * 0.11 > 0.6 {
        "0.16"
    } else {
        "1"
    };
    let data = format!(
        "q {r} {g} {b} rg 0.22 G 0.9 w 1 1 m 14 1 l 19 6 l 19 19 l 1 19 l h B
14 1 m 14 6 l 19 6 l S {ink} G 1.4 w 5 14 m 15 14 l 5 10 m 13 10 l 5 6 m 10 6 l S Q"
    );
    let stream = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","BBox"=>nums([0.,0.,20.,20.]),"Resources"=>Dictionary::new()
        },
        data.into_bytes(),
    );
    d.set("C", nums(color));
    d.set("Name", "Note");
    d.set("AP", dictionary! {"N"=>doc.add_object(stream)});
    Ok(())
}

fn free_text(
    parsed: &mut Parsed,
    d: &mut Dictionary,
    value: &ReviewValue,
    anchor: Option<[f32; 2]>,
) -> Result<()> {
    let size = value.size;
    ensure!(
        (8.0..=96.).contains(&size),
        "文字批注字号应在 8 至 96 pt 之间"
    );
    // Edit in the orientation in which this note was originally drawn,
    // even if the page has been rotated since then.
    let mut space = parsed.space;
    let [x, y] = if let Some(at) = anchor {
        at
    } else {
        if let Ok(rotation) = d.get(b"QBReviewRotation").and_then(Object::as_i64) {
            ensure!(matches!(rotation, 0 | 90 | 180 | 270), "文字批注方向无效");
            space.rotation = rotation as i32;
        }
        let [x, y, _, _] = visible(
            space,
            bounds(&parsed.doc, d).context("无法读取文字批注位置")?,
        );
        [x, y]
    };
    let [pw, ph] = space.size();
    let pad = (size * 0.15).max(1.);
    let max_width = (pw - x).max(size * 6.).min(pw) - 2. * pad;
    ensure!(max_width >= 1., "页面太窄，请减小字号");
    let style = TextStyle::default();
    let [measured, height] = text_size_with_style(&value.text, size, max_width, style)?;
    ensure!(
        measured <= max_width + 0.02 && height + 2. * pad <= ph,
        "文字批注超出页面，请缩短文字或减小字号"
    );
    let width = (measured + 0.25).min(max_width);
    let (w, h) = (width + 2. * pad, height + 2. * pad);
    let area = [
        x.clamp(0., (pw - w).max(0.)),
        y.clamp(0., (ph - h).max(0.)),
        w,
        h,
    ];
    let item = Item {
        id: Id::New,
        rect: [0., 0., width, height],
        content: Content::Text(value.text.clone()),
        size,
        color: value.color,
        style,
    };
    let mut resources = Dictionary::new();
    let mut ops = format!("q 1 0 0 1 {pad} {pad} cm\n");
    objects::paint(&mut parsed.doc, &mut resources, &mut ops, &item)?;
    ops.push_str("Q\n");
    let font = resources
        .get(b"Font")?
        .as_dict()?
        .iter()
        .next()
        .context("无法嵌入文字批注字体")?;
    let font = std::str::from_utf8(font.0)?;
    let color = channels(value.color);
    let [r, g, b] = color;
    d.set(
        "DA",
        Object::string_literal(format!("/{font} {size} Tf {r} {g} {b} rg")),
    );
    let matrix = match space.rotation {
        90 => [0., 1., -1., 0., h, 0.],
        180 => [-1., 0., 0., -1., w, h],
        270 => [0., -1., 1., 0., 0., w],
        _ => [1., 0., 0., 1., 0., 0.],
    };
    let mut stream = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","BBox"=>nums([0.,0.,w,h]),
            "Matrix"=>nums(matrix),"Resources"=>resources
        },
        ops.into_bytes(),
    );
    stream.compress()?;
    d.set("AP", dictionary! {"N"=>parsed.doc.add_object(stream)});
    d.set("Rect", nums(pdf_box(space, area)));
    d.set("C", Object::Array(Vec::new()));
    d.set("Border", nums([0., 0., 0.]));
    d.set("QBColor", nums(color));
    d.set("QBReviewSize", size);
    d.set("QBReviewRotation", space.rotation);
    Ok(())
}

fn recolor(parsed: &mut Parsed, d: &mut Dictionary, mark: TextMark, color: [f32; 3]) -> Result<()> {
    let points = d.get(b"QuadPoints")?.as_array()?;
    ensure!(
        !points.is_empty() && points.len().is_multiple_of(8) && points.len() <= 4096 * 8,
        "文字标记坐标无效"
    );
    let rect = bounds(&parsed.doc, d).context("标记位置无效")?;
    let mut lines = Vec::with_capacity(points.len() / 8);
    for q in points.chunks_exact(8) {
        let (l, t, r, b) = (
            q[0].as_float()?,
            q[1].as_float()?,
            q[6].as_float()?,
            q[7].as_float()?,
        );
        ensure!(
            l < r
                && b < t
                && l >= rect[0]
                && b >= rect[1]
                && r <= rect[2]
                && t <= rect[3]
                && q[2].as_float()? == r
                && q[3].as_float()? == t
                && q[4].as_float()? == l
                && q[5].as_float()? == b,
            "不支持旋转或自定义形状的文字标记"
        );
        lines.push([l, b, r, t]);
    }
    let ap = markup::paint(&mut parsed.doc, mark, color, rect, lines)?;
    d.set("C", nums(color));
    d.set("AP", dictionary! {"N"=>ap});
    Ok(())
}

struct Edit<'a> {
    page: usize,
    old: Option<&'a Review>,
    kind: ReviewKind,
    anchor: Option<[f32; 2]>,
    value: Option<ReviewValue>,
    saved: Option<Review>,
}

struct Verify {
    refs: Vec<Object>,
    contents: Option<Object>,
}

fn change(parsed: &mut Parsed, edit: &mut Edit<'_>) -> Result<Verify> {
    let mut refs = markup::annotations(parsed)?;
    let (slot, mut d) = if let Some(old) = edit.old {
        let obj = refs.get(old.slot).context("找不到批注，请重新选择")?;
        let reader = Reader::new(&parsed.doc, true);
        let current = reader.entry(edit.page, parsed.page, parsed.space, old.slot, obj)?;
        ensure!(
            old.writable && current.as_ref() == Some(old),
            "批注已变化或受保护，请重新选择"
        );
        (old.slot, parsed.doc.dereference(obj)?.1.as_dict()?.clone())
    } else {
        ensure!(refs.len() < MAX_ROWS, "本页批注数量已达上限");
        let [x, y] = edit.anchor.context("请指定批注位置")?;
        let [w, h] = parsed.space.size();
        ensure!(
            (0.0..=w).contains(&x) && (0.0..=h).contains(&y),
            "请选择页面内的位置"
        );
        let mut d = dictionary! {
            "Type"=>"Annot","P"=>parsed.page, "F"=>4, "T"=>lopdf::text_string("轻办"),
            "Subtype"=>if edit.kind==ReviewKind::Text {"FreeText"} else {"Text"}
        };
        if edit.kind == ReviewKind::Note {
            let side = 20_f32.min(w).min(h);
            let rect = [
                (x - side / 2.).clamp(0., w - side),
                (y - side / 2.).clamp(0., h - side),
                side,
                side,
            ];
            d.set("Rect", nums(pdf_box(parsed.space, rect)));
        }
        (refs.len(), d)
    };
    if let Some(v) = &edit.value {
        ensure!(
            v.color <= 0xFFFFFF && v.text.len() <= MAX_CONTENTS && !v.text.contains('\0'),
            "批注过长或格式无效"
        );
        let color = channels(v.color);
        let note = matches!(edit.kind, ReviewKind::Note | ReviewKind::Text);
        if note {
            ensure!(!v.text.trim().is_empty(), "请先填写批注内容");
            d.set("QBReview", true);
        }
        match edit.kind {
            ReviewKind::Note => note_icon(&mut parsed.doc, &mut d, color)?,
            ReviewKind::Text => free_text(parsed, &mut d, v, edit.anchor)?,
            kind if edit.old.is_some_and(|r| r.value.color != v.color) => {
                let mark = match kind {
                    ReviewKind::Highlight => TextMark::Highlight,
                    ReviewKind::Underline => TextMark::Underline,
                    ReviewKind::Strike => TextMark::Strike,
                    _ => bail!("此类批注仅支持查看"),
                };
                recolor(parsed, &mut d, mark, color)?;
            }
            _ => (),
        }
        let text = v.text.replace("\r\n", "\n").replace('\r', "\n");
        d.set("Contents", lopdf::text_string(&text.replace('\n', "\r")));
        d.remove(b"M");
        let obj = Object::Reference(parsed.doc.add_object(d));
        if edit.old.is_some() {
            refs[slot] = obj;
        } else {
            refs.push(obj);
        }
        edit.saved = Reader::new(&parsed.doc, true).entry(
            edit.page,
            parsed.page,
            parsed.space,
            slot,
            &refs[slot],
        )?;
        ensure!(
            edit.saved.as_ref().is_some_and(|it| it.writable
                && it.value.text == text
                && it.value.color == v.color),
            "无法验证批注内容和颜色，已保留原稿"
        );
    } else {
        refs.remove(slot);
    }
    let page = parsed.doc.get_dictionary_mut(parsed.page)?;
    let contents = page.get(b"Contents").ok().cloned();
    if refs.is_empty() {
        page.remove(b"Annots");
    } else {
        page.set("Annots", refs.clone());
    }
    Ok(Verify { refs, contents })
}

impl Pdf {
    pub fn add_review(
        &mut self,
        page: usize,
        point: [f32; 2],
        kind: ReviewKind,
        value: ReviewValue,
    ) -> Result<Review> {
        ensure!(
            matches!(kind, ReviewKind::Note | ReviewKind::Text),
            "请选择便签或文字批注"
        );
        let edit = Edit {
            page,
            old: None,
            kind,
            anchor: Some(point),
            value: Some(value),
            saved: None,
        };
        self.write_review(edit)?.context("批注未写入")
    }

    /// None removes just the selected review, never an annotation with a
    /// matching string, rectangle, or author on another page.
    pub fn edit_review(
        &mut self,
        current: &Review,
        value: Option<ReviewValue>,
    ) -> Result<Option<Review>> {
        ensure!(current.writable, "此批注只读");
        self.write_review(Edit {
            page: current.page,
            old: Some(current),
            kind: current.kind,
            anchor: None,
            value,
            saved: None,
        })
    }

    fn write_review(&mut self, edit: Edit<'_>) -> Result<Option<Review>> {
        let mut changes = [(edit.page, edit)];
        self.page_transaction(&mut changes, change, |check, _, _, edit, before| {
            ensure!(
                check.doc.get_dictionary(check.page)?.get(b"Contents").ok()
                    == before.contents.as_ref(),
                "批注修改影响了原文，已保留原稿"
            );
            let refs = markup::annotations(check)?;
            ensure!(refs == before.refs, "批注列表发生变化，已保留原稿");
            if let Some(saved) = &edit.saved {
                let reader = Reader::new(&check.doc, true);
                let got = reader.entry(
                    edit.page,
                    check.page,
                    check.space,
                    saved.slot,
                    &refs[saved.slot],
                )?;
                ensure!(
                    got.as_ref() == Some(saved),
                    "写入的批注无法重新读取，已保留原稿"
                );
                let d = check.doc.dereference(&refs[saved.slot])?.1.as_dict()?;
                d.get_deref(b"AP", &check.doc)?
                    .as_dict()?
                    .get_deref(b"N", &check.doc)?
                    .as_stream()?;
            }
            Ok(())
        })?;
        Ok(changes[0].1.saved.take())
    }
}
