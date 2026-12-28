//! Crop the pixels of one placed picture. Never sample rendered page pixels
//! (which may include overlapping text) or mutate a shared image in-place.
use super::*;
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, RgbaImage, imageops,
};
use lopdf::{Object, Stream};
use std::io::Cursor;

const MAX_PIXELS: u64 = 16_000_000;

pub struct CropInput {
    bytes: Arc<[u8]>,
    notes: Arc<[crate::native::Note]>,
    index: usize,
    ordinal: usize,
    turns: i32,
    item: Item,
}

pub struct CropImage {
    input: CropInput,
    pixels: RgbaImage,
    turns: u8,
    flipped: bool,
}

pub struct CropRevision {
    original: Arc<[u8]>,
    notes: Arc<[crate::native::Note]>,
    index: usize,
    ordinal: usize,
    turns: i32,
    id: Id,
    bytes: Vec<u8>,
}

fn count(w: u32, h: u32) -> Result<usize> {
    let n = u64::from(w) * u64::from(h);
    ensure!(
        (1..=MAX_PIXELS).contains(&n),
        "图片过大，暂只支持裁切 1600 万像素以内的图片"
    );
    Ok(n as usize)
}

fn decode(bytes: &[u8], jpeg: bool, dimensions: Option<(u32, u32)>) -> Result<DynamicImage> {
    ensure!(bytes.len() <= 64 * 1024 * 1024, "图片超过 64 MiB");
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        !jpeg || reader.format() == Some(ImageFormat::Jpeg),
        "需标准 JPEG 图片"
    );
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    count(w, h)?;
    ensure!(
        dimensions.is_none_or(|s| s == (w, h)),
        "图片尺寸与数据不一致"
    );
    if jpeg {
        ensure!(
            matches!(
                decoder.original_color_type(),
                image::ExtendedColorType::Rgb8 | image::ExtendedColorType::L8
            ),
            "暂不支持此 JPEG 颜色类型"
        );
    }
    Ok(DynamicImage::from_decoder(decoder)?)
}

fn channels(doc: &Document, s: &Stream) -> Result<usize> {
    let cs = s.dict.get_deref(b"ColorSpace", doc)?;
    if let Ok(name) = cs.as_name() {
        match name {
            b"DeviceRGB" => return Ok(3),
            b"DeviceGray" => return Ok(1),
            _ => {}
        }
    }
    if let Ok(def) = cs.as_array()
        && def.len() == 2
        && def[0].as_name()? == b"ICCBased"
    {
        let icc = doc.dereference(&def[1])?.1.as_stream()?;
        if icc.dict.get(b"N")?.as_i64()? == 3 && !icc.dict.has(b"Range") {
            let data = icc.get_plain_content_with_limit(1024 * 1024)?;
            if data.get(16..20) == Some(b"RGB ")
                && (memchr::memmem::find(&data, b"sRGB").is_some()
                    || memchr::memmem::find(&data, b"\0s\0R\0G\0B").is_some())
            {
                return Ok(3);
            }
        }
    }
    bail!("暂不支持此图片的色彩空间，已保留原图")
}

fn samples(doc: &Document, s: &Stream, dims: (u32, u32), num: usize) -> Result<Vec<u8>> {
    let d = &s.dict;
    ensure!(
        d.get_deref(b"BitsPerComponent", doc)?.as_i64()? == 8
            && !d.has(b"F")
            && !d.has(b"Mask")
            && !d.has(b"Matte")
            && !d.has(b"SMaskInData"),
        "暂不支持此图像掩码或位深"
    );
    let (w, h) = dims;
    let n = count(w, h)?;
    ensure!(
        d.get_deref(b"Width", doc)?.as_i64()? == i64::from(w)
            && d.get_deref(b"Height", doc)?.as_i64()? == i64::from(h),
        "图像尺寸不一致"
    );
    if d.has(b"Decode") {
        let a = d.get_deref(b"Decode", doc)?.as_array()?;
        ensure!(
            a.len() == num * 2
                && a.iter()
                    .enumerate()
                    .all(|(i, v)| v.as_float().ok() == Some((i % 2) as f32)),
            "暂不支持自定义图像解码"
        );
    }
    let filter = if d.has(b"Filter") {
        match d.get(b"Filter")? {
            Object::Array(a) if a.len() == 1 => a[0].as_name()?,
            value => value.as_name()?,
        }
    } else {
        b""
    };
    if filter == b"DCTDecode" {
        ensure!(!d.has(b"DecodeParms"), "暂不支持自定义 JPEG 变换");
        let image = decode(&s.content, true, Some(dims))?;
        ensure!(
            image.color().channel_count() as usize == num,
            "JPEG 颜色通道不一致"
        );
        return Ok(image.into_bytes());
    }
    ensure!(
        matches!(filter, b"" | b"FlateDecode"),
        "暂不支持此图片的压缩方式"
    );
    if d.has(b"DecodeParms") {
        let params = d.get(b"DecodeParms")?.as_dict()?;
        let param = |key: &[u8], default: i64| -> Result<i64> {
            Ok(if params.has(key) {
                params.get(key)?.as_i64()?
            } else {
                default
            })
        };
        let predictor = param(b"Predictor", 1)?;
        ensure!(
            predictor == 1
                || (matches!(predictor, 2 | 10..=15)
                    && param(b"Colors", 1)? == num as i64
                    && param(b"BitsPerComponent", 8)? == 8
                    && param(b"Columns", 1)? == i64::from(w)),
            "暂不支持此图片的预测参数"
        );
    }
    let bytes = s.get_plain_content_with_limit(n * num + h as usize)?;
    ensure!(bytes.len() == n * num, "图片数据不完整");
    Ok(bytes)
}

fn pixels(doc: &Document, image: &Stream, dims: (u32, u32)) -> Result<RgbaImage> {
    let num = channels(doc, image)?;
    let color = samples(doc, image, dims, num)?;
    let alpha = if image.dict.has(b"SMask") {
        let mask = image.dict.get_deref(b"SMask", doc)?.as_stream()?;
        ensure!(
            channels(doc, mask)? == 1 && !mask.dict.has(b"SMask"),
            "透明通道不受支持"
        );
        Some(samples(doc, mask, dims, 1)?)
    } else {
        None
    };
    let mut rgba = Vec::with_capacity((color.len() / num) * 4);
    for (i, p) in color.chunks_exact(num).enumerate() {
        if num == 1 {
            rgba.extend([p[0]; 3]);
        } else {
            rgba.extend_from_slice(p);
        }
        rgba.push(alpha.as_ref().map_or(255, |a| a[i]));
    }
    RgbaImage::from_raw(dims.0, dims.1, rgba).context("图片解码失败")
}

fn orientation([a, b, c]: [[f32; 2]; 3]) -> Result<(u8, bool)> {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    let det = x * (c[1] - a[1]) - y * (c[0] - a[0]);
    ensure!(det.is_finite() && det.abs() > 0.0001, "原图位置不明确");
    let turn = if x.abs() > y.abs() {
        if x > 0. { 0 } else { 2 }
    } else if y > 0. {
        1
    } else {
        3
    };
    Ok((turn, det < 0.))
}

fn rotate(mut image: RgbaImage, turns: u8) -> RgbaImage {
    match turns % 4 {
        1 => imageops::rotate90(&image),
        2 => {
            imageops::rotate180_in_place(&mut image);
            image
        }
        3 => imageops::rotate270(&image),
        _ => image,
    }
}

impl Pdf {
    pub fn crop_input(&self, index: usize, id: Id) -> Result<CropInput> {
        let page = self.pages.get(index).context("找不到图片所在页")?;
        ensure!(self.editable() && page.copyable(), "当前文档限制编辑图片");
        let item = self
            .items(index)?
            .iter()
            .find(|it| it.id == id)
            .context("请先选择图片")?;
        ensure!(
            matches!(
                &item.content,
                Content::Image(_) | Content::EmbeddedImage { .. }
            ),
            "请选择图片"
        );
        let data = page.source_bytes()?;
        ensure!(
            data.len() <= 256 * 1024 * 1024,
            "文件过大，暂不支持图片改稿"
        );
        Ok(CropInput {
            bytes: Arc::from(data),
            notes: Arc::from(page.notes.as_slice()),
            index,
            ordinal: page.ordinal(),
            turns: page.turns,
            item: item.clone(),
        })
    }
}

impl CropInput {
    /// The source's sample grid can differ from the on-screen axes even
    /// when the page itself is upright. Replacement photos need the inverse
    /// of that placement before being embedded into this occurrence.
    pub fn replacement_mapping(&self) -> Result<(u8, bool)> {
        let doc = page::open(&self.bytes)?;
        forms::validate_passive(&doc)?;
        let id = doc
            .page_iter()
            .nth(self.ordinal)
            .context("找不到原图所在页")?;
        let space = Space::read(&doc, id, self.turns)?;
        match self.item.id {
            Id::Added(n) => Ok((objects::image_turns(&doc, id, space, n)?, false)),
            Id::OriginalImage(_) => {
                let (_, axes) = original_image::crop_source(&doc, id, space, &self.item)?;
                orientation(axes)
            }
            _ => bail!("此对象不是图片"),
        }
    }

    /// Data has already been oriented to the source's sample grid. The
    /// rectangle remains in visible page coordinates, as for a crop.
    pub fn replace_pixels(&self, rect: [f32; 4], data: Arc<[u8]>) -> Result<CropRevision> {
        ensure!(data.len() <= 64 * 1024 * 1024, "处理后的图片超过 64 MiB");
        let mut result = Pdf::read(&self.bytes)?;
        let index = self.ordinal;
        result.pages.get_mut(index).context("找不到原页")?.turns = self.turns;
        let mut next = self.item.clone();
        next.content = Content::Image(data);
        next.rect = rect;
        let selected = result
            .apply_item(index, Some(next.id), Some(next))?
            .context("无法定位处理后的图片")?;
        ensure!(selected == self.item.id, "图片标识发生变化，已保留原稿");
        Ok(CropRevision {
            original: self.bytes.clone(),
            notes: self.notes.clone(),
            index: self.index,
            ordinal: index,
            turns: self.turns,
            id: selected,
            bytes: result.pages[index].source_bytes()?.to_vec(),
        })
    }

    pub fn load(self) -> Result<CropImage> {
        let doc = page::open(&self.bytes)?;
        forms::validate_passive(&doc)?;
        let id = doc
            .page_iter()
            .nth(self.ordinal)
            .context("找不到原图所在页")?;
        let space = Space::read(&doc, id, self.turns)?;
        let (mut data, turns, flipped) = match (&self.item.content, self.item.id) {
            (Content::Image(bytes), Id::Added(n)) => {
                let turns = objects::image_turns(&doc, id, space, n)?;
                (decode(bytes, false, None)?.into_rgba8(), turns, false)
            }
            (Content::EmbeddedImage { width, height }, Id::OriginalImage(_)) => {
                let (image, axes) = original_image::crop_source(&doc, id, space, &self.item)?;
                let (turns, flipped) = orientation(axes)?;
                (pixels(&doc, image, (*width, *height))?, turns, flipped)
            }
            _ => bail!("此对象不能裁切"),
        };
        if flipped {
            imageops::flip_vertical_in_place(&mut data);
        }
        Ok(CropImage {
            input: self,
            pixels: rotate(data, turns),
            turns,
            flipped,
        })
    }
}

impl CropImage {
    pub fn dimensions(&self, turns: u8) -> [u32; 2] {
        let (w, h) = self.pixels.dimensions();
        if turns % 2 == 1 { [h, w] } else { [w, h] }
    }

    // Keep the visible resolution only in the inspector. The source
    // pixels are retained separately for lossless PNG output.
    pub fn thumbnail(&self) -> RgbaImage {
        let (w, h) = self.pixels.dimensions();
        let ratio = (1120.0 / w as f64).min(840.0 / h as f64).min(1.);
        if ratio == 1. {
            return self.pixels.clone();
        }
        imageops::thumbnail(
            &self.pixels,
            ((w as f64 * ratio).round() as u32).max(1),
            ((h as f64 * ratio).round() as u32).max(1),
        )
    }

    pub fn frame(&self, turns: u8) -> [f32; 4] {
        let [x, y, w, h] = self.input.item.rect;
        if turns % 2 == 1 {
            let k = (w / h).min(h / w);
            let (rw, rh) = (h * k, w * k);
            [x + (w - rw) * 0.5, y + (h - rh) * 0.5, rw, rh]
        } else {
            [x, y, w, h]
        }
    }

    /// The crop uses top-left, exclusive right/bottom pixel coordinates
    /// in the user's current orientation. Map these into the sample grid
    /// before rotating, so a small crop never copies a full-size image.
    pub fn prepare(&self, turns: u8, bounds: [u32; 4]) -> Result<CropRevision> {
        let [l, t, r, b] = bounds;
        let [pw, ph] = self.dimensions(turns);
        ensure!(l < r && t < b && r <= pw && b <= ph, "裁切范围不正确");
        let [x, y, w, h] = self.frame(turns);
        let (sx, sy) = (w / pw as f32, h / ph as f32);
        let rect = [
            x + l as f32 * sx,
            y + t as f32 * sy,
            (r - l) as f32 * sx,
            (b - t) as f32 * sy,
        ];
        ensure!(rect[2] >= 1. && rect[3] >= 1., "保留区域太小，请扩大选框");
        let (ox, oy, ow, oh) = match turns % 4 {
            1 => (t, pw - r, b - t, r - l),
            2 => (pw - r, ph - b, r - l, b - t),
            3 => (ph - b, l, b - t, r - l),
            _ => (l, t, r - l, b - t),
        };
        let data = imageops::crop_imm(&self.pixels, ox, oy, ow, oh).to_image();
        let mut output = rotate(data, (turns % 4 + 4 - self.turns) % 4);
        if self.flipped {
            imageops::flip_vertical_in_place(&mut output);
        }
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes).write_image(
            output.as_raw(),
            output.width(),
            output.height(),
            image::ExtendedColorType::Rgba8,
        )?;
        drop(output);
        self.input.replace_pixels(rect, bytes.into())
    }
}

impl CropRevision {
    /// Render the very bytes that will be committed, with the same visible
    /// page rotation. Cap both axes so a long banner stays inexpensive.
    pub fn preview(&self) -> Result<([usize; 2], Vec<u8>)> {
        let mut doc = Pdf::read(&self.bytes)?;
        let page = doc
            .pages
            .get_mut(self.ordinal)
            .context("无法预览图片所在页")?;
        page.turns = self.turns;
        page.notes = self.notes.to_vec();
        let [w, h] = page.size();
        let width = (1440. * (w / h).min(1.)).round().max(1.) as usize;
        page.render(width)
    }

    pub fn apply(self, d: &mut Pdf) -> Result<Id> {
        let previous = d.pages.get(self.index).context("原页面已移除")?;
        ensure!(
            d.editable()
                && previous.copyable()
                && previous.ordinal() == self.ordinal
                && previous.turns == self.turns
                && previous.source_bytes()? == self.original.as_ref(),
            "文档已变化，请重新选择图片"
        );
        let next = transaction::reopen(self.bytes)?;
        ensure!(
            next.editable()
                && next.pages.len() == previous.src.count
                && next.pages[self.ordinal].copyable(),
            "页面或权限与原稿不一致"
        );
        let mut page = next.pages[self.ordinal].clone();
        page.turns = previous.turns;
        page.notes = previous.notes.clone();
        page.preserve_content = true;
        page.merged = previous.merged;
        ensure!(
            page.size() == previous.size(),
            "处理图片后页面尺寸变化，已保留原稿"
        );
        let old = previous.src.clone();
        for other in &mut d.pages {
            if Rc::ptr_eq(&other.src, &old) && other.ordinal() != self.ordinal {
                other.src = next.pages[other.ordinal()].src.clone();
            }
        }
        d.pages[self.index] = page;
        Ok(self.id)
    }
}
