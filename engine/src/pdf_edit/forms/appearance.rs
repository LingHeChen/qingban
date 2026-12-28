//! Variable text widgets use an ordinary Form XObject with /Tx marked
//! content. Retain simple decoration outside that section and refuse other
//! artwork rather than overwriting a custom appearance.
use super::*;
use lopdf::{Stream, content::Content as Operations, dictionary};
use read::item;
use std::fmt::Write as _;

#[derive(Default, Clone, Debug, PartialEq)]
pub(super) struct Style {
    size: f32,
    text: TextStyle,
    color: u32,
}

fn rgb(a: &[Object]) -> Result<[f32; 3]> {
    let channel = |v: &Object| -> Result<f32> {
        let f = v.as_float()?;
        ensure!((0.0..=1.).contains(&f), "颜色超出范围");
        Ok(f)
    };
    Ok(match a {
        [g] => [channel(g)?; 3],
        [r, g, b] => [channel(r)?, channel(g)?, channel(b)?],
        [c, m, y, k] => {
            let k = channel(k)?;
            [channel(c)?, channel(m)?, channel(y)?].map(|ink| 1. - (ink + k).min(1.))
        }
        _ => bail!("不支持此字段颜色"),
    })
}

pub(super) fn style(da: Option<&Object>, q: Option<&Object>) -> Result<Style> {
    let mut style = Style::default();
    style.text.align = match q.map(Object::as_i64).transpose()?.unwrap_or(0) {
        0 => TextAlign::Left,
        1 => TextAlign::Center,
        2 => TextAlign::Right,
        _ => bail!("字段对齐方式异常"),
    };
    if let Some(da) = da {
        let data = da.as_str()?;
        ensure!(data.len() < 4096, "字段字体配置过长");
        for op in Operations::decode(data)?.operations {
            match op.operator.as_str() {
                "Tf" if op.operands.len() == 2 => {
                    let family =
                        String::from_utf8_lossy(op.operands[0].as_name()?).to_ascii_lowercase();
                    style.size = op.operands[1].as_float()?;
                    ensure!((0.0..=256.).contains(&style.size), "字段字号异常");
                    style.text.face = if family.starts_with("cour") {
                        Typeface::Mono
                    } else if family.starts_with("tim") {
                        Typeface::Serif
                    } else {
                        Typeface::Auto
                    };
                    style.text.bold = family.contains("bold");
                    style.text.italic = family.contains("italic") || family.contains("oblique");
                }
                "g" | "rg" | "k" => {
                    let [r, g, b] = rgb(&op.operands)?.map(|c| (c * 255.).round() as u32);
                    style.color = r << 16 | g << 8 | b;
                }
                "BT" | "ET" => {}
                _ => bail!("不支持复杂字体外观"),
            }
        }
    }
    Ok(style)
}

fn decoration(doc: &Document, widget: &FormWidget) -> Result<Vec<u8>> {
    let d = doc.get_dictionary(widget.id)?;
    let [w, h] = widget.size;
    let Some(ap) = item(doc, d, b"AP")? else {
        let mut drawing = String::new();
        if let Some(mk) = item(doc, d, b"MK")? {
            let mk = mk.as_dict()?;
            ensure!(!mk.has(b"I") && !mk.has(b"CA"), "此字段含自定义图标");
            if let Some(bg) = item(doc, mk, b"BG")?
                && !bg.as_array()?.is_empty()
            {
                let [r, g, b] = rgb(bg.as_array()?)?;
                writeln!(drawing, "{r} {g} {b} rg 0 0 {w} {h} re f")?;
            }
            if let Some(bc) = item(doc, mk, b"BC")?
                && !bc.as_array()?.is_empty()
            {
                let [r, g, b] = rgb(bc.as_array()?)?;
                let mut weight = 1.;
                if let Some(bs) = item(doc, d, b"BS")? {
                    let bs = bs.as_dict()?;
                    ensure!(
                        !bs.has(b"S") || bs.get(b"S")?.as_name()? == b"S",
                        "仅支持实线边框"
                    );
                    weight = item(doc, bs, b"W")?
                        .map(Object::as_float)
                        .transpose()?
                        .unwrap_or(1.);
                }
                ensure!((0.0..=4.).contains(&weight), "边框无效");
                if weight > 0. {
                    writeln!(
                        drawing,
                        "{r} {g} {b} RG {weight} w {} {} {} {} re S",
                        weight * 0.5,
                        weight * 0.5,
                        w - weight,
                        h - weight
                    )?;
                }
            }
        }
        return Ok(drawing.into_bytes());
    };
    let ap = ap.as_dict()?;
    ensure!(ap.len() == 1, "字段带交互状态外观");
    let s = ap.get_deref(b"N", doc)?.as_stream()?;
    ensure!(
        !s.dict.has(b"Group") && !s.dict.has(b"OC") && !s.dict.has(b"Ref"),
        "字段外观包含图层"
    );
    for (key, values) in [
        (b"BBox".as_slice(), &[0., 0., w, h][..]),
        (b"Matrix", &[1., 0., 0., 1., 0., 0.][..]),
    ] {
        if let Some(a) = item(doc, &s.dict, key)? {
            let a = a.as_array()?;
            ensure!(
                a.len() == values.len()
                    && a.iter()
                        .zip(values)
                        .all(|(x, y)| x.as_float().is_ok_and(|v| (v - y).abs() < 0.1)),
                "字段外观包含特殊坐标变换"
            );
        }
    }
    let limit = 256 * 1024;
    ensure!(s.content.len() <= limit, "字段外观过大");
    let decoded = if s.dict.has(b"Filter") {
        s.decompressed_content_with_limit(limit)?
    } else {
        s.content.clone()
    };
    let mut kept = Vec::new();
    let (mut marked, mut inside, mut text, mut depth) = (false, false, false, 0usize);
    for op in Operations::decode(&decoded)?.operations {
        let name = op.operator.as_str();
        match name {
            "BMC" if !marked && op.operands.len() == 1 && op.operands[0].as_name()? == b"Tx" => {
                ensure!(!text && depth == 0, "字段外观嵌套");
                marked = true;
                inside = true;
                continue;
            }
            "EMC" if inside && !text && depth == 0 => {
                inside = false;
                continue;
            }
            "q" if !text => depth += 1,
            "Q" if !text && depth > 0 => depth -= 1,
            "BT" if !text && inside => text = true,
            "ET" if text => text = false,
            "Tf" | "Td" | "TD" | "Tm" | "T*" | "Tj" | "TJ" | "Tc" | "Tw" | "Tz" | "TL" | "Tr"
            | "Ts"
                if inside => {}
            "cm" if inside || depth > 0 => {}
            "w" | "J" | "j" | "M" | "d" | "g" | "G" | "rg" | "RG" | "k" | "K" | "m" | "l" | "c"
            | "h" | "re" | "S" | "s" | "W" | "W*" | "n" => {}
            "f" | "f*" | "B" | "B*" if !inside => {}
            _ => bail!("字段外观含特殊绘图或文字"),
        }
        if !inside {
            kept.push(op);
        }
    }
    ensure!(depth == 0 && !inside && !text, "外观语法不完整");
    Ok(Operations { operations: kept }.encode()?)
}

pub(super) fn check(doc: &Document, w: &FormWidget) -> Result<()> {
    decoration(doc, w).map(|_| ())
}

fn fitted(text: &str, field: &FormField, [w, h]: [f32; 2]) -> Result<Item> {
    let multiline = matches!(
        field.kind,
        FormKind::Text {
            multiline: true,
            ..
        }
    );
    let style = field.style.text;
    let mut size = if field.style.size == 0. {
        (h / 1.25).min(12.)
    } else {
        field.style.size
    };
    while size >= 4. {
        let [width, height] = objects::text_size_with_style(text, size, w, style)?;
        if width <= w + 0.01 && height <= h + 0.01 && (multiline || height <= size * 1.25 + 0.01) {
            return Ok(Item {
                id: Id::New,
                rect: [0., 0., w, height],
                size,
                style,
                color: field.style.color,
                content: Content::Text(text.to_owned()),
            });
        }
        if field.style.size != 0. {
            break;
        }
        size -= 0.5;
    }
    bail!("文字超出表单字段，请缩短输入")
}

pub(super) fn set(
    doc: &mut Document,
    field: &FormField,
    w: &FormWidget,
    value: &str,
) -> Result<()> {
    let [width, height] = w.size;
    let mut data = b"q\n".to_vec();
    data.extend(decoration(doc, w)?);
    data.extend_from_slice(b"\nQ\n/Tx BMC\nq\n");
    let mut res = Dictionary::new();
    if !value.is_empty() {
        let inset = 1.5_f32.min(width * 0.1);
        let item = fitted(value, field, [width - 2. * inset, height - 1.])?;
        let y = if matches!(
            field.kind,
            FormKind::Text {
                multiline: true,
                ..
            }
        ) {
            height - 0.5 - item.rect[3]
        } else {
            (height - item.rect[3]) * 0.5
        };
        let mut paint = format!("0 0 {width} {height} re W n 1 0 0 1 {inset} {y} cm\n");
        objects::paint(doc, &mut res, &mut paint, &item)?;
        data.extend_from_slice(paint.as_bytes());
    }
    data.extend_from_slice(b"Q\nEMC\n");
    let mut stream = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","FormType"=>1,"BBox"=>objects::nums([0.,0.,width,height]),"Resources"=>res
        },
        data,
    );
    stream.compress()?;
    let ap = doc.add_object(stream);
    doc.get_dictionary_mut(w.id)?
        .set("AP", dictionary! {"N"=>ap});
    Ok(())
}
