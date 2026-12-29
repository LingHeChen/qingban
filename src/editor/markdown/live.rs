//! Live editing uses a single selection in the original Markdown document.
//! Each frame retains only the visible caret stops. Rendered paragraphs can
//! therefore share the reading view without turning into separate editors.
use super::*;

#[derive(Default)]
pub(super) struct State {
    starts: Vec<usize>,
    pub(super) previous: Option<Arc<ParagraphLayout>>,
    pub(super) insert: Option<table::Insert>,
}

impl State {
    pub(super) fn row_entry(&self, blocks: &[Block], text: &str, pos: usize) -> usize {
        if let Ok(i) = self.starts.binary_search(&pos)
            && let Some(b) = blocks.get(i)
            && !b.cells.is_empty()
            && let Some(cells) = table::cells(text, b.start, b.end, b.cells.len())
            && let Some(cell) = cells.first()
        {
            return pos + text[b.start..cell.start].chars().count();
        }
        pos
    }

    // Use the live document index for the two menus. Parsing the complete
    // table is only necessary once the user picks an insertion command.
    pub(super) fn table_header(
        &self,
        blocks: &[Block],
        range: std::ops::Range<usize>,
    ) -> Option<bool> {
        let i = self
            .starts
            .partition_point(|&at| at <= range.start)
            .checked_sub(1)?;
        let block = blocks.get(i)?;
        if self
            .starts
            .get(i + 1)
            .is_some_and(|&next| range.end >= next)
            || block.indent != 0
            || block.quote != 0
        {
            return None;
        }
        match &block.kind {
            BlockKind::Row { header, .. } => Some(*header),
            _ => None,
        }
    }

    pub fn index(&mut self, text: &str, blocks: &mut Vec<Block>) {
        // Empty lines and reference definitions don't normally have a view.
        // Keep one editable range per gap, including a final empty line.
        let parsed = std::mem::take(blocks);
        blocks.reserve(parsed.len());
        let mut ends = 0;
        let mut parsed = parsed.into_iter().peekable();
        while let Some(mut b) = parsed.next() {
            if matches!(b.kind, BlockKind::Row { header: true, .. })
                && !text[b.start..b.end].contains('\n')
            {
                // The alignment row belongs to the header, never a table cell.
                let limit = parsed.peek().map_or(text.len(), |next| next.start);
                let next = text[b.end..limit].strip_prefix('\n').unwrap_or_default();
                if let Some(line) = next.lines().next()
                    && line.contains('-')
                    && line
                        .chars()
                        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
                {
                    b.end += 1 + line.len();
                }
            }
            gap(text, blocks, ends, b.start, false);
            ends = b.end;
            blocks.push(b);
        }
        gap(text, blocks, ends, text.len(), true);
        self.starts.clear();
        let (mut prev, mut scalar) = (0, 0);
        for b in blocks {
            scalar += text[prev..b.start].chars().count();
            self.starts.push(scalar);
            prev = b.start;
        }
    }
}

fn gap(text: &str, blocks: &mut Vec<Block>, mut start: usize, mut end: usize, last: bool) {
    if !blocks.is_empty() {
        if !text[start..end].starts_with('\n') {
            return;
        }
        start += 1;
        if last && text[start..end].starts_with('\n') {
            start += 1;
        }
    }
    if !last {
        if !text[start..end].ends_with('\n') {
            return;
        }
        end -= 1;
    }
    blocks.push(Block {
        start,
        end,
        ..Default::default()
    });
}

pub(super) struct Input {
    editor: SurfaceEdit,
    active: Option<usize>,
    at: usize,
    pub(super) preedit: Option<Preedit>,
    reveal: bool,
}

pub(super) fn insert_at(
    ui: &mut Pane,
    d: &mut Markdown,
    m: &mut super::State,
    v: &mut View,
    range: std::ops::Range<usize>,
    action: table::Insert,
) -> bool {
    let id = m.editor_id.expect("Markdown field");
    let Some((from, to)) = table::insert(&mut d.text, range.start, range.end, action) else {
        v.message("请选中一个单元格，并确认各行列数一致、表格之间留有空行");
        return false;
    };
    edit::focus(ui, id, from, to);
    m.invalidate();
    v.edit();
    ui.ctx().request_repaint();
    true
}

pub(super) fn begin(ui: &mut Pane, d: &mut Markdown, m: &mut super::State, v: &mut View) -> Input {
    let id = m.editor_id.expect("Markdown field");
    let mut requested = m.focus;
    let jump = m.focus_editor(ui, v, &d.text);
    let previous = m.live.previous.clone().map(|g| (Location::ZERO, g));
    let editor = TextField::multiline(&mut d.text)
        .id(id)
        .edit_key(typing::live_key)
        .edit_surface(ui, previous);
    menus::text_with(&editor.field, &d.text, |u, range| {
        if let Some(header) = m.live.table_header(&m.blocks, range) {
            u.separator();
            m.live.insert = formatting::table_menu(u, header);
        }
    });
    if editor.field.response.changed() {
        m.invalidate();
        m.sync(d);
        v.typing(1);
    }
    if let Some(action) = m.live.insert.take()
        && let Some(range) = m.selection(ui.ctx())
        && insert_at(ui, d, m, v, range.as_sorted_char_range(), action)
    {
        requested = true;
        m.sync(d);
    }
    let focused = ui.is_enabled() && ui.memory(|f| f.has_focus(id));
    let selected = TextField::range(ui.ctx(), id).unwrap_or_default();
    let preedit = ui.input(|i| i.preedit.clone()).filter(|_| focused);
    // Expand a matching URL while searching, but leave the editor's real
    // selection intact so closing Find resumes where typing stopped.
    let target = m.find_target.filter(|_| v.find.open && !focused);
    let at = if let Some(byte) = target {
        d.text[..d.text.floor_char_boundary(byte)].chars().count()
    } else if preedit.is_some() {
        selected.as_sorted_char_range().start
    } else {
        selected.primary.index
    };
    let i = m
        .live
        .starts
        .partition_point(|&s| s <= at)
        .saturating_sub(1);
    let finding = target.is_some()
        && v.index == i
        && m.blocks
            .get(i)
            .is_some_and(|b| v.find.matches(&d.text[b.start..b.end]));
    let active = (focused || finding).then_some(i);
    let reveal = focused && (editor.moved || requested || preedit.is_some());
    if reveal && jump.is_none() && !editor.field.response.dragged() {
        m.layout
            .reveal_block(i, ui.max_rect().height(), &mut m.jump);
    }
    Input {
        editor,
        active,
        at,
        preedit,
        reveal,
    }
}

pub(super) struct Canvas<'a> {
    pub input: Input,
    pub map: ParagraphLayout,
    // A long uncommitted IME string can extend past the source offsets of
    // the next cell or block. Locate it only within the composing region.
    composition: Option<ParagraphLayout>,
    pub toggle: Option<usize>,
    pub text: &'a str,
    starts: &'a [usize],
}

pub(super) struct Cell {
    pub start: usize,
    pub bytes: std::ops::Range<usize>,
    pub active: bool,
}

impl<'a> Canvas<'a> {
    pub fn new(input: Input, text: &'a str, m: &'a State) -> Self {
        Self {
            input,
            map: ParagraphLayout::default(),
            composition: None,
            toggle: None,
            text,
            starts: &m.starts,
        }
    }
    pub fn active(&self, i: usize) -> bool {
        self.input.active == Some(i)
    }

    pub fn clicked_link(&self, ui: &Pane, blocks: &[Block]) -> Option<String> {
        if !self.input.editor.field.response.clicked() || !ui.input(|i| i.modifiers.command) {
            return None;
        }
        let index = self.input.active?;
        let b = blocks.get(index)?;
        let relative = self.input.at.checked_sub(self.starts[index])?;
        let byte = self.text[b.start..b.end]
            .char_indices()
            .nth(relative)
            .map_or(b.end, |(i, _)| i + b.start);
        std::iter::once(&b.content)
            .chain(&b.cells)
            .find_map(|rich| {
                rich.spans.iter().find_map(|(span, style)| {
                    let link = style.link.as_ref()?;
                    let start = rich.source_byte(span.start)?;
                    let end = rich.source_byte(span.end)?;
                    (start <= byte && byte <= end).then(|| link.to_string())
                })
            })
    }

    pub fn edit_map(&mut self, active: bool) -> &mut ParagraphLayout {
        if active && self.input.preedit.is_some() {
            self.composition.get_or_insert_default()
        } else {
            &mut self.map
        }
    }

    pub fn cells(&self, i: usize, b: &Block) -> Vec<Cell> {
        let Some(cells) = table::cells(self.text, b.start, b.end, b.cells.len()) else {
            return vec![];
        };
        let mut at = self.starts[i];
        let mut byte = b.start;
        cells
            .into_iter()
            .map(|bytes| {
                let start = at + self.text[byte..bytes.start].chars().count();
                byte = bytes.end;
                at = start + self.text[bytes.clone()].chars().count();
                let active = self.active(i) && (start..=at).contains(&self.input.at);
                Cell {
                    start,
                    bytes,
                    active,
                }
            })
            .collect()
    }

    fn composing(&self, start: usize, bytes: std::ops::Range<usize>) -> std::borrow::Cow<'a, str> {
        let mut raw = std::borrow::Cow::Borrowed(&self.text[bytes]);
        if let Some(mark) = &self.input.preedit {
            let selection = self
                .input
                .editor
                .field
                .cursor_range
                .unwrap_or_default()
                .as_sorted_char_range();
            let byte = |at: usize| {
                raw.char_indices()
                    .nth(at.saturating_sub(start))
                    .map_or(raw.len(), |p| p.0)
            };
            let range = byte(selection.start)..byte(selection.end);
            raw.to_mut().replace_range(range, &mark.text);
        }
        raw
    }

    pub fn cell_layout(
        &self,
        ui: &Pane,
        cell: &Cell,
        b: &Block,
        width: f32,
        z: f32,
    ) -> Arc<ParagraphLayout> {
        let raw = self.composing(cell.start, cell.bytes.clone());
        let mut job = text::AttributedText::default();
        job.width = width.max(5.);
        job.append(
            &raw,
            active_style::inline(b, &md::Inline::default(), preview::point(b) * z),
        );
        ui.text_system(|f| f.layout_job(job))
    }

    /// Both the native caret and the editor count scalars. The engine uses
    /// bytes, so move the two byte cursors forward once per visible string.
    pub fn rich(
        &mut self,
        i: usize,
        b: &Block,
        rich: &Rich,
        g: &ParagraphLayout,
        at: Location,
        rect: Rect,
    ) {
        let mut visible = rich
            .text
            .char_indices()
            .map(|(n, _)| n)
            .chain([rich.text.len()])
            .enumerate()
            .peekable();
        let mut source = b.start;
        let mut scalar = self.starts[i];
        self.map.map_paragraph(rect, at, g, |n| {
            while visible.peek().is_some_and(|&(k, _)| k < n) {
                visible.next();
            }
            let shown = visible.peek().map_or(rich.text.len(), |&(_, p)| p);
            let next = self.text.floor_char_boundary(
                rich.source_byte(shown)
                    .unwrap_or(b.start)
                    .clamp(source, b.end),
            );
            scalar += self.text[source..next].chars().count();
            source = next;
            scalar
        });
    }

    pub fn object(&mut self, i: usize, b: &Block, rect: Rect) {
        let at = self.starts[i];
        self.map
            .map_object(rect, at..at + self.text[b.start..b.end].chars().count());
    }

    pub fn checkbox(&mut self, ui: &Pane, b: &Block, r: Rect) {
        if let Some(at) = b.task_start {
            let tip = if b.task == Some(true) {
                "标为未完成"
            } else {
                "标为已完成"
            };
            if ui
                .interact(r, ui.id().with("md-task"), Interaction::click())
                .on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(tip)
                .clicked()
            {
                self.toggle = Some(at);
            }
        }
    }

    pub fn paint(&self, ui: &Pane) {
        self.input.editor.paint(
            ui,
            Location::ZERO,
            self.composition.as_ref().unwrap_or(&self.map),
            self.input.preedit.as_ref(),
            self.input.reveal,
        );
    }

    pub fn raw(&mut self, ui: &mut Pane, i: usize, b: &Block, r: Rect, z: f32, v: &View) -> f32 {
        let (top, bottom) = preview::spacing(b);
        let start = self.starts[i];
        let raw = if self.active(i) {
            self.composing(start, b.start..b.end)
        } else {
            std::borrow::Cow::Borrowed(&self.text[b.start..b.end])
        };
        if raw.is_empty() && !self.active(i) && b.start != self.text.len() {
            // The adjacent blocks provide the paragraph spacing. Up/Down
            // goes to the next visible line, not a hidden source separator.
            return 0.;
        }
        let code = matches!(b.kind, BlockKind::Code(_));
        let panel = code || b.quote > 0 || !b.cells.is_empty();
        let pad = if code {
            16. * z
        } else if panel {
            10. * z
        } else {
            0.
        };
        let mut origin = r.min + vec2(pad, top * z + pad);
        let width = (r.width() - 2. * pad).max(5.);
        let cursor = Some(self.input.at.saturating_sub(start));
        let (g, projection) = active_style::focused(ui, &raw, b, width, z, cursor);
        let rule = matches!(b.kind, BlockKind::Heading(1)) && b.quote == 0;
        let h = g.size().y + 2. * pad;
        let card = Rect::from_min_size(origin - vec2(pad, pad), vec2(r.width(), h));
        let p = ui.painter();
        if panel {
            let bg = if b.quote > 0 {
                pair(0xf0f8f5, 0x18352e)
            } else {
                pair(0xf6f8fa, 0x171d22)
            };
            p.rect_filled(card, 8, bg);
            if b.quote > 0 {
                p.rect_filled(Rect::from_min_size(card.min, vec2(3., h)), 1, GREEN);
            }
        }
        if v.find.matches(&raw) {
            p.rect_filled(card, 3, MATCH);
        }
        if rule {
            let line_y = vec2(0., 10. * z);
            line(
                p,
                card.left_bottom() + line_y,
                card.right_bottom() + line_y,
                LINE,
            );
        }
        if let BlockKind::Heading(n) = b.kind
            && raw.starts_with('#')
        {
            // Hang the marker into the margin where space permits, keeping
            // the heading's first letter near its reading position.
            let w = g.rows[0].x_for(n as usize + 1);
            origin.x -= (origin.x - ui.clip_rect().left() - 5.).max(0.).min(w);
        }
        if let Some(at) = b.task_start
            && self.input.preedit.is_none()
        {
            let mark = self.text[b.start..at].chars().count();
            let a = g.pos_from_cursor(TextOffset::new(mark));
            let b_end = g.pos_from_cursor(TextOffset::new(mark + 3));
            self.checkbox(ui, b, a.union(b_end).translate(origin.to_vec2()));
        }
        if self.text.is_empty() && raw.is_empty() {
            label(
                p,
                origin + vec2(1., g.size().y * 0.5),
                Align2::LEFT_CENTER,
                "开始写作…",
                font(16.5 * z),
                SUB,
            );
        }
        self.edit_map(self.active(i))
            .map_paragraph(card, origin, &g, |pos| start + projection.source(pos));
        p.paragraph(origin, g);
        h + (top + bottom) * z + if rule { 10. * z } else { 0. }
    }
}

pub(super) fn toggle(d: &mut Markdown, at: usize) -> bool {
    let Some(mark) = d.text.get(at..at + 3) else {
        return false;
    };
    let next = match mark {
        "[ ]" => "x",
        "[x]" | "[X]" => " ",
        _ => return false,
    };
    d.text.replace_range(at + 1..at + 2, next);
    true
}
