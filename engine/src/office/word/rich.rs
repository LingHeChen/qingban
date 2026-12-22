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
fn difference(a: &str, b: &str) -> (usize, usize) {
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
        !self.runs.is_empty() || !self.page_splits.is_empty() || !self.drawings.is_empty()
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
    pub fn format(&mut self, range: Range<usize>, old: Style, new: Style) {
        let n = self.text.chars().count();
        let range = if range.is_empty() {
            0..n
        } else {
            range.start.min(n)..range.end.min(n)
        };
        let apply = |mut st: Style| {
            if new.bold != old.bold {
                st.bold = new.bold;
            }
            if new.italic != old.italic {
                st.italic = new.italic;
            }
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
        let mut out = vec![];
        fragment(&self.runs, 0..range.start, self.style, &mut out);
        let mut selected = vec![];
        fragment(&self.runs, range.clone(), self.style, &mut selected);
        let mut start = 0;
        for item in selected {
            push(&mut out, item.end - start, apply(item.style));
            start = item.end;
        }
        fragment(&self.runs, range.end..n, self.style, &mut out);
        if range == (0..n) {
            self.style = apply(self.style);
        }
        self.style.align = new.align;
        for item in &mut out {
            item.style.align = new.align;
        }
        self.install(out);
    }
    /// The editor owns the string during input (including IME composition).
    /// Reconcile just its changed range while preserving old prefix/suffix.
    pub fn reflow(&mut self, previous: &str) {
        if !self.tracks_positions() || previous == self.text {
            return;
        }
        let (head, tail) = difference(previous, &self.text);
        let old = previous.chars().count();
        let new = self.text.chars().count();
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
        if from.is_empty() || from == to {
            return 0;
        }
        let mut out = Vec::new();
        let mut last = 0;
        let mut offset = 0;
        let mut count = 0;
        let mut breaks = self.page_splits.iter().copied().peekable();
        let mut objects = 0;
        let mut shifted = Vec::new();
        let mut new_pos = 0;
        for (at, _) in self.text.match_indices(from) {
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
            new_pos += n + to.chars().count();
            fragment(&self.runs, offset..offset + n, self.style, &mut out);
            offset += n;
            push(&mut out, to.chars().count(), self.style_at(offset));
            last = at + from.len();
            offset += from.chars().count();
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
            self.text = self.text.replace(from, to);
            self.install(out);
        }
        count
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
            style: self.style,
            indent: self.indent,
            metrics: self.metrics,
            line_spacing: self.line_spacing,
            after: self.after,
            before: self.before,
            list: self.list,
            tabs: self.tabs.clone(),
            numbering: self.numbering.clone(),
            ..Default::default()
        };
        if next.text.is_empty() && self.style.size >= 16. {
            next.style = Style::default();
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
    fn rendered_runs(
        &self,
        old: Option<Node>,
        mark: Option<Node>,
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
            if let Some(r) = old {
                let props = run_props(child(r, "rPr"), span.style);
                output.push_str(&wrap(r, &format!("{props}{text}")));
            } else {
                output.push_str(&run(span.style, &text, mark));
            }
            start = end;
        }
        output
    }
    pub(super) fn render_new(&self, mark: Option<Node>) -> String {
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
            if !inserted && end >= head {
                len += n - head - tail;
                inserted = true;
            }
            len += end.saturating_sub(old_at.max(old_len - tail));
            ensure!(at + len <= n, "段落文本范围不正确，请撤销上一次操作");
            value.push_str(&new.rendered_runs(Some(r), None, at..at + len, &bytes));
            at += len;
            old_at = end;
        }
        edits.push((r.range(), value));
    }
    ensure!(at == n, "无法安全写入混合格式段落");
    Ok(edits)
}
