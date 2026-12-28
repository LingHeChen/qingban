//! A footer is a native slide placeholder. Never infer ownership from its
//! position, name or visible value. A small extension records only the options
//! Office cannot express per slide (follow the first page after reordering,
//! and propagate these slots to newly inserted pages).
use super::*;

const MARK: &str = "{4331AE13-328A-4BB4-94FC-42E2B738FD6F}";
const NS: &str = "urn:qingban:slide-footer:1";
const SLOTS: [&str; 3] = ["dt", "ftr", "sldNum"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlideFooter {
    pub number: bool,
    pub footer: Option<String>,
    pub date: Option<String>,
    pub automatic_date: bool,
    pub omit_first: bool,
}
#[derive(Default)]
pub struct FooterReport {
    pub changed_pages: usize,
    pub protected: usize,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Stamp {
    managed: bool,
    pub(super) omit_first: bool,
    pub(super) all: bool,
}
impl Stamp {
    fn xml(self) -> String {
        if !self.managed {
            return String::new();
        }
        format!(
            r#"<p:ext uri="{MARK}"><qb:footer xmlns:qb="{NS}" omitFirst="{}" all="{}"/></p:ext>"#,
            self.omit_first as u8, self.all as u8
        )
    }
}
fn marker<'a>(list: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    list.children()
        .find(|c| tag(*c, "ext") && attr(*c, "uri") == Some(MARK))
}
fn app_props<'a>(n: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    child(drawing::nv(n)?, "nvPr")
}

impl Shape {
    pub(super) fn read_footer(&mut self, n: Node) {
        let Some(role) = self
            .design
            .placeholder
            .as_deref()
            .filter(|role| SLOTS.contains(role))
        else {
            return;
        };
        let Some(nv) = app_props(n) else { return };
        if !self.can_edit_metadata()
            || !tag(n, "sp")
            || self.image.is_some()
            || n.descendants()
                .any(|c| matches!(c.tag_name().name(), "hlinkClick" | "hlinkMouseOver" | "br"))
        {
            return;
        }
        let mut runs = n.descendants().filter(|c| tag(*c, "r") || tag(*c, "fld"));
        let run = runs.next();
        if runs.next().is_some()
            || n.descendants().filter(|c| tag(*c, "p")).nth(1).is_some()
            || n.descendants().filter(|c| tag(*c, "t")).nth(1).is_some()
            || self.text.contains(['\r', '\n'])
        {
            return;
        }
        let field = run
            .filter(|r| tag(*r, "fld"))
            .map(|r| attr(r, "type").unwrap_or(""));
        match (role, field) {
            ("dt", Some("datetime1")) | ("sldNum", Some("slidenum")) => self.editable = false,
            ("dt" | "ftr", None) => {}
            ("sldNum", None) if self.text.trim().is_empty() => {}
            _ => return,
        }
        let mark = child(nv, "extLst")
            .and_then(marker)
            .and_then(|e| child(e, "footer"))
            .filter(|c| c.tag_name().namespace() == Some(NS));
        self.footer = Some(Stamp {
            managed: mark.is_some(),
            omit_first: mark.and_then(|m| attr(m, "omitFirst")) == Some("1"),
            all: mark.and_then(|m| attr(m, "all")) == Some("1"),
        });
        if mark.is_some() && field == Some("datetime1") {
            self.set_footer_value(&SlideFooter::today(), field);
        }
    }
    pub(super) fn footer_field(&self) -> Option<&str> {
        self.footer?;
        self.design
            .text
            .as_ref()?
            .paragraphs
            .first()?
            .runs
            .first()?
            .field
            .as_deref()
    }
    // An explicit edit in the text box is now a page-specific, handwritten
    // override. A later bulk application must not silently replace it.
    pub(super) fn protect_edited_footer(&mut self) {
        if self.footer.is_some() && self.footer_field().is_none() {
            self.footer = Some(Stamp::default());
        }
    }
    fn set_footer_value(&mut self, value: &str, field: Option<&str>) -> bool {
        if self.text == value && self.footer_field() == field {
            return false;
        }
        self.text = value.to_owned();
        self.editable = field.is_none();
        let mut rich = self.rebuilt_text();
        rich.paragraphs[0].runs[0].field = field.map(str::to_owned);
        Arc::make_mut(&mut self.design).text = Some(rich);
        true
    }
    pub(super) fn footer_marker_edit(&self, n: Node) -> Result<(Range<usize>, String)> {
        let nv = app_props(n).context("页脚占位符缺少属性")?;
        let ext = self.footer.context("页脚占位符无效")?.xml();
        if let Some(list) = child(nv, "extLst") {
            if let Some(m) = marker(list) {
                if ext.is_empty() && list.children().filter(Node::is_element).count() == 1 {
                    return Ok((list.range(), String::new()));
                }
                return Ok((m.range(), ext));
            }
            return Ok((
                list.range(),
                wrap(list, &format!("{}{ext}", contents(list))),
            ));
        }
        Ok((
            nv.range(),
            wrap(nv, &format!("{}<p:extLst>{ext}</p:extLst>", contents(nv))),
        ))
    }
    pub(super) fn footer_nv(&self) -> String {
        let Some(stamp) = self.footer else {
            return "<p:nvPr/>".into();
        };
        let (role, index) = match self.design.placeholder.as_deref() {
            Some("dt") => ("dt", 10),
            Some("ftr") => ("ftr", 11),
            Some("sldNum") => ("sldNum", 12),
            _ => return "<p:nvPr/>".into(),
        };
        let ext = if stamp.managed {
            format!("<p:extLst>{}</p:extLst>", stamp.xml())
        } else {
            String::new()
        };
        format!(r#"<p:nvPr><p:ph type="{role}" sz="quarter" idx="{index}"/>{ext}</p:nvPr>"#)
    }
    pub(super) fn footer_run(&self, props: &str, text: &str) -> String {
        let inner = format!("{props}<a:t>{}</a:t>", esc(text));
        let (id, kind) = match self.footer_field() {
            Some("slidenum") => ("7FACA8B2-9119-4D8B-9CC9-C2FA0B0E7318", "slidenum"),
            Some("datetime1") => ("52784102-6D52-4320-94D1-603F3EAB17A6", "datetime1"),
            _ => return format!("<a:r>{inner}</a:r>"),
        };
        format!(r#"<a:fld id="{{{id}}}" type="{kind}">{inner}</a:fld>"#)
    }
    pub(super) fn replace_footer_run(&self, body: Node) -> Result<String> {
        let Some(p) = child(body, "p") else {
            return Ok(write::text_xml(self));
        };
        let old = p.children().find(|r| tag(*r, "r") || tag(*r, "fld"));
        let props = old.and_then(|r| child(r, "rPr")).map_or("", raw);
        let run = self.footer_run(props, &self.text);
        let (range, xml) = if let Some(r) = old {
            (r.range(), run)
        } else if raw(p).ends_with("/>") {
            (p.range(), wrap(p, &run))
        } else {
            let at = child(p, "endParaRPr").map_or_else(
                || p.range().start + raw(p).rfind("</").unwrap_or_default(),
                |e| e.range().start,
            );
            (at..at, run)
        };
        let base = body.range().start;
        patch(raw(body), vec![(range.start - base..range.end - base, xml)])
    }
    fn footer_box(role: &str, w: f32, h: f32, bg: u32) -> Shape {
        let (name, left, width, alignment) = match role {
            "dt" => ("日期", 0.035, 0.21, Align::Left),
            "ftr" => ("页脚", 0.25, 0.50, Align::Center),
            _ => ("幻灯片编号", 0.755, 0.21, Align::Right),
        };
        let mut item = Self::textbox(w * left, h * 0.929, w * width, h * 0.055, "");
        let d = Arc::make_mut(&mut item.design);
        d.placeholder = Some(role.to_owned());
        d.preset = "rect".into();
        d.name = name.into();
        let luminance = ((bg >> 16) & 255) * 299 + ((bg >> 8) & 255) * 587 + (bg & 255) * 114;
        item.style = Style {
            align: alignment,
            size: (h * 0.021).clamp(5., 16.),
            color: if luminance < 126000 {
                0xe1e8ef
            } else {
                0x566574
            },
            ..Style::default()
        };
        item
    }
}

impl Slide {
    pub fn footer_settings(&self) -> SlideFooter {
        let mut settings = SlideFooter::default();
        for item in &self.shapes {
            let Some(stamp) = item.footer else { continue };
            if item.design.hidden && !stamp.omit_first {
                continue;
            }
            settings.omit_first |= stamp.omit_first;
            match item.design.placeholder.as_deref() {
                Some("sldNum") => settings.number = item.footer_field() == Some("slidenum"),
                Some("dt") if !item.text.is_empty() => {
                    settings.date = Some(item.text.clone());
                    settings.automatic_date = item.footer_field() == Some("datetime1");
                }
                Some("ftr") if !item.text.is_empty() => settings.footer = Some(item.text.clone()),
                _ => {}
            }
        }
        settings
    }
    pub(super) fn inherit_footer(&mut self, from: &Slide, number: usize) {
        for item in &from.shapes {
            if !item.footer.is_some_and(|stamp| stamp.all && stamp.managed) {
                continue;
            }
            let mut copy = item.clone();
            copy.origin = None;
            copy.replica = None;
            let design = Arc::make_mut(&mut copy.design);
            design.id = 0;
            design.hidden = false;
            if copy.footer_field() == Some("slidenum") {
                copy.set_footer_value(&number.to_string(), Some("slidenum"));
            }
            self.shapes.push(copy);
        }
    }
}
impl Deck {
    pub fn apply_footer(
        &mut self,
        page: usize,
        all: bool,
        desired: &SlideFooter,
    ) -> Result<FooterReport> {
        ensure!(page < self.slides.len(), "幻灯片不存在");
        for value in desired.footer.iter().chain(&desired.date) {
            ensure!(
                !value.trim().is_empty()
                    && value.chars().count() <= 256
                    && !value.chars().any(char::is_control),
                "日期和页脚需填写 1 至 256 个字符，不支持换行"
            );
        }
        let today = SlideFooter::today();
        let date = desired.date.as_deref().map(|date| {
            if desired.automatic_date {
                today.as_str()
            } else {
                date
            }
        });
        let mut report = FooterReport::default();
        let pages = if all {
            0..self.slides.len()
        } else {
            page..page + 1
        };
        for i in pages {
            let slide = &mut self.slides[i];
            let number = (self.first_number + i).to_string();
            let mut changed = false;
            for (role, value, field) in [
                (
                    "sldNum",
                    desired.number.then_some(number.as_str()),
                    Some("slidenum"),
                ),
                ("ftr", desired.footer.as_deref(), None),
                ("dt", date, desired.automatic_date.then_some("datetime1")),
            ] {
                let mut found = slide
                    .shapes
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.design.placeholder.as_deref() == Some(role));
                let existing = found.next();
                let ambiguous = found.next().is_some();
                if ambiguous
                    || existing.is_some_and(|(_, s)| s.footer.is_none())
                    || (role == "sldNum"
                        && existing.is_none()
                        && slide
                            .shapes
                            .iter()
                            .chain(&slide.scene.underlay)
                            .any(revise::has_number))
                {
                    report.protected += 1;
                    continue;
                }
                let index = if let Some((j, item)) = existing {
                    // Applying one slide's settings across a deck must not
                    // overwrite another slide's hand-written native footer.
                    if i != page
                        && item.footer.is_some_and(|s| !s.managed)
                        && item.footer_field().is_none()
                        && !item.text.trim().is_empty()
                    {
                        report.protected += 1;
                        continue;
                    }
                    j
                } else if value.is_some() {
                    slide.shapes.push(Shape::footer_box(
                        role,
                        self.width,
                        self.height,
                        slide.background,
                    ));
                    changed = true;
                    slide.shapes.len() - 1
                } else {
                    continue;
                };
                let item = &mut slide.shapes[index];
                if value.is_none() && item.text.trim().is_empty() {
                    continue;
                }
                let omit_first = desired.omit_first && value.is_some();
                let hidden = value.is_none() || omit_first && i == 0;
                let stamp = Stamp {
                    managed: true,
                    omit_first,
                    all: all && value.is_some(),
                };
                if item.footer != Some(stamp) {
                    item.footer = Some(stamp);
                    changed = true;
                }
                if item.design.hidden != hidden {
                    Arc::make_mut(&mut item.design).hidden = hidden;
                    changed = true;
                }
                if let Some(value) = value {
                    changed |= item.set_footer_value(value, field);
                }
            }
            report.changed_pages += usize::from(changed);
        }
        Ok(report)
    }
}
impl SlideFooter {
    pub fn today() -> String {
        if let Some((year, month, day)) = local_day() {
            return format!("{year:04}-{month:02}-{day:02}");
        }
        // UTC fallback, including headless engine builds on other platforms.
        let days = std::time::SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs()
            / 86400;
        let mut days = days + 719468;
        let era = days / 146097;
        days %= 146097;
        let y = (days - days / 1460 + days / 36524 - days / 146096) / 365;
        let doy = days - (365 * y + y / 4 - y / 100);
        let m = (5 * doy + 2) / 153;
        let day = doy - (153 * m + 2) / 5 + 1;
        let month = if m < 10 { m + 3 } else { m - 9 };
        let year = y + era * 400 + u64::from(month <= 2);
        format!("{year:04}-{month:02}-{day:02}")
    }
}
#[cfg(target_os = "macos")]
fn local_day() -> Option<(i32, i32, i32)> {
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r fills caller-owned storage on success.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        if libc::localtime_r(&now, tm.as_mut_ptr()).is_null() {
            return None;
        }
        tm.assume_init()
    };
    Some((tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday))
}
#[cfg(windows)]
fn local_day() -> Option<(i32, i32, i32)> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(time: *mut SYSTEMTIME);
    }
    let mut tm = SYSTEMTIME::default();
    // SAFETY: GetLocalTime writes exactly one SYSTEMTIME synchronously.
    unsafe { GetLocalTime(&mut tm) };
    Some((tm.wYear.into(), tm.wMonth.into(), tm.wDay.into()))
}
#[cfg(not(any(target_os = "macos", windows)))]
fn local_day() -> Option<(i32, i32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_manual_override_and_update_native_number_cache_after_reorder() -> Result<()> {
        let mut deck = Deck::read(Package::new(
            include_bytes!("../../assets/blank.pptx").to_vec(),
        )?)?;
        deck.slides = vec![Slide::blank(), Slide::blank()];
        let mut settings = SlideFooter {
            number: true,
            footer: Some("统一页脚".into()),
            ..Default::default()
        };
        deck.apply_footer(0, true, &settings)?;
        let mut deck = Deck::read(Package::new(deck.bytes()?)?)?;
        let footer = deck.slides[0]
            .shapes
            .iter_mut()
            .find(|s| s.design.placeholder.as_deref() == Some("ftr"))
            .unwrap();
        footer.replace_text_span(0, 2, "本页专属")?;
        deck.slides.swap(0, 1);
        deck.refresh_numbers(0..2);
        let mut deck = Deck::read(Package::new(deck.bytes()?)?)?;
        let path = &deck.slides[1].original.as_ref().unwrap().path;
        let xml = deck.pkg.xml(path)?;
        let doc = Document::parse(&xml)?;
        let field = desc(doc.root_element(), "fld").unwrap();
        assert_eq!(attr(field, "type"), Some("slidenum"));
        assert_eq!(child(field, "t").unwrap().text(), Some("2"));
        settings.footer = Some("修订页脚".into());
        let report = deck.apply_footer(0, true, &settings)?;
        assert_eq!((report.changed_pages, report.protected), (1, 1));
        let saved = Deck::read(Package::new(deck.bytes()?)?)?;
        assert_eq!(
            saved.slides[0].footer_settings().footer.as_deref(),
            Some("修订页脚")
        );
        assert_eq!(
            saved.slides[1].footer_settings().footer.as_deref(),
            Some("本页专属页脚")
        );
        Ok(())
    }
}
