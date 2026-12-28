//! Native DrawingML inline pictures. A new relationship belongs to a single
//! occurrence, even when Word has deduplicated the media of many drawings.
use super::*;

pub enum PictureEdit {
    /// Fit inside the old bounds, or keep the exact frame when requested.
    Replace { picture: Picture, keep_frame: bool },
    /// Relative to the current displayed size, preserving its aspect ratio.
    Scale(f32),
}

impl Paragraph {
    pub fn inline_picture(&self, drawing: usize) -> Option<&Picture> {
        match &self.drawings.get(drawing)?.content {
            Graphic::Image(p) => Some(p),
            _ => None,
        }
    }
}

impl Word {
    pub fn edit_picture(
        &mut self,
        paragraph: usize,
        drawing: usize,
        edit: PictureEdit,
    ) -> Result<bool> {
        let line = self.lines.get(paragraph).context("找不到图片所在的段落")?;
        let original = line.inline_picture(drawing).context("请选择正文中的图片")?;
        let old = [original.width, original.height];
        let (size, replacement) = match edit {
            PictureEdit::Scale(scale) => (old.map(|n| n * scale), None),
            PictureEdit::Replace {
                picture,
                keep_frame,
            } => {
                ensure!(
                    matches!(
                        image::guess_format(&picture.bytes)?,
                        image::ImageFormat::Png | image::ImageFormat::Jpeg
                    ),
                    "请选择 PNG 或 JPEG 图片"
                );
                let fit = (old[0] / picture.width).min(old[1] / picture.height);
                let size = if keep_frame {
                    old
                } else {
                    [picture.width * fit, picture.height * fit]
                };
                (size, Some(picture))
            }
        };
        ensure!(
            size.iter().all(|v| (1.0..=4096.).contains(v)),
            "调整后的图片宽高应在 1 至 4096 磅之间"
        );
        let replacement = replacement.filter(|p| p.bytes != original.bytes);
        if size == old && replacement.is_none() {
            return Ok(false);
        }

        let pkg = self.current_package()?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("缺少文档正文")?;
        let p = body_paragraphs(body)
            .nth(paragraph)
            .context("图片所在段落已变化")?;
        let ordinal = line.drawings[..drawing]
            .iter()
            .filter(|d| matches!(d.content, Graphic::Image(_)))
            .count();
        let frame = locate(p, line, ordinal)?;
        let mut changes = Changes::new();
        let mut edits = Vec::new();
        if let Some(pic) = &replacement {
            let embed = frame
                .blip
                .attributes()
                .find(|a| a.name() == "embed" && a.namespace() == Some(REL))
                .context("仅支持本地嵌入的图片")?;
            let id = add_media(&pkg, pic, &mut changes)?;
            edits.push((embed.range_value(), id));
        }
        if size != old {
            let [w, h] = size.map(|v| ((v * 12700.).round() as u64).to_string());
            for n in [Some(frame.extent), frame.transform].into_iter().flatten() {
                for (name, value) in [("cx", &w), ("cy", &h)] {
                    let a = n
                        .attributes()
                        .find(|a| a.name() == name && a.namespace().is_none())
                        .context("原图缺少尺寸信息")?;
                    edits.push((a.range_value(), value.clone()));
                }
            }
        }
        changes.insert(PART.to_owned(), patch(&xml, edits)?.into_bytes());
        let rebuilt = self.checked_body(&pkg, changes)?;
        let edited = rebuilt.lines[paragraph]
            .inline_picture(drawing)
            .context("图片未能重新打开，已保留原文档")?;
        let expected = replacement.as_ref().unwrap_or(original);
        ensure!(
            edited.bytes == expected.bytes
                && (edited.width - size[0]).abs() < 0.001
                && (edited.height - size[1]).abs() < 0.001,
            "无法核对修改后的图片，已保留原文档"
        );
        *self = rebuilt;
        Ok(true)
    }
}

struct Frame<'a> {
    blip: Node<'a, 'a>,
    extent: Node<'a, 'a>,
    transform: Option<Node<'a, 'a>>,
}

fn locate<'a>(p: Node<'a, 'a>, line: &Paragraph, index: usize) -> Result<Frame<'a>> {
    // The renderer intentionally skips unsupported fallbacks, missing media
    // and some floating objects. Reject ambiguous mappings rather than guess.
    let images: Vec<_> = p
        .descendants()
        .filter(|&n| tag(n, "blip") || tag(n, "imagedata"))
        .collect();
    ensure!(
        line.floating.is_empty() && images.len() == line.images.len(),
        "此段包含浮动图片或兼容图层，已保留原图"
    );
    let blip = *images.get(index).context("图片位置已变化")?;
    let wrapper = blip
        .ancestors()
        .find(|&n| tag(n, "inline"))
        .context("当前只支持嵌入型图片")?;
    let picture = blip
        .ancestors()
        .find(|&n| tag(n, "pic"))
        .context("暂不支持更改形状填充")?;
    ensure!(
        tag(blip, "blip")
            && tag(blip.parent().context("缺少图片属性")?, "blipFill")
            && wrapper.descendants().filter(|&n| tag(n, "pic")).count() == 1
            && !blip.ancestors().take_while(|&n| n != p).any(|n| matches!(
                n.tag_name().name(),
                "AlternateContent" | "sdt" | "ins" | "del" | "object"
            ))
            && attr(blip, "link").is_none()
            && !blip
                .descendants()
                .skip(1)
                .any(|n| n.attributes().any(|a| a.namespace() == Some(REL))),
        "此图片带有组合图层、外部链接或特殊效果，已保留原图"
    );
    let extent = child(wrapper, "extent").context("缺少嵌入图片尺寸")?;
    let transform = child(picture, "spPr")
        .and_then(|props| child(props, "xfrm"))
        .and_then(|x| child(x, "ext"));
    Ok(Frame {
        blip,
        extent,
        transform,
    })
}

fn add_media(pkg: &Package, pic: &Picture, changes: &mut Changes) -> Result<String> {
    let mut rels = pkg.xml(&rel_path(PART))?;
    let mut types = pkg.xml(TYPES)?;
    let ext = pic.extension();
    let (id, target) = (1..=20_001)
        .map(|n| (format!("rIdQbImage{n}"), format!("media/qbImage{n}.{ext}")))
        .find(|(id, t)| {
            let path = format!("word/{t}");
            !pkg.part_names().any(|p| p == path) && !rels.contains(id) && !types.contains(&path)
        })
        .context("图片资源过多")?;
    let path = format!("word/{target}");
    add_rel(&mut rels, &id, "image", &target)?;
    add_type(&mut types, &path, &format!("image/{ext}"))?;
    changes.insert(path, pic.bytes.to_vec());
    changes.insert(rel_path(PART), rels.into_bytes());
    changes.insert(TYPES.to_owned(), types.into_bytes());
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn sample(w: u32, h: u32) -> Picture {
        let mut buf = Cursor::new(Vec::new());
        image::RgbImage::new(w, h)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        Picture::from_bytes(buf.into_inner()).unwrap()
    }

    #[test]
    fn word_picture_replacement_forks_shared_relationship_and_preserves_body() -> Result<()> {
        let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
        let logo = sample(100, 60);
        d.insert_image(0, logo.clone())?;
        d.insert_image(2, logo.clone())?;
        let pkg = Package::new(d.bytes()?)?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let embeds: Vec<_> = doc
            .descendants()
            .filter(|&n| tag(n, "blip"))
            .map(|n| n.attribute_node((REL, "embed")).unwrap())
            .collect();
        let shared = patch(
            &xml,
            vec![(embeds[1].range_value(), embeds[0].value().to_owned())],
        )?;
        let mut d = Word::read(Package::new(
            pkg.save(Changes::from([(PART.to_owned(), shared.into_bytes())]))?,
        )?)?;
        d.lines[2].text = "保留正文".into();
        let other = sample(60, 120);
        d.edit_picture(
            3,
            0,
            PictureEdit::Replace {
                picture: other.clone(),
                keep_frame: false,
            },
        )?;
        let mut d = Word::read(Package::new(d.bytes()?)?)?;
        assert_eq!(d.lines[1].images[0].bytes, logo.bytes);
        assert_eq!(d.lines[3].images[0].bytes, other.bytes);
        assert_eq!(d.lines[2].text, "保留正文");
        assert_eq!(d.lines[3].drawings[0].size, [22.5, 45.]);
        let parts = d.pkg.part_names().count();
        d.edit_picture(1, 0, PictureEdit::Scale(1.5))?;
        assert_eq!(d.lines[1].drawings[0].size, [112.5, 67.5]);
        assert_eq!(d.lines[3].drawings[0].size, [22.5, 45.]);
        assert_eq!(d.pkg.part_names().count(), parts);
        let xml = d.pkg.xml(PART)?;
        assert!(xml.contains(r#"<a:ext cx="1428750" cy="857250"/>"#));
        assert!(d.edit_picture(1, 0, PictureEdit::Scale(f32::NAN)).is_err());
        assert_eq!(xml, d.pkg.xml(PART)?);
        Ok(())
    }
}
