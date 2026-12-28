//! Apply a native section change only after reparsing the complete package.
//! Geometry edits never regenerate headers, footers or unrelated section XML.
use super::*;
mod story;
pub use story::PageBand;

#[derive(Clone, PartialEq, Debug)]
pub struct PageSetup {
    /// Points. Margins are top, right, bottom, left, in that order.
    pub size: [f32; 2],
    pub margins: [f32; 4],
    pub distances: [f32; 2],
    /// A missing entry means the original story is protected, not empty.
    pub bands: [Option<PageBand>; 2],
    pub section: usize,
    pub sections: usize,
}

fn section_at<'a>(body: Node<'a, 'a>, index: usize) -> Option<Node<'a, 'a>> {
    body.children()
        .filter(|&n| word_paragraph(n))
        .filter_map(|n| child(child(n, "pPr")?, "sectPr"))
        .chain(child(body, "sectPr"))
        .nth(index)
}

impl Word {
    pub fn page_setup(&self, paragraph: usize) -> Result<PageSetup> {
        ensure!(
            paragraph < self.lines.len(),
            "当前段落已变化，请重新选择页面"
        );
        let section = self.lines[..paragraph]
            .iter()
            .filter(|p| p.section_end.is_some())
            .count();
        let sections = 1 + self
            .lines
            .iter()
            .filter(|p| p.section_end.is_some())
            .count();
        let active = self.lines[paragraph..]
            .iter()
            .find_map(|p| p.section_end.as_deref())
            .unwrap_or(&self.final_section);
        let xml = self.pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("缺少文档正文")?;
        let node = section_at(body, section);
        let bands = if sections == 1 && !active.first && !active.even {
            std::array::from_fn(|i| story::read(&self.pkg, node, active, i).ok())
        } else {
            [None, None]
        };
        Ok(PageSetup {
            size: active.page_size.unwrap_or([595., 842.]),
            margins: active.margins.unwrap_or([61.; 4]),
            distances: if node.is_none() {
                [36.; 2]
            } else {
                active.distance
            },
            bands,
            section,
            sections,
        })
    }

    pub fn apply_page_setup(&mut self, paragraph: usize, next: &PageSetup) -> Result<bool> {
        let old = self.page_setup(paragraph)?;
        if old == *next {
            return Ok(false);
        }
        ensure!(
            old.section == next.section && old.sections == next.sections,
            "文档分节已变化，请重新打开页面设置"
        );
        next.validate()?;
        let pkg = self.current_package()?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let body = child(doc.root_element(), "body").context("缺少文档正文")?;
        let node = section_at(body, next.section);
        if let Some(s) = node {
            ensure!(child(s, "sectPrChange").is_none(), "请先处理此节的页面修订");
        }
        let mut changes = Changes::new();
        let mut updates = Vec::new();
        if next.bands != old.bands {
            story::write(&pkg, node, &old, next, &mut changes, &mut updates)?;
        }
        let size_changed = old.size != next.size;
        if size_changed {
            let [w, h] = next.size;
            updates.push((
                "pgSz",
                geometry(
                    node,
                    "pgSz",
                    &[
                        ("w", twips(w)),
                        ("h", twips(h)),
                        (
                            "orient",
                            if w > h { "landscape" } else { "portrait" }.into(),
                        ),
                    ],
                )?,
            ));
        }
        if old.margins != next.margins
            || old.distances != next.distances
            || (node.is_none() && !updates.is_empty())
        {
            let prior = node.and_then(|s| child(s, "pgMar"));
            let mut attrs = Vec::new();
            for ((name, previous), current) in
                ["top", "right", "bottom", "left", "header", "footer"]
                    .into_iter()
                    .zip(old.margins.into_iter().chain(old.distances))
                    .zip(next.margins.into_iter().chain(next.distances))
            {
                // Negative top/bottom values carry special Word semantics.
                // Never rewrite untouched fields from normalized layout numbers.
                if previous != current || prior.and_then(|p| attr(p, name)).is_none() {
                    attrs.push((name, twips(current)));
                }
            }
            if prior.and_then(|p| attr(p, "gutter")).is_none() {
                attrs.push(("gutter", "0".into()));
            }
            updates.push(("pgMar", geometry(node, "pgMar", &attrs)?));
        }
        if !updates.is_empty() {
            let updated = replace_section(&xml, body, node, &updates)?;
            changes.insert(PART.to_owned(), updated.into_bytes());
        }
        let rebuilt = self.checked_body(&pkg, changes)?;
        let reread = rebuilt.page_setup(paragraph)?;
        ensure!(reread.matches(next), "页面设置未能完整保存，已保留原文档");
        // A following section can inherit the previous size or margins.
        // Never silently change such a section through this single-section UI.
        for (i, (before, after)) in self.sections().zip(rebuilt.sections()).enumerate() {
            if i != old.section {
                ensure!(
                    before.page_size == after.page_size
                        && before.margins == after.margins
                        && before.distance == after.distance,
                    "后续分节继承了本节的设置，已保留原版式"
                );
            }
        }
        *self = rebuilt;
        Ok(true)
    }
    fn sections(&self) -> impl Iterator<Item = &Section> {
        self.lines
            .iter()
            .filter_map(|p| p.section_end.as_deref())
            .chain([self.final_section.as_ref()])
    }
}

impl PageSetup {
    pub fn validate(&self) -> Result<()> {
        let [w, h] = self.size;
        let [top, right, bottom, left] = self.margins;
        ensure!(
            self.size.iter().all(|v| (144.0..=2880.).contains(v)),
            "纸张长宽应在 51 至 1016 毫米之间"
        );
        ensure!(
            self.margins.iter().all(|v| v.is_finite() && *v >= 0.)
                && left + right <= w - 72.
                && top + bottom <= h - 72.,
            "页边距过大，正文至少需要 25.4 毫米的宽度和高度"
        );
        ensure!(
            self.distances.iter().all(|v| (0.0..=h * 0.25).contains(v)),
            "页眉、页脚距边界不能超过纸张高度的四分之一"
        );
        for band in self.bands.iter().flatten() {
            ensure!(
                band.text.chars().count() <= 512 && !band.text.chars().any(char::is_control),
                "页眉页脚仅支持 512 字以内的单行文字"
            );
        }
        Ok(())
    }
    fn matches(&self, other: &Self) -> bool {
        let values = |s: &Self| s.size.into_iter().chain(s.margins).chain(s.distances);
        self.section == other.section
            && self.sections == other.sections
            && self.bands == other.bands
            && values(self)
                .zip(values(other))
                .all(|(a, b)| (a - b).abs() < 0.03)
    }
}

fn twips(points: f32) -> String {
    ((points * 20.).round() as u32).to_string()
}

fn geometry(section: Option<Node>, name: &str, fields: &[(&str, String)]) -> Result<String> {
    let existing = section.and_then(|s| child(s, name));
    let mut start = existing.map_or_else(
        || format!(r#"<w:{name} xmlns:w="{W}""#),
        |n| opening(n).to_owned(),
    );
    let mut edits = Vec::new();
    for (field, value) in fields {
        if let Some(n) = existing
            && let Some(a) = n
                .attributes()
                .find(|a| a.name() == *field && a.namespace() == Some(W))
        {
            let at = a.range_value();
            edits.push((
                at.start - n.range().start..at.end - n.range().start,
                value.clone(),
            ));
        } else {
            start.push_str(&format!(r#" w:{field}="{value}""#));
        }
    }
    if name == "pgSz"
        && let Some(n) = existing
        && let Some(a) = n
            .attributes()
            .find(|a| a.name() == "code" && a.namespace() == Some(W))
    {
        let at = a.range();
        edits.push((
            at.start - n.range().start..at.end - n.range().start,
            String::new(),
        ));
    }
    let mut out = patch(&start, edits)?;
    if let Some(n) = existing.filter(|n| !contents(*n).is_empty()) {
        out.push_str(&format!(">{}</{}>", contents(n), qname(n)));
    } else {
        out.push_str("/>");
    }
    Ok(out)
}

fn replace_section(
    xml: &str,
    body: Node,
    section: Option<Node>,
    updates: &[(&str, String)],
) -> Result<String> {
    let Some(s) = section else {
        let inner = updates.iter().map(|(_, s)| s.as_str()).collect::<String>();
        let at = body.range().start + raw(body).rfind("</").context("无法安全插入页面设置")?;
        return patch(
            xml,
            vec![(
                at..at,
                format!(r#"<w:sectPr xmlns:w="{W}">{inner}</w:sectPr>"#),
            )],
        );
    };
    if raw(s).ends_with("/>") {
        let inner = updates.iter().map(|(_, s)| s.as_str()).collect::<String>();
        return patch(xml, vec![(s.range(), wrap(s, &inner))]);
    }
    let order = |name: &str| match name {
        "headerReference" => 0,
        "footerReference" => 1,
        "footnotePr" | "endnotePr" | "type" => 2,
        "pgSz" => 3,
        "pgMar" => 4,
        _ => 5,
    };
    let mut edits = Vec::new();
    for (name, value) in updates {
        let range = if let Some(n) = child(s, name) {
            n.range()
        } else {
            let at = s
                .children()
                .find(|n| n.is_element() && order(n.tag_name().name()) > order(name))
                .map_or_else(
                    || s.range().start + raw(s).rfind("</").unwrap_or(raw(s).len()),
                    |n| n.range().start,
                );
            at..at
        };
        edits.push((range, value.clone()));
    }
    patch(xml, edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, Kind};
    fn read(data: Vec<u8>) -> Word {
        let Body::Word(d) = Body::read(Kind::Word, data).unwrap() else {
            unreachable!()
        };
        d
    }
    #[test]
    fn word_page_setup_native_fields_support_creation_revision_and_print_layout() {
        let mut d = read(Kind::Word.template().to_vec());
        d.paste_paragraphs(0, 0..0, "保留现有修改\n第二段").unwrap();
        let mut setup = d.page_setup(0).unwrap();
        setup.size = [842., 595.];
        setup.margins = [48., 52., 60., 45.];
        setup.bands[0].as_mut().unwrap().text = "报告 <1> & 材料".into();
        setup.bands[1] = Some(PageBand {
            text: "第 {页码} 页 / 共 {总页数} 页".into(),
            align: Align::Right,
        });
        assert!(d.apply_page_setup(0, &setup).unwrap());
        let mut d = read(d.bytes().unwrap());
        assert_eq!(d.lines[1].text, "第二段");
        assert_eq!(d.page_setup(0).unwrap(), setup);
        assert_eq!(d.page_size, Some(setup.size));
        assert_eq!(d.margins, Some(setup.margins));
        let page = d.final_section.layout(setup.size, setup.margins);
        let captions = page
            .items(1)
            .iter()
            .filter_map(|i| match &i.content {
                PageContent::Text(t, _) => Some(PageLayout::text(t, 1, 3)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(captions, ["报告 <1> & 材料", "第 2 页 / 共 3 页"]);
        let parts = d.pkg.part_names().count();
        let xml = d.pkg.xml(PART).unwrap();
        let rels = d.pkg.xml(&rel_path(PART)).unwrap();
        setup.bands[0].as_mut().unwrap().text.clear();
        setup.bands[1].as_mut().unwrap().text = "内部 · {页码}".into();
        d.apply_page_setup(1, &setup).unwrap();
        assert_eq!(d.pkg.part_names().count(), parts);
        assert_eq!(d.pkg.xml(PART).unwrap(), xml);
        assert_eq!(d.pkg.xml(&rel_path(PART)).unwrap(), rels);
        let mut d = read(d.bytes().unwrap());
        assert_eq!(d.page_setup(1).unwrap(), setup);
        let before = d.bytes().unwrap();
        setup.margins = [400.; 4];
        assert!(d.apply_page_setup(0, &setup).is_err());
        assert_eq!(d.bytes().unwrap(), before);
    }

    #[test]
    fn word_page_setup_preserves_complex_header_and_unrelated_xml() {
        let mut d = read(Kind::Word.template().to_vec());
        let mut setup = d.page_setup(0).unwrap();
        setup.bands[0].as_mut().unwrap().text = "公司".into();
        d.apply_page_setup(0, &setup).unwrap();
        let key = d
            .pkg
            .part_names()
            .find(|p| p.starts_with("word/headerQb"))
            .unwrap()
            .to_owned();
        let complex = d
            .pkg
            .xml(&key)
            .unwrap()
            .replace("</w:p>", "<w:r><w:drawing/></w:r></w:p>");
        let mut d = read(
            d.pkg
                .save(Changes::from([(key.clone(), complex.clone().into_bytes())]))
                .unwrap(),
        );
        let mut updated = d.page_setup(0).unwrap();
        assert!(updated.bands[0].is_none());
        updated.size = [612., 792.];
        updated.bands[1].as_mut().unwrap().text = "{页码}".into();
        assert!(d.apply_page_setup(0, &updated).unwrap());
        assert_eq!(d.pkg.xml(&key).unwrap(), complex);
        assert!(d.apply_page_setup(0, &setup).is_err());
        assert_eq!(d.pkg.xml(&key).unwrap(), complex);
    }
}
