//! Opening a saved report should return to that report. Only adjust the
//! first workbook window. Avoid reading the rows of an untouched sheet to
//! find a selection flag in the header of a very large worksheet.
use super::*;
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::io::{self, BufRead, BufReader};

pub(in crate::office::sheet) struct Focus {
    previous: usize,
    current: usize,
}
impl Focus {
    pub(in crate::office::sheet) fn save(
        root: Node,
        list: Node,
        book: &Book,
        edits: &mut Vec<(Range<usize>, String)>,
    ) -> Result<Self> {
        let current = book.active;
        ensure!(
            book.sheets.get(current).is_some_and(|s| !s.hidden),
            "活动工作表不可见"
        );
        let views = child(root, "bookViews");
        let first = views.and_then(|n| child(n, "workbookView"));
        let previous = first
            .and_then(|n| attr(n, "activeTab")?.parse().ok())
            .unwrap_or_default();
        if previous != current {
            let p = qname(root).strip_suffix("workbook").unwrap_or_default();
            let tag = format!(r#"<{p}workbookView activeTab="{current}"/>"#);
            let edit = if let Some(v) = first {
                let mut attrs = vec![("activeTab", current.to_string())];
                if attr(v, "firstSheet")
                    .and_then(|s| s.parse::<usize>().ok())
                    .is_some_and(|j| j > current)
                {
                    attrs.push(("firstSheet", current.to_string()));
                }
                (
                    v.range(),
                    format!(
                        "{}>{}</{}>",
                        replace_attrs(v, &attrs),
                        contents(v),
                        qname(v)
                    ),
                )
            } else if let Some(v) = views {
                (v.range(), wrap(v, &format!("{tag}{}", contents(v))))
            } else {
                let at = list.range().start;
                (at..at, format!("<{p}bookViews>{tag}</{p}bookViews>"))
            };
            edits.push(edit);
        }
        Ok(Self { previous, current })
    }
    pub(in crate::office::sheet) fn selected(&self, index: usize) -> Option<bool> {
        (self.previous != self.current && (index == self.previous || index == self.current))
            .then_some(index == self.current)
    }
}

// If a sheet already carries an explicit selection flag, keep it consistent
// with activeTab. Without an explicit flag, activeTab alone suffices.
pub(in crate::office::sheet) fn unchanged<'a>(
    pkg: &'a Package,
    path: &'a str,
    selected: bool,
    streams: &mut Streams<'a>,
) -> Result<()> {
    let mut zip = pkg.archive();
    let mut src = BufReader::new(zip.by_name(path)?.take(32 << 20));
    let bom = if src.fill_buf()?.starts_with(b"\xef\xbb\xbf") {
        src.consume(3);
        3
    } else {
        0
    };
    let mut input = Reader::from_reader(src);
    let mut buf = Vec::new();
    loop {
        let start = input.buffer_position() + bom;
        buf.clear();
        let Ok(event) = input.read_event_into(&mut buf) else {
            break;
        };
        let t = match &event {
            Event::Eof => break,
            Event::Start(t) | Event::Empty(t) => t,
            _ => continue,
        };
        match t.local_name().as_ref() {
            "sheetData" | "cols" | "sheetFormatPr" => break,
            "sheetView" => {}
            _ => continue,
        }
        if t.try_get_attribute("workbookViewId")?
            .is_some_and(|v| v.value.as_ref() != "0")
        {
            continue;
        }
        let Some(flag) = t.try_get_attribute("tabSelected")? else {
            break;
        };
        if matches!(flag.value.as_ref(), "1" | "true" | "on") == selected {
            break;
        }
        // Re-emit the one tag, and copy every other byte verbatim.
        let mut tag = BytesStart::new(t.name().as_ref().to_owned());
        for a in t.attributes() {
            let a = a?;
            if a.key.as_ref() != "tabSelected" {
                tag.push_attribute(a);
            }
        }
        tag.push_attribute(("tabSelected", if selected { "1" } else { "0" }));
        let mut writer = quick_xml::Writer::new(Vec::new());
        writer.write_event(if matches!(event, Event::Start(_)) {
            Event::Start(tag)
        } else {
            Event::Empty(tag)
        })?;
        let tag = writer.into_inner();
        let end = input.buffer_position() + bom;
        streams.insert(
            path.to_owned(),
            Box::new(move |w| {
                let mut zip = pkg.archive();
                let mut raw = zip.by_name(path)?;
                ensure!(
                    io::copy(&mut raw.by_ref().take(start), w)? == start,
                    "工作表视图头不完整"
                );
                ensure!(
                    io::copy(&mut raw.by_ref().take(end - start), &mut io::sink())? == end - start,
                    "工作表视图不完整"
                );
                w.write_all(&tag)?;
                io::copy(&mut raw, w)?;
                Ok(())
            }),
        );
        break;
    }
    Ok(())
}
