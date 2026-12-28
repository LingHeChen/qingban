//! Literal search for editors whose positions are Unicode scalar offsets.
//! Never expose offsets into a temporary lowercase buffer to the editor.
use std::{borrow::Cow, ops::Range};

pub(in crate::editor) struct Literal {
    needle: String,
    sensitive: bool,
}
impl Literal {
    pub(in crate::editor) fn new(query: &str, sensitive: bool) -> Self {
        let needle = if sensitive {
            query.into()
        } else {
            query.chars().flat_map(char::to_lowercase).collect()
        };
        Self { needle, sensitive }
    }
    pub(in crate::editor) fn bytes(&self, text: &str, limit: usize) -> Vec<Range<usize>> {
        let mut last = 0;
        let mut used = 0;
        let mut offset = |n: usize| {
            used += text[used..]
                .char_indices()
                .nth(n - last)
                .map_or(text.len() - used, |(j, _)| j);
            last = n;
            used
        };
        self.ranges(text, limit)
            .into_iter()
            .map(|r| offset(r.start)..offset(r.end))
            .collect()
    }
    pub(in crate::editor) fn ranges(&self, text: &str, limit: usize) -> Vec<Range<usize>> {
        if limit == 0 || self.needle.is_empty() || text.is_empty() {
            return Vec::new();
        }
        // Lowercasing may expand a single character, e.g. dotted capital I.
        // Record only those intervals. Most scripts need no separate mapping.
        let mut expanded = Vec::new();
        let source = if self.sensitive {
            Cow::Borrowed(text)
        } else if text.is_ascii() {
            Cow::Owned(text.to_ascii_lowercase())
        } else {
            let mut folded = String::with_capacity(text.len());
            let mut pos = 0;
            for ch in text.chars() {
                let lower = ch.to_lowercase();
                let len = lower.clone().count();
                if len > 1 {
                    expanded.extend(pos + 1..pos + len);
                }
                folded.extend(lower);
                pos += len;
            }
            Cow::Owned(folded)
        };
        let original = |at: usize| match expanded.binary_search(&at) {
            Ok(_) => None,
            Err(skipped) => Some(at - skipped),
        };
        let (mut byte, mut pos) = (0, 0);
        let width = self.needle.chars().count();
        source
            .match_indices(&self.needle)
            .filter_map(|(start, found)| {
                pos += source[byte..start].chars().count();
                let a = pos;
                pos += width;
                byte = start + found.len();
                Some(original(a)?..original(pos)?)
            })
            .take(limit)
            .collect()
    }
}

#[test]
fn word_literal_maps_original_characters_and_excludes_partial_expansions() {
    assert_eq!(Literal::new("a", false).ranges("甲İa A", 12), [2..3, 4..5]);
    assert_eq!(
        Literal::new("i", false).ranges("İi", 12).first(),
        Some(&(1..2))
    );
    assert_eq!(
        Literal::new("i\u{307}", false).ranges("İi", 12).first(),
        Some(&(0..1))
    );
    assert!(Literal::new("a", true).ranges("A", 12).is_empty());
}
