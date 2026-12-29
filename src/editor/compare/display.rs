use super::*;

pub(in crate::editor) fn toolbar(ui: &mut Pane, tools: &mut Rect, resume: bool) -> bool {
    let wide = tools.width() > 600. || resume;
    let w = if wide { 86. } else { 58. };
    let r = Rect::from_center_size(tools.right_center() - vec2(w * 0.5 + 3., 0.), vec2(w, 30.));
    tools.max.x = r.left() - 4.;
    let resp = hit(ui, r, "compare-documents");
    if resp.hovered() || resume {
        ui.painter()
            .rect_filled(r, 5, if resume { MINT } else { HOVER });
    }
    label(
        ui.painter(),
        r.center(),
        Align2::CENTER_CENTER,
        if resume {
            "返回比对"
        } else if wide {
            "文档比对"
        } else {
            "比对"
        },
        font(13.5),
        if resume { GREEN } else { TEXT },
    );
    resp.on_hover_text("比对 Word 和 PDF 的页面、文件结构与正文")
        .clicked()
}

impl Session {
    pub(super) fn show(&mut self, ui: &mut Pane, tabs: &[Tab]) -> Action {
        let area = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(area, 0, WHITE);
        // In a non-fullscreen macOS window AppKit can take the mouse-up
        // over the transparent title bar. Keep all actions below that band.
        let windows = cfg!(windows);
        let standalone_title = window_inset(ui) > 0. || (windows && area.width() < 840.);
        let mut start = area.min;
        if standalone_title {
            let height = if windows { workspace::TAB_HEIGHT } else { 34. };
            let title = Rect::from_min_size(start, vec2(area.width(), height));
            p.rect_filled(title, 0, PALE);
            label(
                &p,
                title.center(),
                Align2::CENTER_CENTER,
                "文档比对",
                heavy(14.),
                INK,
            );
            let mut drag = title;
            if windows {
                drag.max.x -= workspace::CAPTION_WIDTH as f32;
            }
            drag_region(ui, drag);
            start = title.left_bottom();
        }
        let top = Rect::from_min_size(start, vec2(area.width(), 43.));
        let files = Rect::from_min_size(top.left_bottom(), vec2(area.width(), 46.));
        let bottom =
            Rect::from_min_size(area.left_bottom() - vec2(0., 34.), vec2(area.width(), 34.));
        let rest = Rect::from_min_max(files.left_bottom(), bottom.right_top());
        let mut action = Action::None;
        let esc = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if esc {
            if self.choosing.is_some() && self.pair.iter().all(Option::is_some) {
                self.choosing = None;
            } else if self.mode == Mode::Pages && self.pages.zoomed() {
                self.pages.fit();
            } else if self.mode == Mode::Text && self.rows.detail {
                self.rows.collapse();
            } else {
                return Action::Back;
            }
        }
        let mut header = top;
        if windows && !standalone_title {
            p.rect_filled(top, 0, PALE);
            header.max.x -= workspace::CAPTION_WIDTH as f32;
        }
        self.header(ui, header, standalone_title, &mut action);
        let sources = self.tabs(tabs);
        let mut body = sub(ui, Rect::from_min_max(files.min, rest.max), "compare-body");
        if self.importing.is_some() {
            body.disable();
        }
        self.files(&mut body, files, sources, &mut action);
        if let Some(side) = self.choosing {
            self.chooser(&mut body, rest, tabs, side, &mut action);
        } else if self.mode == Mode::Pages && !self.pages.stats.is_empty() {
            self.pages.show(&mut body, rest, &mut action);
        } else if self.mode == Mode::Outline && self.outline.report.is_some() {
            self.outline.show(&mut body, rest, &self.pages, &mut action);
        } else if self.mode == Mode::Text
            && let Some(r) = &self.report
        {
            let initial = self.options;
            self.rows
                .show(&mut body, rest, r, &mut self.options, &mut action);
            if initial != self.options {
                self.text_options_changed();
                ui.ctx().request_repaint();
            }
        } else if self.mode == Mode::Text
            && let Some(error) = &self.text_failure
        {
            let mut msg = sub(&mut body, rest.shrink(24.), "no-words");
            msg.with_layout(Layout::top_down(Align::Center), |u| {
                u.add_space((rest.height() * 0.33).max(0.));
                u.label(Caption::new("无法比对正文文字").font(heavy(17.)).color(INK));
                u.add_space(7.);
                u.label(Caption::new(error.clone()).size(14.).color(SUB));
                u.add_space(12.);
                if theme::action(u, Some(Icon::Book), "查看页面比对", false) {
                    self.mode = Mode::Pages;
                }
            });
        } else if let Some(error) = self.failure.clone() {
            let mut msg = sub(&mut body, rest.shrink(24.), "error");
            msg.with_layout(Layout::top_down(Align::Center), |u| {
                u.add_space((rest.height() * 0.35).max(0.));
                u.label(Caption::new("暂时无法比对").font(heavy(17.)).color(INK));
                u.add_space(7.);
                u.label(Caption::new(error).size(14.).color(RED));
                u.add_space(13.);
                if theme::action(u, None, "重新比对", false) {
                    self.restart();
                }
            });
        } else {
            label(
                &p,
                rest.center(),
                Align2::CENTER_CENTER,
                if self.mode == Mode::Text {
                    "正在核对文字…"
                } else if self.progress.is_empty() {
                    "正在读取文档与排版…"
                } else {
                    &self.progress
                },
                font(15.),
                SUB,
            );
        }
        self.footer(ui, bottom, sources);
        action
    }

    fn header(&mut self, ui: &mut Pane, r: Rect, standalone_title: bool, action: &mut Action) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, PALE);
        let start = r.left() + 9.;
        let y = r.center().y;
        let back = Rect::from_center_size(pos2(start + 33., y), vec2(66., 30.));
        let response = hit(ui, back, "review-back");
        if response.hovered() {
            p.rect_filled(back, 5, HOVER);
        }
        on_center(&p, Icon::Left, pos2(start + 12., y), 16., TEXT);
        label(
            &p,
            pos2(start + 25., y),
            Align2::LEFT_CENTER,
            "返回",
            font(14.),
            TEXT,
        );
        if response.on_hover_text("返回编辑   Esc").clicked() {
            *action = Action::Back;
        }
        line(
            &p,
            pos2(start + 78., y - 10.),
            pos2(start + 78., y + 10.),
            LINE,
        );
        let show_modes = self.choosing.is_none() && self.pair.iter().all(Option::is_some);
        let wide = r.width() >= 942.;
        let show_title = !standalone_title && (wide || !show_modes);
        if show_title {
            label(
                &p,
                pos2(start + 94., y),
                Align2::LEFT_CENTER,
                "文档比对",
                heavy(15.),
                INK,
            );
        }
        let enabled = self.ready() && show_modes;
        let end = r.right()
            - if show_modes {
                if wide { 309. } else { 262. }
            } else {
                0.
            };
        let left = if show_title {
            start + 172.
        } else {
            start + 89.
        };
        let step = ((end - left - 12.) / 3.).clamp(69., 112.);
        let origin = (r.center().x - step * 1.5)
            .min(end - step * 3. - 6.)
            .max(left);
        if show_modes {
            for (i, (mode, name, count)) in [
                (
                    Mode::Pages,
                    "页面比对",
                    (!self.pages.stats.is_empty()).then_some(self.pages.changed.len()),
                ),
                (
                    Mode::Outline,
                    "文件结构",
                    self.outline.report.as_ref().map(|_| self.outline.changes),
                ),
                (
                    Mode::Text,
                    "文字比对",
                    self.report.as_ref().map(|r| r.edits.len()),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = Rect::from_center_size(
                    pos2(origin + (i as f32 + 0.5) * step, y),
                    vec2(step - 3., 30.),
                );
                let h = hit(ui, rect, ("compare-mode", i));
                let active = self.mode == mode;
                if active || h.hovered() {
                    p.rect_filled(rect, 6, if active { MINT } else { HOVER });
                }
                let count = count.filter(|_| step > 84.);
                let color = if active { GREEN } else { TEXT };
                label(
                    &p,
                    rect.center() - vec2(if count.is_some() { 11. } else { 0. }, 0.),
                    Align2::CENTER_CENTER,
                    name,
                    if active { heavy(13.5) } else { font(13.5) },
                    color,
                );
                if let Some(n) = count {
                    let num = if n > 99 {
                        "99+".to_owned()
                    } else {
                        n.to_string()
                    };
                    label(
                        &p,
                        rect.center() + vec2(31., 0.),
                        Align2::CENTER_CENTER,
                        num,
                        font(11.5),
                        if active { GREEN } else { SUB },
                    );
                }
                if h.clicked() {
                    self.mode = mode;
                    ui.ctx().request_repaint();
                }
            }
        }
        drag_region(
            ui,
            Rect::from_min_max(
                pos2(back.right() + 2., r.top()),
                pos2(if show_modes { origin } else { end }, r.bottom()),
            ),
        );
        if enabled {
            let mut controls = strip(
                ui,
                Rect::from_min_max(pos2(end, r.top()), r.max),
                "report-controls",
            );
            controls.spacing_mut().item_spacing.x = 6.;
            if self.exporting {
                controls.disable();
            }
            controls.horizontal_centered(|u| {
                if theme::action(u, wide.then_some(Icon::Copy), "复制报告", false) {
                    *action = Action::Copy;
                }
                if theme::action(u, None, "导出 TXT", false) {
                    *action = Action::Export;
                }
                if self.pages.printable
                    && self.failure.is_none()
                    && theme::action(u, wide.then_some(Icon::Export), "导出 PDF", true)
                {
                    *action = Action::ExportPdf;
                }
            });
        }
        line(&p, r.left_bottom(), r.right_bottom(), LINE);
    }

    fn files(&self, ui: &mut Pane, r: Rect, sources: [Option<&Tab>; 2], action: &mut Action) {
        let p = ui.painter().clone();
        let y = r.center().y;
        let mid = r.center().x;
        for (side, tab) in sources.into_iter().enumerate() {
            let start = if side == 0 { r.left() + 14. } else { mid + 30. };
            let end = if side == 0 {
                mid - 30.
            } else {
                r.right() - 14.
            };
            let rect = Rect::from_min_max(pos2(start, y - 20.), pos2(end, y + 20.));
            let resp = hit(ui, rect, ("choose-file", side));
            let active = self.choosing == Some(side);
            if active || resp.hovered() {
                p.rect_filled(rect, 6, if active { MINT } else { HOVER });
            }
            let tag = if side == 0 { "原稿" } else { "修订稿" };
            label(
                &p,
                pos2(start + 9., y),
                Align2::LEFT_CENTER,
                tag,
                font(13.),
                if active { GREEN } else { SUB },
            );
            let x = start + if side == 0 { 54. } else { 66. };
            let (name, tip) = if let Some(t) = tab {
                home::file_icon(&p, pos2(x, y), 21., t.body.kind());
                (
                    format!("{}{}", t.name, if t.dirty() { " *" } else { "" }),
                    t.path
                        .as_ref()
                        .map_or_else(|| t.name.clone(), |path| path.display().to_string()),
                )
            } else {
                on_center(&p, Icon::Folder, pos2(x, y), 19., GREEN);
                ("选择 Word 或 PDF".to_owned(), format!("选择{tag}"))
            };
            let text_area =
                Rect::from_min_max(pos2(x + 16., rect.top()), pos2(end - 32., rect.bottom()));
            label(
                &p.with_clip_rect(text_area),
                text_area.left_center(),
                Align2::LEFT_CENTER,
                truncate(&name, (text_area.width() / 13.8) as usize),
                heavy(14.),
                INK,
            );
            on_center(&p, Icon::Down, pos2(end - 15., y), 14., SUB);
            if resp.on_hover_text(tip).clicked() {
                *action = Action::Pick(side);
            }
        }
        if self.choosing.is_none() && sources.iter().all(Option::is_some) {
            let swap = Rect::from_center_size(r.center(), vec2(34., 32.));
            let h = hit(ui, swap, "swap");
            if h.hovered() {
                p.rect_filled(swap, 5, MINT);
            }
            let c = if h.hovered() { GREEN } else { SUB };
            for dir in [-1., 1.] {
                let tip = pos2(mid + 8. * dir, y - dir * 3.5);
                let stroke = Stroke::new(1.55_f32, c);
                p.line_segment([tip - vec2(16. * dir, 0.), tip], stroke);
                p.line_segment([tip - vec2(4. * dir, 4. * dir), tip], stroke);
            }
            if h.on_hover_text("交换原稿与修订稿").clicked() {
                *action = Action::Swap;
            }
        }
        line(&p, r.left_bottom(), r.right_bottom(), LINE);
    }

    fn chooser(&self, ui: &mut Pane, r: Rect, tabs: &[Tab], side: usize, action: &mut Action) {
        let list: Vec<_> = tabs
            .iter()
            .filter(|t| eligible(t) && Some(t.id) != self.pair[1 - side])
            .collect();
        let width = (r.width() - 44.).min(594.);
        let offset = if list.is_empty() {
            (r.height() * 0.36).max(4.)
        } else {
            (r.height() * 0.12).min(60.)
        };
        let start = r.center_top() + vec2(-width / 2., offset);
        let mut form = sub(
            ui,
            Rect::from_min_size(start, vec2(width, r.height() - offset - 10.)),
            ("choose", side),
        );
        let title = if side == 0 {
            "选择原稿"
        } else {
            "选择修订稿"
        };
        form.with_layout(Layout::top_down(Align::Center), |u| {
            u.label(Caption::new(title).font(heavy(19.)).color(INK));
            u.add_space(5.);
            u.label(
                Caption::new("在本机比对 PDF、DOCX 或 DOC 的页面、结构和文字")
                    .size(13.5)
                    .color(SUB),
            );
            u.add_space(14.);
            if theme::action(u, Some(Icon::Folder), "从本机选择", true) {
                *action = Action::Browse(side);
            }
            if let Some(id) = self.pair[side]
                && u.selectable_label(false, "取消选择").clicked()
            {
                // Selecting the current file again closes the picker.
                *action = Action::Choose(side, id);
            }
        });
        if list.is_empty() {
            return;
        }
        form.add_space(18.);
        form.label(Caption::new("已打开的文档").size(13.).color(SUB));
        form.add_space(6.);
        Scroller::vertical().id_salt("comparison-tabs").show_rows(
            &mut form,
            55.,
            list.len(),
            |u, range| {
                for j in range {
                    let t = list[j];
                    let (rr, h) = u.allocate_exact_size(
                        vec2(u.available_width() - 10., 55.),
                        Interaction::click(),
                    );
                    let p = u.painter();
                    if h.hovered() {
                        p.rect_filled(rr, 5, HOVER);
                    }
                    home::file_icon(p, rr.left_center() + vec2(23., 0.), 26., t.body.kind());
                    label(
                        p,
                        rr.left_top() + vec2(48., 16.),
                        Align2::LEFT_CENTER,
                        truncate(&t.name, 32),
                        heavy(14.),
                        INK,
                    );
                    let path = t
                        .path
                        .as_ref()
                        .map_or_else(|| "未保存到本机".into(), |p| p.display().to_string());
                    label(
                        &p.with_clip_rect(rr.shrink2(vec2(40., 0.)).intersect(u.clip_rect())),
                        rr.left_top() + vec2(48., 38.),
                        Align2::LEFT_CENTER,
                        &path,
                        font(12.),
                        SUB,
                    );
                    on_center(
                        p,
                        if Some(t.id) == self.pair[side] {
                            Icon::Check
                        } else {
                            Icon::Right
                        },
                        rr.right_center() - vec2(16., 0.),
                        16.,
                        GREEN,
                    );
                    if h.on_hover_cursor(Cursor::PointingHand)
                        .on_hover_text(path)
                        .clicked()
                    {
                        *action = Action::Choose(side, t.id);
                    }
                }
            },
        );
    }

    fn footer(&mut self, ui: &mut Pane, r: Rect, tabs: [Option<&Tab>; 2]) {
        let p = ui.painter().with_clip_rect(r);
        p.rect_filled(r, 0, PALE);
        line(&p, r.left_top(), r.right_top(), LINE);
        let (s, color) = if self.exporting {
            (self.progress.clone(), GREEN)
        } else if self.importing.is_some() {
            ("正在以兼容模式打开 DOC…".into(), SUB)
        } else if let Some((text, time, fail)) = &self.message
            && time.elapsed() < Duration::from_secs(if *fail { 7 } else { 3 })
        {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
            (text.clone(), if *fail { RED } else { GREEN })
        } else {
            self.message = None;
            let warning = self
                .report
                .as_ref()
                .map(Report::warning)
                .unwrap_or_default();
            if self.choosing.is_some() {
                (
                    "选择两份文档，直接比对当前内容，不会改写源文件".to_owned(),
                    SUB,
                )
            } else if self.mode == Mode::Text && !warning.is_empty() {
                (warning, pair(0xa26714, 0xffbb6c))
            } else if let Some(tab) = tabs
                .into_iter()
                .flatten()
                .find(|t| !t.import_warning.is_empty())
            {
                (
                    format!("兼容模式 · {}", tab.import_warning),
                    pair(0xa26714, 0xffbb6c),
                )
            } else if self.mode == Mode::Pages
                && let Some(page) = self.pages.stats.get(self.pages.index)
            {
                (
                    format!(
                        "{}     ·     单击页面切换缩放，放大后拖动可同步查看两侧     ·     ←  → 翻页",
                        page.description()
                    ),
                    SUB,
                )
            } else if self.mode == Mode::Outline
                && let Some(report) = &self.outline.report
            {
                let note = if report.notes.is_empty() {
                    "推断项来自版面识别，可点开对照页面确认".into()
                } else {
                    report.notes.join("  ")
                };
                (note, SUB)
            } else {
                (
                    "页面按轻办排版显示，扫描件可核对外观，文字比对仅检查可提取的正文".to_owned(),
                    SUB,
                )
            }
        };
        label(
            &p,
            r.left_center() + vec2(17., 0.),
            Align2::LEFT_CENTER,
            truncate(&s, ((r.width() - 40.) / 12.5) as usize),
            font(12.5),
            color,
        );
        if s.chars().count() as f32 * 12.5 > r.width() - 40. {
            ui.interact(r, ui.id().with("compare-note"), Interaction::hover())
                .on_hover_text(s);
        }
    }
}
