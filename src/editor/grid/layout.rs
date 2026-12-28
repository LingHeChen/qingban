//! Viewport geometry and cell text layout. Never decode off-screen rows to
//! find a scroll offset. Authored sizes come from the worksheet index and
//! only auto-sized visible rows contribute to the sparse correction tree.
use super::*;
use qingban::office::sheet::{Format, Vertical};
use std::sync::Arc;

pub(super) fn bounds(sh: &Sheet, at: Coord, rows: Option<&[usize]>) -> (Coord, Coord) {
    let Some(rows) = rows else {
        return sh.merged_bounds(at);
    };
    // Filtered or sorted rows can be non-contiguous. Do not project a
    // vertical span onto unrelated rows or read a hidden anchor.
    let (a, b) = sh.visible_span(filter::mapped(Some(rows), at));
    ((at.0, a), (at.0, b))
}

#[derive(Default)]
pub(super) struct Measured {
    key: Option<(usize, u64, u32, bool)>,
    projected: Option<Arc<Vec<usize>>>,
    deltas: HashMap<usize, f64>,
}

impl Measured {
    pub(super) fn prepare(&mut self, sh: &Sheet, v: &View, rows: &Option<Arc<Vec<usize>>>) {
        let key = (v.index, v.revision, v.zoom.to_bits(), sh.complete());
        let same_view = match (&self.projected, rows) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if self.key != Some(key) || !same_view {
            self.key = Some(key);
            self.projected = rows.clone();
            self.deltas.clear();
        }
    }
    fn before(&self, mut index: usize) -> f64 {
        let mut sum = 0.;
        if !self.deltas.is_empty() {
            while index > 0 {
                sum += self.deltas.get(&index).copied().unwrap_or(0.);
                index &= index - 1;
            }
        }
        sum
    }
    pub(super) fn add(&mut self, row: usize, delta: f32) {
        let mut i = row + 1;
        while i <= ROWS {
            *self.deltas.entry(i).or_default() += f64::from(delta);
            i += i & i.wrapping_neg();
        }
    }
}

pub(super) struct Axis<'a> {
    sheet: &'a Sheet,
    measured: &'a Measured,
    scale: f64,
    default: f32,
    custom: bool,
}
impl<'a> Axis<'a> {
    pub(super) fn new(sheet: &'a Sheet, measured: &'a Measured, zoom: f32) -> Self {
        Self {
            sheet,
            measured,
            scale: f64::from(zoom) * (96. / 72.),
            default: sheet.default_row_height().unwrap_or(23.25),
            custom: measured.projected.is_none() && sheet.has_custom_heights(),
        }
    }
    pub(super) fn top(&self, row: usize) -> f64 {
        let points = if self.custom {
            self.sheet.row_top(row, self.default)
        } else {
            row as f64 * f64::from(self.default)
        };
        points * self.scale + self.measured.before(row)
    }
    pub(super) fn height(&self, r: usize) -> f32 {
        (self.top(r + 1) - self.top(r)) as f32
    }
    pub(super) fn row(&self, y: f64, count: usize) -> usize {
        if !self.custom && self.measured.deltas.is_empty() {
            return ((y / (f64::from(self.default) * self.scale)) as usize).min(count);
        }
        let (mut lo, mut hi) = (0, count);
        while lo < hi {
            let m = (lo + hi) / 2;
            if self.top(m + 1) <= y {
                lo = m + 1;
            } else {
                hi = m;
            }
        }
        lo
    }
    // A fixed worksheet height wins. In projected views we learn the
    // physical size as each visible row is visited, without scanning the map.
    pub(super) fn adjustment(&self, row: usize, physical: usize, needed: f32) -> Option<f32> {
        if needed <= 0. && self.measured.projected.is_none() {
            return None;
        }
        let old = self.height(row);
        let target = match self.sheet.custom_row_height(physical) {
            Some(h) => h * self.scale as f32,
            None => old.max(needed.min(409.5 * self.scale as f32)),
        };
        ((target - old).abs() > 0.05).then_some(target - old)
    }
}

pub(super) struct CellText<'a> {
    pub value: &'a str,
    pub format: Format,
    pub numeric: bool,
    pub color: Ink,
    pub zoom: f32,
}
impl CellText<'_> {
    pub(super) fn paint(&self, ui: &Pane, p: &Brush, rect: Rect) -> (bool, f32) {
        let f = self.format;
        let z = self.zoom;
        let inset = (2.5 * z).min(rect.width() * 0.2);
        let inner = rect.shrink2(vec2(inset, z.min(rect.height() * 0.2)));
        let brush = p.with_clip_rect(inner);
        let align = edit::align(f.align.unwrap_or(if self.numeric {
            Justify::Right
        } else {
            Justify::Left
        }));
        let width = inner.width().max(1.);
        let size = f.size * (96. / 72.) * z;
        let multiline = !self.numeric && (f.wrap || self.value.contains(['\n', '\r']));
        // Bound shaping work for arbitrarily large imported text, leaving the
        // source, formula bar and clipboard untouched.
        let preview = truncate(self.value, if multiline { 8192 } else { 512 });
        let mut overflow = preview.len() != self.value.len();
        let normalized = if preview.contains('\r') {
            preview.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            preview
        };
        let layout = |text: &str, px: f32| {
            let mut job = AttributedText::default();
            if f.wrap && !self.numeric {
                job.width = width;
            }
            job.append(
                text,
                TextFormat {
                    font_id: Typeface {
                        family: f.font,
                        bold: f.bold,
                        ..font(px)
                    },
                    italics: f.italic,
                    underline: if f.underline {
                        Stroke::new((px / 15.).max(1.), self.color)
                    } else {
                        Stroke::NONE
                    },
                    color: self.color,
                    line_height: Some(1.23 * px),
                    ..Default::default()
                },
            );
            ui.text_system(|ts| {
                ts.layout_paragraph(
                    job,
                    ParagraphFormat {
                        justify: f.justify && f.wrap && !self.numeric,
                        ..Default::default()
                    },
                )
            })
        };
        let mut text = layout(&normalized, size);
        if self.numeric && text.size().x > width {
            let fit = (size * (width - 1.) / text.size().x).max(size * 0.74);
            text = layout(&normalized, fit);
            if text.size().x > width || overflow {
                text = layout("###", fit);
                overflow = true;
            }
        }
        let extent = text.size();
        let remaining = (inner.height() - extent.y).max(0.);
        let y = match f.vertical {
            Vertical::Top => 0.,
            Vertical::Center => remaining * 0.5,
            Vertical::Bottom => remaining,
        };
        // Align each line separately. Clip overflowing text from its trailing
        // edge so even a long centered field keeps its first character.
        if text.rows.len() > 1
            && align != Align::Min
            && let Some(lines) = Arc::get_mut(&mut text)
        {
            lines.position_rows(&[], width, align, None);
        }
        let x = align.offset((inner.width() - extent.x).max(0.));
        brush.paragraph(inner.min + vec2(x, y), text);
        overflow |= extent.x > inner.width() + 0.1 || extent.y > inner.height() + 0.1;
        (
            overflow,
            if multiline {
                (extent.y + 2. * z).ceil()
            } else {
                0.
            },
        )
    }
}
