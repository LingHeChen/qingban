//! A show references slide identities, never transient strip indices. The writer
//! resolves those identities to the actual r:ids assigned to new or copied pages.
use super::*;
use std::collections::{BTreeSet, HashSet};
const NS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const LIMIT: usize = 10_000;

#[derive(Clone)]
pub struct CustomShow {
    pub id: u32,
    pub name: String,
    pub protected: bool,
    members: Arc<[u64]>,
}
#[derive(Clone, Default)]
pub(super) struct Shows {
    items: Vec<CustomShow>,
    original: HashSet<u32>,
    read_only: bool,
}
fn show_id(n: Node) -> Option<u32> {
    n.attribute("id")?.parse().ok()
}
impl Shows {
    pub(super) fn read(root: Node, slides: &[Slide]) -> Self {
        let mut out = Self::default();
        let mut lists = root.children().filter(|&n| tag(n, "custShowLst"));
        let Some(list) = lists.next() else { return out };
        let ns = root.tag_name().namespace();
        out.read_only = lists.next().is_some()
            || list.tag_name().namespace() != ns
            || list.attributes().next().is_some();
        let live: HashMap<_, _> = slides
            .iter()
            .filter_map(|s| Some((s.original.as_ref()?.rel.as_str(), s.identity)))
            .collect();
        let mut total = 0;
        'shows: for n in list.children().filter(Node::is_element) {
            let (Some(id), Some(name), Some(pages)) =
                (show_id(n), n.attribute("name"), child(n, "sldLst"))
            else {
                out.read_only = true;
                continue;
            };
            if out.items.len() >= LIMIT {
                out.read_only = true;
                break;
            }
            if !tag(n, "custShow") || n.tag_name().namespace() != ns || !out.original.insert(id) {
                out.read_only = true;
                continue;
            }
            let mut protected = n.attributes().len() != 2
                || n.children().filter(Node::is_element).count() != 1
                || pages.attributes().next().is_some()
                || pages.tag_name().namespace() != ns;
            let mut members = vec![];
            for page in pages.children().filter(Node::is_element) {
                let Some(&key) = rid(page).and_then(|r| live.get(r)) else {
                    out.read_only = true;
                    continue 'shows;
                };
                if !tag(page, "sld") || page.tag_name().namespace() != ns {
                    out.read_only = true;
                    continue 'shows;
                }
                protected |=
                    page.attributes().len() != 1 || page.children().any(|c| c.is_element());
                if members.len() >= LIMIT || total >= 200_000 {
                    out.read_only = true;
                    return out;
                }
                total += 1;
                members.push(key);
            }
            if members.is_empty() {
                out.read_only = true;
                continue;
            }
            out.items.push(CustomShow {
                id,
                name: name.to_owned(),
                protected,
                members: members.into(),
            });
        }
        out
    }
}
impl Deck {
    pub fn custom_shows(&self) -> &[CustomShow] {
        &self.shows.items
    }
    pub fn custom_shows_editable(&self) -> bool {
        !self.shows.read_only
    }
    pub fn custom_pages(&self, id: u32) -> Option<Vec<usize>> {
        let show = self.shows.items.iter().find(|s| s.id == id)?;
        let positions: HashMap<_, _> = self
            .slides
            .iter()
            .enumerate()
            .map(|(i, s)| (s.identity, i))
            .collect();
        show.members
            .iter()
            .map(|k| positions.get(k).copied())
            .collect()
    }
    pub fn set_custom_show(&mut self, id: Option<u32>, name: &str, pages: &[usize]) -> Result<u32> {
        ensure!(
            self.custom_shows_editable(),
            "此文件的放映方案含特殊设置，已保留原内容"
        );
        let name = name.trim();
        ensure!(
            !name.is_empty()
                && name.encode_utf16().count() <= 255
                && !name.chars().any(char::is_control),
            "请输入 1 至 255 个字符的方案名称"
        );
        ensure!(
            (1..=LIMIT).contains(&pages.len()),
            "每个方案需包含 1 至 10000 页"
        );
        let folded = name.to_lowercase();
        ensure!(
            !self
                .shows
                .items
                .iter()
                .any(|s| Some(s.id) != id && s.name.to_lowercase() == folded),
            "已有同名放映方案"
        );
        let mut used = self.shows.original.clone();
        let mut total = pages.len();
        for show in &self.shows.items {
            used.insert(show.id);
            if Some(show.id) != id {
                total += show.members.len();
            }
        }
        ensure!(total <= 200_000, "自定义放映页数过多");
        let slot = if let Some(id) = id {
            let i = self
                .shows
                .items
                .iter()
                .position(|s| s.id == id)
                .context("放映方案已移除")?;
            ensure!(
                !self.shows.items[i].protected,
                "此放映方案包含扩展设置，暂不能修改"
            );
            Some(i)
        } else {
            ensure!(self.shows.items.len() < LIMIT, "放映方案数量过多");
            None
        };
        let id = id.unwrap_or_else(|| (0..=u32::MAX).find(|k| !used.contains(k)).unwrap());
        let members = pages
            .iter()
            .map(|&i| {
                self.slides
                    .get(i)
                    .map(|s| s.identity)
                    .context("幻灯片已移除")
            })
            .collect::<Result<Vec<_>>>()?;
        let show = CustomShow {
            id,
            name: name.to_owned(),
            members: members.into(),
            protected: false,
        };
        let items = &mut Arc::make_mut(&mut self.shows).items;
        if let Some(i) = slot {
            items[i] = show;
        } else {
            items.push(show);
        }
        Ok(id)
    }
    // External actions can refer to a show id. Preserve these rather than
    // orphaning a hyperlink or changing a file's default presentation mode.
    fn check_show_removal(&self, ids: &HashSet<u32>) -> Result<()> {
        if ids.is_disjoint(&self.shows.original) {
            return Ok(());
        }
        for part in self
            .pkg
            .part_names()
            .filter(|p| p.starts_with("ppt/") && p.ends_with(".xml"))
        {
            let xml = self.pkg.xml(part)?;
            if !xml.contains("custShow") && !xml.contains("action") {
                continue;
            }
            let doc = Document::parse(&xml)?;
            for n in doc.descendants().filter(Node::is_element) {
                if tag(n, "custShow")
                    && !n.parent().is_some_and(|p| tag(p, "custShowLst"))
                    && show_id(n).is_some_and(|id| ids.contains(&id))
                {
                    bail!("此方案用于文稿默认放映，暂不能移除")
                }
                if let Some(action) = n.attribute("action") {
                    let (verb, query) = action.split_once('?').unwrap_or((action, ""));
                    if verb.eq_ignore_ascii_case("ppaction://customshow") {
                        let key = query
                            .split('&')
                            .filter_map(|pair| pair.split_once('='))
                            .find(|(k, _)| k.eq_ignore_ascii_case("id"))
                            .and_then(|(_, v)| v.parse::<u32>().ok());
                        ensure!(
                            key.is_some_and(|k| !ids.contains(&k)),
                            "文稿中的跳转链接引用了放映方案，暂不能移除"
                        );
                    }
                }
            }
        }
        Ok(())
    }
    pub fn remove_custom_show(&mut self, id: u32) -> Result<()> {
        let item = self
            .shows
            .items
            .iter()
            .find(|s| s.id == id)
            .context("放映方案已移除")?;
        ensure!(
            !item.protected && self.custom_shows_editable(),
            "此放映方案含扩展设置，暂不能移除"
        );
        self.check_show_removal(&HashSet::from([id]))?;
        Arc::make_mut(&mut self.shows).items.retain(|s| s.id != id);
        Ok(())
    }
    /// Delete the selected slides and every occurrence in each editable show
    /// atomically. Returns the number of shows that became empty.
    pub fn remove_pages(&mut self, selected: &BTreeSet<usize>) -> Result<usize> {
        let first = *selected.first().context("请选择要删除的幻灯片")?;
        self.check_sections()?;
        ensure!(
            selected.len() < self.slides.len()
                && selected.last().is_some_and(|n| *n < self.slides.len()),
            "至少保留一页幻灯片"
        );
        ensure!(
            self.custom_shows_editable(),
            "文稿的放映方案包含特殊引用，暂不能删除页面"
        );
        let removing: HashSet<_> = selected.iter().map(|&i| self.slides[i].identity).collect();
        let mut empty = HashSet::new();
        if !self.shows.items.is_empty() {
            let mut changed = false;
            for show in &self.shows.items {
                let hits = show
                    .members
                    .iter()
                    .filter(|k| removing.contains(*k))
                    .count();
                if hits == 0 {
                    continue;
                }
                changed = true;
                ensure!(
                    !show.protected,
                    "此页用于受保护的放映方案「{}」，暂不能删除",
                    show.name
                );
                if hits == show.members.len() {
                    empty.insert(show.id);
                }
            }
            self.check_show_removal(&empty)?;
            if changed {
                let shows = &mut Arc::make_mut(&mut self.shows).items;
                shows.retain(|show| !empty.contains(&show.id));
                for show in shows {
                    if show.members.iter().any(|k| removing.contains(k)) {
                        show.members = show
                            .members
                            .iter()
                            .copied()
                            .filter(|k| !removing.contains(k))
                            .collect();
                    }
                }
            }
        }
        self.remove_section_pages(selected);
        let mut n = 0;
        self.slides.retain(|_| {
            let keep = !selected.contains(&n);
            n += 1;
            keep
        });
        self.refresh_numbers(first..self.slides.len());
        Ok(empty.len())
    }
    pub(super) fn custom_show_edits(
        &self,
        root: Node,
        order: &[String],
    ) -> Result<Vec<(Range<usize>, String)>> {
        let list = child(root, "custShowLst");
        if self.shows.read_only {
            let live: HashSet<_> = order.iter().map(String::as_str).collect();
            ensure!(
                child(root, "sldIdLst")
                    .is_none_or(|l| l.children().filter_map(rid).all(|id| live.contains(id))),
                "文稿含有无法安全更新的放映方案，请保留原有页面"
            );
            return Ok(vec![]);
        }
        if self.shows.items.is_empty() && self.shows.original.is_empty() {
            return Ok(vec![]);
        }
        let mut old: HashMap<_, _> = list
            .into_iter()
            .flat_map(|l| l.children())
            .filter_map(|n| Some((show_id(n)?, n)))
            .collect();
        let live: HashMap<_, _> = self
            .slides
            .iter()
            .zip(order)
            .map(|(s, r)| (s.identity, r.as_str()))
            .collect();
        ensure!(
            live.len() == self.slides.len(),
            "文稿含重复的页面标识，无法更新放映方案"
        );
        let ns = esc(root.tag_name().namespace().unwrap_or(NS));
        let rns = child(root, "sldIdLst")
            .and_then(|l| {
                l.children().find_map(|n| {
                    n.attributes()
                        .filter(|a| a.name() == "id")
                        .find_map(|a| a.namespace())
                })
            })
            .unwrap_or(REL);
        let mut add = String::new();
        let mut edits = vec![];
        let mut dropped = HashSet::new();
        for show in &self.shows.items {
            let pages: Vec<_> = show
                .members
                .iter()
                .filter_map(|k| live.get(k).copied())
                .collect();
            if pages.is_empty() {
                ensure!(!show.protected, "不能移除受保护的放映方案");
                dropped.insert(show.id);
                continue;
            }
            let slides = || {
                let mut text = format!(r#"<p:sldLst xmlns:p="{ns}" xmlns:r="{}">"#, esc(rns));
                for id in &pages {
                    text.push_str(&format!(r#"<p:sld r:id="{}"/>"#, esc(id)));
                }
                text.push_str("</p:sldLst>");
                text
            };
            if let Some(n) = old.remove(&show.id) {
                let body = child(n, "sldLst").context("放映方案内容无效")?;
                if body.children().filter_map(rid).ne(pages.iter().copied()) {
                    ensure!(!show.protected, "此放映方案的内容不能修改");
                    edits.push((body.range(), slides()));
                }
                if n.attribute("name") != Some(show.name.as_str()) {
                    ensure!(!show.protected, "此放映方案的名称不能修改");
                    let start = n.range().start;
                    edits.push((
                        start..start + opening(n).len(),
                        replace_attrs(n, &[("name", show.name.clone())]),
                    ));
                }
            } else {
                add.push_str(&format!(
                    r#"<p:custShow xmlns:p="{ns}" name="{}" id="{}">{}</p:custShow>"#,
                    esc(&show.name),
                    show.id,
                    slides()
                ));
            }
        }
        self.check_show_removal(&dropped)?;
        if let Some(node) = list {
            if self.shows.items.len() == dropped.len() {
                return Ok(vec![(node.range(), String::new())]);
            }
            for n in old.values() {
                edits.push((n.range(), String::new()));
            }
            if !add.is_empty() {
                if raw(node).ends_with("/>") {
                    edits.push((node.range(), wrap(node, &add)))
                } else {
                    let offset =
                        node.range().start + raw(node).rfind("</").context("放映方案列表无效")?;
                    edits.push((offset..offset, add));
                }
            }
        } else if !add.is_empty() {
            let offset = root
                .children()
                .rfind(|n| {
                    matches!(
                        n.tag_name().name(),
                        "sldIdLst" | "sldSz" | "notesSz" | "embeddedFontLst"
                    )
                })
                .context("没有幻灯片目录")?
                .range()
                .end;
            edits.push((
                offset..offset,
                format!(r#"<p:custShowLst xmlns:p="{ns}">{add}</p:custShowLst>"#),
            ));
        }
        Ok(edits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck() -> Result<Deck> {
        let mut d = Deck::read(Package::new(
            include_bytes!("../../assets/blank.pptx").to_vec(),
        )?)?;
        d.slides = vec![Slide::blank(), Slide::blank(), Slide::blank()];
        Ok(d)
    }
    fn reopen(d: &Deck) -> Result<Deck> {
        Deck::read(Package::new(d.bytes()?)?)
    }
    #[test]
    fn repeats_track_identity_across_insert_move_delete_and_rename() -> Result<()> {
        let mut d = deck()?;
        let a = d.set_custom_show(None, "访谈 & 实践", &[2, 0, 2])?;
        let b = d.set_custom_show(None, "内部", &[1])?;
        assert!(d.set_custom_show(None, "内部", &[0]).is_err());
        let mut d = reopen(&d)?;
        assert_eq!(d.custom_pages(a), Some(vec![2, 0, 2]));
        assert_eq!(d.custom_shows()[0].name, "访谈 & 实践");
        d.slides.swap(0, 2);
        d.slides.insert(0, d.slides[0].duplicate());
        assert_eq!(d.custom_pages(a), Some(vec![1, 3, 1]));
        d.set_custom_show(Some(a), "新<方案>", &[1, 3, 0, 1])?;
        let mut d = reopen(&d)?;
        assert_eq!(d.custom_pages(a), Some(vec![1, 3, 0, 1]));
        assert_eq!(d.custom_pages(b), Some(vec![2]));
        assert_eq!(d.custom_shows()[0].name, "新<方案>");
        assert_eq!(d.remove_pages(&BTreeSet::from([1, 2]))?, 1);
        let mut d = reopen(&d)?;
        assert_eq!(d.custom_pages(a), Some(vec![1, 0]));
        assert!(d.custom_pages(b).is_none());
        d.remove_custom_show(a)?;
        assert!(!reopen(&d)?.pkg.xml(PART)?.contains("custShow"));
        Ok(())
    }
    #[test]
    fn referenced_show_and_external_extensions_are_not_discarded() -> Result<()> {
        let mut d = deck()?;
        let id = d.set_custom_show(None, "演讲", &[2])?;
        let pkg = Package::new(d.bytes()?)?;
        let props = format!(
            r#"<p:presentationPr xmlns:p="{NS}"><p:showPr><p:custShow id="{id}"/></p:showPr></p:presentationPr>"#
        );
        let pkg = Package::new(pkg.save(Changes::from([(
            "ppt/presProps.xml".to_owned(),
            props.into_bytes(),
        )]))?)?;
        let mut d = Deck::read(pkg.clone())?;
        assert!(d.remove_custom_show(id).is_err());
        assert!(d.remove_pages(&BTreeSet::from([2])).is_err());
        assert_eq!(d.slides.len(), 3);
        assert_eq!(reopen(&d)?.pkg.xml(PART)?, pkg.xml(PART)?);
        let custom = pkg
            .xml(PART)?
            .replace("</p:custShow>", "<p:extLst/></p:custShow>");
        let mut d = Deck::read(Package::new(pkg.save(Changes::from([(
            PART.to_owned(),
            custom.clone().into_bytes(),
        )]))?)?)?;
        assert!(d.set_custom_show(Some(id), "试讲", &[1]).is_err());
        d.set_custom_show(None, "试讲", &[1])?;
        let out = reopen(&d)?.pkg.xml(PART)?;
        let doc = Document::parse(&custom)?;
        assert!(out.contains(raw(desc(doc.root_element(), "custShow").unwrap())));
        Ok(())
    }
}
