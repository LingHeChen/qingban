//! Editable lists keep one logical counter per list, including across new
//! paragraphs. Existing styles and numbering definitions remain untouched.
use super::*;
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering::Relaxed},
};

fn defaults(kind: List) -> &'static Arc<Definition> {
    static BULLETS: OnceLock<Arc<Definition>> = OnceLock::new();
    static NUMBERS: OnceLock<Arc<Definition>> = OnceLock::new();
    let cache = if kind == List::Bullet {
        &BULLETS
    } else {
        &NUMBERS
    };
    cache.get_or_init(|| {
        let mut d = Definition::default();
        for (i, entry) in d.levels.iter_mut().enumerate() {
            let (format, pattern, hanging) = if kind == List::Bullet {
                ("bullet", ["•", "◦", "▪"][i % 3].to_owned(), 20.)
            } else {
                (
                    "decimal",
                    (1..=i + 1).map(|n| format!("%{n}.")).collect(),
                    20. + 9. * i as f32,
                )
            };
            *entry = Some(Arc::new(Level {
                kind,
                format: format.into(),
                pattern,
                start: 1,
                restart: i,
                left: Some(18. * i as f32 + hanging),
                hanging: Some(hanging),
                align: Align::Left,
            }));
        }
        Arc::new(d)
    })
}
pub(in crate::office::word) fn default_xml(kind: List, id: u32) -> String {
    let mut xml =
        format!(r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="multilevel"/>"#);
    for (index, level) in defaults(kind).levels.iter().flatten().enumerate() {
        let fmt = &level.format;
        let text = &level.pattern;
        let left = (level.left.unwrap() * 20.) as u32;
        let hanging = (level.hanging.unwrap() * 20.) as u32;
        xml.push_str(&format!(r#"<w:lvl w:ilvl="{index}"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:tabs><w:tab w:val="num" w:pos="{left}"/></w:tabs><w:ind w:left="{left}" w:hanging="{hanging}"/></w:pPr></w:lvl>"#));
    }
    xml.push_str("</w:abstractNum>");
    xml
}

fn next_instance() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}
impl Reference {
    fn fresh(kind: List) -> Self {
        Self {
            id: Instance::Draft(next_instance()),
            definition: defaults(kind).clone(),
            index: 0,
            hanging: 20.,
        }
    }
    fn restarted(&self) -> Self {
        let id = match self.id {
            Instance::Native(source) | Instance::Restart(_, source) => {
                Instance::Restart(next_instance(), source)
            }
            Instance::Draft(_) => Instance::Draft(next_instance()),
        };
        let mut copy = Self { id, ..self.clone() };
        Arc::make_mut(&mut copy.definition).starts[0] = Some(1);
        copy
    }
    fn level(&self) -> &Level {
        self.definition.levels[self.index].as_deref().unwrap()
    }
    fn at(&self, index: usize) -> Option<Self> {
        let level = self.definition.levels.get(index)?.as_deref()?;
        Some(Self {
            index,
            hanging: level
                .hanging
                .unwrap_or(self.hanging)
                .min(level.left.unwrap_or(720.)),
            ..self.clone()
        })
    }
    fn offset(&self) -> f32 {
        self.level()
            .left
            .map_or(18. * self.index as f32, |n| (n - self.hanging).max(0.))
    }
}

impl Paragraph {
    pub fn list_level(&self) -> Option<usize> {
        self.list
            .map(|_| self.list_reference().map_or(1, |r| r.index + 1))
    }
    pub(in crate::office::word) fn list_changed(&self, other: &Self) -> bool {
        let id = |p: &Self| p.list_reference().map(|r| (r.id, r.index));
        self.list != other.list || id(self) != id(other)
    }
    fn apply_reference(&mut self, new: Option<Reference>) {
        let base = self.indent - self.list_reference().map_or(0., Reference::offset);
        self.indent = (base + new.as_ref().map_or(0., Reference::offset)).clamp(0., 720.);
        self.metrics.first = 0.;
        self.metrics.first_chars = None;
        self.list = new.as_ref().map(|r| r.level().kind);
        self.numbering = new;
    }
}

// Never copy a source package's numId. Give each pasted list independent
// counters while retaining its hierarchy and paragraph indentation.
pub(in crate::office::word) fn portable_lists(lines: &mut [Paragraph]) {
    let mut numbers = HashMap::new();
    for p in lines {
        let Some(kind) = p.list else {
            p.numbering = None;
            continue;
        };
        let Some(r) = p.list_reference() else {
            continue;
        };
        let key = (r.id, kind == List::Bullet);
        p.numbering = numbers
            .entry(key)
            .or_insert_with(|| Reference::fresh(kind))
            .at(r.index);
    }
}

impl Word {
    fn list_targets(&self, mut rows: Range<usize>) -> Result<()> {
        ensure!(
            !rows.is_empty() && rows.end <= self.lines.len() && rows.all(|i| self.can_split(i)),
            "请选择普通正文段落，原有列表已保留"
        );
        Ok(())
    }

    pub fn set_list(&mut self, rows: Range<usize>, kind: Option<List>) -> Result<bool> {
        self.list_targets(rows.clone())?;
        if self.lines[rows.clone()].iter().all(|p| p.list == kind) {
            return Ok(false);
        }
        let base = kind.map(|kind| {
            rows.start
                .checked_sub(1)
                .and_then(|i| self.lines[i].list_reference())
                .filter(|r| r.level().kind == kind)
                .cloned()
                .unwrap_or_else(|| Reference::fresh(kind))
        });
        for p in &mut self.lines[rows] {
            if p.list.is_none() && kind.is_none() {
                continue;
            }
            let level = p.list_reference().map(|r| r.index);
            let next = base.as_ref().map(|r| {
                level
                    .and_then(|i| r.at(i))
                    .filter(|s| s.level().kind == r.level().kind)
                    .unwrap_or_else(|| r.clone())
            });
            p.apply_reference(next);
        }
        Ok(true)
    }

    /// Restart or continue a contiguous group from a top-level numbered
    /// paragraph. Independent lists outside the group keep their identity.
    pub fn renumber(&mut self, at: usize, restart: bool) -> Result<bool> {
        let eligible = |r: &&Reference| r.index == 0 && r.level().kind == List::Number;
        let current = self
            .lines
            .get(at)
            .and_then(Paragraph::list_reference)
            .filter(eligible)
            .context("请选择一级编号段落")?;
        let next = if restart {
            current.restarted()
        } else {
            self.lines[..at]
                .iter()
                .rev()
                .filter(|p| p.cell.is_none())
                .filter_map(Paragraph::list_reference)
                .find(eligible)
                .cloned()
                .context("前文没有可接续的编号")?
        };
        if next.id == current.id {
            return Ok(false);
        }
        let mut changes = Vec::new();
        for p in &self.lines[at..] {
            let Some(old) = p.list_reference().filter(|r| r.id == current.id) else {
                break;
            };
            let new = next
                .at(old.index)
                .filter(|r| r.level().kind == old.level().kind)
                .context("两组列表的层级不一致，原编号已保留")?;
            changes.push(new);
        }
        let end = at + changes.len();
        self.list_targets(at..end)?;
        for (p, r) in self.lines[at..end].iter_mut().zip(changes) {
            p.apply_reference(Some(r));
        }
        Ok(true)
    }

    /// Resolve every destination level first, so encountering the edge of a
    /// custom Word definition cannot partially reformat a multi-line selection.
    pub fn change_list_level(&mut self, rows: Range<usize>, deeper: bool) -> Result<bool> {
        self.list_targets(rows.clone())?;
        let mut pending = [None, None];
        let mut changes = Vec::with_capacity(rows.len());
        for p in &self.lines[rows.clone()] {
            let kind = p.list.context("请选择连续的列表段落")?;
            let r = p.list_reference().unwrap_or_else(|| {
                pending[usize::from(kind == List::Bullet)]
                    .get_or_insert_with(|| Reference::fresh(kind))
            });
            if !deeper && r.index == 0 {
                changes.push(None);
            } else {
                let index = if deeper { r.index + 1 } else { r.index - 1 };
                ensure!(index < DEPTH, "列表最多支持 9 级");
                changes.push(Some(
                    r.at(index).context("原文档未定义这个层级，列表已保留")?,
                ));
            }
        }
        for (p, r) in self.lines[rows].iter_mut().zip(changes) {
            p.apply_reference(r);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, Kind};

    fn read(bytes: Vec<u8>) -> Result<Word> {
        let Body::Word(doc) = Body::read(Kind::Word, bytes)? else {
            unreachable!()
        };
        Ok(doc)
    }
    fn markers(d: &Word) -> Vec<String> {
        let mut counter = ListState::default();
        d.lines.iter().map(|p| counter.advance(p)).collect()
    }

    #[test]
    fn word_list_hierarchy_native_round_trip_split_and_portable_copy() -> Result<()> {
        let mut d = read(Kind::Word.template().to_vec())?;
        d.paste_paragraphs(
            0,
            0..0,
            "主项\n子项甲\n子项乙\n主项乙\n明细\n间隔\n事项\n备注",
        );
        let original_count = d
            .pkg
            .xml(paragraph::NUMBERING)?
            .matches("<w:abstractNum ")
            .count();
        d.set_list(0..5, Some(List::Number))?;
        d.change_list_level(1..3, true)?;
        d.change_list_level(4..5, true)?;
        d.set_list(6..8, Some(List::Bullet))?;
        d.change_list_level(7..8, true)?;
        let expected = ["1.", "1.1.", "1.2.", "2.", "2.1.", "", "•", "◦"];
        assert_eq!(markers(&d), expected);
        let mut d = read(d.bytes()?)?;
        assert_eq!(markers(&d), expected);
        let original = d.pkg.xml(paragraph::NUMBERING)?;
        assert_eq!(
            original.matches("<w:abstractNum ").count(),
            original_count + 2
        );
        assert!(d.split(1, 2));
        d.change_list_level(2..3, true)?;
        assert_eq!(
            markers(&d)[..6],
            ["1.", "1.1.", "1.1.1.", "1.2.", "2.", "2.1."]
        );
        let d = read(d.bytes()?)?;
        assert_eq!(d.pkg.xml(paragraph::NUMBERING)?, original);
        assert_eq!(d.lines[2].list_level(), Some(3));
        let clip = TextSpan::new((0, 0), (3, 3)).fragment(&d).unwrap();
        let mut dest = read(Kind::Word.template().to_vec())?;
        TextSpan::new((0, 0), (0, 0))
            .paste(&mut dest, &clip)
            .unwrap();
        let dest = read(dest.bytes()?)?;
        assert_eq!(markers(&dest), ["1.", "1.1.", "1.1.1.", "1.2."]);
        Ok(())
    }
}
