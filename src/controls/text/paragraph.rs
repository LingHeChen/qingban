//! Paragraph-level metrics for document display. Leave the normal text-field
//! path alone: a field uses fixed tab advances and no margin on wrapped rows.
use super::{AttributedText, Delta, Row};

#[derive(Default)]
pub(crate) struct ParagraphFormat {
    /// Both indents start at the left edge of the available line box.
    pub first: f32,
    pub rest: f32,
    /// Tab stops are in the same coordinates. The repeating grid starts at
    /// the text frame, which can be to the left of this line box.
    pub tab_stops: Vec<f32>,
    pub word_tabs: Vec<qingban::office::word::TabStop>,
    pub tab_interval: f32,
    pub tab_origin: f32,
    pub justify: bool,
    pub hanging_spaces: bool,
    /// Inline objects occupy space at a scalar boundary without adding
    /// placeholder characters to the editable text or clipboard.
    pub inline: Vec<(usize, Delta)>,
    pub cuts: qingban::office::word::Exclusions,
}

impl ParagraphFormat {
    pub(super) fn row(&self, first: bool, width: f32, y: f32, at: usize, h: f32) -> Row {
        let mut row = Row::new(y, at, h);
        let x = if first { self.first } else { self.rest };
        row.width = x.clamp(0., width - 1.);
        row.stops[0].1 = row.width;
        row
    }

    pub(super) fn tab(&self, row: &mut Row, at: usize, width: f32) {
        let pen = row.width + 0.01;
        let stop = self
            .tab_stops
            .iter()
            .copied()
            .find(|x| *x > pen)
            .unwrap_or_else(|| {
                let n = ((pen - self.tab_origin) / self.tab_interval).floor() + 1.;
                self.tab_origin + n * self.tab_interval
            });
        row.width = stop.min(width).max(row.width);
        row.stops.push((at, row.width));
    }

    // Tabs must not be shaped as spaces. Justification moves entire words,
    // retaining GPUI's shaping within words (including ligatures).
    pub(super) fn prepare(&self, job: &mut AttributedText) {
        if !self.inline.is_empty() {
            let mut objects = self.inline.iter().peekable();
            let mut split = Vec::with_capacity(job.spans.len() + self.inline.len());
            let mut scalar = 0;
            let mut prev = 0;
            for &(end, style) in &job.spans {
                for (offset, _) in job.text[prev..end].char_indices() {
                    if objects.next_if(|(i, _)| *i == scalar).is_some() {
                        while objects.next_if(|(i, _)| *i == scalar).is_some() {}
                        if offset > 0 {
                            split.push((prev + offset, style));
                        }
                    }
                    scalar += 1;
                }
                split.push((end, style));
                prev = end;
            }
            if let Some(&last) = split.last()
                && objects.peek().is_some()
            {
                split.push(last);
            }
            job.spans = split;
        }
        if !self.justify && (self.tab_interval <= 0. || !job.text.contains('\t')) {
            return;
        }
        let mut spans = Vec::with_capacity(job.spans.len());
        let mut start = 0;
        for &(end, style) in &job.spans {
            let mut part = start;
            for (offset, ch) in job.text[start..end].char_indices() {
                let index = offset + start;
                if ch == '\t' && self.tab_interval > 0. {
                    if part < index {
                        spans.push((index, style));
                    }
                } else if !self.justify || ch != ' ' {
                    continue;
                }
                part = index + 1;
                spans.push((part, style));
            }
            if part < end || start == end {
                spans.push((end, style));
            }
            start = end;
        }
        job.spans = spans;
    }
}

pub(super) fn justify(rows: &mut [Row], text: &str, width: f32) {
    if rows.len() < 2 || !width.is_finite() {
        return;
    }
    let chars = text.chars().collect::<Vec<_>>();
    let last = rows.len() - 1;
    for row in &mut rows[..last] {
        let start = row.start();
        let end = row.end();
        if !row.objects.is_empty()
            || chars.get(end) == Some(&'\n')
            || chars[start..end].contains(&'\t')
        {
            continue;
        }
        let Some(last_word) = chars[start..end].iter().rposition(|c| !c.is_whitespace()) else {
            continue;
        };
        let right = row.x_for(start + last_word + 1);
        let mut gaps = Vec::new();
        let mut seen_word = false;
        for &(i, x) in &row.stops {
            if i >= end {
                break;
            }
            if !chars[i].is_whitespace() {
                if seen_word && chars[i - 1] == ' ' {
                    gaps.push(x);
                }
                seen_word = true;
            }
        }
        if gaps.is_empty() || (right - width).abs() < 0.01 {
            continue;
        }
        let extra = (width - right) / gaps.len() as f32;
        let shifted =
            |x: f32| (x + extra * gaps.partition_point(|&pos| pos <= x + 0.01) as f32).min(width);
        for piece in &mut row.parts {
            piece.x = shifted(piece.x);
        }
        for (_, x) in &mut row.stops {
            *x = shifted(*x);
        }
        row.width = width;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{TextFormat, Typeface, Typesetter};

    fn job(text: &str, width: f32) -> AttributedText {
        let mut input = AttributedText {
            width,
            ..Default::default()
        };
        input.append(
            text,
            TextFormat {
                font_id: Typeface::monospace(10.),
                ..Default::default()
            },
        );
        input
    }

    #[test]
    fn explicit_stops_then_grid_preserve_unicode_hits_and_source_tabs() {
        let format = ParagraphFormat {
            tab_stops: vec![18., 44.],
            tab_interval: 36.,
            tab_origin: -5.,
            ..Default::default()
        };
        let input = "\t甲\t乙\t\tZ";
        let layout = Typesetter::default().layout_paragraph(job(input, 115.), format);
        assert_eq!(layout.text(), input);
        assert_eq!(layout.rows.len(), 1);
        let row = &layout.rows[0];
        for (offset, x) in [(1, 18.), (3, 44.), (5, 67.), (6, 103.)] {
            assert_eq!(row.x_for(offset), x);
            assert_eq!(row.at_x(x), offset);
        }
    }

    #[test]
    fn hanging_indents_survive_wrap_and_do_not_stall_on_oversize_glyphs() {
        let format = ParagraphFormat {
            first: 4.,
            rest: 16.,
            ..Default::default()
        };
        let layout = Typesetter::default().layout_paragraph(job("ABCD\n甲乙", 19.), format);
        assert_eq!(layout.rows[0].x_for(0), 4.);
        assert_eq!(layout.rows[0].end(), 2);
        for row in &layout.rows[1..] {
            assert_eq!(row.x_for(row.start()), 16.);
            assert_eq!(row.end(), row.start() + 1);
        }
        assert_eq!(layout.rows.last().unwrap().end(), 7);
    }

    #[test]
    fn word_justification_can_reduce_spaces_without_scaling_letters() {
        let line = |width| {
            Typesetter::default().layout_paragraph(
                job("AA BB CC DDDD", width),
                ParagraphFormat {
                    justify: true,
                    hanging_spaces: true,
                    ..Default::default()
                },
            )
        };
        let layout = line(47.);
        let first = &layout.rows[0];
        assert_eq!(first.end(), 9);
        assert_eq!(first.x_for(2), 12.);
        assert_eq!(first.x_for(3), 17.5);
        assert_eq!(first.x_for(8), 47.);
        assert_eq!(line(45.).rows[0].end(), 6);
    }

    #[test]
    fn justify_only_wrapped_rows_and_leave_hard_breaks_intact() {
        let format = ParagraphFormat {
            justify: true,
            ..Default::default()
        };
        let layout = Typesetter::default().layout_paragraph(job("AA BB CC\nX Y\nZ", 35.), format);
        assert_eq!(layout.rows.len(), 4);
        let first = &layout.rows[0];
        assert_eq!(first.end(), 6);
        assert_eq!(first.width, 35.);
        assert_eq!(first.x_for(3), 23.);
        assert_eq!(layout.rows[2].width, 18.);
        assert_eq!(layout.rows[3].width, 6.);
        assert_eq!(layout.rows[2].x_for(layout.rows[2].start() + 2), 12.);
    }
}
