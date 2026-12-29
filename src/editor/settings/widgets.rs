use super::*;

pub(super) fn band(r: Rect, y: f32, h: f32) -> Rect {
    Rect::from_min_size(r.min + vec2(0., y), vec2(r.width(), h))
}
pub(super) fn right(r: Rect, width: f32, height: f32) -> Rect {
    Rect::from_center_size(
        r.right_center() - vec2(width * 0.5, 0.),
        vec2(width, height),
    )
}
pub(super) fn target(ui: &Pane, rect: Rect, key: impl std::hash::Hash) -> Hit {
    ui.interact(rect, ui.id().with(key), Interaction::click())
        .on_hover_cursor(Cursor::PointingHand)
}
pub(super) fn title(ui: &Pane, r: Rect, title: &str, description: &str) {
    let p = ui.painter();
    let delta = if description.is_empty() { 0. } else { 10. };
    label(
        p,
        r.left_center() - vec2(0., delta),
        Align2::LEFT_CENTER,
        title,
        font(14.),
        INK,
    );
    if !description.is_empty() {
        label(
            p,
            r.left_center() + vec2(0., 12.),
            Align2::LEFT_CENTER,
            description,
            font(12.),
            SUB,
        );
    }
}
pub(super) fn rule(ui: &Pane, r: Rect, y: f32) {
    let pos = r.min + vec2(0., y);
    line(ui.painter(), pos, pos + vec2(r.width(), 0.), LINE);
}
pub(super) fn press(ui: &Pane, r: Rect, text: &str, primary: bool, enabled: bool) -> bool {
    let h = enabled.then(|| target(ui, r, ("button", text)));
    let over = h.as_ref().is_some_and(Hit::hovered);
    let (bg, fg, border) = if !enabled {
        (HOVER, LIGHT, CLEAR)
    } else if primary {
        (
            if over {
                pair(0x04634f, 0x8ae6cd)
            } else {
                GREEN
            },
            WHITE,
            CLEAR,
        )
    } else {
        (if over { HOVER } else { WHITE }, TEXT, LINE)
    };
    frame(ui.painter(), r, 6, bg, border);
    label(
        ui.painter(),
        r.center(),
        Align2::CENTER_CENTER,
        text,
        font(13.),
        fg,
    );
    h.is_some_and(|hit| hit.clicked())
}
pub(super) fn toggle(ui: &Pane, r: Rect, id: &str, description: &str, on: &mut bool) {
    let response = target(ui, r, ("toggle", id));
    if response.clicked() {
        *on = !*on;
    }
    let p = ui.painter();
    title(ui, r, id, description);
    let track = right(r, 36., 21.);
    let fill = if *on { GREEN } else { pair(0xc2cbce, 0x526168) };
    p.rect_filled(
        track,
        11,
        if response.hovered() {
            fill.mix(INK, 0.08)
        } else {
            fill
        },
    );
    let knob = if *on { pair(0xffffff, 0x14342e) } else { PAPER };
    p.circle_filled(
        track.center() + vec2(if *on { 7.5 } else { -7.5 }, 0.),
        8.,
        knob,
    );
}
pub(super) fn choices<T: Copy + PartialEq>(
    ui: &Pane,
    r: Rect,
    id: &str,
    options: &[(T, &str)],
    selected: &mut T,
) {
    let p = ui.painter();
    frame(p, r, 7, PALE, LINE);
    let inner = r.shrink(3.);
    let width = inner.width() / options.len() as f32;
    for (i, (value, caption)) in options.iter().enumerate() {
        let area = Rect::from_min_size(
            inner.min + vec2(width * i as f32, 0.),
            vec2(width, inner.height()),
        );
        let h = target(ui, area, (id, i));
        if h.clicked() {
            *selected = *value;
        }
        let active = *selected == *value;
        if active {
            p.rect_filled(area, 5, MINT)
        } else if h.hovered() {
            p.rect_filled(area, 5, HOVER)
        }
        label(
            p,
            area.center(),
            Align2::CENTER_CENTER,
            caption,
            if active { heavy(13.) } else { font(13.) },
            if active { GREEN } else { TEXT },
        );
    }
}
pub(super) fn choice_row<T: Copy + PartialEq>(
    ui: &Pane,
    r: Rect,
    caption: &str,
    options: &[(T, &str)],
    value: &mut T,
) {
    title(ui, r, caption, "");
    choices(ui, right(r, 275., 34.), caption, options, value);
}

fn sample(p: &Brush, r: Rect, night: bool) {
    let (page, bar, side, tint, copy) = if night {
        (
            rgb(0x242b2e),
            rgb(0x374044),
            rgb(0x1f2528),
            rgb(0x68d7bc),
            rgb(0x647276),
        )
    } else {
        (
            PAPER,
            rgb(0xe8eeee),
            rgb(0xf5f7f8),
            rgb(0x128574),
            rgb(0xc4d0d1),
        )
    };
    p.rect_filled(r, 5, page);
    let header = band(r, 0., 14.);
    p.rect_filled(header, 5, bar);
    p.rect_filled(band(r, 8., 6.), 0, bar);
    for i in 0..3 {
        p.circle_filled(
            header.left_center() + vec2(8. + i as f32 * 5.5, 0.),
            1.6,
            copy,
        );
    }
    p.rect_filled(
        Rect::from_min_size(
            r.min + vec2(0., 14.),
            vec2(r.width() * 0.24, r.height() - 14.),
        ),
        0,
        side,
    );
    for i in 0..3 {
        p.rect_filled(
            Rect::from_min_size(
                r.min + vec2(7., 24. + i as f32 * 10.),
                vec2(r.width() * 0.13, 3.),
            ),
            2,
            if i == 0 { tint } else { copy },
        );
    }
    let pos = r.min + vec2(r.width() * 0.32, 23.);
    for (i, w) in [0.33, 0.57, 0.49, 0.41].into_iter().enumerate() {
        p.rect_filled(
            Rect::from_min_size(
                pos + vec2(0., if i == 0 { 0. } else { 4. + i as f32 * 8. }),
                vec2(r.width() * w, if i == 0 { 5. } else { 3. }),
            ),
            2,
            if i == 0 { tint } else { copy },
        );
    }
}
pub(super) fn themes(ui: &Pane, r: Rect, mode: &mut Appearance) {
    let p = ui.painter();
    let width = (r.width() - 28.) / 3.;
    for (i, (id, caption)) in [
        (Appearance::System, "跟随系统"),
        (Appearance::Light, "浅色"),
        (Appearance::Dark, "深色"),
    ]
    .into_iter()
    .enumerate()
    {
        let cell = Rect::from_min_size(
            r.min + vec2(i as f32 * (width + 14.), 0.),
            vec2(width, r.height()),
        );
        let h = target(ui, cell, ("appearance", i));
        if h.clicked() {
            *mode = id;
        }
        let chosen = *mode == id;
        let preview = band(cell, 0., r.height() - 30.);
        let inner = preview.shrink(4.);
        frame(
            p,
            preview,
            8,
            if chosen { MINT } else { PALE },
            if chosen { GREEN } else { LINE },
        );
        if h.hovered() || chosen {
            p.rect_stroke(
                preview,
                8.,
                Stroke::new(
                    if chosen { 2. } else { 1. },
                    if chosen { GREEN } else { LIGHT },
                ),
                StrokeKind::Inside,
            );
        }
        if id == Appearance::System {
            let split = inner.center().x.round();
            sample(
                &p.with_clip_rect(Rect::from_min_max(inner.min, pos2(split, inner.bottom()))),
                inner,
                false,
            );
            sample(
                &p.with_clip_rect(Rect::from_min_max(pos2(split, inner.top()), inner.max)),
                inner,
                true,
            );
        } else {
            sample(p, inner, id == Appearance::Dark);
        }
        let center = cell.center_bottom() - vec2(0., 13.);
        label(
            p,
            center,
            Align2::CENTER_CENTER,
            caption,
            if chosen { heavy(13.) } else { font(13.) },
            if chosen { GREEN } else { TEXT },
        );
        if chosen {
            let mark = preview.right_bottom() - vec2(14., 14.);
            p.circle_filled(mark, 9., GREEN);
            on_center(p, Icon::Check, mark, 13., WHITE);
        }
    }
}
