use super::*;

pub(super) enum Action {
    None,
    Preview,
    Back,
    Open,
    Cancel,
}

fn note(u: &mut Pane, text: impl Into<String>) {
    u.label(Caption::new(text).size(13.).color(SUB));
}

impl Dialog {
    pub(super) fn draw(&mut self, u: &mut Pane, book: &Book) -> Action {
        let screen = u.ctx().content_rect();
        u.set_width((screen.width() - 68.).clamp(440., 624.));
        u.spacing_mut().item_spacing = vec2(9., 7.);
        let mut cmd = Action::None;
        u.horizontal(|u| {
            u.label(Caption::new("合并工作表").font(heavy(18.)).color(INK));
            note(
                u,
                if self.result.is_some() {
                    "结果预览"
                } else {
                    "按表头名称对齐"
                },
            );
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if tool(u, Icon::Close, "关闭   Esc") {
                    cmd = Action::Cancel;
                }
            });
        });
        if let Some(job) = &self.job {
            let rows = job.progress.rows.load(Relaxed);
            u.add_space(16.);
            note(
                u,
                if rows > 0 {
                    format!("正在处理数据，已扫描 {rows} 行…")
                } else {
                    "正在检查表头并准备数据…".into()
                },
            );
            u.add_space(16.);
        } else if let Some((_, report)) = &self.result {
            preview(u, report);
        } else {
            self.options(u, book);
        }
        u.separator();
        u.horizontal(|u| {
            if self.result.is_some() {
                note(u, "在新工作簿中打开，原文件保持不变");
            } else if self.job.is_none() {
                note(
                    u,
                    format!(
                        "已选 {} 张，按工作表顺序追加",
                        self.sheets.iter().filter(|s| s.1).count()
                    ),
                );
            }
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if self.result.is_some() {
                    if action(u, None, "打开合并结果", true) {
                        cmd = Action::Open
                    }
                    if action(u, None, "修改设置", false) {
                        cmd = Action::Back
                    }
                } else {
                    if self.job.is_none() && action(u, None, "预览合并", true) {
                        cmd = Action::Preview
                    }
                    if action(u, None, "取消", false) {
                        cmd = Action::Cancel
                    }
                }
            });
        });
        cmd
    }

    fn options(&mut self, u: &mut Pane, b: &Book) {
        let height = (u.ctx().content_rect().height() - 336.).clamp(84., 209.);
        let mut filtered = false;
        let mut refresh = false;
        u.horizontal(|u| {
            let out = TextField::singleline(&mut self.search)
                .desired_width(188.)
                .hint_text("搜索工作表")
                .show(u);
            menus::text(&out, &self.search);
            filtered = out.response.changed();
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                let out = TextField::singleline(&mut self.header)
                    .char_limit(7)
                    .desired_width(65.)
                    .show(u);
                menus::text(&out, &self.header);
                refresh |= out.response.changed();
                note(u, "各表表头行号");
            });
        });
        let filter = self.search.trim().to_lowercase();
        let ids: Vec<_> = self
            .sheets
            .iter()
            .enumerate()
            .filter_map(|(i, &(n, _))| {
                (filter.is_empty() || b.sheets[n].name.to_lowercase().contains(&filter))
                    .then_some(i)
            })
            .collect();
        if ids.is_empty() {
            note(u, "没有找到工作表，请调整关键词");
        } else {
            u.horizontal(|u| {
                let mut all = ids.iter().all(|&i| self.sheets[i].1);
                if u.checkbox(
                    &mut all,
                    if filter.is_empty() {
                        "全选工作表"
                    } else {
                        "全选搜索结果"
                    },
                )
                .changed()
                {
                    for &i in &ids {
                        self.sheets[i].1 = all;
                    }
                    refresh = true;
                }
                note(u, format!("共 {} 张", ids.len()));
            });
        }
        let mut scroll = Scroller::vertical()
            .id_salt("combine-list")
            .max_height(height)
            .auto_shrink([false, false]);
        if filtered {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(u, 25., ids.len(), |u, range| {
            for &i in &ids[range] {
                let (sheet, on) = &mut self.sheets[i];
                let name = &b.sheets[*sheet].name;
                refresh |= u
                    .checkbox(on, truncate(name, 32))
                    .on_hover_text(name)
                    .changed();
            }
        });
        u.horizontal(|u| {
            refresh |= u
                .checkbox(&mut self.source, "添加来源工作表和原行号")
                .changed();
            refresh |= u.checkbox(&mut self.hidden, "包含隐藏行").changed();
        });
        if refresh {
            self.error = None;
        }
        if let Some(err) = &self.error {
            u.label(Caption::new(truncate(err, 75)).size(13.).color(RED))
                .on_hover_text(err);
        } else {
            note(
                u,
                "只合并可见列，跳过空白行。缺列留空，公式只取值，不复制样式。",
            );
        }
    }
}

fn preview(u: &mut Pane, report: &Report) {
    let height = (u.ctx().content_rect().height() - 300.).clamp(115., 288.);
    let cols = report.headers.len();
    u.horizontal(|u| {
        u.label(
            Caption::new(format!(
                "{} 张表   ·   {} 条记录   ·   {cols} 列",
                report.per_sheet.len(),
                report.rows
            ))
            .font(heavy(13.5))
            .color(GREEN),
        );
        note(
            u,
            format!(
                "跳过 {} 个空白行、{} 个隐藏行",
                report.skipped_blank, report.skipped_hidden
            ),
        );
    });
    Scroller::horizontal()
        .id_salt("counts")
        .max_height(30.)
        .show(u, |u| {
            u.horizontal(|u| {
                for (name, count) in &report.per_sheet {
                    note(u, format!("{name}   {count} 行"));
                    u.add_space(10.);
                }
            });
        });
    let width = (u.available_width() / cols.max(1) as f32).clamp(125., 220.);
    let step = 27.;
    Scroller::both()
        .id_salt("combine-preview")
        .auto_shrink([false, false])
        .max_height(height)
        .show_viewport(u, |u, vp| {
            let start = u.max_rect().min;
            u.set_min_size(vec2(
                width * cols as f32,
                step * (report.preview.len() + 1) as f32,
            ));
            for row in (vp.top() / step) as usize
                ..=((vp.bottom() / step) as usize).min(report.preview.len())
            {
                let origin = start + vec2(0., row as f32 * step);
                let cells = if row == 0 {
                    &report.headers
                } else {
                    &report.preview[row - 1]
                };
                if row % 2 == 0 {
                    u.painter().rect_filled(
                        Rect::from_min_size(origin, vec2(width * cols as f32, step)),
                        2,
                        if row == 0 { MINT } else { PALE },
                    );
                }
                let first = (vp.left() / width) as usize;
                let end = 1 + (vp.right() / width) as usize;
                for (c, value) in cells.iter().enumerate().take(end).skip(first) {
                    let area =
                        Rect::from_min_size(origin + vec2(c as f32 * width, 0.), vec2(width, step))
                            .shrink2(vec2(6., 0.));
                    let full = value.replace(['\n', '\r', '\t'], " ");
                    let text = truncate(&full, ((width - 16.) / 13.) as usize);
                    label(
                        &u.painter().with_clip_rect(area),
                        area.left_center(),
                        Align2::LEFT_CENTER,
                        &text,
                        if row == 0 { heavy(12.5) } else { font(12.5) },
                        if row == 0 { GREEN } else { TEXT },
                    );
                    if text != full {
                        u.interact(
                            area,
                            u.id().with(("preview-cell", row, c)),
                            Interaction::hover(),
                        )
                        .on_hover_text(full);
                    }
                }
            }
        });
    if report.formulas.cached > 0 {
        u.label(
            Caption::new(format!(
                "有 {} 个公式使用缓存值，可能已过期，请核对。",
                report.formulas.cached
            ))
            .size(13.)
            .color(pair(0x914515, 0xffbc78)),
        );
    } else {
        note(
            u,
            format!("预览前 {} 行，公式已转为值。", report.preview.len()),
        );
    }
}
