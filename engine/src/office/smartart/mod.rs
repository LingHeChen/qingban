//! A SmartArt text outline and its DrawingML presentation. The data graph is
//! authoritative. Office's cached drawing is retained for text-only edits.
//!
//! Host-independent: no slide indices, text runs, spreadsheet cells, GPUI
//! types or host-specific part paths. A host supplies an anchor and a size,
//! then paints the returned vector elements in its own coordinate space.
use super::*;
mod layout;
pub use layout::{Drawing, Element, Geometry};
mod read;
mod write;
mod xml;
pub(super) use read::read;
pub(super) use write::store;

const MAX_NODES: usize = 1024;
const MAX_LEVEL: usize = 32;
const DEFAULT_COLORS: [u32; 6] = [0x176d85, 0x16857c, 0x3966b0, 0x6853a7, 0xa35472, 0x99611e];

// Keep UI labels and the stable serialization keys together. Keys are
// independent of the many localized names found in Office templates.
macro_rules! layouts {
    ($($variant:ident => ($key:literal,$label:literal)),+ $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum SmartLayout { $($variant,)+ }
        impl SmartLayout {
            pub const ALL:[Self; [$(stringify!($variant)),+].len()]=[$(Self::$variant),+];
            pub fn label(self) -> &'static str {match self {$(Self::$variant=>$label,)+}}
            fn key(self) -> &'static str {match self {$(Self::$variant=>$key,)+}}
        }
    };
}
layouts! {
    List=>("list","列表"),
    Blocks=>("blocks","基本块列表"),
    BlockList=>("blocklist","垂直块列表"),
    Columns=>("columns","水平项目列表"),
    Cards=>("cards","分组卡片"),
    PictureStrip=>("pictures","图片列表"),
    Process=>("process","水平流程"),
    Chevron=>("chevron","连续箭头"),
    VerticalProcess=>("vertical","垂直流程"),
    Continuous=>("continuous","连续块流程"),
    Increasing=>("increasing","递增箭头流程"),
    Cycle=>("cycle","循环"),
    Bidirectional=>("bidirectional","双向循环"),
    Inward=>("inward","向心箭头"),
    Hierarchy=>("hierarchy","组织结构"),
    HorizontalTree=>("horizontal","水平层次"),
    Matrix=>("matrix","矩阵"),
    CycleMatrix=>("cyclematrix","循环矩阵"),
    Pyramid=>("pyramid","金字塔"),
    Venn=>("venn","维恩图"),
    Radial=>("radial","射线关系"),
    TableList=>("tablelist","表格列表"),
    BoxList=>("boxlist","垂直框列表"),
    PictureCaption=>("picturecaption","图片题注列表"),
    PictureBlocks=>("pictureblocks","垂直图片块"),
    AccentProcess=>("accentprocess","强调流程"),
    BlockHierarchy=>("blockhierarchy","分层块组织图"),
    LevelHierarchy=>("levelhierarchy","多级层次列表"),
}
impl SmartLayout {
    pub fn pictures(self) -> bool {
        matches!(
            self,
            Self::PictureStrip | Self::PictureCaption | Self::PictureBlocks
        )
    }
    pub fn tree(self) -> bool {
        matches!(self, Self::Hierarchy | Self::HorizontalTree)
    }
}

use super::drawingml::Image;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmartNode {
    pub text: String,
    pub level: usize,
    pub color: Option<u32>,
    pub assistant: bool,
    image: Option<Image>,
}
impl SmartNode {
    pub fn new(text: impl Into<String>, level: usize) -> Self {
        Self {
            text: text.into(),
            level,
            color: None,
            assistant: false,
            image: None,
        }
    }
    pub fn picture(&self) -> Option<&crate::Picture> {
        self.image.as_ref().map(|img| &img.0)
    }
    pub fn set_picture(&mut self, picture: Option<crate::Picture>) {
        self.image = picture.map(Image);
    }
}
#[derive(Clone)]
pub struct SmartArt {
    pub nodes: Vec<SmartNode>,
    pub layout: SmartLayout,
    pub palette: [u32; 6],
    pub font_size: f32,
    pub reverse: bool,
    pub background: Option<u32>,
    source: Option<Arc<Original>>,
}
struct Original {
    parts: [String; 4],
    drawing: Option<String>,
    ids: Vec<String>,
    base: SmartArt,
    cached: bool,
    empty_cache: bool,
    decoration: HashMap<String, u32>,
    size: Option<[f32; 2]>,
    // Map a drawing shape to its data points, in paragraph order.
    bindings: Vec<Vec<usize>>,
}
impl SmartArt {
    pub fn new(layout: SmartLayout) -> Self {
        use SmartLayout::*;
        let data: &[(&str, usize)] = match layout {
            Hierarchy | HorizontalTree | BlockHierarchy | LevelHierarchy => &[
                ("总经理", 0),
                ("市场部", 1),
                ("产品部", 1),
                ("研发部", 1),
                ("开发组", 2),
                ("测试组", 2),
            ],
            TableList => &[("季度任务", 0), ("调研", 1), ("开发", 1), ("交付", 1)],
            Radial => &[
                ("用户体验", 0),
                ("调研", 1),
                ("设计", 1),
                ("开发", 1),
                ("反馈", 1),
            ],
            Venn => &[("需求", 0), ("可行性", 0), ("价值", 0)],
            Cycle | Bidirectional | Inward => &[("计划", 0), ("执行", 0), ("检查", 0), ("改进", 0)],
            BlockList | Cards | Columns | Increasing | CycleMatrix | BoxList | AccentProcess => &[
                ("计划", 0),
                ("明确目标", 1),
                ("分配任务", 1),
                ("执行", 0),
                ("推进项目", 1),
                ("检查", 0),
                ("核对结果", 1),
                ("改进", 0),
                ("总结经验", 1),
            ],
            PictureStrip => &[("设计", 0), ("制作", 0), ("交付", 0)],
            PictureCaption | PictureBlocks => &[
                ("设计", 0),
                ("确定主题", 1),
                ("制作", 0),
                ("整理素材", 1),
                ("交付", 0),
                ("验收成品", 1),
            ],
            Matrix => &[("优势", 0), ("劣势", 0), ("机会", 0), ("威胁", 0)],
            Pyramid => &[("愿景", 0), ("目标", 0), ("行动", 0)],
            _ => &[
                ("需求分析", 0),
                ("方案设计", 0),
                ("开发实施", 0),
                ("验证交付", 0),
            ],
        };
        Self {
            nodes: data.iter().map(|&(s, n)| SmartNode::new(s, n)).collect(),
            layout,
            palette: DEFAULT_COLORS,
            font_size: 18.,
            reverse: false,
            background: None,
            source: None,
        }
    }
    pub fn has_drawing(&self) -> bool {
        self.source.as_deref().is_some_and(|s| s.cached) && self.can_reuse()
    }
    pub(super) fn paths(&self) -> impl Iterator<Item = &String> {
        self.source
            .iter()
            .flat_map(|s| s.parts.iter().chain(s.drawing.iter()))
    }
    fn can_reuse(&self) -> bool {
        let Some(old) = self.source.as_deref() else {
            return false;
        };
        let base = &old.base;
        self.background == base.background
            && self.layout == base.layout
            && self.reverse == base.reverse
            && self.palette == base.palette
            && self.font_size == base.font_size
            && self.nodes.len() == base.nodes.len()
            && self
                .nodes
                .iter()
                .zip(&base.nodes)
                .enumerate()
                .all(|(i, (a, b))| {
                    (a.level, a.color, a.assistant, &a.image)
                        == (b.level, b.color, b.assistant, &b.image)
                        && (a.text == b.text
                            || !old.cached
                            || old.bindings.iter().any(|v| v.contains(&i)))
                })
    }
    fn decoration(&self, role: &str, default: u32) -> u32 {
        self.source
            .as_ref()
            .filter(|s| s.base.layout == self.layout && s.base.palette == self.palette)
            .and_then(|s| s.decoration.get(role).copied())
            .unwrap_or(default)
    }
    pub fn color(&self, i: usize) -> u32 {
        self.nodes[i].color.unwrap_or_else(|| {
            self.palette[if self.layout.tree()
                || matches!(
                    self.layout,
                    SmartLayout::BlockHierarchy | SmartLayout::LevelHierarchy
                ) {
                self.nodes[i].level
            } else {
                i
            } % self.palette.len()]
        }) & 0xffffff
    }
    pub fn set_palette(&mut self, colors: [u32; 6]) {
        self.palette = colors.map(|x| x & 0xffffff);
        for n in &mut self.nodes {
            n.color = None;
        }
    }
    pub fn outline(&self) -> String {
        self.nodes
            .iter()
            .map(|n| {
                format!(
                    "{}{}",
                    "\t".repeat(n.level.min(MAX_LEVEL)),
                    n.text.replace('\n', "\u{2028}")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    /// One item per line. Tabs or pairs of leading spaces denote children.
    /// Embedded line breaks within one node are represented by U+2028.
    pub fn replace_outline(&mut self, text: &str) -> Result<()> {
        ensure!(text.len() <= 2 * 1024 * 1024, "SmartArt 文本过长");
        // Reserve unchanged labels before pairing renames. Matching solely by
        // line number can silently drop the last picture after a deletion.
        let mut by_label: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, old) in self.nodes.iter().enumerate().rev() {
            by_label.entry(&old.text).or_default().push(i);
        }
        let mut used = vec![false; self.nodes.len()];
        let mut rows = Vec::new();
        for (i, s) in text.lines().enumerate() {
            ensure!(i < MAX_NODES, "SmartArt 节点过多");
            let indent = s
                .chars()
                .take_while(|&c| c == ' ' || c == '\t')
                .map(|c| if c == '\t' { 2 } else { 1 })
                .sum::<usize>();
            let label = s.trim_start_matches([' ', '\t']).replace('\u{2028}', "\n");
            let found = by_label.get_mut(label.as_str()).and_then(Vec::pop);
            if let Some(index) = found {
                used[index] = true;
            }
            rows.push((indent / 2, label, found));
        }
        let mut remaining = (0..self.nodes.len()).filter(|&i| !used[i]);
        let mut updated = self.clone();
        updated.nodes = rows
            .into_iter()
            .map(|(level, text, found)| {
                let Some(i) = found.or_else(|| remaining.next()) else {
                    return SmartNode::new(text, level);
                };
                SmartNode {
                    level,
                    text,
                    ..self.nodes[i].clone()
                }
            })
            .collect();
        ensure!(
            remaining.all(|i| self.nodes[i].image.is_none()),
            "大纲修改会移除图片，请在「节点」中明确删除含图片的节点"
        );
        updated.validate()?;
        *self = updated;
        Ok(())
    }
    fn end(&self, i: usize) -> usize {
        (i + 1..self.nodes.len())
            .find(|&j| self.nodes[j].level <= self.nodes[i].level)
            .unwrap_or(self.nodes.len())
    }
    pub fn add_after(&mut self, i: usize, child: bool) -> Result<usize> {
        ensure!(
            i < self.nodes.len() && self.nodes.len() < MAX_NODES,
            "无法添加节点"
        );
        let level = self.nodes[i].level + usize::from(child);
        ensure!(level <= MAX_LEVEL, "层级过深");
        let at = self.end(i);
        self.nodes.insert(at, SmartNode::new("新节点", level));
        Ok(at)
    }
    pub fn remove(&mut self, i: usize) -> Result<()> {
        ensure!(
            i < self.nodes.len() && self.nodes.len() > 1,
            "请至少保留一个节点"
        );
        let end = self.end(i);
        for node in &mut self.nodes[i + 1..end] {
            node.level -= 1;
        }
        self.nodes.remove(i);
        Ok(())
    }
    /// Move the whole subtree. Never leave a child orphaned or attach it
    /// to a different parent just because a sibling was reordered.
    pub fn move_node(&mut self, i: usize, up: bool) -> Result<usize> {
        ensure!(i < self.nodes.len(), "请选择节点");
        let level = self.nodes[i].level;
        let end = self.end(i);
        if up {
            let prev = (0..i)
                .rev()
                .find(|&j| self.nodes[j].level <= level)
                .filter(|&j| self.nodes[j].level == level)
                .context("已是第一个同级节点")?;
            self.nodes[prev..end].rotate_left(i - prev);
            Ok(prev)
        } else {
            ensure!(
                self.nodes.get(end).is_some_and(|n| n.level == level),
                "已是最后一个同级节点"
            );
            let next = self.end(end);
            self.nodes[i..next].rotate_left(end - i);
            Ok(i + next - end)
        }
    }
    pub fn indent(&mut self, i: usize, deeper: bool) -> Result<()> {
        ensure!(i < self.nodes.len(), "请选择节点");
        let end = self.end(i);
        let level = self.nodes[i].level;
        if deeper {
            ensure!(
                i > 0 && self.nodes[i - 1].level >= level,
                "请先选择有前一同级节点的项目"
            );
            ensure!(
                self.nodes[i..end].iter().all(|v| v.level < MAX_LEVEL),
                "层级过深"
            );
        } else {
            ensure!(level > 0, "已经是顶层节点");
        }
        for n in &mut self.nodes[i..end] {
            if deeper {
                n.level += 1;
            } else {
                n.level -= 1;
            }
        }
        Ok(())
    }
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            !self.nodes.is_empty() && self.nodes.len() <= MAX_NODES,
            "SmartArt 需要 1 到 {MAX_NODES} 个节点"
        );
        ensure!((3.0..=200.).contains(&self.font_size), "字号无效");
        let mut max = 0;
        let mut total = 0;
        for (i, n) in self.nodes.iter().enumerate() {
            ensure!(
                n.level <= MAX_LEVEL && n.level <= max,
                "第 {} 行缩进无效，子级不能跳级",
                i + 1
            );
            max = n.level + 1;
            total += n.text.len();
            ensure!(
                total <= 2 * 1024 * 1024 && n.text.len() <= 65536,
                "SmartArt 文本过长"
            );
        }
        Ok(())
    }
    pub fn drawing(&self, size: [f32; 2]) -> Result<Drawing> {
        self.validate()?;
        ensure!(
            size.iter()
                .all(|v| v.is_finite() && *v > 0. && *v < 1_000_000.),
            "SmartArt 尺寸无效"
        );
        Ok(layout::drawing(self, size))
    }
    pub(super) fn bind_frame(&mut self, size: [f32; 2], rendered: bool) {
        if let Some(src) = self.source.as_mut().and_then(Arc::get_mut) {
            src.size = Some(size);
            src.cached &= rendered;
        }
    }
    pub(super) fn drawing_path(&self) -> Option<&str> {
        if !self.has_drawing() {
            return None;
        }
        self.source.as_deref()?.drawing.as_deref()
    }
    pub(super) fn node_for_shape(&self, i: usize) -> Option<usize> {
        self.source.as_ref()?.bindings.get(i)?.first().copied()
    }
    pub(super) fn drawing_text(&self, i: usize) -> Option<String> {
        let list = self.source.as_ref()?.bindings.get(i)?;
        if list.is_empty() {
            return None;
        }
        Some(
            list.iter()
                .map(|&i| self.nodes[i].text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
    pub(super) fn same_drawing(&self, other: &Self) -> bool {
        matches!((&self.source,&other.source),(Some(a),Some(b)) if Arc::ptr_eq(a,b))
            && self.has_drawing()
            && other.has_drawing()
    }
    pub(super) fn changed_text(&self, old: &Self, i: usize) -> bool {
        self.source
            .as_ref()
            .and_then(|s| s.bindings.get(i))
            .is_some_and(|list| {
                list.iter()
                    .any(|&i| self.nodes[i].text != old.nodes[i].text)
            })
    }
}
