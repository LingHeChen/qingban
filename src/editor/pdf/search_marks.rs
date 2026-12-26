use super::*;

/// Search geometry is in cropped, rotated page points, like editable items.
pub(super) fn paint(ui: &Pane, paper: Rect, _doc: &Pdf, v: &mut View) {
    // Comparison highlights are transient overlays, never PDF annotations.
    if !v.pdf.comparison.is_empty() {
        if v.find.open
            || v.changed
            || ui.input(|i| i.pointer.primary_down() || i.key_pressed(Key::Escape))
        {
            v.pdf.mark_comparison(Vec::new());
        } else {
            let reveal = std::mem::take(&mut v.pdf.reveal_comparison);
            for (i, &[x, y, w, h]) in v.pdf.comparison.iter().enumerate() {
                let r = Rect::from_min_size(paper.min + vec2(x, y) * v.zoom, vec2(w, h) * v.zoom)
                    .expand(1.)
                    .intersect(paper);
                if i == 0 && reveal {
                    ui.scroll_to_rect(r.expand(24.), None);
                }
                ui.painter().rect_filled(r, 1, rgb(0xffb027).fade(0.46));
            }
        }
    }
    let (hits, cursor, reveal) = v.find.pdf_marks();
    let first = hits.partition_point(|hit| hit.page < v.index);
    for (i, hit) in hits
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, h)| h.page == v.index)
    {
        for (n, &[x, y, w, h]) in hit.rects.iter().enumerate() {
            let r = Rect::from_min_size(paper.min + vec2(x, y) * v.zoom, vec2(w, h) * v.zoom)
                .expand(1.)
                .intersect(paper);
            if i == cursor && reveal && n == 0 {
                v.pdf.editor.reveal = false;
                ui.scroll_to_rect(r.expand(20.), None)
            }
            let fill = if i == cursor {
                rgb(0xff9c1a).fade(0.48)
            } else {
                rgb(0xffde49).fade(0.36)
            };
            ui.painter().rect_filled(r, 1, fill);
        }
    }
}
