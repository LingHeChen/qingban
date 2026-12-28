//! Text ranges use Unicode character offsets, the unit of the editor's selection.
//! Store boundaries, not a separate style for every character.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub end: usize,
    pub style: Style,
}
fn push(runs: &mut Vec<Run>, n: usize, s: Style) {
    if n == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.style == s
    {
        last.end += n;
        return;
    }
    let end = runs.last().map_or(0, |r| r.end) + n;
    runs.push(Run { end, style: s });
}
fn fragment(runs: &[Run], range: Range<usize>, fallback: Style, output: &mut Vec<Run>) {
    if range.is_empty() {
        return;
    }
    let mut start = range.start;
    for run in &runs[runs.partition_point(|s| s.end <= start)..] {
        let end = range.end.min(run.end);
        push(output, end - start, run.style);
        start = end;
        if start == range.end {
            return;
        }
    }
    push(output, range.end - start, fallback);
}
pub(super) fn difference(a: &str, b: &str) -> (usize, usize) {
    let head = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    let common = a.chars().count().min(b.chars().count());
    let tail = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take(common - head)
        .take_while(|(a, b)| a == b)
        .count();
    (head, tail)
}
impl Paragraph {
    pub fn tracks_positions(&self) -> bool {
        !self.runs.is_empty()
            || !self.page_splits.is_empty()
            || !self.drawings.is_empty()
            || self.marks.is_some()
    }
    /// Use an independent fragment with the same run styles. Do not bring
    /// along unselected table cells, images, or a preceding page break.
    pub fn print_excerpt(&self, range: Range<usize>) -> Option<Self> {
        if range.is_empty() || range.end > self.text.chars().count() {
            return None;
        }
        let mut copy = self.clone();
        copy.split_text(range.end);
        let mut selected = copy.split_text(range.start);
        selected.indent = 0.;
        selected.list = None;
        selected.before = 0.;
        Some(selected)
    }
    pub(super) fn load_runs(
        &mut self,
        p: Node,
        base: Style,
        base_fonts: fonts::Fonts,
        styles: &Styles,
    ) {
        use unicode_segmentation::UnicodeSegmentation;
        for node in pieces(p) {
            if tag(node, "br") && attr(node, "type") == Some("page") {
                self.page_splits.push(self.runs.last().map_or(0, |r| r.end));
            }
            let mut st = base;
            let mut fonts = base_fonts;
            if let Some(props) = node.parent().and_then(|r| child(r, "rPr")) {
                styles.run(props, &mut st, &mut fonts);
            }
            let text = piece(node);
            if text.is_ascii() {
                st.font = fonts.at('a', st.font);
                push(&mut self.runs, text.len(), st);
            } else {
                // Assign combining marks and variation selectors to their base.
                for cluster in text.graphemes(true) {
                    let font = fonts.at(cluster.chars().next().unwrap(), st.font);
                    push(
                        &mut self.runs,
                        cluster.chars().count(),
                        Style { font, ..st },
                    );
                }
            }
        }
        if let Some(run) = self.runs.first() {
            self.style = run.style;
        }
        if self.runs.len() <= 1 {
            self.runs.clear();
        }
    }
    pub fn style_at(&self, index: usize) -> Style {
        let mut st = self
            .runs
            .get(self.runs.partition_point(|r| r.end <= index))
            .map_or(self.style, |r| r.style);
        st.align = self.style.align;
        st
    }
    fn install(&mut self, mut spans: Vec<Run>) {
        let len = self.text.chars().count();
        if spans.last().map_or(0, |r| r.end) != len {
            let mut adjusted = vec![];
            fragment(&spans, 0..len, self.style, &mut adjusted);
            spans = adjusted;
        }
        if spans.len() == 1 {
            let align = self.style.align;
            self.style = spans[0].style;
            self.style.align = align;
            spans.clear();
        }
        self.runs = spans;
    }
    /// A format painter replaces all supported character attributes, including
    /// mixed runs where a toggle based on the first character would be a no-op.
    /// Partial ranges never change the alignment or the paragraph mark.
    pub fn paint_format(&mut self, range: Range<usize>, mut style: Style) -> bool {
        let n = self.text.chars().count();
        if range == (0..n) {
            if self.style == style && self.runs.is_empty() {
                return false;
            }
            self.style = style;
            self.runs.clear();
            return true;
        }
        if range.is_empty() || range.end > n {
            return false;
        }
        style.align = self.style.align;
        let mut out = Vec::new();
        fragment(&self.runs, 0..range.start, self.style, &mut out);
        push(&mut out, range.len(), style);
        fragment(&self.runs, range.end..n, self.style, &mut out);
        if out == self.runs
            || (out.len() == 1 && self.runs.is_empty() && out[0].style == self.style)
        {
            return false;
        }
        self.install(out);
        true
    }
    pub fn format(&mut self, range: Range<usize>, old: Style, new: Style) {
        if old.align != new.align {
            self.metrics.justify = false;
        }
        let apply = |mut st: Style| {
            if new.font != old.font {
                st.font = new.font;
            }
            if new.bold != old.bold {
                st.bold = new.bold;
            }
            if new.italic != old.italic {
                st.italic = new.italic;
            }
            st.effects.update(old.effects, new.effects);
            if new.underline != old.underline {
                st.underline = new.underline;
            }
            if new.size != old.size {
                st.size = new.size;
            }
            if new.color != old.color {
                st.color = new.color;
            }
            st.align = new.align;
            st
        };
        self.transform(range, new.align, apply);
    }
    /// An explicit command such as clearing highlight applies even when the
    /// first character has no highlight and the rest of the selection does.
    pub fn change_effects(
        &mut self,
        range: Range<usize>,
        update: impl Fn(&mut FontEffects),
    ) -> bool {
        self.transform(range, self.style.align, |mut st| {
            update(&mut st.effects);
            st
        })
    }
    fn transform(
        &mut self,
        range: Range<usize>,
        align: Align,
        apply: impl Fn(Style) -> Style,
    ) -> bool {
        let n = self.text.chars().count();
        let range = if range.is_empty() {
            0..n
        } else {
            range.start.min(n)..range.end.min(n)
        };
        let mut out = vec![];
        fragment(&self.runs, 0..range.start, self.style, &mut out);
        let mut selected = vec![];
        fragment(&self.runs, range.clone(), self.style, &mut selected);
        let mut start = 0;
        let mut changed = false;
        for item in selected {
            let updated = apply(item.style);
            changed |= updated != item.style;
            push(&mut out, item.end - start, updated);
            start = item.end;
        }
        fragment(&self.runs, range.end..n, self.style, &mut out);
        if range == (0..n) {
            let updated = apply(self.style);
            changed |= updated != self.style;
            self.style = updated;
        }
        if !changed && self.style.align == align {
            return false;
        }
        self.style.align = align;
        for item in &mut out {
            item.style.align = align;
        }
        self.install(out);
        true
    }
    /// The editor owns the string during input (including IME composition).
    /// Reconcile just its changed range while preserving old prefix/suffix.
    pub fn reflow(&mut self, previous: &str) {
        if !self.tracks_positions() || previous == self.text {
            return;
        }
        let (head, tail) = difference(previous, &self.text);
        self.reflow_range(
            head,
            tail,
            previous.chars().count(),
            self.text.chars().count(),
        );
    }
    pub(super) fn reflow_range(&mut self, head: usize, tail: usize, old: usize, new: usize) {
        self.shift_marks(head, tail, old, new);
        for item in &mut self.drawings {
            if item.at > head || (item.at == head && head > 0 && head + tail == old) {
                item.at = new - old.saturating_sub(item.at).min(tail);
            }
        }
        self.page_splits.retain_mut(|at| {
            if *at < head {
                return true;
            }
            if *at < old - tail {
                return false;
            }
            *at = new - (old - *at);
            true
        });
        if self.runs.is_empty() {
            return;
        }
        let mut out = vec![];
        fragment(&self.runs, 0..head, self.style, &mut out);
        let at = if head + tail == old {
            head.saturating_sub(1)
        } else {
            head
        };
        push(&mut out, new - head - tail, self.style_at(at));
        fragment(&self.runs, old - tail..old, self.style, &mut out);
        self.install(out);
    }
    pub fn replace_all(&mut self, from: &str, to: &str) -> usize {
        if self.toc || self.has_revisions() || from.is_empty() || from == to {
            return 0;
        }
        let ranges = self
            .text
            .match_indices(from)
            .map(|(i, value)| i..i + value.len())
            .collect::<Vec<_>>();
        self.replace_offsets(ranges, to)
    }
    fn replace_offsets(&mut self, ranges: Vec<Range<usize>>, to: &str) -> usize {
        if ranges.is_empty() {
            return 0;
        }
        let mut out = Vec::new();
        let mut replacement = String::with_capacity(self.text.len());
        let new_len = to.chars().count();
        let mut last = 0;
        let mut offset = 0;
        let mut count = 0;
        let mut breaks = self.page_splits.iter().copied().peekable();
        let mut objects = 0;
        let mut shifted = Vec::new();
        let mut new_pos = 0;
        for range in ranges {
            let at = range.start;
            replacement.push_str(&self.text[last..at]);
            replacement.push_str(to);
            let n = self.text[last..at].chars().count();
            while let Some(i) = breaks.next_if(|&i| i < offset + n) {
                shifted.push(new_pos + (i - offset))
            }
            while let Some(d) = self
                .drawings
                .get_mut(objects)
                .filter(|d| d.at <= offset + n)
            {
                objects += 1;
                d.at = new_pos + d.at.saturating_sub(offset);
            }
            new_pos += n + new_len;
            fragment(&self.runs, offset..offset + n, self.style, &mut out);
            offset += n;
            push(&mut out, new_len, self.style_at(offset));
            last = range.end;
            offset += self.text[range].chars().count();
            while breaks.next_if(|&i| i < offset).is_some() {}
            count += 1;
        }
        if count > 0 {
            shifted.extend(breaks.map(|i| new_pos + (i - offset)));
            for d in &mut self.drawings[objects..] {
                d.at = new_pos + d.at.saturating_sub(offset);
            }
            self.page_splits = shifted;
            fragment(
                &self.runs,
                offset..self.text.chars().count(),
                self.style,
                &mut out,
            );
            replacement.push_str(&self.text[last..]);
            if self.marks.is_some() {
                let (head, tail) = difference(&self.text, &replacement);
                self.shift_marks(
                    head,
                    tail,
                    self.text.chars().count(),
                    replacement.chars().count(),
                );
            }
            self.text = replacement;
            self.install(out);
        }
        count
    }
    /// Copy editable paragraph formatting without sharing a native XML node,
    /// a page break, or any content that belongs to the original paragraph.
    pub(super) fn continuation(&self) -> Self {
        Self {
            style: self.style,
            indent: self.indent,
            outline: self.outline,
            metrics: self.metrics,
            line_spacing: self.line_spacing,
            after: self.after,
            before: self.before,
            list: self.list,
            tabs: self.tabs.clone(),
            numbering: self.numbering.clone(),
            ..Default::default()
        }
    }
    /// Copy only the selected run data, never table geometry, relationships
    /// or revision history. The selection can be tiny relative to the text.
    pub(super) fn copied_text(&self, range: Range<usize>) -> Self {
        let mut copy = self.continuation();
        copy.text = self
            .text
            .chars()
            .skip(range.start)
            .take(range.len())
            .collect();
        copy.page_splits = self
            .page_splits
            .iter()
            .copied()
            .filter(|i| range.contains(i))
            .map(|i| i - range.start)
            .collect();
        let mut runs = Vec::new();
        fragment(&self.runs, range, self.style, &mut runs);
        copy.install(runs);
        copy
    }
    /// A single table field owns one native paragraph. Join copied rows with
    /// soft breaks, retaining the table's paragraph settings and cell borders.
    pub(super) fn joined_text(&self, source: &[Paragraph]) -> Self {
        let mut p = self.clone();
        let mut runs = Vec::new();
        for (i, line) in source.iter().enumerate() {
            if i > 0 {
                p.text.push('\n');
                push(&mut runs, 1, self.style);
            }
            p.text.push_str(&line.text);
            fragment(
                &line.runs,
                0..line.text.chars().count(),
                line.style,
                &mut runs,
            );
        }
        p.install(runs);
        p
    }
    /// Use the destination paragraph and typing style without losing meaningful
    /// emphasis (including superscripts, e.g. m²) inside the copied text.
    pub(super) fn matching(&self, source: &Paragraph) -> Self {
        let emphasis = |original: Style| {
            let mut style = self.style;
            style.bold |= original.bold;
            style.italic |= original.italic;
            style.underline |= original.underline;
            if original.effects.script != crate::FontScript::Baseline {
                style.effects.script = original.effects.script;
            }
            if original.effects.strike != crate::Strike::None {
                style.effects.strike = original.effects.strike;
            }
            style
        };
        let mut paragraph = Self {
            text: source.text.clone(),
            page_splits: source.page_splits.clone(),
            page_break: source.page_break,
            style: emphasis(source.style),
            ..self.clone()
        };
        let mut start = 0;
        let mut runs = Vec::new();
        for run in &source.runs {
            push(&mut runs, run.end - start, emphasis(run.style));
            start = run.end;
        }
        paragraph.install(runs);
        paragraph
    }
    pub(super) fn split_text(&mut self, at: usize) -> Paragraph {
        let n = self.text.chars().count();
        let at = at.min(n);
        let byte = self
            .text
            .char_indices()
            .nth(at)
            .map_or(self.text.len(), |v| v.0);
        let mut left = vec![];
        let mut right = vec![];
        fragment(&self.runs, 0..at, self.style, &mut left);
        fragment(&self.runs, at..n, self.style, &mut right);
        let mut next = Paragraph {
            text: self.text.split_off(byte),
            page_splits: self
                .page_splits
                .split_off(self.page_splits.partition_point(|&i| i < at))
                .into_iter()
                .map(|i| i - at)
                .collect(),
            ..self.continuation()
        };
        if next.text.is_empty() && self.heading_level().is_some() {
            next.style = Style::default();
            next.outline = Some(9);
            next.metrics.keep_next = false;
        }
        self.install(left);
        next.install(right);
        next
    }
    pub(super) fn append_text(&mut self, other: &Paragraph) {
        let mut out = vec![];
        let offset = self.text.chars().count();
        self.page_splits
            .extend(other.page_splits.iter().map(|i| offset + i));
        fragment(
            &self.runs,
            0..self.text.chars().count(),
            self.style,
            &mut out,
        );
        fragment(
            &other.runs,
            0..other.text.chars().count(),
            other.style,
            &mut out,
        );
        self.text.push_str(&other.text);
        self.install(out);
    }
    pub(super) fn rendered_runs(
        &self,
        old: Option<(Node, &Paragraph, usize, usize)>,
        mark: Option<(Node, Option<&'static str>)>,
        range: Range<usize>,
        chars: &[usize],
    ) -> String {
        let mut spans = vec![];
        fragment(&self.runs, range.clone(), self.style, &mut spans);
        let mut output = String::new();
        let mut start = range.start;
        for span in spans {
            let end = range.start + span.end;
            let text = self.render_text(&self.text[chars[start]..chars[end]], start);
            if let Some((r, original, source_start, source_end)) = old {
                let source =
                    (source_start + (start - range.start)).min(source_end.saturating_sub(1));
                let previous = original.style_at(source);
                let props = effects::edited_props(child(r, "rPr"), previous, span.style);
                output.push_str(&wrap(r, &format!("{props}{text}")));
            } else {
                output.push_str(&run(span.style, &text, mark));
            }
            start = end;
        }
        output
    }
    pub(super) fn render_new(&self, mark: Option<(Node, Option<&'static str>)>) -> String {
        if self.runs.is_empty() {
            return run(self.style, &self.render_text(&self.text, 0), mark);
        }
        let bytes: Vec<_> = self
            .text
            .char_indices()
            .map(|(i, _)| i)
            .chain([self.text.len()])
            .collect();
        self.rendered_runs(None, mark, 0..bytes.len() - 1, &bytes)
    }
}

/// Split only text runs. Preserve surrounding hyperlinks, bookmarks, custom
/// XML and any non-text children (including embedded pictures) exactly once.
pub(super) fn patch_runs(
    p: Node,
    original: &Paragraph,
    new: &Paragraph,
) -> Result<Vec<(Range<usize>, String)>> {
    let (head, tail) = difference(&original.text, &new.text);
    let old_len = original.text.chars().count();
    let bytes: Vec<_> = new
        .text
        .char_indices()
        .map(|(i, _)| i)
        .chain([new.text.len()])
        .collect();
    let n = bytes.len() - 1;
    let mut old_at = 0;
    let mut at = 0;
    let mut inserted = false;
    let mut edits = Vec::new();
    let mut source = None;
    for node in pieces(p) {
        let r = node.parent().unwrap();
        if source == Some(r) {
            continue;
        }
        source = Some(r);
        let mut value = String::new();
        let props = child(r, "rPr").map_or("", raw);
        for part in r.children().filter(Node::is_element) {
            if tag(part, "rPr") {
                continue;
            }
            if !matches!(part.tag_name().name(), "t" | "br" | "tab" | "cr") {
                value.push_str(&wrap(r, &format!("{props}{}", raw(part))));
                continue;
            }
            let end = old_at + piece(part).chars().count();
            let mut len = end.min(head).saturating_sub(old_at);
            if !inserted && (end > head || (head + tail == old_len && end == head)) {
                len += n - head - tail;
                inserted = true;
            }
            len += end.saturating_sub(old_at.max(old_len - tail));
            ensure!(at + len <= n, "段落文本范围不正确，请撤销上一次操作");
            value.push_str(&new.rendered_runs(
                Some((r, original, old_at, end)),
                None,
                at..at + len,
                &bytes,
            ));
            at += len;
            old_at = end;
        }
        edits.push((r.range(), value));
    }
    ensure!(at == n, "无法安全写入混合格式段落");
    Ok(edits)
}

impl Word {
    /// Matches are sorted (paragraph, start, end) in editor character units.
    /// Resolve every position before editing. Never rewrite a protected field,
    /// hyperlink, comment or embedded object as ordinary paragraph text.
    pub fn replace_hits(
        &mut self,
        hits: &[(usize, usize, usize)],
        to: &str,
    ) -> Result<(usize, usize)> {
        const STALE: &str = "查找结果已变化，请重新查找";
        ensure!(
            hits.len() <= 10_000 && hits.len().saturating_mul(to.len()) <= 8 << 20,
            "替换内容较长，请缩小范围"
        );
        ensure!(
            !to.chars().any(
                |c| matches!(c,'\0'..='\x08'|'\x0b'|'\x0c'|'\x0e'..='\x1f'|'\u{fffe}'|'\u{ffff}')
            ),
            "替换内容包含无效字符"
        );
        ensure!(
            hits.windows(2).all(|pair| pair[0].0 <= pair[1].0),
            "{STALE}"
        );
        let mut pending = vec![];
        let mut skipped = 0;
        for group in hits.chunk_by(|a, b| a.0 == b.0) {
            let i = group[0].0;
            let p = self.lines.get(i).context(STALE)?;
            if !p.simple
                || p.toc
                || !p.review_marks().is_empty()
                || !p.drawings.is_empty()
                || !p.images.is_empty()
                || !p.floating.is_empty()
            {
                skipped += group.len();
                continue;
            }
            let mut input = p.text.char_indices();
            let mut last = 0;
            let mut offsets = Vec::with_capacity(group.len());
            for &(_, start, end) in group {
                ensure!(last <= start && start < end, "{STALE}");
                if start > last {
                    input.nth(start - last - 1).context(STALE)?;
                }
                let begin = input.offset();
                input.nth(end - start - 1).context(STALE)?;
                let bytes = begin..input.offset();
                if p.page_splits.iter().any(|&at| (start..end).contains(&at)) {
                    skipped += 1;
                } else if &p.text[bytes.clone()] != to {
                    offsets.push(bytes);
                }
                last = end;
            }
            if !offsets.is_empty() {
                pending.push((i, offsets));
            }
        }
        let mut count = 0;
        for (i, offsets) in pending {
            count += self.lines[i].replace_offsets(offsets, to);
        }
        Ok((count, skipped))
    }
}

#[test]
fn word_find_batch_validates_before_editing_and_preserves_neighbor_styles() -> Result<()> {
    use crate::Kind;
    let mut d = Word::read(Package::new(Kind::Word.template().to_vec())?)?;
    d.paste_paragraphs(0, 0..0, "甲Cat乙cat丙\n末段");
    let old = d.lines[0].style;
    d.lines[0].format(4..5, old, Style { bold: true, ..old });
    assert!(d.replace_hits(&[(0, 1, 4), (1, 0, 4)], "猫").is_err());
    assert_eq!(d.lines[0].text, "甲Cat乙cat丙");
    assert_eq!(d.replace_hits(&[(0, 1, 4), (0, 5, 8)], "猫")?, (2, 0));
    let d = Word::read(Package::new(d.bytes()?)?)?;
    assert_eq!(d.lines[0].text, "甲猫乙猫丙");
    assert!(!d.lines[0].style_at(1).bold);
    assert!(d.lines[0].style_at(2).bold);
    assert!(!d.lines[0].style_at(3).bold);
    Ok(())
}
