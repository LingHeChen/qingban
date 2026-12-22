//! BIFF8 embedded charts and chart sheets. Only a bounded local cell
//! reference may be followed. External references are never copied or
//! opened; use the BIFF SERIESDATA cache when it is present.
use super::*;
use crate::office::{
    self,
    drawingml::Store,
    formula::Calc,
    sheet::{Book, SheetDrawing},
    slides::{Chart, ChartGrouping, ChartKind, ChartSeries, Graphic, Legend, chart_range},
};
use std::{cell::RefCell, collections::HashMap, sync::atomic::AtomicBool};

#[derive(Default)]
pub(super) struct Pending {
    sheets: RefCell<BTreeMap<String, Vec<Embedded>>>,
    points: Cell<usize>,
}
pub(super) struct Embedded {
    at: Coord,
    offset: [f32; 2],
    size: [f32; 2],
    model: Chart,
}
pub(super) fn anchor(data: &[u8]) -> Option<(Coord, [f32; 2])> {
    // OfficeArt records may straddle several MSODRAWING/CONTINUE records.
    // Locate a complete, fixed-size ClientAnchor, then check each field.
    let pos = data
        .windows(8)
        .rposition(|w| w == [0, 0, 0x10, 0xf0, 18, 0, 0, 0])?
        + 8;
    let a = data.get(pos..pos + 18)?;
    let (row, col) = (word(a, 6).ok()?, word(a, 2).ok()?);
    let (x, y) = (word(a, 4).ok()?, word(a, 8).ok()?);
    if col >= 256 || x > 1024 || y > 256 {
        return None;
    }
    Some(((row, col), [x as f32 * 48. / 1024., y as f32 * 15. / 256.]))
}
fn local(b: &[u8], ctx: &ContextData, name: &str) -> Option<String> {
    let payload = b.get(8..8 + word(b, 6).ok()?)?;
    let token = *payload.first()?;
    if !matches!(token, 0x24 | 0x25 | 0x3a | 0x3b | 0x44 | 0x45 | 0x5a | 0x5b) {
        return None;
    }
    let formula = formula::decode(payload, (0, 0), ctx.links)?;
    let value = if formula.contains('!') {
        formula
    } else {
        format!("'{}'!{}", name.replace('\'', "''"), formula)
    };
    chart_range(&value)?;
    Some(value)
}
struct Series {
    data: ChartSeries,
    group: usize,
    categories: Vec<String>,
}
impl Series {
    fn cache(&mut self, dim: usize, r: usize, number: Option<f64>, text: Option<String>) {
        if r >= self.data.values.len() {
            return;
        }
        match dim {
            1 => self.data.values[r] = number,
            2 => {
                self.data.x.resize(self.data.values.len(), None);
                self.data.x[r] = number;
                self.categories
                    .resize_with(self.data.values.len(), String::new);
                self.categories[r] = text
                    .or_else(|| number.map(|v| v.to_string()))
                    .unwrap_or_default();
            }
            3 => {
                self.data.sizes.resize(self.data.values.len(), None);
                self.data.sizes[r] = number;
            }
            _ => {}
        }
    }
}

pub(super) fn read(
    mut records: Records,
    ctx: &ContextData,
    name: &str,
    position: Option<(Coord, [f32; 2])>,
) -> Result<Embedded> {
    use ChartKind::*;
    let mut size = [372., 222.];
    let mut chart = Chart::new(Column);
    chart.title.clear();
    chart.categories.clear();
    chart.series.clear();
    chart.legend = Legend::None;
    let mut series = Vec::new();
    let mut current = None;
    let mut depth = 0usize;
    let mut dim = 0;
    let mut caption = None;
    let mut roles = Vec::new();
    let mut total = 0;
    loop {
        let (kind, b) = records.read()?;
        ctx.progress.check()?;
        match kind {
            0xa => break,
            0x809 => bail!("图表子流嵌套错误"),
            0x1002 => {
                let w = dword(b, 8)? as i32 as f32 / 65536.;
                let h = dword(b, 12)? as i32 as f32 / 65536.;
                if (1.0..=16384.).contains(&w) && (1.0..=16384.).contains(&h) {
                    size = [w, h];
                }
            }
            0x1033 => depth += 1,
            0x1034 => {
                depth = depth.saturating_sub(1);
                if current == Some(depth) {
                    current = None;
                }
            }
            0x1003 => {
                let n = word(b, 6)?.max(1);
                total += n;
                ensure!(
                    n <= 16384 && series.len() < 128 && total <= 65536,
                    "图表数据过多"
                );
                let data =
                    ChartSeries::new(Column, "", chart.palette_color(series.len()), vec![None; n]);
                current = Some(depth);
                series.push(Series {
                    data,
                    group: 0,
                    categories: vec![],
                });
            }
            0x1051 if current.is_some() && byte(b, 1)? == 2 => {
                if let Some(&slot) = [0, 2, 1, 3].get(usize::from(byte(b, 0)?)) {
                    series.last_mut().unwrap().data.references[slot] = local(b, ctx, name);
                }
            }
            0x1045 if current.is_some() => series.last_mut().unwrap().group = word(b, 0)?,
            0x100d => {
                let s = string(b, 2, true)?;
                if current.is_some() {
                    series.last_mut().unwrap().data.name = s;
                } else {
                    caption = Some(s);
                }
            }
            0x1025 => caption = None,
            0x1027 => {
                if let Some(text) = caption.take() {
                    match word(b, 0)? {
                        1 => chart.title = text,
                        2 => chart.y_axis.title = text,
                        3 => chart.x_axis.title = text,
                        _ => {}
                    }
                }
            }
            0x1015 => {
                chart.legend = match byte(b, 16)? {
                    0 => Legend::Bottom,
                    1 => Legend::Top,
                    2 => Legend::Left,
                    _ => Legend::Right,
                }
            }
            0x1017..=0x101b | 0x103e..=0x1040 => {
                let (family, flags) = match kind {
                    0x1017 => {
                        chart.gap = (word(b, 2)? as f32).clamp(0., 500.);
                        chart.overlap = -(word(b, 0)? as i16 as f32).clamp(-100., 100.);
                        let f = word(b, 4)?;
                        (if f & 1 == 0 { Column } else { Bar }, f >> 1)
                    }
                    0x1018 => (Line, word(b, 0)?),
                    0x1019 => {
                        chart.start_angle = word(b, 0)? as f32 % 360.;
                        let hole = word(b, 2)?;
                        if hole > 0 {
                            chart.hole = (hole as f32).clamp(10., 90.);
                        }
                        (if hole == 0 { Pie } else { Doughnut }, 0)
                    }
                    0x101a => (Area, word(b, 0)?),
                    0x101b => (
                        if word(b, 4)? & 1 == 1 {
                            Bubble
                        } else {
                            Scatter
                        },
                        0,
                    ),
                    0x103e | 0x1040 => (Radar, 0),
                    _ => (Surface, 0),
                };
                let group = if flags & 2 != 0 {
                    ChartGrouping::Percent
                } else if flags & 1 != 0 {
                    ChartGrouping::Stacked
                } else {
                    ChartGrouping::Clustered
                };
                roles.push((family, group));
            }
            // SIIndex chooses the cache dimension. The BIFF column number
            // is the series index, independent of worksheet coordinates.
            0x1065 => dim = word(b, 0)?,
            0x203..=0x205 if dim != 0 => {
                let (row, col) = (word(b, 0)?, word(b, 2)?);
                if let Some(s) = series.get_mut(col) {
                    let number = match kind {
                        0x203 => Some(number(b, 6)?),
                        0x205 if byte(b, 7)? == 0 => Some(f64::from(byte(b, 6)?)),
                        _ => None,
                    };
                    let text = if kind == 0x204 {
                        Some(string(b, 6, false)?)
                    } else {
                        None
                    };
                    s.cache(dim, row, number, text);
                }
            }
            _ => {}
        }
    }
    let &(first, _) = roles.first().context("图表类型不受支持")?;
    ensure!(!series.is_empty(), "图表缺少数据系列");
    for (i, mut item) in series.into_iter().enumerate() {
        let (family, mode) = roles.get(item.group).copied().unwrap_or(roles[0]);
        let s = &mut item.data;
        s.kind = family;
        s.grouping = mode;
        s.marker = matches!(family, Scatter | Line | Radar);
        s.line = family != Scatter;
        s.vary = family.pie();
        if !family.xy() {
            if i == 0 {
                chart.categories = item.categories;
            }
            s.x.clear();
        }
        chart.series.push(item.data);
    }
    chart.kind = if chart.series.iter().any(|s| s.kind != first) {
        Combo
    } else {
        first
    };
    let (at, offset) = position.unwrap_or_default();
    Ok(Embedded {
        at,
        offset,
        size,
        model: chart,
    })
}

fn resolve(chart: &mut Chart, book: &Book, reader: &Reader) -> Result<()> {
    let stop = AtomicBool::new(false);
    for (j, s) in chart.series.iter_mut().enumerate() {
        for (k, reference) in s.references.iter().enumerate() {
            let Some((tab, a, b)) = reference.as_deref().and_then(chart_range) else {
                continue;
            };
            let Some(sh) = book
                .sheets
                .iter()
                .find(|sh| sh.name.eq_ignore_ascii_case(&tab) && !sh.chart_sheet())
            else {
                continue;
            };
            if (b.0 + 1 - a.0) * (b.1 + 1 - a.1) > s.values.len() && k != 0 {
                continue;
            }
            if sh.paged() && !sh.ready(b.0) {
                continue;
            }
            sh.prepare(a.0..b.0 + 1, &stop)?;
            let cells = (a.0..=b.0).flat_map(|r| (a.1..=b.1).map(move |col| (r, col)));
            let mut calc = Calc::for_view(sh);
            match k {
                0 => s.name = calc.display(a),
                1 if !s.kind.xy() => {
                    if j == 0 {
                        chart.categories = cells.map(|at| calc.display(at)).collect();
                    }
                }
                1..=3 => {
                    let values = match k {
                        1 => &mut s.x,
                        2 => &mut s.values,
                        _ => &mut s.sizes,
                    };
                    for (i, at) in cells.enumerate() {
                        if i % 512 == 0 {
                            reader.progress.check()?;
                        }
                        let v = calc.number(at).ok().or_else(|| sh.cached(at)?.parse().ok());
                        if values.len() <= i {
                            values.resize(i + 1, None);
                        }
                        if let Some(n) = v.filter(|n| n.is_finite() && n.abs() <= 1e100) {
                            values[i] = Some(n);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
impl Pending {
    pub(super) fn push(&self, path: &str, item: Embedded) -> Result<()> {
        let n = self.points.get()
            + item
                .model
                .series
                .iter()
                .map(|s| s.values.len())
                .sum::<usize>();
        ensure!(n <= 512 * 1024, "旧版工作簿图表数据过多");
        self.points.set(n);
        let mut sheets = self.sheets.borrow_mut();
        let charts = sheets.entry(path.to_owned()).or_default();
        ensure!(charts.len() < 512, "工作表图表过多");
        charts.push(item);
        Ok(())
    }
    pub(super) fn attach(self, bytes: Vec<u8>, reader: &mut Reader) -> Result<Vec<u8>> {
        let sheets = self.sheets.into_inner();
        if sheets.is_empty() {
            return Ok(bytes);
        }
        // Re-open only the converted local package. Its sheet XML stays
        // compressed; the second pass writes just the new DrawingML parts.
        let pkg = Package::workbook(bytes)?;
        let book = Book::read(pkg.clone())?;
        let mut changes = Changes::new();
        let mut types = pkg.xml(TYPES)?;
        for (owner, objects) in sheets {
            let mut charts = vec![];
            for mut obj in objects {
                reader.progress.check()?;
                resolve(&mut obj.model, &book, reader)?;
                if obj
                    .model
                    .series
                    .iter()
                    .all(|s| s.values.iter().all(Option::is_none))
                {
                    reader.warn("部分图表无可用数值");
                    // As with an empty imported OOXML chart, keep an
                    // editable frame without inventing numeric points.
                    obj.model.imported_empty = true;
                }
                charts.push(SheetDrawing::new(
                    obj.at,
                    obj.offset,
                    obj.size,
                    Graphic::chart(obj.model),
                )?);
            }
            let mut refs = office::new_rels();
            office::sheet::import_charts(
                &mut Store {
                    pkg: &pkg,
                    owner: &owner,
                    refs: &mut refs,
                    types: &mut types,
                    changes: &mut changes,
                    owners: &HashMap::new(),
                },
                owner.starts_with("xl/chartsheets/"),
                charts,
            )?;
            changes.insert(office::rel_path(&owner), refs.into_bytes());
        }
        changes.insert(TYPES.into(), types.into_bytes());
        pkg.save(changes)
    }
}
