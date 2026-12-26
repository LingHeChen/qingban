use std::ops::Range;

pub(crate) struct Ordered {
    pub text: String,
    // UTF-16 range on screen and the corresponding start in the PDFium buffer.
    lines: Vec<(Range<usize>, usize)>,
}

impl Ordered {
    pub fn native_ranges(&self, range: Range<usize>) -> Vec<Range<usize>> {
        let mut output = Vec::new();
        for (line, offset) in &self.lines {
            let begin = line.start.max(range.start);
            let end = line.end.min(range.end);
            if begin < end {
                let start = offset + (begin - line.start);
                output.push(start..start + (end - begin));
            }
        }
        output
    }
}

// PDFium sometimes emits a footer immediately after the header because the
// two were drawn together. Correct only large jumps out of a margin; sorting
// the body by y would interleave independent columns. Offsets refer to the
// original UTF-16 buffer, including both halves of CRLF.
pub(crate) fn reorder(raw: &str, mut baseline: impl FnMut(i32) -> Option<f64>) -> Option<Ordered> {
    let mut lines = Vec::new();
    let mut offset = 0;
    let mut misplaced = false;
    let mut lowest = 1.0_f64;
    for line in raw.split_inclusive('\n') {
        // Don't hold the shared PDFium lock for unbounded coordinate lookups.
        if lines.len() >= 1024 || line.trim().is_empty() {
            return None;
        }
        let start = offset
            + line
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(char::len_utf16)
                .sum::<usize>();
        let y = baseline(i32::try_from(start).ok()?)?;
        if !(0.0..=1.0).contains(&y) {
            return None;
        }
        if (lowest < 0.08 || y > 0.92) && y - lowest > 0.25 {
            misplaced = true;
        }
        lowest = lowest.min(y);
        let band = if y > 0.92 {
            0
        } else if y < 0.08 {
            2
        } else {
            1
        };
        lines.push((band, line.trim_end_matches(['\r', '\n']), offset));
        offset += line.encode_utf16().count();
    }
    if !misplaced {
        return None;
    }
    lines.sort_by_key(|&(band, _, _)| band);
    let mut text = String::with_capacity(raw.len());
    let mut origins = Vec::with_capacity(lines.len());
    let mut at = 0;
    for (_, line, offset) in lines {
        if !text.is_empty() {
            text.push('\n');
            at += 1;
        }
        let end = at + line.encode_utf16().count();
        origins.push((at..end, offset));
        text.push_str(line);
        at = end;
    }
    if raw.ends_with('\n') {
        text.push('\n');
    }
    Some(Ordered {
        text,
        lines: origins,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_an_early_footer_without_interleaving_columns() {
        let text = "标题📄\r\n 页脚\r\n甲\r\n乙\r\n丙";
        let mut positions = [(0, 0.94), (7, 0.06), (11, 0.81), (14, 0.22), (17, 0.82)].into_iter();
        let ordered = reorder(text, |offset| {
            let (expected, y) = positions.next().unwrap();
            assert_eq!(offset, expected);
            Some(y)
        });
        let ordered = ordered.unwrap();
        assert_eq!(ordered.text, "标题📄\n甲\n乙\n丙\n 页脚");
        assert_eq!(ordered.native_ranges(9..14), [17..18, 6..9]);
        assert!(reorder(text, |_| None).is_none());
    }
}
