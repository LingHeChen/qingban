//! The crop viewport shows the unrotated source. Changes are reflected in the
//! main slide immediately, with rotation, clipping and flips applied there.
use super::super::form::{field, note, rule};
use super::*;
use qingban::office::slides::PictureFit;

pub(super) fn replace(v: &mut View) {
    v.pick(panel::IMAGES, |data, v, paths| {
        let Body::Slides(d) = data else { return };
        let Some(obj) = v
            .selection
            .and_then(|i| d.slides.get_mut(v.index)?.shapes.get_mut(i))
            .filter(|s| s.can_replace_picture() && !v.objects.multiple())
        else {
            return v.message("请先选中一张可替换的图片");
        };
        let [path] = paths.as_slice() else {
            if !paths.is_empty() {
                v.message("替换时请只选择一张图片");
            }
            return;
        };
        match Picture::from_path(path).and_then(|p| obj.replace_picture(p)) {
            Ok(()) => v.edit(),
            Err(e) => v.message(e.to_string()),
        }
    });
}

fn zoomed(pic: &Picture, frame: Rect, old: [f32; 4], zoom: f32) -> [f32; 4] {
    let image = vec2(pic.width, pic.height);
    let ratio = frame.size() / image;
    let scale = ratio.x.max(ratio.y) * (zoom / 100.).clamp(1., 5.);
    let span = (frame.size() / (image * scale)).min(Delta::splat(1.));
    let axis = |a: f32, b: f32, len: f32| {
        let gap = (1. - len).max(0.);
        let start = ((gap + a - b) / 2.).clamp(0., gap);
        (start, gap - start)
    };
    let (l, r) = axis(old[0], old[2], span.x);
    let (t, b) = axis(old[1], old[3], span.y);
    [l, t, r, b]
}

fn moved(old: [f32; 4], d: Delta) -> [f32; 4] {
    let axis = |a: f32, b: f32, shift: f32| {
        let gap = a + b;
        if gap <= 0. {
            return (a, b);
        }
        let start = (a - shift * (1. - gap)).clamp(0., gap);
        (start, gap - start)
    };
    let (l, r) = axis(old[0], old[2], d.x);
    let (t, b) = axis(old[1], old[3], d.y);
    [l, t, r, b]
}

pub(super) fn controls(ui: &mut Pane, obj: &mut Object, v: &mut View, index: usize) {
    let Some(pic) = obj.image.as_ref() else {
        return;
    };
    let crop = obj.design.crop;
    let scale = (ui.available_width().max(1.) / obj.w).min(127. / obj.h);
    let (row, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), (obj.h * scale).max(30.)),
        Interaction::hover(),
    );
    let rect = Rect::from_center_size(row.center(), vec2(obj.w, obj.h) * scale);
    let hit = ui.interact(
        rect,
        ui.id().with(("crop-picture", index)),
        Interaction::click_and_drag(),
    );
    let preview = sub(ui, rect, "crop-preview");
    preview.painter().rect_filled(rect, 0, PALE);
    edit::image(&preview, v, pic, paint::cropped(rect, crop));
    ui.painter()
        .rect_stroke(rect, 0, Stroke::new(1., GREEN), StrokeKind::Outside);
    let mut pending = None;
    if let Some(area) = hit.drag_rect()
        && let Some(pos) = hit.interact_pointer_pos()
    {
        let (old, key) = *v
            .objects
            .crop_origin
            .get_or_insert_with(|| (crop, 84000000 + ui.ctx().frame_id()));
        let d = (pos - area.center()) * 2. / rect.size();
        pending = Some((moved(old, d), key));
        if hit.drag_stopped() {
            v.objects.crop_origin = None;
        }
        ui.ctx().set_cursor_icon(Cursor::Grabbing);
    } else {
        v.objects.crop_origin = None;
        hit.on_hover_cursor(Cursor::Grab);
    }
    let mut fit = None;
    ui.horizontal(|u| {
        for (label, mode, tip) in [
            ("填充", PictureFit::Fill, "按比例填满图框，裁掉多余部分"),
            ("适应", PictureFit::Contain, "按比例显示完整图片"),
            ("重置裁剪", PictureFit::Reset, "去掉裁剪，保留图框尺寸"),
        ] {
            if u.button(label).on_hover_text(tip).clicked() {
                fit = Some(mode);
            }
        }
    });
    let extent = (1. - crop[0] - crop[2]).max(1. - crop[1] - crop[3]);
    let initial = (100. / extent.max(0.001)).clamp(100., 500.);
    let mut zoom = ui
        .gesture_zoom(rect, initial / 100., 1., 5.)
        .map(|v| v * 100.)
        .unwrap_or(initial);
    field(ui, "取景", |u| {
        if tool(u, Icon::Minus, "缩小取景") {
            zoom = (zoom - 10.).max(100.);
        }
        u.add_sized(
            [86., 28.],
            DragValue::new(&mut zoom)
                .suffix("%")
                .speed(0.6)
                .max_decimals(0)
                .range(100.0..=500.),
        );
        if tool(u, Icon::Plus, "放大取景") {
            zoom = (zoom + 10.).min(500.);
        }
    });
    if zoom != initial {
        pending = Some((zoomed(pic, rect, crop, zoom), 85000000 + index as u64));
    }
    if let Some(mode) = fit {
        match obj.fit_picture(mode) {
            Ok(true) => v.edit(),
            Ok(false) => {}
            Err(e) => v.message(e.to_string()),
        }
    } else if let Some((next, key)) = pending {
        match obj.crop_picture(next) {
            Ok(true) => v.typing(key),
            Ok(false) => {}
            Err(e) => v.message(e.to_string()),
        }
    }
    note(ui, "拖动上方预览调整取景，双指捏合缩放。");
    rule(ui);
}
