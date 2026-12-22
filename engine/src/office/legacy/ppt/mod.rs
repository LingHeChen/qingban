//! PowerPoint 97–2003. Walk the edit chain newest first: scanning the
//! PowerPoint Document stream linearly would also resurrect deleted slides.
mod drawing;
mod text;
use super::*;
use crate::{
    Align, Style,
    office::slides::{Deck, Geometry, Shape, Slide},
};
use art::Record;
use std::collections::{BTreeMap, BTreeSet};

struct Directory<'a> {
    stream: &'a [u8],
    offsets: BTreeMap<usize, usize>,
    root: usize,
}
impl<'a> Directory<'a> {
    fn load(current: &[u8], stream: &'a [u8], progress: &LoadProgress) -> Result<Self> {
        let current = Record::at(current, 0)?.expect(0xff6)?.data;
        ensure!(
            dword(current, 4)? == 0xe391c05f,
            "PPT 已加密或版本不受支持，请先解除密码保护"
        );
        let mut pos = dword(current, 8)?;
        let mut dir = Self {
            stream,
            offsets: BTreeMap::new(),
            root: 0,
        };
        let mut seen = BTreeSet::new();
        let mut total = 0;
        while pos != 0 {
            progress.check()?;
            ensure!(
                seen.insert(pos) && seen.len() <= 4096,
                "PPT 编辑历史索引无效"
            );
            let edit = Record::at(stream, pos)?.expect(0xff5)?.data;
            ensure!(
                edit.len() < 32 || dword(edit, 28)? == 0,
                "暂不支持加密 PPT，请先解除密码保护"
            );
            if seen.len() == 1 {
                dir.root = dword(edit, 16)?;
            }
            let mut block = Record::at(stream, dword(edit, 12)?)?.expect(0x1772)?.data;
            while !block.is_empty() {
                let entry = dword(block, 0)?;
                let count = entry >> 20;
                let id = entry & 0xfffff;
                total += count;
                ensure!(count > 0 && total <= 1_000_000, "PPT 对象索引过大或损坏");
                for i in 0..count {
                    let offset = dword(block, 4 + 4 * i)?;
                    dir.offsets.entry(id + i).or_insert(offset);
                }
                block = &block[4 + count * 4..];
            }
            pos = dword(edit, 8)?;
        }
        Ok(dir)
    }
    fn get(&self, id: usize, kind: usize) -> Result<Record<'a>> {
        let offset = *self.offsets.get(&id).context("PPT 缺少目录引用的对象")?;
        Record::at(self.stream, offset)?.expect(kind)
    }
}

#[derive(Default)]
struct Page<'a> {
    id: usize,
    slide_id: usize,
    outline: Vec<text::Block<'a>>,
}
fn pages(list: Record<'_>) -> Result<Vec<Page<'_>>> {
    let mut slides = Vec::<Page<'_>>::new();
    let mut seen = BTreeSet::new();
    for child in list.children() {
        let child = child?;
        match child.kind {
            0x3f3 => {
                let id = dword(child.data, 0)?;
                ensure!(
                    slides.len() < 4096 && seen.insert(id),
                    "PPT 页数过多或索引重复"
                );
                slides.push(Page {
                    id,
                    slide_id: dword(child.data, 12)?,
                    ..Default::default()
                });
            }
            0xf9f => {
                if let Some(page) = slides.last_mut() {
                    ensure!(page.outline.len() < 8192, "幻灯片文本过多");
                    page.outline.push(text::Block::new(child.data)?);
                }
            }
            _ => {
                if let Some(block) = slides.last_mut().and_then(|p| p.outline.last_mut()) {
                    block.accept(child)?;
                }
            }
        }
    }
    Ok(slides)
}

fn blank(width: usize, height: usize) -> Result<Deck> {
    ensure!(
        (480..=48000).contains(&width) && (480..=48000).contains(&height),
        "PPT 页面尺寸超出范围"
    );
    let pkg = Package::new(Kind::Slides.template().to_vec())?;
    let part = "ppt/presentation.xml";
    let xml = pkg.xml(part)?;
    let doc = roxmltree::Document::parse(&xml)?;
    let size = crate::office::child(doc.root_element(), "sldSz").context("缺少演示页面尺寸")?;
    let replacement = format!(
        r#"<p:sldSz cx="{}" cy="{}" type="custom"/>"#,
        width * 12700 / 8,
        height * 12700 / 8
    );
    let xml = crate::office::patch(&xml, vec![(size.range(), replacement)])?;
    let mut deck = Deck::read(Package::new(
        pkg.save(Changes::from([(part.into(), xml.into_bytes())]))?,
    )?)?;
    deck.slides.clear();
    Ok(deck)
}

pub(super) fn convert(reader: &mut Reader<'_>) -> Result<Vec<u8>> {
    let current = reader.stream("Current User")?;
    let stream = reader.stream("PowerPoint Document")?;
    let dir = Directory::load(&current, &stream, reader.progress)?;
    let doc = dir.get(dir.root, 0x3e8)?;
    let mut deck = None;
    let mut slides = Vec::new();
    let mut pictures = Vec::new();
    let mut note_pages = Vec::new();
    for child in doc.children() {
        let child = child?;
        match child.kind {
            0x3e9 => deck = Some(blank(dword(child.data, 0)?, dword(child.data, 4)?)?),
            0xff0 if child.instance == 0 => slides = pages(child)?,
            0xff0 if child.instance == 2 => note_pages = pages(child)?,
            0x40b => {
                let data = if reader.ole.is_stream("Pictures") {
                    reader.stream("Pictures")?
                } else {
                    Vec::new()
                };
                for group in child.children() {
                    let group = group?;
                    if group.kind == 0xf000 {
                        pictures = art::images(group, &data)?;
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    let mut deck = deck.context("PPT 缺少页面设置")?;
    ensure!(!slides.is_empty(), "没有可导入的幻灯片");
    let mut budget = LIMIT;
    let mut notes = BTreeMap::new();
    for page in note_pages {
        reader.progress.check()?;
        let content = dir
            .get(page.id, 0x3f0)
            .and_then(|r| text::notes(r, &page, &mut budget));
        match content {
            Ok((id, body)) if !body.is_empty() => {
                notes.insert(id, body);
            }
            Err(_) => reader.warn("部分演讲备注无法还原"),
            _ => {}
        }
    }
    let mut seen = BTreeSet::new();
    for (n, page) in slides.iter().enumerate() {
        reader.progress.report(10 + 70 * n / slides.len())?;
        let src = dir.get(page.id, 0x3ee)?;
        ensure!(seen.insert(src.data.as_ptr()), "PPT 页面引用重复");
        budget = budget
            .checked_sub(src.data.len())
            .context("PPT 页面数据过大")?;
        let mut slide = drawing::slide(
            src,
            page,
            &pictures,
            [deck.width, deck.height],
            &mut budget,
            reader,
        )
        .with_context(|| format!("读取第 {} 页失败", n + 1))?;
        if let Some(note) = notes.remove(&page.slide_id)
            && let Some(dest) = slide.notes_mut()
        {
            *dest = note;
        }
        deck.slides.push(slide);
    }
    deck.bytes()
}
