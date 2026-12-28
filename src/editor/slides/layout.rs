use super::super::form::{note, segments};
use super::*;
use qingban::office::slides::SlideLayout;

pub(super) struct Choices {
    options: Vec<SlideLayout>,
    insert: bool,
}

pub(super) fn open(v: &mut View, d: &Deck) {
    match d.page_layouts(v.index) {
        Err(e) => v.message(format!("没有可用版式 · {e}")),
        Ok(options) => {
            objects::select(v, None);
            v.graphic.close();
            v.inspector.reset_preview();
            v.inspector.open();
            let insert = !d.slides[v.index]
                .shapes
                .iter()
                .any(|s| s.design.placeholder.is_some());
            v.inspector.layouts = Some(Choices { options, insert });
        }
    }
}

pub(super) fn prompt(ui: &Pane, r: Rect, kind: &str) {
    let title = match kind {
        "title" | "ctrTitle" => "双击添加标题",
        "subTitle" => "双击添加副标题",
        "obj" | "body" => "双击添加内容",
        _ => return,
    };
    ui.painter()
        .rect_stroke(r, 1, Stroke::new(1., LINE), StrokeKind::Inside);
    if r.width() >= 106. && r.height() >= 24. {
        label(
            ui.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            title,
            font(14.),
            SUB,
        );
    }
}

fn example(ui: &Pane, cell: Rect, kind: &str, selected: bool) {
    let r = Rect::from_min_size(cell.left_center() + vec2(8., -16.), vec2(56., 32.));
    let c = if selected { GREEN } else { SUB };
    frame(ui.painter(), r, 2, WHITE, c);
    let block = |x: f32, y: f32, w: f32, h: f32, tone: f32| {
        ui.painter().rect_filled(
            Rect::from_min_size(r.min + vec2(x, y), vec2(w, h)),
            1,
            c.fade(tone),
        );
    };
    match kind {
        "blank" => {}
        "title" | "secHead" => {
            let x = if kind == "title" { 10. } else { 5. };
            block(x, 10., 36., 4., 0.85);
            block(x + if x == 10. { 6. } else { 0. }, 18., 24., 3., 0.4);
        }
        _ => {
            block(5., 5., 46., 4., 0.8);
            match kind {
                "titleOnly" => {}
                "twoObj" | "twoTx" | "twoTxTwoObj" => {
                    let compare = kind == "twoTxTwoObj";
                    for x in [5., 29.] {
                        if compare {
                            block(x, 12., 22., 3., 0.55);
                        }
                        let y = if compare { 17. } else { 12. };
                        block(x, y, 22., 27. - y, 0.25);
                    }
                }
                "objTx" => {
                    block(5., 12., 15., 15., 0.25);
                    block(22., 12., 29., 15., 0.25);
                }
                _ => block(5., 12., 46., 15., 0.25),
            }
        }
    }
}

impl Choices {
    pub(super) fn show(mut self, ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            v.inspector.toggle();
            return;
        }
        let mut panel = sub(ui, r, "slide-layouts");
        let mut choice = None;
        Scroller::vertical().show(&mut panel, |u| {
            u.set_width(r.width() - 7.);
            segments(
                u,
                &mut self.insert,
                &[(true, "新建一页"), (false, "应用到本页")],
            );
            u.add_space(6.);
            if self.insert {
                note(u, "在当前页后插入，沿用这份文件的母版。");
            } else {
                note(u, "重排文字占位符。手动插入的对象保留原位置。");
            }
            u.add_space(6.);
            for (index, layout) in self.options.iter().enumerate() {
                let selected = layout.active(&d.slides[v.index]);
                let (cell, hit) =
                    u.allocate_exact_size(vec2(r.width() - 9., 49.), Interaction::click());
                if !u.is_rect_visible(cell) {
                    continue;
                }
                if selected || hit.hovered() {
                    u.painter()
                        .rect_filled(cell, 5, if selected { PALE } else { HOVER });
                }
                example(u, cell, &layout.kind, selected);
                label(
                    u.painter(),
                    cell.left_center() + vec2(77., 0.),
                    Align2::LEFT_CENTER,
                    truncate(&layout.name, 10),
                    font(13.5),
                    if selected { GREEN } else { TEXT },
                );
                if selected {
                    on_center(
                        u.painter(),
                        Icon::Check,
                        cell.right_center() - vec2(15., 0.),
                        16.,
                        GREEN,
                    );
                }
                if hit
                    .on_hover_cursor(Cursor::PointingHand)
                    .on_hover_text(&layout.name)
                    .clicked()
                {
                    choice = Some(index);
                }
            }
        });
        if let Some(i) = choice {
            let page = v.index + usize::from(self.insert);
            match d.with_layout(v.index, &self.options[i], self.insert) {
                Ok(new) => {
                    *d = new;
                    v.inspector.toggle();
                    pages::select_inserted(v, page, 1);
                    return;
                }
                Err(e) => v.message(format!("无法更换版式 · {e:#}")),
            }
        }
        v.inspector.layouts = Some(self);
    }
}
