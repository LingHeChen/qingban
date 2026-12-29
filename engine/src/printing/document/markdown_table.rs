//! One background per physical table fragment. A new page gets a fresh
//! outline, but a split row retains its original band colour.
use super::*;
use crate::office::slides::Shape;

#[derive(Default)]
pub(super) struct Cursor {
    slot: Option<(usize, usize)>,
    row: usize,
}

#[derive(Clone)]
pub(super) struct Grid {
    columns: Vec<f32>,
    rows: Vec<(f32, Option<u32>)>,
}

impl Cursor {
    pub(super) fn place(
        &mut self,
        doc: &mut Document,
        rect: [f32; 4],
        layout: &TableRow,
        first: bool,
    ) {
        let number = doc.0.len() - 1;
        let page = &mut doc.0[number];
        if first {
            self.row += 1;
        }
        let fill = match self.row {
            1 => Some(0xecf5f2),
            n if n % 2 == 1 => Some(0xf8fafb),
            _ => None,
        };
        if let Some((p, slot)) = self.slot
            && p == number
            && let Placed {
                rect: bounds,
                content: Ink::MarkdownGrid(grid),
            } = &mut page[slot]
        {
            grid.rows.push((rect[3], fill));
            bounds[3] += rect[3];
            return;
        }
        self.slot = Some((number, page.len()));
        page.push(Placed {
            rect,
            content: Ink::MarkdownGrid(Box::new(Grid {
                columns: layout.columns.iter().skip(1).map(|c| c.x).collect(),
                rows: vec![(rect[3], fill)],
            })),
        });
    }
}

impl Grid {
    pub(super) fn draw(&self, out: &mut Writer, rect: [f32; 4]) {
        let [x, y, w, h] = rect;
        let radius = 6_f32.min(self.columns.first().copied().unwrap_or(w) * 0.5);
        let mut top = y;
        for (i, &(height, fill)) in self.rows.iter().enumerate() {
            let first = i == 0;
            let last = i + 1 == self.rows.len();
            if let Some(color) = fill {
                let band = [x, top, w, height];
                if first || last {
                    let mut shape = Shape::textbox(0., 0., 1., 1., "");
                    shape.fill = Some(color);
                    rounded::corners(
                        &mut shape,
                        [w, height],
                        if first { radius } else { 0. },
                        if last { radius } else { 0. },
                    );
                    slides::vector(out, &shape, band, 1.);
                } else {
                    out.geom(0, band, color);
                }
            }
            if !first {
                out.geom(0, [x, top - 0.25, w, 0.5], 0xd7e2e0);
            }
            top += height;
        }
        for col in &self.columns {
            out.geom(0, [x + col - 0.25, y, 0.5, h], 0xd7e2e0);
        }
        rounded::outline(out, rect, radius, 0xbdcdca, 0.7);
    }
}
