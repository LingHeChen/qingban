//! The system clipboard carries only readable text and the host's opaque marker.
//! Retain just the selected objects and their native fragments in memory. No
//! source package, relationship IDs or workspace paths are handed to the OS.
use super::*;
use std::collections::BTreeSet;

/// These two forms share pictures, charts and text layouts through Arc. On the
/// same page a native replica can reuse every source relationship. For a new
/// page we explicitly detach each reference or refuse the entire operation.
pub struct ObjectBlock {
    page: u64,
    indices: BTreeSet<usize>,
    items: Vec<Shape>,
    detached: Result<Vec<Shape>, String>,
}
pub(super) struct Detached {
    pub(super) xml: String,
    pub(super) original: Shape,
}

impl ObjectBlock {
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn portable(&self) -> bool {
        self.detached.is_ok()
    }
    pub fn source_page(&self, deck: &Deck) -> Option<usize> {
        deck.slides.iter().position(|s| s.identity == self.page)
    }
    pub fn can_move(&self, deck: &Deck) -> bool {
        let Some(slide) = self.source_page(deck).and_then(|i| deck.slides.get(i)) else {
            return false;
        };
        // Charts imported from another application can carry additional
        // workbook formulas which are not part of the editable data cache.
        self.portable()
            && slide
                .scene
                .animation
                .steps
                .iter()
                .all(|s| s.effects.is_empty())
            && slide.scene.animation.triggers.is_empty()
            && !slide.shapes.iter().any(|s| s.geom == Geometry::Line)
            && self.items.iter().all(|s| {
                s.design.placeholder.is_none()
                    && !(s.origin.is_some() && matches!(s.graphic(), Some(Graphic::Chart(_))))
            })
    }
    pub fn text(&self) -> String {
        fn append(o: &Shape, parts: &mut Vec<String>) {
            if o.is_group()
                && let Some(group) = &o.design.group
            {
                for child in &group.objects {
                    append(child, parts);
                }
                return;
            }
            parts.push(match o.graphic() {
                Some(Graphic::Table(table)) => table.tsv(),
                Some(Graphic::Chart(chart)) => chart.tsv(),
                _ if !o.text.is_empty() => o.text.clone(),
                _ if !o.object_name().is_empty() => o.object_name().to_owned(),
                _ => "演示文稿对象".into(),
            })
        }
        let mut parts = vec![];
        for item in &self.items {
            append(item, &mut parts);
        }
        parts.join("\n")
    }
}

impl Detached {
    fn capture(node: Node, original: &Shape, budget: &mut usize) -> Result<Arc<Self>> {
        ensure!(
            matches!(
                node.tag_name().name(),
                "sp" | "cxnSp" | "pic" | "graphicFrame"
            ),
            "无法安全复制此对象的扩展格式"
        );
        let mut edits = vec![];
        let start = node.range().start;
        *budget = budget
            .checked_sub(raw(node).len())
            .context("所选对象内容过多，请分批复制")?;
        let mut picture = false;
        for n in node.descendants().filter(Node::is_element) {
            if tag(n, "hlinkClick") && n.parent().is_some_and(|meta| tag(meta, "cNvPr"))
                || tag(n, "ph") && n.parent().is_some_and(|p| tag(p, "nvPr"))
            {
                // The link is recreated by save_links. A destination layout
                // must not capture an unrelated placeholder with the same idx.
                edits.push((
                    n.range().start - start..n.range().end - start,
                    String::new(),
                ));
                continue;
            }
            ensure!(
                !matches!(
                    n.tag_name().name(),
                    "hlinkHover"
                        | "hlinkClick"
                        | "oleObj"
                        | "AlternateContent"
                        | "audioFile"
                        | "videoFile"
                        | "contentPart"
                ),
                "对象含嵌入内容或文字链接，不能安全地跨页复制"
            );
            for a in n.attributes().filter(|a| {
                a.namespace()
                    .is_some_and(|ns| ns == REL || ns.ends_with("/relationships"))
            }) {
                ensure!(
                    !picture
                        && tag(n, "blip")
                        && a.name() == "embed"
                        && original.image.is_some()
                        && n.parent()
                            .is_some_and(|p| tag(p, "blipFill") && p.parent() == Some(node)),
                    "此对象含额外的媒体或关联，不能安全地跨页复制"
                );
                picture = true;
            }
        }
        ensure!(
            picture == original.image.is_some(),
            "图片缺少可复制的原始资源"
        );
        // A fragment may rely on prefixes declared on the source root. Add
        // them locally so that the destination's namespace choices don't matter.
        let head = opening(node);
        let mut attrs = String::new();
        for ns in node.namespaces() {
            let key = ns
                .name()
                .map_or_else(|| "xmlns".to_owned(), |prefix| format!("xmlns:{prefix}"));
            if head.split_whitespace().any(|token| {
                token == key
                    || token
                        .strip_prefix(&key)
                        .is_some_and(|tail| tail.starts_with('='))
            }) {
                continue;
            }
            attrs.push_str(&format!(r#" {key}="{}""#, esc(ns.uri())));
        }
        *budget = budget
            .checked_sub(attrs.len())
            .context("所选对象内容过多，请分批复制")?;
        edits.push((head.len()..head.len(), attrs));
        let xml = patch(raw(node), edits)?;
        Document::parse(&xml).context("源对象依赖无法独立复制的命名空间")?;
        Ok(Arc::new(Self {
            xml,
            original: original.clone(),
        }))
    }
}

impl Deck {
    pub fn copy_objects(&self, page: usize, indices: &[usize]) -> Result<ObjectBlock> {
        let slide = self.slides.get(page).context("源页面不存在")?;
        let indices = indices.iter().copied().collect::<BTreeSet<_>>();
        ensure!(
            !indices.is_empty() && indices.len() <= 512,
            "请选中 1 至 512 个对象"
        );
        let items = slide.copyable_objects(indices.clone())?;
        let detached = self
            .detach_objects(slide, &items)
            .map_err(|e| e.to_string());
        Ok(ObjectBlock {
            page: slide.identity,
            indices,
            items,
            detached,
        })
    }
    fn detach_objects(&self, slide: &Slide, items: &[Shape]) -> Result<Vec<Shape>> {
        let xml = slide
            .original
            .as_ref()
            .map(|s| self.pkg.xml(&s.path))
            .transpose()?;
        let doc = Document::parse(xml.as_deref().unwrap_or(BLANK))?;
        let tree = desc(doc.root_element(), "spTree").context("源页面缺少对象树")?;
        let sources = slide.source_objects(tree)?;
        let mut copies = items.to_vec();
        let mut budget = 8 * 1024 * 1024;
        for item in &mut copies {
            self.detach(item, &sources, &mut budget, false)?;
        }
        Ok(copies)
    }
    fn detach(
        &self,
        item: &mut Shape,
        sources: &[(Node, &Shape)],
        budget: &mut usize,
        nested: bool,
    ) -> Result<()> {
        ensure!(
            item.can_edit_metadata()
                && item.footer.is_none()
                && item.link != links::State::Protected,
            "所选内容含媒体、字段或受保护的链接，请改用复用幻灯片"
        );
        if let Some(link) = item.design.jump.as_ref() {
            match link {
                Jump::Part(_) | Jump::Slide(_) => {
                    let target = self.link_index(link).context("链接指向的页面已删除")?;
                    Arc::make_mut(&mut item.design).jump = self.link_to(target);
                }
                Jump::Web(url) => ensure!(links::safe_web(url), "不支持复制这个网页地址"),
                _ => {}
            }
            item.link = links::State::Changed;
        }
        let source = item
            .origin
            .take()
            .map(|j| sources.get(j).copied().context("缺少源对象"))
            .transpose()?;
        if item.is_group() {
            ensure!(
                !item.grouping.keep,
                "此组合需保留原有布局，请改用复用幻灯片"
            );
            let children = &mut Arc::make_mut(&mut item.design)
                .group
                .as_mut()
                .context("组合内容缺失")?
                .objects;
            for child in children {
                self.detach(child, sources, budget, true)?;
            }
            return Ok(());
        }
        if let Some(g) = &mut Arc::make_mut(&mut item.design).graphic {
            ensure!(!nested, "组合包含原生表格或图表，请改用复用幻灯片");
            match &**g {
                Graphic::Table(_) => {}
                Graphic::Chart(chart) => {
                    chart.validate()?;
                    // Rebuild an independent workbook from the chart's live
                    // data. Never borrow a same-named part in another deck.
                    if chart.source.is_some()
                        && let Graphic::Chart(c) = Arc::make_mut(g)
                    {
                        c.source = None;
                    }
                    item.replica = None;
                    return Ok(());
                }
                Graphic::SmartArt(_) => bail!("跨页复制 SmartArt 请改用复用幻灯片"),
            }
        } else {
            ensure!(
                item.design.group.is_none(),
                "此对象包含特殊绘图，请改用复用幻灯片"
            );
            ensure!(
                item.image.is_none() || item.can_store_replacement(),
                "此图片包含不支持复制的效果"
            );
        }
        if let Some((node, original)) = source {
            ensure!(
                item.shape_id() != 0 && original.shape_id() != 0,
                "对象缺少有效编号"
            );
            item.detached = Some(Detached::capture(node, original, budget)?);
        }
        Arc::make_mut(&mut item.design).placeholder = None;
        Ok(())
    }
    /// Nothing leaves the source until every destination check has passed.
    /// A stale selection must never remove a newly edited or reordered object.
    pub fn move_objects(&mut self, page: usize, block: &ObjectBlock) -> Result<Vec<usize>> {
        let source = block.source_page(self).context("源页面已删除，无法移动")?;
        ensure!(block.can_move(self), "原页面关联已改变，请重新选择对象");
        let slide = &self.slides[source];
        for (&index, old) in block.indices.iter().zip(&block.items) {
            ensure!(
                slide
                    .shapes
                    .get(index)
                    .is_some_and(|o| Arc::ptr_eq(&o.design, &old.design)
                        && o.rect() == old.rect()
                        && o.text == old.text
                        && o.style == old.style
                        && o.fill == old.fill
                        && o.geom == old.geom
                        && o.inset == old.inset
                        && o.image.as_ref().map(Picture::cache_id)
                            == old.image.as_ref().map(Picture::cache_id)),
                "剪切后源对象已变化，请重新剪切"
            );
        }
        if source == page {
            return Ok(block.indices.iter().copied().collect());
        }
        let copied = self.paste_objects(page, block)?;
        let slide = &mut self.slides[source];
        let mut j = 0;
        slide.shapes.retain(|_| {
            let keep = !block.indices.contains(&j);
            j += 1;
            keep
        });
        slide.refresh_animation();
        Ok(copied)
    }
    pub fn paste_objects(&mut self, page: usize, block: &ObjectBlock) -> Result<Vec<usize>> {
        let dest = self.slides.get(page).context("目标页面不存在")?;
        let items = if dest.identity == block.page {
            &block.items
        } else {
            block
                .detached
                .as_ref()
                .map_err(|msg| anyhow::anyhow!("{msg}"))?
        };
        fn check(deck: &Deck, page: usize, item: &Shape) -> Result<()> {
            if let Some(link @ (Jump::Slide(_) | Jump::Part(_))) = &item.design.jump {
                let target = deck
                    .link_index(link)
                    .context("对象包含其他文稿的页内链接，请先移除该链接")?;
                ensure!(page != target, "此对象链接到目标页本身，请先修改链接");
            }
            if item.is_group()
                && let Some(group) = &item.design.group
            {
                for child in &group.objects {
                    check(deck, page, child)?;
                }
            }
            Ok(())
        }
        for item in items {
            check(self, page, item)?;
        }
        let (mut l, mut t, mut r, mut b) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for item in items {
            l = l.min(item.x);
            t = t.min(item.y);
            r = r.max(item.x + item.w);
            b = b.max(item.y + item.h);
        }
        let shift = |a: f32, b: f32, limit: f32, n: f32| {
            if b - a > limit {
                return if a >= limit || b <= 0. { -a } else { 0. };
            }
            let step = if b + 14. > limit { -14. } else { 14. };
            (step * n).clamp(-a, (limit - b).max(-a))
        };
        let first = &items[0];
        let mut delta = [0., 0.];
        for n in 0..=12 {
            let x = shift(l, r, self.width, n as f32);
            let y = shift(t, b, self.height, n as f32);
            delta = [x, y];
            if !dest
                .shapes
                .iter()
                .any(|o| o.rect() == [first.x + x, first.y + y, first.w, first.h])
            {
                break;
            }
        }
        self.slides[page].insert_copies(items.to_vec(), delta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn blank() -> Result<Deck> {
        Deck::read(Package::new(
            include_bytes!("../../assets/blank.pptx").to_vec(),
        )?)
    }
    fn reopen(deck: &Deck) -> Result<Deck> {
        Deck::read(Package::new(deck.bytes()?)?)
    }

    #[test]
    fn cross_deck_objects_keep_native_appearance_and_independent_chart_data() -> Result<()> {
        let mut source = blank()?;
        source.slides = vec![Slide::blank(), Slide::blank()];
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(96, 48).write_to(&mut png, image::ImageFormat::Png)?;
        let mut pic = Shape::image(
            Picture::from_bytes(png.into_inner())?,
            source.width,
            source.height,
        );
        pic.crop_picture([0.25, 0., 0., 0.])?;
        let mut table = SlideTable::new(2, 2)?;
        table.cells[0][0].set_text("部门");
        source.slides[0].shapes = vec![
            Shape::textbox(10., 20., 210., 58., "原始文字"),
            pic,
            Shape::from_graphic([30., 160., 240., 76.], Graphic::Table(table))?,
            Shape::from_graphic(
                [380., 80., 285., 170.],
                Graphic::chart(Chart::new(ChartKind::Column)),
            )?,
        ];
        source.set_link(0, 0, Some(Jump::Web("https://example.com/doc".into())))?;
        let source = reopen(&source)?;
        let copied = source.copy_objects(0, &[3, 1, 2, 0])?;
        let mut dest = blank()?;
        let orig = dest.slides[0].shapes.len();
        let ids = dest.paste_objects(0, &copied)?;
        assert_eq!(ids, (orig..orig + 4).collect::<Vec<_>>());
        let second = dest.paste_objects(0, &copied)?;
        let shapes = &mut dest.slides[0].shapes;
        let Some(Graphic::Chart(mut chart)) = shapes[ids[3]].graphic().cloned() else {
            panic!()
        };
        chart.series[0].values[0] = Some(908.);
        shapes[ids[3]].set_graphic(Graphic::Chart(chart))?;
        let Some(Graphic::Table(mut table)) = shapes[ids[2]].graphic().cloned() else {
            panic!()
        };
        table.cells[0][0].set_text("部门修订");
        shapes[ids[2]].set_graphic(Graphic::Table(table))?;
        shapes[ids[0]].text = "独立文字".into();
        let saved = reopen(&dest)?;
        let out = &saved.slides[0].shapes;
        assert_eq!(out[ids[0]].text, "独立文字");
        assert_eq!(
            out[ids[0]].design.jump,
            source.slides[0].shapes[0].design.jump
        );
        assert_eq!(out[second[0]].text, "原始文字");
        assert_ne!(out[second[0]].x, out[ids[0]].x);
        assert!(out[ids[1]].image.is_some());
        assert_eq!(out[ids[1]].design.crop, [0.25, 0., 0., 0.]);
        let Some(Graphic::Table(table)) = out[ids[2]].graphic() else {
            panic!()
        };
        assert_eq!(table.cells[0][0].body.text, "部门修订");
        let Some(Graphic::Chart(first)) = out[ids[3]].graphic() else {
            panic!()
        };
        let Some(Graphic::Chart(second)) = out[second[3]].graphic() else {
            panic!()
        };
        assert_ne!(first.source, second.source);
        assert_eq!(first.series[0].values[0], Some(908.));
        assert_ne!(first.series[0].values[0], second.series[0].values[0]);
        assert_eq!(source.slides[0].shapes[0].text, "原始文字");
        Ok(())
    }
    #[test]
    fn page_links_and_group_children_survive_paste_but_never_jump_between_files() -> Result<()> {
        let mut deck = blank()?;
        deck.slides = vec![Slide::blank(), Slide::blank(), Slide::blank()];
        deck.slides[0].shapes = vec![
            Shape::textbox(8., 20., 200., 36., "A"),
            Shape::textbox(60., 180., 230., 58., "B"),
        ];
        deck.slides[0].group_objects(&[0, 1])?;
        deck.slides[0]
            .shapes
            .push(Shape::textbox(12., 300., 100., 42., "详情"));
        deck.set_link(0, 1, deck.link_to(2))?;
        let mut deck = reopen(&deck)?;
        let copy = deck.copy_objects(0, &[0, 1])?;
        let mut other = blank()?;
        let n = other.slides[0].shapes.len();
        assert!(other.paste_objects(0, &copy).is_err());
        assert_eq!(other.slides[0].shapes.len(), n);
        deck.paste_objects(1, &copy)?;
        deck.slides[1].shapes[0].set_member_text(&[0], "C".into())?;
        deck.slides.swap(0, 2);
        let saved = reopen(&deck)?;
        let items = &saved.slides[1].shapes;
        assert_eq!(items[0].design.group.as_ref().unwrap().objects[0].text, "C");
        assert_eq!(
            saved.link_index(items[1].design.jump.as_ref().unwrap()),
            Some(0)
        );
        Ok(())
    }
}
