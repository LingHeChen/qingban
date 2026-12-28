use super::formula::{Calc, CalcError, Scalar, file_formula, input_formula};
use super::*;
use crate::Align;
use std::{borrow::Cow, collections::BTreeSet};
#[cfg(feature = "engine")]
mod analysis;
mod borders;
mod clipboard;
mod conditional;
pub use borders::{Border, BorderLines, BorderPlacement, BorderStyle, Borders};
pub use clipboard::{CellBlock, FillMode, Paste, PasteOptions, StyleBrush};
pub use conditional::{Accent, Comparison, Condition, ConditionalOutput, ConditionalStats};
mod csv;
mod dimensions;
mod dimensions_edit;
mod fonts;
pub use dimensions::Vertical;
mod drawings;
pub use drawings::SheetDrawing;
pub(super) use drawings::import_charts;
mod number_format;
pub use number_format::NumberStyle;
mod structure;
#[path = "../extension/xlsx_rows.rs"]
mod xlsx_rows;
pub use structure::Shift;
pub mod query;
use number_format::NumberFormat;
mod lazy;
mod member;
mod merge;
pub use merge::Merge;
mod paged;
mod pivot_link;
pub use pivot_link::PivotLink;
mod plain;
mod printing;
mod recovery;
pub use recovery::RecoveryBase;
mod scan;
mod search;
pub use search::{CellSearch, SearchIn};
mod strings;
mod tabs;
pub use tabs::SheetAction;
mod validation;
pub use validation::{Validation, ValidationKind};
mod view;
type WriteStyles<'a> = (
    &'a BTreeMap<Coord, usize>,
    conditional::Palette,
    Option<bool>,
);
use lazy::{Backing, Deferred, Layout};
pub use lazy::{LoadProgress, LoadStats};
use paged::Paged;
use std::sync::atomic::AtomicBool;
use strings::Strings;
const PART: &str = "xl/workbook.xml";
const STYLE: &str = "xl/styles.xml";
const SHEET_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const EMPTY: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1"/><sheetData/></worksheet>"#;
pub type Coord = (usize, usize);
pub const ROWS: usize = 1_048_576;
pub const COLS: usize = 16_384;

// TEXT applies its own rounding and decorations but shares the on-sheet
// decimal formatting and grouping rules without building a temporary sheet.
pub(super) fn format_number(n: f64, places: usize, grouped: bool) -> Option<String> {
    NumberFormat::Fixed {
        places,
        grouped,
        percent: false,
    }
    .render(n, false)
}

pub(super) fn read_tsv(
    text: &str,
    mut push: impl FnMut(usize, usize, String) -> Result<()>,
) -> Result<()> {
    // Other spreadsheet applications quote TSV cells containing tabs,
    // quotes and line breaks. Keep ordinary free-form text paste tolerant.
    let quoted = text.contains('"') && (text.contains(['\t', '\n', '\r']) || text.contains("\"\""));
    if quoted && let Ok(data) = csv::Csv::index(text.into(), b'\t', &LoadProgress::default()) {
        for (i, j) in data.coords() {
            push(i, j, data.value((i, j)).into_owned())?;
        }
    } else {
        for (i, row) in text.split_terminator('\n').enumerate() {
            for (j, s) in row.trim_end_matches('\r').split('\t').enumerate() {
                push(i, j, s.to_owned())?;
            }
        }
    }
    Ok(())
}
pub(super) fn tsv_field(out: &mut String, text: &str) {
    csv::field(out, text, b'\t');
}
pub fn column(mut col: usize) -> String {
    let mut v = String::new();
    loop {
        v.insert(0, (b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    v
}
pub fn address(at: Coord) -> String {
    format!("{}{}", column(at.1), at.0 + 1)
}
pub fn parse_address(s: &str) -> Option<Coord> {
    let s = s.strip_prefix('$').unwrap_or(s);
    let len = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(1..=3).contains(&len) {
        return None;
    }
    let c = s[..len].bytes().fold(0, |c, x| {
        c * 26 + (x.to_ascii_uppercase() - b'A' + 1) as usize
    });
    let digits = s[len..].strip_prefix('$').unwrap_or(&s[len..]);
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let r = digits.parse::<usize>().ok()?;
    if r == 0 || r > ROWS || c > COLS {
        return None;
    }
    Some((r - 1, c - 1))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub font: Option<&'static str>,
    pub italic: bool,
    pub underline: bool,
    pub bold: bool,
    pub color: u32,
    pub fill: Option<u32>,
    pub borders: Borders,
    pub align: Option<Align>,
    pub vertical: Vertical,
    pub wrap: bool,
    pub justify: bool,
    pub size: f32,
    num: NumberFormat,
}
impl Default for Format {
    fn default() -> Self {
        Self {
            font: None,
            italic: false,
            underline: false,
            bold: false,
            color: 0x253039,
            fill: None,
            borders: Borders::default(),
            align: None,
            vertical: Vertical::default(),
            wrap: false,
            justify: false,
            size: 11.,
            num: NumberFormat::General,
        }
    }
}
#[derive(Default, Clone)]
struct Cell {
    input: String,
    cache: Option<String>,
    numeric_cache: bool,
    style: usize,
    literal: bool,
    protected: bool,
}
#[derive(Clone, Default)]
pub struct Sheet {
    layer: drawings::Layer,
    pub name: String,
    base: Arc<Backing>,
    csv: Option<Arc<csv::Csv>>,
    csv_encoding: crate::text_file::Encoding,
    rebuild_cache: bool,
    // Readers, history and background projections see immutable snapshots.
    // Editing one sheet need not copy the others' value or style overlays.
    edits: Arc<BTreeMap<Coord, String>>,
    // Base XF and visual overrides. An in-workbook paste can reuse the exact
    // source style, including custom number formats and themed fonts.
    formats: Arc<BTreeMap<Coord, (usize, Format)>>,
    pub(crate) date1904: bool,
    resized: BTreeMap<usize, f32>,
    sizing: Arc<dimensions_edit::Sizing>,
    merged: Option<Arc<dimensions::Merges>>,
    validations: Option<Arc<validation::Rules>>,
    conditional: Option<Arc<conditional::Rules>>,
    pivot: Option<Arc<PivotLink>>,
    pivot_dirty: bool,
    view: view::Changes,
    pub hidden: bool,
    very_hidden: bool,
    pub(crate) print_area: Option<(Coord, Coord)>,
    pub(crate) print_titles: Option<(usize, usize)>,
}
#[derive(Clone)]
pub struct Book {
    pkg: Option<Package>,
    pub sheets: Vec<Sheet>,
    pub active: usize,
}
impl Sheet {
    pub(crate) fn values_changed(&self) -> bool {
        self.rebuild_cache || !self.edits.is_empty()
    }
    pub fn edit_count(&self) -> usize {
        self.worksheet_edits() + usize::from(self.pivot_dirty)
    }
    fn worksheet_edits(&self) -> usize {
        self.edits.len()
            + self.formats.len()
            + self.resized.len()
            + self.view.len()
            + self.sizing.len()
            + usize::from(self.merged.is_some())
            + usize::from(self.validations.is_some())
            + usize::from(self.conditional.is_some())
            + usize::from(self.rebuild_cache)
    }
    pub fn column_width(&self, col: usize) -> f32 {
        let data = self.data();
        self.resized
            .get(&col)
            .or_else(|| data.widths.get(&col))
            .copied()
            .or(data.default_width)
            .unwrap_or(106.)
    }
    pub fn set_width(&mut self, col: usize, width: f32) -> bool {
        if self.readonly() || col >= COLS || !width.is_finite() {
            return false;
        }
        let width = width.round().clamp(8., 640.);
        if (self.column_width(col) - width).abs() < 0.5 {
            return false;
        }
        self.resized.insert(col, width);
        true
    }
    pub fn paged(&self) -> bool {
        self.base.pending.as_ref().is_some_and(|src| src.paged)
    }
    fn base_cell<T>(&self, at: Coord, get: impl FnOnce(&Cell) -> T) -> Option<T> {
        match &self.data().paged {
            Some(table) => table.row(at.0)?.cell(at.1).map(get),
            None => self.data().cells.get(&at).map(get),
        }
    }
    fn original(&self, at: Coord) -> Cow<'_, str> {
        if let Some(csv) = &self.csv {
            return csv.value(at);
        }
        if self.paged() {
            return self
                .base_cell(at, |c| Cow::Owned(c.input.clone()))
                .unwrap_or_default();
        }
        self.data()
            .cells
            .get(&at)
            .map_or(Cow::Borrowed(""), |c| Cow::Borrowed(&c.input))
    }
    pub fn input(&self, at: Coord) -> Cow<'_, str> {
        self.edits
            .get(&at)
            .map_or_else(|| self.original(at), |s| Cow::Borrowed(s))
    }
    pub fn cached(&self, at: Coord) -> Option<Cow<'_, str>> {
        if self.edits.contains_key(&at) {
            return None;
        }
        if self.paged() {
            return self
                .base_cell(at, |c| c.cache.clone())
                .flatten()
                .map(Cow::Owned);
        }
        self.data()
            .cells
            .get(&at)?
            .cache
            .as_deref()
            .map(Cow::Borrowed)
    }
    pub fn is_literal(&self, at: Coord) -> bool {
        if self.is_csv() {
            let s = self.input(at);
            return !s.is_empty() && !numeric(&s);
        }
        if let Some(input) = self.edits.get(&at) {
            return !input.is_empty()
                && (input == "=" || !input.starts_with('=') && !numeric(input));
        }
        self.base_cell(at, |c| c.literal).unwrap_or(false)
    }
    pub fn literal_text(&self, at: Coord) -> Cow<'_, str> {
        if self.is_csv() {
            return self.input(at);
        }
        if let Some(s) = self.edits.get(&at) {
            Cow::Borrowed(s.strip_prefix('\'').unwrap_or(s))
        } else {
            self.original(at)
        }
    }
    pub fn is_formula(&self, at: Coord) -> bool {
        !self.is_csv() && self.input(at).starts_with('=') && !self.is_literal(at)
    }
    pub fn column_span(&self, at: Coord) -> (usize, usize) {
        let _ = self.finish_index(&AtomicBool::new(false));
        self.visible_span(at)
    }
    pub fn visible_span(&self, at: Coord) -> (usize, usize) {
        let (first, last) = self.merged_bounds(at);
        (first.1, last.1)
    }
    pub fn locked(&self, at: Coord) -> bool {
        self.layout().readonly
            || self.merged_bounds(at).0 != at
            || self.base_cell(at, |c| c.protected).unwrap_or(false)
    }
    pub fn set(&mut self, at: Coord, s: String) -> bool {
        if at.0 >= ROWS || at.1 >= COLS || self.input(at) == s {
            return false;
        }
        if !self.is_csv() && (self.readonly() || self.validate_input(at, &s).is_err()) {
            return false;
        }
        self.set_checked(at, s)
    }
    fn set_checked(&mut self, at: Coord, s: String) -> bool {
        if !self.is_csv()
            && (s.starts_with('=') || numeric(&s))
            && self.style(at).num == NumberFormat::Text
        {
            return self.set_input(at, format!("'{s}"));
        }
        self.set_input(at, s)
    }
    // A clipboard input may have the exact text of a stored inline string
    // but be a number or formula. Compare its type as well as its spelling.
    fn set_input(&mut self, at: Coord, s: String) -> bool {
        if at.0 >= ROWS || at.1 >= COLS || self.readonly() || self.locked(at) {
            return false;
        }
        let typed = !self.is_csv() && (numeric(&s) || s.starts_with('=') && s.len() > 1);
        if self.input(at) == s && !(typed && self.is_literal(at)) {
            return false;
        }
        self.layer.invalidate();
        if self.original(at) == s && !(typed && self.base_cell(at, |c| c.literal).unwrap_or(false))
        {
            Arc::make_mut(&mut self.edits).remove(&at);
        } else {
            Arc::make_mut(&mut self.edits).insert(at, s);
        }
        true
    }
    fn style_id(&self, at: Coord) -> usize {
        self.base_cell(at, |c| c.style).unwrap_or_default()
    }
    pub fn style(&self, at: Coord) -> Format {
        self.formats
            .get(&at)
            .map(|&(_, fmt)| fmt)
            .or_else(|| self.base.formats.get(self.style_id(at)).copied())
            .unwrap_or_default()
    }
    pub fn set_style(&mut self, at: Coord, fmt: Format) -> bool {
        if self.is_csv()
            || at.0 >= ROWS
            || at.1 >= COLS
            || self.readonly()
            || self.locked(at)
            || self.style(at) == fmt
        {
            return false;
        }
        self.store_style(at, fmt);
        true
    }
    fn store_style(&mut self, at: Coord, fmt: Format) {
        let base = self
            .formats
            .get(&at)
            .map_or_else(|| self.style_id(at), |s| s.0);
        self.store_style_from(at, base, fmt)
    }
    fn store_style_from(&mut self, at: Coord, base: usize, fmt: Format) {
        if base == self.style_id(at)
            && self.base.formats.get(base).copied().unwrap_or_default() == fmt
        {
            Arc::make_mut(&mut self.formats).remove(&at);
        } else {
            Arc::make_mut(&mut self.formats).insert(at, (base, fmt));
        }
    }
    pub fn extent(&self) -> Coord {
        let _ = self.finish_index(&AtomicBool::new(false));
        self.view_extent()
    }
    pub fn populated(&self) -> impl Iterator<Item = Coord> + '_ {
        self.data()
            .cells
            .keys()
            .copied()
            .chain(self.data().paged.iter().flat_map(Paged::coordinates))
            .chain(self.csv.iter().flat_map(|c| c.coords()))
            .chain(self.edits.keys().copied().filter(|&at| {
                self.csv.as_ref().map_or_else(
                    || self.base_cell(at, |_| ()).is_none(),
                    |csv| at.1 >= csv.columns(at.0),
                )
            }))
            .filter(|&at| !self.input(at).is_empty())
    }
    pub fn format(&self, at: Coord, n: f64, fallback: &str) -> String {
        self.style(at)
            .num
            .render(n, self.date1904)
            .unwrap_or_else(|| fallback.to_owned())
    }
    pub fn paste(&mut self, at: Coord, text: &str) -> Result<bool> {
        self.paste_mapped(at, text, None)
    }
    pub fn paste_mapped(&mut self, at: Coord, text: &str, rows: Option<&[usize]>) -> Result<bool> {
        self.paste_text(at, text, rows, false)
    }
    pub fn paste_text(
        &mut self,
        at: Coord,
        text: &str,
        rows: Option<&[usize]>,
        values_only: bool,
    ) -> Result<bool> {
        let kind = if values_only {
            Paste::Values
        } else {
            Paste::All
        };
        self.paste_text_special(at, text, rows, kind.into())
            .map(|(changed, _)| changed)
    }
    pub fn paste_text_special(
        &mut self,
        at: Coord,
        text: &str,
        rows: Option<&[usize]>,
        options: PasteOptions,
    ) -> Result<(bool, Coord)> {
        ensure!(
            matches!(options.kind, Paste::All | Paste::Values),
            "纯文本剪贴板不含单元格格式或公式信息"
        );
        ensure!(!self.readonly(), "工作表不可编辑");
        ensure!(at.0 < ROWS && at.1 < COLS, "粘贴起点越界");
        let mut buffer = Vec::new();
        let mut count = 0;
        let mut end = at;
        let mut mapped_rows: Vec<usize> = Vec::new();
        let mut mapped_cols: Vec<usize> = Vec::new();
        let mut validation = validation::Batch::default();
        let push = |i: usize, j: usize, s: String| -> Result<()> {
            count += 1;
            ensure!(count <= 100_000, "粘贴区域过大，请分批粘贴");
            let (i, j) = options.shape((i, j));
            let row = if let Some(rows) = rows {
                *rows
                    .get(at.0 + i)
                    .context("粘贴内容超过筛选结果，请先恢复原表")?
            } else {
                while mapped_rows.len() <= i {
                    let next = mapped_rows.last().map_or(at.0, |r| r + 1);
                    mapped_rows.push(
                        self.visible_row(next, false)
                            .context("粘贴内容超出最后一行")?,
                    );
                }
                mapped_rows[i]
            };
            while mapped_cols.len() <= j {
                let next = mapped_cols.last().map_or(at.1, |c| c + 1);
                mapped_cols.push(
                    self.visible_column(next, false)
                        .context("粘贴内容超出最后一列")?,
                );
            }
            let pos = (row, mapped_cols[j]);
            end.0 = end.0.max(if rows.is_some() { at.0 + i } else { row });
            end.1 = end.1.max(pos.1);
            ensure!(pos.0 < ROWS && pos.1 < COLS, "粘贴区域过大");
            if options.skip_blanks && s.is_empty() {
                return Ok(());
            }
            ensure!(
                !self.row_hidden(row) && !self.locked(pos) && self.merged_bounds(pos) == (pos, pos),
                "区域包含隐藏、合并或受保护的单元格"
            );
            let s = if options.kind == Paste::Values && !self.is_csv() && s.starts_with(['=', '\''])
            {
                format!("'{s}")
            } else {
                s
            };
            self.validate_paste(pos, &s, &mut validation)?;
            buffer.push((pos, s));
            Ok(())
        };
        read_tsv(text, push)?;
        ensure!(self.load_error().is_none(), "粘贴目标读取失败，已取消粘贴");
        let mut changed = false;
        for (p, s) in buffer {
            changed |= self.set_checked(p, s)
        }
        Ok((changed, end))
    }
    pub fn tsv(&self, lo: Coord, hi: Coord) -> String {
        Self::selection_text(Calc::new(self), lo, hi, |at| at)
    }
    pub fn selection_text(
        mut calc: Calc<'_>,
        lo: Coord,
        hi: Coord,
        physical: impl Fn(Coord) -> Coord,
    ) -> String {
        let mut out = String::new();
        for r in lo.0..=hi.0 {
            if r > lo.0 {
                out.push('\n');
            }
            for c in lo.1..=hi.1 {
                if c > lo.1 {
                    out.push('\t');
                }
                let text = calc.display(physical((r, c)));
                if text.is_empty() && r == hi.0 && lo.1 == hi.1 && r != lo.0 {
                    out.push_str("\"\"");
                } else {
                    csv::field(&mut out, &text, b'\t');
                }
            }
        }
        out
    }
    // Width attributes can cover an entire run of columns. Split that run
    // at edited columns so adjacent styles, grouping and visibility survive.
    fn column_edit(&self, root: Node, data: Node) -> Result<(Range<usize>, String)> {
        let old = child(root, "cols");
        let mut parts = BTreeMap::new();
        let changed: BTreeSet<_> = self
            .resized
            .keys()
            .chain(self.sizing.columns.keys())
            .copied()
            .collect();
        let mut remaining = changed.clone();
        let digit = self.base.pending.as_ref().map_or(7., |s| s.digit);
        let units = |width: f32| format!("{:.8}", (width / digit * 256.).floor() / 256.);
        if let Some(cols) = old {
            for col in cols.children().filter(|&n| tag(n, "col")) {
                let index = |attr_name| attr(col, attr_name)?.parse::<usize>().ok()?.checked_sub(1);
                let lo = index("min").context("无效的列号")?;
                let hi = index("max").context("无效的列号")?;
                ensure!(lo <= hi && hi < COLS, "无效的列范围");
                let mut from = lo;
                let part = |from: usize, to: usize, changed: bool| {
                    let mut values = vec![
                        ("min", (from + 1).to_string()),
                        ("max", (to + 1).to_string()),
                    ];
                    if changed && let Some(&width) = self.resized.get(&from) {
                        values.extend([
                            ("width", units(width)),
                            ("customWidth", "1".into()),
                            ("bestFit", "0".into()),
                        ]);
                    }
                    if changed && let Some(&hidden) = self.sizing.columns.get(&from) {
                        values.push(("hidden", u8::from(hidden).to_string()));
                    }
                    format!("{}/>", replace_attrs(col, &values))
                };
                for &i in changed.range(lo..=hi) {
                    if i > from {
                        parts.insert(from, part(from, i - 1, false));
                    }
                    parts.insert(i, part(i, i, true));
                    remaining.remove(&i);
                    from = i + 1;
                }
                if from == lo {
                    parts.insert(lo, raw(col).to_owned());
                } else if from <= hi {
                    parts.insert(from, part(from, hi, false));
                }
            }
        }
        for i in remaining {
            let n = i + 1;
            let mut col = format!(r#"<col min="{n}" max="{n}""#);
            if let Some(&w) = self.resized.get(&i) {
                col.push_str(&format!(r#" width="{}" customWidth="1""#, units(w)));
            }
            if self.sizing.columns.get(&i) == Some(&true) {
                col.push_str(r#" hidden="1""#);
            }
            parts.insert(i, col + "/>");
        }
        let xml = parts.into_values().collect::<String>();
        let at = data.range().start;
        Ok(match old {
            None => (at..at, format!("<cols>{xml}</cols>")),
            Some(cols) => (cols.range(), wrap(cols, &xml)),
        })
    }
    fn render_row(
        &self,
        r: usize,
        row: Option<Node>,
        cols: &BTreeSet<usize>,
        style_ids: &BTreeMap<Coord, usize>,
        refresh: bool,
        calc: &mut Calc<'_>,
    ) -> String {
        if cols.is_empty()
            && let Some(original) = row
        {
            return self.sizing.render(r, row, contents(original));
        }
        let mut elements = BTreeMap::new();
        let mut old_nodes = BTreeMap::new();
        let mut end = String::new();
        if let Some(n) = row {
            let mut next = 0;
            for c in n.children().filter(Node::is_element) {
                if !tag(c, "c") {
                    end.push_str(raw(c));
                    continue;
                }
                let col = attr(c, "r").and_then(parse_address).map_or(next, |a| a.1);
                next = col + 1;
                elements.insert(col, raw(c).to_owned());
                old_nodes.insert(col, c);
            }
        }
        for &col in cols {
            let at = (r, col);
            let a = address(at);
            let s = style_ids
                .get(&at)
                .copied()
                .unwrap_or_else(|| self.style_id(at));
            let raw = self.input(at);
            if !self.edits.contains_key(&at)
                && let Some(&old) = old_nodes.get(&col)
            {
                // Preserve the expression, rich string runs and extension
                // metadata, even if a style or the cached result changed.
                let mut fields = vec![];
                if style_ids.contains_key(&at) {
                    fields.push(("s", s.to_string()))
                }
                if !refresh {
                    // Style-only saves leave the original formula cache, rich
                    // text and extension children byte-for-byte intact.
                    let open = replace_attrs(old, &fields);
                    elements.insert(col, format!("{open}>{}</{}>", contents(old), qname(old)));
                    continue;
                }
                let mut inside = String::new();
                let refresh_formula = self.is_formula(at) && !self.locked(at);
                let fresh = if refresh_formula {
                    cache_value(calc, at)
                } else {
                    None
                };
                if let Some((kind, _)) = &fresh
                    && (*kind != "n" || attr(old, "t").is_some())
                {
                    fields.push(("t", kind.to_string()))
                }
                let mut written = false;
                for part in old.children().filter(Node::is_element) {
                    if tag(part, "v") && refresh_formula {
                        written = true;
                        continue;
                    }
                    inside.push_str(super::raw(part));
                    if tag(part, "f")
                        && let Some((_, n)) = &fresh
                    {
                        inside.push_str(&format!("<v>{n}</v>"));
                        written = true
                    }
                }
                if written || !fields.is_empty() {
                    let open = replace_attrs(old, &fields);
                    elements.insert(col, format!("{open}>{inside}</{}>", qname(old)));
                }
                continue;
            }
            let val = if raw.is_empty() {
                format!(r#"<c r="{a}" s="{s}"/>"#)
            } else if self.is_formula(at) {
                let (kind, v) = match cache_value(calc, at) {
                    Some((kind, n)) => (kind, format!("<v>{n}</v>")),
                    None => ("n", String::new()),
                };
                format!(
                    r#"<c r="{a}" s="{s}" t="{kind}"><f>{}</f>{v}</c>"#,
                    esc(&file_formula(&raw[1..]))
                )
            } else if numeric(&raw) {
                format!(r#"<c r="{a}" s="{s}" t="n"><v>{raw}</v></c>"#)
            } else {
                let value = raw.strip_prefix('\'').unwrap_or(&raw);
                let space = if value.trim() != value {
                    r#" xml:space="preserve""#
                } else {
                    ""
                };
                format!(
                    r#"<c r="{a}" s="{s}" t="inlineStr"><is><t{space}>{}</t></is></c>"#,
                    esc(value)
                )
            };
            elements.insert(col, val);
        }
        let inner = elements.into_values().collect::<String>() + &end;
        self.sizing.render(r, row, &inner)
    }
    fn changed_rows(&self) -> BTreeMap<usize, BTreeSet<usize>> {
        let mut changed: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for at in self.edits.keys().chain(self.formats.keys()) {
            changed.entry(at.0).or_default().insert(at.1);
        }
        for &r in self.sizing.rows.keys() {
            changed.entry(r).or_default();
        }
        changed
    }
    fn xml(
        &self,
        src: &str,
        (style_ids, palette, selected): WriteStyles<'_>,
        book: &Book,
        index: usize,
    ) -> Result<String> {
        let doc = Document::parse(src)?;
        let root = doc.root_element();
        let data = child(root, "sheetData").context("无法找到工作表数据")?;
        let mut edits = vec![];
        edits.extend(self.view.edit(root, data, selected));
        edits.extend(self.merge_edit(root, data)?);
        edits.extend(self.conditional_edits(root, data, palette)?);
        edits.extend(self.validation_edit(root, data)?);
        if !self.resized.is_empty() || !self.sizing.columns.is_empty() {
            edits.push(self.column_edit(root, data)?);
        }
        let recalc = self.values_changed()
            || (book.sheets.iter().any(Sheet::values_changed)
                && src.contains('!')
                && src.contains("<f"));
        if !recalc && self.formats.is_empty() && self.sizing.rows.is_empty() {
            if self.merged.is_some()
                && let Some(dim) = child(root, "dimension")
            {
                edits.push((
                    dim.range(),
                    format!(r#"<dimension ref="A1:{}"/>"#, address(self.extent())),
                ));
            }
            return patch(src, edits);
        }
        let mut rows = BTreeMap::new();
        let mut changed = self.changed_rows();
        let mut calc = Calc::workbook(book, index);
        // Preserve unsupported formulas but discard stale results. Otherwise
        // data-only readers see the old number even after reopening the file.
        if recalc {
            for (&at, cell) in &self.data().cells {
                if cell.cache.is_some() && !cell.protected && self.is_formula(at) {
                    changed.entry(at.0).or_default().insert(at.1);
                }
            }
        }
        let mut next = 0;
        for row in data.children().filter(|&n| tag(n, "row")) {
            let i = attr(row, "r")
                .and_then(|x| x.parse::<usize>().ok())
                .and_then(|x| x.checked_sub(1))
                .unwrap_or(next);
            ensure!(i < ROWS, "工作表行号超出范围");
            next = i + 1;
            rows.insert(i, Some(row));
        }
        for key in changed.keys() {
            rows.entry(*key).or_insert(None);
        }
        let mut result = String::new();
        for (r, row) in rows {
            let Some(cols) = changed.get(&r) else {
                if let Some(n) = row {
                    result.push_str(raw(n))
                }
                continue;
            };
            result.push_str(&self.render_row(r, row, cols, style_ids, recalc, &mut calc));
        }
        edits.push((data.range(), wrap(data, &result)));
        if let Some(dim) = child(root, "dimension") {
            edits.push((
                dim.range(),
                format!(r#"<dimension ref="A1:{}"/>"#, address(self.extent())),
            ));
        }
        patch(src, edits)
    }
}
// Error caches must change along with numeric ones. Otherwise data-only
// readers can silently show the previous result after a division by zero.
fn cache_value(calc: &mut Calc<'_>, at: Coord) -> Option<(&'static str, String)> {
    match calc.value(at) {
        Ok(Scalar::Number(n)) => Some(("n", n.to_string())),
        Ok(Scalar::Bool(b)) => Some(("b", if b { "1" } else { "0" }.into())),
        Ok(Scalar::Text(s)) => Some(("str", esc(&s))),
        Err(
            error @ (CalcError::Divide
            | CalcError::Value
            | CalcError::Empty
            | CalcError::Ref
            | CalcError::Num),
        ) => Some(("e", error.label().into())),
        _ => None,
    }
}
fn padded(s: &str) -> bool {
    s.starts_with('0') && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
}
fn numeric(s: &str) -> bool {
    // In scientific notation the exponent is not part of the significand.
    // Keep the 15-digit text guard for ordinary long identifiers.
    let mantissa = s.split_once(['e', 'E']).map_or(s, |(m, _)| m);
    !padded(s)
        && mantissa.bytes().filter(u8::is_ascii_digit).count() <= 15
        && s.parse::<f64>().is_ok_and(|x| x.is_finite())
}
fn read_cell(node: Node, shared: &Strings) -> Result<Cell> {
    let kind = attr(node, "t").unwrap_or("n");
    let value = child(node, "v").and_then(|v| v.text()).unwrap_or("");
    let mut cell = Cell {
        style: attr(node, "s").and_then(|s| s.parse().ok()).unwrap_or(0),
        ..Default::default()
    };
    if let Some(f) = child(node, "f") {
        cell.input = format!("={}", input_formula(f.text().unwrap_or("")));
        cell.cache = Some(value.into());
        cell.numeric_cache = kind == "n";
        cell.protected = attr(f, "t").is_some_and(|v| v != "normal");
    } else {
        cell.literal = matches!(kind, "s" | "inlineStr" | "str" | "d");
        cell.input = match kind {
            "s" if !value.is_empty() => {
                shared.get(value.parse::<usize>().context("无效的文本索引")?)?
            }
            "inlineStr" => rich_text(node),
            "b" => if value == "1" { "TRUE" } else { "FALSE" }.into(),
            _ => value.into(),
        };
    }
    Ok(cell)
}
impl Book {
    /// Structural operations may retain a separate, staged archive on disk.
    /// Ordinary edits, even on different worksheets, share the same package.
    pub fn shares_archive(&self, other: &Self) -> bool {
        matches!((&self.pkg,&other.pkg),(Some(a),Some(b)) if Arc::ptr_eq(&a.1,&b.1))
    }
    pub fn is_large(&self) -> bool {
        self.sheets
            .iter()
            .any(|s| s.paged() || s.csv.as_ref().is_some_and(|c| c.large()))
    }
    pub fn read(pkg: Package) -> Result<Self> {
        Self::read_with_progress(pkg, &LoadProgress::default())
    }
    pub fn open(path: &std::path::Path, progress: &LoadProgress) -> Result<Self> {
        progress.check()?;
        if legacy::target(path) == Some(crate::Kind::Sheet) {
            let import = legacy::import(path, progress)?;
            return Self::read_bytes(import.bytes, progress);
        }
        if crate::Kind::from_path(path) == Some(crate::Kind::Csv) {
            return Self::csv(crate::read_document(path)?, progress);
        }
        Self::read_with_progress(Package::workbook_file(path)?, progress)
    }
    pub fn read_bytes(bytes: Vec<u8>, progress: &LoadProgress) -> Result<Self> {
        Self::read_with_progress(Package::workbook(bytes)?, progress)
    }
    pub fn read_with_progress(pkg: Package, progress: &LoadProgress) -> Result<Self> {
        let book = Self::read_directory(pkg, progress)?;
        book.sheets[book.active]
            .prepare(0..64, &progress.stop)
            .with_context(|| format!("无法读取第 {} 张工作表", book.active + 1))?;
        progress.report(100)?;
        Ok(book)
    }
    fn read_directory(pkg: Package, progress: &LoadProgress) -> Result<Self> {
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let refs = pkg.rels(PART)?;
        let date1904 = child(doc.root_element(), "workbookPr")
            .is_some_and(|n| matches!(attr(n, "date1904"), Some("true" | "1")));
        let mut archive = pkg.archive();
        progress.report(10)?;
        let shared = Arc::new(Strings::new(&pkg)?);
        let (formats, digit, differentials) = pkg
            .xml(STYLE)
            .ok()
            .and_then(|v| parse_styles(&v, &pkg).ok())
            .unwrap_or_else(|| (Vec::new(), 7., Default::default()));
        let differentials = Arc::new(differentials);
        let formats = Arc::new(formats);
        let list = child(doc.root_element(), "sheets").context("没有工作表目录")?;
        let mut sheets = vec![];
        // Many small sheets should not collectively bypass the memory bound.
        let mut inline_budget = 2 * paged::THRESHOLD;
        for sh in list.children().filter(|&n| tag(n, "sheet")) {
            let name = attr(sh, "name").unwrap_or("Sheet").to_string();
            let path = rid(sh)
                .and_then(|id| refs.get(id))
                .context("工作表关系不完整")?;
            progress.check()?;
            let size = archive
                .by_index_raw(archive.index_for_name(path).context("缺少工作表文件")?)?
                .size();
            let paged = size >= paged::THRESHOLD || size > inline_budget;
            if !paged {
                inline_budget -= size;
            }
            sheets.push(Sheet {
                name,
                date1904,
                base: Arc::new(Backing {
                    path: path.clone(),
                    formats: formats.clone(),
                    differentials: differentials.clone(),
                    pending: Some(Deferred {
                        pkg: pkg.clone(),
                        strings: shared.clone(),
                        paged,
                        digit,
                    }),
                    ..Default::default()
                }),
                hidden: matches!(attr(sh, "state"), Some("hidden" | "veryHidden")),
                very_hidden: attr(sh, "state") == Some("veryHidden"),
                ..Default::default()
            })
        }
        Sheet::read_print_names(doc.root_element(), &mut sheets);
        pivot_link::read(doc.root_element(), &mut sheets);
        let active = child(doc.root_element(), "bookViews")
            .and_then(|v| child(v, "workbookView"))
            .and_then(|v| attr(v, "activeTab")?.parse::<usize>().ok())
            .filter(|&i| sheets.get(i).is_some_and(|sh| !sh.hidden))
            .or_else(|| sheets.iter().position(|sh| !sh.hidden))
            .context("找不到可见的工作表")?;
        progress.report(30)?;
        Ok(Self {
            pkg: Some(pkg),
            sheets,
            active,
        })
    }
    /// Validate before preparing a new result sheet. This must not force the
    /// data of any existing (possibly paged) worksheet to be loaded.
    pub fn check_add_sheet(&self) -> Result<()> {
        let pkg = self
            .pkg
            .as_ref()
            .context("请先将 CSV 转为 XLSX，才能添加工作表")?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        ensure!(
            !doc.descendants().any(|n| tag(n, "workbookProtection")
                && matches!(attr(n, "lockStructure"), Some("1" | "true" | "on"))),
            "工作簿结构受保护，无法更改工作表"
        );
        Ok(())
    }
    pub fn add_sheet(&mut self) -> usize {
        if self.pkg.is_none() {
            return 0;
        }
        let mut n = self.sheets.len() + 1;
        loop {
            let name = format!("工作表 {n}");
            if !self.sheets.iter().any(|s| s.name == name) {
                self.sheets.push(Sheet {
                    name,
                    date1904: self.sheets.first().is_some_and(|s| s.date1904),
                    ..Default::default()
                });
                break;
            }
            n += 1
        }
        self.sheets.len() - 1
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        self.write_to(&mut bytes)?;
        Ok(bytes.into_inner())
    }
    /// Stage directly on disk. The caller rechecks the destination before
    /// an atomic rename, and dropping this handle discards the entire save.
    pub fn stage(&self, path: &std::path::Path) -> Result<tempfile::NamedTempFile> {
        let staged = crate::stage_file(path, self.pkg.is_none(), |f| self.write_file(f))?;
        #[cfg(windows)]
        if let Some(pkg) = &self.pkg {
            pkg.0.release_destination(path)?;
        }
        Ok(staged)
    }
    /// Stream into a fresh, private file without touching the source or its locks.
    pub fn write_file(&self, file: &mut std::fs::File) -> Result<()> {
        let mut out = std::io::BufWriter::with_capacity(256 * 1024, file);
        self.write_to(&mut out)?;
        out.flush()?;
        Ok(())
    }
    fn write_to(&self, target: &mut dyn Output) -> Result<()> {
        let Some(pkg) = &self.pkg else {
            return self.write_csv(target);
        };
        let mut changes = Changes::new();
        let mut streams = Streams::new();
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let list = child(doc.root_element(), "sheets").context("缺少工作表目录")?;
        let mut added = String::new();
        let mut rels = pkg.xml(&rel_path(PART))?;
        let mut types = pkg.xml(TYPES)?;
        let mut serial = list
            .children()
            .filter_map(|n| attr(n, "sheetId")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        let mut formats = Vec::new();
        let mut style_ids = vec![];
        let mut base = 0;
        let mut by_base: HashMap<usize, Vec<usize>> = HashMap::new();
        let needs_dxf = self.sheets.iter().any(Sheet::needs_dxf);
        let add_styles = (needs_dxf || self.sheets.iter().any(|s| !s.formats.is_empty()))
            && pkg.archive().index_for_name(STYLE).is_none();
        let mut styles = if add_styles {
            ensure!(
                !rels.contains("/relationships/styles"),
                "工作簿的样式目录缺失"
            );
            let mut id = "rIdQBStyle".to_owned();
            while rels.contains(&id) {
                id.push('s');
            }
            add_rel(&mut rels, &id, "styles", "styles.xml")?;
            add_type(
                &mut types,
                STYLE,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml",
            )?;
            Package::new(include_bytes!("../../assets/blank.xlsx").to_vec())?.xml(STYLE)?
        } else {
            pkg.xml(STYLE).unwrap_or_default()
        };
        if let Ok(d) = Document::parse(&styles)
            && let Some(xfs) = child(d.root_element(), "cellXfs")
        {
            base = xfs.children().filter(Node::is_element).count();
        }
        for sh in &self.sheets {
            let mut ids = BTreeMap::new();
            for (&at, &key) in sh.formats.iter() {
                if key.0 < base && sh.base.formats.get(key.0) == Some(&key.1) {
                    ids.insert(at, key.0);
                    continue;
                }
                let candidates = by_base.entry(key.0).or_default();
                let pos = candidates
                    .iter()
                    .copied()
                    .find(|&i| formats[i] == key)
                    .unwrap_or_else(|| {
                        candidates.push(formats.len());
                        formats.push(key);
                        formats.len() - 1
                    });
                ids.insert(at, base + pos);
            }
            style_ids.push(ids);
        }
        if !formats.is_empty() {
            ensure!(
                base + formats.len() <= 65_536,
                "工作簿中的不同单元格样式过多"
            );
            let original = &self.sheets[0].base.formats;
            styles = extend_styles(&styles, original, &formats)?;
        }
        let mut palette = conditional::Palette::default();
        if needs_dxf {
            (styles, palette) = conditional::style_palette(&styles, &self.sheets)?;
        }
        if needs_dxf || !formats.is_empty() || add_styles {
            changes.insert(STYLE.into(), styles.into_bytes());
        }
        let any_edits = self
            .sheets
            .iter()
            .any(|s| s.rebuild_cache || !s.edits.is_empty());
        let mut diagram_metadata = false;
        let mut owners = None;
        let mut book_edits = Vec::new();
        // definedNames must precede calcPr if both are inserted at the same offset.
        pivot_link::save(doc.root_element(), &self.sheets, &mut book_edits)?;
        let focus = view::active::Focus::save(doc.root_element(), list, self, &mut book_edits)?;
        for (i, (sh, ids)) in self.sheets.iter().zip(style_ids).enumerate() {
            let selected = focus.selected(i);
            let mut write_drawings =
                |part: &str, types: &mut String, changes: &mut Changes| -> Result<Option<String>> {
                    if !sh.layer.changed() && !any_edits {
                        return Ok(None);
                    }
                    let objects = self.drawings(i);
                    if !sh.layer.changed() && !objects.iter().any(|d| d.object.changed()) {
                        return Ok(None);
                    }
                    let rel = rel_path(part);
                    let mut refs = pkg.xml(&rel).unwrap_or_else(|_| new_rels());
                    let id = drawings::save(
                        sh,
                        &objects,
                        &mut drawingml::Store {
                            owner: part,
                            pkg,
                            refs: &mut refs,
                            types,
                            changes,
                            owners: owners.get_or_insert_with(|| drawings::owners(pkg)),
                        },
                    )?;
                    if id.is_some() {
                        changes.insert(rel, refs.into_bytes());
                    }
                    diagram_metadata |= sh.layer.changed() || id.is_some();
                    Ok(id)
                };
            if sh.base.path.is_empty() {
                loop {
                    serial = serial.checked_add(1).context("工作表编号超出范围")?;
                    if !rels.contains(&format!("rIdQB{serial}"))
                        && !types.contains(&format!("/sheet{serial}.xml"))
                    {
                        break;
                    }
                }
                let id = format!("rIdQB{serial}");
                let path = format!("worksheets/sheet{serial}.xml");
                added.push_str(&format!(
                    r#"<sheet xmlns:r="{REL}" name="{}" sheetId="{serial}" r:id="{id}"/>"#,
                    esc(&sh.name)
                ));
                add_rel(&mut rels, &id, "worksheet", &path)?;
                add_type(&mut types, &format!("xl/{path}"), SHEET_TYPE)?;
                let part = format!("xl/{path}");
                let draw = write_drawings(&part, &mut types, &mut changes)?;
                changes.insert(
                    part,
                    drawings::attach(
                        sh.xml(EMPTY, (&ids, palette, selected), self, i)?,
                        draw.as_deref(),
                    )?
                    .into_bytes(),
                );
                continue;
            }
            let draw = write_drawings(&sh.base.path, &mut types, &mut changes)?;
            if sh.worksheet_edits() == 0 && draw.is_none() && any_edits && !sh.paged() {
                let src = pkg.xml(&sh.base.path)?;
                if src.contains('!') && src.contains("<f") && !sh.readonly() {
                    let new = sh.xml(&src, (&ids, palette, selected), self, i)?;
                    if new != src {
                        changes.insert(sh.base.path.clone(), new.into_bytes());
                    }
                }
            } else if sh.worksheet_edits() > 0 || draw.is_some() {
                ensure!(!sh.readonly(), "无法保存受保护的工作表");
                if let Some(index) = &sh.load()?.paged {
                    streams.insert(
                        sh.base.path.clone(),
                        Box::new(move |w| {
                            index.write(sh, (&ids, palette, selected), w, self, i, draw.as_deref())
                        }),
                    );
                } else {
                    let text = pkg.xml(&sh.base.path)?;
                    changes.insert(
                        sh.base.path.clone(),
                        drawings::attach(
                            sh.xml(&text, (&ids, palette, selected), self, i)?,
                            draw.as_deref(),
                        )?
                        .into_bytes(),
                    );
                }
            }
            if let Some(flag) = selected
                && !changes.contains_key(&sh.base.path)
                && !streams.contains_key(&sh.base.path)
            {
                view::active::unchanged(pkg, &sh.base.path, flag, &mut streams)?;
            }
        }
        // The old dependency chain may point at removed or newly changed
        // formulas. Ask full spreadsheet engines to rebuild it on open.

        let mut metadata_changed = !added.is_empty() || diagram_metadata || add_styles;
        if !added.is_empty() {
            book_edits.push((
                list.range(),
                wrap(list, &format!("{}{added}", contents(list))),
            ));
        }
        if any_edits {
            if let Some(calc) = child(doc.root_element(), "calcPr") {
                let open = replace_attrs(calc, &[("fullCalcOnLoad", "1".into())]);
                book_edits.push((calc.range(), format!("{open}/>")));
            } else {
                let after = doc
                    .root_element()
                    .children()
                    .filter(|n| n.is_element())
                    .take_while(|n| {
                        matches!(
                            n.tag_name().name(),
                            "fileVersion"
                                | "fileSharing"
                                | "workbookPr"
                                | "workbookProtection"
                                | "bookViews"
                                | "sheets"
                                | "functionGroups"
                                | "externalReferences"
                                | "definedNames"
                        )
                    })
                    .last()
                    .unwrap_or(list)
                    .range()
                    .end;
                book_edits.push((after..after, r#"<calcPr fullCalcOnLoad="1"/>"#.into()));
            }
            let rel_doc = Document::parse(&rels)?;
            let mut remove = Vec::new();
            for n in rel_doc
                .root_element()
                .children()
                .filter(|n| attr(*n, "Type").is_some_and(|v| v.ends_with("/calcChain")))
            {
                if let Some(t) = attr(n, "Target") {
                    let part = relative(PART, t);
                    if part != "xl/calcChain.xml" {
                        continue;
                    }
                    remove.push((n.range(), String::new()));
                    changes.insert(part.clone(), vec![]);
                    let d = Document::parse(&types)?;
                    let edits = d
                        .root_element()
                        .children()
                        .filter(|n| {
                            attr(*n, "PartName").is_some_and(|v| v.trim_start_matches('/') == part)
                        })
                        .map(|n| (n.range(), String::new()))
                        .collect();
                    types = patch(&types, edits)?;
                }
            }
            if !remove.is_empty() {
                rels = patch(&rels, remove)?;
                metadata_changed = true
            }
        }
        if !book_edits.is_empty() {
            changes.insert(PART.into(), patch(&xml, book_edits)?.into_bytes());
        }
        if metadata_changed {
            changes.insert(rel_path(PART), rels.into_bytes());
            changes.insert(TYPES.into(), types.into_bytes());
        }
        pkg.write_to(target, changes, streams)
    }
}
fn rich_text(n: Node) -> String {
    n.descendants()
        .filter(|&el| tag(el, "t") && !el.ancestors().any(|a| tag(a, "rPh")))
        .filter_map(|el| el.text())
        .collect()
}
fn parse_styles(
    xml: &str,
    pkg: &Package,
) -> Result<(Vec<Format>, f32, conditional::Differentials)> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    let records = |name| {
        child(root, name)
            .into_iter()
            .flat_map(|n| n.children().filter(Node::is_element))
            .collect::<Vec<_>>()
    };
    let fonts = records("fonts");
    let named = records("cellStyleXfs");
    let normal = records("cellStyles")
        .into_iter()
        .find(|&n| attr(n, "builtinId") == Some("0"))
        .and_then(|n| attr(n, "xfId")?.parse::<usize>().ok())
        .unwrap_or(0);
    let normal_font = named
        .get(normal)
        .and_then(|&n| attr(n, "fontId")?.parse::<usize>().ok())
        .unwrap_or(0);
    let digit = dimensions::digit_width(fonts.get(normal_font).copied());
    let fills = records("fills");
    let borders = borders::read(root, pkg);
    let mut custom = HashMap::new();
    if let Some(fmts) = child(root, "numFmts") {
        for n in fmts.children().filter(Node::is_element) {
            let Some(code) = attr(n, "formatCode") else {
                continue;
            };
            let Some(id) = attr(n, "numFmtId").and_then(|s| s.parse::<usize>().ok()) else {
                continue;
            };
            custom.insert(id, NumberFormat::custom(code));
        }
    }
    let mut list = vec![];
    for xf in child(root, "cellXfs")
        .context("xf")?
        .children()
        .filter(Node::is_element)
    {
        let index = |name| {
            attr(xf, name)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0)
        };
        let num = index("numFmtId");
        let mut fmt = Format {
            num: custom
                .get(&num)
                .copied()
                .unwrap_or_else(|| NumberFormat::builtin(num)),
            ..Default::default()
        };
        if !matches!(attr(xf, "applyBorder"), Some("0" | "false")) {
            fmt.borders = borders.get(index("borderId")).copied().unwrap_or_default();
        }
        if let Some(&font) = fonts.get(fonts::index(xf, &named)) {
            fonts::read(font, &mut fmt);
        }
        let inherited = named
            .get(index("xfId"))
            .and_then(|&x| child(x, "alignment"));
        let alignment = child(xf, "alignment")
            .filter(|_| !matches!(attr(xf, "applyAlignment"), Some("0" | "false")))
            .or(inherited);
        if let Some(a) = alignment {
            fmt.align = match attr(a, "horizontal") {
                Some("center" | "centerContinuous") => Some(Align::Center),
                Some("right") => Some(Align::Right),
                Some("left" | "justify" | "distributed") => Some(Align::Left),
                _ => None,
            };
            fmt.justify = matches!(attr(a, "horizontal"), Some("justify" | "distributed"));
            fmt.wrap = matches!(attr(a, "wrapText"), Some("1" | "true"));
            fmt.vertical = match attr(a, "vertical") {
                Some("top") => Vertical::Top,
                Some("center" | "distributed" | "justify") => Vertical::Center,
                _ => Vertical::Bottom,
            };
        }
        fmt.fill = fills
            .get(index("fillId"))
            .and_then(|&n| desc(n, "fgColor"))
            .and_then(|n| attr(n, "rgb"))
            .and_then(rgb);
        list.push(fmt)
    }
    Ok((list, digit, conditional::Differentials::read(root)))
}
fn extend_styles(xml: &str, original: &[Format], formats: &[(usize, Format)]) -> Result<String> {
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    let named = child(root, "cellStyleXfs")
        .into_iter()
        .flat_map(|n| n.children().filter(Node::is_element))
        .collect::<Vec<_>>();
    let mut new_fonts = HashMap::new();
    let fonts = child(root, "fonts");
    let fills = child(root, "fills");
    let xfs = child(root, "cellXfs").context("缺少工作簿样式目录")?;
    let records = xfs.children().filter(Node::is_element).collect::<Vec<_>>();
    let mut borders = borders::Table::new(root);
    let mut numbers = number_format::Formats::new(root);
    let count = |n: Node| n.children().filter(Node::is_element).count();
    let entries = fonts
        .into_iter()
        .flat_map(|n| n.children().filter(Node::is_element))
        .collect::<Vec<_>>();
    let mut font_count = entries.len();
    let mut fill_count = fills.map(count).unwrap_or(0);
    let mut more_fonts = String::new();
    let mut more_fills = String::new();
    let mut more_styles = String::new();
    for &(base, fmt) in formats {
        let xf = *records.get(base).context("无效的单元格样式")?;
        let old = original.get(base).copied().unwrap_or_default();
        // Only override edited attributes. In particular, a border edit must
        // not flatten a themed font, a pattern fill, wrapText or protection.
        let mut fields = Vec::new();
        if old.num != fmt.num {
            fields.extend([
                ("numFmtId", numbers.id(fmt.num)?.to_string()),
                ("applyNumberFormat", "1".into()),
            ]);
        }
        let old_font = entries.get(fonts::index(xf, &named)).copied();
        if let Some(xml) = fonts::changed(old_font, old, fmt)? {
            let idx = *new_fonts.entry(xml.clone()).or_insert_with(|| {
                let n = font_count;
                font_count += 1;
                more_fonts.push_str(&xml);
                n
            });
            fields.extend([("fontId", idx.to_string()), ("applyFont", "1".into())]);
        }
        if old.fill != fmt.fill {
            fields.extend([
                ("fillId", fill_count.to_string()),
                ("applyFill", "1".into()),
            ]);
            more_fills.push_str(&fmt.fill.map_or_else(||r#"<fill><patternFill patternType="none"/></fill>"#.into(),|v|format!(r#"<fill><patternFill patternType="solid"><fgColor rgb="FF{v:06X}"/></patternFill></fill>"#)));
            fill_count += 1;
        }
        if old.borders != fmt.borders {
            let id = borders.id(xf, old.borders, fmt.borders);
            fields.extend([("borderId", id.to_string()), ("applyBorder", "1".into())]);
        }
        let mut inner = contents(xf).to_owned();
        if (old.align, old.wrap, old.justify, old.vertical)
            != (fmt.align, fmt.wrap, fmt.justify, fmt.vertical)
        {
            fields.push(("applyAlignment", "1".into()));
            let mut attrs = vec![];
            if old.align != fmt.align || old.justify != fmt.justify {
                let horizontal = match fmt.align {
                    _ if fmt.justify => "justify",
                    Some(Align::Center) => "center",
                    Some(Align::Right) => "right",
                    Some(Align::Left) => "left",
                    None => "general",
                };
                attrs.push(("horizontal", horizontal.to_owned()));
            }
            if old.wrap != fmt.wrap {
                attrs.push(("wrapText", u8::from(fmt.wrap).to_string()));
            }
            if old.vertical != fmt.vertical {
                attrs.push((
                    "vertical",
                    match fmt.vertical {
                        Vertical::Top => "top",
                        Vertical::Center => "center",
                        Vertical::Bottom => "bottom",
                    }
                    .into(),
                ));
            }
            let own = child(xf, "alignment")
                .filter(|_| !matches!(attr(xf, "applyAlignment"), Some("0" | "false")));
            let inherited = || {
                let id = attr(xf, "xfId").and_then(|s| s.parse().ok()).unwrap_or(0);
                let record = child(root, "cellStyleXfs")?
                    .children()
                    .filter(Node::is_element)
                    .nth(id)?;
                child(record, "alignment")
            };
            let alignment = if let Some(n) = own.or_else(inherited) {
                format!(
                    "{}>{}</{}>",
                    replace_attrs(n, &attrs),
                    contents(n),
                    qname(n)
                )
            } else {
                let mut tag = String::from("<alignment");
                for (key, value) in attrs {
                    tag.push_str(&format!(r#" {key}="{value}""#));
                }
                tag + "/>"
            };
            if let Some(n) = child(xf, "alignment") {
                inner = inner.replacen(raw(n), &alignment, 1);
            } else {
                inner.insert_str(0, &alignment);
            }
        }
        let open = replace_attrs(xf, &fields);
        more_styles.push_str(&format!("{open}>{inner}</{}>", qname(xf)));
    }
    let mut edits = Vec::new();
    for (node, extra, n) in [
        (fonts, more_fonts, font_count),
        (fills, more_fills, fill_count),
        (Some(xfs), more_styles, records.len() + formats.len()),
    ] {
        if !extra.is_empty() {
            let node = node.context("缺少工作簿字体或填充目录")?;
            let open = replace_attrs(node, &[("count", n.to_string())]);
            edits.push((
                node.range(),
                format!("{open}>{}{extra}</{}>", contents(node), qname(node)),
            ));
        }
    }
    borders.finish(&mut edits);
    numbers.finish(&mut edits);
    patch(xml, edits)
}
