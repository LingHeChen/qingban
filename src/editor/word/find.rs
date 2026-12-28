//! Paint the actual matched glyphs, including wrapped lines and successive
//! hits within one paragraph. Reveal only the first row of the active match.
use super::*;
pub(super) fn highlight(ui: &Pane, v: &View, i: usize, out: &FieldResult) -> Option<Rect> {
    let (hits, current) = v.find.word_hits(i);
    let rows = &out.paragraph.rows;
    let mut target = None;
    for (n, &(_, start, end)) in hits.iter().enumerate() {
        let active = current == Some(n);
        let first = rows.partition_point(|r| r.end() <= start);
        for row in rows[first..].iter().take_while(|r| r.start() < end) {
            let x = row.x_for(start.max(row.start()));
            let right = row.x_for(end.min(row.end()));
            let rect = Rect::from_min_size(
                out.paragraph_pos + vec2(x, row.y),
                vec2((right - x).max(2.), row.height),
            );
            if active && target.is_none() {
                target = Some(rect);
            }
            if ui.is_rect_visible(rect) {
                ui.painter().rect_filled(
                    rect,
                    1,
                    if active {
                        rgb(0xffad14).fade(0.48)
                    } else {
                        rgb(0xffdc33).fade(0.28)
                    },
                );
            }
        }
    }
    target
}
