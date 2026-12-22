//! Common OfficeArt record framing used by binary Word and PowerPoint.
use super::*;
use crate::Picture;

#[derive(Clone, Copy)]
pub(super) struct Record<'a> {
    pub kind: usize,
    pub instance: usize,
    pub data: &'a [u8],
}
impl<'a> Record<'a> {
    pub fn at(bytes: &'a [u8], offset: usize) -> Result<Self> {
        let size = dword(bytes, offset + 4)?;
        Ok(Self {
            kind: word(bytes, offset + 2)?,
            instance: word(bytes, offset)? >> 4,
            data: slice(bytes, offset + 8, size)?,
        })
    }
    pub fn expect(self, kind: usize) -> Result<Self> {
        ensure!(self.kind == kind, "Office 记录类型错误（期望 {kind:#x}）");
        Ok(self)
    }
    pub fn children(self) -> Records<'a> {
        Records(self.data)
    }
    pub fn picture(self) -> Result<Picture> {
        ensure!(
            matches!(self.kind, 0xf01d | 0xf01e | 0xf02a),
            "不支持的内嵌图片类型"
        );
        // A second UID, when present, is signalled by the low instance bit.
        let payload = self
            .data
            .get(if self.instance & 1 == 0 { 17 } else { 33 }..)
            .context("图片数据不完整")?;
        ensure!(
            payload.len() < 32 * 1024 * 1024
                && (payload.starts_with(b"\x89PNG\r\n\x1a\n")
                    || payload.starts_with(&[0xff, 0xd8])),
            "图片格式或大小不支持"
        );
        Picture::from_bytes(payload.to_vec())
    }
}
pub(super) struct Records<'a>(pub &'a [u8]);
impl<'a> Iterator for Records<'a> {
    type Item = Result<Record<'a>>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        let record = Record::at(self.0, 0);
        self.0 = match &record {
            Ok(r) => &self.0[8 + r.data.len()..],
            Err(_) => &[],
        };
        Some(record)
    }
}
// OfficeArt BStore positions are 1-based. An unsupported image must leave
// its slot in place, or subsequent shapes will display the wrong pictures.
pub(super) fn images(dgg: Record<'_>, bytes: &[u8]) -> Result<Vec<Option<Picture>>> {
    let mut result = vec![None];
    let mut total = 0;
    dgg.expect(0xf000)?;
    for child in dgg.children() {
        let child = child?;
        if child.kind != 0xf001 {
            continue;
        }
        for entry in child.children() {
            let entry = entry?.expect(0xf007)?;
            let offset = dword(entry.data, 28)?;
            let record = if offset == 0xffffffff || bytes.is_empty() {
                Record::at(entry.data, 36 + byte(entry.data, 33)? as usize)
            } else {
                Record::at(bytes, offset)
            };
            let pic = if let Ok(r) = record {
                total += r.data.len();
                ensure!(total <= LIMIT, "Office 图片数据过大");
                r.picture().ok()
            } else {
                None
            };
            result.push(pic);
            ensure!(result.len() <= 65536, "Office 图片过多");
        }
    }
    Ok(result)
}
