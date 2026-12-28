//! Page-tree inheritance and PDF user space ↔ the rotated, cropped canvas.
use anyhow::{Context, Result, bail, ensure};
use lopdf::{Document, LoadOptions, Object, ObjectId};

pub(super) fn open(bytes: &[u8]) -> Result<Document> {
    let doc = Document::load_mem_with_options(
        bytes,
        LoadOptions {
            strict: true,
            ..LoadOptions::with_max_decompressed_size(64 * 1024 * 1024)
        },
    )
    .context("PDF 结构无法可靠解析，已暂停内容编辑")?;
    ensure!(
        !doc.is_encrypted() && doc.encryption_state.is_none(),
        "已加密的 PDF 无法编辑正文"
    );
    ensure!(doc.max_id < u32::MAX - 100_000, "PDF 对象编号超出安全范围");
    // A normal save would invalidate a signature, including a certification
    // signature on a document that allows ordinary commenting.
    let signed = doc.objects.values().any(|object| {
        let Ok(d) = object.as_dict() else {
            return false;
        };
        d.has(b"ByteRange") && d.has(b"Contents")
            || matches!(
                d.get(b"Type").and_then(Object::as_name),
                Ok(b"Sig" | b"DocTimeStamp")
            )
    });
    ensure!(!signed, "修改正文会使现有数字签名失效，已停用内容编辑");
    Ok(doc)
}

#[derive(Clone, Copy, Debug)]
pub struct Space {
    pub crop: [f32; 4],
    pub rotation: i32,
}

pub(super) fn box_of(doc: &Document, value: &Object) -> Result<[f32; 4]> {
    let raw = doc.dereference(value)?.1.as_array()?;
    ensure!(raw.len() == 4, "PDF 页面范围无效");
    let mut values = [0.; 4];
    for (v, obj) in values.iter_mut().zip(raw) {
        *v = doc.dereference(obj)?.1.as_float()?;
        ensure!(v.is_finite(), "PDF 页面坐标无效");
    }
    let [a, b, c, d] = values;
    Ok([a.min(c), b.min(d), a.max(c), b.max(d)])
}

impl Space {
    pub(super) fn read(doc: &Document, page: ObjectId, turns: i32) -> Result<Self> {
        let mut media = None;
        let mut crop = None;
        let mut rotation = None;
        let mut node = page;
        let mut path = Vec::new();
        loop {
            ensure!(
                path.len() < 128 && !path.contains(&node),
                "PDF 页面树存在循环或过深"
            );
            path.push(node);
            let d = doc.get_dictionary(node)?;
            if media.is_none()
                && let Ok(raw) = d.get(b"MediaBox")
            {
                media = Some(box_of(doc, raw)?);
            }
            if crop.is_none()
                && let Ok(raw) = d.get(b"CropBox")
            {
                crop = Some(box_of(doc, raw)?);
            }
            if rotation.is_none()
                && let Ok(raw) = d.get(b"Rotate")
            {
                rotation = Some(doc.dereference(raw)?.1.as_i64()?.rem_euclid(360) as i32);
            }
            let Ok(parent) = d.get(b"Parent") else { break };
            node = parent.as_reference().context("PDF 页面树缺少有效父节点")?;
        }
        let [x0, y0, x1, y1] = media.context("找不到 PDF 页面尺寸")?;
        let [a, b, c, d] = crop.unwrap_or([x0, y0, x1, y1]);
        let space = Self {
            crop: [a.max(x0), b.max(y0), c.min(x1), d.min(y1)],
            rotation: (rotation.unwrap_or(0) + turns * 90).rem_euclid(360),
        };
        if space.rotation % 90 != 0 {
            bail!("暂不支持此 PDF 页面的旋转角度");
        }
        ensure!(
            space.size().iter().all(|s| (1.0..=50000.).contains(s)),
            "PDF 页面尺寸无效"
        );
        Ok(space)
    }

    pub fn size(self) -> [f32; 2] {
        let [l, b, r, t] = self.crop;
        if self.rotation % 180 == 0 {
            [r - l, t - b]
        } else {
            [t - b, r - l]
        }
    }
    pub fn to_view(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [l, b, r, t] = self.crop;
        match self.rotation {
            90 => [y - b, x - l],
            180 => [r - x, y - b],
            270 => [t - y, r - x],
            _ => [x - l, t - y],
        }
    }
    pub fn to_pdf(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [l, b, r, t] = self.crop;
        match self.rotation {
            90 => [l + y, b + x],
            180 => [r - x, b + y],
            270 => [r - y, t - x],
            _ => [l + x, t - y],
        }
    }
}

pub(super) fn write(mut doc: Document) -> Result<Vec<u8>> {
    // This is a full rewrite. Incremental trailer offsets point into the
    // old file. Never carry obsolete objects across content revisions.
    for key in [b"Prev".as_slice(), b"XRefStm"] {
        doc.trailer.remove(key);
    }
    doc.prune_objects();
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).context("无法写入 PDF 内容")?;
    ensure!(
        bytes.len() <= 256 * 1024 * 1024,
        "编辑后的 PDF 超过 256 MiB，请先提取需要的页面"
    );
    Ok(bytes)
}
