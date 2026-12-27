//! A projection is a view, not workbook data. Freeze the picked physical rows
//! as ordinary Excel references only on explicit request.
use super::*;

pub(super) struct Pick {
    span: Range<usize>,
    source: String,
    replacement: Option<String>,
    reason: &'static str,
}

fn area(lo: Coord, hi: Coord) -> String {
    if lo == hi {
        address(lo)
    } else {
        format!("{}:{}", address(lo), address(hi))
    }
}

fn split(rows: &[usize], left: usize, right: usize) -> Option<String> {
    let mut ranges = Vec::new();
    let mut first = rows[0];
    let mut last = first;
    for &row in &rows[1..] {
        if row != last + 1 {
            ranges.push(area((first, left), (last, right)));
            if ranges.len() >= 128 {
                return None;
            }
            first = row;
        }
        last = row;
    }
    ranges.push(area((first, left), (last, right)));
    Some(ranges.join(","))
}

fn supported(s: &str, span: &Range<usize>) -> bool {
    let Some(before) = s[..span.start].trim_end().strip_suffix('(') else {
        return false;
    };
    let name = before
        .trim_end()
        .rsplit(|c| !word(c))
        .next()
        .unwrap_or_default();
    let rest = s[span.end..].trim_start();
    (rest.is_empty() || rest.starts_with(')'))
        && ["SUM", "AVERAGE", "COUNT", "MAX", "MIN", "PRODUCT"]
            .iter()
            .any(|f| name.eq_ignore_ascii_case(f))
}

impl Assistant {
    pub(super) fn picked(
        &mut self,
        s: &str,
        span: Range<usize>,
        start: Coord,
        to: Coord,
        rows: Option<&[usize]>,
    ) -> Option<String> {
        self.filtered = None;
        let (mut lo, mut hi) = Area::bounds(start, to);
        if let Some(rows) = rows {
            let mut selected = rows.get(lo.0..=hi.0)?.to_vec();
            selected.sort_unstable();
            lo.0 = selected[0];
            hi.0 = *selected.last()?;
            if hi.0 - lo.0 + 1 != selected.len() {
                let text = area(lo, hi);
                let allowed = supported(s, &span);
                let replacement = if allowed {
                    split(&selected, lo.1, hi.1)
                } else {
                    None
                };
                let mut source = s.to_owned();
                source.replace_range(span.clone(), &text);
                self.filtered = Some(Pick {
                    span: span.start..span.start + text.len(),
                    source,
                    replacement,
                    reason: if allowed {
                        "可见区域超过 128 段，请缩小选区"
                    } else {
                        "仅支持将单个区域作为 SUM、AVERAGE、COUNT、MIN、MAX 或 PRODUCT 的参数拆分"
                    },
                });
                return Some(text);
            }
        }
        Some(area(lo, hi))
    }

    pub(in crate::editor::grid) fn warning_width(&self) -> f32 {
        match &self.filtered {
            Some(p) if p.replacement.is_some() => 172.,
            Some(_) => 90.,
            None => 0.,
        }
    }
}

pub(in crate::editor::grid) fn warning(ui: &mut Pane, r: Rect, sh: &mut Sheet, v: &mut View) {
    let at = v.grid.physical(v.grid.at);
    let a = &v.grid.assistant;
    let (Some(id), Some(pick)) = (a.owner, a.filtered.as_ref()) else {
        return;
    };
    let input = sh.input(at);
    // Typing a closing parenthesis after a manual `=SUM(` must not dismiss the warning.
    let span = pick.span.clone();
    if !v.grid.projected()
        || input.get(..span.end) != pick.source.get(..span.end)
        || input[span.end..]
            .chars()
            .next()
            .is_some_and(|c| word(c) || c == ':' || c == '$')
    {
        v.grid.assistant.filtered = None;
        return;
    }
    let can_split = supported(&input, &span);
    let width = if can_split { a.warning_width() } else { 90. };
    let rect = Rect::from_min_size(
        r.right_center() - vec2(40. + width, 13.),
        vec2(width - 5., 26.),
    );
    let p = ui.painter();
    p.rect_filled(rect, 5, rgb(0xfff1dc));
    label(
        p,
        rect.left_center() + vec2(7., 0.),
        Align2::LEFT_CENTER,
        "含未选行",
        heavy(13.),
        rgb(0x984502),
    );
    let Some(value) = pick.replacement.as_ref().filter(|_| can_split) else {
        ui.interact(rect, ui.id().with("range-warning"), Interaction::hover())
            .on_hover_text(format!(
                "连续引用还包括筛选隐藏或排序后未选中的行。{}",
                if can_split {
                    pick.reason
                } else {
                    "当前公式不能安全拆分为多个区域"
                }
            ));
        return;
    };
    let btn = Rect::from_min_size(rect.right_top() - vec2(91., 0.), vec2(91., 26.));
    let response = hit(ui, btn, "visible-only")
        .on_hover_text("仅引用本次拖选的可见行，之后重新筛选不会改变引用");
    if response.hovered() {
        ui.painter().rect_filled(btn, 5, MINT);
    }
    label(
        ui.painter(),
        btn.center(),
        Align2::CENTER_CENTER,
        "仅可见行",
        heavy(13.),
        GREEN,
    );
    if response.is_pointer_button_down_on() {
        ui.memory_mut(|m| m.request_focus(id));
    }
    if response.clicked() {
        let mut source = input.into_owned();
        replace(ui, id, &mut source, pick.span.clone(), value, 0);
        v.grid.assistant.refs = references(&source);
        v.grid.assistant.filtered = None;
        prepare::text(v, sh, source);
    }
}

#[test]
fn assistant_sorted_visible_ranges() {
    let mut a = Assistant::default();
    let rows = [7, 2, 3, 5];
    assert_eq!(
        a.picked("=SUM()", 5..5, (3, 1), (0, 2), Some(&rows))
            .as_deref(),
        Some("B3:C8")
    );
    assert_eq!(
        a.filtered.as_ref().unwrap().replacement.as_deref(),
        Some("B3:C4,B6:C6,B8:C8")
    );
    a.picked("=SUM()", 5..5, (1, 1), (2, 1), Some(&rows));
    assert!(a.filtered.is_none());
    a.picked("=SUMIF()", 7..7, (0, 1), (3, 1), Some(&rows));
    assert!(a.filtered.as_ref().unwrap().replacement.is_none());
    let sparse: Vec<_> = (0..129).map(|i| i * 2).collect();
    assert!(split(&sparse[..128], 1, 1).is_some());
    assert!(split(&sparse, 1, 1).is_none());
}
