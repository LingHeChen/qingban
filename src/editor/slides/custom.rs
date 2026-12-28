//! Edit the native show's ordered list. Selecting this list never moves or
//! deletes a slide in the document; every button is an independent undo step.
use super::super::form::{note, rule};
use super::*;
use qingban::office::slides::CustomShow;

#[derive(Default)]
pub(super) struct Panel {
    selected: Option<u32>,
    name: String,
    focus: usize,
    confirm: bool,
    reveal: bool,
}
pub(super) fn open(v: &mut View, d: &Deck) {
    let selected = std::mem::take(&mut v.objects.pages);
    objects::select(v, None);
    v.objects.pages = selected;
    v.graphic.close();
    v.inspector.reset_preview();
    v.inspector.open();
    let mut panel = Panel::default();
    panel.select(d.custom_shows().first());
    v.inspector.custom = Some(Box::new(panel));
}

fn fresh_name(d: &Deck) -> String {
    let existing = d
        .custom_shows()
        .iter()
        .map(|s| s.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    (1..)
        .map(|n| format!("方案 {n}"))
        .find(|n| !existing.contains(n.as_str()))
        .unwrap()
}
impl Panel {
    fn select(&mut self, item: Option<&CustomShow>) {
        self.selected = item.map(|s| s.id);
        self.name = item.map(|s| s.name.clone()).unwrap_or_default();
        self.confirm = false;
        self.focus = 0;
        self.reveal = true;
    }
    fn update(&mut self, d: &mut Deck, v: &mut View, order: &[usize], name: &str, focus: usize) {
        match d.set_custom_show(self.selected, name, order) {
            Ok(_) => {
                v.edit();
                self.confirm = false;
                self.focus = focus.min(order.len() - 1);
                self.reveal = true;
            }
            Err(e) => v.message(e.to_string()),
        }
    }
    pub(super) fn show(mut self: Box<Self>, ui: &mut Pane, r: Rect, d: &mut Deck, v: &mut View) {
        if ui.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(ui.ctx()) {
            if self.confirm {
                self.confirm = false;
                v.inspector.custom = Some(self);
            } else {
                v.inspector.toggle();
            }
            return;
        }
        let mut panel = sub(ui, r, "ppt-custom-shows");
        let mut play = None;
        Scroller::vertical().show(&mut panel, |u| {
            let width = (r.width() - 10.).max(45.);
            u.set_width(width);
            u.spacing_mut().item_spacing.y = 6.;
            let enabled = d.custom_shows_editable();
            if enabled {
                u.horizontal(|u| {
                    if action(u, Some(Icon::Plus), "新建方案", d.custom_shows().is_empty()) {
                        let order = pages::indices(v).into_iter().collect::<Vec<_>>();
                        match d.set_custom_show(None, &fresh_name(d), &order) {
                            Ok(_) => {
                                self.select(d.custom_shows().last());
                                v.edit();
                            }
                            Err(e) => v.message(e.to_string()),
                        }
                    }
                    u.label(
                        Caption::new(format!("用选中的 {} 页", pages::count(v)))
                            .color(SUB)
                            .size(12.),
                    );
                });
            } else {
                note(u, "文稿含特殊放映设置，已保留原方案。");
            }
            if d.custom_shows().is_empty() {
                note(
                    u,
                    "选中一页或多页后新建方案。可以调整放映顺序、重复添加同一页，原稿顺序不变。",
                );
                return;
            }
            let items = d.custom_shows();
            let mut picked = items
                .iter()
                .position(|s| Some(s.id) == self.selected)
                .unwrap_or_default();
            Choice::from_id_salt("shows")
                .width(width)
                .height(264.)
                .selected_text(truncate(&items[picked].name, 17))
                .show_ui(u, |u| {
                    for (i, show) in items.iter().enumerate() {
                        u.selectable_value(&mut picked, i, truncate(&show.name, 17))
                            .on_hover_text(&show.name);
                    }
                });
            let show = &items[picked];
            if Some(show.id) != self.selected {
                self.select(Some(show))
            }
            let id = show.id;
            let Some(mut order) = d.custom_pages(id) else {
                note(u, "方案中的页面已变动，请重新打开侧栏。");
                return;
            };
            let editable = enabled && !show.protected;
            let name = show.name.clone();
            self.focus = self.focus.min(order.len() - 1);
            u.horizontal(|u| {
                if action(u, None, "开始放映", true) {
                    play = Some((id, false))
                }
                if action(u, None, "演讲者视图", false) {
                    play = Some((id, true))
                }
            });
            if editable {
                u.horizontal(|u| {
                    let w = (width - 68.).max(50.);
                    let f = TextField::singleline(&mut self.name)
                        .id(u.id().with(("name", id)))
                        .hint_text("方案名称")
                        .desired_width(w)
                        .min_size(vec2(w, 29.))
                        .font(font(13.))
                        .show(u);
                    menus::text(&f, &self.name);
                    u.add_enabled_ui(self.name.trim() != name, |u| {
                        if u.button("改名").clicked()
                            || (self.name.trim() != name
                                && f.response.lost_focus()
                                && u.input(|i| i.key_pressed(Key::Enter)))
                        {
                            let next = self.name.trim().to_owned();
                            match d.set_custom_show(Some(id), &next, &order) {
                                Ok(_) => {
                                    self.name = next;
                                    v.edit();
                                }
                                Err(e) => v.message(e.to_string()),
                            }
                        }
                    });
                });
            } else {
                note(u, "此方案含扩展设置，可按原顺序放映。")
            }
            rule(u);
            let visible = order.iter().filter(|&&i| !d.slides[i].scene.hidden).count();
            u.label(
                Caption::new(if visible == order.len() {
                    format!("放映顺序 · 共 {visible} 页")
                } else {
                    format!(
                        "放映 {visible} 页 · 跳过 {} 个隐藏页",
                        order.len() - visible
                    )
                })
                .size(13.),
            );
            let mut preview = None;
            const ROW: f32 = 31.;
            let h = (r.height() - 385.).clamp(99., 235.);
            Scroller::vertical()
                .id_salt(("custom-pages", id))
                .max_height(h)
                .show_viewport(u, |u, vp| {
                    let origin = u.max_rect().min;
                    let w = (width - 11.).max(1.);
                    u.set_min_size(vec2(w, ROW * order.len() as f32));
                    let row = |i: usize| {
                        Rect::from_min_size(origin + vec2(0., i as f32 * ROW), vec2(w, ROW - 1.))
                    };
                    if std::mem::take(&mut self.reveal) {
                        u.scroll_to_rect(row(self.focus), None);
                    }
                    let start = (vp.top() / ROW).floor() as usize;
                    let end = ((vp.bottom() / ROW).ceil() as usize + 1).min(order.len());
                    for (i, &page) in order.iter().enumerate().take(end).skip(start) {
                        let r = row(i);
                        let hit =
                            hit(u, r, ("show-row", id, i)).on_hover_cursor(Cursor::PointingHand);
                        let active = self.focus == i;
                        if active || hit.hovered() {
                            u.painter().rect_filled(
                                r,
                                5,
                                if active { GREEN.fade(0.12) } else { HOVER },
                            );
                        }
                        let text = links::page_label(&d.slides[page], page);
                        label(
                            u.painter(),
                            r.left_center() + vec2(6., 0.),
                            Align2::LEFT_CENTER,
                            format!("{:02}", i + 1),
                            font(12.),
                            SUB,
                        );
                        label(
                            &u.painter().with_clip_rect(r),
                            r.left_center() + vec2(38., 0.),
                            Align2::LEFT_CENTER,
                            &text,
                            font(13.),
                            if active { GREEN } else { TEXT },
                        );
                        if hit.on_hover_text(text).clicked() {
                            self.focus = i;
                            self.confirm = false;
                            preview = Some(page);
                        }
                    }
                });
            if let Some(i) = preview {
                v.goto(i);
            }
            if !editable {
                return;
            }
            let mut next = None;
            u.horizontal(|u| {
                let i = self.focus;
                u.add_enabled_ui(i > 0, |u| {
                    if u.button("上移").clicked() && i > 0 {
                        order.swap(i, i - 1);
                        next = Some(i - 1);
                    }
                });
                u.add_enabled_ui(i + 1 < order.len(), |u| {
                    if u.button("下移").clicked() && i + 1 < order.len() {
                        order.swap(i, i + 1);
                        next = Some(i + 1);
                    }
                });
                u.add_enabled_ui(order.len() > 1, |u| {
                    if u.button("移出")
                        .on_hover_text("仅从此方案移出，保留原页")
                        .clicked()
                        && order.len() > 1
                    {
                        order.remove(i);
                        next = Some(i);
                    }
                });
            });
            Choice::from_id_salt(("append", id))
                .width(width)
                .height(269.)
                .selected_text("添加幻灯片…")
                .show_ui(u, |u| {
                    u.set_min_width(width - 15.);
                    if u.selectable_label(false, format!("添加当前选中的 {} 页", pages::count(v)))
                        .clicked()
                    {
                        order.extend(pages::indices(v));
                        next = Some(order.len() - 1);
                        u.close();
                    }
                    if u.selectable_label(false, "添加全部非隐藏页").clicked() {
                        order.extend(
                            d.slides
                                .iter()
                                .enumerate()
                                .filter_map(|(i, s)| (!s.scene.hidden).then_some(i)),
                        );
                        next = Some(order.len() - 1);
                        u.close();
                    }
                    u.separator();
                    Scroller::vertical().max_height(158.).show_rows(
                        u,
                        27.,
                        d.slides.len(),
                        |u, range| {
                            for i in range {
                                let title = links::page_label(&d.slides[i], i);
                                if u.selectable_label(
                                    false,
                                    Caption::new(truncate(&title, 18)).size(13.),
                                )
                                .on_hover_text(&title)
                                .clicked()
                                {
                                    order.push(i);
                                    next = Some(order.len() - 1);
                                    u.close();
                                }
                            }
                        },
                    );
                });
            if let Some(focus) = next {
                self.update(d, v, &order, &name, focus);
            }
            note(u, "点选列表可预览。每次添加到末尾，可重复使用同一页。");
            rule(u);
            if self.confirm {
                note(u, "删除此方案？文稿中的幻灯片会保留。");
                u.horizontal(|u| {
                    if u.button("确认删除").clicked() {
                        match d.remove_custom_show(id) {
                            Ok(()) => {
                                self.select(d.custom_shows().first());
                                v.edit();
                            }
                            Err(e) => {
                                v.message(e.to_string());
                                self.confirm = false;
                            }
                        }
                    }
                    if u.button("取消").clicked() {
                        self.confirm = false
                    }
                });
            } else if u.button("删除方案").clicked() {
                self.confirm = true;
            }
        });
        if let Some((id, speaker)) = play
            && v.start_custom_presentation(ui.ctx(), d, id, speaker)
            && let Some(show) = v.presentation.as_mut()
        {
            self.confirm = false;
            show.return_panel = Some(self);
            return;
        }
        v.inspector.custom = Some(self);
    }
}
