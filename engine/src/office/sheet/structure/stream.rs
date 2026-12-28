//! Shift contiguous plain data at the byte level and reuse the ordinary XML
//! editor for styled/complex rows and formulas. No typed value is re-encoded.
use super::*;
impl Move {
    pub(super) fn stream(
        self,
        page: &Paged,
        target: &str,
        current: bool,
        stop: &AtomicBool,
        out: &mut dyn Write,
    ) -> Result<()> {
        let tail = page.tail.get().context("工作表索引不完整")?;
        let mut extent = page.extent();
        if current {
            ensure!(!tail.layout.readonly, "工作表受保护，无法修改");
            let axis = if self.action.row() {
                &mut extent.0
            } else {
                &mut extent.1
            };
            *axis = self
                .index(*axis)?
                .unwrap_or_else(|| self.at.saturating_sub(1));
        }
        let envelope = self.sheet(&tail.envelope, target, current, extent)?;
        let mut formulas = tail.formula_rows.iter().copied().peekable();
        let mut buf = Vec::new();
        let mut xml = String::new();
        let mut edits = Vec::new();
        let mut letters = Vec::new();
        page.rewrite_rows(
            &envelope,
            stop,
            out,
            |number, raw, (prefix, suffix), output| {
                let formula = formulas.next_if_eq(&(number as u32)).is_some();
                if !formula && (!current || self.action.row() && number < self.at) {
                    output.write_all(raw)?;
                    return Ok(());
                }
                if current && !formula && self.flat(number, raw, &mut letters, &mut buf)? {
                    output.write_all(&buf)?;
                    return Ok(());
                }
                xml.clear();
                xml.push_str(prefix);
                xml.push_str(std::str::from_utf8(raw)?);
                xml.push_str(suffix);
                let doc = Document::parse(&xml)?;
                let row = child(doc.root_element(), "sheetData")
                    .and_then(|n| child(n, "row"))
                    .context("无法读取工作表行")?;
                edits.clear();
                self.row(row, target, current, &mut extent, &mut edits)?;
                ensure!(
                    edits.is_empty() || !tail.layout.readonly,
                    "引用此表的工作表受保护，无法同步修改"
                );
                let mut cursor = prefix.len();
                edits.sort_unstable_by_key(|e| e.0.start);
                for (range, text) in &edits {
                    ensure!(
                        range.start >= cursor && range.end <= prefix.len() + raw.len(),
                        "工作表行结构异常"
                    );
                    output.write_all(&xml.as_bytes()[cursor..range.start])?;
                    output.write_all(text.as_bytes())?;
                    cursor = range.end;
                }
                output.write_all(&xml.as_bytes()[cursor..prefix.len() + raw.len()])?;
                Ok(())
            },
        )?;
        ensure!(formulas.next().is_none(), "工作表公式索引不完整");
        Ok(())
    }

    fn flat(
        self,
        number: usize,
        raw: &[u8],
        letters: &mut Vec<String>,
        buf: &mut Vec<u8>,
    ) -> Result<bool> {
        buf.clear();
        let new_row = if self.action.row() {
            let Some(n) = self.index(number)? else {
                return Ok(true);
            };
            n
        } else {
            number
        };
        let digits = (new_row + 1).to_string();
        buf.extend_from_slice(b"<row r=\"");
        buf.extend_from_slice(digits.as_bytes());
        buf.extend_from_slice(b"\">");
        let mut overflow = false;
        let parsed = plain::cells(raw, |c, cell| {
            if !self.action.row() && c < self.at {
                buf.extend_from_slice(cell);
                return;
            }
            let new_col = if self.action.row() {
                c
            } else {
                match self.index(c) {
                    Ok(Some(n)) => n,
                    Ok(None) => return,
                    Err(_) => {
                        overflow = true;
                        return;
                    }
                }
            };
            // The plain reader has proven the opening is exactly <c r="An".
            // Keep all following attributes, style IDs and value bytes.
            const ADDR: &[u8] = b"<c r=\"";
            let Some(pos) = memchr::memchr(b'"', &cell[ADDR.len()..]) else {
                overflow = true;
                return;
            };
            while letters.len() <= new_col {
                letters.push(column(letters.len()));
            }
            buf.extend_from_slice(ADDR);
            buf.extend_from_slice(letters[new_col].as_bytes());
            buf.extend_from_slice(digits.as_bytes());
            buf.extend_from_slice(&cell[ADDR.len() + pos..]);
        });
        if !parsed.is_some_and(|row| row.number == number && row.len == raw.len()) {
            return Ok(false);
        }
        ensure!(!overflow, "插入后会超过工作表边界");
        buf.extend_from_slice(b"</row>");
        Ok(true)
    }
}
