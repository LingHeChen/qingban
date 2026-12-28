//! Slide-owned edits. Inherited artwork is never part of a selection.
use super::*;
use std::collections::HashSet;

impl Slide {
    pub fn refresh_animation(&mut self) {
        let mut animation = self
            .original
            .as_ref()
            .map(|o| {
                let mut a = o.scene.animation.clone();
                let clicks = o
                    .builds
                    .iter()
                    .filter(|b| b.start == BuildStart::Click)
                    .count();
                a.steps.truncate(a.steps.len().saturating_sub(clicks));
                if o.builds
                    .first()
                    .is_some_and(|b| b.start != BuildStart::Click)
                {
                    a.steps.clear();
                }
                a
            })
            .unwrap_or_default();
        let mut ids = HashSet::new();
        animation.retain_targets(&self.shapes, &mut ids);
        let auto = self.can_start_automatically();
        let builds = Arc::make_mut(&mut self.builds);
        builds.retain(|b| ids.contains(&b.target));
        if let Some(first) = builds.first_mut() {
            // Reordering or deleting can leave an "after previous" build
            // without a predecessor. Normalize it here, never on panel open.
            if !auto {
                first.start = BuildStart::Click;
            } else if first.start == BuildStart::After {
                first.start = BuildStart::With;
            }
        }
        for b in self.builds.iter() {
            b.append(&mut animation);
        }
        Arc::make_mut(&mut self.scene).animation = animation;
    }
    pub(super) fn max_source_id(&self) -> u32 {
        fn highest(s: &Shape) -> u32 {
            let nested = s
                .design
                .group
                .as_ref()
                .and_then(|g| g.objects.iter().map(highest).max())
                .unwrap_or(0);
            s.shape_id().max(nested)
        }
        self.shapes
            .iter()
            .chain(self.original.iter().flat_map(|o| o.shapes.iter()))
            .map(highest)
            .max()
            .unwrap_or(1)
            .max(self.original.as_ref().map_or(1, |o| o.max_id))
            .max(1)
    }
    /// Copy a selection in stacking order. Give group children independent
    /// IDs, keep internal connector references and don't inherit click effects.
    pub fn duplicate_objects(&mut self, indices: &[usize], offset: [f32; 2]) -> Result<Vec<usize>> {
        let items = self.copyable_objects(indices.iter().copied().collect())?;
        self.insert_copies(items, offset)
    }
    pub(super) fn copyable_objects(
        &self,
        indices: std::collections::BTreeSet<usize>,
    ) -> Result<Vec<Shape>> {
        let mut items = Vec::with_capacity(indices.len());
        for i in indices {
            let o = self.shapes.get(i).context("对象不存在")?;
            ensure!(!o.design.locked && !o.design.hidden, "无法复制受保护的对象");
            ensure!(o.footer.is_none(), "原生页脚不能直接复制，请使用页脚与页码");
            items.push(o.clone());
        }
        Ok(items)
    }
    pub(super) fn insert_copies(
        &mut self,
        mut copies: Vec<Shape>,
        offset: [f32; 2],
    ) -> Result<Vec<usize>> {
        fn allocate(s: &Shape, next: &mut u32, map: &mut HashMap<u32, u32>) -> Result<()> {
            if s.shape_id() != 0 {
                *next = next.checked_add(1).context("对象编号超出范围")?;
                ensure!(
                    map.insert(s.shape_id(), *next).is_none(),
                    "源对象编号重复，无法安全复制"
                );
            }
            if s.is_group()
                && let Some(g) = &s.design.group
            {
                for item in &g.objects {
                    allocate(item, next, map)?;
                }
            }
            Ok(())
        }
        type Ids = Arc<HashMap<u32, u32>>;
        fn update(s: &mut Shape, map: &Ids, rebased: &mut HashMap<*const HashMap<u32, u32>, Ids>) {
            // A new group has no source XML of its own. Rebase the references
            // of each independent source subtree, including previous copies.
            if s.origin.is_some() || s.detached.is_some() {
                s.replica = Some(match &s.replica {
                    Some(prev) => rebased
                        .entry(Arc::as_ptr(prev))
                        .or_insert_with(|| {
                            Arc::new(
                                prev.iter()
                                    .filter_map(|(&k, v)| Some((k, *map.get(v)?)))
                                    .collect(),
                            )
                        })
                        .clone(),
                    None => map.clone(),
                });
            }
            let is_group = s.is_group();
            let d = Arc::make_mut(&mut s.design);
            if let Some(id) = map.get(&d.id) {
                d.id = *id;
            }
            if is_group && let Some(g) = &mut d.group {
                for item in &mut g.objects {
                    update(item, map, rebased);
                }
            }
        }
        let mut map = HashMap::new();
        let mut max = self.max_source_id();
        for o in &copies {
            allocate(o, &mut max, &mut map)?;
        }
        let map = Arc::new(map);
        let mut rebased = HashMap::new();
        for s in &mut copies {
            update(s, &map, &mut rebased);
            let d = Arc::make_mut(&mut s.design);
            if !d.name.is_empty() {
                d.name = format!("{} 副本 {}", d.name, d.id);
            }
            s.x += offset[0];
            s.y += offset[1];
        }
        let start = self.shapes.len();
        self.shapes.extend(copies);
        Ok((start..self.shapes.len()).collect())
    }
}

// Map the boundaries of the unchanged prefix/suffix of an edited line.
// Indices in the renderer are UTF-8 byte offsets, always at scalar boundaries.
struct LineEdit {
    old: usize,
    new: usize,
    prefix: usize,
    end: usize,
    inserted: usize,
}
impl LineEdit {
    fn new(old: usize, new: usize, a: &str, b: &str) -> Self {
        let prefix = a
            .chars()
            .zip(b.chars())
            .take_while(|(x, y)| x == y)
            .map(|(ch, _)| ch.len_utf8())
            .sum::<usize>();
        let suffix = a[prefix..]
            .chars()
            .rev()
            .zip(b[prefix..].chars().rev())
            .take_while(|(x, y)| x == y)
            .map(|(ch, _)| ch.len_utf8())
            .sum::<usize>();
        Self {
            old,
            new,
            prefix,
            end: a.len() - suffix,
            inserted: b.len() - prefix - suffix,
        }
    }
    fn map(&self, at: usize) -> usize {
        let i = at - self.old;
        self.new
            + if i <= self.prefix && (i == 0 || self.prefix != self.end || i < self.prefix) {
                i
            } else {
                self.prefix + self.inserted + i.saturating_sub(self.end)
            }
    }
}
impl RichText {
    pub(super) fn revised(&self, text: &str, style: Style) -> Option<Self> {
        let mut next = self.clone();
        if text != self.original {
            let mut changes = Vec::new();
            let (mut a, mut b) = (0, 0);
            let mut new = text.split('\n');
            for src in self.original.split('\n') {
                let dst = new.next()?;
                if src.is_empty() && !dst.is_empty() {
                    return None;
                }
                changes.push(LineEdit::new(a, b, src, dst));
                a += src.len() + 1;
                b += dst.len() + 1;
            }
            if new.next().is_some() {
                return None;
            }
            let index =
                |i| changes[changes.partition_point(|c| c.old <= i).saturating_sub(1)].map(i);
            for run in next.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                let old = &self.original[run.range.clone()];
                run.range = index(run.range.start)..index(run.range.end);
                if run.field.is_some() && text.get(run.range.clone()) != Some(old) {
                    return None;
                }
            }
            next.original = text.to_string();
        }
        let base = self.base;
        if style != base {
            for p in &mut next.paragraphs {
                if base.align != style.align {
                    p.align = style.align;
                    p.justify = false;
                }
                if base.size != style.size {
                    p.font_size = style.size;
                }
                for run in &mut p.runs {
                    let s = &mut run.style;
                    if base.font != style.font
                        && let Some(face) = style.font
                    {
                        s.font = Some(face);
                        run.latin = face.into();
                        run.east_asian = face.into();
                    }
                    if base.bold != style.bold {
                        s.bold = style.bold;
                    }
                    if base.italic != style.italic {
                        s.italic = style.italic;
                    }
                    if base.underline != style.underline {
                        s.underline = style.underline;
                    }
                    if base.size != style.size {
                        s.size = style.size;
                    }
                    if base.color != style.color {
                        s.color = style.color;
                        run.alpha = 1.;
                    }
                    s.align = p.align;
                }
            }
            next.base = style;
        }
        Some(next)
    }
}
impl Shape {
    /// Visit visible, slide-owned text in native groups. Display lists of
    /// charts, tables and SmartArt have their own editing paths.
    pub fn visit_text<'a>(&'a self, mut visitor: impl FnMut(&[usize], &'a Shape) -> bool) -> bool {
        fn walk<'a>(
            item: &'a Shape,
            path: &mut Vec<usize>,
            visitor: &mut impl FnMut(&[usize], &'a Shape) -> bool,
        ) -> bool {
            if item.design.hidden {
                return true;
            }
            if item.is_group()
                && let Some(group) = &item.design.group
            {
                for (index, child) in group.objects.iter().enumerate() {
                    path.push(index);
                    let more = walk(child, path, visitor);
                    path.pop();
                    if !more {
                        return false;
                    }
                }
                return true;
            }
            item.text.is_empty() || visitor(path, item)
        }
        walk(self, &mut Vec::new(), &mut visitor)
    }

    /// Replace a Unicode scalar range without flattening fields, run styling
    /// or hyperlinks. Process multiple matches in descending character order.
    pub fn replace_text_span(&mut self, start: usize, end: usize, text: &str) -> Result<()> {
        ensure!(
            self.editable && !self.design.locked && !self.design.hidden && !self.is_group(),
            "该对象不支持修改文字"
        );
        ensure!(
            start <= end && !text.chars().any(|c| c.is_control() && c != '\t'),
            "替换内容不支持换行或控制字符"
        );
        let mut chars = self
            .text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(self.text.len()));
        let left = chars.nth(start).context("替换起点超出文本范围")?;
        let right = if end == start {
            left
        } else {
            chars.nth(end - start - 1).context("替换终点超出文本范围")?
        };
        let before = &self.text[left..right];
        ensure!(!before.contains(['\n', '\r']), "不支持跨段落替换");
        if before == text {
            return Ok(());
        }
        let mut revised = self
            .design
            .text
            .as_ref()
            .map(|source| {
                source
                    .revised(&self.text, self.style)
                    .context("原文格式已变化，请重新选择")
            })
            .transpose()?;
        if let Some(rich) = &mut revised {
            let mut matched = false;
            for r in rich.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                if r.range.end <= left
                    && (right != left || left != self.text.len() || r.range.end != left)
                {
                    continue;
                }
                if r.range.start >= right && (right != left || matched || r.range.start > left) {
                    r.range = r.range.start - (right - left) + text.len()
                        ..r.range.end - (right - left) + text.len();
                } else {
                    ensure!(r.field.is_none(), "替换范围含动态字段");
                    let new_start = if matched {
                        left + text.len()
                    } else {
                        r.range.start.min(left)
                    };
                    r.range = new_start..left + text.len() + r.range.end.saturating_sub(right);
                    matched = true;
                }
            }
            ensure!(matched, "此处没有可安全编辑的文字");
            rich.original.replace_range(left..right, text);
        }
        self.text.replace_range(left..right, text);
        self.protect_edited_footer();
        if revised.is_some() {
            Arc::make_mut(&mut self.design).text = revised;
        }
        Ok(())
    }
    pub fn replace_member_text_span(
        &mut self,
        path: &[usize],
        start: usize,
        end: usize,
        text: &str,
    ) -> Result<()> {
        let mut item = self;
        for &index in path {
            ensure!(
                item.is_group() && !item.design.locked && !item.design.hidden,
                "无法编辑此组合"
            );
            item = Arc::make_mut(&mut item.design)
                .group
                .as_mut()
                .and_then(|g| g.objects.get_mut(index))
                .context("组内对象不存在")?;
        }
        item.replace_text_span(start, end, text)
    }

    /// Recompute the rich-text run map once per edit, never per paint tick.
    pub fn sync_text(&mut self) {
        if self.rich_text().is_some() {
            return;
        }
        if self
            .design
            .text
            .as_ref()
            .is_some_and(|src| src.original != self.text)
        {
            self.protect_edited_footer();
        }
        if let Some(source) = &self.design.text {
            let mut text = source
                .revised(&self.text, self.style)
                .unwrap_or_else(|| self.rebuilt_text());
            if let Some(list) = self.list_override {
                list.apply(&mut text);
            }
            Arc::make_mut(&mut self.design).text = Some(text);
        }
    }
}

// Recalculate displayed field values after a structural edit. Do not turn a
// live OOXML field into a literal or detach unaffected history snapshots.
impl Deck {
    pub fn refresh_numbers(&mut self, range: Range<usize>) {
        for i in range.start..range.end.min(self.slides.len()) {
            let number = (self.first_number + i).to_string();
            let page = &mut self.slides[i];
            for item in &mut page.shapes {
                if item.footer.is_some_and(|stamp| stamp.omit_first)
                    && item.design.hidden != (i == 0)
                {
                    Arc::make_mut(&mut item.design).hidden = i == 0;
                }
            }
            renumber(&mut page.shapes, &number);
            if page.scene.underlay.iter().any(has_number) {
                renumber(&mut Arc::make_mut(&mut page.scene).underlay, &number);
            }
            if page
                .scene
                .suppressed_underlay
                .iter()
                .flatten()
                .any(has_number)
                && let Some(hidden) = &mut Arc::make_mut(&mut page.scene).suppressed_underlay
            {
                renumber(hidden, &number);
            }
        }
    }
}
pub(super) fn has_number(o: &Shape) -> bool {
    o.rich_text().is_some_and(|t| {
        t.paragraphs
            .iter()
            .flat_map(|p| &p.runs)
            .any(|r| r.field.as_deref() == Some("slidenum"))
    }) || o
        .design
        .group
        .as_ref()
        .is_some_and(|g| g.objects.iter().any(has_number))
}
fn renumber(shapes: &mut [Shape], number: &str) {
    for o in shapes.iter_mut().filter(|s| has_number(s)) {
        let design = Arc::make_mut(&mut o.design);
        if let Some(g) = &mut design.group {
            renumber(&mut g.objects, number);
        }
        let Some(t) = &mut design.text else { continue };
        if t.original != o.text {
            continue;
        }
        let mut rebuilt = String::with_capacity(o.text.len());
        let mut prev = 0;
        for run in t.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
            rebuilt.push_str(&o.text[prev..run.range.start]);
            let start = rebuilt.len();
            if run.field.as_deref() == Some("slidenum") {
                rebuilt.push_str(number);
            } else {
                rebuilt.push_str(&o.text[run.range.clone()]);
            }
            prev = run.range.end;
            run.range = start..rebuilt.len();
        }
        rebuilt.push_str(&o.text[prev..]);
        t.original.clone_from(&rebuilt);
        o.text = rebuilt;
    }
}
