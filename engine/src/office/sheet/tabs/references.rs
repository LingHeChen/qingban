//! Excel qualifiers are names before "!", not string literals, column names,
//! fragments of longer names, or references to an external workbook.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct References<'a> {
    pub from: &'a str,
    /// Removing a referenced sheet must fail before any live state changes.
    pub to: Option<&'a str>,
}

impl<'a> References<'a> {
    pub fn replace(self) -> Result<&'a str> {
        self.to.with_context(|| {
            format!(
                "其他工作表、图表或名称仍引用「{}」，请先更改引用",
                self.from
            )
        })
    }
    pub fn matches(self, s: &str) -> bool {
        s.eq_ignore_ascii_case(self.from) || s.to_lowercase() == self.from.to_lowercase()
    }
    pub fn formula(self, source: &str) -> Result<String> {
        if !source.contains('!') {
            return Ok(source.to_owned());
        }
        let mut changes = Vec::new();
        let mut iter = source.char_indices().peekable();
        let mut inside = 0usize;
        let mut token = 0;
        let mut quote = None;
        while let Some((i, c)) = iter.next() {
            if c == '"' && inside == 0 {
                // An Excel string can contain doubled quotes. The next quote
                // opens the adjacent part, so neither part is interpreted.
                for (_, ch) in iter.by_ref() {
                    if ch == '"' {
                        break;
                    }
                }
                quote = None;
                token = iter.peek().map_or(source.len(), |&(p, _)| p);
            } else if c == '[' {
                inside += 1;
            } else if c == ']' {
                inside = inside.saturating_sub(1);
                quote = None;
                token = i + 1;
            } else if inside != 0 {
                continue;
            } else if c == '\'' {
                let mut end = None;
                while let Some((pos, ch)) = iter.next() {
                    if ch == '\'' {
                        if iter.peek().is_some_and(|&(_, ch)| ch == '\'') {
                            iter.next();
                        } else {
                            end = Some(pos);
                            break;
                        }
                    }
                }
                let end = end.context("引用中有未闭合的工作表名")?;
                quote = Some((i, end));
                token = end + 1;
            } else if c == '!' {
                let (start, value) =
                    if let Some((start, end)) = quote.take().filter(|&(_, e)| e + 1 == i) {
                        (start, source[start + 1..end].replace("''", "'"))
                    } else {
                        (token, source[token..i].to_owned())
                    };
                let prev = source[..start].chars().next_back();
                if !value.contains(']') && !matches!(prev, Some(']' | '#')) {
                    if value.contains(':') {
                        ensure!(
                            !value.split(':').any(|n| self.matches(n)),
                            "工作簿有跨多表的三维引用，无法安全更改该名称"
                        );
                    } else if self.matches(&value) {
                        ensure!(
                            prev != Some(':'),
                            "工作簿有跨多表的三维引用，无法安全更改该名称"
                        );
                        changes.push((
                            start..i,
                            format!("'{}'", self.replace()?.replace('\'', "''")),
                        ));
                    } else if prev == Some(':') {
                        // E.g. Sheet1:Sheet3!B2, or Sheet1!A1:Sheet3!B2.
                        let left = source[..start - 1]
                            .rsplit(|c: char| !identifier(c))
                            .next()
                            .unwrap_or("");
                        ensure!(
                            !self.matches(left),
                            "工作簿有跨多表的三维引用，无法安全更改该名称"
                        );
                    }
                }
                token = i + 1;
            } else if !identifier(c) {
                token = i + c.len_utf8();
                quote = None;
            }
        }
        patch(source, changes)
    }
}

fn identifier(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\') || !c.is_ascii() && !c.is_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_external_and_literal_names_are_distinct() -> Result<()> {
        let refs = References {
            from: "Data",
            to: Some("周'报"),
        };
        let src =
            r#"SUM(Data!A1,DATA!B2,'Data'!C3,'[3]Data'!D4,[1]Data!E5,NotData!A1,"Data!A1",#REF!)"#;
        assert_eq!(
            refs.formula(src)?,
            r#"SUM('周''报'!A1,'周''报'!B2,'周''报'!C3,'[3]Data'!D4,[1]Data!E5,NotData!A1,"Data!A1",#REF!)"#
        );
        assert!(refs.formula("SUM(Data:Next!A1)").is_err());
        assert!(refs.formula("SUM('Data:Next'!A1)").is_err());
        let del = References {
            from: "周'报",
            to: None,
        };
        assert!(del.formula("'周''报'!$A$1").is_err());
        Ok(())
    }
}
