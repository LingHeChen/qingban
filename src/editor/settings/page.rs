use super::widgets::*;
use super::*;

const SECTIONS: [(Section, Icon, &str); 5] = [
    (Section::General, Icon::Panel, "通用"),
    (Section::Reading, Icon::Book, "阅读与目录"),
    (Section::Files, Icon::Folder, "默认打开方式"),
    (Section::Privacy, Icon::Key, "备份与隐私"),
    (Section::About, Icon::Info, "关于与更新"),
];

fn general(ui: &Pane, r: Rect, prefs: &mut Preferences, swipes: &mut PageSwipes) {
    title(ui, band(r, 0., 24.), "外观", "");
    themes(ui, band(r, 35., 104.), &mut prefs.appearance);
    let h = ((r.height() - 166.) / 4.).min(81.);
    rule(ui, r, 154.);
    let row = |n: f32| band(r, 164. + n * h, h);
    let zoom = row(0.);
    title(ui, zoom, "默认缩放", "新打开的文档、表格和 Markdown");
    choices(ui, right(zoom, 276., 34.), "zoom", &ZOOMS, &mut prefs.zoom);
    title(ui, row(1.), "触控板边缘翻页", "适用于单页预览和演示");
    choices(
        ui,
        right(row(1.), 276., 34.),
        "swipes",
        &[
            (PageSwipes::Both, "横纵滑动"),
            (PageSwipes::Horizontal, "仅横滑"),
            (PageSwipes::Off, "关闭"),
        ],
        swipes,
    );
    rule(ui, r, 164. + 2. * h);
    toggle(
        ui,
        row(2.),
        "减少动态效果",
        "新打开的演示文稿将减少过渡与对象动画",
        &mut prefs.reduce_motion,
    );
    toggle(
        ui,
        row(3.),
        "仅手动翻页",
        "新打开的演示文稿将忽略自动换页计时",
        &mut prefs.manual_slides,
    );
}
fn reading(ui: &Pane, r: Rect, prefs: &mut Preferences) -> bool {
    label(
        ui.painter(),
        r.min + vec2(0., 10.),
        Align2::LEFT_CENTER,
        "以下默认值用于新打开的文件，已打开的文件保留当前视图。",
        font(13.),
        SUB,
    );
    let h = ((r.height() - 40.) / 5.).min(74.);
    let row = |n: f32| band(r, 36. + n * h, h);
    choice_row(
        ui,
        row(0.),
        "PDF 缩放",
        &[
            (PdfScale::Page, "适合页面"),
            (PdfScale::Width, "适合页宽"),
            (PdfScale::Actual, "实际大小"),
        ],
        &mut prefs.pdf_scale,
    );
    toggle(
        ui,
        row(1.),
        "显示 PDF 侧栏",
        "在左侧查看页面缩略图或书签",
        &mut prefs.pdf_outline,
    );
    rule(ui, r, 36. + h * 2.);
    choice_row(
        ui,
        row(2.),
        "Markdown 打开方式",
        &[
            (MarkdownView::Live, "即时编辑"),
            (MarkdownView::Preview, "查看"),
        ],
        &mut prefs.markdown,
    );
    toggle(
        ui,
        row(3.),
        "显示 Markdown 目录",
        "通过标题快速定位章节",
        &mut prefs.md_outline,
    );
    rule(ui, r, 36. + h * 4.);
    title(
        ui,
        row(4.),
        "目录宽度",
        "拖动侧栏边缘调整，双击可恢复默认宽度",
    );
    press(
        ui,
        right(row(4.), 116., 32.),
        "重置目录宽度",
        false,
        prefs.pdf_width.is_some() || prefs.md_width.is_some(),
    )
}

impl App {
    fn privacy(&mut self, ui: &Pane, r: Rect, prefs: &mut Preferences, recovery_off: &mut bool) {
        let h = ((r.height() - 24.) / 5.).min(86.);
        let row = |n: f32| band(r, n * h, h);
        let mut backup = !*recovery_off;
        toggle(
            ui,
            row(0.),
            "自动备份未保存的更改",
            "暂停编辑 5 秒或连续编辑 45 秒后备份到本机",
            &mut backup,
        );
        *recovery_off = !backup;
        title(
            ui,
            row(1.),
            "文档恢复",
            "查看或恢复本地备份，备份文件未单独加密",
        );
        if press(ui, right(row(1.), 117., 32.), "打开恢复中心", false, true) {
            self.open_recovery(ui.ctx());
        }
        rule(ui, r, h * 2.);
        let mut recent = !prefs.private_recent;
        toggle(
            ui,
            row(2.),
            "记录最近使用的文件",
            "关闭后不再添加记录，已有记录和星标保留",
            &mut recent,
        );
        prefs.private_recent = !recent;
        let count = self.home.files.recent.len();
        let clear = row(3.);
        if self.settings.confirm_clear {
            title(
                ui,
                clear,
                "清空最近使用记录？",
                "只移除列表记录，保留原文件和星标",
            );
            if press(
                ui,
                right(clear, 76., 32.).translate(vec2(-111., 0.)),
                "取消",
                false,
                true,
            ) {
                self.settings.confirm_clear = false;
            } else if press(ui, right(clear, 102., 32.), "确认清空", true, true) {
                let recent = std::mem::take(&mut self.home.files.recent);
                if self.home.persist().is_err() {
                    self.home.files.recent = recent;
                    self.say("未能清空最近使用记录", true);
                } else {
                    self.home.index();
                }
                self.settings.confirm_clear = false;
            }
        } else {
            title(ui, clear, "最近使用", &format!("已记录 {count} 个文件"));
            if press(ui, right(clear, 117., 32.), "清空记录", false, count > 0) {
                self.settings.confirm_clear = true;
            }
        }
        #[cfg(feature = "mcp")]
        {
            rule(ui, r, h * 4.);
            let status = if self.agent.full_control() {
                "已开启完全控制"
            } else if self.agent.granted() {
                "已授权部分内容"
            } else if self.agent.enabled() {
                "已开启，尚未授权内容"
            } else {
                "未开启"
            };
            title(ui, row(4.), "本机 MCP", status);
            if press(ui, right(row(4.), 117., 32.), "连接与权限", false, true) {
                self.prompt = Some(Prompt::Agent);
            }
        }
    }

    fn about(&mut self, ui: &Pane, r: Rect) {
        let p = ui.painter();
        let header = band(r, 2., 87.);
        let center = header.left_center() + vec2(19., 0.);
        let shape = |pts: &[(f32, f32)], color| {
            p.add(Primitive::convex_polygon(
                pts.iter().map(|&(x, y)| center + vec2(x, y)).collect(),
                color,
                Stroke::NONE,
            ))
        };
        shape(
            &[(-18., -13.), (-4., -20.), (-4., 13.), (-18., 20.)],
            pair(0x00463f, 0xb6f4e3),
        );
        shape(&[(-1., -15.), (19., -15.), (10., 0.), (-1., 0.)], GREEN);
        shape(
            &[(-1., 3.), (10., 3.), (19., 17.), (-1., 17.)],
            pair(0x4eb69d, 0x3daa91),
        );
        label(
            p,
            header.left_center() + vec2(56., -10.),
            Align2::LEFT_CENTER,
            "轻办",
            heavy(21.),
            INK,
        );
        label(
            p,
            header.left_center() + vec2(56., 15.),
            Align2::LEFT_CENTER,
            format!("版本 {}", crate::update::CURRENT),
            font(13.),
            SUB,
        );
        if press(ui, right(header, 112., 34.), "检查更新", true, true) {
            self.open_updates(ui.ctx());
        }
        rule(ui, r, 99.);
        let info = self.update_details();
        let mut automatic = info.automatic;
        toggle(
            ui,
            band(r, 109., 74.),
            "启动时检查更新",
            "发现新版本时显示提醒，由你决定何时安装",
            &mut automatic,
        );
        if automatic != info.automatic {
            self.update_action(ui.ctx(), "update_auto");
        }
        if info.save_failed {
            label(
                p,
                r.min + vec2(0., 186.),
                Align2::LEFT_CENTER,
                "更新设置未能保存，请重试。",
                font(12.),
                RED,
            );
        }
        rule(ui, r, 205.);
        let help = band(r, 219., 72.);
        title(ui, help, "键盘与触控板", "查看各类文档的常用快捷键和手势");
        if press(ui, right(help, 112., 32.), "查看快捷键", false, true) {
            self.prompt = Some(Prompt::Help);
        }
    }

    fn category(&mut self, ui: &Pane, r: Rect) {
        let files = &self.home.files;
        let before = (files.preferences, files.page_swipes, files.recovery_off);
        let (mut prefs, mut swipes, mut recovery_off) = before;
        let mut reset = false;
        match self.settings.section {
            Section::General => general(ui, r, &mut prefs, &mut swipes),
            Section::Reading => {
                reset = reading(ui, r, &mut prefs);
                if reset {
                    prefs.pdf_width = None;
                    prefs.md_width = None;
                }
            }
            Section::Files => self.settings.files.show(ui, r),
            Section::Privacy => self.privacy(ui, r, &mut prefs, &mut recovery_off),
            Section::About => self.about(ui, r),
        }
        let after = (prefs, swipes, recovery_off);
        if before != after {
            let file = &mut self.home.files;
            (file.preferences, file.page_swipes, file.recovery_off) = after;
            if self.home.persist().is_err() {
                let file = &mut self.home.files;
                (file.preferences, file.page_swipes, file.recovery_off) = before;
                self.say("未能保存设置，已保留原设置", true);
            } else {
                if reset {
                    for tab in &mut self.tabs {
                        tab.view.rail = Default::default();
                    }
                }
                // The next frame resolves text, native chrome and canvas colours together.
            }
            ui.ctx().request_repaint();
        }
    }

    pub(in crate::editor) fn settings_dialog(&mut self, ctx: &CanvasContext) {
        let screen = ctx.content_rect();
        let mut close = ctx.input_mut(|i| {
            i.consume_key(Modifiers::COMMAND, Key::Comma)
                || i.consume_key(Modifiers::COMMAND, Key::W)
        });
        let dialog = Modal::new(Id::new("settings"))
            .backdrop_color(Ink::from_black_alpha(if dark() { 110 } else { 61 }))
            .frame(
                Frame::new()
                    .fill(WHITE)
                    .stroke(Stroke::new(1., LINE))
                    .corner_radius(12),
            )
            .show(ctx, |ui| {
                ui.set_width((screen.width() - 40.).clamp(765., 846.));
                ui.set_height((screen.height() - 68.).clamp(240., 578.));
                let panel = ui.max_rect();
                let p = ui.painter();
                let nav =
                    Rect::from_min_size(panel.min + vec2(1., 1.), vec2(184., panel.height() - 2.));
                p.rect_filled(nav, 11, PALE);
                p.rect_filled(
                    Rect::from_min_max(nav.min + vec2(32., 0.), nav.max),
                    0,
                    PALE,
                );
                line(p, nav.right_top(), nav.right_bottom(), LINE);
                label(
                    p,
                    nav.min + vec2(23., 34.),
                    Align2::LEFT_CENTER,
                    "设置",
                    heavy(20.),
                    INK,
                );
                let mut heading = "";
                let step = ((nav.height() - 108.) / SECTIONS.len() as f32).min(46.);
                for (i, (section, icon_id, name)) in SECTIONS.into_iter().enumerate() {
                    let area = band(nav, 66. + i as f32 * step, step - 5.).shrink2(vec2(12., 0.));
                    let h = target(ui, area, ("settings-section", i));
                    if h.clicked() && section != self.settings.section {
                        self.settings.section = section;
                        self.settings.confirm_clear = false;
                        self.refresh_associations(ctx);
                        ctx.request_repaint();
                    }
                    let active = section == self.settings.section;
                    if active {
                        heading = name;
                        p.rect_filled(area, 7, MINT);
                    } else if h.hovered() {
                        p.rect_filled(area, 7, HOVER);
                    }
                    on_center(
                        p,
                        icon_id,
                        area.left_center() + vec2(22., 0.),
                        18.,
                        if active { GREEN } else { SUB },
                    );
                    label(
                        p,
                        area.left_center() + vec2(43., 0.),
                        Align2::LEFT_CENTER,
                        name,
                        if active { heavy(14.) } else { font(14.) },
                        if active { GREEN } else { TEXT },
                    );
                }
                label(
                    p,
                    nav.left_bottom() + vec2(24., -26.),
                    Align2::LEFT_CENTER,
                    format!("轻办  v{}", crate::update::CURRENT),
                    font(12.5),
                    SUB,
                );
                let content =
                    Rect::from_min_max(panel.min + vec2(213., 67.), panel.max - vec2(28., 22.));
                label(
                    p,
                    content.min - vec2(0., 32.),
                    Align2::LEFT_CENTER,
                    heading,
                    heavy(19.),
                    INK,
                );
                let button =
                    Rect::from_center_size(panel.right_top() + vec2(-33., 33.), Delta::splat(30.));
                let h = target(ui, button, "settings-close").on_hover_text("关闭设置  Esc");
                if h.hovered() {
                    p.rect_filled(button, 6, HOVER);
                }
                on_center(p, Icon::Close, button.center(), 18., TEXT);
                close |= h.clicked();
                // Keep the title, close button and navigation fixed on short screens.
                const MIN_BODY: f32 = 487. - 67. - 22.;
                if content.height() < MIN_BODY {
                    let mut viewport = content;
                    viewport.max.x += 14.; // Scrollbar in the right margin, clear of switches.
                    let mut pane = sub(ui, viewport, ("settings-body", heading));
                    Scroller::vertical().show(&mut pane, |ui| {
                        ui.set_width(content.width());
                        ui.set_height(MIN_BODY);
                        self.category(ui, ui.max_rect());
                    });
                } else {
                    self.category(ui, content);
                }
            });
        if self.prompt != Some(Prompt::Settings) {
            self.settings.previous = None;
            ctx.request_repaint();
        } else if close || dialog.should_close() {
            self.leave_settings(ctx)
        }
    }
}
