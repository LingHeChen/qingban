//! Formula-bar controls keep the current field alive while the pointer is down.
use super::*;

pub(in crate::editor::grid) fn end_edit(ui: &Pane, v: &mut View, sh: &mut Sheet, cancel: bool) {
    let at = v.grid.physical(v.grid.at);
    if cancel
        && let Some(old) = v.grid.original.take()
        && sh.complete()
        && sh.set(at, old)
    {
        v.typing(group(at));
    }
    if let Some(id) = v.grid.editor {
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    v.grid.expanded = false;
    v.grid.reset();
    ui.ctx().request_repaint();
}

fn keep(ui: &Pane, grid: &GridState) {
    if let Some(id) = grid.editor {
        ui.memory_mut(|m| m.request_focus(id));
    }
}

fn insert_function(ui: &mut Pane, sh: &mut Sheet, v: &mut View, name: &str) {
    let at = v.grid.physical(v.grid.at);
    let mut value = sh.input(at).into_owned();
    let id = field_id(ui, v, false);
    if v.grid.editor.is_none() {
        v.grid.original = Some(value.clone());
    }
    let mut span = 0..value.len();
    let mut arg = String::new();
    if value.starts_with('=') {
        let sel = v
            .grid
            .editor
            .and_then(|owner| TextField::range(ui.ctx(), owner))
            .map(|r| r.as_sorted_char_range())
            .map(|r| byte(&value, r.start)..byte(&value, r.end))
            .unwrap_or(value.len()..value.len());
        let ctx = context(&value, sel.start);
        if sel.start > 0 && !sel.is_empty() && !ctx.quoted {
            arg = value[sel.clone()].to_string();
            span = sel;
        } else if !ctx.functions.is_empty() && !value[ctx.token.end..].starts_with('(') {
            span = ctx.token;
        } else if !ctx.quoted
            && operand(&value[..sel.start])
            && value[sel.end..]
                .trim_start()
                .chars()
                .next()
                .is_none_or(|c| matches!(c, ')' | ',' | ';'))
        {
            span = sel;
        } else {
            span = 1..value.len();
            arg = value[1..].into();
        }
    } else if !value.is_empty() {
        arg = if value.parse::<f64>().is_ok() {
            value.clone()
        } else {
            format!("\"{}\"", value.replace('"', "\"\""))
        };
    }
    let prefix = if span.start == 0 { "=" } else { "" };
    let suffix = value.len() - span.end + 1;
    replace(
        ui,
        id,
        &mut value,
        span,
        &format!("{prefix}{name}({arg})"),
        1,
    );
    v.grid.inline = false;
    v.grid.focus = false;
    v.grid.editor = Some(id);
    v.grid.assistant.owner = Some(id);
    v.grid.assistant.closers.push(suffix);
    v.grid.assistant.hidden = false;
    prepare::text(v, sh, value);
}

pub(in crate::editor::grid) fn controls(
    ui: &mut Pane,
    r: Rect,
    sh: &mut Sheet,
    v: &mut View,
) -> f32 {
    let center = r.left_center();
    let fx = hit(
        ui,
        Rect::from_center_size(center + vec2(121., 0.), vec2(36., 28.)),
        "insert-function",
    )
    .on_hover_text("插入函数");
    if fx.hovered() {
        ui.painter().rect_filled(fx.rect, 5, HOVER);
    }
    if fx.is_pointer_button_down_on() || fx.clicked() || Popup::is_open(ui.ctx(), fx.id) {
        keep(ui, &v.grid);
    }
    let mut choice = None;
    fx.dropdown_menu(|u| {
        for f in FUNCTIONS {
            if u.button(format!("{}    {}", f.name, f.description))
                .on_hover_text(format!("示例  ={}", f.example))
                .clicked()
            {
                choice = Some(f.name);
                u.close();
            }
        }
    });
    if let Some(name) = choice {
        insert_function(ui, sh, v, name);
    }
    if v.grid.editor.is_none() {
        return 147.;
    }
    for (x, icon, tip, color, cancel) in [
        (156., "✕", "取消编辑  Esc", RED, true),
        (186., "✓", "确认编辑", GREEN, false),
    ] {
        let rect = Rect::from_center_size(center + vec2(x, 0.), vec2(28., 26.));
        let btn = hit(ui, rect, ("formula-action", cancel)).on_hover_text(tip);
        if btn.is_pointer_button_down_on() {
            keep(ui, &v.grid);
        }
        if btn.hovered() {
            ui.painter().rect_filled(rect, 5, color.fade(0.11));
        }
        label(
            ui.painter(),
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            heavy(16.),
            color,
        );
        if btn.clicked() {
            end_edit(ui, v, sh, cancel);
            return 147.;
        }
    }
    209.
}

pub(in crate::editor::grid) fn preview_width(r: Rect) -> f32 {
    (r.width() - 470.).clamp(0., (r.width() * 0.36).min(370.))
}
impl Assistant {
    fn details(&self, calc: &mut Calc<'_>) -> String {
        if self.refs.is_empty() || self.refs.iter().any(|f| !f.local) {
            return String::new();
        }
        if self.refs.len() <= 2 && self.refs.iter().all(|r| r.lo == r.hi) {
            return self
                .refs
                .iter()
                .filter_map(|r| {
                    calc.value(r.lo).ok()?;
                    let value = truncate(&calc.display(r.lo), 16);
                    Some(format!(
                        "{} = {}",
                        address(r.lo),
                        if value.is_empty() { "空白" } else { &value }
                    ))
                })
                .collect::<Vec<_>>()
                .join("    ");
        }
        if self.refs.len() == 1 {
            let f = &self.refs[0];
            format!("引用 {} 个单元格", region_size(f.lo, f.hi))
        } else {
            format!("{} 处引用", self.refs.len())
        }
    }
    pub(in crate::editor::grid) fn preview(
        &mut self,
        ui: &mut Pane,
        bar: Rect,
        at: Coord,
        calc: &mut Calc<'_>,
        pending: &mut Vec<Coord>,
        changed: bool,
    ) {
        if !self.editing() {
            return;
        }
        let width = preview_width(bar);
        let available = width - self.warning_width();
        if available < 110. {
            return;
        }
        let now = ui.input(|i| i.time);
        if changed || self.dragging() {
            self.ready_at = now.map_or(0., |t| t + 0.12);
        }
        let (result, details, color) =
            if changed || self.dragging() || now.is_some_and(|t| t < self.ready_at) {
                // The normal grid paint may already have queued this cell.
                pending.retain(|&cell| cell != at);
                ui.ctx().request_repaint_after(Duration::from_millis(125));
                ("等待计算…".to_string(), String::new(), SUB)
            } else {
                match calc.value(at) {
                    Ok(_) => {
                        let value = truncate(&calc.display(at), 90);
                        (
                            format!(
                                "结果  {}",
                                if value.is_empty() {
                                    "空文本"
                                } else {
                                    &value
                                }
                            ),
                            self.details(calc),
                            GREEN,
                        )
                    }
                    Err(CalcError::Pending) => {
                        if !pending.contains(&at) {
                            pending.push(at);
                        }
                        ("正在计算…".into(), String::new(), SUB)
                    }
                    Err(CalcError::Unsupported) => ("暂无预览".into(), String::new(), SUB),
                    Err(e) => (e.label().into(), String::new(), RED),
                }
            };
        let area = Rect::from_min_size(
            bar.right_center() - vec2(40. + width, 13.),
            vec2(available - 5., 26.),
        );
        let p = ui.painter().with_clip_rect(area);
        p.rect_filled(area, 5, color.fade(0.08));
        let start = area.left_center() + vec2(9., 0.);
        let face = heavy(13.);
        let used = p.layout_no_wrap(result.clone(), face, color).size().x;
        label(&p, start, Align2::LEFT_CENTER, &result, face, color);
        if !details.is_empty()
            && used + p.layout_no_wrap(details.clone(), font(12.), TEXT).size().x + 34.
                <= area.width()
        {
            label(
                &p,
                start + vec2(16. + used, 0.),
                Align2::LEFT_CENTER,
                &details,
                font(12.),
                TEXT,
            );
        }
        let tip = if details.is_empty() {
            result
        } else {
            format!("{result}    {details}")
        };
        ui.interact(area, ui.id().with("formula-preview"), Interaction::hover())
            .on_hover_text(tip);
    }
}
