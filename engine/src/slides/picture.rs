//! Slide pictures are edited in source coordinates. Never resample the bytes
//! to crop, and never overwrite a shared package media part on replacement.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PictureFit {
    Fill,
    Contain,
    Reset,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Locks {
    crop: bool,
    replace: bool,
}

impl Locks {
    pub(super) fn read(n: Node, fill: Node) -> Self {
        let locks = desc(n, "picLocks");
        let locked = |k| locks.is_some_and(|v| theme::flag(v, k) == Some(true));
        let blip = child(fill, "blip");
        let crop = locked("noCrop") || child(fill, "tile").is_some();
        Self {
            crop,
            replace: crop
                || locked("noChangePic")
                || blip.is_none_or(|b| {
                    attr(b, "link").is_some()
                        || attr(b, "embed").is_none()
                        || desc(b, "svgBlip").is_some()
                        || desc(b, "imgProps").is_some()
                        || child(b, "duotone").is_some()
                }),
        }
    }
}

fn fit(pic: &Picture, w: f32, h: f32, how: PictureFit) -> Result<[f32; 4]> {
    let factor = (w / pic.width) / (h / pic.height);
    ensure!(factor.is_finite() && factor > 0., "图片尺寸异常");
    if how == PictureFit::Reset {
        return Ok([0.; 4]);
    }
    let x = (factor < 1.) == (how == PictureFit::Fill);
    let edge = (1. - if x { factor } else { factor.recip() }) * 0.5;
    ensure!(
        (-10.0..=0.4995).contains(&edge),
        "图片与图框比例相差过大，请先调整图框"
    );
    Ok(if x {
        [edge, 0., edge, 0.]
    } else {
        [0., edge, 0., edge]
    })
}

impl Shape {
    pub fn can_crop_picture(&self) -> bool {
        !self.design.locked && !self.design.hidden && self.can_store_crop()
    }
    pub(super) fn can_store_crop(&self) -> bool {
        self.image.is_some()
            && !self.editable
            && (!self.design.locked || self.object_locked())
            && self.media.is_none()
            && self.graphic().is_none()
            && self.design.group.is_none()
            && !self.picture_locks.crop
    }
    pub fn can_replace_picture(&self) -> bool {
        !self.design.locked && !self.design.hidden && self.can_store_replacement()
    }
    pub(super) fn can_store_replacement(&self) -> bool {
        self.can_store_crop() && !self.picture_locks.replace
    }
    pub fn replace_picture(&mut self, pic: Picture) -> Result<()> {
        ensure!(self.can_replace_picture(), "此图片不支持替换");
        ensure!(
            matches!(
                image::guess_format(&pic.bytes)?,
                image::ImageFormat::Png | image::ImageFormat::Jpeg
            ),
            "请选择 PNG 或 JPEG 图片"
        );
        let crop = fit(&pic, self.w, self.h, PictureFit::Fill)?;
        self.image = Some(pic);
        Arc::make_mut(&mut self.design).crop = crop;
        Ok(())
    }
    pub fn fit_picture(&mut self, mode: PictureFit) -> Result<bool> {
        let pic = self.image.as_ref().context("未选中图片")?;
        self.crop_picture(fit(pic, self.w, self.h, mode)?)
    }
    pub fn crop_picture(&mut self, crop: [f32; 4]) -> Result<bool> {
        ensure!(self.can_crop_picture(), "此图片不支持裁剪");
        ensure!(
            crop.iter()
                .all(|v| v.is_finite() && (-10.0..=1.).contains(v))
                && crop[0] + crop[2] <= 0.999
                && crop[1] + crop[3] <= 0.999,
            "裁剪范围过大，请保留图片内容"
        );
        if self.design.crop == crop {
            return Ok(false);
        }
        Arc::make_mut(&mut self.design).crop = crop;
        Ok(true)
    }
}

pub(super) fn region(crop: [f32; 4]) -> String {
    let [l, t, r, b] = crop.map(|v| (v * 100000.).round() as i32);
    if [l, t, r, b] == [0; 4] {
        return String::new();
    }
    format!(r#"<a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/>"#)
}

pub(super) fn edit(n: Node, s: &Shape, id: Option<&str>) -> Result<(Range<usize>, String)> {
    let fill = child(n, "blipFill").context("图片缺少填充定义")?;
    let blip = child(fill, "blip").context("图片缺少位图数据")?;
    let mut body = if let Some(id) = id {
        let embed = blip
            .attributes()
            .find(|a| a.name() == "embed")
            .context("图片缺少内嵌关系")?;
        let start = blip.range().start;
        let range = embed.range_value();
        patch(
            raw(blip),
            vec![(range.start - start..range.end - start, esc(id))],
        )?
    } else {
        raw(blip).to_owned()
    };
    // image_crop combines srcRect and fillRect on import. Write that inverse
    // mapping once to avoid applying the existing destination insets twice.
    body.push_str(&region(s.design.crop));
    body.push_str("<a:stretch><a:fillRect/></a:stretch>");
    for c in fill.children().filter(|c| {
        c.is_element() && !matches!(c.tag_name().name(), "blip" | "srcRect" | "stretch" | "tile")
    }) {
        body.push_str(raw(c));
    }
    Ok((fill.range(), wrap(fill, &body)))
}
