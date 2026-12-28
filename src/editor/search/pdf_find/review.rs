//! Review search matches without materialising a second copy of every PDF
//! paragraph. Only visible rows prepare and paint their before/after text.
use super::*;
use qingban::pdf_edit::SearchHit;

pub(super) enum Action {
    Apply,
    Locate(usize),
    Cancel,
}

pub(super) struct Review {
    pub(super) visible: bool,
    pub(super) mask: Vec<bool>,
    anchor: Option<usize>,
}

fn shorten(raw: &str, limit: usize) -> String {
    let mut text = raw.chars();
    let mut body: String = text.by_ref().take(limit).collect();
    if text.next().is_some() {
        body.push('…');
    }
    body.replace(['\n', '\r', '\t'], " ")
}

fn preview(hit: &SearchHit, replacement: &str, width: f32) -> Option<(String, String)> {
    let (left, actual, right) = hit.context()?;
    let fit = (width / 12.5).floor().max(12.) as usize;
    let source = shorten(actual, fit / 2);
    let target = shorten(replacement, fit / 2);
    let center = source.chars().count().max(target.chars().count());
    let edge = fit.saturating_sub(center + 4) / 2;
    let tail: String = left.chars().rev().take(edge + 1).collect();
    let prefix: String = shorten(&tail, edge).chars().rev().collect();
    let suffix = shorten(right, edge);
    let after = if replacement.is_empty() {
        if prefix.is_empty() && suffix.is_empty() {
            "将删除整段文字".to_owned()
        } else {
            format!("删后  {prefix}{suffix}")
        }
    } else {
        format!("{prefix}【{target}】{suffix}")
    };
    Some((format!("{prefix}【{source}】{suffix}"), after))
}

impl Review {
    pub(super) fn new(results: &SearchResults) -> Self {
        Self {
            visible: true,
            mask: results.hits.iter().map(SearchHit::editable).collect(),
            anchor: None,
        }
    }

    fn toggle(&mut self, results: &SearchResults, i: usize, shift: bool) {
        let first = if shift { self.anchor.unwrap_or(i) } else { i };
        let next = !self.mask[i];
        for k in first.min(i)..=first.max(i) {
            self.mask[k] = next && results.hits[k].editable();
        }
        self.anchor = Some(i);
    }

    pub(super) fn show(
        &mut self,
        ctx: &CanvasContext,
        results: &SearchResults,
        page: usize,
        replacement: &str,
    ) -> Option<Action> {
        let mut result = None;
        let screen = ctx.content_rect();
        let width = (screen.width() - 68.).clamp(328., 590.);
        let modal = Modal::new(Id::new("review-pdf-replacements"))
            .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE));
        let dialog = modal.show(ctx, |u| {
            u.set_width(width);
            u.label(Caption::new("选择要替换的内容").font(heavy(16.)));
            u.add_space(6.);
            u.horizontal(|u| {
                for (i, name) in ["全选", "仅本页", "清空"].iter().enumerate() {
                    if u.selectable_label(false, *name).clicked() {
                        for (h, checked) in results.hits.iter().zip(&mut self.mask) {
                            *checked = h.editable() && (i == 0 || i == 1 && h.page == page);
                        }
                        self.anchor = None;
                    }
                }
                u.label(Caption::new("按住 Shift 连选").size(12.).color(SUB));
            });
            u.add_space(5.);
            u.separator();
            u.spacing_mut().item_spacing.y = 2.;
            Scroller::vertical()
                .id_salt("pdf-replace-review-list")
                .max_height((screen.height() - 220.).clamp(80., 389.))
                .show_rows(u, 44., results.hits.len(), |u, rows| {
                    for i in rows {
                        let h = &results.hits[i];
                        let (r, _) =
                            u.allocate_exact_size(vec2(width - 10., 44.), Interaction::hover());
                        let check = Rect::from_min_size(r.min, vec2(92., 44.));
                        let mut box_ui = strip(u, check, ("pdf-review-check", i));
                        let mut yes = self.mask[i];
                        let mut clicked = false;
                        box_ui.add_enabled_ui(h.editable(), |ui| {
                            let title = format!("第 {} 页", h.page + 1);
                            clicked = ui
                                .checkbox(&mut yes, Caption::new(title).size(12.5))
                                .changed();
                        });
                        let body = Rect::from_min_max(
                            pos2(check.right(), r.top()),
                            pos2(r.right() - 49., r.bottom()),
                        );
                        let p = u.painter().with_clip_rect(body);
                        if let Some((old, new)) = preview(h, replacement, body.width()) {
                            let row = hit(u, body, ("pdf-review-context", i));
                            clicked |= row.clicked();
                            if row.hovered() {
                                p.rect_filled(body, 4, HOVER);
                            }
                            label(
                                &p,
                                body.left_top() + vec2(1., 12.),
                                Align2::LEFT_CENTER,
                                old,
                                font(12.5),
                                TEXT,
                            );
                            label(
                                &p,
                                body.left_bottom() + vec2(1., -12.),
                                Align2::LEFT_CENTER,
                                new,
                                font(12.5),
                                if self.mask[i] { GREEN } else { SUB },
                            );
                        } else {
                            label(
                                &p,
                                body.left_center(),
                                Align2::LEFT_CENTER,
                                "只读内容，仅可定位",
                                font(12.5),
                                SUB,
                            );
                        }
                        if clicked && h.editable() {
                            self.toggle(results, i, u.input(|i| i.modifiers.shift));
                        }
                        let locate =
                            Rect::from_min_size(pos2(r.right() - 44., r.top()), vec2(44., 44.));
                        let mut nav = strip(u, locate, ("pdf-review-nav", i));
                        if choice(&mut nav, "定位", 41., false, true, "返回页面查看匹配位置")
                        {
                            result = Some(Action::Locate(i));
                        }
                    }
                });
            u.separator();
            u.add_space(9.);
            let n = self.mask.iter().filter(|&&v| v).count();
            u.horizontal(|u| {
                u.add_enabled_ui(n != 0, |u| {
                    let title = if replacement.is_empty() {
                        "删除所选"
                    } else {
                        "替换所选"
                    };
                    if action(u, None, title, true) {
                        result = Some(Action::Apply);
                    }
                });
                if action(u, None, "取消", false) {
                    result = Some(Action::Cancel);
                }
                u.label(
                    Caption::new(format!("已选 {n} / {} 处", self.mask.len()))
                        .size(13.)
                        .color(SUB),
                );
            });
        });
        if dialog.should_close() {
            Some(Action::Cancel)
        } else {
            result
        }
    }
}
