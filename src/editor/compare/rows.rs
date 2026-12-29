//! Only shape the rows inside the viewport. Each side uses the original
//! document's offsets, even when the other file has different line breaks.
use super::*;
use qingban::compare::{Document, Edit, display_change};
use unicode_segmentation::UnicodeSegmentation;

const HEIGHT: f32 = 87.;
const FILTERS: [Option<Change>; 4] = [
    None,
    Some(Change::Modified),
    Some(Change::Added),
    Some(Change::Removed),
];

#[derive(Default)]
pub(super) struct Rows {
    pub(super) detail: bool,
    counts: [usize; 4],
    indices: Vec<usize>,
    filter: Option<Change>,
    current: usize,
    reveal: bool,
    offset: f32,
}
impl Rows {
    pub(super) fn refresh(&mut self, r: &Report, filter: Option<Change>) {
        self.indices.clear();
        self.counts = [r.edits.len(), 0, 0, 0];
        for (i, e) in r.edits.iter().enumerate() {
            let kind = e.change();
            self.counts[match kind {
                Change::Modified => 1,
                Change::Added => 2,
                Change::Removed => 3,
            }] += 1;
            if filter.is_none_or(|c| c == kind) {
                self.indices.push(i);
            }
        }
        self.filter = filter;
        self.current = 0;
        self.detail = false;
        self.offset = 0.;
        self.reveal = true;
    }

    pub(super) fn collapse(&mut self) {
        self.detail = false;
        self.reveal = true;
    }

    fn step(&mut self, delta: isize) {
        self.current = self
            .current
            .saturating_add_signed(delta)
            .min(self.indices.len().saturating_sub(1));
        self.reveal = true;
    }

    fn controls(&mut self, ui: &mut Pane, r: Rect, report: &Report, options: &mut Options) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, PALE);
        line(&p, r.left_bottom(), r.right_bottom(), LINE);
        let y = r.center().y;
        let mut x = r.left() + 14.;
        let mut choose = None;
        for (i, filter) in FILTERS.into_iter().enumerate() {
            let width = 64. + (self.counts[i].to_string().len() as f32 - 1.) * 8.;
            let rect = Rect::from_center_size(pos2(x + width / 2., y), vec2(width, 28.));
            let resp = hit(ui, rect, ("filter", i));
            let active = self.filter == filter;
            let enabled = self.counts[i] > 0;
            if active || enabled && resp.hovered() {
                p.rect_filled(rect, 5, if active { MINT } else { HOVER });
            }
            let fg = if active {
                GREEN
            } else if enabled {
                TEXT
            } else {
                LIGHT
            };
            let caption = filter.map_or("全部", Change::label);
            label(
                &p,
                rect.center(),
                Align2::CENTER_CENTER,
                format!("{caption}  {}", self.counts[i]),
                if active { heavy(13.) } else { font(13.) },
                fg,
            );
            if enabled && resp.clicked() {
                choose = Some(filter);
            }
            x += width + 3.;
        }
        if let Some(filter) = choose {
            self.refresh(report, filter);
        }
        let end = r.right() - 14.;
        let total = self.indices.len();
        let current = if total > 0 { self.current + 1 } else { 0 };
        let width = if total >= 1000 { 156. } else { 123. };
        let mut flags = strip(
            ui,
            Rect::from_min_max(pos2(x + 12., r.top()), pos2(end - width - 5., r.bottom())),
            "ignore",
        );
        flags.spacing_mut().item_spacing.x = 15.;
        flags.horizontal_centered(|u| {
            u.checkbox(
                &mut options.ignore_space,
                Caption::new("忽略空白").size(13.),
            )
            .on_hover_text("忽略空格、换行和分页");
            u.checkbox(
                &mut options.fold_width,
                Caption::new("统一全半角").size(13.),
            )
            .on_hover_text("统一全半角英文、数字和常用标点");
        });
        label(
            &p,
            pos2(end - width / 2., y),
            Align2::CENTER_CENTER,
            format!("{current} / {total}"),
            font(13.),
            TEXT,
        );
        for (x, icon, delta, tip, enabled) in [
            (
                end - width + 14.,
                Icon::Up,
                -1,
                "上一处   ↑",
                self.current > 0,
            ),
            (end - 14., Icon::Down, 1, "下一处   ↓", current < total),
        ] {
            let rect = Rect::from_center_size(pos2(x, y), vec2(28., 28.));
            if enabled {
                let h = hit(ui, rect, ("step", delta));
                if h.hovered() {
                    p.rect_filled(rect, 5, HOVER);
                }
                if h.on_hover_text(tip).clicked() {
                    self.step(delta);
                }
            }
            on_center(
                &p,
                icon,
                rect.center(),
                15.,
                if enabled { TEXT } else { LIGHT },
            );
        }
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Pane,
        r: Rect,
        report: &Report,
        options: &mut Options,
        action: &mut Action,
    ) {
        let top = Rect::from_min_size(r.min, vec2(r.width(), 46.));
        let area = Rect::from_min_max(top.left_bottom(), r.max);
        self.controls(ui, top, report, options);
        if self.indices.is_empty() {
            let center = area.center() - vec2(0., 20.);
            let p = ui.painter();
            let partial = report.documents.iter().any(|d| d.blank_pages > 0);
            p.rect_filled(
                Rect::from_center_size(center - vec2(0., 49.), Delta::splat(42.)),
                21,
                if partial {
                    pair(0xfff4da, 0x4c3920)
                } else {
                    MINT
                },
            );
            on_center(
                p,
                if partial { Icon::Info } else { Icon::Check },
                center - vec2(0., 49.),
                23.,
                if partial {
                    pair(0xa26714, 0xffbb6c)
                } else {
                    GREEN
                },
            );
            label(
                p,
                center,
                Align2::CENTER_CENTER,
                if partial {
                    "可提取的文字一致"
                } else {
                    "未发现文字差异"
                },
                heavy(18.),
                INK,
            );
            label(
                p,
                center + vec2(0., 32.),
                Align2::CENTER_CENTER,
                if partial {
                    "部分页面没有提取到文字，请查看原件确认"
                } else {
                    "当前设置下，两份文档提取到的文字一致"
                },
                font(14.),
                SUB,
            );
            return;
        }
        if ui.is_enabled() {
            let key = |key| ui.input(|i| i.key_pressed(key));
            if key(Key::ArrowDown) {
                self.step(1);
            }
            if key(Key::ArrowUp) {
                self.step(-1);
            }
            if key(Key::Home) {
                self.step(-(self.current as isize));
            }
            if key(Key::End) {
                self.step(self.indices.len() as isize);
            }
            let n = (area.height() / HEIGHT).floor().max(1.) as isize;
            if key(Key::PageDown) {
                self.step(n);
            }
            if key(Key::PageUp) {
                self.step(-n);
            }
            if key(Key::Enter) {
                self.detail = !self.detail;
                self.reveal = true;
            }
        }
        if self.detail {
            self.detail(ui, area, report, action);
            return;
        }
        let mut pane = sub(ui, area, "comparisons");
        pane.spacing_mut().item_spacing.y = 0.;
        let mut scroll = Scroller::vertical()
            .id_salt("report-rows")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reveal) {
            let top = HEIGHT * self.current as f32;
            self.offset = self
                .offset
                .clamp((top + HEIGHT - area.height()).max(0.).min(top), top);
            scroll = scroll.vertical_scroll_offset(self.offset);
        }
        let result = scroll.show_rows(&mut pane, HEIGHT, self.indices.len(), |u, range| {
            for i in range {
                let index = self.indices[i];
                let edit = &report.edits[index];
                let (r, _) =
                    u.allocate_exact_size(vec2(u.available_width(), HEIGHT), Interaction::hover());
                let h = hit(
                    u,
                    Rect::from_min_max(r.min + vec2(0., 31.), r.max - vec2(10., 0.)),
                    ("detail", index),
                );
                let p = u.painter().clone();
                let active = self.current == i;
                if active || h.hovered() {
                    p.rect_filled(
                        r,
                        0,
                        if active {
                            pair(0xf2faf7, 0x233631)
                        } else {
                            PALE
                        },
                    );
                }
                if active {
                    p.rect_filled(Rect::from_min_size(r.min, vec2(3., r.height())), 0, GREEN);
                }
                line(&p, r.center_top(), r.center_bottom(), LINE);
                line(&p, r.left_bottom(), r.right_bottom(), LINE);
                let header = Rect::from_min_size(r.min, vec2(r.width(), 32.));
                if let Some(side) = locations(u, header, report, index) {
                    *action = Action::Jump(side, index);
                    self.current = i;
                    self.reveal = true;
                }
                for side in 0..2 {
                    let cell = column(r, side);
                    let inside =
                        Rect::from_min_max(cell.min + vec2(23., 33.), cell.max - vec2(23., 5.));
                    snippet(u, inside, edit, &report.documents[side], side);
                }
                if h.on_hover_text("查看上下文").clicked() {
                    self.current = i;
                    self.detail = true;
                    self.reveal = true;
                }
            }
        });
        self.offset = result.state.offset.y;
    }

    fn detail(&mut self, ui: &mut Pane, r: Rect, report: &Report, action: &mut Action) {
        let index = self.indices[self.current];
        let edit = &report.edits[index];
        let top = Rect::from_min_size(r.min, vec2(r.width(), 46.));
        let mut controls = strip(ui, top.shrink2(vec2(14., 2.)), "back-to-list");
        if theme::action(&mut controls, Some(Icon::Left), "差异列表", false) {
            self.collapse();
        }
        let locations_bar =
            Rect::from_min_max(top.min + vec2(0., 46.), top.right_bottom() + vec2(0., 43.));
        if let Some(side) = locations(ui, locations_bar, report, index) {
            *action = Action::Jump(side, index);
        }
        let p = ui.painter().clone();
        line(&p, top.left_bottom(), top.right_bottom(), LINE);
        line(&p, top.center_bottom(), r.center_bottom(), LINE);
        for side in 0..2 {
            let cell = column(r, side);
            let panel = Rect::from_min_max(cell.min + vec2(23., 96.), cell.max - vec2(10., 16.));
            let mut pane = sub(ui, panel, ("full-text", index, side));
            let doc = &report.documents[side];
            let e = doc.excerpt(edit.range(side), 160);
            let mut scroll = Scroller::vertical().id_salt("detail-scroll");
            if self.reveal {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll.show(&mut pane, |u| {
                let mut job = AttributedText::default();
                job.width = (panel.width() - 16.).max(1.);
                let plain = TextFormat {
                    font_id: font(15.),
                    color: TEXT,
                    line_height: Some(26.),
                    ..Default::default()
                };
                job.append(e.prefix, plain);
                let mut change = emphasis(side);
                change.line_height = Some(26.);
                let content = limited(e.change, 4096);
                job.append(
                    &if content.is_empty() {
                        "▏".to_owned()
                    } else {
                        display_change(&content)
                    },
                    change,
                );
                job.append(e.suffix, plain);
                let g = u.text_system(|ts| ts.layout_job(job));
                u.add(
                    Label::new(g)
                        .selectable(true)
                        .sense(Interaction::click_and_drag()),
                );
                if content.len() < e.change.len() {
                    u.label(Caption::new("内容较长，请导出报告查看完整差异").color(SUB));
                }
            });
        }
        self.reveal = false;
    }
}

fn column(r: Rect, side: usize) -> Rect {
    if side == 0 {
        Rect::from_min_max(r.min, r.center_bottom())
    } else {
        Rect::from_min_max(r.center_top(), r.max)
    }
}

fn locations(ui: &mut Pane, r: Rect, report: &Report, index: usize) -> Option<usize> {
    let edit = &report.edits[index];
    let (fg, bg) = match edit.change() {
        Change::Added => (GREEN, MINT),
        Change::Removed => (RED, pair(0xfcebe9, 0x47272d)),
        Change::Modified => (pair(0x395ea6, 0xa1bbfb), pair(0xe9effb, 0x243550)),
    };
    let p = ui.painter().clone();
    let y = r.center().y + 2.;
    let badge = Rect::from_center_size(pos2(r.left() + 43., y), vec2(42., 20.));
    p.rect_filled(badge, 4, bg);
    label(
        &p,
        badge.center(),
        Align2::CENTER_CENTER,
        edit.change().label(),
        font(12.),
        fg,
    );
    let mut jump = None;
    for (side, doc) in report.documents.iter().enumerate() {
        let x = column(r, side).left() + if side == 0 { 76. } else { 23. };
        let range = edit.range(side);
        if range.is_empty() {
            label(&p, pos2(x, y), Align2::LEFT_CENTER, "—", font(13.), LIGHT);
            continue;
        }
        let loc = doc.location(range);
        let width = p
            .layout_no_wrap(loc.label.clone(), font(12.5), SUB)
            .size()
            .x;
        let rect = Rect::from_min_size(pos2(x - 3., y - 12.), vec2(width + 24., 24.));
        let h = hit(ui, rect, ("source", side, index));
        let color = if h.hovered() { GREEN } else { SUB };
        label(
            &p,
            pos2(x, y),
            Align2::LEFT_CENTER,
            &loc.label,
            font(12.5),
            color,
        );
        on_center(&p, Icon::Right, pos2(x + width + 10., y), 12., color);
        if h.on_hover_text("在文档中定位").clicked() {
            jump = Some(side);
        }
    }
    jump
}

fn emphasis(side: usize) -> TextFormat {
    let (color, background) = if side == 0 {
        (pair(0xab312d, 0xffaca8), pair(0xffdfda, 0x522b31))
    } else {
        (pair(0x006854, 0x81e3c4), pair(0xc9f1df, 0x1f5045))
    };
    TextFormat {
        font_id: heavy(15.),
        color,
        background,
        line_height: Some(22.),
        ..Default::default()
    }
}

fn limited(s: &str, count: usize) -> String {
    match s.grapheme_indices(true).nth(count) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.to_owned(),
    }
}

fn snippet(ui: &Pane, r: Rect, edit: &Edit, doc: &Document, side: usize) {
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    let range = edit.range(side);
    if range.is_empty() {
        label(
            &p,
            r.min + vec2(0., 11.),
            Align2::LEFT_CENTER,
            if side == 0 {
                "原稿无此内容"
            } else {
                "已从修订稿中删除"
            },
            font(14.),
            LIGHT,
        );
        return;
    }
    let n = ((r.width() / 15.).floor() as usize)
        .saturating_sub(3)
        .max(6);
    let e = doc.excerpt(range, n.min(22));
    let before = e
        .prefix
        .rsplit(['\n', '\r'])
        .next()
        .unwrap_or_default()
        .trim_start();
    let after = e
        .suffix
        .split(['\n', '\r'])
        .next()
        .unwrap_or_default()
        .trim_end();
    let mut job = AttributedText::default();
    job.width = r.width().max(1.);
    let plain = TextFormat {
        font_id: font(15.),
        color: TEXT,
        line_height: Some(22.),
        ..Default::default()
    };
    let before = before.replace('\t', "  ");
    let available = (n * 2)
        .saturating_sub(before.graphemes(true).count())
        .max(3);
    let changed = limited(e.change, available);
    let remaining = available.saturating_sub(changed.graphemes(true).count());
    job.append(&before, plain);
    job.append(
        &display_change(&changed).replace(['\r', '\n', '\t'], " "),
        emphasis(side),
    );
    if remaining > 0 && changed == e.change {
        job.append(&limited(&after.replace('\t', "  "), remaining), plain);
    }
    let g = ui.text_system(|ts| ts.layout_job(job));
    p.paragraph(r.min, g);
}
