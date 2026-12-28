use super::super::export::inline_cell;
use super::*;
use std::fmt::Write as _;

const MAX_ROW: usize = 16 * 1024 * 1024;

// Retain supported numeric formats (in particular date epochs and percentages)
// without copying dictionaries, custom XML, drawings or workbook relationships.
fn metadata(
    template: &Package,
    source: &Book,
    plans: &[Plan],
    changes: &mut Changes,
) -> Result<HashMap<NumberFormat, usize>> {
    let xml = template.xml(PART)?;
    let root = Document::parse(&xml)?;
    let sheet = desc(root.root_element(), "sheet").context("工作表模板不完整")?;
    let mut edits = vec![(
        sheet.range(),
        format!("{}/>", replace_attrs(sheet, &[("name", "合并结果".into())])),
    )];
    let date1904 = source.sheets[plans[0].sheet].date1904;
    if date1904 {
        let props = child(root.root_element(), "workbookPr").context("模板缺少工作簿属性")?;
        edits.push((
            props.range(),
            format!("{}/>", replace_attrs(props, &[("date1904", "1".into())])),
        ));
    }
    changes.insert(PART.into(), patch(&xml, edits)?.into_bytes());

    let xml = template.xml(STYLE)?;
    let root = Document::parse(&xml)?;
    let base = child(root.root_element(), "cellXfs")
        .context("模板缺少样式表")?
        .children()
        .filter(Node::is_element)
        .count();
    let mut ids = HashMap::new();
    let mut styles = Vec::new();
    for plan in plans {
        let sh = &source.sheets[plan.sheet];
        ensure!(sh.date1904 == date1904, "所选工作表的日期系统不一致");
        for format in sh
            .base
            .formats
            .iter()
            .chain(sh.formats.values().map(|(_, f)| f))
        {
            let num = format.num;
            if !matches!(num, NumberFormat::General | NumberFormat::Text) {
                ids.entry(num).or_insert_with(|| {
                    styles.push((
                        0,
                        Format {
                            num,
                            ..Default::default()
                        },
                    ));
                    base + styles.len() - 1
                });
            }
        }
    }
    if !styles.is_empty() {
        changes.insert(
            STYLE.into(),
            extend_styles(&xml, &[Format::default()], &styles)?.into_bytes(),
        );
    }
    Ok(ids)
}

pub(super) fn book(
    source: &Book,
    options: &Options,
    plans: &[Plan],
    report: &mut Report,
    progress: &Progress,
) -> Result<Book> {
    progress.check()?;
    let template = Package::workbook(crate::Kind::Sheet.template().to_vec())?;
    let mut changes = Changes::new();
    let ids = metadata(&template, source, plans, &mut changes)?;
    let mut file = tempfile::tempfile()?;
    let mut streams = Streams::new();
    streams.insert(
        "xl/worksheets/sheet1.xml".into(),
        Box::new(|out| {
            let mut writer = BufWriter::with_capacity(256 * 1024, out);
            let labels = (0..report.headers.len()).map(column).collect::<Vec<_>>();
            // Dimension is optional. Stream once into the ZIP, then verify
            // the actual bounds on reopen instead of spooling uncompressed XML.
            write!(writer, r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="{}" width="20" customWidth="1"/></cols><sheetData><row r="1">"#, labels.len())?;
            let mut line = String::new();
            for (name, col) in report.headers.iter().zip(&labels) {
                inline_cell(&mut line, name, col, 1)?;
                ensure!(line.len() + 20 <= MAX_ROW, "合并后的表头超过单行大小上限");
            }
            writer.write_all(line.as_bytes())?;
            writer.write_all(b"</row>")?;
            let mut output = OutputRows {
                out: &mut writer, line, labels, ids, report, progress, options,
            };
            for plan in plans {
                output.append(source, plan)?;
            }
            ensure!(report.rows > 0, "所选表头下没有可合并的数据，请检查表头行和隐藏行设置");
            let end = address((report.rows, report.headers.len() - 1));
            write!(writer, r#"</sheetData><autoFilter ref="A1:{end}"/></worksheet>"#)?;
            writer.flush()?;
            progress.check()
        }),
    );
    template.write_to(&mut file, changes, streams)?;
    progress.check()?;
    let result = Book::read_directory(Package::workbook_snapshot(file)?, &LoadProgress::default())?;
    ensure!(result.sheets.len() == 1, "合并工作簿验证失败");
    let sh = &result.sheets[0];
    sh.finish_index(&progress.stop)?;
    progress.check()?;
    ensure!(
        sh.view_extent() == (report.rows, report.headers.len() - 1),
        "合并结果的行数或列数与预期不符，未生成工作簿"
    );
    sh.prepare(0..64, &progress.stop)?;
    progress.check()?;
    Ok(result)
}

struct OutputRows<'a> {
    out: &'a mut dyn Write,
    line: String,
    labels: Vec<String>,
    ids: HashMap<NumberFormat, usize>,
    report: &'a mut Report,
    progress: &'a Progress,
    options: &'a Options,
}

impl OutputRows<'_> {
    fn append(&mut self, book: &Book, plan: &Plan) -> Result<()> {
        let sh = &book.sheets[plan.sheet];
        let start = self.report.rows;
        let scanned = start + self.report.skipped_blank + self.report.skipped_hidden;
        let hidden = !self.options.include_hidden && sh.has_hidden_rows();
        let mut visited = 0;
        let mut calc = Calc::workbook(book, plan.sheet).cancellable(&self.progress.stop);
        let progress = self.progress;
        sh.stream_fields::<true, true>(
            &plan.columns,
            progress,
            &mut calc,
            self.options.header + 1..plan.last + 1,
            &|r| !hidden || !sh.row_hidden(r),
            |r, fields| {
                if r.is_multiple_of(512) {
                    progress
                        .rows
                        .store(scanned + r - self.options.header, Relaxed);
                }
                visited += 1;
                self.row(sh, plan, r, fields)
            },
        )?;
        let count = plan.last - self.options.header;
        self.report.skipped_hidden += count - visited;
        self.report
            .per_sheet
            .push((sh.name.clone(), self.report.rows - start));
        progress.rows.store(scanned + count, Relaxed);
        progress.check()
    }

    fn row(&mut self, sh: &Sheet, plan: &Plan, r: usize, fields: &[Field]) -> Result<()> {
        let mut blank = true;
        for (&col, field) in plan.columns.iter().zip(fields) {
            if field.unavailable || field.cached {
                self.progress.check()?;
                validate(sh, (r, col), field, self.report)?;
            }
            blank &= field.value.trim().is_empty();
        }
        if blank {
            self.report.skipped_blank += 1;
            return Ok(());
        }
        let dest = self.report.rows + 2;
        ensure!(
            dest <= ROWS,
            "加上表头后超过 XLSX 单表行数上限，请减少所选工作表"
        );
        ensure!(
            dest.saturating_mul(self.labels.len()) <= MAX_CELLS,
            "合并结果超过 7000 万个单元格，请减少所选工作表"
        );
        let preview = self.report.preview.len() < PREVIEW;
        let mut sample = if preview {
            vec![String::new(); self.labels.len()]
        } else {
            Vec::new()
        };
        self.line.clear();
        write!(self.line, r#"<row r="{dest}">"#)?;
        if self.options.source {
            inline_cell(&mut self.line, &sh.name, "A", dest)?;
            write!(self.line, r#"<c r="B{dest}"><v>{}</v></c>"#, r + 1)?;
            if preview {
                sample[0] = sh.name.clone();
                sample[1] = (r + 1).to_string();
            }
        }
        for &(target, slot) in &plan.mapping {
            let f = &fields[slot];
            if f.value.is_empty() {
                continue;
            }
            let Some(target) = target else {
                if f.value.trim().is_empty() {
                    continue;
                }
                bail!(
                    "「{}」{} 有数据，但 {} 缺少表头，请先补齐",
                    sh.name,
                    address((r, plan.columns[slot])),
                    address((self.options.header, plan.columns[slot]))
                );
            };
            let col = &self.labels[target];
            // Do not let a spreadsheet round two different long IDs to the
            // same number. For other numbers write the stored spelling, not
            // the preview string or a conversion back from floating point.
            let unsigned = f.value.trim_start_matches(['+', '-']);
            let as_number = f.number.filter(|n| {
                n.is_finite()
                    && f.num != Some(NumberFormat::Text)
                    && !padded(unsigned)
                    && !(unsigned.len() > 15 && unsigned.bytes().all(|b| b.is_ascii_digit()))
            });
            if as_number.is_some() {
                write!(self.line, r#"<c r="{col}{dest}""#)?;
                if let Some(id) = f.num.and_then(|num| self.ids.get(&num)) {
                    write!(self.line, r#" s="{id}""#)?;
                }
                write!(self.line, "><v>{}</v></c>", f.value)?;
            } else {
                inline_cell(&mut self.line, &f.value, col, dest)?;
            }
            ensure!(
                self.line.len() + 6 <= MAX_ROW,
                "「{}」第 {} 行超过单行大小上限",
                sh.name,
                r + 1
            );
            if preview {
                // Keep the preview bounded for wide sheets and long descriptions.
                let limit = (64_000 / self.labels.len()).clamp(4, 180);
                let display = as_number.and_then(|n| f.num?.render(n, sh.date1904));
                let mut chars = display.as_deref().unwrap_or(&f.value).chars();
                sample[target].extend(chars.by_ref().take(limit));
                if chars.next().is_some() {
                    sample[target].push('…');
                }
            }
        }
        self.line.push_str("</row>");
        self.out.write_all(self.line.as_bytes())?;
        if preview {
            self.report.preview.push(sample);
        }
        self.report.rows += 1;
        Ok(())
    }
}
