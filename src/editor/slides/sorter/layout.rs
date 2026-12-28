//! The rail and the sorter share one coordinate model. Positions are
//! calculated in constant time per visible slide, also during edge scrolling.
use super::*;

pub(super) struct LayoutGrid {
    pub rail: bool,
    pub width: f32,
    pub preview: Delta,
    pub columns: usize,
    pub step: f32,
    pub bands: Vec<Band>,
    pub height: f32,
    pub header: f32,
    gutter: f32,
}

pub(super) struct Band {
    pub section: Option<usize>,
    pub pages: std::ops::Range<usize>,
    pub top: f32,
    pub end: f32,
    pub folded: bool,
}

pub(super) struct DropTarget {
    pub slot: usize,
    pub section: Option<usize>,
    pub marker: [Location; 2],
}

impl LayoutGrid {
    pub fn new(ui: &Pane, d: &Deck, v: &View, rail: bool) -> Self {
        let width = (ui.max_rect().width() - if rail { 1. } else { 7. }).max(60.);
        let ratio = d.height / d.width;
        let gutter = if rail {
            ui.spacing().item_spacing.y
        } else {
            18.
        };
        let desired = (220. * v.zoom).max(105.);
        let columns = if rail {
            1
        } else {
            ((width + gutter) / (desired + gutter)).round().max(1.) as usize
        };
        let w = if rail {
            width - 27.
        } else {
            (width + gutter) / columns as f32 - gutter
        };
        let preview = vec2(w, w * ratio);
        let step = preview.y + if rail { 14. } else { 28. } + gutter;
        let header = if d.sections().is_empty() {
            0.
        } else if rail {
            33.
        } else {
            39.
        };
        let mut y = 6.;
        let mut bands = Vec::with_capacity(d.sections().len().max(1));
        let mut push = |section, pages: std::ops::Range<usize>, folded| {
            let top = y;
            let rows = if folded {
                0
            } else {
                pages.len().div_ceil(columns)
            };
            y += header + step * rows as f32;
            bands.push(Band {
                section,
                pages,
                top,
                end: y,
                folded,
            });
        };
        if d.sections().is_empty() {
            push(None, 0..d.slides.len(), false);
        } else {
            for (i, section) in d.sections().iter().enumerate() {
                push(
                    Some(i),
                    section.pages.clone(),
                    v.objects.sorter.folded.contains(&section.id),
                );
            }
        }
        Self {
            rail,
            width,
            preview,
            columns,
            step,
            bands,
            height: y,
            header,
            gutter,
        }
    }

    pub fn band(&self, page: usize) -> usize {
        self.bands
            .partition_point(|b| b.pages.end <= page)
            .min(self.bands.len() - 1)
    }

    pub fn heading(&self, origin: Location, group: &Band) -> Rect {
        Rect::from_min_size(
            origin + vec2(0., group.top),
            vec2(self.width, self.header - 4.),
        )
    }

    pub fn tile(&self, origin: Location, group: &Band, page: usize) -> Rect {
        let i = page - group.pages.start;
        let x = (i % self.columns) as f32 * (self.preview.x + self.gutter);
        let y = group.top + self.header + (i / self.columns) as f32 * self.step;
        let w = if self.rail {
            self.width
        } else {
            self.preview.x
        };
        Rect::from_min_size(origin + vec2(x, y), vec2(w, self.step - self.gutter))
    }

    pub fn range(&self, group: &Band, viewport: Rect) -> std::ops::Range<usize> {
        let offset = group.top + self.header;
        let page = |row: usize| (group.pages.start + row * self.columns).min(group.pages.end);
        let first = ((viewport.top() - offset) / self.step).floor() as usize;
        let end = ((viewport.bottom() - offset) / self.step).ceil() as usize;
        page(first)..page(end)
    }

    pub fn target(&self, origin: Location, pointer: Location) -> DropTarget {
        let p = pointer - origin;
        let idx = self
            .bands
            .partition_point(|g| g.end <= p.y)
            .min(self.bands.len() - 1);
        let band = &self.bands[idx];
        let top = band.top + self.header;
        let selected = |i, a, b| DropTarget {
            section: band.section,
            slot: band.pages.start + i,
            marker: [origin + a, origin + b],
        };
        if p.y < top || band.folded || band.pages.is_empty() {
            let y = top - 3.;
            return selected(0, vec2(0., y), vec2(self.width, y));
        }
        if self.rail {
            let i = (((p.y - top) / self.step).round() as usize).min(band.pages.len());
            let y = top + i as f32 * self.step - self.gutter * 0.5;
            return selected(i, vec2(0., y), vec2(self.width, y));
        }
        let stride = self.preview.x + self.gutter;
        let row = (((p.y - top) / self.step) as usize).min((band.pages.len() - 1) / self.columns);
        let start = row * self.columns;
        let col = if p.y > band.end {
            self.columns
        } else {
            ((p.x + self.gutter * 0.5) / stride).round() as usize
        };
        let limit = (band.pages.len() - start).min(self.columns);
        let col = col.min(limit);
        let x = (col as f32 * stride - self.gutter * 0.5).clamp(1., self.width - 1.);
        let y = top + row as f32 * self.step;
        selected(start + col, vec2(x, y), vec2(x, y + self.preview.y))
    }

    /// Up and Down keep the column where possible, including on the short
    /// final row of a section. Skip headers with no visible slides.
    pub fn vertical(&self, page: usize, down: bool) -> usize {
        let index = self.band(page);
        let b = &self.bands[index];
        let row = (page - b.pages.start) / self.columns;
        let col = (page - b.pages.start) % self.columns;
        if down {
            if !b.folded && b.pages.start + (row + 1) * self.columns < b.pages.end {
                return (page + self.columns).min(b.pages.end - 1);
            }
            if let Some(next) = self.bands[index + 1..]
                .iter()
                .find(|b| !b.folded && !b.pages.is_empty())
            {
                return (next.pages.start + col).min(next.pages.end - 1);
            }
        } else {
            if !b.folded && row > 0 {
                return page - self.columns;
            }
            if let Some(prev) = self.bands[..index]
                .iter()
                .rev()
                .find(|b| !b.folded && !b.pages.is_empty())
            {
                let last = prev.pages.start + (prev.pages.len() - 1) / self.columns * self.columns;
                return (last + col).min(prev.pages.end - 1);
            }
        }
        page
    }
}
