use super::*;
use qingban::office::{
    sheet::{Book, CellSearch, SearchIn},
    word::Word,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc::{self, Receiver},
};

pub(super) mod cells;
pub(super) mod literal;
mod pdf_find;
mod text;

type Hit = (usize, usize, usize);
const SEARCH_LIMIT: usize = 10_000;
struct Scope {
    sheet: usize,
    visible: Option<Vec<usize>>,
    areas: Vec<grid::Area>,
}
impl Scope {
    fn new(sheet: usize, rows: Option<&[usize]>, areas: Vec<grid::Area>) -> Self {
        let visible = rows.map(|rows| {
            let mut map = vec![usize::MAX; rows.iter().max().copied().unwrap_or(0) + 1];
            for (i, &r) in rows.iter().enumerate() {
                map[r] = i;
            }
            map
        });
        Self {
            sheet,
            visible,
            areas,
        }
    }
    fn map(scope: Option<&Self>, i: usize, r: usize, col: usize) -> Option<usize> {
        let Some(s) = scope else { return Some(r) };
        if s.sheet != i {
            return None;
        }
        let row = if let Some(v) = &s.visible {
            v.get(r).copied().filter(|&v| v != usize::MAX)?
        } else {
            r
        };
        (s.areas.is_empty() || s.areas.iter().any(|a| a.contains((row, col)))).then_some(row)
    }
}
struct Scan {
    cancelled: Arc<AtomicBool>,
    results: Receiver<Batch>,
}
enum Batch {
    Hits(Vec<Hit>),
    End(Result<bool>),
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.cancelled.store(true, Relaxed);
    }
}
impl Scan {
    fn start(
        book: Book,
        query: String,
        scope: Option<Arc<Scope>>,
        options: CellSearch,
    ) -> Result<Self> {
        let (tx, results) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        std::thread::Builder::new()
            .name("xlsx-find".into())
            .spawn(move || {
                let mut batch = Vec::new();
                let mut n = 0;
                let result = book.search_cells(&query, options, &stop, |i, (row, col)| {
                    let Some(row) = Scope::map(scope.as_deref(), i, row, col) else {
                        return true;
                    };
                    n += 1;
                    if n > SEARCH_LIMIT {
                        return false;
                    }
                    batch.push((i, row, col));
                    if n == 1 || batch.len() == 128 {
                        return tx.send(Batch::Hits(std::mem::take(&mut batch))).is_ok();
                    }
                    true
                });
                if !batch.is_empty() {
                    let _ = tx.send(Batch::Hits(batch));
                }
                let _ = tx.send(Batch::End(result.map(|_| n > SEARCH_LIMIT)));
            })?;
        Ok(Self { cancelled, results })
    }
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub focus: bool,
    previous: Option<Id>,
    pub stale: bool,
    query: String,
    replacement: String,
    hits: Vec<Hit>,
    scope: Option<Arc<Scope>>,
    scan: Option<Scan>,
    due: Option<Instant>,
    limited: bool,
    error: Option<String>,
    cursor: usize,
    pub(super) replace: bool,
    sensitive: bool,
    cells: cells::Options,
    word_resume: Option<(usize, usize)>,
    frames: text::Frames,
    md_resume: Option<usize>,
    pdf: pdf_find::State,
}
impl Find {
    pub(super) fn toggle(&mut self, ctx: &CanvasContext, replace: bool) {
        if self.open && (!replace || self.replace) {
            self.close(ctx);
        } else {
            self.show_bar(ctx, replace);
        }
    }
    pub(super) fn show_bar(&mut self, ctx: &CanvasContext, replace: bool) {
        if !self.open {
            self.previous = ctx.memory(|m| m.focused());
        }
        self.pause();
        self.open = true;
        self.replace = replace;
        set_selection(ctx, Id::new("search-input"), 0, self.query.chars().count());
        self.focus = true;
        self.stale = true;
        ctx.request_repaint();
    }
    pub(super) fn close(&mut self, ctx: &CanvasContext) {
        // Keep the query for next time. Never steal focus from a document
        // field the user has since clicked back into.
        if self.focused(ctx) {
            ctx.memory_mut(|m| {
                m.stop_text_input();
                if let Some(id) = self.previous {
                    m.request_focus(id);
                }
            });
        }
        self.previous = None;
        self.open = false;
        self.focus = false;
        self.pause();
        ctx.request_repaint();
    }
    pub fn focused(&self, ctx: &CanvasContext) -> bool {
        self.open
            && ctx.memory(|m| {
                m.has_focus(Id::new("search-input")) || m.has_focus(Id::new("replace-input"))
            })
    }
    pub(super) fn cell_hit(&self, sheet: usize, row: usize, col: usize) -> bool {
        self.open && !self.hits.is_empty() && self.hits.binary_search(&(sheet, row, col)).is_ok()
    }
    pub fn matches(&self, s: &str) -> bool {
        self.open
            && !self.query.is_empty()
            && if self.sensitive {
                s.contains(&self.query)
            } else {
                s.to_lowercase().contains(&self.query.to_lowercase())
            }
    }
    pub fn pause(&mut self) {
        if self.pdf.clear() || self.scan.is_some() || self.due.is_some() {
            self.scan = None;
            self.due = None;
            self.stale = true;
        }
    }
    pub fn busy(&self) -> bool {
        self.scan.is_some() || self.due.is_some() || self.pdf.busy()
    }
    fn poll(&mut self, body: &Body, ctx: &CanvasContext) -> bool {
        if let Some(due) = self.due {
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(wait);
                return false;
            }
            self.due = None;
            if let Body::Sheet(b) = body {
                match Scan::start(
                    b.clone(),
                    self.query.clone(),
                    self.scope.clone(),
                    self.cells.query,
                ) {
                    Ok(scan) => self.scan = Some(scan),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        }
        let first = self.hits.is_empty();
        while let Some(scan) = &self.scan {
            match scan.results.try_recv() {
                Ok(Batch::Hits(batch)) => self.hits.extend(batch),
                Ok(Batch::End(result)) => {
                    let old = self.hits.get(self.cursor).copied();
                    self.hits.sort_unstable();
                    if let Some(hit) = old {
                        self.cursor = self.hits.binary_search(&hit).unwrap_or(0);
                    }
                    self.scan = None;
                    match result {
                        Ok(limited) => self.limited = limited,
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("工作表查找意外中断".into());
                    self.scan = None;
                }
            }
        }
        first && !self.hits.is_empty()
    }
    fn collect(&mut self, body: &Body, md: &mut markdown::State) {
        self.pause();
        self.error = None;
        self.limited = false;
        self.hits.clear();
        self.cursor = 0;
        self.stale = false;
        if self.query.is_empty() {
            return;
        }
        match body {
            Body::Markdown(d) => {
                self.hits = md.matches(d, &self.query, self.sensitive, SEARCH_LIMIT + 1);
                self.limited = self.hits.len() > SEARCH_LIMIT;
                self.hits.truncate(SEARCH_LIMIT);
            }
            Body::Word(w) => {
                let matcher = literal::Literal::new(&self.query, self.sensitive);
                for (i, p) in w.lines.iter().enumerate() {
                    let remaining = SEARCH_LIMIT + 1 - self.hits.len();
                    self.hits.extend(
                        matcher
                            .ranges(&p.text, remaining)
                            .into_iter()
                            .map(|r| (i, r.start, r.end)),
                    );
                    if self.hits.len() > SEARCH_LIMIT {
                        self.limited = true;
                        self.hits.truncate(SEARCH_LIMIT);
                        break;
                    }
                }
            }
            Body::Slides(d) => {
                self.limited = self
                    .frames
                    .collect(d, &self.query, self.sensitive, &mut self.hits);
            }
            Body::Sheet(b) if b.is_large() => {
                self.due = Some(Instant::now() + Duration::from_millis(160));
            }
            Body::Sheet(b) => {
                if let Err(e) = b.search_cells(
                    &self.query,
                    self.cells.query,
                    &AtomicBool::new(false),
                    |i, (r, c)| {
                        if let Some(row) = Scope::map(self.scope.as_deref(), i, r, c) {
                            if self.hits.len() >= SEARCH_LIMIT {
                                self.limited = true;
                                return false;
                            }
                            self.hits.push((i, row, c));
                        }
                        true
                    },
                ) {
                    self.error = Some(e.to_string());
                }
            }
            Body::Pdf(_) => (), // handled asynchronously by pdf_find
        }
        self.hits.sort_unstable();
    }
}
pub fn show(ui: &mut Pane, body: &mut Body, v: &mut View) {
    if let Body::Pdf(doc) = body {
        return pdf_find::show(ui, doc, v);
    }
    let is_word = matches!(body, Body::Word(_));
    let is_sheet = matches!(body, Body::Sheet(_));
    let compact = ui.available_width() < 1090.;
    let width = if compact { 142. } else { 210. };
    let find = &mut v.find;
    let field = TextField::singleline(&mut find.query)
        .id(Id::new("search-input"))
        .hint_text("查找内容")
        .margin(Margin::symmetric(8, 4))
        .desired_width(width - 16.)
        .min_size(vec2(width, 28.))
        .show(ui);
    menus::text(&field, &find.query);
    let input = field.response;
    if find.focus {
        input.request_focus();
        find.focus = false
    }
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let mut dirty = input.changed();
    if !is_sheet
        && ui
            .selectable_label(find.sensitive, "Aa")
            .on_hover_text("区分大小写")
            .clicked()
    {
        find.sensitive = !find.sensitive;
        dirty = true;
        input.request_focus();
    }
    if let Body::Sheet(b) = body
        && find.cells.menu(ui, v.index, &v.grid, b.kind() == Kind::Csv)
    {
        dirty = true;
        input.request_focus();
    }
    let resume = find.word_resume.take().filter(|_| !dirty);
    let refresh = find.stale || dirty || (!is_sheet && v.changed);
    if refresh {
        let scope = if is_sheet {
            find.cells.scope(v.index, &v.grid)
        } else {
            Ok(None)
        };
        match scope {
            Ok(scope) => {
                find.scope = scope;
                find.collect(body, &mut v.md);
            }
            Err(e) => {
                find.pause();
                find.stale = false;
                find.hits.clear();
                find.cursor = 0;
                find.scope = None;
                find.error = Some(e.to_string());
            }
        }
    }
    let first = find.poll(body, ui.ctx());
    let count = find.hits.len();
    let next_text = find.frames.resume(&find.hits, dirty).or_else(|| {
        let at = find.md_resume.take().filter(|_| !dirty && count > 0)?;
        Some(find.hits.partition_point(|&(_, start, _)| start < at) % count)
    });
    if let Some(cursor) = next_text {
        find.cursor = cursor;
    }
    if let Some(at) = resume
        && count > 0
    {
        find.cursor = find.hits.partition_point(|&(i, start, _)| (i, start) < at) % count;
    }
    ui.add_space(6.);
    let status = if find.error.is_some() {
        "查找失败".to_owned()
    } else if count == 0 {
        if find.busy() {
            "查找中…".into()
        } else {
            "0 / 0".into()
        }
    } else {
        let extra = if find.limited {
            "+"
        } else if find.busy() {
            "  查找中…"
        } else {
            ""
        };
        format!("{} / {count}{extra}", find.cursor + 1)
    };
    let hint = if let Some(err) = &find.error {
        err.as_str()
    } else if find.limited {
        "仅显示前 10,000 项，请输入更具体的内容"
    } else if is_word || matches!(body, Body::Slides(_)) {
        if find.sensitive {
            "按出现次数计数，区分大小写"
        } else {
            "按出现次数计数，忽略大小写"
        }
    } else if matches!(body, Body::Markdown(_)) && v.md.mode != markdown::Mode::Preview {
        "按源文中的出现次数计数"
    } else {
        "按段落、文本框、单元格或 Markdown 内容块计数"
    };
    ui.label(Caption::new(status).size(13.).color(SUB))
        .on_hover_text(hint);
    let back = button(ui, Icon::Up, "上一项   ⇧ Enter", false, count > 0)
        || enter && ui.input(|i| i.modifiers.shift);
    let next = button(ui, Icon::Down, "下一项   Enter", false, count > 0) || enter && !back;
    if enter {
        input.request_focus()
    }
    if (back
        || next
        || dirty
        || resume.is_some()
        || next_text.is_some()
        || first && input.has_focus()
        || refresh && find.hits.len() == 1)
        && count > 0
    {
        find.cursor = (find.cursor + if back { count - 1 } else { usize::from(next) }) % count;
        let (i, j, k) = find.hits[find.cursor];
        v.goto(i);
        match body {
            Body::Slides(_) => {
                let path = v.find.frames.path(k).to_vec();
                slides::reveal_find(v, j, &path)
            }
            Body::Markdown(_) => v.md.find_hit(i, j, k != 0),
            Body::Sheet(_) => {
                v.grid.invalidate_formulas();
                if v.find.scope.is_none() {
                    v.grid.clear_projection();
                }
                v.grid.select((j, k))
            }
            _ => (),
        }
    }
    if matches!(body, Body::Word(_) | Body::Slides(_) | Body::Sheet(_))
        || matches!(body, Body::Markdown(_)) && v.md.mode != markdown::Mode::Preview
    {
        sep(ui);
        let toggled = action(ui, None, "替换", false);
        if toggled {
            v.find.replace = !v.find.replace;
            if !v.find.replace {
                input.request_focus();
            }
        }
        if v.find.replace {
            let replace_width = if compact { 114. } else { 149. };
            let field = TextField::singleline(&mut v.find.replacement)
                .id(Id::new("replace-input"))
                .hint_text("替换为")
                .margin(Margin::symmetric(7, 4))
                .desired_width(replace_width - 14.)
                .min_size(vec2(replace_width, 28.))
                .show(ui);
            if toggled {
                field.response.request_focus();
            }
            menus::text(&field, &v.find.replacement);
            let caption = if matches!(body, Body::Sheet(_)) {
                if v.find.cells.selected() {
                    "替换选区"
                } else if v.grid.projected() {
                    "替换可见行"
                } else {
                    "替换本表"
                }
            } else {
                "全部替换"
            };
            let one = action(ui, None, "替换当前", false);
            let all = action(ui, None, caption, false);
            if (one || all) && !v.find.query.is_empty() {
                if let Body::Word(d) = body {
                    replace_word(d, v, all);
                } else if let Body::Sheet(b) = body {
                    replace_cells(b, v, all, ui.ctx());
                } else {
                    text::replace(body, v, all);
                }
            }
        }
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if tool(ui, Icon::Close, "关闭   Esc") {
            v.find.close(ui.ctx());
        }
    });
}

impl Find {
    pub(super) fn pdf_marks(&mut self) -> (&[qingban::pdf_edit::SearchHit], usize, bool) {
        if !self.open || self.stale {
            return (&[], 0, false);
        }
        (
            &self.pdf.results.hits,
            self.cursor,
            std::mem::take(&mut self.pdf.reveal),
        )
    }
}

impl Find {
    pub(super) fn word_hits(&self, index: usize) -> (&[Hit], Option<usize>) {
        if !self.open || self.stale || self.hits.is_empty() {
            return (&[], None);
        }
        let start = self.hits.partition_point(|&(i, _, _)| i < index);
        let end = self.hits.partition_point(|&(i, _, _)| i <= index);
        let current = self.cursor.checked_sub(start).filter(|&n| n < end - start);
        (&self.hits[start..end], current)
    }
}

fn replace_word(doc: &mut Word, v: &mut View, all: bool) {
    if v.word_tracking {
        v.message("文字修订开启中，请先停止修订再使用查找替换");
        return;
    }
    let find = &mut v.find;
    if all && find.limited {
        v.message("查找结果不完整，请缩小范围后再替换");
        return;
    }
    let Some(&(i, start, end)) = find.hits.get(find.cursor) else {
        v.message("未找到匹配文字");
        return;
    };
    let hits = if all {
        &find.hits[..]
    } else {
        &find.hits[find.cursor..=find.cursor]
    };
    let (changed, skipped) = match doc.replace_hits(hits, &find.replacement) {
        Ok(result) => result,
        Err(e) => {
            v.message(e.to_string());
            return;
        }
    };
    if !all {
        let at = if changed > 0 {
            start + find.replacement.chars().count()
        } else {
            end
        };
        find.word_resume = Some((i, at));
    }
    if changed > 0 {
        find.stale = true;
        v.word_range = None;
        v.word_selection = Default::default();
        v.word_brush = None;
        v.word_review = None;
        v.revision += 1;
        v.edit();
    }
    v.message(if skipped > 0 {
        format!("已替换 {changed} 处，跳过目录、域或复杂内容 {skipped} 处")
    } else {
        format!("已替换 {changed} 处")
    });
}

fn replace_cells(b: &Book, v: &mut View, all: bool, ctx: &CanvasContext) {
    let f = &v.find;
    if f.busy() {
        v.message("请等待查找完成");
        return;
    }
    if (f.limited && all) || f.error.is_some() {
        v.message("结果不完整，请缩小范围后再替换");
        return;
    }
    if f.cells.query.field == SearchIn::Formulas {
        v.message("为保留公式，查找公式时仅支持定位");
        return;
    }
    let selected = if all {
        f.hits.as_slice()
    } else if let Some(hit) = f.hits.get(f.cursor) {
        std::slice::from_ref(hit)
    } else {
        &[]
    };
    let positions = selected
        .iter()
        .filter(|t| t.0 == v.index)
        .map(|&(_, r, c)| v.grid.physical((r, c)))
        .collect();
    let text = cells::Substitute::new(&f.query, &f.replacement, f.cells.query);
    match v.grid.replace(
        &b.sheets[v.index],
        positions,
        text,
        (v.sheet_generation, v.index),
    ) {
        Ok(()) => ctx.request_repaint(),
        Err(e) => v.message(e.to_string()),
    }
}
