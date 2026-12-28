//! One pass in physical order for both exports. Only a sorted view needs a
//! disk spool. Each record is already numbered for its final output position.
use super::*;
use std::fmt::Write as _;

pub(super) struct Rows<'a> {
    index: Vec<u32>,
    order: Cow<'a, [usize]>,
    progress: Option<&'a Progress>,
}
impl Rows<'_> {
    pub fn new(
        last: usize,
        rows: Option<&[usize]>,
        visible: Option<&Sheet>,
        bounds: Range<usize>,
    ) -> Result<Self> {
        let mut index = vec![0; last + 1];
        let mut order = vec![];
        let end = bounds.end.min(rows.map_or(last + 1, |r| r.len()));
        for pos in bounds.start..end {
            let r = rows.map_or(pos, |a| a[pos]);
            ensure!(r <= last && index[r] == 0, "筛选行已变化，请重新筛选");
            if visible.is_some_and(|s| s.row_hidden(r)) {
                continue;
            }
            order.push(r);
            index[r] = order.len() as u32;
        }
        ensure!(!order.is_empty(), "没有可导出的数据");
        Ok(Self {
            index,
            order: Cow::Owned(order),
            progress: None,
        })
    }
    pub fn write(
        &self,
        output: &mut dyn Write,
        sh: &Sheet,
        cols: &[usize],
        calc: &mut Calc<'_>,
        report: &mut FormulaReport,
        mut format: impl FnMut(&mut String, usize, &[Field]) -> Result<()>,
    ) -> Result<()> {
        let sort = !self.order.is_sorted();
        let mut spool = if sort {
            Some(BufWriter::with_capacity(256 * 1024, tempfile::tempfile()?))
        } else {
            None
        };
        let mut positions = if sort {
            vec![(0u64, 0usize); self.order.len()]
        } else {
            Vec::new()
        };
        let mut offset = 0u64;
        let mut text = String::new();
        let mut written = 0;
        let first = self.order.iter().copied().min().context("没有可导出的行")?;
        let last = self.order.iter().copied().max().unwrap_or(first);
        let idle = Progress::default();
        sh.stream_selected(
            cols,
            self.progress.unwrap_or(&idle),
            calc,
            first..last + 1,
            &|r| self.index.get(r).is_some_and(|&p| p != 0),
            |r, data| {
                let dest = self.index[r] as usize;
                for (&col, f) in cols.iter().zip(data) {
                    report.record(sh, (r, col), f.cached, f.unavailable);
                }
                text.clear();
                format(&mut text, dest, data)?;
                if let Some(writer) = &mut spool {
                    positions[dest - 1] = (offset, text.len());
                    offset += text.len() as u64;
                    writer.write_all(text.as_bytes())?;
                } else {
                    output.write_all(text.as_bytes())?
                }
                written += 1;
                Ok(())
            },
        )?;
        ensure!(
            written == self.order.len(),
            "导出时读取的行数与选区不符，已取消写入"
        );
        if let Some(spool) = spool {
            let mut file = spool.into_inner()?;
            let mut buffer = Vec::new();
            for (pos, len) in positions {
                file.seek(SeekFrom::Start(pos))?;
                buffer.resize(len, 0);
                file.read_exact(&mut buffer)?;
                output.write_all(&buffer)?;
            }
        }
        Ok(())
    }
}

fn styles(
    sh: &Sheet,
    template: &Package,
    changes: &mut Changes,
) -> Result<HashMap<NumberFormat, usize>> {
    let raw = template.xml(STYLE)?;
    let mut mapping = HashMap::new();
    let base = Document::parse(&raw)?
        .root_element()
        .children()
        .find(|&n| tag(n, "cellXfs"))
        .context("缺少模板样式")?
        .children()
        .filter(Node::is_element)
        .count();
    let mut formats = Vec::new();
    for style in sh
        .base
        .formats
        .iter()
        .chain(sh.formats.values().map(|(_, style)| style))
    {
        let num = style.num;
        if matches!(num, NumberFormat::General | NumberFormat::Text) {
            continue;
        }
        mapping.entry(num).or_insert_with(|| {
            formats.push((
                0,
                Format {
                    num,
                    ..Default::default()
                },
            ));
            base + formats.len() - 1
        });
    }
    if !formats.is_empty() {
        changes.insert(
            STYLE.into(),
            extend_styles(&raw, &[Format::default()], &formats)?.into_bytes(),
        );
    }
    Ok(mapping)
}

fn workbook(sh: &Sheet, template: &Package, changes: &mut Changes) -> Result<()> {
    let xml = template.xml(PART)?;
    let doc = Document::parse(&xml)?;
    let sheet = desc(doc.root_element(), "sheet").context("工作表模板不完整")?;
    let mut fields = Vec::new();
    let name = if sh.is_csv() || sh.name.is_empty() {
        "明细"
    } else {
        &sh.name
    };
    fields.push((
        sheet.range(),
        format!("{}/>", replace_attrs(sheet, &[("name", name.to_owned())])),
    ));
    if sh.date1904
        && let Some(pr) = child(doc.root_element(), "workbookPr")
    {
        fields.push((
            pr.range(),
            format!("{}/>", replace_attrs(pr, &[("date1904", "1".into())])),
        ));
    }
    changes.insert(PART.into(), patch(&xml, fields)?.into_bytes());
    Ok(())
}

fn cell(
    line: &mut String,
    field: &Field,
    col: &str,
    row: usize,
    formats: &HashMap<NumberFormat, usize>,
) -> Result<()> {
    if field.value.is_empty() {
        return Ok(());
    }
    // Keep input identifiers and formula-looking literals as inline strings.
    if let Some(number) = field.number.filter(|v| v.is_finite())
        && field.num != Some(NumberFormat::Text)
        && !field.cached
        && (field.num.is_some_and(|n| n != NumberFormat::General) || numeric(&field.value))
    {
        write!(line, r#"<c r="{col}{row}""#)?;
        if let Some(id) = field.num.and_then(|n| formats.get(&n)) {
            write!(line, r#" s="{id}""#)?;
        }
        write!(line, "><v>{number}</v></c>")?;
    } else {
        inline_cell(line, &field.value, col, row)?;
    }
    Ok(())
}

pub(super) fn inline_cell(line: &mut String, text: &str, col: &str, row: usize) -> Result<()> {
    if !text.is_empty() {
        ensure!(
            text.encode_utf16().count() <= 32767,
            "单元格 {col}{row} 超过 XLSX 的字数限制，未导出"
        );
        ensure!(!text.chars().any(|c|matches!(c,'\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'|'\u{fffe}'|'\u{ffff}')),
            "单元格 {col}{row} 有 XLSX 无法表示的控制字符，未导出");
        write!(
            line,
            r#"<c r="{col}{row}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
            esc(text)
        )?;
    }
    Ok(())
}

struct Values<'a> {
    sheet: usize,
    rows: Rows<'a>,
    cols: Vec<usize>,
    header: bool,
    detail: bool,
}

impl Values<'_> {
    fn write(&self, book: &Book, out: &mut dyn Output, report: &mut FormulaReport) -> Result<()> {
        let sh = &book.sheets[self.sheet];
        let template = Package::workbook(include_bytes!("../../../../assets/blank.xlsx").to_vec())?;
        let mut changes = Changes::new();
        let formatting = styles(sh, &template, &mut changes)?;
        workbook(sh, &template, &mut changes)?;
        let mut streams = Streams::new();
        streams.insert(
            "xl/worksheets/sheet1.xml".into(),
            Box::new(|w| self.sheet_xml(book, w, &formatting, report)),
        );
        template.write_to(out, changes, streams)
    }

    fn sheet_xml(
        &self,
        book: &Book,
        out: &mut dyn Write,
        formatting: &HashMap<NumberFormat, usize>,
        report: &mut FormulaReport,
    ) -> Result<()> {
        let sh = &book.sheets[self.sheet];
        let mut writer = BufWriter::with_capacity(256 * 1024, out);
        let prefix = usize::from(self.detail);
        let extra = usize::from(self.detail && !self.header);
        let labels = (prefix..self.cols.len() + prefix)
            .map(column)
            .collect::<Vec<_>>();
        let count = self.rows.order.len() + extra;
        let end = address((count - 1, self.cols.len() + prefix - 1));
        write!(
            writer,
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:{end}"/>"#
        )?;
        let pin = (self.header || self.detail) && count > 1;
        if pin {
            write!(
                writer,
                r#"<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>"#
            )?;
        }
        writer.write_all(b"<cols>")?;
        if self.detail {
            write!(
                writer,
                r#"<col min="1" max="1" width="12" customWidth="1"/>"#
            )?;
        }
        for (n, &source) in self.cols.iter().enumerate() {
            let width = (sh.column_width(source) / 7.).clamp(1., 255.);
            let c = n + 1 + prefix;
            write!(
                writer,
                r#"<col min="{c}" max="{c}" width="{width:.3}" customWidth="1"/>"#
            )?;
        }
        writer.write_all(b"</cols><sheetData>")?;
        const SOURCE: &str = r#"<c r="A1" t="inlineStr"><is><t>源行号</t></is></c>"#;
        if extra != 0 {
            write!(writer, r#"<row r="1">{SOURCE}"#)?;
            for (label, &c) in labels.iter().zip(&self.cols) {
                write!(
                    writer,
                    r#"<c r="{label}1" t="inlineStr"><is><t>{}</t></is></c>"#,
                    column(c)
                )?;
            }
            writer.write_all(b"</row>")?;
        }
        let mut calc = Calc::workbook(book, self.sheet);
        if let Some(progress) = self.rows.progress {
            calc = calc.cancellable(&progress.stop);
        }
        self.rows.write(
            &mut writer,
            sh,
            &self.cols,
            &mut calc,
            report,
            |line, dest, data| {
                let row = dest + extra;
                write!(line, r#"<row r="{row}">"#)?;
                if self.detail {
                    if row == 1 {
                        line.push_str(SOURCE);
                    } else {
                        write!(
                            line,
                            r#"<c r="A{row}"><v>{}</v></c>"#,
                            self.rows.order[dest - 1] + 1
                        )?;
                    }
                }
                for (label, f) in labels.iter().zip(data) {
                    cell(line, f, label, row, formatting)?;
                }
                line.push_str("</row>");
                Ok(())
            },
        )?;
        writer.write_all(b"</sheetData>")?;
        if pin {
            write!(writer, r#"<autoFilter ref="A1:{end}"/>"#)?;
        }
        writer.write_all(b"</worksheet>")?;
        writer.flush()?;
        Ok(())
    }
}

impl Book {
    /// Produce a data-only XLSX. No hidden records, original workbook
    /// resources, links, macros or live formulas are embedded in the result.
    pub fn stage_values_xlsx(
        &self,
        i: usize,
        path: &std::path::Path,
        rows: Option<&[usize]>,
        selection: Option<(Coord, Coord)>,
        header: bool,
    ) -> Result<(tempfile::NamedTempFile, FormulaReport)> {
        let sh = self.sheets.get(i).context("找不到要导出的工作表")?;
        sh.finish_index(&AtomicBool::new(false))?;
        let (last, right) = sh.view_extent();
        let (lo, hi) = selection.unwrap_or(((0, 0), (last, right)));
        ensure!(hi.0 < ROWS && hi.1 < COLS, "选区超出工作表范围");
        let chosen = Rows::new(last, rows, Some(sh), lo.0..hi.0 + 1)?;
        let cols = (lo.1..=hi.1.min(right))
            .filter(|&c| !sh.column_hidden(c))
            .collect::<Vec<_>>();
        ensure!(!cols.is_empty(), "选区没有可导出的列");
        ensure!(
            (last + 1).saturating_mul(cols.len()) <= 70_000_000,
            "导出区域过大，请缩小所选列范围"
        );
        let export = Values {
            sheet: i,
            rows: chosen,
            cols,
            header: header && lo.0 == 0,
            detail: false,
        };
        let mut report = FormulaReport::default();
        let file = crate::stage_file(path, false, |out| export.write(self, out, &mut report))?;
        let check = Self::read(Package::workbook_file(file.path())?)?;
        ensure!(check.sheets.len() == 1, "导出的电子表格验证失败");
        Ok((file, report))
    }

    /// Create an independent values-only workbook for the physical rows of a
    /// pivot bucket. The source workbook and its hidden data stay out of it.
    pub fn pivot_detail_book(
        &self,
        spec: Pivot,
        rows: &[usize],
        progress: &Progress,
    ) -> Result<(Book, FormulaReport)> {
        progress.check()?;
        let ((top, left), (bottom, right)) = spec.range;
        ensure!(
            top <= bottom && bottom < ROWS && left <= right && right < COLS,
            "汇总范围无效"
        );
        ensure!(rows.len() > usize::from(spec.header), "当前汇总格没有明细");
        ensure!(
            rows.len() <= ROWS - usize::from(!spec.header),
            "加上表头后明细超过 XLSX 行数上限，请缩小汇总范围"
        );
        let sh = self
            .sheets
            .get(spec.sheet)
            .context("找不到汇总来源工作表")?;
        ensure!(!sh.hidden, "请先确认汇总来源工作表可见");
        sh.finish_index(&progress.stop)?;
        progress.check()?;
        let last = sh.view_extent().0.min(bottom);
        let cols = (left..=right)
            .filter(|&c| !sh.column_hidden(c))
            .collect::<Vec<_>>();
        ensure!(!cols.is_empty(), "选区没有可导出的列");
        ensure!(
            cols.len() < COLS,
            "加上源行号后明细超过 XLSX 列数上限，请缩小汇总范围"
        );
        ensure!(
            rows.len().saturating_mul(cols.len()) <= 70_000_000,
            "明细区域过大，请缩小汇总范围"
        );
        let mut index = vec![0; last + 1];
        let hidden = sh.has_hidden_rows();
        for (pos, &row) in rows.iter().enumerate() {
            if pos.is_multiple_of(4096) {
                progress.check()?;
            }
            ensure!(
                (top..=last).contains(&row)
                    && (pos == 0 || rows[pos - 1] < row)
                    && (!hidden || !sh.row_hidden(row)),
                "明细行已变化，请刷新透视汇总"
            );
            index[row] = (pos + 1) as u32;
        }
        let mut file = tempfile::tempfile()?;
        let mut report = FormulaReport::default();
        let export = Values {
            sheet: spec.sheet,
            rows: Rows {
                index,
                order: Cow::Borrowed(rows),
                progress: Some(progress),
            },
            cols,
            header: spec.header,
            detail: true,
        };
        export.write(self, &mut file, &mut report)?;
        progress.check()?;
        let result =
            Self::read_directory(Package::workbook_snapshot(file)?, &LoadProgress::default())?;
        ensure!(result.sheets.len() == 1, "明细工作簿验证失败");
        result.sheets[0].prepare(0..64, &progress.stop)?;
        progress.check()?;
        Ok((result, report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pivot_detail_book_preserves_ids_dates_physical_rows_and_formula_warnings() -> Result<()> {
        let mut source = Book::read(Package::new(crate::Kind::Sheet.template().to_vec())?)?;
        let sh = &mut source.sheets[0];
        sh.paste((1, 0), "外部\t编号\t内部\t日期\t金额\t备注\n口径\t00012\t私密\t45292\t=3+4\t=1/0\n隐藏\t002\t私密\t45291\t2\t=1/0\n口径\t00073\t私密\t45293\t8\t通过")?;
        sh.set_columns_hidden(2..3, true)?;
        sh.set_rows_hidden(3..4, true)?;
        let mut date = sh.style((2, 3));
        date.set_number_style(NumberStyle::Date);
        sh.set_style((2, 3), date);
        let progress = Progress::default();
        for header in [true, false] {
            let request = Pivot {
                sheet: 0,
                range: ((1, 1), (4, 5)),
                header,
                group: 1,
                split: None,
                value: 4,
                aggregate: Aggregate::Sum,
                sort: PivotSort::Name,
                skip_blank: true,
                totals: true,
            };
            let rows = if header { &[1, 2, 4][..] } else { &[2, 4][..] };
            let (detail, report) = source.pivot_detail_book(request, rows, &progress)?;
            assert_eq!(report.unavailable, 1);
            assert_eq!(report.first.unwrap().at, (2, 5));
            assert_eq!(progress.rows.load(Relaxed), 5);
            let copy = Book::read(Package::new(detail.bytes()?)?)?;
            let sh = &copy.sheets[0];
            assert_eq!(sh.extent(), (2, 4));
            assert_eq!(sh.frozen_panes(), (1, 0));
            assert_eq!(sh.input((0, 0)), "源行号");
            assert_eq!(sh.input((0, 2)), if header { "日期" } else { "D" });
            assert_eq!(sh.input((1, 0)), "3");
            assert_eq!(sh.input((2, 0)), "5");
            assert_eq!(sh.input((1, 1)), "00012");
            assert_eq!(sh.style((1, 2)).number_style(), NumberStyle::Date);
            assert_eq!(sh.input((1, 3)), "7");
            assert!(!sh.is_formula((1, 3)));
            assert!(
                source
                    .pivot_detail_book(request, &[1, 3], &progress)
                    .is_err()
            );
            let stop = Progress::default();
            stop.stop.store(true, Relaxed);
            assert!(source.pivot_detail_book(request, rows, &stop).is_err());
        }
        assert!(source.sheets[0].is_formula((2, 4)));
        Ok(())
    }
}
