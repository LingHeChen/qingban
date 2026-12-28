//! Count the body only while the user inspects it. A drag selection in a
//! table can be rectangular, so its cells are not a single paragraph range.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default, Clone, Copy)]
struct Count {
    words: usize,
    characters: usize,
    nonspace: usize,
    paragraphs: usize,
}

impl Count {
    fn add(&mut self, text: &str) {
        self.paragraphs += 1;
        for g in text.graphemes(true) {
            if !matches!(g, "\n" | "\r" | "\r\n") {
                self.characters += 1;
                self.nonspace += usize::from(!g.chars().all(char::is_whitespace));
            }
        }
        self.words += text.unicode_words().count();
    }

    fn show(self, u: &mut Pane, name: &str) {
        u.label(Caption::new(format!("{name}   {} 字", self.words)).font(heavy(14.)));
        for (label, n) in [
            ("字符（不计空格）", self.nonspace),
            ("字符（计空格）", self.characters),
            ("段落", self.paragraphs),
        ] {
            u.label(Caption::new(format!("{label}   {n}")).size(12.5).color(SUB));
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Stats {
    full: Count,
    selected: Count,
    frame: u64,
}

impl Stats {
    fn collect(d: &Word, v: &View) -> Self {
        let mut stats = Self::default();
        for p in &d.lines {
            stats.full.add(&p.text);
        }
        let span = selection::selected(v);
        if let Some(cells) = v.word_selection.cells {
            for i in cells.indices() {
                if let Some(p) = d.lines.get(i) {
                    stats.selected.add(&p.text);
                }
            }
        } else if span.start != span.end {
            for i in selection::paragraphs(span) {
                let Some(p) = d.lines.get(i) else { break };
                if i != span.start.0 && i != span.end.0 {
                    stats.selected.add(&p.text);
                } else if let Some(r) = span.range(i, p.text.chars().count()) {
                    stats.selected.add(
                        &p.text
                            .chars()
                            .skip(r.start)
                            .take(r.len())
                            .collect::<String>(),
                    );
                }
            }
        }
        stats
    }
}

pub(super) fn menu(u: &mut Pane, d: &Word, v: &View) {
    u.menu_button("字数统计", |u| {
        let id = u.id().with(("word-statistics", v.revision, v.index));
        let frame = u.ctx().frame_id();
        let mut stats = u
            .ctx()
            .data(|m| m.get_temp::<Stats>(id))
            .filter(|s| s.frame + 1 >= frame)
            .unwrap_or_else(|| Stats::collect(d, v));
        stats.frame = frame;
        u.ctx().data_mut(|m| m.insert_temp(id, stats));
        if stats.selected.paragraphs > 0 {
            stats.selected.show(u, "所选内容");
            u.separator();
        }
        stats.full.show(u, "正文");
        if let Some(paper) = &v.paper {
            u.label(
                Caption::new(format!("页数   {}", paper.pages.len()))
                    .size(12.5)
                    .color(SUB),
            );
        }
    });
}

#[test]
fn word_count_mixed_scripts_and_combining_characters() {
    let mut n = Count::default();
    n.add("中文  hello\nA\u{301}。");
    assert_eq!((n.words, n.characters, n.nonspace), (4, 11, 9));
}
