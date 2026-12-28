//! Hit testing for embedded pictures happens after the containing text field.
//! Delay document mutation until all visible rows have finished painting.
use super::*;
use qingban::office::word::PictureEdit;

#[derive(Clone, Copy)]
struct Target {
    paragraph: usize,
    drawing: usize,
    photo_id: u64,
}

enum Change {
    Replace(bool),
    Scale(f32),
}
pub(super) struct Action(Target, Change);

impl Action {
    pub(super) fn apply(self, d: &mut Word, v: &mut View) {
        let Self(target, change) = self;
        match change {
            Change::Scale(scale) => target.update(d, v, PictureEdit::Scale(scale)),
            Change::Replace(keep_frame) => {
                v.pick(panel::IMAGES, move |data, v, paths| {
                    let Body::Word(d) = data else { return };
                    let [path] = paths.as_slice() else {
                        v.message("请只选择一张替换图片");
                        return;
                    };
                    match Picture::from_path(path) {
                        Ok(picture) => target.update(
                            d,
                            v,
                            PictureEdit::Replace {
                                picture,
                                keep_frame,
                            },
                        ),
                        Err(e) => v.message(e.to_string()),
                    }
                });
            }
        }
    }
}

impl Target {
    fn update(self, d: &mut Word, v: &mut View, edit: PictureEdit) {
        if d.lines
            .get(self.paragraph)
            .and_then(|p| p.inline_picture(self.drawing))
            .is_none_or(|p| p.cache_id() != self.photo_id)
        {
            v.message("图片位置已变化，请重新选择");
            return;
        }
        match d.edit_picture(self.paragraph, self.drawing, edit) {
            Ok(true) => {
                v.goto(self.paragraph);
                v.jump = false;
                v.paper = None;
                v.revision += 1;
                v.edit();
            }
            Ok(false) => (),
            Err(e) => v.message(e.to_string()),
        }
    }
}

pub(super) fn interact(
    ui: &mut Pane,
    rect: Rect,
    picture: &Picture,
    paragraph: usize,
    drawing: usize,
) -> Option<Action> {
    if !ui.is_rect_visible(rect) || !rect.is_positive() {
        return None;
    }
    let photo_id = picture.cache_id();
    let hit = ui
        .interact(
            rect,
            ui.id().with(("word-photo", paragraph, drawing, photo_id)),
            Interaction::click(),
        )
        .on_hover_text("双击换图，右键可调整图片大小");
    if hit.hovered() || hit.context_menu_opened() {
        ui.painter()
            .rect_stroke(rect, 0, Stroke::new(1., GREEN), StrokeKind::Inside);
    }
    let mut change = hit.double_clicked().then_some(Change::Replace(false));
    menus::show(&hit, |u| {
        if menus::item(u, "更换图片（等比适应）", "", true) {
            change = Some(Change::Replace(false));
        }
        if menus::item(u, "更换图片（保留原尺寸）", "", true) {
            change = Some(Change::Replace(true));
        }
        u.separator();
        let [w, h] = [picture.width, picture.height].map(|n| n / qingban::printing::POINTS_PER_MM);
        u.label(
            Caption::new(format!("当前尺寸  {w:.1} × {h:.1} mm"))
                .size(12.)
                .color(SUB),
        );
        for (label, scale) in [
            ("等比放大 25%", 1.25),
            ("等比缩小 25%", 0.75),
            ("缩至一半", 0.5),
        ] {
            let valid = [picture.width, picture.height]
                .iter()
                .all(|&n| (1.0..=4096.).contains(&(n * scale)));
            if menus::item(u, label, "", valid) {
                change = Some(Change::Scale(scale));
            }
        }
    });
    change.map(|c| {
        Action(
            Target {
                paragraph,
                drawing,
                photo_id,
            },
            c,
        )
    })
}
