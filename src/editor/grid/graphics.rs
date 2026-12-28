use super::*;
use qingban::office::{sheet::SheetDrawing, slides::Graphic};

pub(super) fn insert(sh: &mut Sheet, v: &mut View, choice: graphic::Create) -> Result<()> {
    ensure!(!v.grid.projected(), "请先恢复原始顺序，再插入图形");
    let a = v.grid.active_area();
    let (anchor, data) = if let graphic::Create::Chart(kind) = choice
        && (a.lo != a.hi || v.grid.multiple())
    {
        ensure!(
            !v.grid.multiple(),
            "请选择一个连续区域，首行为系列名称，首列为类别"
        );
        let chart = sh.chart_from_range(a.lo, a.hi, kind)?;
        let at = if a.hi.1 + 6 < COLS {
            (a.lo.0, a.hi.1 + 1)
        } else {
            ((a.hi.0 + 1).min(ROWS - 1), a.lo.1)
        };
        (at, Graphic::chart(chart))
    } else if let graphic::Create::Diagram(layout) = choice
        && (a.lo != a.hi || v.grid.multiple())
    {
        ensure!(!v.grid.multiple(), "请选择一个连续的文字区域");
        let model = sh.diagram_from_range(a.lo, a.hi, layout)?;
        let at = if a.hi.1 + 6 < COLS {
            (a.lo.0, a.hi.1 + 1)
        } else {
            ((a.hi.0 + 1).min(ROWS - 1), a.lo.1)
        };
        (at, Graphic::SmartArt(model))
    } else {
        (v.grid.at, choice.build()?)
    };
    let j = sh.insert_graphic(anchor, data)?;
    v.grid.select(anchor);
    v.jump = true;
    v.graphic
        .open(graphic::Target::Sheet(v.index, j), v.revision);
    v.edit();
    Ok(())
}

pub(super) fn standalone(
    ui: &mut Pane,
    area: Rect,
    sh: &Sheet,
    items: &[SheetDrawing],
    v: &mut View,
) -> String {
    ui.painter().rect_filled(area, 0, PALE);
    let Some(item) = items.first() else {
        label(
            ui.painter(),
            area.center(),
            Align2::CENTER_CENTER,
            sh.drawing_error().unwrap_or("未读取到图表"),
            font(14.),
            SUB,
        );
        return sh.name.clone();
    };
    let [w, h] = item.object.size();
    let cap = area.shrink(20.);
    let scale = (cap.width() / w).min(cap.height() / h).max(0.);
    let rect = Rect::from_center_size(area.center(), vec2(w, h) * scale);
    ui.painter().rect_filled(rect, 0, WHITE);
    graphic::embedded(
        ui,
        v,
        rect,
        graphic::Target::Sheet(v.index, 0),
        &item.object,
    );
    format!("{}      图表工作表", sh.name)
}

// Drawings enlarge the scrollable canvas but never the sheet's data range.
// Keep the estimate O(number of anchors), even on a million-row sheet.
pub(super) fn extent(used: Coord, items: &[SheetDrawing]) -> Coord {
    items.iter().fold(used, |(r, c), d| {
        let (y, x) = d.from;
        let (row, col) = d.to.map(|m| m.0).unwrap_or_else(|| {
            let [w, h] = d.object.size();
            let rows = ((d.offset[1] + h) / 20.).clamp(0., ROWS as f32) as usize;
            let cols = ((d.offset[0] + w) / 34.5).clamp(0., COLS as f32) as usize;
            ((y + rows).min(ROWS - 1), (x + cols).min(COLS - 1))
        });
        (r.max(y).max(row), c.max(x).max(col))
    })
}

pub(super) struct Canvas<'a> {
    pub start: Location,
    pub xs: &'a [f32],
    pub axis: &'a layout::Axis<'a>,
    pub scale: f32,
    pub clip: Rect,
}
impl Canvas<'_> {
    fn at(&self, (r, c): Coord, off: [f32; 2]) -> Location {
        pos2(
            self.start.x + self.xs[c],
            (self.start.y as f64 + self.axis.top(r)) as f32,
        ) + vec2(off[0], off[1]) * self.scale
    }
    pub(super) fn draw(&self, u: &mut Pane, v: &mut View, items: &[SheetDrawing], part: usize) {
        for (i, d) in items.iter().enumerate() {
            let top = self.at(d.from, d.offset);
            let [w, h] = d.object.size();
            let bottom =
                d.to.map(|(at, off)| self.at(at, off))
                    .unwrap_or_else(|| top + vec2(w, h) * self.scale);
            let rect = Rect::from_min_max(top, bottom);
            let clip = self.clip.intersect(rect);
            if !clip.is_positive() {
                continue;
            }
            let mut canvas = sub(u, clip, ("sheet-drawing", part, i));
            graphic::embedded(
                &mut canvas,
                v,
                rect,
                graphic::Target::Sheet(v.index, i),
                &d.object,
            );
        }
    }
}
