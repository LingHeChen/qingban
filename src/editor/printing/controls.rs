use super::*;
use qingban::office::sheet::address;

use crate::editor::form::{choose, field, note, rule, segments};
fn input(ui: &mut Pane, value: &mut String, hint: &str) {
    let width = ui.available_width();
    ui.add(
        TextField::singleline(value)
            .desired_width(width - 16.)
            .hint_text(hint)
            .font(font(13.))
            .char_limit(4096)
            .min_size(vec2(width, 30.))
            .margin(Margin::symmetric(8, 4))
            .vertical_align(Align::Center),
    );
}
fn check(ui: &mut Pane, v: &mut bool, name: &str) -> bool {
    ui.checkbox(v, Caption::new(name).size(13.5)).changed()
}
fn pair(ui: &mut Pane, a: (&mut bool, &str), b: (&mut bool, &str)) {
    ui.columns(2, |u| {
        check(&mut u[0], a.0, a.1);
        check(&mut u[1], b.0, b.1);
    });
}

impl Preview {
    pub(super) fn sidebar(&mut self, ui: &mut Pane, r: Rect, action: &mut Action) {
        let bottom = Rect::from_min_max(pos2(r.left(), r.bottom() - 87.), r.max);
        let area = Rect::from_min_max(r.min, bottom.right_top());
        let mut settings = sub(ui, area, "print-settings");
        let busy = self.outputting();
        if busy {
            settings.disable()
        }
        Scroller::vertical()
            .id_salt("options")
            .auto_shrink([false, false])
            .show(&mut settings, |u| {
                Frame::new()
                    .inner_margin(Margin::symmetric(19, 15))
                    .show(u, |ui| {
                        ui.set_min_width(area.width() - 38.);
                        self.options(ui);
                    });
            });
        self.actions(ui, bottom, action);
    }
    fn options(&mut self, ui: &mut Pane) {
        ui.spacing_mut().item_spacing.y = 9.;
        ui.spacing_mut().interact_size.y = 29.;
        ui.spacing_mut().button_padding = vec2(8., 5.);
        ui.style_mut().override_font_id = Some(font(13.5));
        ui.horizontal(|u| {
            u.label(Caption::new("打印设置").font(heavy(16.)));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if u.add(Button::new(Caption::new("重置").size(13.).color(GREEN)).frame(false))
                    .clicked()
                {
                    self.reset()
                }
            });
        });
        if matches!(self.kind, Kind::Sheet | Kind::Csv) {
            self.scope_settings(ui)
        }
        if self.excerpt.is_some() {
            field(ui, "内容", |ui| {
                choose(
                    ui,
                    &mut self.selected_text,
                    &[(false, "整篇文档"), (true, "选中文字")],
                )
            });
        }
        if self.editable {
            field(ui, "页码", |u| {
                segments(
                    u,
                    &mut self.choice,
                    &[
                        (PageChoice::All, "全部"),
                        (PageChoice::Current, "当前页"),
                        (PageChoice::Custom, "指定"),
                    ],
                )
            });
            if self.choice == PageChoice::Custom {
                field(ui, "范围", |ui| input(ui, &mut self.range, "例如 1, 3-5"));
            }
        }
        if self.kind == Kind::Markdown {
            let borders = &mut self.settings.markdown_borders;
            pair(
                ui,
                (&mut borders.code, "代码块边框"),
                (&mut borders.mermaid, "Mermaid 边框"),
            );
            note(ui, "只调整外框，代码和图表始终保留。");
        }
        if self.original.is_some() {
            rule(ui);
            note(
                ui,
                "保留原始 PDF 页面。纸张、缩放、份数和双面打印可在系统打印窗口设置。",
            );
            if !self.editable {
                note(ui, "此文件限制提取页面，请在系统打印窗口选择页码。")
            }
        } else {
            rule(ui);
            self.page_settings(ui);
            if matches!(self.kind, Kind::Sheet | Kind::Csv) {
                rule(ui);
                self.grid_settings(ui)
            } else if self.kind == Kind::Slides {
                field(ui, "每页", |u| {
                    choose(
                        u,
                        &mut self.settings.slides_per_page,
                        &[
                            (1, "1 张幻灯片"),
                            (2, "2 张幻灯片"),
                            (4, "4 张幻灯片"),
                            (6, "6 张幻灯片"),
                            (9, "9 张幻灯片"),
                        ],
                    )
                });
            }
            rule(ui);
            let title = if matches!(self.kind, Kind::Sheet | Kind::Csv) {
                "表名页眉"
            } else {
                "文件名页眉"
            };
            pair(
                ui,
                (&mut self.settings.header, title),
                (&mut self.settings.page_numbers, "页脚页码"),
            );
        }
        if self.total() > 0
            && let Err(e) = self.selection()
        {
            ui.add(
                crate::controls::Label::new(Caption::new(e.to_string()).size(12.).color(RED))
                    .wrap(),
            );
        }
        ui.add_space(4.);
    }

    fn scope_settings(&mut self, ui: &mut Pane) {
        let Some(Source::Grid(book, view)) = self.source.as_deref() else {
            return;
        };
        let mut choices = vec![(
            Scope::Current,
            if self.kind == Kind::Csv {
                "全部数据"
            } else {
                "当前工作表"
            },
        )];
        if view.filtered.is_some() {
            choices.push((Scope::Filtered, "筛选结果"))
        }
        let label = if let Some((a, b)) = view.selection {
            if view.filtered.is_some() {
                format!("选区 · {} 行 × {} 列", b.0 - a.0 + 1, b.1 - a.1 + 1)
            } else {
                format!("选区 · {}:{}", address(a), address(b))
            }
        } else {
            String::new()
        };
        if view.selection.is_some() {
            choices.push((Scope::Selection, label.as_str()))
        }
        choices.push((Scope::Area, "指定单元格区域"));
        if book.sheets.iter().filter(|sh| !sh.hidden).count() > 1 {
            choices.push((Scope::Workbook, "整个工作簿"))
        }
        let grid = &mut self.settings.grid;
        let previous = grid.scope;
        field(ui, "内容", |u| choose(u, &mut grid.scope, &choices));
        if grid.scope != previous {
            // Row numbers in saved titles and manual breaks are local to
            // their original scope. Never apply them to unrelated selections.
            if grid.scope == self.defaults.grid.scope {
                grid.repeat = self.defaults.grid.repeat;
                grid.repeat_rows = self.defaults.grid.repeat_rows;
                grid.breaks.clone_from(&self.defaults.grid.breaks);
            } else {
                grid.repeat = 0;
                grid.repeat_rows = 1;
                grid.breaks.clear();
            }
        }
        match grid.scope {
            Scope::Area => {
                field(ui, "区域", |ui| input(ui, &mut grid.area, "例如 A1:H40"));
                if view.filtered.is_some() {
                    note(ui, "按原表行号选取，不应用筛选。")
                }
            }
            Scope::Filtered | Scope::Selection if self.stale => {
                note(ui, "沿用上次筛选的行和顺序。如需更新，请返回重新筛选。")
            }
            Scope::Workbook => note(ui, "按原顺序打印所有可见工作表。"),
            Scope::Current if view.filtered.is_some() => note(ui, "当前工作表包含未通过筛选的行。"),
            _ => {}
        }
    }

    fn page_settings(&mut self, ui: &mut Pane) {
        let s = &mut self.settings;
        let mut paper = Paper::STANDARD.map(|p| (p, p.name())).to_vec();
        if let Paper::Original(_) = self.defaults.paper {
            paper.insert(0, (self.defaults.paper, self.defaults.paper.name()));
        }
        field(ui, "纸张", |u| choose(u, &mut s.paper, &paper));
        field(ui, "方向", |u| {
            segments(u, &mut s.landscape, &[(false, "纵向"), (true, "横向")])
        });
        let d = self.defaults.margins;
        let preset = if self.custom_margin {
            4
        } else if s.margins == d {
            0
        } else if s.margins == [10.; 4] {
            1
        } else if s.margins == [20.; 4] {
            2
        } else if s.margins == [25.4; 4] {
            3
        } else {
            4
        };
        let mut next = preset;
        let first = if self.kind == Kind::Word {
            "文档默认".to_string()
        } else {
            format!("默认   {:.0} mm", d[0])
        };
        let mut opts = vec![(0, first.as_str())];
        for (n, name, mm) in [
            (1, "窄   10 mm", 10.),
            (2, "常规   20 mm", 20.),
            (3, "宽   25.4 mm", 25.4),
        ] {
            if d != [mm; 4] {
                opts.push((n, name))
            }
        }
        opts.push((4, "自定义   mm"));
        field(ui, "页边距", |u| choose(u, &mut next, &opts));
        if next != preset {
            self.custom_margin = next == 4;
            s.margins = match next {
                0 => d,
                1 => [10.; 4],
                2 => [20.; 4],
                3 => [25.4; 4],
                _ => s.margins,
            };
        }
        if next == 4 {
            for row in [[("上", 0), ("下", 2)], [("左", 3), ("右", 1)]] {
                ui.columns(2, |cols| {
                    for (col, (name, i)) in cols.iter_mut().zip(row) {
                        col.horizontal(|u| {
                            u.label(Caption::new(name).size(13.).color(SUB));
                            u.add(
                                DragValue::new(&mut s.margins[i])
                                    .speed(0.25)
                                    .max_decimals(1)
                                    .range(0.0..=150.)
                                    .suffix(" mm"),
                            );
                        });
                    }
                });
            }
        }
    }

    fn grid_settings(&mut self, ui: &mut Pane) {
        let g = &mut self.settings.grid;
        field(ui, "缩放", |u| {
            choose(
                u,
                &mut g.scale,
                &[
                    (Scale::Width, "所有列放在一页"),
                    (Scale::Actual, "实际大小"),
                    (Scale::OnePage, "整表放在一页"),
                    (Scale::Percent, "自定义比例"),
                ],
            )
        });
        if g.scale == Scale::Percent {
            field(ui, "比例", |u| {
                u.add(DragValue::new(&mut g.percent).range(10..=200).suffix("%"));
            });
        }
        if g.scale != Scale::OnePage {
            ui.horizontal(|u| {
                let mut repeat = g.repeat > 0;
                if check(u, &mut repeat, "重复表头") {
                    g.repeat = usize::from(repeat)
                }
                if repeat {
                    u.add(
                        DragValue::new(&mut g.repeat)
                            .range(1..=1_048_576)
                            .prefix("第 ")
                            .suffix(" 行"),
                    )
                    .on_hover_text("从所选打印内容的第一行起计数");
                }
            });
        }
        pair(
            ui,
            (&mut g.grid_lines, "打印网格线"),
            (&mut g.center, "水平居中"),
        );
        let (r, res) =
            ui.allocate_exact_size(vec2(ui.available_width(), 24.), Interaction::click());
        if res.clicked() {
            self.extended = !self.extended
        }
        let col = if res.hovered() { GREEN } else { TEXT };
        label(
            ui.painter(),
            r.left_center(),
            Align2::LEFT_CENTER,
            "更多表格设置",
            font(13.),
            col,
        );
        on_center(
            ui.painter(),
            if self.extended { Icon::Up } else { Icon::Down },
            r.right_center() - vec2(10., 0.),
            16.,
            col,
        );
        if self.extended {
            if g.repeat > 0 && g.scale != Scale::OnePage {
                field(ui, "表头行数", |u| {
                    u.add(
                        DragValue::new(&mut g.repeat_rows)
                            .range(1..=1000)
                            .suffix(" 行"),
                    );
                });
            }
            check(ui, &mut g.wrap, "自动换行");
            check(ui, &mut g.include_hidden, "包含原表隐藏的行和列");
            if g.scale != Scale::OnePage && g.scope != Scope::Workbook {
                field(ui, "分页行", |u| input(u, &mut g.breaks, "例如 20, 50"));
                note(
                    ui,
                    "在指定行前分页。表头和分页行均从所选内容的第 1 行算起。",
                );
            }
        }
    }
    fn actions(&self, ui: &mut Pane, r: Rect, action: &mut Action) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, WHITE);
        line(&p, r.left_top(), r.right_top(), LINE);
        let selection = self.selection();
        let enabled = self.ready() && selection.is_ok();
        let progress = self.job.as_ref().and_then(Job::progress);
        let (status, col) = if let Some((n, total)) = progress {
            if self.job.as_ref().is_some_and(Job::cancelled) {
                ("正在取消…".into(), SUB)
            } else {
                (format!("正在生成  {n} / {total} 页"), GREEN)
            }
        } else if let Some((msg, failed)) = &self.message {
            (msg.clone(), if *failed { RED } else { GREEN })
        } else if self.error.is_some() {
            ("请调整打印设置".into(), RED)
        } else if self.total() == 0 {
            ("正在分页…".into(), SUB)
        } else {
            match selection {
                Ok(pages) => {
                    let count = pages.len();
                    (
                        if self.choice == PageChoice::Current {
                            format!("仅输出当前页 · 第 {} 页", self.page + 1)
                        } else {
                            format!("已选 {count} 页 · 共 {} 页", self.total())
                        },
                        SUB,
                    )
                }
                Err(e) => (e.to_string(), RED),
            }
        };
        let stat = Rect::from_min_size(r.min + vec2(19., 3.), vec2(r.width() - 38., 29.));
        label(
            &p.with_clip_rect(stat),
            stat.left_center(),
            Align2::LEFT_CENTER,
            truncate(&status, ((stat.width() - 4.) / 12.) as usize),
            font(12.),
            col,
        );
        ui.interact(stat, ui.id().with("print-stat"), Interaction::hover())
            .on_hover_text(status);
        let buttons = Rect::from_min_max(r.min + vec2(19., 35.), r.max - vec2(19., 16.));
        if let Some((done, total)) = progress {
            let y = buttons.center().y;
            let bar = Rect::from_min_max(
                pos2(buttons.left(), y - 2.),
                pos2(buttons.right() - 95., y + 2.),
            );
            p.rect_filled(bar, 2, LINE);
            p.rect_filled(
                Rect::from_min_size(
                    bar.min,
                    vec2(bar.width() * done as f32 / total as f32, bar.height()),
                ),
                2,
                GREEN,
            );
            let cancel = Rect::from_min_size(
                buttons.right_top() - vec2(79., 0.),
                vec2(79., buttons.height()),
            );
            if flat_button(ui, cancel, None, "取消", false, true) {
                *action = Action::Cancel
            }
            return;
        }
        let mut print = buttons;
        if self.editable {
            let w = (buttons.width() - 10.) * 0.5;
            let export = Rect::from_min_size(buttons.min, vec2(w, buttons.height()));
            print.min.x = export.right() + 10.;
            if flat_button(
                ui,
                export,
                Some(Icon::Export),
                "导出 PDF",
                self.export_mode,
                enabled,
            ) {
                *action = Action::Export
            }
        }
        if flat_button(
            ui,
            print,
            Some(Icon::Print),
            "打印…",
            !self.export_mode,
            enabled,
        ) {
            *action = Action::Print
        }
    }
}

pub(super) fn flat_button(
    ui: &mut Pane,
    r: Rect,
    icon: Option<Icon>,
    name: &str,
    primary: bool,
    enabled: bool,
) -> bool {
    let resp = ui.interact(
        r,
        ui.id().with(name),
        if enabled {
            Interaction::click()
        } else {
            Interaction::hover()
        },
    );
    let hover = resp.hovered() && enabled;
    if hover {
        ui.ctx().set_cursor_icon(Cursor::PointingHand)
    }
    let (bg, fg, border) = if !enabled {
        (PALE, LIGHT, LINE)
    } else if primary {
        (
            if hover {
                Ink::pair(0x006654, 0x8ae6cd)
            } else {
                GREEN
            },
            WHITE,
            CLEAR,
        )
    } else {
        (if hover { HOVER } else { WHITE }, TEXT, LINE)
    };
    frame(ui.painter(), r, 6, bg, border);
    let g = ui
        .painter()
        .layout_no_wrap(name.to_string(), font(13.5), fg);
    let x = r.center().x - g.size().x * 0.5 + if icon.is_some() { 12. } else { 0. };
    if let Some(i) = icon {
        on_center(ui.painter(), i, pos2(x - 15., r.center().y), 17., fg)
    }
    ui.painter()
        .paragraph(pos2(x, r.center().y - g.size().y * 0.5), g);
    enabled && resp.clicked()
}
