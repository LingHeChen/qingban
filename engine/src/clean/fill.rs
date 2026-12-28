//! A directional fill reads only the original values, in the order the user
//! sees. Never chain calculations through cells that have already been filled.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fill {
    Above,
    Below,
    Fixed { value: String, as_text: bool },
}

#[derive(Default)]
struct Source {
    at: Option<Coord>,
    resolved: Option<(String, bool)>,
}

fn check_text(value: &str) -> Result<()> {
    ensure!(
        value.encode_utf16().count() <= 32767,
        "填充值超过单元格长度限制"
    );
    let invalid = |c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}');
    ensure!(!value.chars().any(invalid), "填充值含有无效字符");
    Ok(())
}

impl Source {
    fn resolve(&mut self, sheet: &Sheet, calc: &mut Calc<'_>) -> Result<Option<(&str, bool)>> {
        let Some(at) = self.at else {
            return Ok(None);
        };
        if self.resolved.is_none() {
            let resolved = if !sheet.is_csv() && sheet.is_formula(at) {
                formula_value(calc, at)?
            } else {
                (sheet.literal_text(at).into_owned(), sheet.is_literal(at))
            };
            if !sheet.is_csv() {
                check_text(&resolved.0).map_err(|e| anyhow::anyhow!("{} {e}", address(at)))?;
            }
            self.resolved = Some(resolved);
        }
        Ok(self.resolved.as_ref().map(|(s, text)| (s.as_str(), *text)))
    }
}

impl Fill {
    pub(super) fn prepare(
        &self,
        request: &Request,
        mut book: Book,
        rows: &[usize],
        mut preview: Preview,
        stop: &AtomicBool,
    ) -> Result<Preview> {
        let sheet = &book.sheets[request.sheet];
        if let Self::Fixed { value, .. } = self {
            ensure!(!value.is_empty(), "请输入要填入的内容");
            check_text(value)?;
        }
        let mut columns: Vec<_> = (request.from.1..=request.to.1)
            .filter(|&c| request.include_hidden || !sheet.column_hidden(c))
            .map(|c| (c, Source::default()))
            .collect();
        ensure!(!columns.is_empty(), "没有可填充的可见列");
        ensure!(
            rows.len() <= MAX_CELLS / columns.len(),
            "选区超过 200 万格，请分批填充"
        );
        let mut calc = Calc::workbook(&book, request.sheet).cancellable(stop);
        let mut output = sheet.clone();
        let mut checks = Default::default();
        let mut bytes = 0;
        for idx in 0..rows.len() {
            check(stop)?;
            let row = rows[if *self == Self::Below {
                rows.len() - 1 - idx
            } else {
                idx
            }];
            for (c, src) in &mut columns {
                let at = (row, *c);
                if sheet.merged_bounds(at) != (at, at) {
                    *src = Source::default();
                    continue;
                }
                if !sheet.input(at).is_empty() {
                    src.at = Some(at);
                    src.resolved = None;
                    continue;
                }
                let (origin, raw, literal) = match self {
                    Self::Fixed { value, as_text } => (None, value.as_str(), *as_text),
                    _ => {
                        let origin = src.at;
                        let Some((s, literal)) = src
                            .resolve(sheet, &mut calc)?
                            .filter(|(s, _)| !s.is_empty())
                        else {
                            preview.skipped_blank += 1;
                            continue;
                        };
                        (origin, s, literal)
                    }
                };
                ensure!(!sheet.locked(at), "{} 受保护，请调整选区", address(at));
                bytes += raw.len() + std::mem::size_of::<(Coord, String)>();
                ensure!(bytes <= MAX_BYTES, "填充结果超过 96 MiB，请分批处理");
                output.fill_value(sheet, at, raw, literal, &mut checks)?;
                preview.affected += 1;
                if sheet.row_hidden(row) || sheet.column_hidden(*c) {
                    preview.hidden_affected += 1;
                }
                if preview.examples.len() < SAMPLE {
                    preview.examples.push(Example {
                        at,
                        matches: origin,
                        fields: vec![sample(raw)],
                    });
                }
            }
        }
        if preview.affected != 0 {
            if !sheet.is_csv() {
                output.check_fill_ranges(sheet, request.from.1, stop)?;
            }
            book.sheets[request.sheet] = output;
            preview.output = Some(book.compact_split(request.sheet, stop)?);
        }
        check(stop)?;
        Ok(preview)
    }
}
