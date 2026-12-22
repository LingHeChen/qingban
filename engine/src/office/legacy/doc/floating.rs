//! Resolve main-story anchors through the drawing's shape ID and picture
//! index. Map floating pictures to inline drawings at the original character.
use super::*;
use art::Record;
use std::collections::BTreeMap;

fn references(group: Record<'_>, depth: usize, ids: &mut BTreeMap<usize, usize>) -> Result<()> {
    ensure!(depth < 32, "图形组合嵌套过深");
    for child in group.children() {
        let child = child?;
        match child.kind {
            0xf003 => references(child, depth + 1, ids)?,
            0xf004 => {
                let (mut shape, mut pic) = (None, None);
                for record in child.children() {
                    let record = record?;
                    match record.kind {
                        0xf00a => shape = Some(dword(record.data, 0)?),
                        0xf00b => {
                            for prop in slice(record.data, 0, record.instance * 6)?.chunks_exact(6)
                            {
                                if word(prop, 0)? & 0xbfff == 0x104 {
                                    pic = Some(dword(prop, 2)?);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let (Some(shape), Some(pic)) = (shape, pic) {
                    ensure!(ids.len() < 65536, "图片索引过多");
                    ids.insert(shape, pic);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn read(doc: &[u8], table: &[u8]) -> Result<BTreeMap<usize, Picture>> {
    let mut images = BTreeMap::new();
    let anchors = pair(doc, table, 40)?;
    if anchors.is_empty() {
        return Ok(images);
    }
    ensure!(
        anchors.len() % 30 == 4 && anchors.len() / 30 <= 65536,
        "浮动对象索引错误"
    );
    let data = pair(doc, table, 50)?;
    let drawing = Record::at(data, 0)?.expect(0xf000)?;
    let pictures = art::images(drawing, doc)?;
    let mut shape_ids = BTreeMap::new();
    let mut offset = 8 + drawing.data.len();
    // A one-byte label distinguishes main-story drawings from header drawings.
    while offset < data.len() {
        let group = Record::at(data, offset + 1)?.expect(0xf002)?;
        if data[offset] == 0 {
            references(group, 0, &mut shape_ids)?;
        }
        offset += 9 + group.data.len();
    }
    let n = anchors.len() / 30;
    for i in 0..n {
        let cp = dword(anchors, 4 * i)?;
        let entry = slice(anchors, (n + 1) * 4 + i * 26, 26)?;
        let Some(index) = shape_ids.get(&dword(entry, 0)?) else {
            continue;
        };
        let Some(Some(image)) = pictures.get(*index) else {
            continue;
        };
        let mut image = image.clone();
        let dim = |pos| -> Result<f32> {
            let start = dword(entry, pos)? as i32;
            let end = dword(entry, pos + 8)? as i32;
            Ok(start.abs_diff(end) as f32 / 20.)
        };
        let (width, height) = (dim(4)?, dim(8)?);
        if (1.0..=4096.).contains(&width) && (1.0..=4096.).contains(&height) {
            image.width = width;
            image.height = height;
        }
        images.insert(cp, image);
    }
    Ok(images)
}
