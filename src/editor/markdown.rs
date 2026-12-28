//! Preview is the normal reading surface. Source, outline and search all use
//! byte offsets into the same text. View changes never rewrite the document.
use super::*;
use qingban::markdown::{self as md, Block, BlockKind, Markdown, Rich};
use std::sync::Arc;
mod preview;
mod source;

#[derive(PartialEq, Eq, Clone, Copy, Default, Debug)]
pub(super) enum Mode {
    #[default]
    Preview,
    Split,
    Source,
}
#[derive(Default)]
pub(super) struct State {
    pub(super) mode: Mode,
    blocks: Vec<Block>,
    headings: Vec<(usize, u8, String)>,
    ready: bool,
    chars: usize,
    lines: usize,
    // Scroll through long files by block. Only visible blocks need galleys.
    layout: preview::Positions,
    images: HashMap<String, Option<Picture>>,
    base: Option<PathBuf>,
    top: usize,
    jump: Option<usize>,
    source_jump: Option<usize>,
    focus: bool,
    caret: Option<(usize, usize)>,
    editor_id: Option<Id>,
    source_offset: f32,
    source_layout: Option<(f32, Location, std::sync::Weak<ParagraphLayout>)>,
}
impl State {
    pub fn new_file(&mut self) {
        self.mode = Mode::Source;
        self.focus = true;
    }
    pub fn invalidate(&mut self) {
        self.ready = false;
        self.layout = Default::default();
        self.source_layout = None;
    }
    fn sync(&mut self, d: &Markdown) {
        if self.ready {
            return;
        }
        self.blocks = md::parse(&d.text);
        self.headings.clear();
        for (i, b) in self.blocks.iter().enumerate() {
            if let BlockKind::Heading(n) = b.kind {
                self.headings.push((i, n, b.content.text.clone()));
            }
        }
        self.top = self.top.min(self.blocks.len().saturating_sub(1));
        self.lines = d.text.bytes().filter(|&x| x == b'\n').count() + 1;
        self.chars = d.text.chars().count();
        self.ready = true;
    }
    pub(super) fn matches(
        &mut self,
        d: &Markdown,
        q: &str,
        sensitive: bool,
        limit: usize,
    ) -> Vec<(usize, usize, usize)> {
        self.sync(d);
        let matcher = super::search::literal::Literal::new(q, sensitive);
        if self.mode != Mode::Preview {
            return matcher
                .bytes(&d.text, limit)
                .into_iter()
                .map(|r| {
                    let i = self
                        .blocks
                        .partition_point(|b| b.start <= r.start)
                        .saturating_sub(1);
                    (i, r.start, r.end)
                })
                .collect();
        }
        self.blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (!matcher.ranges(&b.plain(), 1).is_empty()).then_some((i, 0, 0)))
            .take(limit)
            .collect()
    }
    pub fn find_hit(&mut self, i: usize, offset: usize, raw: bool) {
        self.go(i);
        if raw {
            self.source_jump = Some(offset);
        }
    }
    pub fn go(&mut self, i: usize) {
        if let Some(block) = self.blocks.get(i) {
            self.jump = Some(i);
            self.source_jump = Some(block.start);
        }
    }
    pub(super) fn set_mode(&mut self, mode: Mode, ctx: &CanvasContext) {
        if self.mode == mode {
            return;
        }
        if mode == Mode::Preview {
            if let Some(id) = self.editor_id {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            self.focus = false;
        } else if self.mode == Mode::Preview {
            self.focus = true;
            self.source_jump = self.blocks.get(self.top).map(|b| b.start);
        }
        if self.mode == Mode::Source || mode != Mode::Source {
            self.jump = Some(self.top);
        }
        self.mode = mode;
    }
}
pub fn toolbar(ui: &mut Pane, d: &mut Markdown, v: &mut View) {
    let m = &mut v.md;
    let old_mode = m.mode;
    m.sync(d);
    if button(
        ui,
        Icon::Panel,
        "显示或隐藏目录",
        v.sidebar && m.mode == Mode::Preview && !m.headings.is_empty(),
        !m.headings.is_empty() && m.mode == Mode::Preview,
    ) {
        v.sidebar = !v.sidebar;
    }
    ui.add_space(6.);
    let shortcut = ui.is_enabled()
        && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::V));
    if shortcut {
        m.set_mode(
            if m.mode == Mode::Preview {
                Mode::Source
            } else {
                Mode::Preview
            },
            ui.ctx(),
        );
    }
    for (mode, title) in [
        (Mode::Preview, "预览"),
        (Mode::Split, "分栏"),
        (Mode::Source, "编辑"),
    ] {
        let (r, response) = ui.allocate_exact_size(vec2(54., 29.), Interaction::click());
        let selected = m.mode == mode;
        if selected || response.hovered() {
            ui.painter()
                .rect_filled(r, 5, if selected { MINT } else { PALE });
        }
        label(
            ui.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            title,
            if selected { heavy(13.5) } else { font(13.5) },
            if selected { GREEN } else { TEXT },
        );
        if response.on_hover_cursor(Cursor::PointingHand).clicked() {
            m.set_mode(mode, ui.ctx());
        }
    }
    if old_mode != m.mode {
        v.find.stale = true;
    }
    sep(ui);
    if m.mode != Mode::Preview {
        if source::tools(ui, d, m, v.find.focused(ui.ctx())) {
            v.edit();
        }
    } else if tool(ui, Icon::Copy, "复制 Markdown 源文") {
        ui.ctx().copy_text(d.text.clone());
        v.message("已复制 Markdown 源文");
    }
    if d.encoding() == "GBK" && action(ui, None, "转为 UTF-8", false) {
        d.utf8();
        v.edit();
    }
}

fn outline(ui: &mut Pane, area: Rect, m: &mut State) {
    let p = ui.painter();
    p.rect_filled(area, 0, PALE);
    line(p, area.right_top(), area.right_bottom(), LINE);
    label(
        p,
        area.min + vec2(20., 25.),
        Align2::LEFT_CENTER,
        "目录",
        heavy(14.),
        TEXT,
    );
    let r = Rect::from_min_max(area.min + vec2(10., 48.), area.max - vec2(10., 12.));
    let mut side = sub(ui, r, "outline");
    let current = m
        .headings
        .partition_point(|h| h.0 <= m.top)
        .saturating_sub(1);
    let mut go = None;
    let base = m.headings.iter().map(|h| h.1).min().unwrap_or(1);
    side.spacing_mut().item_spacing.y = 1.;
    Scroller::vertical().id_salt("list").show_rows(
        &mut side,
        33.,
        m.headings.len(),
        |ui, range| {
            for i in range {
                let (idx, n, name) = &m.headings[i];
                let sel = i == current;
                let (r, response) = ui.allocate_exact_size(
                    vec2(ui.available_width() - 2., 33.),
                    Interaction::click(),
                );
                if sel || response.hovered() {
                    ui.painter()
                        .rect_filled(r, 5, if sel { MINT } else { HOVER });
                }
                let x = 11. + (n - base) as f32 * 12.;
                let width = r.width() - x - 7.;
                label(
                    &ui.painter().with_clip_rect(r.shrink(2.)),
                    r.left_center() + vec2(x, 0.),
                    Align2::LEFT_CENTER,
                    truncate(name, (width / 13.) as usize),
                    if sel { heavy(13.) } else { font(13.) },
                    if sel { GREEN } else { TEXT },
                );
                if response
                    .on_hover_text(name)
                    .on_hover_cursor(Cursor::PointingHand)
                    .clicked()
                {
                    go = Some(*idx);
                }
            }
        },
    );
    if let Some(idx) = go {
        m.go(idx);
    }
}

pub fn show(
    ui: &mut Pane,
    d: &mut Markdown,
    v: &mut View,
    path: Option<&Path>,
    cmd: &mut Command,
) -> String {
    let mut m = std::mem::take(&mut v.md);
    m.sync(d);
    if m.base.as_deref() != path {
        m.images.clear();
        m.base = path.map(Path::to_path_buf);
        m.layout = Default::default();
    }
    let mut area = ui.max_rect();
    ui.painter().rect_filled(area, 0, WHITE);
    if v.sidebar && m.mode == Mode::Preview && !m.headings.is_empty() {
        let w = (area.width() * 0.19).clamp(167., 242.);
        outline(
            ui,
            Rect::from_min_size(area.min, vec2(w, area.height())),
            &mut m,
        );
        area.min.x += w;
    }
    if let Some(zoom) = ui.gesture_zoom(area, v.zoom, 0.6, 3.) {
        v.zoom = zoom;
        ui.ctx().request_repaint();
    }
    if m.mode != Mode::Preview {
        let mut left = area;
        if m.mode == Mode::Split {
            left.max.x = area.left() + area.width() * 0.44;
            area.min.x = left.max.x + 1.;
            line(ui.painter(), left.right_top(), left.right_bottom(), LINE);
        }
        source::show(&mut sub(ui, left, "source"), d, &mut m, v);
        m.sync(d);
    }
    if m.mode != Mode::Source {
        preview::show(&mut sub(ui, area, "preview"), &mut m, v, cmd);
    }
    let info = format!("{}      {} 行      {} 字符", d.encoding(), m.lines, m.chars);
    v.md = m;
    info
}
