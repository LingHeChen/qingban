//! Keep inherited typefaces on the master. Explicit substitutions are written
//! to the affected text runs, so a locked or unrelated shape never changes.
use super::*;

pub struct FontUsage {
    /// An empty name denotes text set in the default (unspecified) font.
    pub family: String,
    pub objects: usize,
    pub slides: usize,
}

fn same(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}

// Use the same script split as the slide renderer. Avoid reporting an
// unused theme font as missing simply because it is in the other slot.
fn scripts(text: &str, run: &Run) -> [bool; 2] {
    let mut used = [false; 2];
    if run.field.is_none()
        && !run.symbol
        && let Some(text) = text.get(run.range.clone())
    {
        for ch in text.chars().filter(|c| !c.is_whitespace()) {
            used[usize::from(ch as u32 >= 0x2e80)] = true;
            if used == [true, true] {
                break;
            }
        }
    }
    used
}

fn each_body(shape: &Shape, top: bool, visit: &mut impl FnMut(&Shape)) {
    if !shape.can_edit_metadata() || shape.footer.is_some() {
        return;
    }
    if shape.is_group() {
        if let Some(group) = &shape.design.group {
            for item in &group.objects {
                each_body(item, false, visit);
            }
        }
    } else if top && let Some(Graphic::Table(table)) = shape.graphic() {
        // These display bodies are locked on the canvas. Their owner is the
        // editable table frame, which is validated above.
        for cell in table.cells.iter().flatten() {
            visit(&cell.body);
        }
    } else if shape.editable {
        visit(shape);
    }
}

fn families(body: &Shape, mut visit: impl FnMut(&str)) {
    if body.text.trim().is_empty() {
        return;
    }
    if let Some(name) = body.style.font {
        visit(name);
    } else if let Some(text) = body.rich_text() {
        for run in text.paragraphs.iter().flat_map(|p| &p.runs) {
            let [latin, asian] = scripts(&body.text, run);
            if latin {
                visit(run.latin.trim());
            }
            if asian && (!latin || !same(&run.latin, &run.east_asian)) {
                visit(run.east_asian.trim());
            }
        }
    } else if body.design.text.is_none() {
        visit("");
    }
}

fn matches(body: &Shape, from: &str) -> bool {
    let mut found = false;
    families(body, |value| found |= same(value, from));
    found
}

fn change_body(body: &mut Shape, from: &str, to: &'static str) {
    body.font_edit = true;
    if body.style.font.is_some() || body.design.text.is_none() {
        body.style.font = Some(to);
        body.sync_text();
        return;
    }
    if let Some(text) = &mut Arc::make_mut(&mut body.design).text {
        for run in text.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
            let used = scripts(&body.text, run);
            for (slot, active) in [&mut run.latin, &mut run.east_asian].into_iter().zip(used) {
                if active && same(slot, from) {
                    to.clone_into(slot);
                }
            }
        }
    }
}

fn change(shape: &mut Shape, top: bool, from: &str, to: &'static str) -> Result<()> {
    if !shape.can_edit_metadata() || shape.footer.is_some() {
        return Ok(());
    }
    if shape.is_group() {
        if let Some(group) = &mut Arc::make_mut(&mut shape.design).group {
            for item in &mut group.objects {
                change(item, false, from, to)?;
            }
        }
    } else if top && let Some(Graphic::Table(table)) = shape.graphic() {
        let mut table = table.clone();
        for cell in table.cells.iter_mut().flatten() {
            if matches(&cell.body, from) {
                change_body(&mut cell.body, from, to);
            }
        }
        shape.set_graphic(Graphic::Table(table))?;
    } else if shape.editable && matches(shape, from) {
        change_body(shape, from, to);
    }
    Ok(())
}

impl Deck {
    pub fn font_usage(&self) -> Vec<FontUsage> {
        let mut entries = HashMap::new();
        let mut ordinal = 0usize;
        for (i, page) in self.slides.iter().enumerate() {
            for shape in &page.shapes {
                each_body(shape, true, &mut |body| {
                    ordinal += 1;
                    families(body, |family| {
                        let (item, last_page, last_box) = entries
                            .entry(family.to_ascii_lowercase())
                            .or_insert_with(|| {
                                (
                                    FontUsage {
                                        family: family.into(),
                                        objects: 0,
                                        slides: 0,
                                    },
                                    usize::MAX,
                                    0,
                                )
                            });
                        if *last_page != i {
                            item.slides += 1;
                            *last_page = i;
                        }
                        if *last_box != ordinal {
                            item.objects += 1;
                            *last_box = ordinal;
                        }
                    });
                });
            }
        }
        let mut result = entries
            .into_values()
            .map(|(font, _, _)| font)
            .collect::<Vec<_>>();
        result.sort_unstable_by(|a, b| {
            b.objects
                .cmp(&a.objects)
                .then_with(|| a.family.cmp(&b.family))
        });
        result
    }

    /// Stage changed frames only. A malformed table must not leave a partial
    /// replacement on earlier slides or detach the user's previous snapshot.
    pub fn replace_font(&mut self, from: &str, to: &'static str) -> Result<FontUsage> {
        ensure!(
            !to.trim().is_empty()
                && !to.starts_with('+')
                && to.len() <= 256
                && !to.chars().any(char::is_control),
            "请选择可用的目标字体"
        );
        let mut report = FontUsage {
            family: to.into(),
            objects: 0,
            slides: 0,
        };
        if same(from, to) {
            return Ok(report);
        }
        let mut changes = vec![];
        for (i, page) in self.slides.iter().enumerate() {
            let prev = changes.len();
            for (j, shape) in page.shapes.iter().enumerate() {
                let mut count = 0;
                each_body(shape, true, &mut |body| {
                    count += usize::from(matches(body, from))
                });
                if count == 0 {
                    continue;
                }
                let mut candidate = shape.clone();
                change(&mut candidate, true, from, to)?;
                changes.push((i, j, candidate));
                report.objects += count;
            }
            report.slides += usize::from(changes.len() != prev);
        }
        for (i, j, replacement) in changes {
            self.slides[i].shapes[j] = replacement;
        }
        Ok(report)
    }
}

impl Shape {
    pub(super) fn font_edits<'a>(
        &self,
        old: Option<&Run>,
        new: Option<&'a Run>,
    ) -> [Option<&'a str>; 2] {
        if !self.font_edit {
            return [None; 2];
        }
        if let Some(face) = self.style.font {
            return [Some(face); 2];
        }
        let Some(next) = new else { return [None; 2] };
        if next.symbol || next.field.is_some() {
            return [None; 2];
        }
        [
            (!next.latin.is_empty() && old.is_none_or(|run| next.latin != run.latin))
                .then_some(next.latin.as_str()),
            (!next.east_asian.is_empty()
                && old.is_none_or(|run| next.east_asian != run.east_asian))
            .then_some(next.east_asian.as_str()),
        ]
    }

    pub(super) fn font_xml(&self) -> String {
        let Some(face) = self.style.font else {
            return String::new();
        };
        let name = esc(if self.font_edit {
            face
        } else {
            text_layout::office_font(face)
        });
        format!(r#"<a:latin typeface="{name}"/><a:ea typeface="{name}"/>"#)
    }
}

pub(super) fn add_slot(xml: &mut String, name: &str, value: &mut Option<&str>) {
    if let Some(face) = value.take() {
        xml.push_str(&format!(r#"<a:{name} typeface="{}"/>"#, esc(face)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selective_script_replacement_keeps_links_fields_and_the_other_face() -> Result<()> {
        let base = Deck::read(Package::new(
            include_bytes!("../../assets/blank.pptx").to_vec(),
        )?)?;
        let path = &base.slides[0].original.as_ref().unwrap().path;
        let xml = base.pkg.xml(path)?;
        let doc = Document::parse(&xml)?;
        let shape = desc(doc.root_element(), "sp").unwrap();
        let body = child(shape, "txBody").unwrap();
        let seed = r#"<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr b="1"><a:latin typeface="Missing Sans" pitchFamily="34"/><a:ea typeface="宋体"/><a:hlinkClick action="ppaction://hlinkshowjump?jump=nextslide"/></a:rPr><a:t>跨期X</a:t></a:r><a:r><a:rPr i="1"><a:latin typeface="Other"/></a:rPr><a:t> plan</a:t></a:r><a:fld id="{12345678-1234-1234-1234-123456789012}" type="datetime1"><a:rPr><a:latin typeface="Missing Sans"/></a:rPr><a:t>2026</a:t></a:fld></a:p></p:txBody>"#;
        let revised = patch(&xml, vec![(body.range(), seed.to_owned())])?;
        let pkg = Package::new(
            base.pkg
                .save(Changes::from([(path.clone(), revised.into_bytes())]))?,
        )?;
        let mut deck = Deck::read(pkg)?;
        assert!(deck.font_usage().iter().any(|f| f.family == "Missing Sans"));
        assert_eq!(deck.replace_font("missing sans", "Arial")?.objects, 1);
        let first = &deck.slides[0].shapes[0].rich_text().unwrap().paragraphs[0].runs[0];
        assert_eq!((&*first.latin, &*first.east_asian), ("Arial", "宋体"));
        let out = Package::new(deck.bytes()?)?;
        assert!(
            out.xml(path)?
                .contains(&seed.replacen("Missing Sans", "Arial", 1))
        );
        let item = &mut deck.slides[0].shapes[0];
        item.text.insert_str(0, "新增段落\n");
        item.sync_text();
        let combined = Deck::read(Package::new(deck.bytes()?)?)?;
        let old_line = &combined.slides[0].shapes[0].rich_text().unwrap().paragraphs[1];
        assert_eq!(old_line.runs[0].latin, "Arial");
        assert_eq!(old_line.runs[1].latin, "Other");
        assert_eq!(old_line.runs[2].field.as_deref(), Some("datetime1"));
        let mut again = Deck::read(out)?;
        // The subtitle in the template inherits the same East Asian face.
        let count = again
            .font_usage()
            .into_iter()
            .find(|f| f.family == "宋体")
            .unwrap()
            .objects;
        assert_eq!(again.replace_font("宋体", "Songti SC")?.objects, count);
        let reopened = Deck::read(Package::new(again.bytes()?)?)?;
        assert!(!reopened.font_usage().iter().any(|f| f.family == "宋体"));
        let text = reopened.slides[0].shapes[0].rich_text().unwrap();
        let runs = &text.paragraphs[0].runs;
        assert_eq!(
            (&*runs[0].latin, &*runs[0].east_asian),
            ("Arial", "Songti SC")
        );
        assert!(runs[0].style.bold && runs[1].style.italic);
        assert_eq!(runs[2].field.as_deref(), Some("datetime1"));
        Ok(())
    }
}
