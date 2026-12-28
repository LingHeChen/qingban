//! Generate a clean, values-only XLSX. Never copy the source package or
//! its links; even keys beginning with "=" must remain literal text.
use super::super::export::inline_cell;
use super::*;
use std::fmt::Write as _;

impl Report {
    pub fn to_book(&self, differences_only: bool, progress: &Progress) -> Result<Book> {
        self.to_selected_book(
            if differences_only {
                Selection::Differences
            } else {
                Selection::All
            },
            progress,
        )
    }

    pub fn to_selected_book(&self, selection: Selection, progress: &Progress) -> Result<Book> {
        progress.check()?;
        progress.rows.store(0, Relaxed);
        let count = self.count(selection);
        ensure!(count != 0, "当前没有可导出的对账记录");
        ensure!(
            count < ROWS,
            "加上表头后超过 XLSX 单表行数限制，请仅导出差异或拆分来源表"
        );
        let mut file = tempfile::tempfile()?;
        let template = Package::workbook(crate::Kind::Sheet.template().to_vec())?;
        let mut streams = Streams::new();
        streams.insert(
            "xl/worksheets/sheet1.xml".into(),
            Box::new(|w| self.sheet_xml(w, count, selection, progress)),
        );
        template.write_to(&mut file, Changes::new(), streams)?;
        progress.check()?;
        let result =
            Book::read_directory(Package::workbook_snapshot(file)?, &LoadProgress::default())?;
        ensure!(result.sheets.len() == 1, "对账工作簿验证失败");
        result.sheets[0].prepare(0..64, &progress.stop)?;
        progress.check()?;
        Ok(result)
    }

    fn sheet_xml(
        &self,
        out: &mut dyn Write,
        count: usize,
        selection: Selection,
        progress: &Progress,
    ) -> Result<()> {
        let mut writer = BufWriter::with_capacity(256 * 1024, out);
        let mut labels = vec!["结果"];
        labels.extend(self.key_labels.iter().map(String::as_str));
        let row_at = labels.len();
        labels.extend(["左表行号", "右表行号"]);
        let value_at = labels.len();
        match self.mode {
            Mode::Key => (),
            Mode::Amount => labels.extend(["左表金额", "右表金额", "差额（左减右）"]),
            Mode::Text => labels.extend(["左表内容", "右表内容"]),
        }
        let cols = (0..labels.len()).map(column).collect::<Vec<_>>();
        let end = address((count, labels.len() - 1));
        write!(
            writer,
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:{end}"/><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="1" width="14" customWidth="1"/><col min="2" max="{row_at}" width="28" customWidth="1"/><col min="{}" max="{value_at}" width="14" customWidth="1"/>"#,
            row_at + 1
        )?;
        if labels.len() > value_at {
            write!(
                writer,
                r#"<col min="{}" max="{}" width="22" customWidth="1"/>"#,
                value_at + 1,
                labels.len()
            )?;
        }
        writer.write_all(br#"</cols><sheetData><row r="1">"#)?;
        let mut line = String::new();
        for (i, label) in labels.into_iter().enumerate() {
            inline_cell(&mut line, label, &cols[i], 1)?;
        }
        writer.write_all(line.as_bytes())?;
        writer.write_all(b"</row>")?;
        let mut r = 1;
        for (i, &e) in self.entries.iter().enumerate() {
            if i.is_multiple_of(512) {
                progress.check()?;
                progress.rows.store(r - 1, Relaxed);
            }
            if (i >= self.left_rows && e.partner != NONE) || !selection.includes(e.status) {
                continue;
            }
            let (a, b) = self.pair_at(i);
            r += 1;
            line.clear();
            write!(line, r#"<row r="{r}">"#)?;
            inline_cell(&mut line, e.status.caption(), "A", r)?;
            for (key, col) in self.key_parts(i).zip(&cols[1..row_at]) {
                inline_cell(&mut line, key, col, r)?;
            }
            for (entry, col) in [a, b].into_iter().zip(&cols[row_at..value_at]) {
                if let Some(entry) = entry {
                    write!(line, r#"<c r="{col}{r}"><v>{}</v></c>"#, entry.row)?;
                }
            }
            if self.mode != Mode::Key {
                for (entry, col) in [a, b].into_iter().zip(&cols[value_at..]) {
                    if let Some(entry) = entry {
                        let value = entry.value(&self.text);
                        if self.mode == Mode::Amount
                            && entry.value_trusted
                            && let Some(m) = Money::parse(value).filter(|m| m.safe_number())
                        {
                            write!(line, r#"<c r="{col}{r}"><v>{m}</v></c>"#)?;
                        } else {
                            inline_cell(&mut line, value, col, r)?;
                        }
                    }
                }
            }
            if self.mode == Mode::Amount
                && matches!(e.status, Status::Changed | Status::Within | Status::Matched)
                && let (Some(a), Some(b)) = (a, b)
            {
                let diff =
                    difference(a.value(&self.text), b.value(&self.text)).context("无法表示差额")?;
                let col = &cols[value_at + 2];
                if diff.safe_number() {
                    write!(line, r#"<c r="{col}{r}"><v>{diff}</v></c>"#)?;
                } else {
                    inline_cell(&mut line, &diff.to_string(), col, r)?;
                }
            }
            line.push_str("</row>");
            writer.write_all(line.as_bytes())?;
        }
        ensure!(r == count + 1, "对账结果行数不符，已取消写入");
        write!(
            writer,
            r#"</sheetData><autoFilter ref="A1:{end}"/></worksheet>"#
        )?;
        writer.flush()?;
        progress.rows.store(count, Relaxed);
        progress.check()
    }
}
