use super::super::form::{note, rule, segments};
use super::*;
use qingban::office::slides::{PictureFit, SlideBackground};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Solid,
    Image,
    Layout,
}

pub(super) struct Panel {
    mode: Mode,
    color: u32,
    image: Option<Picture>,
    fit: PictureFit,
}

pub(super) fn open(v: &mut View, d: &Deck) {
    let page = &d.slides[v.index];
    let image = page.backdrop().and_then(|s| s.image.clone());
    let fit = if image.is_some() && page.backdrop().is_some_and(|s| s.design.crop == [0.; 4]) {
        PictureFit::Reset
    } else {
        PictureFit::Fill
    };
    start(v, page.background, image, fit);
}

pub(super) fn from_picture(v: &mut View, picture: Picture) {
    start(v, 0xffffff, Some(picture), PictureFit::Fill);
}

fn start(v: &mut View, color: u32, image: Option<Picture>, fit: PictureFit) {
    // Clearing an object selection also clears the thumbnail multiselection.
    if v.selection.is_some() {
        objects::select(v, None);
    }
    v.graphic.close();
    v.inspector.reset_preview();
    v.inspector.open();
    v.inspector.background = Some(Panel {
        mode: if image.is_some() {
            Mode::Image
        } else {
            Mode::Solid
        },
        color,
        image,
        fit,
    });
}

fn pick(v: &mut View) {
    v.pick(panel::IMAGES, |_, v, paths| {
        let [path] = paths.as_slice() else {
            if !paths.is_empty() {
                v.message("请选择一张背景图片");
            }
            return;
        };
        if let Some(p) = v.inspector.background.as_mut() {
            match Picture::from_path(path) {
                Ok(pic) => p.image = Some(pic),
                Err(e) => v.message(e.to_string()),
            }
        }
    });
}

impl Panel {
    fn preview(&self, u: &mut Pane, d: &Deck, v: &mut View) {
        let size = vec2(d.width, d.height)
            * ((u.available_width() - 4.) / d.width)
                .min(128. / d.height)
                .max(0.001);
        let (r, _) =
            u.allocate_exact_size(vec2(u.available_width(), size.y + 6.), Interaction::hover());
        let rect = Rect::from_center_size(r.center(), size);
        let preview = sub(u, rect, "background-preview");
        let painter = preview.painter();
        painter.rect_filled(
            rect,
            0,
            if self.mode == Mode::Image {
                PAPER
            } else {
                rgb(self.color)
            },
        );
        if self.mode == Mode::Image
            && let Some(pic) = &self.image
        {
            let area = if self.fit == PictureFit::Fill {
                let scale = (rect.width() / pic.width).max(rect.height() / pic.height);
                Rect::from_center_size(rect.center(), vec2(pic.width, pic.height) * scale)
            } else {
                rect
            };
            edit::image(&preview, v, pic, area);
        }
        u.painter()
            .rect_stroke(rect, 0, Stroke::new(1., LINE), StrokeKind::Outside);
    }

    pub(super) fn show(mut self, ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            v.inspector.toggle();
            return;
        }
        let mut area = sub(ui, r, "background");
        let mut apply = None;
        Scroller::vertical().show(&mut area, |u| {
            u.set_width((r.width() - 8.).max(50.));
            segments(
                u,
                &mut self.mode,
                &[
                    (Mode::Solid, "纯色"),
                    (Mode::Image, "图片"),
                    (Mode::Layout, "恢复版式"),
                ],
            );
            rule(u);
            match self.mode {
                Mode::Solid => {
                    if let Some(c) = edit::palette(u, Some(self.color)) {
                        self.color = c;
                    }
                    self.preview(u, d, v);
                }
                Mode::Image => {
                    if action(
                        u,
                        Some(Icon::Image),
                        if self.image.is_some() {
                            "更换背景图片"
                        } else {
                            "选择背景图片"
                        },
                        false,
                    ) {
                        pick(v);
                    }
                    if self.image.is_some() {
                        u.push_id("picture-fit", |u| {
                            segments(
                                u,
                                &mut self.fit,
                                &[
                                    (PictureFit::Fill, "等比填充"),
                                    (PictureFit::Reset, "拉伸铺满"),
                                ],
                            );
                        });
                        self.preview(u, d, v);
                        note(u, "使用原图铺满页面，保留前景对象。");
                    } else {
                        note(u, "支持 PNG 和 JPEG 图片。");
                    }
                }
                Mode::Layout => note(u, "删除本页设置的背景，重新跟随各页的版式和母版。"),
            }
            rule(u);
            let count = pages::count(v);
            if count > 1 {
                note(u, format!("已选 {count} 页"));
            }
            u.add_enabled_ui(self.mode != Mode::Image || self.image.is_some(), |u| {
                u.horizontal(|u| {
                    if action(
                        u,
                        None,
                        if count > 1 {
                            "应用到所选页"
                        } else {
                            "应用到本页"
                        },
                        true,
                    ) {
                        apply = Some(false);
                    }
                    if action(u, None, "全部应用", false) {
                        apply = Some(true);
                    }
                });
            });
            note(u, "全部应用包括隐藏页，不修改母版。");
        });
        if let Some(all) = apply {
            let targets = if all {
                (0..d.slides.len()).collect::<Vec<_>>()
            } else {
                pages::indices(v).into_iter().collect()
            };
            let value = match self.mode {
                Mode::Solid => SlideBackground::Solid(self.color),
                Mode::Layout => SlideBackground::Layout,
                Mode::Image => {
                    let Some(pic) = self.image.clone() else {
                        v.inspector.background = Some(self);
                        return;
                    };
                    SlideBackground::Image(pic, self.fit)
                }
            };
            match d.set_background(&targets, value) {
                Ok(()) => {
                    v.inspector.toggle();
                    v.edit();
                    return v.message(format!("已更新 {} 页背景 · 可撤销", targets.len()));
                }
                Err(e) => v.message(format!("背景未更改 · {e}")),
            }
        }
        v.inspector.background = Some(self);
    }
}
