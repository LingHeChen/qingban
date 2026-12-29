//! Keep complete controls within the space left by the shell and comparison
//! button. Compact layouts retain every action in 文字, 段落 or 更多.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub font: bool,
    pub emphasis: bool,
    pub alignment: bool,
    pub brush: bool,
    pub mail: bool,
    pub extras: bool,
}

impl Layout {
    pub fn for_width(width: f32) -> Self {
        // Widths include the 1 px gap between consecutive controls. All
        // toolbar fields have bounded widths, even for long typeface names.
        let mut rest = width - (31. + 49. + 9. + 57. + 49. + 9. + 4. * 49. + 31.);
        let mut reserve = |space: f32| {
            if rest < space {
                return false;
            }
            rest -= space;
            true
        };
        let font = reserve(93.);
        let alignment = reserve(9. + 4. * 31.);
        let emphasis = alignment && reserve(61. + 3. * 31. + 34. - 49.);
        let brush = emphasis && reserve(61.);
        let mail = brush && reserve(72.);
        let extras = mail && reserve(9. + 2. * 31. - 31.);
        Self {
            font,
            emphasis,
            alignment,
            brush,
            mail,
            extras,
        }
    }
}

pub(super) fn divider(u: &mut Pane) {
    let (r, _) = u.allocate_exact_size(vec2(8., 18.), Interaction::hover());
    line(u.painter(), r.center_top(), r.center_bottom(), LINE);
}

pub(super) fn menu(ui: &mut Pane, name: &str, width: f32, content: impl FnOnce(&mut Pane)) {
    trigger(ui, name, name, 48., width, false, content);
}

pub(super) fn trigger(
    ui: &mut Pane,
    key: &str,
    caption: &str,
    button_width: f32,
    menu_width: f32,
    request: bool,
    content: impl FnOnce(&mut Pane),
) {
    let (r, _) = ui.allocate_exact_size(vec2(button_width, 30.), Interaction::hover());
    let response = hit(ui, r, ("word-menu", key));
    let open = response.context_menu_opened() || response.clicked() || request;
    let p = ui.painter();
    if open || response.hovered() {
        p.rect_filled(r, 6, if open { MINT } else { HOVER });
    }
    let ink = if !ui.is_enabled() {
        LIGHT
    } else if open {
        GREEN
    } else {
        INK
    };
    if caption.is_empty() {
        on_center(p, Icon::More, r.center(), 19., ink);
        response.on_hover_text(key);
    } else {
        let mut text = truncate(caption, 9);
        let face = font(13.);
        let max = button_width - 20.;
        // Some font names are wide even when truncated by character count.
        let mut n = text.chars().count();
        while n > 1 && p.layout_no_wrap(text.clone(), face, ink).size().x > max {
            n -= 1;
            text = truncate(caption, n);
        }
        if text != caption {
            response.on_hover_text(caption);
        }
        label(
            p,
            r.center() - vec2(6., 0.),
            Align2::CENTER_CENTER,
            text,
            face,
            ink,
        );
        on_center(
            p,
            Icon::Down,
            r.right_center() - vec2(9., 0.),
            11.,
            if open { GREEN } else { SUB },
        );
    }
    response.dropdown_menu_sized(menu_width, request, |u| {
        Frame::new().inner_margin(7).show(u, |u| {
            u.style_mut().override_font_id = Some(font(13.));
            let s = u.spacing_mut();
            s.item_spacing = vec2(6., 4.);
            s.interact_size.y = 30.;
            s.button_padding = vec2(8., 4.);
            content(u);
        });
    });
}

pub(super) fn option_width(u: &Pane, count: usize) -> f32 {
    let gap = u.spacing().item_spacing.x;
    ((u.available_width() + gap) / count as f32 - gap).max(0.)
}

pub(super) fn option(u: &mut Pane, width: f32, selected: bool, label: &str) -> bool {
    u.add_sized(
        [width, u.spacing().interact_size.y],
        Button::selectable(selected, label).frame(false),
    )
    .clicked()
}

// Match the field columns in the paragraph and page menus.
pub(super) fn setting(u: &mut Pane, name: &str, draw: impl FnOnce(&mut Pane)) {
    u.horizontal(|u| {
        let title = u.label(Caption::new(name).color(TEXT));
        u.add_space((54. - title.rect.width()).max(0.));
        draw(u);
    });
}
