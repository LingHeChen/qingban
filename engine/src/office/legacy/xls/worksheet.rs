use super::*;

#[derive(Default)]
struct Layout<'a> {
    cols: BTreeMap<usize, (usize, f32, bool)>,
    rows: BTreeMap<usize, (f32, bool)>,
    merges: Vec<(Coord, Coord)>,
    shared: BTreeMap<Coord, (Coord, &'a [u8])>,
    print: print::Page,
    protected: bool,
    charts: bool,
    frozen: bool,
    pane: Coord,
    grid: Option<bool>,
    default_height: Option<f32>,
}

// Metadata such as pane, merges and shared expressions may follow cells.
// Walking the byte slices twice avoids keeping a second copy of cell data.
impl<'a> Layout<'a> {
    fn parse(mut data: Records<'a>, ctx: &ContextData<'_>, name: &str, path: &str) -> Result<Self> {
        let mut layout = Self::default();
        let mut depth = 0;
        let mut anchor = None;
        loop {
            let (kind, b) = data.read()?;
            ctx.progress.check()?;
            match kind {
                0x809 => {
                    if depth == 0 && word(b, 2)? == 0x20 {
                        if let Ok(chart) = charts::read(data, ctx, name, anchor.take()) {
                            ctx.charts.push(path, chart)?;
                            layout.charts = true;
                        } else {
                            ctx.objects.set(true);
                        }
                    }
                    depth += 1;
                }
                0xa if depth > 0 => depth -= 1,
                0xa => break,
                _ if depth != 0 => {}
                0x1b | 0x26..=0x29 | 0xa1 => layout.print.accept(kind, b)?,
                0x12 => layout.protected = word(b, 0)? != 0,
                0x7d => {
                    let start = word(b, 0)?;
                    let end = word(b, 2)?.min(255);
                    if start <= end {
                        layout.cols.insert(
                            start,
                            (end, word(b, 4)? as f32 / 256., word(b, 8)? & 1 != 0),
                        );
                    }
                }
                0x208 => {
                    let options = word(b, 12)?;
                    if options & 0x60 != 0 {
                        let height = (word(b, 6)? & 0x7fff) as f32 / 20.;
                        layout.rows.insert(word(b, 0)?, (height, options & 32 != 0));
                    }
                }
                0x225 => layout.default_height = Some(word(b, 2)? as f32 / 20.),
                0x23e => {
                    let flags = word(b, 0)?;
                    layout.frozen = flags & 8 != 0;
                    layout.grid = Some(flags & 2 != 0);
                }
                0x41 => layout.pane = (word(b, 2)?, word(b, 0)?),
                0xe5 => {
                    let count = word(b, 0)?;
                    ensure!(layout.merges.len() + count <= 1_000_000, "合并单元格过多");
                    for r in slice(b, 2, 8 * count)?.chunks_exact(8) {
                        let from = (word(r, 0)?, word(r, 4)?);
                        let to = (word(r, 2)?, word(r, 6)?);
                        ensure!(
                            from.0 <= to.0 && from.1 <= to.1 && to.1 < 256,
                            "合并区域不正确"
                        );
                        layout.merges.push((from, to));
                    }
                }
                0x4bc => {
                    let anchor = (word(b, 0)?, byte(b, 4)? as usize);
                    let end = (word(b, 2)?, byte(b, 5)? as usize);
                    let tokens = slice(b, 10, word(b, 8)?)?;
                    ensure!(layout.shared.len() < 262144, "共享公式过多");
                    layout.shared.insert(anchor, (end, tokens));
                }
                0xec => anchor = charts::anchor(b),
                0x5d if word(b, 4).ok() != Some(5) => {
                    anchor = None;
                    ctx.objects.set(true);
                }
                _ => {}
            }
        }
        Ok(layout)
    }

    fn start(&self, out: &mut dyn Write) -> Result<()> {
        let grid = u8::from(self.grid.unwrap_or(true));
        write!(
            out,
            r#"<worksheet xmlns="{NS}"><sheetViews><sheetView workbookViewId="0" showGridLines="{grid}">"#
        )?;
        if self.frozen && self.pane != (0, 0) {
            let (y, x) = self.pane;
            let active = if x == 0 {
                "bottomLeft"
            } else if y == 0 {
                "topRight"
            } else {
                "bottomRight"
            };
            write!(
                out,
                r#"<pane xSplit="{x}" ySplit="{y}" topLeftCell="{}" activePane="{active}" state="frozen"/>"#,
                address(self.pane)
            )?;
        }
        out.write_all(b"</sheetView></sheetViews>")?;
        if let Some(h) = self.default_height {
            write!(out, r#"<sheetFormatPr defaultRowHeight="{h}"/>"#)?;
        }
        if !self.cols.is_empty() {
            out.write_all(b"<cols>")?;
            for (&start, &(end, width, hidden)) in &self.cols {
                write!(
                    out,
                    r#"<col min="{}" max="{}" width="{width}" customWidth="1" hidden="{}"/>"#,
                    start + 1,
                    end + 1,
                    u8::from(hidden)
                )?;
            }
            out.write_all(b"</cols>")?;
        }
        out.write_all(b"<sheetData>")?;
        Ok(())
    }

    fn end(&self, out: &mut dyn Write) -> Result<()> {
        out.write_all(b"</sheetData>")?;
        if self.protected {
            out.write_all(br#"<sheetProtection sheet="1"/>"#)?;
        }
        if !self.merges.is_empty() {
            write!(out, r#"<mergeCells count="{}">"#, self.merges.len())?;
            for &(first, last) in &self.merges {
                write!(
                    out,
                    r#"<mergeCell ref="{}:{}"/>"#,
                    address(first),
                    address(last)
                )?;
            }
            out.write_all(b"</mergeCells>")?;
        }
        self.print.write(out)?;
        if self.charts {
            write!(out, r#"<drawing xmlns:r="{REL}" r:id="legacyDrawing"/>"#)?;
        }
        out.write_all(b"</worksheet>")?;
        Ok(())
    }

    fn tokens<'b>(&'b self, b: &'b [u8], at: Coord) -> Option<&'b [u8]> {
        if b.first() != Some(&1) {
            return Some(b);
        }
        let first = (word(b, 1).ok()?, word(b, 3).ok()?);
        let &(last, tokens) = self.shared.get(&first)?;
        (at.0 >= first.0 && at.1 >= first.1 && at.0 <= last.0 && at.1 <= last.1).then_some(tokens)
    }
}

fn rk(raw: usize) -> Result<f64> {
    let n = if raw & 2 != 0 {
        ((raw as i32) >> 2) as f64
    } else {
        f64::from_bits(((raw & !3) as u64) << 32)
    };
    ensure!(n.is_finite(), "工作簿压缩数值无效");
    Ok(if raw & 1 != 0 { n / 100. } else { n })
}

enum Value {
    Empty,
    Number(f64),
    Text(String),
    Shared(usize),
    Bool(bool),
    Error(u8),
}
impl Value {
    fn emit(&self, out: &mut dyn Write, style: usize, at: Coord, expr: Option<&str>) -> Result<()> {
        let ty = match self {
            Self::Number(_) | Self::Empty => "n",
            Self::Shared(_) => "s",
            Self::Bool(_) => "b",
            Self::Error(_) => "e",
            Self::Text(_) if expr.is_some() => "str",
            Self::Text(_) => "inlineStr",
        };
        write!(out, r#"<c r="{}" s="{style}" t="{ty}">"#, address(at))?;
        if let Some(f) = expr {
            write!(out, "<f>{}</f>", esc(f))?;
        }
        match self {
            Self::Empty => {}
            Self::Number(n) => write!(out, "<v>{n}</v>")?,
            Self::Shared(i) => write!(out, "<v>{i}</v>")?,
            Self::Bool(b) => write!(out, "<v>{}</v>", u8::from(*b))?,
            Self::Error(e) => write!(out, "<v>{}</v>", formula::error(*e))?,
            Self::Text(s) if expr.is_some() => write!(out, "<v>{}</v>", esc(s))?,
            Self::Text(s) => write!(out, r#"<is><t xml:space="preserve">{}</t></is>"#, esc(s))?,
        }
        out.write_all(b"</c>")?;
        Ok(())
    }
    fn cached(b: &[u8], mut tail: Records<'_>) -> Result<Self> {
        if word(b, 12)? != 65535 {
            return Ok(Self::Number(number(b, 6)?));
        }
        Ok(match b[6] {
            0 => {
                while matches!(tail.peek(), Some(0x4bc | 0x221 | 0x236)) {
                    tail.read()?;
                }
                if tail.peek() == Some(0x207) {
                    let (_, s) = tail.read()?;
                    Self::Text(Strings::new(s, tail).read(false)?)
                } else {
                    Self::Empty
                }
            }
            1 => Self::Bool(b[8] != 0),
            2 => Self::Error(b[8]),
            _ => Self::Empty,
        })
    }
}

pub(super) fn write_sheet(
    out: &mut dyn Write,
    bytes: &[u8],
    ctx: &ContextData<'_>,
    name: &str,
    path: &str,
) -> Result<()> {
    let mut data = Records(bytes);
    data.start(0x10)?;
    let layout = Layout::parse(data, ctx, name, path)?;
    let mut out = BufWriter::new(out);
    layout.start(&mut out)?;
    let mut current = None;
    let mut depth = 0;
    let mut rows = layout.rows.iter().peekable();
    loop {
        let (kind, b) = data.read()?;
        ctx.progress.check()?;
        match kind {
            0x809 => {
                depth += 1;
                continue;
            }
            0xa if depth > 0 => {
                depth -= 1;
                continue;
            }
            0xa => break,
            _ if depth != 0 => continue,
            0x6 | 0x201 | 0x203 | 0x204 | 0x205 | 0x27e | 0xbd | 0xbe | 0xd6 | 0xfd => {}
            _ => continue,
        }
        let row = word(b, 0)?;
        if current != Some(row) {
            if row % 128 == 0 {
                ctx.progress.report(
                    20 + 65 * (ctx.processed.get() + bytes.len() - data.0.len())
                        / ctx.sheet_bytes.max(1),
                )?;
            }
            if let Some(prev) = current {
                ensure!(prev < row, "工作表行顺序异常");
                out.write_all(b"</row>")?;
            }
            while let Some((&r, &(height, hidden))) = rows.next_if(|(r, _)| **r < row) {
                write!(
                    out,
                    r#"<row r="{}" ht="{height}" customHeight="1" hidden="{}"/>"#,
                    r + 1,
                    u8::from(hidden)
                )?;
            }
            write!(out, r#"<row r="{}""#, row + 1)?;
            if let Some((_, &(height, hidden))) = rows.next_if(|(r, _)| **r == row) {
                write!(
                    out,
                    r#" ht="{height}" customHeight="1" hidden="{}""#,
                    u8::from(hidden)
                )?;
            }
            out.write_all(b">")?;
            current = Some(row);
        }
        let start = word(b, 2)?;
        let end = if matches!(kind, 0xbd | 0xbe) {
            word(b, b.len() - 2)?
        } else {
            start
        };
        ensure!(start <= end && end < 256, "工作表列号无效");
        ctx.cells.set(ctx.cells.get() + end - start + 1);
        ensure!(
            ctx.cells.get() <= 32_000_000,
            "旧版工作簿单元格数量超过上限"
        );
        for col in start..=end {
            let at = (row, col);
            let pos = 4 + (col - start) * if kind == 0xbd { 6 } else { 2 };
            let style = word(b, pos)?;
            ensure!(style < ctx.styles, "单元格样式编号无效");
            let mut expr = None;
            let value = match kind {
                0xfd => {
                    let index = dword(b, 6)?;
                    ensure!(index < ctx.strings, "共享文本编号无效");
                    Value::Shared(index)
                }
                0x204 | 0xd6 => Value::Text(Strings::new(&b[6..], data).read(false)?),
                0x203 => Value::Number(number(b, 6)?),
                0x27e | 0xbd => Value::Number(rk(dword(b, pos + 2)?)?),
                0x205 => {
                    if byte(b, 7)? == 0 {
                        Value::Bool(b[6] != 0)
                    } else {
                        Value::Error(b[6])
                    }
                }
                0x6 => {
                    let cached = Value::cached(b, data)?;
                    let raw = slice(b, 22, word(b, 20)?)?;
                    if let Some(tokens) = layout.tokens(raw, at) {
                        ctx.formula_bytes
                            .set(ctx.formula_bytes.get() + tokens.len());
                        ensure!(ctx.formula_bytes.get() <= LIMIT, "工作簿共享公式展开后过大");
                        expr = formula::decode(tokens, at, ctx.links);
                    }
                    if expr.is_none() {
                        let count = if matches!(cached, Value::Empty) {
                            &ctx.no_value
                        } else {
                            &ctx.lost
                        };
                        count.set(count.get() + 1);
                    }
                    cached
                }
                _ => Value::Empty,
            };
            value.emit(&mut out, style, at, expr.as_deref())?;
        }
    }
    if current.is_some() {
        out.write_all(b"</row>")?;
    }
    for (&r, &(height, hidden)) in rows {
        write!(
            out,
            r#"<row r="{}" ht="{height}" customHeight="1" hidden="{}"/>"#,
            r + 1,
            u8::from(hidden)
        )?;
    }
    ctx.processed.set(ctx.processed.get() + bytes.len());
    layout.end(&mut out)?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_rk_and_decimals() {
        assert_eq!(rk(((-1234_i32 as u32) << 2 | 3) as usize).unwrap(), -12.34);
        assert_eq!(rk((42.5f64.to_bits() >> 32) as usize).unwrap(), 42.5);
    }
}
