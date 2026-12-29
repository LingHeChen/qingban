//! Keep the application's outer actions pinned. Only the editor-specific
//! tools move. Arrows and the trackpad share the same scroll offset.
use super::*;

const EDGE: f32 = 25.;

#[derive(Default, Clone, Copy)]
struct Strip {
    width: f32,
    offset: f32,
}

fn arrow(ui: &mut Pane, rect: Rect, right: bool, enabled: bool) -> bool {
    let hit = ui.interact(
        rect,
        ui.id().with(("tools-step", right)),
        if enabled {
            Interaction::click()
        } else {
            Interaction::hover()
        },
    );
    let hover = enabled && hit.hovered();
    if hover {
        ui.painter()
            .rect_filled(rect.shrink2(vec2(1., 7.)), 5, HOVER);
        ui.ctx().set_cursor_icon(Cursor::PointingHand);
    }
    let ink = if !enabled {
        rgb(0xcad3d5)
    } else if hover {
        GREEN
    } else {
        SUB
    };
    on_center(
        ui.painter(),
        if right { Icon::Right } else { Icon::Left },
        rect.center(),
        17.,
        ink,
    );
    enabled
        && hit
            .on_hover_text(if right {
                "显示右侧工具，支持双指横滑"
            } else {
                "显示左侧工具，支持双指横滑"
            })
            .clicked()
}

pub(super) fn tools(ui: &mut Pane, rect: Rect, draw: impl FnOnce(&mut Pane)) {
    let id = ui.id().with("format-tools");
    let prev = ui
        .ctx()
        .data(|d| d.get_temp::<Strip>(id))
        .unwrap_or_default();
    let overflow = |width: f32| width > rect.width() + 0.5 && rect.width() > EDGE * 4.;
    let arrows = overflow(prev.width);
    let mut scroll = Scroller::horizontal().id_salt("tools").hide_bars();
    let mut viewport = rect;
    if arrows {
        viewport = rect.shrink2(vec2(EDGE, 0.));
        let step = (viewport.width() - 68.).max(64.);
        let limit = (prev.width - viewport.width()).max(0.);
        let left = Rect::from_min_max(rect.min, viewport.left_bottom());
        let right = Rect::from_min_max(viewport.right_top(), rect.max);
        let back = arrow(ui, left, false, prev.offset > 0.5);
        let forward = arrow(ui, right, true, prev.offset < limit - 0.5);
        if back || forward {
            let x = (prev.offset + if back { -step } else { step }).clamp(0., limit);
            scroll = scroll.scroll_offset(vec2(x, 0.));
        }
    } else if prev.offset > 0. {
        scroll = scroll.scroll_offset(Delta::ZERO);
    }
    let mut panel = sub(ui, viewport, "format-tools");
    let result = scroll.show(&mut panel, |p| {
        // Measure with the same logical width with and without arrows. This
        // keeps responsive groups from disappearing as the arrows appear.
        if arrows {
            p.set_width(rect.width());
        }
        p.spacing_mut().item_spacing.x = 2.;
        p.horizontal_centered(|u| {
            u.set_height(rect.height());
            draw(u);
            u.min_rect().width()
        })
        .inner
    });
    let now = Strip {
        width: result.inner,
        offset: result.state.offset.x,
    };
    if arrows != overflow(now.width) || arrows && prev.offset != now.offset {
        ui.ctx().request_repaint();
    }
    ui.ctx().data_mut(|data| data.insert_temp(id, now));
}
