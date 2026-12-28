//! Only explicitly edited links are spliced into the package. Existing
//! relationship IDs can be shared by a shape, text runs and other objects.
use super::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    #[default]
    Original,
    Protected,
    Changed,
}
pub(super) fn identity() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// No browser access in the file engine. The desktop client parses the URL
/// again and asks before opening it. Never turn a package path into a URL.
pub(super) fn safe_web(url: &str) -> bool {
    if url.len() > 4096
        || url.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c,'\\'|'<'|'>'|'"'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
    {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let host = rest.split(['?', '#', '/']).next().unwrap_or_default();
    !host.is_empty() && !host.starts_with(':') && !host.contains(['@', '%'])
}
impl Shape {
    pub fn can_edit_link(&self) -> bool {
        self.can_edit_metadata() && self.link != State::Protected && self.footer.is_none()
    }
    pub(super) fn read_link(&mut self, n: Node, meta: Option<Node>, web: Option<&Relations>) {
        let Some(meta) = meta else { return };
        if let Some(body) = child(n, "txBody")
            && desc(body, "hlinkClick").is_some()
        {
            // Do not mask a partial text-run hyperlink with a shape action.
            self.link = State::Protected;
        }
        let Some(click) = child(meta, "hlinkClick") else {
            return;
        };
        if attr(click, "action").is_none_or(str::is_empty)
            && let Some(url) = rid(click).and_then(|id| web?.get(id))
        {
            Arc::make_mut(&mut self.design).jump = Some(Jump::Web(url.clone()));
        }
        if self.design.jump.is_none()
            || click.children().any(|c| c.is_element())
            || meta
                .children()
                .filter(|c| tag(*c, "hlinkClick"))
                .nth(1)
                .is_some()
        {
            self.link = State::Protected;
        }
    }
    fn links_changed(&self) -> bool {
        self.link == State::Changed
            || self.is_group()
                && self
                    .design
                    .group
                    .as_ref()
                    .is_some_and(|g| g.objects.iter().any(Shape::links_changed))
    }
}
impl Deck {
    pub fn link_to(&self, page: usize) -> Option<Jump> {
        self.slides.get(page).map(|s| Jump::Slide(s.identity))
    }
    pub fn link_index(&self, link: &Jump) -> Option<usize> {
        match link {
            Jump::Slide(id) => self.slides.iter().position(|s| s.identity == *id),
            Jump::Part(path) => self.linked_slide(path),
            _ => None,
        }
    }
    pub fn set_link(
        &mut self,
        page: usize,
        object: usize,
        mut target: Option<Jump>,
    ) -> Result<bool> {
        let slide = self.slides.get(page).context("幻灯片不存在")?;
        let item = slide.shapes.get(object).context("对象不存在")?;
        ensure!(
            item.can_edit_link(),
            "无法覆盖媒体、现有文字链接或受保护的动作"
        );
        if let Some(to) = &target {
            ensure!(
                !slide
                    .scene
                    .animation
                    .triggers
                    .contains_key(&item.shape_id()),
                "此对象已用于触发动画"
            );
            match to {
                Jump::Part(_) | Jump::Slide(_) => {
                    let index = self.link_index(to).context("链接的目标页面已删除")?;
                    ensure!(index != page, "请链接到其他页面");
                    if item.design.jump.as_ref().and_then(|j| self.link_index(j)) == Some(index) {
                        return Ok(false);
                    }
                    target = self.link_to(index);
                }
                Jump::Web(value) => ensure!(
                    safe_web(value),
                    "仅支持完整的 HTTP 或 HTTPS 网页地址，不能包含登录信息"
                ),
                _ => {}
            }
        }
        if item.design.jump == target {
            return Ok(false);
        }
        let item = &mut self.slides[page].shapes[object];
        Arc::make_mut(&mut item.design).jump = target;
        item.link = State::Changed;
        Ok(true)
    }

    // Resolve new and copied pages after paths have been allocated. Temporary
    // in-memory identities survive undo and moves but never enter OOXML.
    pub(super) fn save_links(&self, paths: &[String], changes: &mut Changes) -> Result<()> {
        let mut pending = self
            .slides
            .iter()
            .zip(paths)
            .filter(|(slide, _)| slide.shapes.iter().any(Shape::links_changed))
            .peekable();
        if pending.peek().is_none() {
            return Ok(());
        }
        let targets = self
            .slides
            .iter()
            .zip(paths)
            .map(|(s, p)| (s.identity, p.as_str()))
            .collect::<HashMap<_, _>>();
        for (slide, path) in pending {
            let staged = |key: &str| -> Result<String> {
                if let Some(bytes) = changes.get(key) {
                    return Ok(std::str::from_utf8(bytes)?.to_owned());
                }
                self.pkg.xml(key)
            };
            let xml = staged(path)?;
            let table = rel_path(path);
            let rels = if changes.contains_key(&table) || self.pkg.part_names().any(|s| s == table)
            {
                staged(&table)?
            } else {
                new_rels()
            };
            let doc = Document::parse(&xml)?;
            let rd = Document::parse(&rels)?;
            let mut edits = Splice {
                targets: &targets,
                used: rd
                    .root_element()
                    .children()
                    .filter_map(|r| attr(r, "Id"))
                    .collect(),
                serial: 1,
                nodes: vec![],
                old: HashSet::new(),
                new: String::new(),
            };
            let tree = desc(doc.root_element(), "spTree").context("页内链接缺少画布")?;
            edits.nodes(tree, &slide.shapes)?;
            let page = patch(&xml, edits.nodes)?;
            let revised = Document::parse(&page)?;
            for n in revised.descendants().filter(Node::is_element) {
                for a in n.attributes().filter(|a| a.namespace().is_some()) {
                    edits.old.remove(a.value());
                }
            }
            let remove = rd
                .root_element()
                .children()
                .filter(|r| {
                    attr(*r, "Id").is_some_and(|id| edits.old.contains(id))
                        && attr(*r, "Type")
                            .is_some_and(|s| s.ends_with("/slide") || s.ends_with("/hyperlink"))
                })
                .map(|r| (r.range(), String::new()))
                .collect();
            let mut refs = patch(&rels, remove)?;
            if !edits.new.is_empty() {
                refs = append_xml(&refs, &edits.new)?;
            }
            if page != xml {
                changes.insert(path.clone(), page.into_bytes());
            }
            if refs != rels {
                changes.insert(table, refs.into_bytes());
            }
        }
        Ok(())
    }
}

struct Splice<'a> {
    targets: &'a HashMap<u64, &'a str>,
    used: HashSet<&'a str>,
    serial: usize,
    nodes: Vec<(Range<usize>, String)>,
    old: HashSet<String>,
    new: String,
}
impl Splice<'_> {
    fn nodes(&mut self, tree: Node, shapes: &[Shape]) -> Result<()> {
        let mut nodes = drawing_nodes(tree);
        for item in shapes {
            let node = nodes.next().context("超链接对象与原稿不匹配")?;
            if item.is_group()
                && let Some(group) = &item.design.group
                && group.objects.iter().any(Shape::links_changed)
            {
                self.nodes(node, &group.objects)?;
            }
            if item.link != State::Changed {
                continue;
            }
            let meta = drawing::nv(node)
                .and_then(|n| child(n, "cNvPr"))
                .context("缺少链接对象属性")?;
            let value = self.xml(item.design.jump.as_ref())?;
            if let Some(existing) = child(meta, "hlinkClick") {
                if let Some(id) = rid(existing) {
                    self.old.insert(id.to_owned());
                }
                self.nodes.push((existing.range(), value));
            } else if !value.is_empty() {
                self.nodes.push((
                    meta.range(),
                    wrap(meta, &format!("{value}{}", contents(meta))),
                ));
            }
        }
        ensure!(nodes.next().is_none(), "超链接对象数量发生变化");
        Ok(())
    }
    fn xml(&mut self, link: Option<&Jump>) -> Result<String> {
        let Some(link) = link else {
            return Ok(String::new());
        };
        let mut id = String::new();
        let mut action = String::new();
        if matches!(link, Jump::Slide(_) | Jump::Web(_)) {
            loop {
                id = format!("rIdQBLink{}", self.serial);
                self.serial += 1;
                if !self.used.contains(id.as_str()) {
                    break;
                }
            }
            match link {
                Jump::Slide(identity) => {
                    let Some(path) = self.targets.get(identity) else {
                        return Ok(String::new());
                    };
                    self.new.push_str(&format!(
                        r#"<Relationship Id="{id}" Type="{REL}/slide" Target="/{}"/>"#,
                        esc(path)
                    ));
                    action = r#" action="ppaction://hlinksldjump""#.into();
                }
                Jump::Web(url) => {
                    ensure!(safe_web(url), "网页链接地址无效");
                    self.new.push_str(&format!(r#"<Relationship Id="{id}" Type="{REL}/hyperlink" Target="{}" TargetMode="External"/>"#,esc(url)));
                }
                _ => unreachable!(),
            }
        } else {
            let verb = match link {
                Jump::First => "firstslide",
                Jump::Last => "lastslide",
                Jump::Next => "nextslide",
                Jump::Previous => "previousslide",
                Jump::Back => "lastslideviewed",
                Jump::End => "endshow",
                _ => anyhow::bail!("不支持该页内动作"),
            };
            action = format!(r#" action="ppaction://hlinkshowjump?jump={verb}""#);
        }
        Ok(format!(
            r#"<a:hlinkClick xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL}" r:id="{id}"{action}/>"#
        ))
    }
}
