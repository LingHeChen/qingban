//! Familiar filmstrip interaction on the source file; the destination remains
//! editable and no page is appended until the user confirms the selection.
use super::*;
use qingban::office::slides::ReuseSource;
use std::collections::BTreeSet;

pub(super) struct Chooser {
    source: ReuseSource,
    name: String,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
}
impl Inspector {
    pub(in crate::editor) fn reuse_source(&mut self, source: ReuseSource, name: String) {
        self.reset_preview();
        self.open();
        self.reuse = Some(Box::new(Chooser {
            source,
            name,
            selected: BTreeSet::new(),
            anchor: None,
        }));
    }
}
pub(super) fn pick(v: &mut View) {
    v.pick("pptx", |body, v, paths| {
        let Body::Slides(d) = body else { return };
        let [path] = paths.as_slice() else {
            if !paths.is_empty() {
                v.message("请一次选择一份演示文稿");
            }
            return;
        };
        let load = || -> anyhow::Result<ReuseSource> {
            anyhow::ensure!(
                path.metadata()?.len() <= 256 * 1024 * 1024,
                "来源文件过大，请先拆分"
            );
            let src = ReuseSource::read(std::fs::read(path)?)?;
            let page = src.preview();
            anyhow::ensure!(
                (page.width - d.width).abs() < 0.01 && (page.height - d.height).abs() < 0.01,
                "两份演示文稿页面尺寸不同，请选择相同尺寸的演示文稿"
            );
            Ok(src)
        };
        match load() {
            Err(e) => v.message(format!("无法复用 · {e:#}")),
            Ok(src) => {
                objects::select(v, None);
                v.graphic.close();
                v.inspector.reuse_source(
                    src,
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    });
}

impl Chooser {
    pub(super) fn show(mut self: Box<Self>, ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            v.inspector.toggle();
            return;
        }
        let donor = self.source.preview();
        let count = donor.slides.len();
        let mut header = sub(
            ui,
            Rect::from_min_size(r.min, vec2(r.width(), 71.)),
            "reuse-header",
        );
        header
            .label(Caption::new(truncate(&self.name, 24)).size(13.).color(SUB))
            .on_hover_text(&self.name);
        header.horizontal(|u| {
            if u.button("全选").clicked() {
                self.selected = (0..count).collect();
            }
            if u.button("清空").clicked() {
                self.selected.clear();
                self.anchor = None;
            }
            if u.button("更换文件").clicked() {
                pick(v);
            }
        });
        let mut content = sub(
            ui,
            Rect::from_min_max(r.min + vec2(0., 73.), r.max - vec2(0., 51.)),
            "reuse-pages",
        );
        let w = (content.available_width() - 46.).max(20.);
        let h = w * donor.height / donor.width;
        Scroller::vertical()
            .id_salt(("reuse-strip", &self.name))
            .show_rows(&mut content, h + 16., count, |u, ids| {
                for i in ids {
                    let s = &donor.slides[i];
                    let (row, hit) =
                        u.allocate_exact_size(vec2(w + 36., h + 16.), Interaction::click());
                    if !u.is_rect_visible(row) {
                        continue;
                    }
                    if hit.on_hover_cursor(Cursor::PointingHand).clicked() {
                        if u.input(|i| i.modifiers.shift)
                            && let Some(a) = self.anchor
                        {
                            self.selected.extend(a.min(i)..=a.max(i));
                        } else {
                            if !self.selected.insert(i) {
                                self.selected.remove(&i);
                            }
                            self.anchor = Some(i);
                        }
                    }
                    let chosen = self.selected.contains(&i);
                    let page = Rect::from_min_size(row.min + vec2(30., 8.), vec2(w, h));
                    let tint = if chosen { GREEN } else { SUB };
                    label(
                        u.painter(),
                        row.min + vec2(0., 10.),
                        Align2::LEFT_TOP,
                        i + 1,
                        font(12.),
                        tint,
                    );
                    if chosen {
                        on_center(
                            u.painter(),
                            Icon::Check,
                            row.min + vec2(10., 39.),
                            15.,
                            GREEN,
                        );
                    }
                    draw(u, page, donor.width, s, v, false);
                    u.painter().rect_stroke(
                        page.expand(2.),
                        3,
                        if chosen {
                            Stroke::new(2., GREEN)
                        } else {
                            Stroke::new(1., LINE)
                        },
                        StrokeKind::Outside,
                    );
                }
            });
        let mut foot = strip(
            ui,
            Rect::from_min_size(r.left_bottom() - vec2(0., 42.), vec2(r.width(), 42.)),
            "reuse-submit",
        );
        let n = self.selected.len();
        if action(&mut foot, None, "插入所选页", n > 0) {
            if n == 0 {
                v.message("请在右栏勾选要复用的页面，按 Shift 可连续选择");
            } else {
                let ids: Vec<_> = self.selected.iter().copied().collect();
                match d.reuse_pages(v.index, &self.source, &ids) {
                    Ok(new) => {
                        *d = new;
                        v.inspector.toggle();
                        v.sidebar = true;
                        pages::select_inserted(v, v.index + 1, n);
                        v.message(format!("已插入 {n} 页，保留来源格式"));
                        return;
                    }
                    Err(e) => v.message(format!("无法复用 · {e:#}")),
                }
            }
        }
        foot.label(
            Caption::new(format!("已选 {n} / {count}"))
                .size(12.)
                .color(SUB),
        );
        v.inspector.reuse = Some(self);
    }
}
