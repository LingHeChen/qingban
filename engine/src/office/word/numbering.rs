//! Resolve list *instances* and their levels. Keep counters in the layout
//! pass so insertions, undo and reflow always renumber the same paragraphs.
use super::*;

const DEPTH: usize = 9;
mod editing;
pub(super) use editing::{default_xml, portable_lists};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Instance {
    Native(u32),
    // Allocate actual package IDs during save. In-memory IDs must not clash
    // with unused numbering definitions or IDs in a copied selection.
    Draft(u64),
    Restart(u64, u32),
}

#[derive(Clone, Default)]
pub(super) struct Definition {
    levels: [Option<Arc<Level>>; DEPTH],
    starts: [Option<u32>; DEPTH],
}

struct Level {
    kind: List,
    format: String,
    pattern: String,
    start: u32,
    restart: usize,
    left: Option<f32>,
    hanging: Option<f32>,
    align: Align,
}

fn integer(n: Node, key: &str) -> Option<u32> {
    attr(n, key)?.parse().ok()
}

fn level_index(n: Node) -> Option<usize> {
    let i = integer(n, "ilvl")? as usize;
    (i < DEPTH).then_some(i)
}

fn indentation(n: Node) -> (Option<f32>, Option<f32>) {
    let len = |name| number(n, name).map(|v| (v / 20.).clamp(0., 720.));
    (len("start").or_else(|| len("left")), len("hanging"))
}

fn level(n: Node, i: usize) -> Option<Arc<Level>> {
    let val = |key| attr(child(n, key)?, "val");
    let format = val("numFmt").unwrap_or("decimal");
    let kind = match format {
        "none" => return None,
        "bullet" => List::Bullet,
        _ => List::Number,
    };
    let pattern = match val("lvlText") {
        Some("\u{f0b7}") => "•".into(), // Symbol
        Some("\u{f0a7}") => "▪".into(), // Wingdings
        Some(s) => s.chars().take(128).collect(),
        None if kind == List::Bullet => "•".into(),
        _ => format!("%{}.", i + 1),
    };
    let (left, hanging) = child(n, "pPr")
        .and_then(|p| child(p, "ind"))
        .map(indentation)
        .unwrap_or_default();
    let align = match val("lvlJc") {
        Some("right" | "end") => Align::Right,
        Some("center") => Align::Center,
        _ => Align::Left,
    };
    Some(Arc::new(Level {
        kind,
        format: format.chars().take(32).collect(),
        pattern,
        start: val("start").and_then(|s| s.parse().ok()).unwrap_or(1),
        restart: val("lvlRestart")
            .and_then(|s| s.parse().ok())
            .filter(|&v| v <= i)
            .unwrap_or(i),
        left,
        hanging,
        align,
    }))
}

pub(super) fn read(pkg: &Package) -> HashMap<u32, Arc<Definition>> {
    let mut lists = HashMap::new();
    let Ok(text) = pkg.xml(paragraph::NUMBERING) else {
        return lists;
    };
    let Ok(doc) = Document::parse(&text) else {
        return lists;
    };
    let root = doc.root_element();
    let mut abstracts = HashMap::new();
    for n in root.children().filter(|&n| tag(n, "abstractNum")) {
        let Some(id) = integer(n, "abstractNumId") else {
            continue;
        };
        let mut levels: [Option<Arc<Level>>; DEPTH] = Default::default();
        for node in n.children().filter(|&n| tag(n, "lvl")) {
            if let Some(i) = level_index(node) {
                levels[i] = level(node, i);
            }
        }
        abstracts.insert(id, levels);
    }
    for n in root.children().filter(|&n| tag(n, "num")) {
        let Some(id) = integer(n, "numId").filter(|&v| v > 0) else {
            continue;
        };
        let Some(levels) = child(n, "abstractNumId")
            .and_then(|v| integer(v, "val"))
            .and_then(|key| abstracts.get(&key))
        else {
            continue;
        };
        let mut definition = Definition {
            levels: levels.clone(),
            ..Default::default()
        };
        for prop in n.children().filter(|&n| tag(n, "lvlOverride")) {
            let Some(i) = level_index(prop) else { continue };
            if let Some(n) = child(prop, "lvl") {
                definition.levels[i] = level(n, i);
            }
            definition.starts[i] = child(prop, "startOverride").and_then(|v| integer(v, "val"));
        }
        lists.insert(id, Arc::new(definition));
    }
    lists
}

#[derive(Clone)]
pub(super) struct Reference {
    pub id: Instance,
    pub index: usize,
    definition: Arc<Definition>,
    hanging: f32,
}

impl Paragraph {
    pub(super) fn resolve_list(
        &mut self,
        p: Node,
        props: &ParagraphStyle,
        lists: &HashMap<u32, Arc<Definition>>,
    ) {
        let Some(id) = props.list_id else { return };
        let Some(definition) = lists.get(&id) else {
            return;
        };
        let index = props.list_level;
        let Some(Some(lvl)) = definition.levels.get(index) else {
            return;
        };
        // Level properties override style defaults. Direct formatting wins.
        let (left, hanging) = child(p, "pPr")
            .and_then(|pr| child(pr, "ind"))
            .map(indentation)
            .unwrap_or_default();
        let hanging = hanging.or(lvl.hanging).unwrap_or_else(|| {
            if self.first_indent() < 0. {
                -self.first_indent()
            } else {
                20.
            }
        });
        let text_start = left
            .or(lvl.left)
            .unwrap_or_else(|| props.left.unwrap_or(hanging));
        self.indent = (text_start - hanging).max(0.);
        self.metrics.first = 0.;
        self.metrics.first_chars = None;
        self.list = Some(lvl.kind);
        self.numbering = Some(Reference {
            id: Instance::Native(id),
            index,
            definition: definition.clone(),
            hanging: hanging.min(text_start),
        });
    }
    pub(super) fn list_reference(&self) -> Option<&Reference> {
        let r = self.numbering.as_ref()?;
        (r.definition.levels[r.index].as_ref()?.kind == self.list?).then_some(r)
    }
    pub fn inset(&self) -> f32 {
        if self.list.is_none() {
            self.indent
        } else {
            self.indent + self.list_reference().map_or(20., |r| r.hanging)
        }
    }
    pub fn marker_align(&self) -> Align {
        self.list_reference()
            .and_then(|r| r.definition.levels[r.index].as_ref())
            .map_or(Align::Right, |l| l.align)
    }
}

pub(super) fn digits(n: u32, fmt: &str) -> String {
    match fmt {
        "decimalZero" => format!("{n:02}"),
        "lowerLetter" | "upperLetter" if (1..=26 * 32).contains(&n) => {
            let base = if fmt == "lowerLetter" { b'a' } else { b'A' };
            ((base + ((n - 1) % 26) as u8) as char)
                .to_string()
                .repeat(n.div_ceil(26) as usize)
        }
        "lowerRoman" | "upperRoman" if (1..4000).contains(&n) => {
            let mut value = n;
            let mut s = String::new();
            for (k, text) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while value >= k {
                    value -= k;
                    s.push_str(text);
                }
            }
            if fmt == "lowerRoman" {
                s.make_ascii_lowercase()
            }
            s
        }
        _ => n.to_string(),
    }
}

#[derive(Default)]
pub struct ListState {
    counts: HashMap<Instance, [Option<u32>; DEPTH]>,
    plain: usize,
}
impl ListState {
    pub fn advance(&mut self, p: &Paragraph) -> String {
        let Some(r) = p.list_reference() else {
            self.plain = if p.list == Some(List::Number) {
                self.plain + 1
            } else {
                0
            };
            return p.marker(self.plain);
        };
        self.plain = 0;
        let d = &r.definition;
        let i = r.index;
        let start =
            |j: usize| d.starts[j].unwrap_or_else(|| d.levels[j].as_ref().map_or(1, |l| l.start));
        let counts = self.counts.entry(r.id).or_default();
        counts[i] = Some(counts[i].map_or_else(|| start(i), |v| v.saturating_add(1)));
        for (j, count) in counts.iter_mut().enumerate().skip(i + 1) {
            if d.levels[j].as_ref().is_some_and(|l| l.restart > i) {
                *count = None;
            }
        }
        let mut result = String::new();
        let mut chars = d.levels[i].as_ref().unwrap().pattern.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '%'
                && let Some('1'..='9') = chars.peek()
            {
                let j = chars.next().unwrap() as usize - '1' as usize;
                if j <= i
                    && let Some(l) = &d.levels[j]
                {
                    result.push_str(&digits(counts[j].unwrap_or_else(|| start(j)), &l.format));
                }
            } else {
                result.push(c);
            }
        }
        result
    }
}
