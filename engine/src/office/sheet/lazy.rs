//! Workbook directory entries are cheap. A sheet owns its parser only after
//! the sheet is selected or an operation needs its contents.
use super::*;
use std::sync::{
    LazyLock, OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};

#[derive(Default)]
pub struct LoadProgress {
    percent: AtomicUsize,
    pub(super) stop: AtomicBool,
}
impl LoadProgress {
    pub fn cancel(&self) {
        self.stop.store(true, Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn fraction(&self) -> f32 {
        self.percent.load(Relaxed) as f32 / 100.
    }
    pub(crate) fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "已取消打开");
        Ok(())
    }
    pub(crate) fn report(&self, n: usize) -> Result<()> {
        // A BIFF workbook is converted before the ordinary directory scan.
        // Its progress should not jump back when the XLSX loader takes over.
        self.percent.fetch_max(n, Relaxed);
        self.check()
    }
}
#[derive(Default)]
pub(super) struct Backing {
    pub path: String,
    pub formats: Arc<Vec<Format>>,
    pub differentials: Arc<conditional::Differentials>,
    pub pending: Option<Deferred>,
    pub loaded: OnceLock<Result<Data, String>>,
}
pub(super) struct Deferred {
    pub pkg: Package,
    pub strings: Arc<Strings>,
    pub paged: bool,
    pub digit: f32,
}
#[derive(Default)]
pub(super) struct Data {
    pub paged: Option<Paged>,
    pub cells: BTreeMap<Coord, Cell>,
    pub extent: Coord,
    pub layout: Layout,
    pub frozen_panes: Coord,
    pub hide_grid: bool,
    pub widths: BTreeMap<usize, f32>,
    pub hidden_columns: BTreeSet<usize>,
    pub default_width: Option<f32>,
    pub default_height: Option<f32>,
    pub heights: dimensions::RowHeights,
}
#[derive(Default)]
pub(super) struct Layout {
    pub print: printing::PrintLayout,
    pub readonly: bool,
    filter_range: Option<(usize, usize)>,
    pub merges: dimensions::Merges,
    pub tables: bool,
    pub auto_filter: Option<(Coord, Coord)>,
    pub invalid_merges: bool,
    pub validations: validation::Rules,
    pub conditional: conditional::Rules,
}
impl Layout {
    pub fn read(root: Node) -> Self {
        let mut layout = Self {
            print: printing::PrintLayout::read(root),
            validations: validation::Rules::read(root),
            conditional: conditional::Rules::read(root),
            readonly: child(root, "sheetProtection").is_some(),
            tables: child(root, "tableParts").is_some(),
            auto_filter: child(root, "autoFilter")
                .and_then(|n| attr(n, "ref"))
                .and_then(|s| s.split_once(':'))
                .and_then(|(a, b)| Some((parse_address(a)?, parse_address(b)?))),
            filter_range: child(root, "autoFilter")
                .filter(|&n| child(n, "filterColumn").is_some())
                .and_then(|f| {
                    let (start, end) = attr(f, "ref")?.split_once(':')?;
                    Some((parse_address(start)?.0 + 1, parse_address(end)?.0))
                }),
            ..Default::default()
        };
        if let Some(group) = child(root, "mergeCells") {
            for entry in group.children().filter(|&n| tag(n, "mergeCell")) {
                if let Some((a, b)) = attr(entry, "ref").and_then(|s| s.split_once(':'))
                    && let (Some(start), Some(end)) = (parse_address(a), parse_address(b))
                    && start.0 <= end.0
                    && start.1 <= end.1
                    && start != end
                {
                    layout.merges.add(start, end);
                } else {
                    layout.invalid_merges = true;
                }
            }
        }
        layout.merges.finish();
        layout
    }
}
impl Deferred {
    fn load(&self, path: &str) -> Result<Data> {
        self.pkg.0.check()?;
        let (paged, src) = if self.paged {
            let (p, header) =
                Paged::open(member::Member::new(&self.pkg, path)?, self.strings.clone())?;
            (Some(p), header)
        } else {
            (None, self.pkg.xml(path)?)
        };
        let doc = Document::parse(&src)?;
        let root = doc.root_element();
        if tag(root, "chartsheet") {
            return Ok(Data {
                layout: Layout {
                    readonly: true,
                    ..Layout::read(root)
                },
                ..Default::default()
            });
        }
        let data = child(root, "sheetData").context("缺少工作表数据区")?;
        let defaults = child(root, "sheetFormatPr");
        let default_width = defaults.and_then(|n| {
            number(n, "defaultColWidth")
                .filter(|w| w.is_finite() && *w > 0.)
                .map(|w| dimensions::pixels(w, self.digit))
                .or_else(|| {
                    number(n, "baseColWidth")
                        .filter(|w| w.is_finite() && *w > 0.)
                        .map(|w| (w * self.digit + 5.).round().clamp(1., 4096.))
                })
        });
        let default_height = defaults
            .and_then(|n| number(n, "defaultRowHeight"))
            .filter(|&h| dimensions::valid_height(h))
            .map(|h| h.clamp(0.75, 409.5));
        let mut widths = BTreeMap::new();
        let mut hidden_columns = BTreeSet::new();
        if let Some(cols) = child(root, "cols") {
            for col in cols.children().filter(|&n| tag(n, "col")) {
                let width = number(col, "width").filter(|w| w.is_finite() && *w > 0.);
                let hidden = matches!(attr(col, "hidden"), Some("1" | "true"));
                let left = number(col, "min").unwrap_or(1.) as usize;
                let right = number(col, "max").unwrap_or(1.) as usize;
                for c in left.max(1)..=right.min(COLS) {
                    if hidden {
                        hidden_columns.insert(c - 1);
                    } else {
                        hidden_columns.remove(&(c - 1));
                    }
                    if let Some(width) = width {
                        widths.insert(c - 1, dimensions::pixels(width, self.digit));
                    }
                }
            }
        }
        let mut row_index = 0;
        let mut cells = BTreeMap::new();
        let mut overrides = BTreeMap::new();
        let mut extent = (0, 0);
        for row in data.children().filter(|&n| tag(n, "row")) {
            let r = attr(row, "r")
                .and_then(|x| x.parse::<usize>().ok())
                .and_then(|x| x.checked_sub(1))
                .unwrap_or(row_index);
            ensure!(r < ROWS, "工作表行号超出范围");
            row_index = r + 1;
            let hidden = matches!(attr(row, "hidden"), Some("1" | "true"));
            let height = number(row, "ht").filter(|&h| dimensions::valid_height(h));
            if hidden || height.is_some() {
                overrides.insert(r, (height, hidden));
            }
            let mut col = 0;
            for node in row.children().filter(|&n| tag(n, "c")) {
                let at = attr(node, "r").and_then(parse_address).unwrap_or((r, col));
                ensure!(at.1 < COLS, "工作表列数超过上限");
                col = at.1 + 1;
                cells.insert(at, read_cell(node, &self.strings)?);
                extent = (extent.0.max(at.0), extent.1.max(at.1));
            }
        }
        let frozen_panes = view::panes(root);
        let hide_grid = child(root, "sheetViews")
            .and_then(|n| child(n, "sheetView"))
            .is_some_and(|n| matches!(attr(n, "showGridLines"), Some("0" | "false")));
        let mut heights = dimensions::RowHeights::default();
        for (row, (height, hidden)) in overrides {
            heights.push(row, height, hidden);
        }
        Ok(Data {
            paged,
            heights,
            default_width,
            default_height,
            cells,
            hide_grid,
            extent,
            layout: Layout::read(root),
            widths,
            hidden_columns,
            frozen_panes,
        })
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct LoadStats {
    pub initialized: bool,
    pub indexed_through: usize,
    pub decompressed_bytes: u64,
    pub shared_strings: usize,
    pub complete: bool,
}
impl Sheet {
    pub(super) fn load(&self) -> Result<&Data> {
        self.base
            .loaded
            .get_or_init(|| match &self.base.pending {
                Some(src) => src.load(&self.base.path).map_err(|e| format!("{e:#}")),
                None => Ok(Data::default()),
            })
            .as_ref()
            .map_err(|s| anyhow::anyhow!("{s}"))
    }
    pub(super) fn data(&self) -> &Data {
        static UNAVAILABLE: LazyLock<Data> = LazyLock::new(|| Data {
            layout: Layout {
                readonly: true,
                ..Default::default()
            },
            ..Default::default()
        });
        self.load().unwrap_or(&UNAVAILABLE)
    }
    pub(super) fn layout(&self) -> &Layout {
        let data = self.data();
        data.paged
            .as_ref()
            .and_then(|p| p.tail.get())
            .map_or(&data.layout, |t| &t.layout)
    }
    /// Workers only need the immutable source, not a clone of every edit.
    pub fn reader(&self) -> Self {
        Self {
            base: self.base.clone(),
            csv: self.csv.clone(),
            csv_encoding: self.csv_encoding,
            view: self.view,
            sizing: self.sizing.clone(),
            merged: self.merged.clone(),
            validations: self.validations.clone(),
            conditional: self.conditional.clone(),
            date1904: self.date1904,
            ..Default::default()
        }
    }
    pub fn indexed_through(&self) -> usize {
        self.base
            .loaded
            .get()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.paged.as_ref())
            .map_or(0, Paged::position)
    }
    pub fn stats(&self) -> LoadStats {
        let data = self.base.loaded.get().and_then(|r| r.as_ref().ok());
        let p = data.and_then(|d| d.paged.as_ref());
        LoadStats {
            initialized: data.is_some(),
            indexed_through: p.map_or_else(|| data.map_or(0, |d| d.extent.0 + 1), Paged::position),
            decompressed_bytes: p.map_or(0, Paged::bytes_read),
            shared_strings: self.base.pending.as_ref().map_or(0, |d| d.strings.len()),
            complete: self.complete(),
        }
    }
    pub fn load_error(&self) -> Option<&str> {
        self.base.loaded.get()?.as_ref().err().map(String::as_str)
    }
    pub fn initialized(&self) -> bool {
        self.base.pending.is_none() || self.base.loaded.get().is_some()
    }
    pub fn complete(&self) -> bool {
        self.initialized()
            && self
                .load()
                .is_ok_and(|d| d.paged.as_ref().is_none_or(|p| p.tail.get().is_some()))
    }
    pub fn ready(&self, r: usize) -> bool {
        self.initialized()
            && self
                .load()
                .is_ok_and(|d| d.paged.as_ref().is_none_or(|p| p.ready(r)))
    }
    pub fn prepare(&self, range: Range<usize>, stop: &AtomicBool) -> Result<()> {
        if stop.load(Relaxed) {
            return Ok(());
        }
        let data = self.load()?;
        if let Some(p) = &data.paged {
            if self.frozen_header() && range.start > 0 {
                p.prepare(0..1, stop)?;
            }
            p.prepare(range, stop)?;
        }
        Ok(())
    }
    // Protection and merged regions follow sheetData in Excel's XML.
    // Check the suffix before allowing an edit or committing a workbook.
    pub fn finish_index(&self, stop: &AtomicBool) -> Result<()> {
        if let Some(p) = &self.load()?.paged {
            p.ensure(ROWS, stop)?;
        }
        Ok(())
    }
    pub fn readonly(&self) -> bool {
        self.finish_index(&AtomicBool::new(false)).is_err() || self.layout().readonly
    }
    pub(crate) fn filtered_row(&self, r: usize) -> bool {
        self.layout()
            .filter_range
            .is_some_and(|(lo, hi)| (lo..=hi).contains(&r))
    }
    pub fn view_extent(&self) -> Coord {
        let data = self.data();
        let (rows, cols) = self.csv.as_ref().map_or_else(
            || data.paged.as_ref().map_or(data.extent, Paged::extent),
            |c| c.extent(),
        );
        let merged = self.merges().extent;
        let mut extent = (rows.max(merged.0), cols.max(merged.1));
        for &(r, c) in self.edits.keys().chain(self.formats.keys()) {
            extent = (extent.0.max(r), extent.1.max(c));
        }
        extent
    }
    pub fn has_dimension(&self) -> bool {
        self.data()
            .paged
            .as_ref()
            .is_none_or(|p| p.declared.is_some() || p.tail.get().is_some())
    }
}
