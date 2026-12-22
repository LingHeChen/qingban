//! In PowerPoint 97–2003 a table is an OfficeArt group marked with
//! GroupShape.tableProperties (0x039F, TABLEFLAGS.fIsTable). Cell
//! rectangles and border lines have separate records. Only collapse a
//! complete, non-overlapping tiling so ordinary grouped shapes stay intact.
use super::*;
use crate::office::slides::{Anchor, Graphic, Outline, SlideTable, TableSpan};

fn coords(o: &Object) -> Option<[i32; 4]> {
    let [a, b, c, d] = o.anchor?.map(|x| x as i32);
    Some([a.min(c), b.min(d), a.max(c), b.max(d)])
}
impl Canvas<'_, '_> {
    pub(super) fn table(
        &mut self,
        r: Record<'_>,
        transform: Transform,
        rtl: bool,
    ) -> Result<Option<Shape>> {
        let mut cells = Vec::new();
        let mut lines = Vec::new();
        let mut xs = BTreeSet::new();
        let mut ys = BTreeSet::new();
        for record in r.children() {
            self.reader.progress.check()?;
            let record = record?;
            if record.kind != 0xf004 {
                return Ok(None);
            }
            let obj = Object::read(record, &self.palette)?;
            if obj.flags & 9 != 0 {
                continue;
            }
            let Some([l, t, right, b]) = coords(&obj) else {
                return Ok(None);
            };
            if cells.len() + lines.len() >= 8192 || obj.picture.is_some() {
                return Ok(None);
            }
            match obj.preset {
                1 | 202 if right > l && b > t => {
                    xs.extend([l, right]);
                    ys.extend([t, b]);
                    cells.push((obj, [l, t, right, b]));
                }
                20 => {
                    if !obj.no_line {
                        lines.push((obj, [l, t, right, b]));
                    }
                }
                _ => return Ok(None),
            }
        }
        if cells.is_empty() {
            return Ok(None);
        }
        let x = xs.into_iter().collect::<Vec<_>>();
        let y = ys.into_iter().collect::<Vec<_>>();
        let (rows, cols) = (y.len() - 1, x.len() - 1);
        if rows * cols > 8192 {
            return Ok(None);
        }
        let Ok(mut table) = SlideTable::new(rows, cols) else {
            return Ok(None);
        };
        let dims = |values: &[i32], scale: f32| {
            values
                .windows(2)
                .map(|pair| (i64::from(pair[1]) - i64::from(pair[0])) as f32 * scale)
                .collect::<Vec<_>>()
        };
        table.widths = dims(&x, transform.scale[0]);
        table.heights = dims(&y, transform.scale[1]);
        if table
            .widths
            .iter()
            .chain(&table.heights)
            .any(|v| !(0.001..=32000.).contains(v))
        {
            return Ok(None);
        }
        let bounds = transform.rect([x[0], y[0], x[cols], y[rows]].map(|v| v as f32));
        if bounds.iter().any(|v| !v.is_finite() || v.abs() > 100000.) {
            return Ok(None);
        }
        table.rtl = rtl;
        if rtl {
            table.widths.reverse();
        }
        table.header = false;
        table.banded = false;
        for cell in table.cells.iter_mut().flatten() {
            cell.set_fill(None);
            cell.edges = [None; 6];
            cell.body.style = Style::default();
        }
        let mut used = vec![false; rows * cols];
        let mut placements = Vec::new();
        for (obj, [l, t, right, b]) in cells {
            let c = x.binary_search(&l).unwrap();
            let e = x.binary_search(&right).unwrap();
            let row = y.binary_search(&t).unwrap();
            let end = y.binary_search(&b).unwrap();
            let col = if rtl { cols - e } else { c };
            for r in row..end {
                for i in c..e {
                    if std::mem::replace(&mut used[r * cols + i], true) {
                        return Ok(None);
                    }
                }
            }
            if end - row > 1 || e - c > 1 {
                table.merge(TableSpan {
                    row,
                    col,
                    rows: end - row,
                    cols: e - c,
                })?;
            }
            placements.push((row, col, obj));
        }
        if used.contains(&false) {
            return Ok(None);
        }
        let column = |i| if rtl { cols - 1 - i } else { i };
        let mut segments = 0;
        for (obj, [l, t, right, b]) in lines {
            let (Ok(a), Ok(z), Ok(start), Ok(end)) = (
                x.binary_search(&l),
                x.binary_search(&right),
                y.binary_search(&t),
                y.binary_search(&b),
            ) else {
                return Ok(None);
            };
            segments += (z - a) + (end - start);
            if segments > 65536 {
                return Ok(None);
            }
            let pen = Some(Outline {
                color: obj.line_color.unwrap_or(0),
                alpha: 1.,
                width: obj.line_width.unwrap_or(0.75),
                start_arrow: false,
                end_arrow: false,
                dashed: obj.dashed,
            });
            if a == z {
                for row in &mut table.cells[start..end] {
                    if a > 0 {
                        row[column(a - 1)].edges[1] = pen;
                    }
                    if a < cols {
                        row[column(a)].edges[0] = pen;
                    }
                }
            } else if start == end {
                for i in a..z {
                    if start > 0 {
                        table.cells[start - 1][column(i)].edges[3] = pen;
                    }
                    if start < rows {
                        table.cells[start][column(i)].edges[2] = pen;
                    }
                }
            } else {
                let span = table.span_at(start, column(a));
                if span.rows != end - start || span.cols != z - a {
                    return Ok(None);
                }
                let index = if (obj.flags & 64 != 0) ^ (obj.flags & 128 != 0) {
                    5
                } else {
                    4
                };
                table.cells[span.row][span.col].edges[index] = pen;
            }
        }
        // Defer decoding until validation succeeds. Fallback rendering must
        // not spend the text budget twice or consume outline references.
        *self.budget = self
            .budget
            .checked_sub(rows * cols * 1024)
            .context("表格内容过大")?;
        for (row, col, obj) in placements {
            let (label, style) = self.label(&obj)?;
            let cell = &mut table.cells[row][col];
            cell.body.style = style;
            cell.set_text(label);
            cell.set_fill(obj.fill);
            let [dx, dy] = obj.inset;
            cell.margins = [dx, dy, dx, dy];
            cell.anchor = match obj.align {
                1 | 4 => Anchor::Center,
                2 | 5 => Anchor::Bottom,
                _ => Anchor::Top,
            };
        }
        if let Some(color) = table.cells[0][0].body.fill {
            table.accent = color;
        }
        Ok(Some(Shape::from_graphic(bounds, Graphic::Table(table))?))
    }
}
