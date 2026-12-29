use super::*;
fn note(u: &mut Pane, s: impl Into<String>) {
    u.label(Caption::new(s).color(SUB).size(13.));
}
fn field(
    u: &mut Pane,
    title: &str,
    selected: &mut Option<usize>,
    columns: &[usize],
    name: &impl Fn(usize) -> String,
    optional: bool,
) {
    note(u, title);
    Choice::from_id_salt(title)
        .width(210.)
        .height(256.)
        .selected_text(selected.map(name).unwrap_or_else(|| "不拆分".to_owned()))
        .show_ui(u, |u| {
            if optional {
                u.selectable_value(selected, None, "不拆分");
                u.separator();
            }
            Scroller::vertical()
                .id_salt("fields")
                .max_height(199.)
                .show_rows(u, 29., columns.len(), |u, visible| {
                    for &c in &columns[visible] {
                        u.selectable_value(selected, Some(c), name(c));
                    }
                });
        });
}
impl Dialog {
    pub(super) fn draw(&mut self, u: &mut Pane, b: &Book, cancel: &mut bool, apply: &mut bool) {
        if self.source.is_some() {
            self.edit_source(u, b);
            return;
        }
        let sh = &b.sheets[self.request.sheet];
        u.set_width(605.);
        u.spacing_mut().item_spacing = vec2(9., 7.);
        u.horizontal(|u| {
            let title = if self.target.is_some() {
                "刷新透视汇总"
            } else {
                "透视汇总"
            };
            u.label(Caption::new(title).font(heavy(19.)).color(INK));
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                *cancel = tool(u, Icon::Close, "取消   Esc");
                if self.projection.is_none() && !sh.is_csv() && action(u, None, "更改范围", false)
                {
                    self.source = Some(source::Pick::new(self, sh));
                }
                if self.target.is_some() && u.checkbox(&mut self.new_copy, "另建汇总表").changed()
                {
                    self.invalidate();
                }
            });
        });
        if self.source.is_some() {
            // Keep the panel bounds stable on mouse-up. Shrinking to just the
            // header would turn the range button into an outside click.
            u.ctx().request_repaint();
        }
        let old = self.request;
        let req = &mut self.request;
        let (lo, hi) = req.range;
        let map = self.projection.as_deref().map(Vec::as_slice);
        let n = map.map_or_else(|| sh.view_extent().0 + 1, <[usize]>::len);
        let range = if map.is_some() {
            format!("筛选结果 · {} 行", n.min(hi.0 + 1).saturating_sub(lo.0))
        } else if hi.0 + 1 == ROWS {
            format!("{} 至 {} 列末行", address(lo), column(hi.1))
        } else {
            format!(
                "{} : {}",
                address(lo),
                address((hi.0.min(n.saturating_sub(1)), hi.1))
            )
        };
        u.horizontal(|u| {
            note(
                u,
                format!("{}   ·   {range}   ·   仅可见行", truncate(&sh.name, 17)),
            );
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                u.checkbox(&mut req.header, "首行是表头");
                if map.is_none() && !sh.is_csv() && sh.complete() && self.fixed_end < ROWS - 1 {
                    let mut extend = hi.0 == ROWS - 1;
                    if u.checkbox(&mut extend, "延伸到末行").changed() {
                        req.range.1.0 = if extend { ROWS - 1 } else { self.fixed_end };
                    }
                }
            });
        });
        u.separator();
        let top = filter::mapped(map, lo).0;
        let name = |c| {
            let code = column(c);
            if !req.header || !sh.ready(top) || sh.is_formula((top, c)) {
                return code;
            }
            let value = sh.literal_text((top, c));
            if value.trim().is_empty() {
                return code;
            }
            format!(
                "{code}  {}",
                truncate(value.trim(), 13).replace(['\r', '\n'], " ")
            )
        };
        u.horizontal(|u| {
            let mut group = Some(req.group);
            field(u, "行字段", &mut group, &self.columns, &name, false);
            req.group = group.unwrap_or(req.group);
            u.add_space(17.);
            field(u, "列字段", &mut req.split, &self.columns, &name, true);
        });
        u.horizontal(|u| {
            let mut value = Some(req.value);
            field(u, "值字段", &mut value, &self.columns, &name, false);
            req.value = value.unwrap_or(req.value);
            u.add_space(17.);
            note(u, "计算方式");
            Choice::from_id_salt("aggregate")
                .width(198.)
                .selected_text(req.aggregate.caption())
                .show_ui(u, |u| {
                    use Aggregate::*;
                    for op in [Sum, Mean, Count, CountNumbers, Min, Max] {
                        u.selectable_value(&mut req.aggregate, op, op.caption());
                    }
                });
        });
        u.horizontal(|u| {
            note(u, "行排序");
            let sorts = [
                (PivotSort::Name, "按分组名称"),
                (PivotSort::Descending, "汇总值从高到低"),
                (PivotSort::Ascending, "汇总值从低到高"),
            ];
            Choice::from_id_salt("sort")
                .width(210.)
                .selected_text(sorts.iter().find(|(k, _)| *k == req.sort).unwrap().1)
                .show_ui(u, |u| {
                    for (s, label) in sorts {
                        u.selectable_value(&mut req.sort, s, label);
                    }
                });
            u.add_space(17.);
            u.checkbox(&mut req.totals, "显示总计");
            u.checkbox(&mut req.skip_blank, "跳过空白分组");
        });
        if *req != old {
            self.invalidate();
        }
        self.refresh(u.ctx(), b);
        let csv = sh.is_csv();
        self.preview(u);
        let updating = self.target.is_some() && !self.new_copy;
        u.horizontal(|u| {
            note(
                u,
                if csv {
                    "单独生成 XLSX 快照，原 CSV 保持不变"
                } else if self.projection.is_some() {
                    "只生成当前筛选结果的快照"
                } else if updating {
                    "只更新汇总区域，可撤销"
                } else {
                    "新工作表可在「数据」中刷新"
                },
            );
            u.with_layout(Layout::right_to_left(Align::Center), |u| {
                let submit = if csv {
                    "生成新工作簿"
                } else if updating {
                    "应用刷新"
                } else {
                    "生成汇总表"
                };
                if matches!(self.ready, Some(Ok(_))) {
                    *apply = action(u, None, submit, true);
                } else {
                    u.add_enabled(false, Button::new(submit));
                }
                *cancel |= action(u, None, "取消", false);
            });
        });
    }

    fn preview(&self, u: &mut Pane) {
        let height = (u.ctx().content_rect().height() - 340.).clamp(115., 210.);
        let (rect, _) =
            u.allocate_exact_size(vec2(u.available_width(), height), Interaction::hover());
        frame(u.painter(), rect, 8, PALE, LINE);
        let content = rect.shrink2(vec2(12., 9.));
        let u = &mut sub(u, content, "preview");
        let out = match &self.ready {
            None => {
                let scanned = self
                    .task
                    .as_ref()
                    .map_or(0, |t| t.progress.rows.load(Relaxed));
                note(
                    u,
                    if scanned > 0 {
                        format!("正在汇总，已扫描 {scanned} 行…")
                    } else {
                        "正在准备预览…".into()
                    },
                );
                return;
            }
            Some(Err(e)) => {
                u.label(Caption::new(format!("{e:#}")).color(RED).size(13.5));
                return;
            }
            Some(Ok(out)) => out,
        };
        let sh = &out.book.sheets[out.book.active];
        let (r, c) = sh
            .pivot_link()
            .map_or_else(|| sh.view_extent(), |link| link.last);
        let summary = out
            .total
            .map(|n| format!("{} {}", self.request.aggregate.caption(), decimal(n)))
            .unwrap_or_default();
        u.horizontal(|u| {
            u.label(
                Caption::new(format!(
                    "{} 条记录   ·   {} 组   ·   {summary}",
                    out.records, out.groups
                ))
                .font(heavy(13.))
                .color(GREEN),
            );
            if out.skipped > 0 {
                note(u, format!("跳过 {} 行", out.skipped));
            }
            if out.cached {
                note(u, "含缓存值");
            }
            if out.non_numeric > 0 && self.request.aggregate != Aggregate::Count {
                note(u, format!("{} 项非数字", out.non_numeric));
            }
        });
        let left = u.available_width();
        let w = (left / (c + 1) as f32).clamp(131., 263.);
        Scroller::both()
            .auto_shrink([false, false])
            .id_salt("preview-grid")
            .show_viewport(u, |u, vp| {
                let start = u.max_rect().min;
                u.set_min_size(vec2((c + 1) as f32 * w, (r + 1) as f32 * 26.));
                let width = (c + 1) as f32 * w;
                for row in vp.top().div_euclid(26.) as usize
                    ..=(vp.bottom().div_euclid(26.) as usize).min(r)
                {
                    let y = row as f32 * 26.;
                    let strong = row == 0 || self.request.totals && row == r;
                    if strong {
                        u.painter().rect_filled(
                            Rect::from_min_size(start + vec2(0., y), vec2(width, 26.)),
                            2,
                            pair(0xe1efe9, 0x253c33),
                        );
                    }
                    for col in vp.left().div_euclid(w) as usize
                        ..=(vp.right().div_euclid(w) as usize).min(c)
                    {
                        let rect =
                            Rect::from_min_size(start + vec2(col as f32 * w, y), vec2(w, 26.))
                                .shrink2(vec2(7., 0.));
                        let text = sh.literal_text((row, col));
                        let right = col > 0 && row > 0;
                        let (pt, align) = if right {
                            (rect.right_center(), Align2::RIGHT_CENTER)
                        } else {
                            (rect.left_center(), Align2::LEFT_CENTER)
                        };
                        label(
                            &u.painter().with_clip_rect(rect),
                            pt,
                            align,
                            truncate(&text, 50),
                            if strong { heavy(13.) } else { font(13.) },
                            if strong { INK } else { TEXT },
                        );
                    }
                }
            });
    }
}
