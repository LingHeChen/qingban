use super::associations::{self, Action, EXTENSIONS, Status};
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

type Selection = [bool; EXTENSIONS.len()];

#[derive(Default)]
pub(super) struct FileHandlers {
    status: Option<Status>,
    selected: Selection,
    pending: Option<Receiver<Result<Status, String>>>,
    error: Option<String>,
    applying: bool,
}
impl FileHandlers {
    pub(super) fn clear_selection(&mut self) {
        self.selected.fill(false);
    }
    pub(super) fn refresh(&mut self, ctx: &CanvasContext) {
        self.start(ctx, None)
    }

    fn start(&mut self, ctx: &CanvasContext, selection: Option<Selection>) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.waker();
        self.error = None;
        self.applying = selection.is_some();
        match std::thread::Builder::new()
            .name("file-handlers".into())
            .spawn(move || {
                let result = match selection {
                    Some(types) => associations::apply(types),
                    None => associations::inspect(),
                };
                if tx.send(result).is_ok() {
                    wake.request_repaint()
                }
            }) {
            Ok(_) => self.pending = Some(rx),
            Err(e) => self.error = Some(format!("无法访问系统设置。{e}")),
        }
        ctx.request_repaint();
    }

    fn poll(&mut self, ctx: &CanvasContext) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => {
                // Also cover a worker ending without a result.
                ctx.request_repaint_after(Duration::from_secs(1));
                return;
            }
            Err(TryRecvError::Disconnected) => self.error = Some("读取中断，请刷新后重试".into()),
            Ok(Err(err)) => self.error = Some(err),
            Ok(Ok(s)) => {
                for (sel, already) in self.selected.iter_mut().zip(s.is_default) {
                    *sel &= !already && s.action == Action::Direct;
                }
                self.status = Some(s);
            }
        }
        self.applying = false;
        self.pending = None;
    }
}

const FORMATS: [(Kind, &str); 9] = [
    (Kind::Word, "Word 文档"),
    (Kind::Word, "旧版 Word 文档"),
    (Kind::Sheet, "Excel 表格"),
    (Kind::Sheet, "旧版 Excel 表格"),
    (Kind::Csv, "CSV 表格"),
    (Kind::Slides, "PowerPoint 演示文稿"),
    (Kind::Slides, "旧版 PowerPoint 演示文稿"),
    (Kind::Pdf, "PDF 文档"),
    (Kind::Markdown, "Markdown 文档"),
];

impl FileHandlers {
    fn mark(ui: &Pane, center: Location, selected: bool, enabled: bool) {
        let box_rect = Rect::from_center_size(center, Delta::splat(15.));
        let p = ui.painter();
        if selected {
            p.rect_filled(box_rect, 4, if enabled { GREEN } else { MINT });
            on_center(
                p,
                Icon::Check,
                center,
                14.,
                if enabled { WHITE } else { GREEN },
            );
        } else {
            frame(p, box_rect, 4, WHITE, if enabled { LIGHT } else { LINE });
        }
    }

    pub(super) fn show(&mut self, ui: &Pane, area: Rect) {
        use widgets::*;
        self.poll(ui.ctx());
        let p = ui.painter();
        let waiting = self.pending.is_some();
        let status = self.status.as_ref();
        let action = status.map_or(Action::Unavailable, |s| s.action);
        let direct = action == Action::Direct;
        let done = status.map_or([false; 9], |s| s.is_default);
        let already = done.iter().filter(|b| **b).count();
        let selectable = direct && !waiting && already < 9;
        let summary = if waiting {
            if self.applying {
                "正在设置默认应用…"
            } else {
                "正在读取系统设置…"
            }
            .to_owned()
        } else if status.is_none() {
            "未能读取默认应用".to_owned()
        } else {
            format!("已有 {already} / 9 种文件默认用轻办打开")
        };
        let top = band(area, 0., 31.);
        label(
            p,
            top.left_center(),
            Align2::LEFT_CENTER,
            summary,
            font(13.),
            SUB,
        );
        let reload = press(ui, right(top, 59., 28.), "刷新", false, !waiting);
        let count = self.selected.iter().filter(|b| **b).count();
        if selectable {
            let all = already + count == 9;
            if press(
                ui,
                right(top, 84., 28.).translate(vec2(-68., 0.)),
                if all { "取消全选" } else { "全选剩余" },
                false,
                true,
            ) {
                self.selected = done.map(|d| !d && !all);
            }
        }
        let header = band(area, 40., 29.);
        p.rect_filled(header, 4, PALE);
        let col = if direct { 42. } else { 14. };
        for (x, name) in [
            (col, "格式"),
            (col + 102., "类型"),
            (area.width() - 169., "当前默认应用"),
        ] {
            label(
                p,
                header.left_center() + vec2(x, 0.),
                Align2::LEFT_CENTER,
                name,
                font(12.),
                SUB,
            );
        }
        let height = ((area.height() - 69. - 77.) / 9.).clamp(27., 44.);
        for (i, (kind, label_text)) in FORMATS.iter().enumerate() {
            let row = band(area, 69. + i as f32 * height, height);
            let left = row.left_center();
            if selectable && !done[i] {
                let hit = target(ui, row, ("association", i));
                if hit.hovered() {
                    p.rect_filled(row, 4, HOVER);
                }
                if hit.clicked() {
                    self.selected[i] = !self.selected[i];
                }
            }
            if direct {
                Self::mark(
                    ui,
                    left + vec2(19., 0.),
                    done[i] || self.selected[i],
                    selectable && !done[i],
                );
            }
            home::file_icon(p, left + vec2(col + 7., 0.), 17., *kind);
            label(
                p,
                left + vec2(col + 25., 0.),
                Align2::LEFT_CENTER,
                EXTENSIONS[i].to_ascii_uppercase(),
                heavy(12.5),
                TEXT,
            );
            label(
                p,
                left + vec2(col + 102., 0.),
                Align2::LEFT_CENTER,
                label_text,
                font(13.),
                TEXT,
            );
            let app = if done[i] {
                "轻办"
            } else {
                status
                    .and_then(|s| s.current[i].as_deref())
                    .unwrap_or(if waiting { "…" } else { "未指定" })
            };
            let current = right(row, 169., height);
            let color = if done[i] { GREEN } else { TEXT };
            let layout = p.layout_no_wrap(app.to_string(), font(13.), color);
            if layout.size().x > current.width() - 8. {
                ui.interact(current, ui.id().with(("app", i)), Interaction::hover())
                    .on_hover_text(app);
            }
            p.with_clip_rect(current.shrink2(vec2(0., 1.))).paragraph(
                current.left_center() - vec2(0., layout.size().y * 0.5),
                layout,
            );
            rule(ui, row, height);
        }
        let count = self.selected.iter().filter(|b| **b).count();
        let footer = band(area, area.height() - 60., 54.);
        let message = self
            .error
            .as_deref()
            .or_else(|| status.map(|s| s.message.as_str()).filter(|s| !s.is_empty()))
            .unwrap_or(if already == 9 {
                "所有支持的格式均已关联。"
            } else if direct {
                "勾选要关联的格式，确认后由 macOS 更改默认应用。"
            } else {
                ""
            });
        let note = p.layout(
            message.to_owned(),
            font(12.5),
            if self.error.is_some() { RED } else { SUB },
            footer.width() - 161.,
        );
        p.with_clip_rect(footer)
            .paragraph(footer.left_center() - vec2(0., note.size().y * 0.5), note);
        let caption = if waiting && self.applying {
            "正在设置…".into()
        } else if action == Action::SystemSettings {
            "打开系统设置".into()
        } else if already == 9 {
            "已全部设为默认".into()
        } else if count == 0 {
            "设为默认".into()
        } else {
            format!("设为默认（{count}）")
        };
        let allowed = !waiting && (action == Action::SystemSettings || (direct && count > 0));
        if reload {
            self.refresh(ui.ctx());
        } else if press(ui, right(footer, 145., 34.), &caption, true, allowed) {
            self.start(
                ui.ctx(),
                Some(if direct { self.selected } else { [true; 9] }),
            );
        }
    }
}
