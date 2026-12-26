//! The PDF image is the source of truth. No extra image copy or pathname is
//! stored in the editing metadata. Preserve native JPEG and PNG transparency.
use super::*;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
};
use std::{io::Cursor, sync::Arc};

const MAX_PIXELS: u64 = 40_000_000;

fn pixels(width: u32, height: u32) -> Result<usize> {
    let n = u64::from(width) * u64::from(height);
    ensure!(
        (1..=MAX_PIXELS).contains(&n),
        "PDF 图片尺寸不正确或图片过大"
    );
    Ok(n as usize)
}

fn image_dict(w: u32, h: u32, mono: bool) -> Dictionary {
    dictionary! {
        "Type" => "XObject", "Subtype" => "Image",
        "Width" => w, "Height" => h, "BitsPerComponent" => 8,
        "ColorSpace" => if mono { "DeviceGray" } else { "DeviceRGB" },
    }
}

fn bitmap(doc: &mut Document, mut dict: Dictionary, data: Vec<u8>) -> ObjectId {
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&data, 3);
    let bytes = if compressed.len() < data.len() {
        dict.set("Filter", "FlateDecode");
        compressed
    } else {
        data
    };
    doc.add_object(Stream::new(dict, bytes))
}

pub(in crate::pdf_edit) fn embed(doc: &mut Document, data: &[u8]) -> Result<ObjectId> {
    let reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let jpeg = reader.format() == Some(ImageFormat::Jpeg);
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    let count = pixels(w, h)?;
    let original = decoder.original_color_type();
    let image = DynamicImage::from_decoder(decoder)?;
    if jpeg && matches!(original, ExtendedColorType::Rgb8 | ExtendedColorType::L8) {
        let mut dictionary = image_dict(w, h, original == ExtendedColorType::L8);
        dictionary.set("Filter", "DCTDecode");
        return Ok(doc.add_object(Stream::new(dictionary, data.to_vec())));
    }
    let mut dict = image_dict(w, h, false);
    if !image.color().has_alpha() {
        return Ok(bitmap(doc, dict, image.into_rgb8().into_raw()));
    }
    let mut color = Vec::with_capacity(count * 3);
    let mut mask = Vec::with_capacity(count);
    for c in image.into_rgba8().pixels() {
        color.extend_from_slice(&c.0[..3]);
        mask.push(c[3]);
    }
    if mask.iter().any(|&a| a != 255) {
        transparency(doc);
        let mask = bitmap(doc, image_dict(w, h, true), mask);
        dict.set("SMask", mask);
    }
    Ok(bitmap(doc, dict, color))
}

fn dimensions(image: &Stream) -> Result<(u32, u32)> {
    let d = &image.dict;
    ensure!(
        d.get(b"Subtype")?.as_name()? == b"Image" && d.get(b"BitsPerComponent")?.as_i64()? == 8,
        "PDF 图片格式已变化，无法继续编辑"
    );
    Ok((
        u32::try_from(d.get(b"Width")?.as_i64()?)?,
        u32::try_from(d.get(b"Height")?.as_i64()?)?,
    ))
}

pub(super) fn read(doc: &Document, form: &Stream, budget: &mut usize) -> Result<Arc<[u8]>> {
    let res = form.dict.get_deref(b"Resources", doc)?.as_dict()?;
    let objects = res.get_deref(b"XObject", doc)?.as_dict()?;
    let image = objects.get_deref(b"Im", doc)?.as_stream()?;
    let (w, h) = dimensions(image)?;
    let count = pixels(w, h)?;
    let cost = (count * 4).max(image.content.len());
    ensure!(*budget >= cost, "当前页面的图片总尺寸太大");
    *budget -= cost;
    if image
        .dict
        .get(b"Filter")
        .and_then(Object::as_name)
        .is_ok_and(|f| f == b"DCTDecode")
    {
        ensure!(image.content.len() <= 64 * 1024 * 1024, "PDF 图片过大");
        let dims = ImageReader::with_format(Cursor::new(&image.content), ImageFormat::Jpeg)
            .into_dimensions()?;
        ensure!(dims == (w, h), "PDF 图片尺寸与内容不一致");
        return Ok(Arc::from(image.content.as_slice()));
    }
    ensure!(
        image.dict.get(b"ColorSpace")?.as_name()? == b"DeviceRGB",
        "PDF 图片色彩格式已变化"
    );
    let rgb = image.get_plain_content_with_limit(count * 3)?;
    ensure!(rgb.len() == count * 3, "无法读取完整的 PDF 图片");
    let (bytes, color) = if image.dict.has(b"SMask") {
        let mask = image.dict.get_deref(b"SMask", doc)?.as_stream()?;
        ensure!(dimensions(mask)? == (w, h), "PDF 图片透明通道尺寸不符");
        let alpha = mask.get_plain_content_with_limit(count)?;
        ensure!(alpha.len() == count, "PDF 图片透明通道不完整");
        let mut rgba = Vec::with_capacity(count * 4);
        for (pixel, a) in rgb.chunks_exact(3).zip(alpha) {
            rgba.extend_from_slice(pixel);
            rgba.push(a);
        }
        (rgba, ExtendedColorType::Rgba8)
    } else {
        (rgb, ExtendedColorType::Rgb8)
    };
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&bytes, w, h, color)?;
    Ok(png.into())
}
