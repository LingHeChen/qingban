//! Mail merge is a one-way export. A template is a snapshot of the edited
//! document. A batch never changes it, never opens a linked database and
//! publishes a directory only after all generated documents reopen.
use super::*;
use crate::office::{
    formula::{Calc, FormulaReport},
    sheet::{Book, COLS, ROWS, address},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};

mod fields;

pub const MAX_ROWS: usize = 1_000;
const MAX_TEXT: usize = 32 * 1024 * 1024;
const MAX_OUTPUT: u64 = 2 * 1024 * 1024 * 1024;

fn active(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Relaxed), "已取消邮件合并");
    Ok(())
}

/// Zero-based sheet coordinates. Empty and hidden columns are not selectable.
/// Column identity is the physical index, even if headings repeat.
pub struct Headings {
    pub sheet: usize,
    pub row: usize,
    pub last: usize,
    pub columns: Vec<(usize, String)>,
}

impl Headings {
    pub fn read(book: &Book, sheet: usize, row: usize, cancel: &AtomicBool) -> Result<Self> {
        let sh = book.sheets.get(sheet).context("找不到工作表")?;
        ensure!(!sh.hidden, "请选择可见工作表");
        ensure!(row < ROWS - 1, "请输入有效的表头行号");
        sh.finish_index(cancel)?;
        active(cancel)?;
        let (last, end) = sh.view_extent();
        ensure!(row < last, "表头下方没有数据，请更改表头行或选择其他工作表");
        sh.prepare(row..row + 1, cancel)?;
        active(cancel)?;
        ensure!(!sh.row_hidden(row), "表头行已隐藏，请选择可见的表头行");
        let mut columns = Vec::new();
        for col in 0..=end.min(COLS - 1) {
            if sh.column_hidden(col) || sh.is_formula((row, col)) {
                continue;
            }
            let title = sh.literal_text((row, col));
            let value = title.trim();
            if !value.is_empty() && value.len() <= 512 && !value.contains(char::is_control) {
                columns.push((col, value.to_owned()));
            }
        }
        ensure!(
            !columns.is_empty(),
            "这行没有可用的列名，请选择带文字表头的行"
        );
        Ok(Self {
            sheet,
            row,
            last,
            columns,
        })
    }

    /// Auto-map only unambiguous names. In particular, two columns with
    /// identical names must never silently supply the first matching value.
    pub fn matching(&self, name: &str) -> Option<usize> {
        let mut hits = self
            .columns
            .iter()
            .filter(|(_, s)| s.eq_ignore_ascii_case(name));
        let (first, _) = hits.next()?;
        hits.next().is_none().then_some(*first)
    }
}

pub struct Template {
    package: Package,
    parts: Vec<fields::Part>,
    fields: Vec<String>,
    examples: Vec<fields::Paragraph>,
}

/// The same immutable cell values are used for preview, single copy and
/// bulk export. There is no second read of the workbook during export.
pub struct Batch {
    template: Arc<Template>,
    records: Vec<Record>,
    pub hidden: usize,
    pub skipped: usize,
    pub partial: usize,
}

pub struct Record {
    pub row: usize,
    pub filename: String,
    pub incomplete: bool,
    values: Vec<String>,
}

pub struct Output(tempfile::TempDir);

impl Output {
    pub fn publish(self, name: &str) -> Result<PathBuf> {
        crate::export::publish_folder(self.0, name, "邮件合并")
    }
}

pub struct Mapping {
    pub rows: Range<usize>,
    /// Ordered like Template::fields().
    pub columns: Vec<usize>,
    pub filename: Option<usize>,
}

impl Template {
    pub fn fields(&self) -> &[String] {
        &self.fields
    }

    pub fn prepare(
        self: &Arc<Self>,
        book: &Book,
        headings: &Headings,
        mapping: &Mapping,
        cancel: &AtomicBool,
    ) -> Result<Batch> {
        let rows = &mapping.rows;
        ensure!(!self.fields.is_empty(), "请先在模板里插入合并域");
        ensure!(
            !rows.is_empty() && rows.start > headings.row && rows.end <= headings.last + 1,
            "数据行应在表头之后，且不超过第 {} 行",
            headings.last + 1
        );
        ensure!(
            rows.len() <= MAX_ROWS,
            "每批最多选 {MAX_ROWS} 行，请缩小范围后分批生成"
        );
        ensure!(
            self.fields.len() == mapping.columns.len(),
            "请为每个合并域选择数据列"
        );
        for &col in mapping.columns.iter().chain(mapping.filename.iter()) {
            ensure!(
                headings
                    .columns
                    .binary_search_by_key(&col, |(n, _)| *n)
                    .is_ok(),
                "请重新核对数据列"
            );
        }
        let sheet = book
            .sheets
            .get(headings.sheet)
            .context("请重新选择工作表")?;
        let mut calc = Calc::workbook(book, headings.sheet).cancellable(cancel);
        let mut total = 0usize;
        let mut batch = Batch {
            template: self.clone(),
            records: Vec::new(),
            hidden: 0,
            skipped: 0,
            partial: 0,
        };
        let mut report = FormulaReport::default();
        let digits = rows.end.to_string().len().max(3);
        for row in rows.clone() {
            active(cancel)?;
            if sheet.row_hidden(row) {
                batch.hidden += 1;
                continue;
            }
            if !sheet.ready(row) {
                sheet.prepare(row..row + 1, cancel)?;
            }
            let mut read = |col| -> Result<String> {
                active(cancel)?;
                let at = (row, col);
                let value = calc.display_with_report(at, Some(&mut report));
                active(cancel)?;
                ensure!(
                    !report.needs_review(),
                    "{} 的公式只有缓存或无法计算，请先在原表核对",
                    address(at)
                );
                ensure!(
                    value.len() <= 1024 * 1024,
                    "{} 字段超过 1 MiB，请先缩短内容",
                    address(at)
                );
                ensure!(
                    !value.contains(['\u{fffe}', '\u{ffff}'])
                        && !value
                            .chars()
                            .any(|c| c < ' ' && !matches!(c, '\r' | '\n' | '\t')),
                    "{} 含无法写入 DOCX 的控制字符，请先在表格中清理",
                    address(at)
                );
                total = total.saturating_add(value.len());
                ensure!(total <= MAX_TEXT, "本批数据超过 32 MiB，请缩小范围");
                Ok(value.replace("\r\n", "\n").replace('\r', "\n"))
            };
            let values = mapping
                .columns
                .iter()
                .map(|&col| read(col))
                .collect::<Result<Vec<_>>>()?;
            let blanks = values.iter().filter(|s| s.trim().is_empty()).count();
            if blanks == values.len() {
                batch.skipped += 1;
                continue;
            }
            batch.partial += usize::from(blanks != 0);
            // Physical row numbers guarantee uniqueness even for case-insensitive
            // filesystems, duplicate names, reserved device names or blank labels.
            let mut name = format!("{:0digits$}", row + 1);
            if let Some(col) = mapping.filename {
                let label: String = read(col)?
                    .chars()
                    .filter(|&c| !c.is_control() && !r#"\/:*?"<>|"#.contains(c))
                    .take(40)
                    .collect();
                let label = label.trim_matches(|c: char| c.is_whitespace() || c == '.');
                if !label.is_empty() {
                    name.push('-');
                    name.push_str(label);
                }
            }
            batch.records.push(Record {
                row,
                filename: format!("{name}.docx"),
                incomplete: blanks != 0,
                values,
            });
        }
        ensure!(
            !batch.records.is_empty(),
            "所选数据行已隐藏或所有合并域都为空，请检查范围和字段"
        );
        Ok(batch)
    }

    fn bytes(&self, record: &Record) -> Result<Vec<u8>> {
        let mut changed = Changes::new();
        for part in &self.parts {
            part.render(&record.values, &mut changed)?;
        }
        self.package.save(changed)
    }
}

impl Batch {
    pub fn records(&self) -> &[Record] {
        &self.records
    }

    pub fn empty_fields(&self, index: usize) -> impl Iterator<Item = &str> {
        self.records.get(index).into_iter().flat_map(|r| {
            self.template
                .fields
                .iter()
                .zip(&r.values)
                .filter(|(_, v)| v.trim().is_empty())
                .map(|(name, _)| name.as_str())
        })
    }

    pub fn preview(&self, index: usize) -> impl Iterator<Item = String> + '_ {
        let record = self.records.get(index);
        self.template
            .examples
            .iter()
            .filter_map(move |p| Some(p.preview(&record?.values)))
    }

    pub fn open_copy(&self, index: usize) -> Result<Word> {
        let record = self.records.get(index).context("所选记录已变化")?;
        Word::read(Package::new(self.template.bytes(record)?)?)
    }

    pub fn stage(
        &self,
        folder: &Path,
        cancel: &AtomicBool,
        completed: &AtomicUsize,
    ) -> Result<Output> {
        active(cancel)?;
        ensure!(folder.is_dir(), "请选择输出文件夹");
        let dir = tempfile::Builder::new()
            .prefix(".qingban-mail-")
            .tempdir_in(folder)
            .context("无法创建临时目录，请选择本机可写的文件夹")?;
        let mut total = 0u64;
        for (i, record) in self.records.iter().enumerate() {
            active(cancel)?;
            let path = dir.path().join(&record.filename);
            (|| -> Result<()> {
                let bytes = self.template.bytes(record)?;
                total += bytes.len() as u64;
                ensure!(total <= MAX_OUTPUT, "本批输出超过 2 GiB，请缩小行范围");
                active(cancel)?;
                let mut file = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&path)?;
                file.write_all(&bytes)?;
                file.flush()?;
                drop(file);
                let saved = fs::read(&path)?;
                ensure!(saved == bytes, "写入校验失败");
                drop(bytes);
                Word::read(Package::new(saved)?)?;
                Ok(())
            })()
            .with_context(|| format!("第 {} 行生成失败", record.row + 1))?;
            completed.store(i + 1, Relaxed);
        }
        active(cancel)?;
        Ok(Output(dir))
    }
}

#[cfg(test)]
mod tests;
