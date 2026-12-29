use super::*;

fn note(u: &mut Pane, text: impl Into<String>) {
    u.label(Caption::new(text).size(13.).color(SUB));
}

impl Dialog {
    pub(super) fn draw(&mut self, u: &mut Pane, book: &Book, cancel: &mut bool, apply: &mut bool) {
        let sh = &book.sheets[self.req.sheet];
        let bounds = u.ctx().content_rect();
        u.set_width((bounds.width() - 64.).clamp(320., 564.));
        u.spacing_mut().item_spacing = vec2(9., 6.);
        let (title, submit) = match self.which {
            Tool::Split => ("数据分列", "应用分列"),
            Tool::Fill => ("填充空白", "应用填充"),
            Tool::Dedup => ("数据去重", "删除重复行"),
            Tool::Highlight => ("重复项高亮", "应用高亮"),
        };
        u.horizontal(|u| {
            u.label(Caption::new(title).font(heavy(19.)).color(INK));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                *cancel = tool(u, Icon::Close, "取消   Esc");
            });
        });
        let old = self.req.clone();
        let padded = matches!(self.which, Tool::Split | Tool::Fill);
        self.scope(u, sh);
        u.separator();
        match &mut self.req.operation {
            Operation::Split(opt) => split_options(u, opt, &mut self.req.trim),
            Operation::Fill(opt) => fill_options(u, opt, sh.is_csv()),
            Operation::Deduplicate { keep_last } => {
                u.horizontal(|u| {
                    note(u, "保留记录");
                    u.radio_value(keep_last, false, "第一条");
                    u.radio_value(keep_last, true, "最后一条");
                });
                self.keys(u, sh);
            }
            Operation::Highlight { by_row } => {
                u.horizontal(|u| {
                    note(u, "比较方式");
                    u.radio_value(by_row, false, "相同单元格");
                    u.radio_value(by_row, true, "相同记录");
                });
                if *by_row {
                    self.keys(u, sh);
                }
            }
        }
        if !padded {
            u.horizontal(|u| {
                u.checkbox(&mut self.req.trim, "忽略首尾空格");
                u.checkbox(&mut self.req.ignore_case, "忽略大小写");
                let skipped = self
                    .ready
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .map_or(0, |p| p.skipped_blank);
                if skipped > 0 {
                    note(u, format!("已跳过 {skipped} 个空白项"));
                } else {
                    note(u, "跳过空白项");
                }
            });
        }
        if old != self.req {
            self.invalidate();
        }
        self.update(u.ctx(), book);
        u.add_space(3.);
        self.preview(u);
        self.footnote(u);
        u.horizontal(|u| {
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                if self.can_apply() {
                    *apply = action(u, None, submit, true);
                } else {
                    let w = u
                        .painter()
                        .layout_no_wrap(submit.into(), font(13.5), SUB)
                        .size()
                        .x;
                    let (r, _) = u.allocate_exact_size(vec2(w + 23., 31.), Interaction::hover());
                    u.painter().rect_filled(r, 6, HOVER);
                    label(
                        u.painter(),
                        r.center(),
                        Align2::CENTER_CENTER,
                        submit,
                        font(13.5),
                        SUB,
                    );
                }
                *cancel |= action(u, None, "取消", false);
            });
        });
    }
    fn scope(&mut self, u: &mut Pane, sh: &Sheet) {
        let request = &mut self.req;
        let single = self.original.lo == self.original.hi;
        let map = request.visible.as_deref().map(Vec::as_slice);
        let label = if request.through_end {
            if let Some(map) = map {
                format!("{} 列 · {} 行可见", column(request.from.1), map.len())
            } else if sh.complete() {
                format!(
                    "{}1:{}{}",
                    column(request.from.1),
                    column(request.to.1),
                    sh.view_extent().0 + 1
                )
            } else {
                format!("{} 列 · 至末行", column(request.from.1))
            }
        } else {
            self.original.address(map)
        };
        u.horizontal(|u| {
            note(u, "数据范围");
            u.label(Caption::new(label).font(heavy(13.)).color(GREEN));
            if single
                && matches!(self.which, Tool::Split | Tool::Fill)
                && u.checkbox(&mut self.whole, "整列").changed()
            {
                request.through_end = self.whole;
                request.from.0 = if self.whole { 0 } else { self.original.lo.0 };
                request.to.0 = if self.whole {
                    map.map_or_else(|| sh.view_extent().0, |m| m.len().saturating_sub(1))
                } else {
                    self.original.hi.0
                };
                request.header = self.whole && suggest_header(sh, request.from.1, request.to.1);
            }
            if request.through_end || request.to.0 > request.from.0 {
                u.checkbox(&mut request.header, "首行为表头");
            }
            if (sh.has_hidden_rows() || sh.has_hidden_columns())
                && u.checkbox(&mut request.include_hidden, "包含隐藏行列")
                    .changed()
                && !request.include_hidden
            {
                request.keys.retain(|&c| !sh.column_hidden(c));
            }
        });
    }
    fn keys(&mut self, u: &mut Pane, sh: &Sheet) {
        let req = &mut self.req;
        let first = req.from.1;
        let count = req.to.1 - first + 1;
        if count == 1 {
            note(
                u,
                format!("按 {} 列判断重复。选择多列可组合判断。", column(first)),
            );
            return;
        }
        u.horizontal(|u| {
            note(u, format!("判断列   {}/{}", req.keys.len(), count));
            if u.button("全选").clicked() {
                req.keys = (first..=req.to.1)
                    .filter(|&c| req.include_hidden || !sh.column_hidden(c))
                    .collect();
            }
            if u.button("清空").clicked() {
                req.keys.clear();
            }
            note(u, "所选列全部相同才算重复");
        });
        let row = filter::mapped(req.visible.as_deref().map(Vec::as_slice), req.from).0;
        let width = (u.available_width() - 12.) / 3.;
        let lines = count.div_ceil(3);
        u.spacing_mut().item_spacing.y = 4.;
        Scroller::vertical()
            .max_height(86.)
            .id_salt(("clean-keys", first, count))
            .show_rows(u, 26., lines, |u, range| {
                for n in range {
                    let (rect, _) =
                        u.allocate_exact_size(vec2(width * 3., 26.), Interaction::hover());
                    for i in 0..3 {
                        let col = first + n * 3 + i;
                        if col > req.to.1 {
                            break;
                        }
                        let slot = Rect::from_min_size(
                            rect.min + vec2(i as f32 * width, 0.),
                            vec2(width - 3., 26.),
                        );
                        let mut slot = sub(u, slot, ("key", col));
                        if sh.column_hidden(col) && !req.include_hidden {
                            note(&mut slot, format!("{} 列 · 已隐藏", column(col)));
                            continue;
                        }
                        let label =
                            if req.header && sh.ready(row) && !sh.input((row, col)).is_empty() {
                                format!(
                                    "{} · {}",
                                    column(col),
                                    sh.literal_text((row, col)).replace(['\n', '\r'], " ")
                                )
                            } else {
                                format!("{} 列", column(col))
                            };
                        let found = req.keys.binary_search(&col);
                        let mut selected = found.is_ok();
                        let resp = slot
                            .checkbox(&mut selected, Caption::new(truncate(&label, 11)).size(13.));
                        if resp.changed() {
                            match found {
                                Ok(j) => {
                                    req.keys.remove(j);
                                }
                                Err(j) => req.keys.insert(j, col),
                            }
                        }
                        resp.on_hover_text(truncate(&label, 64));
                    }
                }
            });
        u.spacing_mut().item_spacing.y = 6.;
    }
    fn heading(&self, p: &Preview) -> String {
        let count = p.affected;
        if count == 0 {
            return match self.which {
                Tool::Split => "未匹配分隔符，请更换分隔符",
                Tool::Fill if p.skipped_blank != 0 => "空白格没有来源，请调整范围或改用固定值",
                Tool::Fill => "选区内没有可填充的空白格",
                _ => "未找到重复项",
            }
            .into();
        }
        match self.which {
            Tool::Fill => {
                let mut summary = format!("将填充 {count} 个空白格");
                if p.skipped_blank > 0 {
                    summary += &format!("   ·   {} 格无来源", p.skipped_blank);
                }
                if p.skipped_hidden > 0 {
                    summary += &format!("   ·   跳过 {} 个隐藏行", p.skipped_hidden);
                }
                summary
            }
            Tool::Split => format!(
                "{count} 行可分列   ·   最多 {} 列   ·   写入 {} 至 {} 列",
                p.target.1 + 1 - p.target.0,
                column(p.target.0),
                column(p.target.1)
            ),
            Tool::Dedup => format!(
                "{} 组重复   ·   将删除 {count} 行   ·   保留 {} 行",
                p.groups,
                p.rows - count
            ),
            Tool::Highlight => format!(
                "{} 组重复   ·   高亮 {count} 处，含首次出现的项目",
                p.groups
            ),
        }
    }
    fn preview(&self, u: &mut Pane) {
        let (bounds, _) =
            u.allocate_exact_size(vec2(u.available_width(), 117.), Interaction::hover());
        frame(u.painter(), bounds, 8, PALE, LINE);
        let mut area = sub(u, bounds.shrink2(vec2(12., 8.)), "samples");
        let u = &mut area;
        let p = match &self.ready {
            None => {
                note(u, "正在检查数据并准备预览…");
                return;
            }
            Some(Err(error)) => {
                u.label(Caption::new(format!("{error:#}")).color(RED).size(13.5));
                return;
            }
            Some(Ok(p)) => p,
        };
        u.label(
            Caption::new(self.heading(p))
                .font(heavy(13.5))
                .color(if p.affected > 0 { GREEN } else { SUB }),
        );
        if p.affected == 0 || p.skipped_hidden > 0 && self.which != Tool::Fill {
            note(
                u,
                if p.skipped_hidden > 0 {
                    format!(
                        "已检查 {} 行，跳过 {} 个隐藏行、{} 个空白项",
                        p.rows, p.skipped_hidden, p.skipped_blank
                    )
                } else {
                    format!("已检查 {} 行，跳过 {} 个空白项", p.rows, p.skipped_blank)
                },
            );
        }
        let by_row = matches!(
            self.req.operation,
            Operation::Deduplicate { .. } | Operation::Highlight { by_row: true }
        );
        for ex in &p.examples {
            let source = if let Some(other) = ex.matches {
                if self.which == Tool::Dedup {
                    format!("删第 {} 行   留第 {} 行", ex.at.0 + 1, other.0 + 1)
                } else if self.which == Tool::Fill {
                    format!("{} → {}", address(other), address(ex.at))
                } else if by_row {
                    format!("第 {}、{} 行", other.0 + 1, ex.at.0 + 1)
                } else {
                    format!("{}、{}", address(other), address(ex.at))
                }
            } else {
                address(ex.at)
            };
            let w = if self.which == Tool::Split {
                72.
            } else if matches!(self.which, Tool::Dedup | Tool::Fill) {
                186.
            } else {
                133.
            };
            let (rect, _) =
                u.allocate_exact_size(vec2(u.available_width(), 21.), Interaction::hover());
            label(
                &u.painter()
                    .with_clip_rect(Rect::from_min_size(rect.min, vec2(w - 4., rect.height()))),
                rect.left_center(),
                Align2::LEFT_CENTER,
                source,
                font(12.5),
                SUB,
            );
            let fields = &ex.fields;
            let n = fields.len().clamp(1, 4);
            let cell = (rect.width() - w) / n as f32;
            for (i, value) in fields.iter().take(n).enumerate() {
                let r = Rect::from_min_size(
                    rect.min + vec2(w + i as f32 * cell, 0.),
                    vec2(cell - 2., rect.height()),
                );
                line(
                    u.painter(),
                    r.left_top() + vec2(0., 3.),
                    r.left_bottom() - vec2(0., 3.),
                    LINE,
                );
                let shown = if value.is_empty() { "空白" } else { value };
                label(
                    &u.painter().with_clip_rect(r),
                    r.left_center() + vec2(9., 0.),
                    Align2::LEFT_CENTER,
                    shown,
                    font(13.),
                    if value.is_empty() { SUB } else { INK },
                );
                u.interact(r, u.id().with((ex.at, i)), Interaction::hover())
                    .on_hover_text(shown);
            }
        }
    }
    fn footnote(&mut self, u: &mut Pane) {
        let projected = self.req.visible.is_some();
        if let Some(Ok(p)) = &self.ready
            && p.needs_confirmation()
        {
            if p.hidden_affected > 0 {
                let warning = if self.which == Tool::Fill {
                    format!("确认同时填充 {} 个隐藏的空白格", p.hidden_affected)
                } else {
                    format!(
                        "确认删除含 {} 条隐藏记录的整行，包括未选列",
                        p.hidden_affected
                    )
                };
                u.checkbox(
                    &mut self.approved,
                    Caption::new(warning).color(pair(0x914515, 0xffbc78)),
                );
                return;
            }
            let first = p.first_conflict.map(address).unwrap_or_default();
            let what = match (p.conflicts, p.formulas) {
                (0, n) => format!("{n} 个公式"),
                (n, 0) => format!("{n} 个已有值"),
                (v, f) => format!("{v} 个已有值和 {f} 个公式"),
            };
            let warning = format!("允许覆盖 {what}（首个为 {first}）");
            u.checkbox(
                &mut self.approved,
                Caption::new(warning).color(RED).size(13.),
            );
        } else {
            let note = match self.which {
                Tool::Fill if projected => "按筛选后的顺序填充，应用后回到原表。可一次撤销。",
                Tool::Fill => "只填选区内的空白格，保留已有值、公式和合并单元格。可一次撤销。",
                Tool::Highlight => "仅在当前表中显示，编辑后自动更新，不改动文件或底色。",
                Tool::Split if projected => "仅处理可见行，应用后回到原表。结果按文本保存。",
                Tool::Split => "结果按文本写入，保留前导零。只覆盖实际分出的字段。",
                Tool::Dedup if projected => {
                    "按可见顺序删除重复项所在整行，含未选列。隐藏行保留，完成后回到原表。"
                }
                Tool::Dedup => "将删除重复项所在的整行，包含未选列和隐藏列。可一次撤销。",
            };
            let tone = if self.which == Tool::Dedup {
                pair(0x914515, 0xffbc78)
            } else {
                SUB
            };
            u.horizontal(|u| {
                u.label(Caption::new(note).size(12.5).color(tone));
            });
        }
    }
}

fn fill_options(u: &mut Pane, opt: &mut Fill, csv: bool) {
    u.horizontal(|u| {
        note(u, "填充方式");
        u.selectable_value(opt, Fill::Above, "同上方");
        u.selectable_value(opt, Fill::Below, "同下方");
        let fixed = matches!(opt, Fill::Fixed { .. });
        if u.selectable_label(fixed, "固定值").clicked() && !fixed {
            *opt = Fill::Fixed {
                value: String::new(),
                as_text: false,
            };
            u.memory_mut(|m| m.request_focus(Id::new("fill-value")));
        }
    });
    u.horizontal(|u| match opt {
        Fill::Fixed { value, as_text } => {
            u.add(
                TextField::singleline(value)
                    .id(Id::new("fill-value"))
                    .desired_width(195.)
                    .hint_text("输入数字或文本"),
            );
            if !csv {
                u.checkbox(as_text, "按文本填充");
                note(u, "不会执行输入的公式");
            }
        }
        _ => note(u, "各列独立取最近的非空值。遇到公式时仅复制计算结果。"),
    });
}

fn split_options(u: &mut Pane, opt: &mut Split, trim: &mut bool) {
    u.horizontal(|u| {
        u.label(Caption::new("分隔符").font(heavy(13.5)));
        u.spacing_mut().item_spacing.x = 3.;
        for (choice, label) in [
            (Delimiter::Comma, "逗号"),
            (Delimiter::Semicolon, "分号"),
            (Delimiter::Tab, "制表符"),
            (Delimiter::Space, "空格"),
            (Delimiter::Pipe, "竖线"),
            (Delimiter::Newline, "换行"),
        ] {
            u.selectable_value(&mut opt.delimiter, choice, label);
        }
        let custom = matches!(&opt.delimiter, Delimiter::Custom(_));
        if u.selectable_label(custom, "自定义").clicked() && !custom {
            opt.delimiter = Delimiter::Custom(String::new());
            u.memory_mut(|m| m.request_focus(Id::new("clean-custom")));
        }
    });
    u.horizontal(|u| match &mut opt.delimiter {
        Delimiter::Custom(text) => {
            u.add(
                TextField::singleline(text)
                    .id(Id::new("clean-custom"))
                    .desired_width(170.)
                    .hint_text("输入分隔符"),
            );
            note(u, "可输入多个字符，如 ::");
        }
        Delimiter::Comma => note(u, "识别英文逗号、中文逗号和顿号"),
        Delimiter::Semicolon => note(u, "识别中英文分号"),
        Delimiter::Tab => note(u, "使用制表符分列"),
        Delimiter::Space => note(u, "识别半角空格、全角空格和不换行空格"),
        Delimiter::Pipe => note(u, "识别半角和全角竖线"),
        Delimiter::Newline => note(u, "按单元格内换行分列"),
    });
    u.horizontal(|u| {
        u.checkbox(trim, "去掉首尾空格");
        u.checkbox(&mut opt.quotes, "识别双引号");
        u.checkbox(&mut opt.merge, "合并连续分隔符");
    });
    u.horizontal(|u| {
        note(u, "写入位置");
        u.radio_value(&mut opt.append, false, "从原列开始");
        u.radio_value(&mut opt.append, true, "追加到末列，保留原文");
    });
}
