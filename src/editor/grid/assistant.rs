//! Context for an unfinished formula. Offsets here are UTF-8 byte positions;
//! the text field uses character offsets, converted only at the boundary.
use super::*;
use std::ops::Range;
pub(super) mod bar;
mod panel;
pub(super) mod visible;

struct Function {
    name: &'static str,
    description: &'static str,
    arguments: &'static str,
    example: &'static str,
}
macro_rules! functions {
    ($( $name:literal, $desc:literal, $args:literal, $example:literal; )*) => {
        const FUNCTIONS: &[Function] = &[$(Function {name:$name,description:$desc,arguments:$args,example:$example}),*];
    }
}
functions! {
    "SUM", "求和", "数值1,[数值2],…", "SUM(A2:A100)";
    "SUMIF", "单条件求和", "条件区域,条件,[求和区域]", "SUMIF(A2:A20,\"已完成\",B2:B20)";
    "SUMIFS", "多条件求和", "求和区域,条件区域1,条件1,…", "SUMIFS(C2:C20,A2:A20,\"上海\",B2:B20,\">0\")";
    "COUNT", "数值计数", "数值1,[数值2],…", "COUNT(A2:A10)";
    "COUNTIF", "单条件计数", "条件区域,条件", "COUNTIF(A2:A20,\">0\")";
    "COUNTIFS", "多条件计数", "条件区域1,条件1,…", "COUNTIFS(A2:A10,\">0\",B2:B10,\"是\")";
    "AVERAGE", "平均值", "数值1,[数值2],…", "AVERAGE(B2:B20)";
    "MIN", "最小值", "数值1,[数值2],…", "MIN(A1:A10)";
    "MAX", "最大值", "数值1,[数值2],…", "MAX(A1:A10)";
    "PRODUCT", "乘积", "数值1,[数值2],…", "PRODUCT(A1:A10)";
    "IF", "条件判断", "条件,成立时返回,[不成立时返回]", "IF(A2>0,\"有\",\"无\")";
    "IFERROR", "错误处理", "表达式,出错时返回", "IFERROR(A2/B2,0)";
    "AND", "逻辑与 · 所有条件成立", "条件1,[条件2],…", "AND(A1>0,B1>0)";
    "OR", "逻辑或 · 任一条件成立", "条件1,[条件2],…", "OR(A1>0,B1>0)";
    "ROUND", "四舍五入", "数值,保留位数", "ROUND(A2,2)";
    "ABS", "绝对值", "数值", "ABS(A2)";
    "VLOOKUP", "纵向查找", "查找值,查找区域,返回列序号,[匹配方式]", "VLOOKUP(A2,$F$2:$H$100,3,0)";
    "XLOOKUP", "查找并返回对应值", "查找值,查找数组,返回数组,[未找到],[匹配],[搜索]", "XLOOKUP(A2,F2:F100,H2:H100,\"未找到\")";
}
fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$')
}
fn operand(s: &str) -> bool {
    s.trim_end().ends_with([
        '=', '+', '-', '*', '/', '^', '&', '<', '>', ',', ';', '(', ':',
    ])
}
fn byte(s: &str, index: usize) -> usize {
    s.char_indices().nth(index).map_or(s.len(), |(i, _)| i)
}
fn replace(ui: &mut Pane, id: Id, s: &mut String, range: Range<usize>, new: &str, back: usize) {
    let pos = s[..range.start].chars().count() + new.chars().count() - back;
    s.replace_range(range, new);
    edit::focus(ui, id, pos, pos);
    ui.ctx().request_repaint();
}

#[derive(Default)]
struct Context {
    functions: Vec<&'static Function>,
    token: Range<usize>,
    call: Option<(&'static Function, usize)>,
    quoted: bool,
}
fn context(s: &str, pos: usize) -> Context {
    let mut result = Context::default();
    let mut calls = vec![];
    let mut quote = None;
    let mut start = 0;
    for (i, c) in s[..pos].char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                '(' => {
                    let name = s[..i]
                        .trim_end()
                        .rsplit(|c| !word(c))
                        .next()
                        .unwrap_or_default();
                    calls.push((
                        FUNCTIONS.iter().find(|f| f.name.eq_ignore_ascii_case(name)),
                        0,
                    ));
                }
                ')' => {
                    calls.pop();
                }
                ',' | ';' => {
                    if let Some((_, n)) = calls.last_mut() {
                        *n += 1
                    }
                }
                _ => {}
            }
        }
        if !word(c) {
            start = i + c.len_utf8();
        }
    }
    result.quoted = quote.is_some();
    result.call = calls.into_iter().rev().find_map(|(f, n)| f.map(|f| (f, n)));
    if !result.quoted && start < pos && operand(&s[..start]) {
        let term = s[start..pos].to_ascii_uppercase();
        let end = s[pos..].find(|c| !word(c)).map_or(s.len(), |n| pos + n);
        if !s[end..].starts_with('!') && parse_address(&s[start..end]).is_none() {
            result.token = start..end;
            result.functions = FUNCTIONS
                .iter()
                .filter(|f| f.name.starts_with(&term) || f.description.contains(&term))
                .collect();
        }
    }
    result
}

const COLORS: [u32; 5] = [0x2465ce, 0xc25b09, 0x098255, 0x9043bf, 0xc13866];
struct Reference {
    span: Range<usize>,
    lo: Coord,
    hi: Coord,
    color: Ink,
    local: bool,
}
fn references(s: &str) -> Vec<Reference> {
    let mut refs = vec![];
    let mut i = 0;
    while i < s.len() {
        let c = s[i..].chars().next().unwrap();
        if matches!(c, '\'' | '"') {
            i += 1;
            i = s[i..].find(c).map_or(s.len(), |n| i + n + 1);
        } else if word(c) {
            let start = i;
            i += s[i..].find(|x| !word(x)).unwrap_or(s.len() - i);
            if s[i..].starts_with(['!', '(']) {
                continue;
            }
            if let Some(a) = parse_address(&s[start..i]) {
                let mut b = a;
                if let Some(rest) = s[i..].strip_prefix(':') {
                    let n = rest.find(|x| !word(x)).unwrap_or(rest.len());
                    if let Some(end) = parse_address(&rest[..n]) {
                        b = end;
                        i += 1 + n;
                    }
                }
                let (lo, hi) = Area::bounds(a, b);
                refs.push(Reference {
                    span: start..i,
                    lo,
                    hi,
                    color: rgb(COLORS[refs.len() % COLORS.len()]),
                    local: !s[..start].ends_with('!'),
                });
            }
        } else {
            i += c.len_utf8();
        }
    }
    refs
}
fn absolute(s: &str) -> String {
    let col = s.starts_with('$');
    let plain = s.trim_start_matches('$');
    let n = plain.find(|c: char| !c.is_ascii_alphabetic()).unwrap();
    let row = plain[n..].starts_with('$');
    let mark = |b| if b { "$" } else { "" };
    format!(
        "{}{}{}{}",
        mark(!col),
        &plain[..n],
        mark(col == row),
        plain[n..].trim_start_matches('$')
    )
}

#[derive(Default)]
pub(super) struct Assistant {
    owner: Option<Id>,
    cursor: Range<usize>,
    refs: Vec<Reference>,
    pick: Option<Range<usize>>,
    drag: Option<Coord>,
    selected: usize,
    hidden: bool,
    ready_at: f64,
    filtered: Option<visible::Pick>,
    // Distance from the end stays constant as arguments are typed inside a pair.
    closers: Vec<usize>,
}
impl Assistant {
    pub(super) fn editing(&self) -> bool {
        self.owner.is_some()
    }
    pub(super) fn finish(&mut self, ui: &Pane) {
        if self.owner.is_some_and(|id| !ui.memory(|m| m.has_focus(id))) {
            *self = Self::default();
        }
    }
    fn complete(&mut self, ui: &mut Pane, id: Id, s: &mut String, ctx: &Context, index: usize) {
        let name = ctx.functions[index].name;
        let end = ctx.token.end;
        let existing = s[end..].starts_with('(');
        let range = ctx.token.start..end + usize::from(existing);
        let text = if existing {
            format!("{name}(")
        } else {
            self.closers.push(s.len() - end + 1);
            format!("{name}()")
        };
        replace(ui, id, s, range, &text, usize::from(!existing));
    }
    pub(super) fn before(&mut self, ui: &mut Pane, id: Id, s: &mut String) -> bool {
        if self.owner != Some(id)
            || !ui.memory(|m| m.has_focus(id))
            || ui.input(|i| i.preedit.is_some())
            || !s.starts_with('=')
        {
            return false;
        }
        let Some(selection) = TextField::range(ui.ctx(), id) else {
            return false;
        };
        let pos = byte(s, selection.primary.index);
        let ctx = context(s, pos);
        let take = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if take(Key::F4) {
            let sel = selection.as_sorted_char_range();
            let a = byte(s, sel.start);
            let b = byte(s, sel.end);
            if let Some(r) = references(s)
                .into_iter()
                .find(|r| r.span.start <= a && b <= r.span.end)
            {
                let value = s[r.span.clone()]
                    .split(':')
                    .map(absolute)
                    .collect::<Vec<_>>()
                    .join(":");
                replace(ui, id, s, r.span, &value, 0);
                return true;
            }
        }
        if !self.hidden && (ctx.call.is_some() || !ctx.functions.is_empty()) && take(Key::Escape) {
            self.hidden = true;
        }
        if !self.hidden && !ctx.functions.is_empty() && selection.as_sorted_char_range().is_empty()
        {
            let n = ctx.functions.len();
            if take(Key::ArrowDown) {
                self.selected = (self.selected + 1) % n;
            }
            if take(Key::ArrowUp) {
                self.selected = (self.selected + n - 1) % n;
            }
            if take(Key::Tab) || take(Key::Enter) {
                self.complete(ui, id, s, &ctx, self.selected % n);
                return true;
            }
        }
        if !ctx.quoted && selection.as_sorted_char_range().is_empty() {
            let typed = ui.input(|i| match i.events.as_slice() {
                [Event::Text(t)] if t == "(" || t == ")" => t.chars().next(),
                _ => None,
            });
            if typed == Some('(')
                && ctx.token.end == pos
                && ctx
                    .functions
                    .iter()
                    .any(|f| f.name.eq_ignore_ascii_case(&s[ctx.token.clone()]))
                && (s[pos..].is_empty() || s[pos..].starts_with([')', ',', ';']))
            {
                ui.input_mut(|i| i.events.clear());
                self.closers.push(s.len() - pos + 1);
                replace(ui, id, s, pos..pos, "()", 1);
                return true;
            }
            if typed == Some(')')
                && s[pos..].starts_with(')')
                && self.closers.contains(&(s.len() - pos))
            {
                self.closers.retain(|&offset| offset != s.len() - pos);
                ui.input_mut(|i| i.events.clear());
                let next = selection.primary.index + 1;
                edit::focus(ui, id, next, next);
            }
        }
        false
    }
    pub(super) fn after(
        &mut self,
        ui: &mut Pane,
        out: &FieldResult,
        s: &mut String,
        r: Rect,
        inline: bool,
    ) -> bool {
        let id = out.response.id;
        let Some(selection) = out.cursor_range else {
            if self.owner == Some(id)
                && out.response.lost_focus()
                && !self.hidden
                && s.starts_with('=')
                && self.cursor.end <= s.len()
                && s.is_char_boundary(self.cursor.end)
            {
                let ctx = context(s, self.cursor.end);
                if !ctx.functions.is_empty() {
                    self.panel(ui, id, &ctx, r, inline);
                }
            }
            return false;
        };
        if !s.starts_with('=') || ui.input(|i| i.preedit.is_some()) {
            *self = Self::default();
            return false;
        }
        let sel = selection.as_sorted_char_range();
        let range = byte(s, sel.start)..byte(s, sel.end);
        if self.owner != Some(id) {
            *self = Self::default();
            self.owner = Some(id);
        }
        if range != self.cursor || out.response.changed() {
            self.hidden = false;
            self.selected = 0;
        }
        self.cursor = range.clone();
        self.refs = references(s);
        let mut ctx = context(s, byte(s, selection.primary.index));
        self.pick = None;
        if !range.is_empty() {
            ctx.functions.clear();
        }
        if !ctx.quoted && range.start > 0 {
            if let Some(reference) = self
                .refs
                .iter()
                .find(|f| f.span.start <= range.start && range.end <= f.span.end && f.local)
            {
                self.pick = Some(reference.span.clone());
            } else if operand(&s[..range.start])
                && (!range.is_empty()
                    || s[range.end..]
                        .trim_start()
                        .chars()
                        .next()
                        .is_none_or(|c| "),;+-*/^&=<>".contains(c)))
            {
                self.pick = Some(range);
            }
        }
        if !self.hidden
            && let Some(index) = self.panel(ui, id, &ctx, r, inline)
        {
            self.complete(ui, id, s, &ctx, index);
            return true;
        }
        false
    }
    pub(super) fn capture(&mut self, ui: &mut Pane, hit: &Hit, at: Coord) -> bool {
        let Some(id) = self.owner else { return false };
        if self.pick.is_none()
            || !(hit.clicked()
                || hit.dragged()
                || hit.drag_stopped()
                || (hit.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())))
        {
            return false;
        }
        ui.memory_mut(|m| m.request_focus(id));
        self.drag.get_or_insert(at);
        true
    }
    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub(super) fn insert(
        &mut self,
        ui: &mut Pane,
        s: &mut String,
        to: Coord,
        rows: Option<&[usize]>,
    ) -> bool {
        let (Some(start), Some(id), Some(span)) = (self.drag, self.owner, self.pick.clone()) else {
            return false;
        };
        if !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
        if s.get(span.clone()).is_none() {
            return false;
        }
        let Some(text) = self.picked(s, span.clone(), start, to, rows) else {
            return false;
        };
        if s[span.clone()] == text {
            return false;
        }
        self.pick = Some(span.start..span.start + text.len());
        replace(ui, id, s, span, &text, 0);
        self.refs = references(s);
        true
    }
    pub(super) fn paint(&self, p: &Brush, rect: Rect, at: Coord) {
        for f in self.refs.iter().filter(|f| f.local).take(64) {
            if (f.lo.0..=f.hi.0).contains(&at.0) && (f.lo.1..=f.hi.1).contains(&at.1) {
                p.rect_filled(rect, 0, f.color.fade(0.10));
                for (edge, a, b) in [
                    (at.0 == f.lo.0, rect.left_top(), rect.right_top()),
                    (at.0 == f.hi.0, rect.left_bottom(), rect.right_bottom()),
                    (at.1 == f.lo.1, rect.left_top(), rect.left_bottom()),
                    (at.1 == f.hi.1, rect.right_top(), rect.right_bottom()),
                ] {
                    if edge {
                        p.line_segment([a, b], Stroke::new(2., f.color));
                    }
                }
                break;
            }
        }
    }
}

pub(super) fn layout(
    u: &Pane,
    s: &str,
    width: f32,
    face: Typeface,
) -> std::sync::Arc<ParagraphLayout> {
    let mut job = AttributedText::default();
    job.width = width;
    styled_parts(s, |s, color| {
        job.append(
            s,
            TextFormat {
                font_id: face,
                color,
                ..Default::default()
            },
        )
    });
    u.text_system(|t| t.layout_job(job))
}

fn styled_parts<'a>(s: &'a str, mut append: impl FnMut(&'a str, Ink)) {
    let mut pos = 0;
    if s.starts_with('=') {
        for r in references(s) {
            append(&s[pos..r.span.start], TEXT);
            pos = r.span.end;
            append(&s[r.span], r.color);
        }
    }
    append(&s[pos..], TEXT);
}

#[test]
fn assistant_colored_text_ranges() {
    let mut parts = vec![];
    styled_parts("=B1+C2&\"A3\"", |part, color| parts.push((part, color)));
    assert_eq!(
        parts,
        [
            ("=", TEXT),
            ("B1", rgb(0x2465ce)),
            ("+", TEXT),
            ("C2", rgb(0xc25b09)),
            ("&\"A3\"", TEXT)
        ]
    );
}
