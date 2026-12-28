use super::*;

fn note(u: &mut Pane, text: impl Into<String>) {
    u.label(Caption::new(text).size(13.).color(SUB));
}

fn row_input(u: &mut Pane, id: &str, text: &mut String) -> bool {
    u.push_id(id, |u| {
        let f = TextField::singleline(text)
            .char_limit(7)
            .desired_width(67.)
            .show(u);
        menus::text(&f, text);
        f.response.changed()
    })
    .inner
}

fn sheet_label(name: &str, sheet: &Sheet) -> String {
    if sheet.is_csv() {
        truncate(name, 30)
    } else {
        format!("{}  /  {}", truncate(name, 18), truncate(&sheet.name, 12))
    }
}

fn pick_column(
    u: &mut Pane,
    id: &str,
    h: &Headings,
    selected: &mut Option<usize>,
    width: f32,
    optional: bool,
) {
    let prefix = if optional { "行号 + " } else { "" };
    let title = selected
        .and_then(|c| h.columns.binary_search_by_key(&c, |(i, _)| *i).ok())
        .map(|index| {
            let (c, label) = &h.columns[index];
            format!("{prefix}{}  ·  {}", column(*c), truncate(label, 20))
        })
        .unwrap_or_else(|| {
            if optional {
                "仅用行号".into()
            } else {
                "请选择对应列".into()
            }
        });
    Choice::from_id_salt(id)
        .width(width)
        .height(214.)
        .selected_text(title)
        .show_ui(u, |u| {
            let offset = usize::from(optional);
            Scroller::vertical().id_salt(id).max_height(178.).show_rows(
                u,
                30.,
                h.columns.len() + offset,
                |u, range| {
                    for i in range {
                        if i < offset {
                            if u.selectable_label(selected.is_none(), "仅用行号").clicked() {
                                *selected = None;
                                u.close();
                            }
                        } else {
                            let (c, name) = &h.columns[i - offset];
                            let text = format!("{prefix}{}  ·  {}", column(*c), truncate(name, 20));
                            if u.selectable_label(*selected == Some(*c), text)
                                .on_hover_text(name)
                                .clicked()
                            {
                                *selected = Some(*c);
                                u.close();
                            }
                        }
                    }
                },
            );
        });
}

impl MailMerge {
    pub(super) fn draw(&mut self, u: &mut Pane, tabs: &[Tab], i: usize) -> Action {
        u.set_width(634.);
        u.spacing_mut().item_spacing = vec2(8., 7.);
        let mut act = Action::None;
        u.horizontal(|u| {
            u.label(Caption::new("邮件合并").font(heavy(19.)).color(INK));
            note(u, truncate(&tabs[i].name, 25));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if tool(u, Icon::Close, "关闭   Esc") {
                    act = Action::Close
                }
            });
        });
        if let Some(job) = &self.job {
            if job.progress.stop.load(Relaxed) {
                note(u, "正在取消并清理临时文件…");
            } else {
                let amount = if job.total > 0 {
                    format!("{} / {} 份", job.progress.count.load(Relaxed), job.total)
                } else {
                    let pct = (100. * job.progress.load.fraction()) as usize;
                    if pct > 0 {
                        format!("{pct}%")
                    } else {
                        String::new()
                    }
                };
                u.horizontal(|u| {
                    note(u, format!("{}…    {amount}", job.text));
                    u.with_layout(Layout::right_to_left(Align::Center), |u| {
                        if action(u, None, "取消", false) {
                            act = Action::Close;
                        }
                    });
                });
            }
        } else if let Some(batch) = self.batch.clone() {
            if let Some(folder) = &self.finished {
                u.label(
                    Caption::new(format!("已生成并校验 {} 份 DOCX", batch.records().len()))
                        .color(GREEN),
                );
                let text = folder.display().to_string();
                u.add(Label::new(&text).truncate()).on_hover_text(&text);
                u.with_layout(Layout::right_to_left(Align::Center), |u| {
                    if action(u, None, "完成", true) {
                        act = Action::Close
                    }
                    if action(
                        u,
                        None,
                        if self.copied {
                            "路径已复制"
                        } else {
                            "复制文件夹路径"
                        },
                        false,
                    ) {
                        u.ctx().copy_text(text.clone());
                        self.copied = true;
                    }
                });
            } else {
                self.preview(u, &batch, &mut act);
            }
        } else if self.template.is_some() {
            self.settings(u, tabs, &mut act);
        } else {
            self.warning(u);
            if action(u, None, "返回模板", true) {
                act = Action::Close;
            }
        }
        act
    }

    fn warning(&self, u: &mut Pane) {
        if let Some(e) = &self.error {
            u.add(Label::new(Caption::new(e).color(RED).size(13.)).truncate())
                .on_hover_text(e);
        }
    }

    fn source_picker(&self, u: &mut Pane, tabs: &[Tab], act: &mut Action) {
        let data = self.data.as_ref();
        let label = data.map(|d| sheet_label(&d.name, &d.book.sheets[d.sheet]));
        let mut choices = Vec::new();
        if let Some(d) = data.filter(|d| matches!(d.origin, Origin::File(..))) {
            for (s, sh) in d
                .book
                .sheets
                .iter()
                .enumerate()
                .filter(|(_, sh)| !sh.hidden)
            {
                choices.push((d.origin.clone(), s, &d.name, sh, None));
            }
        }
        for tab in tabs {
            if let Body::Sheet(book) = &tab.body {
                for (s, sh) in book.sheets.iter().enumerate().filter(|(_, sh)| !sh.hidden) {
                    choices.push((Origin::tab(tab), s, &tab.name, sh, tab.path.as_deref()));
                }
            }
        }
        u.horizontal(|u| {
            note(u, "数据源");
            u.add_enabled_ui(!choices.is_empty(), |u| {
                Choice::from_id_salt("merge-sources")
                    .selected_text(label.unwrap_or_else(|| {
                        if choices.is_empty() {
                            "请选择 XLSX 或 CSV 文件".into()
                        } else {
                            "选择已打开的工作表".into()
                        }
                    }))
                    .width(431.)
                    .height(214.)
                    .show_ui(u, |u| {
                        Scroller::vertical()
                            .id_salt("merge-sheets")
                            .max_height(178.)
                            .show_rows(u, 30., choices.len(), |u, range| {
                                for idx in range {
                                    let (origin, s, name, sh, p) = &choices[idx];
                                    let selected =
                                        data.is_some_and(|d| d.origin == *origin && d.sheet == *s);
                                    let path = match origin {
                                        Origin::File(path, _) => Some(path.as_path()),
                                        _ => *p,
                                    };
                                    let file = path
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_else(|| (*name).clone());
                                    if u.selectable_label(selected, sheet_label(name, sh))
                                        .on_hover_text(format!("{file}  ·  {}", sh.name))
                                        .clicked()
                                    {
                                        if !selected {
                                            *act = Action::Select(origin.clone(), *s);
                                        }
                                        u.close();
                                    }
                                }
                            });
                    });
            });
            if action(u, None, "选择文件…", data.is_none() && choices.is_empty()) {
                *act = Action::ChooseFile;
            }
        });
    }

    fn settings(&mut self, u: &mut Pane, tabs: &[Tab], act: &mut Action) {
        self.source_picker(u, tabs, act);
        if self.data.is_none() {
            note(
                u,
                "每行生成一份 DOCX。把光标放在正文或表格内插入合并域，也可以输入 {{姓名}}。",
            );
            if let Some(template) = &self.template
                && !template.fields().is_empty()
            {
                let names = template
                    .fields()
                    .iter()
                    .take(5)
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("、");
                note(
                    u,
                    format!(
                        "已识别 {} 个合并域    {}",
                        template.fields().len(),
                        truncate(&names, 32)
                    ),
                );
            }
            self.warning(u);
            return;
        }
        u.horizontal(|u| {
            note(u, "表头行");
            if row_input(u, "header", &mut self.header) {
                self.error = None;
            }
            if u.button("读取表头")
                .on_hover_text("按指定表头重新匹配字段并重置行范围")
                .clicked()
            {
                *act = Action::ReadHeadings;
            }
            if let Ok(h) = self.headings() {
                u.label(
                    Caption::new(format!(
                        "可用 {} 列  ·  至第 {} 行",
                        h.columns.len(),
                        h.last + 1
                    ))
                    .size(13.)
                    .color(SUB),
                )
                .on_hover_text("跳过隐藏列，以及表头为空、为公式或含控制字符的列");
            }
        });
        let Ok(h) = self.headings().cloned() else {
            if self.error.is_none() {
                note(u, "请点击「读取表头」更新列名。");
            }
            self.warning(u);
            return;
        };
        u.separator();
        u.horizontal(|u| {
            note(u, "合并域");
            pick_column(u, "insert", &h, &mut self.insertion, 248., false);
            let label = match self.selection {
                Some(span) if span.start != span.end => "替换选中文字",
                _ => "插入合并域",
            };
            if u.add_enabled(self.selection.is_some(), Button::new(label))
                .on_hover_text("把 {{列名}} 放入当前模板，可以撤销")
                .clicked()
            {
                *act = Action::Insert;
            }
        });
        if self.selection.is_none() {
            note(u, "要插入合并域，请先把光标放在普通正文或表格单元格内。");
        }
        if self.bindings.is_empty() {
            note(
                u,
                "还没有合并域。请插入合并域或在模板中输入 {{姓名}}，再来预览。",
            );
            self.warning(u);
            return;
        }
        let missing = self.bindings.iter().filter(|(_, c)| c.is_none()).count();
        let caption = if missing == 0 {
            format!("模板中的 {} 个合并域  →  数据列", self.bindings.len())
        } else {
            format!("有 {missing} 个合并域未匹配，请指定数据列")
        };
        u.label(
            Caption::new(caption)
                .size(13.)
                .color(if missing > 0 { RED } else { SUB }),
        );
        let height = (u.ctx().content_rect().height() - 453.).clamp(60., 171.);
        Scroller::vertical()
            .max_height(height)
            .id_salt("merge-bindings")
            .show_rows(u, 28., self.bindings.len(), |u, range| {
                for idx in range {
                    let (name, c) = &mut self.bindings[idx];
                    u.push_id(idx, |u| {
                        u.horizontal(|u| {
                            u.label(Caption::new(truncate(name, 16)).color(if c.is_some() {
                                INK
                            } else {
                                RED
                            }))
                            .on_hover_text(name.as_str());
                            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                                u.add_space(14.);
                                pick_column(u, "match", &h, c, 306., false);
                            });
                        })
                    });
                }
            });
        u.separator();
        u.horizontal(|u| {
            note(u, "数据行");
            let start = row_input(u, "first", &mut self.first);
            note(u, "至");
            let end = row_input(u, "last", &mut self.last);
            if start || end {
                self.error = None;
            }
            u.add_space(8.);
            note(u, "文件名");
            pick_column(u, "filename", &h, &mut self.filename, 241., true);
        });
        let too_many = source::row(&self.first)
            .ok()
            .zip(source::row(&self.last).ok())
            .is_some_and(|(a, b)| b >= a + MAX_ROWS);
        if too_many {
            u.label(
                Caption::new(format!("每批最多 {MAX_ROWS} 行，请填写较小的范围。"))
                    .color(RED)
                    .size(13.),
            );
        } else {
            note(
                u,
                "按原行号读取，跳过隐藏行和字段全空的记录。临时筛选不参与合并。",
            );
        }
        self.warning(u);
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            u.add_enabled_ui(missing == 0 && !too_many, |u| {
                if action(u, None, "预览合并", true) {
                    *act = Action::Preview;
                }
            });
            if action(u, None, "返回模板", false) {
                *act = Action::Close;
            }
        });
    }

    fn preview(&mut self, u: &mut Pane, batch: &Batch, act: &mut Action) {
        let n = batch.records().len();
        u.horizontal(|u| {
            if u.add_enabled(self.position > 0, Button::new("上一条"))
                .clicked()
            {
                self.position -= 1;
            }
            note(u, format!("{} / {n}", self.position + 1));
            if u.add_enabled(self.position + 1 < n, Button::new("下一条"))
                .clicked()
            {
                self.position += 1;
            }
            let label = |i: usize| {
                let r = &batch.records()[i];
                let flag = if r.incomplete { "  ·  有空值" } else { "" };
                format!("第 {} 行{flag}    {}", r.row + 1, truncate(&r.filename, 22))
            };
            Choice::from_id_salt("merge-record")
                .width(372.)
                .height(213.)
                .selected_text(label(self.position))
                .show_ui(u, |u| {
                    Scroller::vertical()
                        .max_height(175.)
                        .show_rows(u, 30., n, |u, range| {
                            for j in range {
                                if u.selectable_label(j == self.position, label(j))
                                    .on_hover_text(&batch.records()[j].filename)
                                    .clicked()
                                {
                                    self.position = j;
                                    u.close();
                                }
                            }
                        });
                });
        });
        note(
            u,
            format!(
                "将生成 {n} 份   ·   跳过 {} 条隐藏、{} 条全空记录   ·   {} 条含空字段",
                batch.hidden, batch.skipped, batch.partial
            ),
        );
        if batch.records()[self.position].incomplete {
            let names = batch
                .empty_fields(self.position)
                .collect::<Vec<_>>()
                .join("、");
            u.add(
                Label::new(
                    Caption::new(format!("本条空字段    {names}"))
                        .color(RED)
                        .size(13.),
                )
                .truncate(),
            )
            .on_hover_text(names);
        }
        u.separator();
        note(u, "含合并域的段落摘录，点击「打开此份」可查看完整排版");
        let height = (u.ctx().content_rect().height() - 336.).clamp(108., 292.);
        Scroller::vertical()
            .id_salt(("merge-preview", self.position))
            .max_height(height)
            .show(u, |u| {
                let mut excerpts = batch.preview(self.position);
                for text in excerpts.by_ref().take(32) {
                    let text = if text.trim().is_empty() {
                        "（空白）".into()
                    } else {
                        truncate(&text, 700)
                    };
                    u.add(Label::new(Caption::new(text).size(14.).color(INK)).wrap());
                }
                if excerpts.next().is_some() {
                    note(u, "还有更多段落，请打开此份查看。");
                }
            });
        u.separator();
        self.warning(u);
        note(u, "选择输出位置后新建独立文件夹，不覆盖原件。");
        u.with_layout(Layout::right_to_left(Align::Center), |u| {
            if action(u, None, &format!("生成 {n} 份…"), true) {
                *act = Action::Export
            }
            if action(u, None, "打开此份", false) {
                *act = Action::Open
            }
            if action(u, None, "修改设置", false) {
                *act = Action::Change
            }
        });
    }
}
