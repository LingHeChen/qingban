use super::*;

mod columns;

fn info(u: &mut Pane, text: impl Into<String>) {
    u.label(Caption::new(text).color(SUB).size(13.));
}
fn sheet_name(file: &str, sheet: &Sheet) -> String {
    if sheet.is_csv() {
        truncate(file, 29)
    } else {
        format!("{}  ·  {}", truncate(file, 16), truncate(&sheet.name, 12))
    }
}
fn path_hint(path: Option<&Path>, name: &str, sheet: &Sheet) -> String {
    let file = path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| name.to_owned());
    format!("{file}  ·  {}", sheet.name)
}

impl Dialog {
    fn targets(&self, u: &mut Pane, tabs: &[Tab], current: usize, act: &mut Action) {
        let selected = self.right.as_ref();
        let label = selected.map_or_else(
            || "选择已打开的工作表".into(),
            |r| sheet_name(&r.name, &r.book.sheets[r.fields.sheet]),
        );
        u.horizontal(|u| {
            info(u, "右表");
            let mut choices = Vec::new();
            if let Some(r) = selected.filter(|t| t.open.is_none()) {
                for (s, sh) in r.book.sheets.iter().enumerate().filter(|(_, s)| !s.hidden) {
                    choices.push((None, s, &r.name, r.path.as_deref(), sh));
                }
            }
            for (index, tab) in tabs.iter().enumerate() {
                let Body::Sheet(book) = &tab.body else {
                    continue;
                };
                for (s, sh) in book.sheets.iter().enumerate() {
                    if !sh.hidden && !(current == index && s == self.left.sheet) {
                        choices.push((Some(index), s, &tab.name, tab.path.as_deref(), sh));
                    }
                }
            }
            let has_choices = !choices.is_empty();
            u.add_enabled_ui(has_choices, |u| {
                Choice::from_id_salt("right-source")
                    .selected_text(if has_choices {
                        label
                    } else {
                        "请从文件选择右表".to_owned()
                    })
                    .width(430.)
                    .height(210.)
                    .show_ui(u, |u| {
                        Scroller::vertical()
                            .id_salt("sheets")
                            .max_height(178.)
                            .show_rows(u, 30., choices.len(), |u, range| {
                                for index in range {
                                    let (tab, s, name, path, sh) = choices[index];
                                    let stamp = tab.map(|t| Stamp::from(&tabs[t]));
                                    let active = selected
                                        .is_some_and(|r| r.open == stamp && r.fields.sheet == s);
                                    if u.selectable_label(active, sheet_name(name, sh))
                                        .on_hover_text(path_hint(path, name, sh))
                                        .clicked()
                                    {
                                        *act = tab.map_or(Action::PickFileSheet(s), |t| {
                                            Action::Pick(t, s)
                                        });
                                        u.close();
                                    }
                                }
                            });
                    });
            });
            if action(u, None, "选择文件…", false) {
                *act = Action::ChooseFile;
            }
        });
    }

    fn settings(&mut self, u: &mut Pane, tabs: &[Tab], index: usize, act: &mut Action) {
        let Body::Sheet(book) = &tabs[index].body else {
            *act = Action::Close;
            return;
        };
        let sh = &book.sheets[self.left.sheet];
        let t = &tabs[index];
        u.label(Caption::new(format!("左表    {}", sheet_name(&t.name, sh))).size(14.))
            .on_hover_text(path_hint(t.path.as_deref(), &t.name, sh));
        self.targets(u, tabs, index, act);
        u.separator();
        u.horizontal(|u| {
            info(u, "核对方式");
            for (mode, text) in [
                (Mode::Key, "仅核对编号"),
                (Mode::Amount, "核对金额"),
                (Mode::Text, "核对文本"),
            ] {
                if u.selectable_value(&mut self.mode, mode, text).changed() {
                    self.error = None;
                }
            }
            if self.mode == Mode::Amount {
                info(u, "金额容差 ±");
                let h = TextField::singleline(&mut self.tolerance)
                    .char_limit(42)
                    .desired_width(98.)
                    .hint_text("0")
                    .show(u);
                menus::text(&h, &self.tolerance);
                h.response.on_hover_text(
                    "差额绝对值不超过该数值时归入「容差内」。配对净差额按原始数值计算。",
                );
            }
        });
        if let Some(target) = self.right.as_mut() {
            let other = &target.book.sheets[target.fields.sheet];
            columns::settings(
                u,
                sh,
                other,
                &mut self.left,
                &mut target.fields,
                self.mode,
                &mut self.extra_keys,
            );
            info(
                u,
                "匹配列逐字比较，保留前导零。缺少任一项记为空键，重复组合单独列出。",
            );
            info(
                u,
                "核对表头以下的全部记录，含隐藏和筛掉的行。所选列全空时跳过。",
            );
        } else {
            info(
                u,
                "可选同一文件的其他工作表、已打开的表格，或从本机选择 XLSX、CSV。",
            );
        }
        self.warning(u);
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            u.add_enabled_ui(self.right.is_some(), |u| {
                if action(u, None, "开始核对", true) {
                    *act = Action::Compare;
                }
            });
            if action(u, None, "取消", false) {
                *act = Action::Close;
            }
        });
    }
    fn warning(&self, u: &mut Pane) {
        if let Some(e) = &self.error {
            u.label(Caption::new(truncate(e, 80)).color(RED).size(13.))
                .on_hover_text(e);
        }
    }

    fn results(&mut self, u: &mut Pane, left: &Tab, r: &Report, act: &mut Action) {
        let diff = r.count(Selection::Differences);
        if let Some(right) = &self.right
            && let Body::Sheet(book) = &left.body
        {
            let a = &book.sheets[self.left.sheet];
            let b = &right.book.sheets[right.fields.sheet];
            let left_name = truncate(&sheet_name(&left.name, a), 18);
            let right_name = truncate(&sheet_name(&right.name, b), 18);
            u.label(
                Caption::new(format!("左表  {left_name}     右表  {right_name}"))
                    .size(13.)
                    .color(SUB),
            )
            .on_hover_text(format!(
                "{}\n{}",
                path_hint(left.path.as_deref(), &left.name, a),
                path_hint(right.path.as_deref(), &right.name, b)
            ));
        }
        u.label(
            Caption::new(format!(
                "一致 {}{}    不一致 {}    仅左表 {}    仅右表 {}",
                r.matched,
                if r.within == 0 {
                    String::new()
                } else {
                    format!("    容差内 {}", r.within)
                },
                r.changed,
                r.left_only,
                r.right_only
            ))
            .font(heavy(14.))
            .color(GREEN),
        );
        info(
            u,
            format!(
                "重复键 {} 行    空键 {} 行    异常值 {} 行    跳过空行 {} 行",
                r.duplicate, r.blank, r.invalid, r.skipped
            ),
        );
        if r.formulas.needs_review() {
            u.label(
                Caption::new(format!(
                    "有 {} 个缓存值、{} 个无法计算的公式，请在原表核实。",
                    r.formulas.cached, r.formulas.unavailable
                ))
                .size(13.)
                .color(RED),
            );
        }
        if let Some(amount) = &r.net {
            u.horizontal(|u| {
                info(u, "配对净差额（左减右）");
                if u.add(
                    Button::new(Caption::new(amount).font(heavy(14.)).color(GREEN)).frame(false),
                )
                .on_hover_text("复制完整净差额，仅累计有效配对的金额")
                .clicked()
                {
                    *act = Action::CopyNet;
                }
                info(
                    u,
                    if self.copied {
                        "已复制"
                    } else {
                        "点击数字复制"
                    },
                );
            });
        } else if self.mode == Mode::Amount && r.matched + r.within + r.changed > 0 {
            info(u, "净差额超出精确计算范围，请核对各行差额。");
        }
        if !r.preview.is_empty() {
            u.horizontal(|u| {
                let label = |s: Status| format!("{}  {}", s.caption(), r.count(Selection::Only(s)));
                Choice::from_id_salt("result-filter")
                    .width(158.)
                    .selected_text(
                        self.filter
                            .map_or_else(|| "优先显示差异".to_string(), label),
                    )
                    .show_ui(u, |u| {
                        u.selectable_value(&mut self.filter, None, "优先显示差异");
                        for s in Status::ALL {
                            if r.count(Selection::Only(s)) > 0 {
                                u.selectable_value(&mut self.filter, Some(s), label(s));
                            }
                        }
                    });
                info(
                    u,
                    format!(
                        "左表 {} 行   ·   右表 {} 行   ·   预览最多 50 条",
                        r.left_rows, r.right_rows
                    ),
                );
            });
            preview(
                u,
                r.samples(self.filter),
                self.mode,
                r.key_count() > 1,
                self.filter,
            );
        } else {
            info(u, "没有可核对的记录，请检查表头行和所选列。");
        }
        self.warning(u);
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            if let Some(status) = self.filter {
                if action(u, None, &format!("打开「{}」清单", status.caption()), true) {
                    *act = Action::Export(Selection::Only(status));
                }
            } else if diff > 0 && action(u, None, "打开差异清单", true) {
                *act = Action::Export(Selection::Differences);
            }
            if r.count(Selection::All) > 0
                && action(u, None, "打开全部结果", diff == 0 && self.filter.is_none())
            {
                *act = Action::Export(Selection::All);
            }
            if action(u, None, "修改条件", false) {
                *act = Action::Change;
            }
        });
    }
    pub(super) fn draw(&mut self, u: &mut Pane, tabs: &[Tab], i: usize) -> Action {
        u.set_width(624.);
        u.spacing_mut().item_spacing = vec2(8., 9.);
        let mut act = Action::None;
        u.horizontal(|u| {
            u.label(Caption::new("跨表对账").font(heavy(19.)).color(INK));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if tool(u, Icon::Close, "关闭   Esc") {
                    act = Action::Close;
                }
            });
        });
        if let Some(job) = &self.job {
            let rows = job.progress.rows.load(Relaxed);
            let amount = if rows > 0 {
                format!("已处理 {rows} 行")
            } else {
                let pct = (job.load.fraction() * 100.) as usize;
                if pct == 0 {
                    String::new()
                } else {
                    format!("{pct}%")
                }
            };
            info(u, format!("{}…  {amount}", job.caption));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if action(u, None, "取消", false) {
                    act = Action::Close;
                }
            });
        } else if let Some(report) = self.report.clone() {
            self.results(u, &tabs[i], &report, &mut act);
        } else {
            self.settings(u, tabs, i, &mut act);
        }
        act
    }
}

fn preview(
    u: &mut Pane,
    rows: &[qingban::office::sheet::query::reconcile::Row],
    mode: Mode,
    compound: bool,
    filter: Option<Status>,
) {
    let key_title = if compound {
        "组合匹配列"
    } else {
        "编号"
    };
    let fields: &[(&str, f32)] = match mode {
        Mode::Key => &[
            ("状态", 106.),
            (key_title, 274.),
            ("左表行", 116.),
            ("右表行", 116.),
        ],
        Mode::Amount => &[
            ("状态", 74.),
            (key_title, 124.),
            ("左表行", 66.),
            ("右表行", 66.),
            ("左金额", 94.),
            ("右金额", 94.),
            ("差额", 94.),
        ],
        Mode::Text => &[
            ("状态", 74.),
            (key_title, 130.),
            ("左表行", 68.),
            ("右表行", 68.),
            ("左文本", 136.),
            ("右文本", 136.),
        ],
    };
    let row = |u: &mut Pane, values: &[&str], heading: bool, alt: bool, different: bool| {
        let line = u
            .allocate_exact_size(vec2(612., 26.), Interaction::hover())
            .0;
        let mut x = line.left();
        if heading || alt {
            u.painter()
                .rect_filled(line, 3, if heading { MINT } else { PALE });
        }
        for (c, ((_, w), value)) in fields.iter().zip(values).enumerate() {
            let rect = Rect::from_min_size(pos2(x, line.top()), vec2(*w, line.height()));
            x += w;
            let text = truncate(value, 40).replace(['\t', '\r', '\n'], " ");
            let brush = u.painter().with_clip_rect(rect.shrink(2.));
            let color = if heading {
                GREEN
            } else if c == 0 && different {
                RED
            } else {
                TEXT
            };
            let face = if heading { heavy(12.) } else { font(12.) };
            let mut run = brush.layout_no_wrap(text, face, color);
            let available = rect.width() - 10.;
            // A clipped amount must never look like a smaller, complete amount.
            if run.size().x > available {
                let source = run.text();
                let mut lo = 1;
                let mut hi = source.chars().count();
                while lo < hi {
                    let n = (lo + hi).div_ceil(2);
                    let candidate = brush.layout_no_wrap(truncate(source, n), face, color);
                    if candidate.size().x <= available {
                        lo = n;
                    } else {
                        hi = n - 1;
                    }
                }
                run = brush.layout_no_wrap(truncate(source, lo), face, color);
            }
            let point = rect.left_center() + vec2(5., 0.);
            brush.paragraph(Align2::LEFT_CENTER.origin(point, run.size()), run);
            if !heading && !value.is_empty() {
                u.interact(rect, u.id().with(c), Interaction::hover())
                    .on_hover_text(truncate(value, 120));
            }
        }
    };
    let titles: Vec<_> = fields.iter().map(|(title, _)| *title).collect();
    u.spacing_mut().item_spacing.y = 0.;
    row(u, &titles, true, false, false);
    let h = (u.ctx().content_rect().height() - 395.).clamp(68., 174.);
    Scroller::vertical()
        .id_salt(("reconciled", filter.map(|v| v as usize)))
        .max_height(h)
        .show_rows(u, 26., rows.len(), |u, range| {
            let num = |r: Option<usize>| r.map(|n| n.to_string()).unwrap_or_default();
            for i in range {
                let entry = &rows[i];
                u.push_id(i, |u| {
                    row(
                        u,
                        &[
                            entry.status.caption(),
                            &entry.key,
                            &num(entry.left_row),
                            &num(entry.right_row),
                            &entry.left,
                            &entry.right,
                            &entry.diff,
                        ],
                        false,
                        i % 2 == 1,
                        entry.status.difference(),
                    );
                });
            }
        });
    u.spacing_mut().item_spacing.y = 9.;
    u.add_space(9.);
}
