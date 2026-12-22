use super::*;
mod variants;

fn update(c: &Chart, op: impl FnOnce(&mut Chart)) -> Edits {
    let mut next = c.clone();
    op(&mut next);
    next.validate()?;
    change(Graphic::chart(next))
}
fn axis(u: &mut Pane, c: &Chart) -> Edits {
    let mut x = c.x_axis.title.clone();
    let mut y = c.y_axis.title.clone();
    field(u, "横轴", |u| {
        text(u, "horizontal-title", &mut x, "标题", 1, false);
    });
    field(u, "纵轴", |u| {
        text(u, "vertical-title", &mut y, "标题", 1, false);
    });
    if x != c.x_axis.title || y != c.y_axis.title {
        let mut next = c.clone();
        next.x_axis.title = x;
        next.y_axis.title = y;
        return typing(Graphic::chart(next), 12002);
    }
    let mut ys = c.y_axis.clone();
    let mut xs = c.x_axis.clone();
    u.horizontal(|u| {
        u.checkbox(&mut ys.grid, "网格线");
        if !c.kind.extended() {
            u.checkbox(&mut ys.reversed, "数值逆序");
        }
    });
    u.horizontal(|u| {
        let mut x = !xs.hidden;
        let mut y = !ys.hidden;
        u.checkbox(&mut x, "显示横轴");
        u.checkbox(&mut y, "显示纵轴");
        xs.hidden = !x;
        ys.hidden = !y;
    });
    for (key, target, base) in [
        ("最小值", &mut ys.min, 0.),
        ("最大值", &mut ys.max, 100.),
        ("主刻度", &mut ys.step, 10.),
    ] {
        field(u, key, |u| {
            let mut automatic = target.is_none();
            if u.checkbox(&mut automatic, "自动").changed() {
                *target = if automatic { None } else { Some(base) };
            }
            if let Some(v) = target {
                u.add_sized(
                    [100., 28.],
                    DragValue::new(v).range(-1e18..=1e18).max_decimals(4),
                );
            }
        });
    }
    if ys != c.y_axis || xs != c.x_axis {
        return update(c, |c| {
            c.x_axis = xs;
            c.y_axis = ys;
        });
    }
    Ok(None)
}
fn appearance(u: &mut Pane, c: &Chart, s: &mut State) -> Edits {
    let mut title = c.title.clone();
    if text(u, "title", &mut title, "图表标题", 1, false) && title != c.title {
        let mut next = c.clone();
        next.title = title;
        return typing(Graphic::chart(next), 12000);
    }
    let mut pos = c.legend;
    field(u, "图例", |u| {
        choose(
            u,
            &mut pos,
            &[
                (Legend::None, "隐藏"),
                (Legend::Bottom, "底部"),
                (Legend::Right, "右侧"),
                (Legend::Top, "顶部"),
                (Legend::Left, "左侧"),
            ],
        )
    });
    if pos != c.legend {
        return update(c, |c| c.legend = pos);
    }
    if let Some(v) = variants::controls(u, c)? {
        return Ok(Some(v));
    }
    if c.kind.stackable() {
        let mut group = c.series[0].grouping;
        field(u, "排列", |u| {
            choose(
                u,
                &mut group,
                &[
                    (ChartGrouping::Clustered, "常规"),
                    (ChartGrouping::Stacked, "堆积"),
                    (ChartGrouping::Percent, "百分比堆积"),
                ],
            )
        });
        if group != c.series[0].grouping {
            return update(c, |c| c.set_grouping(group));
        }
    }
    if c.kind.pie() && c.pie_detail.is_none() && c.view_3d.is_none() {
        let mut hole = c.hole;
        let mut angle = c.start_angle;
        field(u, "起始角", |u| {
            size_control(u, &mut angle, 0., 359., "°");
        });
        if c.kind == ChartKind::Doughnut {
            field(u, "内径", |u| {
                size_control(u, &mut hole, 10., 90., "%");
            });
        }
        if angle != c.start_angle || hole != c.hole {
            return update(c, |c| {
                c.start_angle = angle;
                c.hole = hole;
            });
        }
    }
    if c.kind.binned() {
        let mut bins = c.bins;
        let mut mode = if bins.by_category {
            3
        } else if bins.width.is_some() {
            1
        } else if bins.count.is_some() {
            2
        } else {
            0
        };
        field(u, "分组", |u| {
            choose(
                u,
                &mut mode,
                &[
                    (0, "自动"),
                    (1, "指定组距"),
                    (2, "指定组数"),
                    (3, "按类别汇总"),
                ],
            )
        });
        bins.by_category = mode == 3;
        if mode == 1 {
            let width = bins.width.get_or_insert(1.);
            field(u, "组距", |u| {
                u.add_sized(
                    [130., 28.],
                    DragValue::new(width).range(0.000001..=1e12).max_decimals(6),
                );
            });
        } else {
            bins.width = None;
        }
        if mode == 2 {
            let count = bins.count.get_or_insert(8);
            field(u, "组数", |u| {
                u.add_sized([130., 28.], DragValue::new(count).range(1..=1024));
            });
        } else {
            bins.count = None;
        }
        if mode != 3 {
            for (label, edge, default) in [
                ("下溢", &mut bins.lower, 0.),
                ("上溢", &mut bins.upper, 100.),
            ] {
                field(u, label, |u| {
                    let mut use_edge = edge.is_some();
                    if u.checkbox(&mut use_edge, "启用").changed() {
                        *edge = use_edge.then_some(default);
                    }
                    if let Some(v) = edge {
                        u.add_sized(
                            [97., 28.],
                            DragValue::new(v).range(-1e18..=1e18).max_decimals(4),
                        );
                    }
                });
            }
        }
        if bins != c.bins {
            return update(c, |c| c.bins = bins);
        }
    }
    if c.kind == ChartKind::BoxWhisker {
        let mut mode = c.exclusive;
        field(u, "四分位", |u| {
            choose(u, &mut mode, &[(true, "不含中位数"), (false, "包含中位数")])
        });
        if mode != c.exclusive {
            return update(c, |c| c.exclusive = mode);
        }
    }
    if c.kind == ChartKind::Stock {
        if c.series.len() == 4 {
            let mut volume = c.has_volume();
            field(u, "首列", |u| {
                choose(u, &mut volume, &[(false, "开盘价"), (true, "成交量")])
            });
            if volume != c.has_volume() {
                let mut next = c.clone();
                next.set_volume(volume)?;
                return change(Graphic::chart(next));
            }
        }
        if c.series.len() - usize::from(c.has_volume()) == 4 {
            let (mut up, mut down) = (c.stock_up, c.stock_down);
            u.horizontal(|u| {
                if let Some(Some(pick)) = color(u, Some(up), "上涨") {
                    up = pick;
                }
                if let Some(Some(pick)) = color(u, Some(down), "下跌") {
                    down = pick;
                }
            });
            if up != c.stock_up || down != c.stock_down {
                return update(c, |c| {
                    c.stock_up = up;
                    c.stock_down = down;
                });
            }
        }
    }
    if c.kind == ChartKind::Surface {
        let (mut contour, mut wire) = (c.contour, c.wireframe);
        field(u, "视角", |u| {
            choose(
                u,
                &mut contour,
                &[(false, "三维曲面"), (true, "俯视等高线")],
            )
        });
        u.checkbox(&mut wire, "只显示线框");
        if (contour, wire) != (c.contour, c.wireframe) {
            return update(c, |c| {
                c.contour = contour;
                c.wireframe = wire;
            });
        }
    }
    if matches!(
        c.kind,
        ChartKind::Column | ChartKind::Bar | ChartKind::Combo | ChartKind::Stock
    ) {
        let mut gap = c.gap;
        field(u, "间距", |u| {
            size_control(u, &mut gap, 0., 500., "%");
        });
        if gap != c.gap {
            return update(c, |c| c.gap = gap);
        }
    }
    if let Some(colors) = palette(u, c.palette[0]) {
        return update(c, |c| c.set_palette(colors));
    }
    if c.kind == ChartKind::Surface {
        return Ok(None);
    }
    rule(u);
    heading(u, "数据标签");
    let mut labels = c.labels;
    u.horizontal(|u| {
        u.checkbox(&mut labels.value, "数值");
        u.checkbox(&mut labels.category, "类别");
        if c.kind.pie() {
            u.checkbox(&mut labels.percent, "百分比");
        } else {
            u.checkbox(&mut labels.name, "系列名");
        }
    });
    if labels != c.labels {
        return update(c, |c| c.set_labels(labels));
    }
    rule(u);
    let mut index = s.series.min(c.series.len() - 1);
    field(u, "系列", |u| {
        Choice::from_id_salt("series")
            .width(u.available_width())
            .height(240.)
            .selected_text(format!(
                "{}  {}",
                index + 1,
                truncate(&c.series[index].name, 12)
            ))
            .show_ui(u, |u| {
                for (i, item) in c.series.iter().enumerate() {
                    if u.selectable_value(
                        &mut index,
                        i,
                        format!("{}  {}", i + 1, truncate(&item.name, 16)),
                    )
                    .clicked()
                    {
                        u.close();
                    }
                }
            });
    });
    s.series = index;
    let current = &c.series[index];
    if c.kind == ChartKind::BoxWhisker {
        let mut next = current.clone();
        u.horizontal(|u| {
            u.checkbox(&mut next.mean_marker, "均值标记");
            u.checkbox(&mut next.mean_line, "均值连线");
        });
        u.horizontal(|u| {
            u.checkbox(&mut next.inner_points, "内部点");
            u.checkbox(&mut next.outliers, "异常值");
        });
        if &next != current {
            return update(c, |c| c.series[index] = next);
        }
    }
    if c.kind == ChartKind::Waterfall {
        let mut active = current.connectors;
        if u.checkbox(&mut active, "显示连接线").changed() {
            return update(c, |c| c.series[index].connectors = active);
        }
    }
    if c.kind.hierarchy() || c.kind == ChartKind::Waterfall {
        return Ok(None);
    }
    let mut rgb = current.color;
    let mut kind = current.kind;
    let mut secondary = current.secondary;
    let mut line = current.line;
    let mut marker = current.marker;
    let mut smooth = current.smooth;
    if c.kind == ChartKind::Combo {
        field(u, "图形", |u| {
            choose(
                u,
                &mut kind,
                &[
                    (ChartKind::Column, "柱形"),
                    (ChartKind::Line, "折线"),
                    (ChartKind::Area, "面积"),
                ],
            )
        });
    }
    u.horizontal(|u| {
        if let Some(Some(pick)) = color(u, Some(rgb), "系列颜色") {
            rgb = pick;
        }
        if c.series.len() > 1
            && c.view_3d.is_none()
            && matches!(
                c.kind,
                ChartKind::Combo | ChartKind::Column | ChartKind::Line | ChartKind::Area
            )
        {
            u.checkbox(&mut secondary, "次坐标轴");
        }
    });
    if matches!(
        kind,
        ChartKind::Scatter | ChartKind::Line | ChartKind::Radar
    ) {
        u.horizontal(|u| {
            u.checkbox(&mut marker, "标记");
            if kind == ChartKind::Scatter {
                u.checkbox(&mut line, "连线");
            }
            if line && kind != ChartKind::Radar {
                u.checkbox(&mut smooth, "平滑");
            }
        });
    }
    if (kind, rgb, secondary, line, marker, smooth)
        != (
            current.kind,
            current.color,
            current.secondary,
            current.line,
            current.marker,
            current.smooth,
        )
    {
        ensure!(
            !secondary
                || c.series
                    .iter()
                    .enumerate()
                    .any(|(i, s)| i != index && !s.secondary),
            "请至少保留一个主坐标轴系列"
        );
        return update(c, |c| {
            let s = &mut c.series[index];
            s.kind = kind;
            s.color = rgb;
            s.secondary = secondary;
            s.line = line;
            s.marker = marker;
            s.smooth = smooth;
        });
    }
    Ok(None)
}

fn data(u: &mut Pane, c: &Chart, s: &mut State) -> Edits {
    if c.linked() {
        note(
            u,
            "已关联工作表。修改源单元格会更新图表。在此替换数据会改用独立数据。",
        );
    }
    let xy = c.kind.xy();
    let bubble = c.kind == ChartKind::Bubble;
    let range = if c.kind == ChartKind::Stock {
        "首列是日期，随后依次为成交量、开盘、最高、最低、收盘。可省略成交量或开盘，四列数值时在样式中指定首列。"
    } else if c.kind == ChartKind::Surface {
        "首行是系列名，首列是类别，至少需要两行、两列数值。"
    } else if bubble {
        "每组 3 列，依次为 X、Y、大小。"
    } else if xy {
        "每组 2 列，依次为 X 和 Y。"
    } else if c.kind.hierarchy() {
        "首列用「上级 › 下级」表示层次，其余列为数值。"
    } else {
        "首行是系列名称，首列是类别。空数值表示缺失。"
    };
    note(u, range);
    if let Some(buffer) = &mut s.draft {
        text(
            u,
            "series-paste",
            buffer,
            "从电子表格粘贴",
            8,
            std::mem::take(&mut s.focus),
        );
        let mut commit = false;
        let mut cancel = false;
        u.horizontal(|u| {
            commit = action(u, None, "应用数据", true);
            cancel = u.button("取消").clicked();
        });
        if commit {
            let mut next = c.clone();
            next.replace_tsv(buffer)?;
            s.draft = None;
            s.cursor = (0, 0);
            return change(Graphic::chart(next));
        }
        if cancel {
            s.draft = None;
            s.invalid = None;
        }
        note(u, "点击应用后才会写入图表。");
        return Ok(None);
    }
    let mut paste = false;
    u.horizontal(|u| {
        paste = u.button("整块编辑 / 粘贴").clicked();
        if u.button("复制数据").clicked() {
            u.ctx().copy_text(c.tsv());
        }
    });
    if paste {
        s.datum = None;
        s.draft = Some(c.tsv());
        s.focus = true;
        return Ok(None);
    }
    let start = s.cursor.0.min(c.points().saturating_sub(1));
    let last = (start + 6).min(c.points());
    let stride = if bubble {
        3
    } else if xy {
        2
    } else {
        1
    };
    let count = c.series.len() * stride + usize::from(!xy);
    let mut replacement = None;
    let mut delete = None;
    let mut total = None;
    let cols = count.min(3);
    let width = ((u.available_width() - 28.) / cols as f32 - 5.).max(67.);
    Scroller::horizontal().id_salt("chart-data").show(u, |u| {
        u.spacing_mut().item_spacing.y = 3.;
        for row in std::iter::once(0).chain(start + 1..=last) {
            u.horizontal(|u| {
                u.set_height(29.);
                u.spacing_mut().item_spacing.x = 3.;
                u.label(
                    Caption::new(if row == 0 {
                        "  ".into()
                    } else {
                        format!("{row:2}")
                    })
                    .size(11.)
                    .color(SUB),
                );
                for col in 0..count {
                    let kind = col.saturating_sub(usize::from(!xy));
                    let series = &c.series[kind / stride];
                    let k = kind % stride;
                    let value = if !xy && col == 0 {
                        if row == 0 {
                            "类别".into()
                        } else {
                            let mut names = c
                                .levels
                                .iter()
                                .rev()
                                .filter_map(|level| level.get(row - 1).cloned())
                                .collect::<Vec<_>>();
                            names.push(c.label(row - 1));
                            names.join(" › ")
                        }
                    } else if row == 0 {
                        if xy && k == 0 {
                            "X".into()
                        } else if k == 2 {
                            "大小".into()
                        } else {
                            series.name.clone()
                        }
                    } else {
                        let vector = if xy && k == 0 {
                            &series.x
                        } else if k == 2 {
                            &series.sizes
                        } else {
                            &series.values
                        };
                        vector
                            .get(row - 1)
                            .copied()
                            .flatten()
                            .map(|v| v.to_string())
                            .unwrap_or_default()
                    };
                    let fixed = row == 0 && (!xy && col == 0 || xy && k != 1);
                    // Keep an incomplete number (e.g. "-" or "3.") in the
                    // active field. Commit only a valid value to undo history.
                    let current = s.datum.as_ref().filter(|(at, _)| *at == (row, col));
                    let mut new = current.map_or_else(|| value.clone(), |(_, draft)| draft.clone());
                    let mut changed = false;
                    let mut focused = false;
                    u.add_enabled_ui(!fixed, |u| {
                        let field = TextField::singleline(&mut new)
                            .font(if row == 0 { heavy(12.) } else { font(13.) })
                            .desired_width(width - 12.)
                            .min_size(vec2(width, 27.))
                            .margin(Margin::symmetric(5, 4))
                            .id(u.id().with(("datum", row, col)))
                            .show(u);
                        menus::text(&field, &new);
                        changed = field.response.changed();
                        focused = field.response.has_focus();
                    });
                    if changed {
                        replacement = Some((row, col, new.clone()));
                        s.datum = focused.then_some(((row, col), new));
                    } else if !focused && current.is_some() {
                        s.datum = None;
                        s.invalid = None;
                    }
                }
                if row != 0 {
                    if c.kind == ChartKind::Waterfall {
                        let mut check = c.subtotals.contains(&(row - 1));
                        if u.checkbox(&mut check, "合计").changed() {
                            total = Some(row - 1);
                        }
                    }
                    if button(u, Icon::Close, "删除数据行", false, c.points() > 1) {
                        delete = Some(row);
                    }
                }
            });
        }
    });
    if let Some((row, col, value)) = replacement {
        let next = c.with_cell(row, col, &value)?;
        s.invalid = None;
        if next == *c {
            return Ok(None);
        }
        return typing(Graphic::chart(next), 20000 + row as u64 * 512 + col as u64);
    }
    if let Some(row) = delete {
        s.datum = None;
        return change(Graphic::chart(c.without_point(row - 1)?));
    }
    if let Some(i) = total {
        return update(c, |c| {
            if c.subtotals.contains(&i) {
                c.subtotals.retain(|&v| v != i);
            } else {
                c.subtotals.push(i);
            }
        });
    }
    let mut add = false;
    let mut add_series = false;
    let mut remove_series = false;
    u.horizontal(|u| {
        if u.button("上一组").clicked() {
            s.cursor.0 = start.saturating_sub(6);
        }
        u.label(
            Caption::new(format!("{}–{} / {}", start + 1, last, c.points()))
                .size(12.)
                .color(SUB),
        );
        if u.button("下一组").clicked() && last < c.points() {
            s.cursor.0 = last;
        }
    });
    u.horizontal(|u| {
        add = u.button("加行").clicked();
        if !c.kind.single() && c.kind != ChartKind::Stock {
            add_series = u.button("加系列").clicked();
            if c.series.len() > 1 {
                remove_series = u.button("删末系列").clicked();
            }
        }
    });
    if start != s.cursor.0 {
        s.datum = None;
        s.invalid = None;
    }
    if add || add_series || remove_series {
        s.datum = None;
        let mut rows = c
            .tsv()
            .lines()
            .map(|r| r.split('\t').map(String::from).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        if add {
            let mut data = vec!["0".to_owned(); count];
            data[0] = if xy {
                rows.len().to_string()
            } else {
                format!("类别 {}", rows.len())
            };
            rows.push(data);
            s.cursor.0 = (rows.len() - 2) / 6 * 6;
        }
        for (r, row) in rows.iter_mut().enumerate() {
            if add_series {
                if xy {
                    row.push(if r == 0 { "X".into() } else { r.to_string() });
                }
                row.push(if r == 0 {
                    format!("系列 {}", c.series.len() + 1)
                } else {
                    "0".into()
                });
                if bubble {
                    row.push(if r == 0 { "大小" } else { "1" }.into());
                }
            }
            if remove_series {
                row.truncate(row.len() - stride);
            }
        }
        let mut next = c.clone();
        next.replace_tsv(
            &rows
                .iter()
                .map(|r| r.join("\t"))
                .collect::<Vec<_>>()
                .join("\n"),
        )?;
        return change(Graphic::chart(next));
    }
    Ok(None)
}
pub(super) fn controls(u: &mut Pane, c: &Chart, s: &mut State) -> Edits {
    let mut kind = c.kind;
    let options = ChartKind::INSERT
        .into_iter()
        .chain(ChartKind::EXTENDED)
        .map(|k| (k, k.label()))
        .collect::<Vec<_>>();
    field(u, "类型", |u| choose(u, &mut kind, &options));
    if kind != c.kind {
        let mut next = c.clone();
        next.set_kind(kind)?;
        s.draft = None;
        s.datum = None;
        return change(Graphic::chart(next));
    }
    let before = s.panel;
    if c.kind.pie() || c.kind.hierarchy() || c.kind == ChartKind::Funnel {
        s.panel = s.panel.min(1);
        segments(u, &mut s.panel, &[(0, "样式"), (1, "数据")]);
    } else {
        segments(u, &mut s.panel, &[(0, "样式"), (1, "数据"), (2, "坐标轴")]);
    }
    if before != s.panel {
        s.invalid = None;
        s.datum = None;
    }
    match s.panel {
        0 => appearance(u, c, s),
        1 => data(u, c, s),
        _ => axis(u, c),
    }
}
