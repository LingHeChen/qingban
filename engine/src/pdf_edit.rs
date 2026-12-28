//! Object-level PDF editing shared by PDFKit and PDFium. The reader and
//! print paths continue to use the native PDF. Editing and comparison can
//! inspect original page streams without rasterising the source document.
mod assembly;
mod bookmark;
pub use bookmark::{BookmarkChange, BookmarkInput, BookmarkRevision};
mod crop;
pub use crop::{CropImage, CropInput, CropRevision};
mod decoration;
pub use decoration::{DecorationInput, DecorationKind, PageDecoration};
mod extract;
mod raster;
pub use PageFiles as SplitOutput;
pub use raster::{ImageExport, ImagePreview, ImageRenderer, PreviewTile};
mod forms;
pub use forms::{
    Form, FormField, FormInput, FormKind, FormValue, FormWidget, PdfRevision,
    PdfRevision as FormRevision,
};
mod layout;
pub use layout::LayoutIssue;
mod markup;
pub use markup::TextMark;
mod merge;
pub use merge::{MergeDocument, MergeInput, MergeRevision};
pub(crate) mod navigation;
pub use navigation::{Bookmark, LinkTarget, Outline};
mod objects;
mod original;
mod original_image;
mod page;
mod paragraph;
mod preview;
pub use preview::{PreviewPage, PreviewSource, TextMetrics};
mod review;
pub use review::{Review, ReviewKind, ReviewList, ReviewValue};
mod search;
mod selection;
pub use selection::PageText;
pub(crate) const MAX_SELECTION_UNITS: usize = 128 * 1024;
mod transaction;
pub use transaction::EditPage;
mod trim;
pub use trim::{PageTrim, PageTrimInput, PageTrimPreview, PageTrimRevision};

use crate::native::{Page, Pdf};
use anyhow::{Context, Result, bail, ensure};
use lopdf::{Document, ObjectId};
pub use page::Space;
pub use search::{ReplaceReport, ReplaceScope, SearchHit, SearchResults, SearchSource};
use serde::{Deserialize, Serialize};
use std::{cell::OnceCell, rc::Rc, sync::Arc};

/// Temporary page exports are published as a single folder only after every
/// file has finished. Dropping this value removes an incomplete or cancelled set.
pub struct PageFiles {
    stage: tempfile::TempDir,
    suffix: &'static str,
}

impl PageFiles {
    pub fn publish(self, name: &str) -> Result<std::path::PathBuf> {
        crate::export::publish_folder(self.stage, name, self.suffix)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    New,
    Original(usize),
    /// Virtual selection of consecutive original lines. It is expanded
    /// into ordinary source edits inside a single validated transaction.
    Paragraph {
        first: usize,
        last: usize,
    },
    OriginalImage(usize),
    Added(u64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Typeface {
    #[default]
    Auto,
    Sans,
    Serif,
    Mono,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub face: Typeface,
    pub bold: bool,
    pub italic: bool,
    pub align: TextAlign,
    /// Line height, expressed as a percentage of the point size.
    pub leading: u16,
    /// Small horizontal corrections for a substitute font in a fixed column.
    pub width_per_mille: u16,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            face: Typeface::Auto,
            bold: false,
            italic: false,
            align: TextAlign::Left,
            leading: 125,
            width_per_mille: 1000,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    Image(Arc<[u8]>),
    /// A reference to a placed source image. Moving it keeps its native bytes.
    EmbeddedImage {
        width: u32,
        height: u32,
    },
    Highlight,
    Underline,
    Strike,
    Rectangle,
    /// Start and end, relative to the bounding box.
    Arrow([[f32; 2]; 2]),
    /// Points relative to the bounding box.
    Ink(Vec<[f32; 2]>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Id,
    /// Left, top, width, height in visible page points, independent of zoom.
    pub rect: [f32; 4],
    pub content: Content,
    /// sRGB, 0xRRGGBB.
    pub color: u32,
    /// Text size or stroke weight, in points.
    pub size: f32,
    pub style: TextStyle,
}

/// Do not duplicate decoded image data or text lists in undo snapshots.
#[derive(Default)]
pub(crate) struct Cache {
    objects: OnceCell<Result<Vec<Item>, String>>,
    paragraphs: OnceCell<Vec<Item>>,
    fonts: OnceCell<std::collections::HashMap<usize, String>>,
}

impl Clone for Cache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

pub fn text_size(text: &str, size: f32, width: f32) -> Result<[f32; 2]> {
    text_size_with_style(text, size, width, TextStyle::default())
}

pub fn text_size_with_style(
    text: &str,
    size: f32,
    width: f32,
    style: TextStyle,
) -> Result<[f32; 2]> {
    ensure!(
        text.len() <= 256 * 1024 && !text.contains('\0'),
        "请输入不含空字符且不超过 256 KiB 的文本"
    );
    ensure!(
        (1.0..=2048.).contains(&size) && (0.1..=50000.).contains(&width),
        "文字大小或宽度无效"
    );
    ensure!(
        (100..=250).contains(&style.leading),
        "行距应在 100% 至 250% 之间"
    );
    objects::text_size_with_style(text, size, width, style)
}

impl Item {
    fn check(&self, space: Space) -> Result<()> {
        let [x, y, w, h] = self.rect;
        let [pw, ph] = space.size();
        ensure!(
            self.rect.iter().all(|v| v.is_finite())
                && w >= 0.1
                && h >= 0.1
                && x >= -0.01
                && y >= -0.01
                && x + w <= pw + 0.02
                && y + h <= ph + 0.02,
            "对象超出了页面，请缩小或调整位置"
        );
        ensure!(
            self.size.is_finite() && self.color <= 0xffffff,
            "对象样式无效"
        );
        let path = |points: &[[f32; 2]]| {
            (2..=65_536).contains(&points.len())
                && points
                    .iter()
                    .flatten()
                    .all(|v| (-0.0001..=1.0001).contains(v))
        };
        match &self.content {
            Content::Text(t) => {
                ensure!(
                    !t.trim().is_empty() && t.len() <= 256 * 1024 && !t.contains('\0'),
                    "文字为空、过长或含有空字符"
                );
                ensure!((1.0..=2048.).contains(&self.size), "文字大小无效");
                ensure!(
                    (980..=1000).contains(&self.style.width_per_mille),
                    "无效的字宽"
                );
                ensure!(
                    (100..=250).contains(&self.style.leading),
                    "行距应在 100% 至 250% 之间"
                );
            }
            Content::EmbeddedImage { width, height } => ensure!(
                matches!(self.id, Id::OriginalImage(_)) && *width > 0 && *height > 0,
                "原图信息无效"
            ),
            Content::Image(data) => ensure!(
                !data.is_empty() && data.len() <= 64 * 1024 * 1024,
                "请选择大小不超过 64 MiB 的图片"
            ),
            Content::Arrow(ends) => ensure!(path(ends), "箭头坐标无效"),
            Content::Ink(points) => ensure!(path(points), "笔迹坐标无效或过长"),
            _ => {}
        }
        Ok(())
    }
}

struct Change {
    matched: Option<Arc<Item>>,
    id: Option<Id>,
    after: Option<Item>,
}

/// This does not create an editing transaction. The caller has already
/// checked copy permissions and matched the displayed page to this source.
pub(crate) fn comparison_objects(doc: &Document, page: ObjectId, turns: i32) -> Result<Vec<Item>> {
    let space = Space::read(doc, page, turns)?;
    let mut items = original::scan(doc, page, space).unwrap_or_default();
    items.extend(original_image::scan(doc, page, space).unwrap_or_default());
    items.extend(objects::scan(doc, page, space).unwrap_or_default());
    Ok(items)
}

struct Parsed {
    doc: Document,
    page: ObjectId,
    space: Space,
}

impl Parsed {
    fn open(source: &Page) -> Result<Self> {
        ensure!(source.copyable(), "此 PDF 限制读取或编辑正文");
        let doc = page::open(source.source_bytes()?)?;
        let mut pages = doc.page_iter().take(source.src.count + 1);
        let page = pages
            .nth(source.ordinal())
            .context("找不到对应的 PDF 页面")?;
        ensure!(
            pages.count() + source.ordinal() + 1 == source.src.count,
            "PDF 页数与原文件不一致，已停止编辑"
        );
        let space = Space::read(&doc, page, source.turns)?;
        ensure!(
            space
                .size()
                .iter()
                .zip(source.size())
                .all(|(a, b)| (*a - b).abs() < 0.5),
            "页面显示与编辑尺寸不一致，已停止编辑"
        );
        Ok(Self { doc, page, space })
    }

    fn scan(&self, require_original: bool, cache: Option<&Cache>) -> Result<Vec<Item>> {
        // Unrecognised text programs are never rewritten. The isolated
        // drawing layer can still be edited, e.g. on an image-only scan.
        let mut items = match original::scan_with_fonts(&self.doc, self.page, self.space, cache) {
            Ok(items) => items,
            Err(error) if require_original => return Err(error),
            Err(_) => Vec::new(),
        };
        items.extend(original_image::scan(&self.doc, self.page, self.space).unwrap_or_default());
        items.extend(objects::scan(&self.doc, self.page, self.space)?);
        Ok(items)
    }

    fn scan_text(&self, require_original: bool) -> Result<Vec<Item>> {
        let mut items = match original::scan(&self.doc, self.page, self.space) {
            Err(_) if !require_original => Vec::new(),
            result => result?,
        };
        // The scan only reads placement metadata, not image pixels. A
        // replacement should not grow over an adjacent photo or logo.
        items.extend(original_image::scan(&self.doc, self.page, self.space).unwrap_or_default());
        items.extend(objects::scan_text(&self.doc, self.page, self.space)?);
        Ok(items)
    }

    fn modify(&mut self, items: &[Item], changes: &mut [Change]) -> Result<()> {
        use std::collections::HashMap;
        let by_id: HashMap<_, _> = items.iter().map(|it| (it.id, it)).collect();
        let mut originals = HashMap::new();
        for Change { id, after, matched } in changes.iter_mut() {
            let before = id
                .map(|key| {
                    by_id
                        .get(&key)
                        .copied()
                        .context("所选对象已变化，请重新选择")
                })
                .transpose()?;
            if let Some(expected) = matched {
                ensure!(before == Some(expected.as_ref()), "内容已变化，请重新查找");
            }
            if let Some(new) = after.as_mut() {
                ensure!(
                    new.id == id.unwrap_or(Id::New),
                    "编辑对象不匹配，请重新选择"
                );
                if let Content::Text(s) = &mut new.content
                    && s.contains('\r')
                {
                    *s = s.replace("\r\n", "\n").replace('\r', "\n");
                }
                new.check(self.space)?;
            } else {
                ensure!(before.is_some(), "请先输入文字或选择对象");
            }
            if let Some(old) = before {
                match old.id {
                    Id::OriginalImage(_) => {
                        ensure!(
                            after.as_ref().is_none_or(|it| matches!(
                                it.content,
                                Content::Image(_) | Content::EmbeddedImage { .. }
                            )),
                            "请选择图片进行替换"
                        );
                        original_image::change(
                            &mut self.doc,
                            self.page,
                            self.space,
                            old,
                            after.as_ref(),
                        )?;
                    }
                    Id::Original(_) => {
                        ensure!(
                            after
                                .as_ref()
                                .is_none_or(|it| matches!(it.content, Content::Text(_))),
                            "原文字只能修改为文字"
                        );
                        originals.insert(old.id, (old, after.as_ref()));
                    }
                    Id::Added(_) => {
                        if let Some(new) = after.as_mut()
                            && matches!(old.content, Content::Text(_))
                        {
                            layout::fit(old, new, None, self.space)?;
                        }
                    }
                    Id::New | Id::Paragraph { .. } => bail!("无效的 PDF 内容编号"),
                }
            }
        }
        let fallback =
            original::change_many(&mut self.doc, self.page, self.space, &originals, items)?;
        let mut last = None;
        let mut layers = Vec::new();
        for Change { id, after, .. } in changes.iter_mut() {
            let mut prior = id.and_then(|key| by_id.get(&key).copied());
            if let Some(old) = prior {
                match old.id {
                    Id::OriginalImage(_) => continue,
                    Id::Original(_) => {
                        let Some(&baseline) = fallback.get(&old.id) else {
                            continue;
                        };
                        let new = after.as_mut().context("无法删除这段文字")?;
                        layout::fit(old, new, Some(baseline), self.space)?;
                        prior = None;
                    }
                    _ => {}
                }
            }
            if prior.is_none()
                && let Some(new) = after.as_mut()
            {
                let id = match last {
                    Some(id) => id,
                    None => objects::last_id(&self.doc, self.page)?,
                }
                .checked_add(1)
                .context("页面对象编号已满")?;
                new.id = Id::Added(id);
                last = Some(id);
            }
            layers.push((prior, after.as_ref()));
        }
        objects::change_many(&mut self.doc, self.page, self.space, &layers)
    }
}

pub(crate) fn has_objects(data: &[u8]) -> bool {
    memchr::memmem::find(data, b"/QBEditLayer").is_some()
        || memchr::memmem::find(data, b"/QBDecoration").is_some()
        || trim::marked(data)
}

/// Native writers for rotations and notes may bypass the content editor.
/// A signed document must be read-only there too. Only parse candidates,
/// since ordinary PDFs can be opened without loading their entire object tree.
pub(crate) fn signed_or_unreadable(data: &[u8]) -> bool {
    memchr::memmem::find(data, b"/ByteRange").is_some() && page::open(data).is_err()
}

impl Page {
    /// The immutable PDF source and pending annotations remain available.
    pub fn release_edit_cache(&mut self) {
        self.items = Cache::default();
    }

    pub(crate) fn ordinal(&self) -> usize {
        #[cfg(windows)]
        {
            self.index as usize
        }
        #[cfg(target_os = "macos")]
        {
            self.index
        }
    }
}

impl Pdf {
    /// Lazily enumerate the visible page. Ordinary reading and thumbnail
    /// rendering never instantiate the editing parser.
    pub fn items(&self, index: usize) -> Result<&[Item]> {
        let p = self.pages.get(index).context("找不到此页")?;
        let result = p.items.objects.get_or_init(|| {
            let load = || -> Result<Vec<Item>> {
                ensure!(self.editable(), "此 PDF 限制编辑");
                Parsed::open(p)?.scan(false, Some(&p.items))
            };
            load().map_err(|error| format!("{error:#}"))
        });
        match result {
            Ok(items) => Ok(items),
            Err(message) => bail!("{message}"),
        }
    }

    /// PDF BaseFont of the selected source line, or the first line of a
    /// paragraph. New embedded text uses style settings instead.
    pub fn source_font(&self, index: usize, id: Id) -> Option<&str> {
        let (Id::Original(first) | Id::Paragraph { first, .. }) = id else {
            return None;
        };
        self.items(index).ok()?;
        self.pages
            .get(index)?
            .items
            .fonts
            .get()?
            .get(&first)
            .map(String::as_str)
    }

    /// Apply one atomic edit. Pending rotations, annotations, page order and
    /// copies are view state; never bake them into the source of another page.
    pub fn apply_item(
        &mut self,
        index: usize,
        id: Option<Id>,
        after: Option<Item>,
    ) -> Result<Option<Id>> {
        let mut changes = [(
            index,
            vec![Change {
                id,
                after,
                matched: None,
            }],
        )];
        self.transaction(&mut changes, false)?;
        Ok(changes[0].1[0].after.as_ref().map(|item| item.id))
    }

    /// Limit memory held by the editor's immutable document snapshots.
    pub fn history_limit(&self) -> usize {
        let bytes = self
            .pages
            .iter()
            .map(|p| p.src.len)
            .max()
            .unwrap_or(1)
            .max(1);
        let upper = if self.pages.len() > 2000 { 8 } else { 60 };
        (160 * 1024 * 1024 / bytes).clamp(2, upper)
    }
}
