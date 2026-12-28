use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Delimiter {
    #[default]
    Comma,
    Semicolon,
    Tab,
    Space,
    Pipe,
    Newline,
    Custom(String),
}
impl Delimiter {
    fn width(&self, s: &str) -> Option<usize> {
        let first = s.chars().next()?;
        match self {
            Self::Comma if matches!(first, ',' | '，' | '、') => Some(first.len_utf8()),
            Self::Semicolon if matches!(first, ';' | '；') => Some(first.len_utf8()),
            Self::Tab if first == '\t' => Some(1),
            Self::Space if matches!(first, ' ' | '\u{3000}' | '\u{a0}') => Some(first.len_utf8()),
            Self::Pipe if matches!(first, '|' | '｜') => Some(first.len_utf8()),
            Self::Newline if first == '\r' && s.starts_with("\r\n") => Some(2),
            Self::Newline if matches!(first, '\n' | '\r') => Some(1),
            Self::Custom(sep) if !sep.is_empty() && s.starts_with(sep) => Some(sep.len()),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub delimiter: Delimiter,
    pub quotes: bool,
    pub merge: bool,
    pub append: bool,
}
impl Default for Split {
    fn default() -> Self {
        Self {
            delimiter: Delimiter::Comma,
            quotes: true,
            merge: false,
            append: false,
        }
    }
}

impl Split {
    fn fields(&self, mut s: &str, trim: bool) -> Result<Vec<String>> {
        let mut fields = Vec::new();
        let mut field = String::new();
        let mut in_quotes = false;
        let mut closed = false;
        let push = |parts: &mut Vec<_>, mut field: String| -> Result<()> {
            ensure!(parts.len() < COLS, "拆分结果超过工作表列数");
            if trim {
                field = field.trim().to_owned();
            }
            parts.push(field);
            Ok(())
        };
        while !s.is_empty() {
            if !in_quotes && let Some(len) = self.delimiter.width(s) {
                push(&mut fields, std::mem::take(&mut field))?;
                s = &s[len..];
                if self.merge {
                    while let Some(len) = self.delimiter.width(s) {
                        s = &s[len..];
                    }
                }
                closed = false;
                continue;
            }
            let ch = s.chars().next().unwrap();
            s = &s[ch.len_utf8()..];
            if self.quotes && ch == '"' {
                if in_quotes {
                    if let Some(next) = s.strip_prefix('"') {
                        field.push('"');
                        s = next;
                    } else {
                        in_quotes = false;
                        closed = true;
                    }
                    continue;
                }
                if !closed && (field.is_empty() || (trim && field.trim().is_empty())) {
                    in_quotes = true;
                    continue;
                }
            }
            ensure!(
                !closed || ch.is_whitespace(),
                "引号后有多余字符，可关闭「识别双引号」"
            );
            field.push(ch);
        }
        ensure!(!in_quotes, "双引号未闭合，请检查原文或关闭「识别双引号」");
        push(&mut fields, field)?;
        Ok(fields)
    }

    pub(super) fn prepare(
        &self,
        request: &Request,
        mut book: Book,
        rows: &[usize],
        mut preview: Preview,
        stop: &AtomicBool,
    ) -> Result<Preview> {
        ensure!(request.from.1 == request.to.1, "请只选择一列数据");
        if let Delimiter::Custom(sep) = &self.delimiter {
            ensure!(!sep.is_empty(), "请输入自定义分隔符");
            ensure!(sep.chars().count() <= 64, "分隔符请控制在 64 个字符内");
            ensure!(
                !self.quotes || !sep.contains('"'),
                "以双引号分列时请关闭「识别双引号」"
            );
        }
        let sheet = &book.sheets[request.sheet];
        let mut calc = Calc::workbook(&book, request.sheet).cancellable(stop);
        let src = request.from.1;
        ensure!(
            request.include_hidden || !sheet.column_hidden(src),
            "分列来源已隐藏，请选择可见列"
        );
        let start = if self.append {
            sheet.view_extent().1 + 1
        } else {
            src
        };
        preview.target = (start, start);
        let mut pending = Vec::new();
        let mut bytes = 0;
        let mut items = 0;
        for &row in rows {
            check(stop)?;
            let source = (row, src);
            let raw = value(sheet, &mut calc, source)?;
            if raw.is_empty() {
                preview.skipped_blank += 1;
                continue;
            }
            bytes += raw.len();
            ensure!(bytes <= MAX_BYTES, "原文超过 96 MiB，请缩小选区");
            let fields = self
                .fields(&raw, request.trim)
                .with_context(|| address(source))?;
            let matched = fields.len() > 1;
            if !matched && !self.append {
                continue;
            }
            ensure!(
                start + fields.len() <= COLS,
                "{} 的结果超出工作表最右列",
                address(source)
            );
            items += fields.len();
            ensure!(items <= MAX_CELLS, "分列结果超过 200 万格，请缩小选区");
            if matched {
                preview.affected += 1;
                if preview.examples.len() < SAMPLE {
                    preview.examples.push(Example {
                        at: source,
                        matches: None,
                        fields: fields.iter().take(5).map(|s| sample(s)).collect(),
                    });
                }
            }
            preview.target.1 = preview.target.1.max(start + fields.len() - 1);
            for (n, field) in fields.iter().enumerate() {
                let at = (row, start + n);
                ensure!(
                    request.include_hidden || !sheet.column_hidden(at.1),
                    "分列会写入隐藏列 {}，请改为追加到右侧",
                    column(at.1)
                );
                ensure!(
                    !sheet.locked(at) && sheet.visible_span(at) == (at.1, at.1),
                    "{} 受保护或属于合并单元格，无法分列",
                    address(at)
                );
                if !sheet.is_csv() {
                    ensure!(
                        field.encode_utf16().count() <= 32767,
                        "{} 的内容超过 Excel 单元格限制",
                        address(at)
                    );
                    ensure!(!field.chars().any(|c| matches!(c,'\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'|'\u{fffe}'|'\u{ffff}')),
                            "{} 含无效字符",address(at));
                }
                if sheet.is_formula(at) {
                    preview.formulas += 1;
                    preview.first_conflict.get_or_insert(at);
                } else if at != source
                    && !sheet.input(at).is_empty()
                    && sheet.literal_text(at).as_ref() != field
                {
                    preview.conflicts += 1;
                    preview.first_conflict.get_or_insert(at);
                }
            }
            pending.push((row, fields));
        }
        if preview.affected == 0 {
            return Ok(preview);
        }
        let sheet = &mut book.sheets[request.sheet];
        if !sheet.is_csv() {
            sheet.check_split_ranges(start, &pending, stop)?;
        }
        for (row, fields) in pending {
            check(stop)?;
            for (n, field) in fields.into_iter().enumerate() {
                let at = (row, start + n);
                if sheet.is_csv() {
                    sheet.set_split_csv(at, field);
                } else {
                    sheet.set_split_text(at, field);
                }
            }
        }
        preview.output = Some(book.compact_split(request.sheet, stop)?);
        check(stop)?;
        Ok(preview)
    }
}
