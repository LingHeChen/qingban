use super::*;
use qingban::office::sheet::{
    Border, BorderLines, BorderPlacement as Placement, BorderStyle, Borders,
};

#[derive(Clone, Copy)]
pub(super) struct Choice(Placement, Border);

pub(super) fn apply(v: &mut View, sheet: &mut Sheet, Choice(kind, line): Choice) {
    let ranges = v
        .grid
        .areas()
        .into_iter()
        .map(|a| (a.lo, a.hi))
        .collect::<Vec<_>>();
    if ranges
        .iter()
        .map(|&(lo, hi)| region_size(lo, hi))
        .sum::<usize>()
        > 100_000
    {
        v.message("选区过大，请分批设置边框");
        return;
    }
    let rows = v.grid.rows();
    prepare::change(v, sheet, move |v, sheet| {
        match sheet.apply_borders(&ranges, rows.as_deref().map(Vec::as_slice), kind, line) {
            Ok(true) => {
                v.grid.old_ext = None;
                v.edit();
            }
            Ok(false) => {}
            Err(e) => v.message(e.to_string()),
        }
    });
}

pub(super) fn paint(p: &Brush, lines: &BorderLines, clip: Rect, zoom: f32) {
    let brush = p.with_clip_rect(clip);
    lines.paint(bounds(clip), zoom.max(0.75), |[x, y, w, h], c| {
        brush.rect_filled(
            Rect::from_min_size(pos2(x, y), vec2(w, h)),
            0,
            if c == 0 { pair(0, 0x919fa2) } else { rgb(c) },
        );
    });
}
pub(super) fn bounds(r: Rect) -> [f32; 4] {
    [r.left(), r.top(), r.width(), r.height()]
}

fn icon(p: &Brush, center: Location, mode: Placement, thick: bool) {
    use Placement::*;
    let r = Rect::from_center_size(center, Delta::splat(15.));
    let sides = [
        (r.left_top(), r.left_bottom(), mode == Left),
        (r.right_top(), r.right_bottom(), mode == Right),
        (r.left_top(), r.right_top(), mode == Top),
        (r.left_bottom(), r.right_bottom(), mode == Bottom),
        (
            r.left_center(),
            r.right_center(),
            matches!(mode, Inside | Horizontal),
        ),
        (
            r.center_top(),
            r.center_bottom(),
            matches!(mode, Inside | Vertical),
        ),
    ];
    for (i, (a, b, on)) in sides.into_iter().enumerate().rev() {
        let chosen = mode == All || mode == Outside && i < 4 || on;
        p.line_segment(
            [a, b],
            Stroke::new(
                if !chosen {
                    0.8
                } else if thick {
                    2.4
                } else {
                    1.4
                },
                if chosen { INK } else { rgb(0xcad4d8) },
            ),
        );
    }
    if mode == Clear {
        p.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.5, RED));
    }
}

pub(super) fn menu(u: &mut Pane, pen: &mut Border) -> Option<Choice> {
    use BorderStyle::*;
    use Placement::*;
    u.set_min_width(170.);
    let mut pick = None;
    for (title, mode, thick) in [
        ("全部边框", All, false),
        ("外边框", Outside, false),
        ("粗外边框", Outside, true),
        ("内部边框", Inside, false),
        ("无边框", Clear, false),
        ("上边框", Top, false),
        ("下边框", Bottom, false),
        ("左边框", Left, false),
        ("右边框", Right, false),
        ("内部横线", Horizontal, false),
        ("内部竖线", Vertical, false),
    ] {
        if mode == Top {
            u.separator();
        }
        let (r, hit) = u.allocate_exact_size(vec2(170., 26.), Interaction::click());
        hit.on_hover_cursor(Cursor::PointingHand);
        if hit.hovered() {
            u.painter().rect_filled(r, 4, HOVER);
        }
        icon(u.painter(), r.left_center() + vec2(17., 0.), mode, thick);
        label(
            u.painter(),
            r.left_center() + vec2(36., 0.),
            Align2::LEFT_CENTER,
            title,
            font(13.5),
            INK,
        );
        if hit.clicked() {
            let mut stroke = *pen;
            if thick {
                stroke.style = Thick;
            }
            pick = Some(Choice(mode, stroke));
            u.close();
        }
    }
    u.separator();
    u.horizontal(|u| {
        u.spacing_mut().item_spacing.x = 2.;
        u.label(Caption::new("线型").size(12.).color(SUB));
        for (name, style) in [
            ("细实线", Thin),
            ("中实线", Medium),
            ("粗实线", Thick),
            ("虚线", Dashed),
            ("点线", Dotted),
            ("双线", Double),
        ] {
            let (r, hit) = u.allocate_exact_size(vec2(21., 23.), Interaction::click());
            hit.on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(name);
            if hit.clicked() {
                pen.style = style;
                u.ctx().request_repaint();
            }
            if style == pen.style || hit.hovered() {
                u.painter()
                    .rect_filled(r, 4, if style == pen.style { MINT } else { HOVER });
            }
            let mut sample = BorderLines::default();
            sample.add(
                [r.left() + 3., r.center().y, 15., 0.],
                Borders {
                    top: Some(Border {
                        style,
                        color: 0x20292c,
                    }),
                    ..Default::default()
                },
            );
            paint(u.painter(), &sample, r, 1.);
        }
    });
    u.horizontal(|u| {
        u.spacing_mut().item_spacing.x = 2.;
        u.label(Caption::new("颜色").size(12.).color(SUB));
        for (name, color) in [
            ("黑色", 0),
            ("灰色", 0x8b979f),
            ("绿色", 0x087a68),
            ("蓝色", 0x2866cb),
            ("红色", 0xce3937),
            ("白色", 0xffffff),
        ] {
            let (r, hit) = u.allocate_exact_size(vec2(21., 23.), Interaction::click());
            hit.on_hover_cursor(Cursor::PointingHand)
                .on_hover_text(name);
            if hit.clicked() {
                pen.color = color;
                u.ctx().request_repaint();
            }
            if pen.color == color || hit.hovered() {
                u.painter()
                    .rect_stroke(r, 4, Stroke::new(1.3, GREEN), StrokeKind::Inside);
            }
            frame(
                u.painter(),
                Rect::from_center_size(r.center(), Delta::splat(15.)),
                2,
                rgb(color),
                LINE,
            );
        }
    });
    pick
}
