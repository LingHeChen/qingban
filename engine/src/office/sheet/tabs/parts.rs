//! Keep memory proportional to one XML token, even when editing a name in a
//! workbook with a million formula cells. Unaffected ZIP members are raw-copied.
use super::*;
use quick_xml::{
    Reader, Writer,
    events::{BytesStart, BytesText, Event},
};
use std::io::{BufReader, BufWriter};
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, Default)]
pub(super) struct Transform<'a> {
    pub refs: Option<References<'a>>,
    pub deselect: bool,
    pub duplicate: bool,
}

impl Transform<'_> {
    fn attributes(&self, t: &mut BytesStart<'_>) -> Result<()> {
        let node = t.local_name();
        let (key, value) = match node.as_ref() {
            "sheetView" if self.deselect => ("tabSelected", Some("0")),
            "worksheet" | "sheetPr" if self.duplicate => {
                // Office revision IDs and VBA names are per sheet, not per workbook.
                let mut rebuilt = BytesStart::new(t.name().as_ref().to_owned());
                for attr in t.attributes() {
                    let a = attr?;
                    if !matches!(a.key.as_ref(), "codeName" | "xr:uid") {
                        rebuilt.push_attribute(a);
                    }
                }
                *t = rebuilt;
                return Ok(());
            }
            "hyperlink" if self.refs.is_some() => ("location", None),
            "worksheetSource" if self.refs.is_some() => ("sheet", None),
            "Relationship" if self.refs.is_some() => ("Target", None),
            _ => return Ok(()),
        };
        let Some(attr) = t.try_get_attribute(key)? else {
            return Ok(());
        };
        let original = quick_xml::escape::unescape(&attr.value)?;
        let new = if let Some(v) = value {
            v.to_owned()
        } else if let Some(r) = self.refs {
            match key {
                "sheet" if r.matches(&original) => r.replace()?.to_owned(),
                "sheet" => return Ok(()),
                "Target" => {
                    let Some(rest) = original.strip_prefix('#') else {
                        return Ok(());
                    };
                    format!("#{}", r.formula(rest)?)
                }
                _ => r.formula(&original)?,
            }
        } else {
            return Ok(());
        };
        if new != original {
            let mut new_tag = BytesStart::new(t.name().as_ref().to_owned());
            for attr in t.attributes() {
                let a = attr?;
                if a.key.as_ref() == key {
                    new_tag.push_attribute((key, new.as_str()));
                } else {
                    new_tag.push_attribute(a);
                }
            }
            *t = new_tag;
        }
        Ok(())
    }

    pub fn write(
        &self,
        pkg: &Package,
        path: &str,
        w: &mut dyn Write,
        stop: &AtomicBool,
    ) -> Result<()> {
        let mut archive = pkg.archive();
        let part = archive.by_name(path)?;
        let mut reader = Reader::from_reader(BufReader::with_capacity(128 * 1024, part));
        let mut out = Writer::new(BufWriter::with_capacity(128 * 1024, w));
        let mut scratch = Vec::new();
        let mut formula = String::new();
        let mut capture = false;
        loop {
            ensure!(!stop.load(Relaxed), "已取消工作表更改");
            scratch.clear();
            let mut e = reader.read_event_into(&mut scratch)?;
            if capture {
                match &e {
                    Event::Text(s) => formula.push_str(&s.xml10_content()),
                    Event::CData(s) => formula.push_str(s),
                    Event::GeneralRef(r) => {
                        if let Some(ch) = r.resolve_char_ref()? {
                            formula.push(ch)
                        } else {
                            formula.push_str(
                                quick_xml::escape::resolve_predefined_entity(r)
                                    .context("无效的公式实体")?,
                            )
                        }
                    }
                    Event::End(_) => {
                        let text = self.refs.context("缺少公式目标")?.formula(&formula)?;
                        out.write_event(Event::Text(BytesText::new(&text)))?;
                        out.write_event(e)?;
                        capture = false;
                    }
                    _ => bail!("工作表中含有无法安全更新的复杂公式"),
                }
                ensure!(formula.len() < 2 * 1024 * 1024, "单个公式过长");
                continue;
            }
            match &mut e {
                Event::Start(t) => {
                    self.attributes(t)?;
                    if self.refs.is_some()
                        && matches!(
                            t.local_name().as_ref(),
                            "f" | "formula"
                                | "formula1"
                                | "formula2"
                                | "calculatedColumnFormula"
                                | "totalsRowFormula"
                        )
                    {
                        formula.clear();
                        capture = true;
                    }
                }
                Event::Empty(t) => self.attributes(t)?,
                Event::DocType(_) => bail!("不支持含 DTD 的电子表格"),
                Event::Eof => break,
                _ => {}
            }
            out.write_event(e)?;
        }
        out.into_inner().flush()?;
        Ok(())
    }
}

/// A cheap search prevents re-encoding large members with no cross-sheet
/// expressions. A numeric character reference may encode an exclamation.
pub(in crate::office::sheet) fn needs_scan(
    pkg: &Package,
    path: &str,
    stop: &AtomicBool,
) -> Result<bool> {
    let mut archive = pkg.archive();
    let mut stream = archive.by_name(path)?;
    let mut buf = vec![0; 128 * 1024];
    let mut tail = false;
    loop {
        ensure!(!stop.load(Relaxed), "已取消工作表更改");
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(false);
        }
        if memchr::memchr(b'!', &buf[..n]).is_some()
            || tail && buf[0] == b'#'
            || memchr::memmem::find(&buf[..n], b"&#").is_some()
        {
            return Ok(true);
        }
        tail = buf[n - 1] == b'&';
    }
}
