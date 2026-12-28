//! A narrow fast path for flat exports. Recognize only a whole, ordered row
//! of numeric values or shared-string references. Anything else (including a
//! split block, formula, rich text, whitespace, or extension) stays with the
//! regular XML parser. The XML itself remains the source of truth.
use super::COLS;

pub(super) struct Row {
    pub number: usize,
    pub len: usize,
    pub last_col: usize,
}
#[derive(Clone, Copy)]
pub(super) struct Value<'a> {
    pub col: usize,
    pub style: usize,
    pub shared: bool,
    pub inline: bool,
    pub raw: &'a str,
}

fn digits(s: &[u8]) -> Option<(usize, &[u8])> {
    let mut n = 0;
    let mut len = 0;
    while let Some(&c) = s.get(len) {
        if !c.is_ascii_digit() {
            break;
        }
        if len >= 9 {
            return None;
        }
        n = n * 10 + usize::from(c - b'0');
        len += 1;
    }
    (len != 0).then_some((n, &s[len..]))
}

pub(super) fn read<'a>(input: &'a [u8], mut visit: impl FnMut(Value<'a>)) -> Option<Row> {
    parse::<false>(input, |value, _| visit(value))
}

// Indexing and read-only scans leave the original row untouched. Escaped,
// multiline and rich text stay with the full XML parser.
pub(super) fn projected<'a>(input: &'a [u8], mut visit: impl FnMut(Value<'a>)) -> Option<Row> {
    parse::<true>(input, |value, _| visit(value))
}

/// Supply the exact original cell bytes for address-only edits. As for all
/// speculative reads, discard the callbacks if the row does not match in full.
pub(super) fn cells<'a>(input: &'a [u8], mut visit: impl FnMut(usize, &'a [u8])) -> Option<Row> {
    parse::<true>(input, |v, cell| visit(v.col, cell))
}

fn parse<'a, const INLINE: bool>(
    input: &'a [u8],
    mut visit: impl FnMut(Value<'a>, &'a [u8]),
) -> Option<Row> {
    let start = input.strip_prefix(b"<row r=\"")?;
    let (r, rest) = digits(start)?;
    let number = r.checked_sub(1)?;
    let mut s = rest.strip_prefix(b"\">")?;
    let row_id = &start[..start.len() - rest.len() + 1];
    let mut last = 0;
    while let Some(addr) = s.strip_prefix(b"<c r=\"") {
        let cell = s;
        let mut col = 0;
        let mut k = 0;
        while let Some(&b) = addr.get(k) {
            if !b.is_ascii_uppercase() {
                break;
            }
            if k >= 3 {
                return None;
            }
            col = col * 26 + usize::from(b - b'A' + 1);
            k += 1;
        }
        if col <= last || col > COLS {
            return None;
        }
        last = col;
        s = addr[k..].strip_prefix(row_id)?;
        let mut shared = false;
        let mut inline = false;
        let mut style = None;
        let mut typ = false;
        while s.first() == Some(&b' ') {
            if let Some(rest) = s.strip_prefix(b" s=\"") {
                if style.is_some() {
                    return None;
                }
                let (id, rest) = digits(rest)?;
                style = Some(id);
                s = rest.strip_prefix(b"\"")?;
            } else {
                let rest = s.strip_prefix(b" t=\"")?;
                if typ {
                    return None;
                }
                typ = true;
                if INLINE && let Some(rest) = rest.strip_prefix(b"inlineStr\"") {
                    inline = true;
                    s = rest;
                    continue;
                }
                shared = match rest.first()? {
                    b's' => true,
                    b'n' => false,
                    _ => return None,
                };
                s = rest[1..].strip_prefix(b"\"")?;
            }
        }
        if inline {
            let value = s.strip_prefix(b"><is><t>")?;
            let len = memchr::memchr2(b'<', b'&', value)?;
            s = value[len..].strip_prefix(b"</t></is></c>")?;
            let raw = std::str::from_utf8(&value[..len]).ok()?;
            if raw
                .chars()
                .any(|c| c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}'))
                || raw.contains("]]>")
            {
                return None;
            }
            visit(
                Value {
                    col: col - 1,
                    style: style.unwrap_or_default(),
                    shared: false,
                    inline: true,
                    raw,
                },
                &cell[..cell.len() - s.len()],
            );
            continue;
        }
        let value = s.strip_prefix(b"><v>")?;
        let mut len = 0;
        while let Some(c) = value.get(len) {
            if !matches!(c, b'0'..=b'9' | b'.' | b'+' | b'-' | b'E' | b'e') {
                break;
            }
            len += 1;
        }
        if len == 0 {
            return None;
        }
        s = value[len..].strip_prefix(b"</v></c>")?;
        visit(
            Value {
                col: col - 1,
                style: style.unwrap_or(0),
                shared,
                inline: false,
                raw: std::str::from_utf8(&value[..len]).ok()?,
            },
            &cell[..cell.len() - s.len()],
        );
    }
    if last == 0 || !s.starts_with(b"</row>") {
        return None;
    }
    Some(Row {
        number,
        len: input.len() - s.len() + 6,
        last_col: last - 1,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projected_inline_text_only_accepts_complete_literals() {
        let valid = r#"<row r="17"><c r="C17" s="1" t="inlineStr"><is><t>门店 03</t></is></c><c r="D17"><v>1</v></c></row>"#;
        let mut values = vec![];
        let row = projected(valid.as_bytes(), |v| values.push(v)).unwrap();
        assert!(values[0].inline && !values[1].inline);
        assert_eq!(
            (row.number, row.len, values[0].raw, values[1].raw),
            (16, valid.len(), "门店 03", "1")
        );
        for n in 0..valid.len() {
            assert!(projected(&valid.as_bytes()[..n], |_| {}).is_none());
        }
        for special in ["A&amp;B", "a\rb", "x</t><t>y", "<![CDATA[原文]]>", "]]>"] {
            assert!(projected(valid.replace("门店 03", special).as_bytes(), |_| {}).is_none());
        }
    }
    #[test]
    fn fallback_for_noncanonical_markup() {
        for x in [
            r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c></row>"#,
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>1</t></is></c></row>"#,
            r#"<row r="1"><c r="A1"><v>1</v></c>"#,
            r#"<row r="1"><c r="A2"><v>1</v></c></row>"#,
            r#"<row r="1"><c r="XFE1"><v>1</v></c></row>"#,
            r#"<row r="1"#,
            r#"<row r="1"><c r="A1"><v>1</v></c><!-- <row/> --></row>"#,
        ] {
            assert!(read(x.as_bytes(), |_| {}).is_none());
        }
        let r=br#"<row r="14"><c r="A14" t="s" s="2"><v>151</v></c><c r="AC14" s="1" t="n"><v>1.0E-4</v></c></row>"#;
        let mut v = vec![];
        let p = read(r, |x| v.push(x)).unwrap();
        assert_eq!((p.number, p.len, p.last_col), (13, r.len(), 28));
        assert_eq!(
            (v[0].col, v[0].shared, v[0].style, v[1].raw),
            (0, true, 2, "1.0E-4")
        );
        for n in 0..r.len() {
            assert!(read(&r[..n], |_| {}).is_none());
        }
    }
}
