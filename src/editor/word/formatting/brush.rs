//! One-shot, per-document format painter. Copy values, never source paragraph
//! IDs, relationships, list instances or explicit page breaks.
use super::*;
use qingban::office::word::TextSpan;

#[derive(Clone, Copy)]
pub(in crate::editor) struct FormatBrush {
    style: RunStyle,
    layout: Settings,
    heading: Option<u8>,
}

impl FormatBrush {
    pub(in crate::editor::word) fn toolbar(ui: &mut Pane, d: &Word, v: &mut View) {
        let active = v.word_brush.is_some();
        ui.add_enabled_ui(active || !v.word_selection.protected(), |u| {
            if u.selectable_label(active, "格式刷")
                .on_hover_text("复制当前格式，单击目标段落或拖选文字。Esc 取消")
                .clicked()
                && v.word_brush.take().is_none()
            {
                Self::start(d, v, selection::selected(v));
            }
        });
    }
    pub(in crate::editor::word) fn start(d: &Word, v: &mut View, span: TextSpan) {
        let p = &d.lines[span.start.0];
        let at = span.start.1.min(p.text.chars().count().saturating_sub(1));
        v.word_brush = Some(Self {
            style: p.style_at(at),
            layout: Settings::read(p),
            heading: p.heading_level(),
        });
        v.message("单击目标段落或拖选文字应用格式，Esc 取消");
    }
    pub(in crate::editor::word) fn clear(d: &mut Word, v: &mut View, span: TextSpan) {
        v.word_brush = None;
        let body = Paragraph::default();
        Self {
            style: body.style,
            layout: Settings::read(&body),
            heading: None,
        }
        .apply(d, v, span);
    }
    pub(in crate::editor::word) fn apply(self, d: &mut Word, v: &mut View, span: TextSpan) {
        if v.word_selection.protected()
            || d.lines[v.index].is_toc()
            || d.lines[v.index].has_revisions()
        {
            v.message("选区含表格、域或对象，请分别应用格式");
            return;
        }
        let mut changed = false;
        for i in selection::targets(v, span) {
            let p = &mut d.lines[i];
            let len = p.text.chars().count();
            let range = if span.start == span.end {
                0..len
            } else {
                let Some(r) = span.range(i, len) else {
                    continue;
                };
                r
            };
            if range.is_empty() && (len > 0 || !p.drawings.is_empty() || !p.images.is_empty()) {
                continue;
            }
            let whole = range == (0..len);
            let old = Settings::read(p);
            let old_heading = p.heading_level();
            changed |= p.paint_format(range, self.style);
            if !whole {
                continue;
            }
            let mut layout = Settings {
                page: old.page,
                list: old.list,
                ..self.layout
            };
            if p.cell.is_some() || old.list.is_some() {
                layout.left = old.left;
                layout.right = old.right;
                layout.first = old.first;
            }
            if p.cell.is_none()
                && (old_heading != self.heading || p.heading_level() != self.heading)
            {
                p.set_heading_level(self.heading);
                changed = true;
            }
            if old != layout {
                layout.apply(old, p);
                changed = true;
            }
        }
        if changed {
            v.edit();
            selection::restore_focus(v);
        }
    }
}
