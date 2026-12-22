use super::*;
use qingban::office::slides::{BarShape, ChartView3D, PieDetail, PieSplit};

pub(super) fn controls(u: &mut Pane, c: &Chart) -> Edits {
    let mut view = c.view_3d;
    let mut detail = c.pie_detail.clone();
    if c.kind == ChartKind::Pie {
        let mut mode = if let Some(p) = &detail {
            if p.bar { 3 } else { 2 }
        } else if view.is_some() {
            1
        } else {
            0
        };
        let prev = mode;
        field(u, "样式", |u| {
            choose(
                u,
                &mut mode,
                &[
                    (0, "平面饼图"),
                    (1, "三维饼图"),
                    (2, "复合饼图"),
                    (3, "复合条饼图"),
                ],
            )
        });
        if mode != prev {
            view = (mode == 1).then_some(ChartView3D {
                elevation: 35,
                rotation: 0,
                ..Default::default()
            });
            detail = (mode > 1).then(|| PieDetail {
                bar: mode == 3,
                ..detail.unwrap_or_default()
            });
        }
    } else if c.kind.has_3d() && c.series.iter().all(|s| !s.secondary) {
        let mut active = view.is_some();
        if u.checkbox(&mut active, "三维视图").changed() {
            view = active.then(ChartView3D::default);
        }
    }
    if let Some(v) = &mut view {
        if matches!(c.kind, ChartKind::Bar | ChartKind::Column) {
            use BarShape::*;
            field(u, "形状", |u| {
                choose(
                    u,
                    &mut v.shape,
                    &[
                        (Box, "方柱"),
                        (Cylinder, "圆柱"),
                        (Cone, "圆锥"),
                        (Pyramid, "棱锥"),
                        (ConeToMax, "截圆锥"),
                        (PyramidToMax, "截棱锥"),
                    ],
                )
            });
            if c.series[0].grouping == ChartGrouping::Clustered {
                u.checkbox(&mut v.separate_series, "沿深度排列系列");
            }
        }
        field(u, "旋转", |u| {
            let mut degree = i32::from(v.elevation);
            u.add_sized(
                [83., 28.],
                DragValue::new(&mut degree)
                    .range(-90..=90)
                    .prefix("X ")
                    .suffix("°"),
            );
            u.add_sized(
                [83., 28.],
                DragValue::new(&mut v.rotation)
                    .range(0..=360)
                    .prefix("Y ")
                    .suffix("°"),
            );
            v.elevation = degree as i16;
        });
        field(u, "深度", |u| {
            u.add_sized(
                [103., 28.],
                DragValue::new(&mut v.depth).range(20..=2000).suffix("%"),
            );
        });
    }
    if let Some(p) = &mut detail {
        let mut mode = match p.split {
            PieSplit::Auto => 0,
            PieSplit::Last(_) => 1,
            PieSplit::Percent(_) => 2,
            PieSplit::Below(_) => 3,
            PieSplit::Selected(_) => 4,
        };
        let prev = mode;
        let mut types = vec![(0, "自动"), (1, "按位置"), (2, "按百分比"), (3, "按数值")];
        if mode == 4 {
            types.push((4, "保留原自定义分组"));
        }
        field(u, "拆分", |u| choose(u, &mut mode, &types));
        if mode != prev {
            p.split = match mode {
                1 => PieSplit::Last(c.points().div_ceil(3)),
                2 => PieSplit::Percent(10.),
                3 => PieSplit::Below(10.),
                _ => PieSplit::Auto,
            };
        }
        match &mut p.split {
            PieSplit::Last(n) => field(u, "末尾", |u| {
                u.add_sized(
                    [100., 28.],
                    DragValue::new(n)
                        .range(1..=c.points().saturating_sub(1).max(1))
                        .suffix(" 项"),
                );
            }),
            PieSplit::Below(n) => field(u, "小于", |u| {
                u.add_sized(
                    [130., 28.],
                    DragValue::new(n).range(0.0..=1e18).max_decimals(3),
                );
            }),
            PieSplit::Percent(n) => field(u, "低于", |u| {
                u.add_sized([103., 28.], DragValue::new(n).range(0.0..=100.).suffix("%"));
            }),
            _ => {}
        }
        field(u, "副图", |u| {
            u.add_sized(
                [103., 28.],
                DragValue::new(&mut p.size).range(5..=200).suffix("%"),
            );
        });
        u.checkbox(&mut p.connectors, "显示连接线");
    }
    if view != c.view_3d || detail != c.pie_detail {
        return update(c, |c| {
            c.view_3d = view;
            c.pie_detail = detail;
        });
    }
    Ok(None)
}
