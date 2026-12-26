use super::*;
use qingban::office::sheet::Book;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
    mpsc::{self, Receiver},
};

mod pdf_find;

type Hit = (usize, usize, usize);
const SEARCH_LIMIT: usize = 10_000;
struct Scope {
    sheet: usize,
    visible: Vec<usize>,
}
impl Scope {
    fn new(sheet: usize, rows: &[usize]) -> Self {
        let mut visible = vec![usize::MAX; rows.iter().max().copied().unwrap_or(0) + 1];
        for (i, &r) in rows.iter().enumerate() {
            visible[r] = i;
        }
        Self { sheet, visible }
    }
    fn map(scope: Option<&Self>, i: usize, r: usize) -> Option<usize> {
        if let Some(s) = scope {
            if s.sheet != i {
                return None;
            }
            s.visible.get(r).copied().filter(|&row| row != usize::MAX)
        } else {
            Some(r)
        }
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
    fn start(book: Book, query: String, scope: Option<Arc<Scope>>) -> Result<Self> {
        let (tx, results) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        std::thread::Builder::new()
            .name("xlsx-find".into())
            .spawn(move || {
                let mut batch = Vec::new();
                let mut n = 0;
                let result = qingban::find_cells(&book, &query, &stop, &mut |i, (row, col)| {
                    let Some(row) = Scope::map(scope.as_deref(), i, row) else {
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
    replace: bool,
    pdf: pdf_find::State,
}
impl Find {
    pub fn focused(&self, ctx: &CanvasContext) -> bool {
        self.open&&ctx.memory(|m|matches!(m.focused(),Some(id) if id==Id::new("search-input")||id==Id::new("replace-input")))
    }
    pub fn matches(&self, s: &str) -> bool {
        self.open && !self.query.is_empty() && s.to_lowercase().contains(&self.query.to_lowercase())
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
                match Scan::start(b.clone(), self.query.clone(), self.scope.clone()) {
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
        let q = self.query.to_lowercase();
        let found = |s: &str| s.to_lowercase().contains(&q);
        match body {
            Body::Markdown(d) => self.hits = md.matches(d, &q),
            Body::Word(w) => {
                for (i, p) in w.lines.iter().enumerate() {
                    if found(&p.text) {
                        self.hits.push((i, 0, 0))
                    }
                }
            }
            Body::Slides(d) => {
                for (i, s) in d.slides.iter().enumerate() {
                    for (j, sh) in s.shapes.iter().enumerate() {
                        if found(&sh.text) {
                            self.hits.push((i, j, 0))
                        }
                    }
                }
            }
            Body::Sheet(b) if b.is_large() => {
                self.due = Some(Instant::now() + Duration::from_millis(160));
            }
            Body::Sheet(b) => {
                if let Err(e) =
                    qingban::find_cells(b, &q, &AtomicBool::new(false), &mut |i, (r, c)| {
                        if let Some(row) = Scope::map(self.scope.as_deref(), i, r) {
                            self.hits.push((i, row, c));
                        }
                        true
                    })
                {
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
    let find = &mut v.find;
    let field = TextField::singleline(&mut find.query)
        .id(Id::new("search-input"))
        .hint_text("查找内容")
        .margin(Margin::symmetric(8, 4))
        .desired_width(194.)
        .min_size(vec2(210., 28.))
        .show(ui);
    menus::text(&field, &find.query);
    let input = field.response;
    if find.focus {
        input.request_focus();
        find.focus = false
    }
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let dirty = input.changed();
    let refresh = find.stale || dirty;
    if refresh {
        find.scope = v
            .grid
            .rows()
            .map(|rows| Arc::new(Scope::new(v.index, &rows)));
        find.collect(body, &mut v.md)
    }
    let first = find.poll(body, ui.ctx());
    let count = find.hits.len();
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
    } else if matches!(body, Body::Markdown(_)) && v.md.mode != markdown::Mode::Preview {
        "按 Markdown 源文的行计数"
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
    if (back || next || dirty || first && input.has_focus() || refresh && find.hits.len() == 1)
        && count > 0
    {
        find.cursor = (find.cursor + if back { count - 1 } else { usize::from(next) }) % count;
        let (i, j, k) = find.hits[find.cursor];
        v.goto(i);
        match body {
            Body::Slides(_) => v.selection = Some(j),
            Body::Markdown(_) => v.md.find_hit(i, j, k == 1),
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
            let field = TextField::singleline(&mut v.find.replacement)
                .id(Id::new("replace-input"))
                .hint_text("替换为")
                .margin(Margin::symmetric(7, 4))
                .desired_width(135.)
                .min_size(vec2(149., 28.))
                .show(ui);
            if toggled {
                field.response.request_focus();
            }
            menus::text(&field, &v.find.replacement);
            let caption = if matches!(body, Body::Sheet(_)) {
                if v.grid.projected() {
                    "替换可见行"
                } else {
                    "替换本表"
                }
            } else {
                "全部替换"
            };
            if action(ui, None, caption, false) && !v.find.query.is_empty() {
                if let Body::Sheet(b) = body {
                    if v.find.busy() {
                        v.message("请等待查找完成");
                    } else if v.find.limited || v.find.error.is_some() {
                        v.message("结果不完整，请缩小范围后再替换");
                    } else {
                        let positions = v
                            .find
                            .hits
                            .iter()
                            .filter(|t| t.0 == v.index)
                            .map(|&(_, r, c)| v.grid.physical((r, c)))
                            .collect();
                        match v.grid.replace(
                            &b.sheets[v.index],
                            positions,
                            v.find.query.clone(),
                            v.find.replacement.clone(),
                        ) {
                            Ok(()) => ui.ctx().request_repaint(),
                            Err(e) => v.message(e.to_string()),
                        }
                    }
                } else {
                    let mut n = 0;
                    let mut replace = |s: &mut String| {
                        n += s.matches(&v.find.query).count();
                        *s = s.replace(&v.find.query, &v.find.replacement);
                    };
                    match body {
                        Body::Markdown(d) => {
                            replace(&mut d.text);
                            v.md.invalidate();
                        }
                        Body::Word(w) => {
                            for p in &mut w.lines {
                                n += p.replace_all(&v.find.query, &v.find.replacement);
                            }
                        }
                        Body::Slides(d) => {
                            for p in &mut d.slides {
                                for s in &mut p.shapes {
                                    if s.editable {
                                        replace(&mut s.text)
                                    }
                                }
                            }
                        }
                        _ => (),
                    }
                    if n > 0 {
                        v.word_range = None;
                        v.edit()
                    }
                    v.message(format!("已替换 {n} 处（区分大小写）"))
                }
            }
        }
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if tool(ui, Icon::Close, "关闭   Esc") {
            v.find.open = false;
            v.find.pause();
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
