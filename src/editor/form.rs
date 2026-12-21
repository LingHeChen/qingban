//! Shared inspector and print form controls.
use super::*;

pub(super) fn rule(ui: &mut Pane) {
    ui.add_space(4.);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Interaction::hover());
    line(ui.painter(), r.left_center(), r.right_center(), LINE);
    ui.add_space(4.);
}
pub(super) fn note(ui: &mut Pane, msg: impl Into<String>) {
    ui.add(crate::controls::Label::new(Caption::new(msg).size(12.).color(SUB)).wrap());
}
pub(super) fn field(ui: &mut Pane, name: &str, add: impl FnOnce(&mut Pane)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let (r, _) = ui.allocate_exact_size(vec2(51., 30.), Interaction::hover());
        label(
            ui.painter(),
            r.left_center(),
            Align2::LEFT_CENTER,
            name,
            font(13.),
            TEXT,
        );
        ui.push_id(name, add);
    });
}
pub(super) fn choose<T: Copy + PartialEq>(ui: &mut Pane, value: &mut T, items: &[(T, &str)]) {
    let text = items
        .iter()
        .find(|(v, _)| v == value)
        .map_or("", |(_, s)| *s);
    let width = ui.available_width();
    Choice::from_id_salt("select")
        .width(width)
        .height(275.)
        .selected_text(Caption::new(text).size(13.5))
        .show_ui(ui, |ui| {
            ui.set_min_width((width - 16.).max(80.));
            for &(v, name) in items {
                ui.selectable_value(value, v, Caption::new(name).size(13.5));
            }
        });
}
pub(super) fn segments<T: Copy + PartialEq>(ui: &mut Pane, value: &mut T, items: &[(T, &str)]) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.), Interaction::hover());
    let width = r.width() / items.len() as f32;
    frame(ui.painter(), r, 5, PALE, LINE);
    for (n, &(v, name)) in items.iter().enumerate() {
        let cell = Rect::from_min_size(r.min + vec2(width * n as f32, 0.), vec2(width, r.height()));
        let resp = hit(ui, cell, n);
        if resp.clicked() {
            *value = v
        }
        let selected = *value == v;
        if selected {
            frame(ui.painter(), cell, 5, MINT, rgb(0xc0e5d9))
        } else if resp.hovered() {
            ui.painter().rect_filled(cell.shrink(1.), 4, HOVER);
        }
        label(
            ui.painter(),
            cell.center(),
            Align2::CENTER_CENTER,
            name,
            if selected { heavy(13.) } else { font(13.) },
            if selected { GREEN } else { TEXT },
        );
    }
}
