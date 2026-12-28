use super::*;
use std::collections::HashSet;
use std::fmt::Write as _;

const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const URI: &str = "{521415D9-36F7-43E2-AB2F-B90AF26B5E84}";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";

fn native(n: Node, name: &str) -> bool {
    tag(n, name) && n.tag_name().namespace() == Some(P14)
}

fn is_guid(value: &str) -> bool {
    value.len() == 38
        && value.bytes().enumerate().all(|(i, c)| match i {
            0 => c == b'{',
            37 => c == b'}',
            9 | 14 | 19 | 24 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

impl Sections {
    pub(in super::super) fn read(root: Node, slides: &[Slide]) -> Self {
        // Some producers put proprietary section references alongside p14.
        // Leave such markup intact. Never let an unsupported group corrupt
        // unrelated text, animation or note changes.
        match Self::parse(root, slides) {
            Some(items) => Self {
                items,
                ..Self::default()
            },
            None => Self {
                locked: true,
                ..Self::default()
            },
        }
    }

    fn parse(root: Node, slides: &[Slide]) -> Option<Vec<Section>> {
        let mut lists = root.descendants().filter(|&n| tag(n, "sectionLst"));
        let Some(list) = lists.next() else {
            return (!root.descendants().any(|n| {
                tag(n, "ext")
                    && n.attribute("uri")
                        .is_some_and(|s| s.eq_ignore_ascii_case(URI))
            }))
            .then(Vec::new);
        };
        let extension = list.parent()?;
        let parent = extension.parent()?;
        if !native(list, "sectionLst")
            || lists.next().is_some()
            || !tag(extension, "ext")
            || !tag(parent, "extLst")
            || parent.parent() != Some(root)
            || !extension.attribute("uri")?.eq_ignore_ascii_case(URI)
            || extension.children().filter(Node::is_element).count() != 1
            || list.attributes().len() != 0
        {
            return None;
        }
        let mut items = Vec::new();
        let mut guids = HashSet::new();
        let mut seen = HashSet::new();
        let mut next = 0;
        for s in list.children().filter(Node::is_element) {
            let id = s.attribute("id")?;
            let title = s.attribute("name")?;
            let pages = child(s, "sldIdLst")?;
            if !native(s, "section")
                || !is_guid(id)
                || !guids.insert(id.to_ascii_uppercase())
                || !native(pages, "sldIdLst")
                || s.attributes().len() != 2
                || s.children().filter(Node::is_element).count() != 1
                || pages.attributes().len() != 0
                || items.len() >= 10_000
            {
                return None;
            }
            let start = next;
            for n in pages.children().filter(Node::is_element) {
                let key = n.attribute("id")?;
                if !native(n, "sldId")
                    || n.attributes().len() != 1
                    || n.children().any(|c| c.is_element())
                    || !seen.insert(key)
                    || key != slides.get(next)?.original.as_ref()?.id
                {
                    return None;
                }
                next += 1;
            }
            items.push(Section {
                id: id.into(),
                name: title.into(),
                pages: start..next,
            });
        }
        (items.is_empty() || next == slides.len()).then_some(items)
    }

    pub(in super::super) fn edit(
        &self,
        root: Node,
        numbers: &[String],
        reordered: bool,
    ) -> Result<Option<(Range<usize>, String)>> {
        if !self.edited && !reordered {
            return Ok(None);
        }
        ensure!(!self.locked, "无法安全更新此文稿的特殊分节信息，已保留原件");
        let extension = root.descendants().find(|&n| native(n, "sectionLst"));
        if self.items.is_empty() {
            return Ok(extension.map(|list| (list.parent().unwrap().range(), String::new())));
        }
        let mut xml = format!(r#"<p14:sectionLst xmlns:p14="{P14}">"#);
        let mut next = 0;
        for item in &self.items {
            ensure!(
                item.pages.start == next && item.pages.end <= numbers.len(),
                "节与实际页序不符"
            );
            write!(
                xml,
                r#"<p14:section name="{}" id="{}"><p14:sldIdLst>"#,
                esc(&item.name),
                item.id
            )?;
            for id in &numbers[item.pages.clone()] {
                write!(xml, r#"<p14:sldId id="{}"/>"#, esc(id))?;
            }
            xml.push_str("</p14:sldIdLst></p14:section>");
            next = item.pages.end;
        }
        ensure!(next == numbers.len(), "节目录未包含全部页面");
        xml.push_str("</p14:sectionLst>");
        if let Some(list) = extension {
            return Ok(Some((list.range(), xml)));
        }
        let ns = esc(root.tag_name().namespace().unwrap_or(P));
        let add = format!(r#"<p:ext xmlns:p="{ns}" uri="{URI}">{xml}</p:ext>"#);
        if let Some(parent) = child(root, "extLst") {
            if raw(parent).ends_with("/>") {
                return Ok(Some((parent.range(), wrap(parent, &add))));
            }
            let at =
                parent.range().start + raw(parent).rfind("</").context("无效的文稿扩展目录")?;
            Ok(Some((at..at, add)))
        } else {
            let at = root.range().start + raw(root).rfind("</").context("无效的文稿结构")?;
            Ok(Some((
                at..at,
                format!(r#"<p:extLst xmlns:p="{ns}">{add}</p:extLst>"#),
            )))
        }
    }
}

impl Deck {
    pub(super) fn check_section_references(&self, id: &str) -> Result<()> {
        // Section zoom and similar extensions can hold a GUID rather than
        // a slide relationship. Do not strand a zoom when deleting a heading.
        let presentation = self.pkg.xml(PART)?;
        let id = id.to_ascii_lowercase();
        if !presentation.to_ascii_lowercase().contains(&id) {
            return Ok(());
        }
        for part in self
            .pkg
            .part_names()
            .filter(|p| p.starts_with("ppt/") && p.ends_with(".xml"))
        {
            let text = self.pkg.xml(part)?;
            let references = text.to_ascii_lowercase().matches(&id).count();
            ensure!(
                references <= usize::from(part == PART),
                "此节仍被演示文稿引用，请先在原软件移除相关跳转"
            );
        }
        Ok(())
    }
}
