//! XLSX stores a reserved namespace on a subset of modern formulas.
//! Change only function calls we implement. A quoted literal, a structured
//! reference or the name of a workbook-scoped macro is user data.
use std::borrow::Cow;

const PREFIX: &str = "_xlfn.";

fn namespaced(name: &str) -> bool {
    matches!(
        name,
        "CONCAT"
            | "DAYS"
            | "IFNA"
            | "IFS"
            | "ISOWEEKNUM"
            | "MAXIFS"
            | "MINIFS"
            | "PERCENTILE.EXC"
            | "PERCENTILE.INC"
            | "QUARTILE.EXC"
            | "QUARTILE.INC"
            | "RANK.AVG"
            | "RANK.EQ"
            | "STDEV.P"
            | "STDEV.S"
            | "TEXTJOIN"
            | "UNIQUE"
            | "VAR.P"
            | "VAR.S"
            | "XLOOKUP"
            | "XMATCH"
    )
}

pub(in crate::office) fn input_formula(text: &str) -> Cow<'_, str> {
    if text.contains('_') {
        translate(text, false)
    } else {
        Cow::Borrowed(text)
    }
}

pub(in crate::office) fn file_formula(text: &str) -> Cow<'_, str> {
    if text.contains('(') {
        translate(text, true)
    } else {
        Cow::Borrowed(text)
    }
}

fn translate(text: &str, writing: bool) -> Cow<'_, str> {
    let mut out = String::new();
    let mut copied = 0;
    let mut quote = None;
    let mut brackets = 0usize;
    let mut first = 0;
    for (end, ch) in text.char_indices() {
        if let Some(mark) = quote {
            if mark == ch {
                quote = None;
            }
            first = end + ch.len_utf8();
            continue;
        }
        if ch == '[' {
            brackets += 1;
        } else if brackets > 0 {
            if ch == ']' {
                brackets -= 1;
            }
        } else if ch == '"' || ch == '\'' {
            // Doubled quotation marks close and reopen without any gap.
            quote = Some(ch);
        } else if ch.is_alphanumeric() || matches!(ch, '.' | '_' | '\\' | '$') {
            continue;
        } else if ch == '(' && first < end && !text[..first].ends_with('!') {
            let token = &text[first..end];
            let name = if writing {
                Some(token)
            } else {
                token
                    .get(..PREFIX.len())
                    .filter(|s| s.eq_ignore_ascii_case(PREFIX))
                    .map(|_| &token[PREFIX.len()..])
            };
            if let Some(name) = name
                && name.len() <= 16
            {
                let canonical = name.to_ascii_uppercase();
                if namespaced(&canonical) {
                    out.push_str(&text[copied..first]);
                    if writing {
                        out.push_str(PREFIX);
                    }
                    out.push_str(&canonical);
                    copied = end;
                }
            }
        }
        first = end + ch.len_utf8();
    }
    if copied == 0 {
        Cow::Borrowed(text)
    } else {
        out.push_str(&text[copied..]);
        Cow::Owned(out)
    }
}

#[test]
fn reserve_only_real_function_names_in_the_xlsx_stream() {
    let formula = r#"IFNA(RANK.EQ(A2,'表''名 RANK.EQ('!C:C),"x""XLOOKUP(""")+Table1[STDEV.P(]+OTHER(XLOOKUP(1,A:A,B:B))"#;
    let xml = r#"_xlfn.IFNA(_xlfn.RANK.EQ(A2,'表''名 RANK.EQ('!C:C),"x""XLOOKUP(""")+Table1[STDEV.P(]+OTHER(_xlfn.XLOOKUP(1,A:A,B:B))"#;
    assert_eq!(file_formula(formula), xml);
    assert_eq!(input_formula(xml), formula);
    assert_eq!(file_formula(xml), xml);
    assert_eq!(file_formula("var.s(B:B)"), "_xlfn.VAR.S(B:B)");
    let keep = r#"_xlfn.UNKNOWN(1)+[a]b!XLOOKUP(1)+WORKDAY.INTL(B1,5,11)+中文RANK.AVG(1)"#;
    assert_eq!(file_formula(keep), keep);
    assert_eq!(input_formula(keep), keep);
}
