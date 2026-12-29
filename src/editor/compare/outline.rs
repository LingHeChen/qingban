//! Filter the inventory independently of the text edits. Selecting an entry
//! reveals its aligned page, even if the change has no visible ink (e.g. URL).
use super::*;
use structure::{Category, Delta as Status, Row};

#[derive(Default)]
pub(super) struct Outline {
    pub report: Option<Arc<structure::Report>>,
    pub changes: usize,
    totals: [[usize; 2]; Category::ALL.len() + 1],
    scope: usize,
    all: bool,
    indices: Vec<usize>,
    reset: bool,
}
impl Outline {
    pub fn load(&mut self, report: Arc<structure::Report>) {
        self.totals = Default::default();
        for row in &report.rows {
            for index in [0, row.category as usize + 1] {
                self.totals[index][1] += 1;
                self.totals[index][0] += usize::from(row.delta.changed());
            }
        }
        self.changes = self.totals[0][0];
        self.all = self.changes == 0;
        self.report = Some(report);
        self.filter();
    }
    fn filter(&mut self) {
        let Some(report) = &self.report else {
            return;
        };
        self.indices = report
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                ((self.all || r.delta.changed())
                    && (self.scope == 0 || self.scope == r.category as usize + 1))
                    .then_some(i)
            })
            .collect();
        self.reset = true;
    }
    fn sidebar(&mut self, ui: &mut Pane, r: Rect) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0, PALE);
        line(&p, r.right_top(), r.right_bottom(), LINE);
        let mut u = sub(ui, r.shrink2(vec2(9., 12.)), "structure-kinds");
        Scroller::vertical()
            .id_salt("structure-groups")
            .show(&mut u, |u| {
                u.spacing_mut().item_spacing.y = 4.;
                for (i, name) in std::iter::once("全部类别")
                    .chain(Category::ALL.map(Category::label))
                    .enumerate()
                {
                    let count = self.totals[i][usize::from(self.all)];
                    let (r, h) = u.allocate_exact_size(
                        vec2(u.available_width() - 3., 34.),
                        Interaction::click(),
                    );
                    let active = self.scope == i;
                    let p = u.painter();
                    if active || h.hovered() {
                        p.rect_filled(r, 5, if active { MINT } else { HOVER });
                    }
                    let color = if active {
                        GREEN
                    } else if count > 0 {
                        TEXT
                    } else {
                        SUB
                    };
                    label(
                        p,
                        r.left_center() + vec2(10., 0.),
                        Align2::LEFT_CENTER,
                        name,
                        if active { heavy(13.5) } else { font(13.5) },
                        color,
                    );
                    label(
                        p,
                        r.right_center() - vec2(9., 0.),
                        Align2::RIGHT_CENTER,
                        count,
                        font(12.5),
                        color,
                    );
                    if h.on_hover_cursor(Cursor::PointingHand).clicked() {
                        self.scope = i;
                        if count == 0 && self.totals[i][1] != 0 {
                            self.all = true;
                        }
                        self.filter();
                    }
                }
            });
    }
    pub fn show(&mut self, ui: &mut Pane, r: Rect, pages: &Pages, action: &mut Action) {
        let p = ui.painter().clone();
        let top = Rect::from_min_size(r.min, vec2(r.width(), 45.));
        p.rect_filled(top, 0, WHITE);
        line(&p, top.left_bottom(), top.right_bottom(), LINE);
        let y = top.center().y;
        let mut x = r.left() + 15.;
        for (all, name) in [(false, "只看变化"), (true, "全部结构")] {
            let rect = Rect::from_center_size(pos2(x + 40., y), vec2(80., 29.));
            let h = hit(ui, rect, ("show-structure", all));
            let active = self.all == all;
            if active || h.hovered() {
                p.rect_filled(rect, 5, if active { MINT } else { HOVER });
            }
            label(
                &p,
                rect.center(),
                Align2::CENTER_CENTER,
                name,
                if active { heavy(13.) } else { font(13.) },
                if active { GREEN } else { TEXT },
            );
            if h.clicked() {
                self.all = all;
                self.scope = 0;
                self.filter();
            }
            x += 84.;
        }
        let tally = format!("共 {} 处结构变化", self.changes);
        label(
            &p,
            pos2(x + 16., y),
            Align2::LEFT_CENTER,
            tally,
            heavy(13.5),
            INK,
        );
        label(
            &p,
            pos2(r.right() - 19., y),
            Align2::RIGHT_CENTER,
            "点内容对照页面   ·   点位置返回原文",
            font(12.5),
            SUB,
        );
        let sidebar = Rect::from_min_size(top.left_bottom(), vec2(183., r.height() - top.height()));
        self.sidebar(ui, sidebar);
        let Some(report) = &self.report else {
            return;
        };
        let body = Rect::from_min_max(sidebar.right_top(), r.max);
        let head = Rect::from_min_size(body.min, vec2(body.width(), 34.));
        p.rect_filled(head, 0, PALE);
        let gutter = 107.;
        let w = (body.width() - gutter - 10.) / 2.;
        for (dx, name) in [(0., "结构项"), (gutter, "原稿"), (gutter + w, "修订稿")] {
            label(
                &p,
                head.left_center() + vec2(dx + 13., 0.),
                Align2::LEFT_CENTER,
                name,
                font(12.5),
                SUB,
            );
        }
        let area = Rect::from_min_max(head.left_bottom(), body.max);
        if self.indices.is_empty() {
            label(
                &p,
                area.center() - vec2(0., 13.),
                Align2::CENTER_CENTER,
                "此范围内未发现结构变化",
                heavy(16.),
                INK,
            );
            label(
                &p,
                area.center() + vec2(0., 17.),
                Align2::CENTER_CENTER,
                "选择「全部结构」查看两边可读取的项目",
                font(13.),
                SUB,
            );
            return;
        }
        let mut list = sub(ui, area, "structure-list");
        list.spacing_mut().item_spacing.y = 0.;
        let mut scroll = Scroller::vertical().id_salt("structure-rows");
        if self.reset {
            self.reset = false;
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(&mut list, 83., self.indices.len(), |u, range| {
            for n in range {
                let i = self.indices[n];
                let row = &report.rows[i];
                let (r, _) =
                    u.allocate_exact_size(vec2(body.width() - 10., 83.), Interaction::hover());
                let p = u.painter().clone();
                let color = match row.delta {
                    Status::Added => GREEN,
                    Status::Removed => RED,
                    Status::Modified => pair(0x986118, 0xffbb6c),
                    Status::Moved => pair(0x3965b0, 0x9bbfff),
                    _ => SUB,
                };
                label(
                    &p,
                    r.min + vec2(13., 23.),
                    Align2::LEFT_CENTER,
                    row.name,
                    heavy(13.),
                    INK,
                );
                let mut status = row.delta.label().to_owned();
                if row.inferred && row.delta != Status::Inventory {
                    status.push_str(" · 推断");
                }
                label(
                    &p,
                    r.min + vec2(13., 49.),
                    Align2::LEFT_CENTER,
                    status,
                    font(12.5),
                    color,
                );
                for side in 0..2 {
                    let rect = Rect::from_min_size(
                        r.min + vec2(gutter + side as f32 * w, 0.),
                        vec2(w, 82.),
                    );
                    cell(u, rect, row, i, side, pages, action);
                }
                line(&p, r.left_bottom(), r.right_bottom(), LINE);
            }
        });
    }
}
fn cell(
    ui: &mut Pane,
    r: Rect,
    row: &Row,
    i: usize,
    side: usize,
    pages: &Pages,
    action: &mut Action,
) {
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    let Some(e) = &row.sides[side] else {
        label(
            &p,
            r.left_center() + vec2(14., 0.),
            Align2::LEFT_CENTER,
            if row.delta == Status::Inventory {
                "未提取到对应项"
            } else {
                "—"
            },
            font(13.),
            LIGHT,
        );
        return;
    };
    let mut title = r;
    title.max.y = r.top() + 29.;
    let content = Rect::from_min_max(title.left_bottom(), r.max);
    let color = if let Some(page) = e.page {
        let h = hit(ui, title, ("structure-go", i, side));
        if h.hovered() {
            p.rect_filled(title, 4, MINT);
        }
        if h.on_hover_text("在源文件中查看").clicked() {
            *action = Action::Locate(
                side,
                page,
                e.part.or_else(|| {
                    pages
                        .stats
                        .iter()
                        .find(|s| s.pair.pages[side] == Some(page))
                        .and_then(|s| s.parts[side])
                }),
            );
        }
        let h = hit(ui, content, ("structure-page", i, side));
        if h.hovered() {
            p.rect_filled(content, 4, PALE);
        }
        if h.on_hover_text(&e.detail).clicked()
            && let Some(index) = pages
                .stats
                .iter()
                .position(|s| s.pair.pages[side] == Some(page))
        {
            *action = Action::Preview(index);
        }
        GREEN
    } else {
        ui.interact(
            content,
            ui.id().with(("entry-info", i, side)),
            Interaction::hover(),
        )
        .on_hover_text(&e.detail);
        SUB
    };
    label(
        &p,
        title.left_center() + vec2(13., 2.),
        Align2::LEFT_CENTER,
        e.location(),
        font(12.5),
        color,
    );
    let text = p.layout(
        e.detail.clone(),
        font(13.5),
        INK,
        (r.width() - 28.).max(24.),
    );
    p.with_clip_rect(content.shrink2(vec2(1., 3.)).intersect(ui.clip_rect()))
        .paragraph(content.min + vec2(13., 4.), text);
}
