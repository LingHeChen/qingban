//! Anchors live in drawing parts, so discovery never scans sheetData or
//! requires indexing the last row. Unvisited sheets retain their cold state.
use super::*;
use slides::{Chart, ChartKind, Graphic};
use std::sync::OnceLock;
#[cfg(test)]
mod tests;
mod write;
pub(in crate::office) use write::import_charts;
pub(super) use write::{attach, owners, save};

#[derive(Clone)]
pub struct SheetDrawing {
    pub from: Coord,
    /// Insets in typographic points from the beginning of the anchor cell.
    pub offset: [f32; 2],
    pub to: Option<(Coord, [f32; 2])>,
    pub object: DrawingObject,
    moved: bool,
}
impl SheetDrawing {
    pub(in crate::office) fn new(
        from: Coord,
        offset: [f32; 2],
        size: [f32; 2],
        graphic: Graphic,
    ) -> Result<Self> {
        let object = DrawingObject::new(graphic, size)?;
        Ok(Self {
            object,
            from,
            offset,
            to: None,
            moved: true,
        })
    }
}
#[derive(Default)]
struct Source {
    part: Option<String>,
    items: Arc<Vec<SheetDrawing>>,
}
#[derive(Default)]
struct Linked {
    preview: bool,
    versions: Vec<(usize, u64)>,
    items: Arc<Vec<SheetDrawing>>,
}
#[derive(Clone, Default)]
pub(super) struct Layer {
    source: Arc<OnceLock<Result<Source, String>>>,
    changes: Option<Arc<Vec<SheetDrawing>>>,
    refreshed: OnceLock<Arc<Vec<SheetDrawing>>>,
    linked: Arc<std::sync::Mutex<Linked>>,
    revision: OnceLock<u64>,
}
impl Layer {
    pub fn invalidate(&mut self) {
        self.refreshed.take();
        self.revision.take();
    }
    // Only obtain an epoch if a workbook actually has cross-sheet charts.
    // Bulk pastes do not acquire a lock or bump a global counter per cell.
    fn epoch(&self) -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        *self
            .revision
            .get_or_init(|| NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
    pub fn changed(&self) -> bool {
        self.changes.is_some()
    }
}

fn marker(n: Node) -> Option<(Coord, [f32; 2])> {
    let value = |name| child(n, name)?.text()?.trim().parse::<usize>().ok();
    let r = value("row")?;
    let c = value("col")?;
    let off = |name| {
        child(n, name)
            .and_then(|v| v.text()?.trim().parse::<f32>().ok())
            .filter(|f| f.is_finite())
            .unwrap_or(0.)
            / 12700.
    };
    (r < ROWS && c < COLS).then_some(((r, c), [off("colOff"), off("rowOff")]))
}
fn points(n: Node, key: &str) -> Option<f32> {
    number(n, key).map(|v| v / 12700.).filter(|v| v.is_finite())
}
fn frame<'a>(n: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    child(n, "graphicFrame")
        .or_else(|| child(n, "AlternateContent").and_then(|c| desc(c, "graphicFrame")))
}
fn read(sheet: &Sheet) -> Result<Source> {
    let Some(pending) = &sheet.base.pending else {
        return Ok(Source::default());
    };
    let pkg = &pending.pkg;
    let path = &sheet.base.path;
    let rel = rel_path(path);
    // A few OOXML producers vary the case of only the sheet basename
    // between the worksheet and its relationship file.
    let rel = if pkg.archive().index_for_name(&rel).is_some() {
        rel
    } else if let Some((dir, file)) = rel.rsplit_once('/')
        && file.bytes().any(|b| b.is_ascii_uppercase())
    {
        let alt = format!("{dir}/{}", file.to_ascii_lowercase());
        if pkg.archive().index_for_name(&alt).is_none() {
            return Ok(Source::default());
        }
        alt
    } else {
        return Ok(Source::default());
    };
    let refs = pkg.xml(&rel)?;
    let rel_doc = Document::parse(&refs)?;
    let Some(target) = rel_doc
        .root_element()
        .children()
        .find(|n| {
            attr(*n, "TargetMode") != Some("External")
                && attr(*n, "Type").is_some_and(|s| s.ends_with("/drawing"))
        })
        .and_then(|n| attr(n, "Target"))
    else {
        return Ok(Source::default());
    };
    let part = relative(path, target);
    let xml = pkg.xml(&part)?;
    let doc = Document::parse(&xml)?;
    let links = pkg.rels(&part).unwrap_or_default();
    let theme_xml = pkg.xml("xl/theme/theme1.xml").ok();
    let theme = theme_xml.as_deref().and_then(|s| Document::parse(s).ok());
    let mut items = vec![];
    let mut budget = 100_000;
    for (i, a) in doc
        .root_element()
        .children()
        .filter(Node::is_element)
        .enumerate()
    {
        let Some(f) = frame(a) else {
            continue;
        };
        let Some(src) = f
            .descendants()
            .find(|n| tag(*n, "chart") || tag(*n, "relIds"))
        else {
            continue;
        };
        if items.len() >= 512 || budget == 0 {
            break;
        }
        let (from, offset) = if let Some(m) = child(a, "from").and_then(marker) {
            m
        } else if let Some(pos) = child(a, "pos") {
            (
                (0, 0),
                [
                    points(pos, "x").unwrap_or_default(),
                    points(pos, "y").unwrap_or_default(),
                ],
            )
        } else {
            continue;
        };
        let to = child(a, "to").and_then(marker);
        let size = if let Some((end, off)) = to {
            // Only the internal preview aspect ratio needs an estimate.
            // Never initialize a cold worksheet just to save another tab.
            let width = if sheet.initialized() {
                (from.1..end.1)
                    .map(|c| sheet.column_width(c) * 0.75)
                    .sum::<f32>()
            } else {
                end.1.saturating_sub(from.1) as f32 * 106. * 0.75
            } + off[0]
                - offset[0];
            let height = if sheet.initialized() {
                let unit = sheet.default_row_height().unwrap_or(20.);
                (sheet.row_top(end.0, unit) - sheet.row_top(from.0, unit)) as f32
            } else {
                end.0.saturating_sub(from.0) as f32 * 20.
            } + off[1]
                - offset[1];
            [width, height]
        } else if let Some(ext) = child(a, "ext") {
            [
                points(ext, "cx").unwrap_or(320.),
                points(ext, "cy").unwrap_or(200.),
            ]
        } else {
            continue;
        };
        let size = size.map(|v| v.clamp(1., 16384.));
        if let Some(object) = DrawingObject::read(
            (pkg, &links),
            src,
            theme.as_ref().map(|d| d.root_element()),
            size,
            i,
            &mut budget,
        ) {
            items.push(SheetDrawing {
                from,
                offset,
                to,
                object,
                moved: false,
            });
        }
    }
    Ok(Source {
        part: Some(part),
        items: Arc::new(items),
    })
}
fn coords(a: Coord, b: Coord) -> impl Iterator<Item = Coord> {
    (a.0..=b.0).flat_map(move |r| (a.1..=b.1).map(move |c| (r, c)))
}
fn refresh(calc: &mut Calc<'_>, chart: &mut Chart, initial: bool, preview: bool) -> bool {
    use CalcError::{Limit, Pending, Unsupported};
    let mut used = 0;
    for (j, s) in chart.series.iter_mut().enumerate() {
        for (k, formula) in s.references.iter().enumerate() {
            let hierarchy = k == 1 && j == 0 && chart.kind.hierarchy();
            let Some((name, a, b)) = formula.as_deref().and_then(|f| {
                if hierarchy {
                    slides::chart_area(f)
                } else {
                    slides::chart_range(f)
                }
            }) else {
                continue;
            };
            let Some((index, sheet)) = calc.named_sheet(&name) else {
                continue;
            };
            if hierarchy && b.1 - a.1 >= 16
                || !sheet.ready(b.0) && (preview || sheet.paged() || sheet.load().is_err())
            {
                continue;
            }
            used += (b.0 - a.0 + 1) * (b.1 - a.1 + 1);
            if used > 262144 {
                return false;
            }
            // A producer may intentionally cache a filtered subset of a
            // range. Changing a title or an unrelated cell must not expand it.
            if !initial
                && !coords(a, b).any(|at| sheet.edits.contains_key(&at) || sheet.is_formula(at))
            {
                continue;
            }
            // A chart, its source cells and their dependencies may all be
            // on different sheets. Use a single workbook calculation context.
            // Preserve an existing cache on an unavailable calculation, never
            // on an intentional clear or an actual spreadsheet error.
            let mut local = Calc::for_view(sheet);
            let mut label = |at: Coord, old: Option<&String>| {
                if !sheet.is_formula(at) {
                    return local.display(at);
                }
                match calc.value_in(index, at) {
                    Ok(v) => v.formatted(sheet, at),
                    Err(e @ (Pending | Unsupported | Limit)) if !sheet.edits.contains_key(&at) => {
                        old.cloned()
                            .or_else(|| sheet.cached(at).map(Cow::into_owned))
                            .unwrap_or_else(|| e.label().into())
                    }
                    Err(e) => e.label().into(),
                }
            };
            if hierarchy && b.1 > a.1 {
                let mut labels = (a.1..=b.1).rev().enumerate().map(|(level, col)| {
                    let old = if level == 0 {
                        Some(&chart.categories)
                    } else {
                        chart.levels.get(level - 1)
                    };
                    (a.0..=b.0)
                        .map(|r| label((r, col), old.and_then(|x| x.get(r - a.0))))
                        .collect::<Vec<_>>()
                });
                let categories = labels.next().unwrap_or_default();
                chart.levels = labels.collect();
                chart.categories = categories;
            } else if k == 0 {
                s.name = label(a, Some(&s.name));
            } else if k == 1 && !s.kind.xy() {
                if j == 0 {
                    chart.categories = coords(a, b)
                        .enumerate()
                        .map(|(i, at)| label(at, chart.categories.get(i)))
                        .collect();
                }
            } else {
                let points = match k {
                    1 => &mut s.x,
                    2 => &mut s.values,
                    _ => &mut s.sizes,
                };
                *points = coords(a, b)
                    .enumerate()
                    .map(|(i, at)| match calc.value_in(index, at) {
                        Ok(Scalar::Number(n)) => Some(n),
                        Err(Pending | Unsupported | Limit) if !sheet.edits.contains_key(&at) => {
                            points
                                .get(i)
                                .copied()
                                .flatten()
                                .or_else(|| sheet.cached(at)?.parse().ok())
                        }
                        _ => None,
                    })
                    .collect();
            }
        }
    }
    true
}
impl Sheet {
    fn drawing_source(&self) -> Result<&Source> {
        self.layer
            .source
            .get_or_init(|| read(self).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
    pub fn chart_sheet(&self) -> bool {
        self.base.path.starts_with("xl/chartsheets/")
    }
    fn originals(&self) -> &Arc<Vec<SheetDrawing>> {
        static EMPTY: OnceLock<Arc<Vec<SheetDrawing>>> = OnceLock::new();
        self.layer
            .changes
            .as_ref()
            .or_else(|| self.drawing_source().ok().map(|s| &s.items))
            .unwrap_or_else(|| EMPTY.get_or_init(Default::default))
    }
    pub fn drawings(&self) -> &[SheetDrawing] {
        self.local_drawings()
    }
    fn local_drawings(&self) -> &Arc<Vec<SheetDrawing>> {
        let base = self.originals();
        if base.is_empty() || self.edits.is_empty() && !self.layer.changed() {
            return base;
        }
        self.layer.refreshed.get_or_init(|| {
            let mut objects = base.to_vec();
            let mut calc = Calc::for_view(self);
            for item in &mut objects {
                if let Graphic::Chart(c) = item.object.graphic()
                    && c.linked()
                {
                    let mut updated = c.clone();
                    let inserted = item.object.index().is_none();
                    if (inserted || !self.edits.is_empty())
                        && refresh(&mut calc, &mut updated, inserted, true)
                        && updated != *c
                    {
                        let _ = item.object.update(Graphic::Chart(updated));
                    }
                }
            }
            Arc::new(objects)
        })
    }
    /// Live links to another sheet. A cell edit on an unrelated sheet
    /// never opens the other sheets or forces their row indexes to load.
    pub fn linked_drawings(&self, before: &[Sheet], after: &[Sheet]) -> Arc<Vec<SheetDrawing>> {
        self.contextual_drawings(before, after, true)
    }
    fn contextual_drawings(
        &self,
        before: &[Sheet],
        after: &[Sheet],
        preview: bool,
    ) -> Arc<Vec<SheetDrawing>> {
        let base = self.originals();
        if base.is_empty() || before.is_empty() && after.is_empty() {
            return self.local_drawings().clone();
        }
        let mut versions = before
            .iter()
            .chain(after)
            .enumerate()
            .filter(|(_, sheet)| sheet.values_changed())
            .map(|(i, s)| (i, s.layer.epoch()))
            .collect::<Vec<_>>();
        if versions.is_empty() && !self.values_changed() && !self.layer.changed() {
            return base.clone();
        }
        versions.push((usize::MAX, self.layer.epoch()));
        // Do not block the UI on background formula evaluation during a save.
        let cache = || self.layer.linked.lock().unwrap_or_else(|e| e.into_inner());
        {
            let guard = cache();
            if guard.preview == preview
                && guard.versions == versions
                && guard.items.len() == base.len()
            {
                return guard.items.clone();
            }
        }
        // Viewports must not initialise cold dependencies while painting.
        // Saving can evaluate them and must not reuse a partial preview.
        let empty = Default::default();
        let mut calc = if preview {
            Calc::grid(self, before, after, &empty)
        } else {
            Calc::with_siblings(self, before, after)
        };
        let mut result = base.clone();
        for (i, item) in base.iter().enumerate() {
            if let Graphic::Chart(c) = item.object.graphic()
                && c.linked()
            {
                let mut updated = c.clone();
                if refresh(
                    &mut calc,
                    &mut updated,
                    item.object.index().is_none(),
                    preview,
                ) && updated != *c
                {
                    let _ = Arc::make_mut(&mut result)[i]
                        .object
                        .update(Graphic::Chart(updated));
                }
            }
        }
        *cache() = Linked {
            preview,
            versions,
            items: result.clone(),
        };
        result
    }
    pub fn drawing_error(&self) -> Option<&str> {
        self.layer.source.get()?.as_ref().err().map(String::as_str)
    }
    fn edit_objects(
        &mut self,
        op: impl FnOnce(&mut Vec<SheetDrawing>) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            !self.is_csv()
                && (!self.readonly()
                    || self.chart_sheet()
                        && self.base.pending.as_ref().is_some_and(|d| d
                            .pkg
                            .xml(&self.base.path)
                            .is_ok_and(|s| !s.contains("sheetProtection")))),
            "此工作表不可插入图形"
        );
        self.drawing_source()?;
        // Keep source values in the undo snapshot. Live recalculation is
        // derived from cell edits and must disappear if they are reverted.
        let mut next = self.originals().to_vec();
        op(&mut next)?;
        self.layer.changes = Some(Arc::new(next));
        self.layer.invalidate();
        Ok(())
    }
    pub fn insert_graphic(&mut self, at: Coord, graphic: Graphic) -> Result<usize> {
        ensure!(!self.chart_sheet(), "独立图表页只能编辑原图表");
        ensure!(at.0 < ROWS && at.1 < COLS, "插入位置超出表格");
        let item = SheetDrawing::new(at, [0.; 2], [372., 222.], graphic)?;
        let index = self.drawings().len();
        self.edit_objects(|items| {
            ensure!(items.len() < 512, "工作表中的图形数量已达上限");
            items.push(item);
            Ok(())
        })?;
        Ok(index)
    }
    pub fn update_graphic(&mut self, i: usize, mut value: Graphic) -> Result<()> {
        self.edit_objects(|items| {
            let obj = &mut items.get_mut(i).context("请选择图形")?.object;
            if let (Graphic::Chart(c), Graphic::Chart(before)) = (&mut value, obj.graphic()) {
                for (j, (series, old)) in c.series.iter_mut().zip(&before.series).enumerate() {
                    let same = |k: usize| {
                        old.references[k].is_some() && series.references[k] == old.references[k]
                    };
                    if same(0) {
                        series.name.clone_from(&old.name);
                    }
                    if same(1) && series.kind.xy() == old.kind.xy() {
                        if series.kind.xy() {
                            series.x.clone_from(&old.x);
                        } else if j == 0 {
                            c.categories.clone_from(&before.categories);
                            c.levels.clone_from(&before.levels);
                        }
                    }
                    if same(2) {
                        series.values.clone_from(&old.values);
                    }
                    if same(3) {
                        series.sizes.clone_from(&old.sizes);
                    }
                }
            }
            obj.update(value)
        })
    }
    pub fn move_graphic(
        &mut self,
        i: usize,
        from: Coord,
        offset: [f32; 2],
        size: [f32; 2],
    ) -> Result<()> {
        ensure!(
            from.0 < ROWS
                && from.1 < COLS
                && offset
                    .iter()
                    .all(|v| v.is_finite() && (0.0..=1_000_000.).contains(v)),
            "图形坐标无效"
        );
        self.edit_objects(|items| {
            let d = items.get_mut(i).context("请选择图形")?;
            d.object.resize(size)?;
            d.from = from;
            d.offset = offset;
            d.moved = true;
            d.to = None;
            Ok(())
        })
    }
    pub fn remove_graphic(&mut self, i: usize) -> Result<()> {
        ensure!(!self.chart_sheet(), "独立图表页保留原图表");
        self.edit_objects(|items| {
            ensure!(i < items.len(), "请选择图形");
            items.remove(i);
            Ok(())
        })
    }
    /// Import an outline without changing the source range. Columns form
    /// successive levels. A blank parent cell continues the preceding group.
    pub fn diagram_from_range(
        &self,
        lo: Coord,
        hi: Coord,
        layout: slides::SmartLayout,
    ) -> Result<slides::SmartArt> {
        ensure!(
            lo.0 <= hi.0 && lo.1 <= hi.1 && hi.0 < ROWS && hi.1 < COLS,
            "请选择文字区域"
        );
        ensure!(
            hi.0 - lo.0 < 1024 && hi.1 - lo.1 <= 32,
            "大纲最多 1,024 行、33 级"
        );
        ensure!(!self.paged() || self.ready(hi.0), "所选行尚未加载");
        let mut chart = slides::SmartArt::new(layout);
        chart.nodes.clear();
        let mut calc = Calc::for_view(self);
        let mut path = Vec::<String>::new();
        let mut bytes = 0;
        for r in lo.0..=hi.0 {
            for col in lo.1..=hi.1 {
                let text = calc.display((r, col));
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                let level = (col - lo.1).min(path.len());
                if col < hi.1 && path.get(level).is_some_and(|v| v == text) {
                    continue;
                }
                path.truncate(level);
                bytes += text.len();
                ensure!(
                    bytes <= 2 * 1024 * 1024 && chart.nodes.len() < 1024,
                    "所选文字超过 SmartArt 容量"
                );
                path.push(text.to_string());
                chart.nodes.push(slides::SmartNode::new(text, level));
            }
        }
        ensure!(!chart.nodes.is_empty(), "所选区域没有可用文字");
        chart.validate()?;
        Ok(chart)
    }
    /// The first row supplies series names, the first column categories.
    /// Build references from addresses, never from pasted formula strings.
    pub fn chart_from_range(&self, lo: Coord, hi: Coord, kind: ChartKind) -> Result<Chart> {
        let single = lo.1 == hi.1 && kind.binned();
        ensure!(
            hi.0 < ROWS && hi.1 < COLS && lo.0 < hi.0 && (lo.1 < hi.1 || single),
            "请选择包含表头、类别和数值的区域"
        );
        let n = hi.0 - lo.0;
        let hierarchy = kind.hierarchy();
        if hierarchy {
            ensure!(
                hi.1 - lo.1 <= 16 && (hi.1 - lo.1) * n <= 65536,
                "层次图最多 16 级、65,536 个类别单元格"
            );
        }
        let count = if hierarchy { 1 } else { (hi.1 - lo.1).max(1) };
        ensure!(
            n <= 16384 && count <= 128 && n * count <= 65536,
            "请选择较小的数据区域，最多 65,536 个值"
        );
        ensure!(!self.paged() || self.ready(hi.0), "所选行尚未加载");
        ensure!(
            kind != ChartKind::Bubble || count == 2,
            "气泡图需要 X、Y、大小三列"
        );
        ensure!(!kind.single() || count == 1, "该图表请选择类别和一个数值列");
        let name = self.name.replace('\'', "''");
        let link = |c, row, end| {
            let col = column(c);
            let start = format!("'{name}'!${col}${}", row + 1);
            Some(if end == row {
                start
            } else {
                format!("{start}:${col}${}", end + 1)
            })
        };
        let mut c = Chart::new(kind);
        c.title = if count == 1 {
            self.input((lo.0, hi.1)).into_owned()
        } else {
            "数据对比".into()
        };
        c.categories.clear();
        c.levels.clear();
        c.subtotals.clear();
        c.series.clear();
        ensure!(
            kind != ChartKind::Combo || count >= 2,
            "组合图需要至少两个数值系列"
        );
        if single {
            let label = Calc::for_view(self).number(lo).is_err();
            if !label {
                c.title = kind.label().to_owned();
            }
            let first = lo.0 + usize::from(label);
            ensure!(hi.0 - first < 16384, "最多选择 16,384 个数据点");
            let mut series = slides::ChartSeries::new(kind, &c.title, c.palette_color(0), vec![]);
            if label {
                series.references[0] = link(lo.1, lo.0, lo.0);
            }
            series.references[2] = link(lo.1, first, hi.0);
            c.series.push(series);
        }
        for i in 0..if single {
            0
        } else if kind == ChartKind::Bubble {
            1
        } else {
            count
        } {
            let col = if hierarchy { hi.1 } else { lo.1 + 1 + i };
            let k = if kind == ChartKind::Combo {
                if i == 0 {
                    ChartKind::Column
                } else {
                    ChartKind::Line
                }
            } else {
                kind
            };
            let mut s = slides::ChartSeries::new(k, "", c.palette_color(i), vec![]);
            s.references = [
                link(col, lo.0, lo.0),
                link(lo.1, lo.0 + 1, hi.0),
                link(col, lo.0 + 1, hi.0),
                None,
            ];
            if hierarchy && hi.1 - lo.1 > 1 {
                s.references[1] = Some(format!(
                    "'{name}'!${}${}:${}${}",
                    column(lo.1),
                    lo.0 + 2,
                    column(hi.1 - 1),
                    hi.0 + 1
                ));
            }
            if kind == ChartKind::Bubble {
                s.references[3] = link(col + 1, lo.0 + 1, hi.0);
            }
            c.series.push(s);
        }
        if kind == ChartKind::Stock {
            c.set_volume(count == 5)?;
        }
        ensure!(
            refresh(&mut Calc::for_view(self), &mut c, true, true)
                && c.series
                    .iter()
                    .any(|s| s.values.iter().any(Option::is_some)),
            "所选区域没有可用数值"
        );
        c.validate()?;
        Ok(c)
    }
}

impl Book {
    /// Drawing snapshot with links resolved across all edited sheets.
    pub fn drawings(&self, index: usize) -> Arc<Vec<SheetDrawing>> {
        let Some(sheet) = self.sheets.get(index) else {
            return Default::default();
        };
        sheet.contextual_drawings(&self.sheets[..index], &self.sheets[index + 1..], false)
    }
}
