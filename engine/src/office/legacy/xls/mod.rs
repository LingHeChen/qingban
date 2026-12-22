//! Import a BIFF8 workbook directly to a compressed spreadsheet. In
//! particular, don't allocate a rectangular table or expand repeated strings.
mod charts;
mod formula;
mod print;
mod records;
mod styles;
mod worksheet;

use super::*;
use crate::office::{
    REL, Streams, TYPES, add_rel, add_type,
    sheet::{Coord, address, column},
};
use records::{Records, Strings, string};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    io::{BufWriter, Cursor, Write},
};

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
fn number(b: &[u8], at: usize) -> Result<f64> {
    let v = f64::from_le_bytes(slice(b, at, 8)?.try_into()?);
    ensure!(v.is_finite(), "工作簿数值无效");
    Ok(v)
}

struct Tab {
    chart: bool,
    offset: usize,
    name: String,
    state: &'static str,
    index: usize,
}

#[derive(Default)]
struct Globals<'a> {
    tabs: Vec<Tab>,
    styles: styles::Styles<'a>,
    date1904: bool,
    active: usize,
    strings: Option<(&'a [u8], Records<'a>)>,
    links: Vec<Option<String>>,
    print_names: Vec<&'a [u8]>,
}
impl<'a> Globals<'a> {
    fn parse(bytes: &'a [u8], reader: &mut Reader<'_>) -> Result<Self> {
        let mut data = Records(bytes);
        data.start(5)?;
        let mut book = Self::default();
        let mut supbooks = Vec::new();
        let mut references = Vec::new();
        let mut names = Vec::new();
        let mut offsets = BTreeSet::new();
        loop {
            let (kind, b) = data.read()?;
            match kind {
                0xa => break,
                0x2f => bail!("暂不支持加密 XLS，请先解除密码保护"),
                0x85 => {
                    ensure!(names.len() < 1024, "工作表数量超过上限");
                    let name = string(b, 6, true)?;
                    let index = names.len();
                    let kind = byte(b, 5)?;
                    if !matches!(kind, 0 | 2) {
                        reader.warn("宏表或其他特殊工作表未导入");
                        names.push(None);
                        continue;
                    }
                    let offset = dword(b, 0)?;
                    ensure!(
                        offset < bytes.len() && offsets.insert(offset),
                        "工作表偏移无效或重复"
                    );
                    let state = match byte(b, 4)? & 3 {
                        1 => "hidden",
                        2 => "veryHidden",
                        _ => "visible",
                    };
                    names.push(Some(name.clone()));
                    book.tabs.push(Tab {
                        chart: kind == 2,
                        offset,
                        name,
                        state,
                        index,
                    });
                }
                0x18 if b.get(15).is_some_and(|n| matches!(*n, 6 | 7))
                    && book.print_names.len() < 2048 =>
                {
                    book.print_names.push(b)
                }
                0x1ae => supbooks.push(word(b, 2)? == 0x401),
                0x17 => {
                    for entry in slice(b, 2, 6 * word(b, 0)?)?.chunks_exact(6) {
                        ensure!(references.len() < 65536, "工作表引用过多");
                        references.push((word(entry, 0)?, word(entry, 2)?, word(entry, 4)?));
                    }
                }
                0x22 => book.date1904 = word(b, 0)? != 0,
                0x3d => book.active = word(b, 10)?,
                0xfc => {
                    ensure!(book.strings.is_none(), "工作簿中的共享文本表重复");
                    book.strings = Some((b, data));
                }
                0xd3 => reader.warn("宏未导入"),
                _ => book.styles.record(kind, b)?,
            }
            reader.progress.check()?;
        }
        ensure!(!book.tabs.is_empty(), "没有可导入的工作表");
        ensure!(
            offsets
                .first()
                .is_some_and(|&p| p >= bytes.len() - data.0.len()),
            "工作表偏移无效"
        );
        book.links = references
            .into_iter()
            .map(|(sup, first, last)| {
                if !supbooks.get(sup).copied().unwrap_or(false) {
                    return None;
                }
                let a = names.get(first)?.as_deref()?;
                let name = if first == last {
                    a.to_string()
                } else {
                    format!("{}:{}", a, names.get(last)?.as_deref()?)
                };
                Some(format!("'{}'!", name.replace('\'', "''")))
            })
            .collect();
        Ok(book)
    }
}

struct ContextData<'a> {
    progress: &'a LoadProgress,
    links: &'a [Option<String>],
    styles: usize,
    strings: usize,
    lost: Cell<usize>,
    no_value: Cell<usize>,
    objects: Cell<bool>,
    charts: charts::Pending,
    cells: Cell<usize>,
    formula_bytes: Cell<usize>,
    sheet_bytes: usize,
    processed: Cell<usize>,
}

fn shared_strings(
    out: &mut dyn Write,
    mut s: Strings<'_>,
    count: usize,
    progress: &LoadProgress,
) -> Result<()> {
    let mut out = BufWriter::new(out);
    write!(out, r#"<sst xmlns="{NS}" uniqueCount="{count}">"#)?;
    for i in 0..count {
        if i % 1024 == 0 {
            progress.report(5 + 15 * i / count.max(1))?;
        }
        let text = s.read(false)?;
        write!(
            out,
            r#"<si><t xml:space="preserve">{}</t></si>"#,
            esc(&text)
        )?;
    }
    out.write_all(b"</sst>")?;
    out.flush()?;
    Ok(())
}

pub(super) fn convert(reader: &mut Reader<'_>) -> Result<Vec<u8>> {
    // A dual-format file may contain both a BIFF5 Book and BIFF8 Workbook.
    let stream = if reader.ole.is_stream("Workbook") || !reader.ole.is_stream("Book") {
        "Workbook"
    } else {
        "Book"
    };
    let bytes = reader.stream(stream)?;
    let book = Globals::parse(&bytes, reader)?;
    let pkg = Package::new(Kind::Sheet.template().to_vec())?;
    let mut rels = pkg.xml("xl/_rels/workbook.xml.rels")?;
    let mut types = pkg.xml(TYPES)?;
    let mut changes = Changes::new();
    let active = book
        .tabs
        .iter()
        .position(|t| t.index == book.active && t.state == "visible")
        .or_else(|| book.tabs.iter().position(|t| t.state == "visible"))
        .unwrap_or(0);
    let mut xml = format!(
        r#"<workbook xmlns="{NS}" xmlns:r="{REL}"><workbookPr date1904="{}"/><bookViews><workbookView activeTab="{active}"/></bookViews><sheets>"#,
        u8::from(book.date1904)
    );
    let count = book
        .strings
        .map(|(b, _)| dword(b, 4))
        .transpose()?
        .unwrap_or(0);
    ensure!(count <= bytes.len() / 3, "共享文本表长度异常");
    let ctx = ContextData {
        progress: reader.progress,
        links: &book.links,
        styles: book.styles.len(),
        strings: count,
        lost: Cell::new(0),
        no_value: Cell::new(0),
        objects: Cell::new(false),
        charts: Default::default(),
        cells: Cell::new(0),
        formula_bytes: Cell::new(0),
        sheet_bytes: bytes.len() - book.tabs.iter().map(|t| t.offset).min().unwrap_or(0),
        processed: Cell::new(0),
    };
    let mut streams = Streams::new();
    if let Some((b, rest)) = book.strings {
        let path = "xl/sharedStrings.xml";
        add_rel(&mut rels, "shared", "sharedStrings", "sharedStrings.xml")?;
        add_type(
            &mut types,
            path,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml",
        )?;
        let s = Strings::new(&b[8..], rest);
        let progress = reader.progress;
        streams.insert(
            path.into(),
            Box::new(move |out| shared_strings(out, s, count, progress)),
        );
    }
    let mut ends: Vec<_> = book.tabs.iter().map(|t| t.offset).collect();
    ends.sort_unstable();
    ends.push(bytes.len());
    for (idx, tab) in book.tabs.iter().enumerate() {
        let num = idx + 1;
        let end = ends[ends.partition_point(|p| *p <= tab.offset)];
        let section = &bytes[tab.offset..end];
        // A chartsheet MUST contain a drawing. Establish that the chart
        // decoded before choosing the content type and relationship. On
        // failure keep the tab name and order in an empty worksheet.
        let chart = if tab.chart {
            let mut records = Records(section);
            records.start(0x20)?;
            match charts::read(records, &ctx, &tab.name, None) {
                Ok(graph) => Some(graph),
                Err(_) => {
                    reader.progress.check()?;
                    reader.warn("独立图表数据无法读取，已保留空白工作表");
                    None
                }
            }
        } else {
            None
        };
        let id = if idx == 0 && chart.is_none() {
            "rId1".into()
        } else {
            format!("tab{num}")
        };
        let path = if chart.is_some() {
            format!("xl/chartsheets/sheet{num}.xml")
        } else {
            format!("xl/worksheets/sheet{num}.xml")
        };
        if chart.is_some() {
            add_rel(&mut rels, &id, "chartsheet", &path[3..])?;
            add_type(
                &mut types,
                &path,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.chartsheet+xml",
            )?;
        } else if idx != 0 {
            add_rel(&mut rels, &id, "worksheet", &path[3..])?;
            add_type(
                &mut types,
                &path,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
            )?;
        }
        let state = if idx == active { "visible" } else { tab.state };
        xml.push_str(&format!(
            r#"<sheet name="{}" sheetId="{num}" state="{state}" r:id="{id}"/>"#,
            esc(&tab.name)
        ));
        if let Some(graph) = chart {
            ctx.charts.push(&path, graph)?;
            changes.insert(path,format!(r#"<chartsheet xmlns="{NS}" xmlns:r="{REL}"><sheetViews><sheetView workbookViewId="0"/></sheetViews><drawing r:id="legacyDrawing"/></chartsheet>"#).into_bytes());
            continue;
        }
        if tab.chart {
            changes.insert(
                path,
                format!(r#"<worksheet xmlns="{NS}"><sheetData/></worksheet>"#).into_bytes(),
            );
            continue;
        }
        let ctx = &ctx;
        let sheet_path = path.clone();
        streams.insert(
            path,
            Box::new(move |out| {
                worksheet::write_sheet(out, section, ctx, &tab.name, &sheet_path)
                    .with_context(|| format!("读取第 {num} 张工作表失败"))
            }),
        );
    }
    xml.push_str("</sheets>");
    let names: String = book
        .print_names
        .iter()
        .filter_map(|b| print::name(b, &book.tabs, &book.links))
        .collect();
    if !names.is_empty() {
        xml.push_str(&format!("<definedNames>{names}</definedNames>"));
    }
    xml.push_str("</workbook>");
    changes.insert("xl/workbook.xml".into(), xml.into_bytes());
    changes.insert("xl/_rels/workbook.xml.rels".into(), rels.into_bytes());
    changes.insert("xl/styles.xml".into(), book.styles.xml()?);
    changes.insert(TYPES.into(), types.into_bytes());
    let mut result = Cursor::new(Vec::new());
    pkg.write_to(&mut result, changes, streams)?;
    if ctx.lost.get() > 0 {
        reader.warn(format!("{} 个公式仅保留上次计算结果", ctx.lost.get()));
    }
    if ctx.no_value.get() > 0 {
        reader.warn(format!("{} 个公式无法还原且没有缓存值", ctx.no_value.get()));
    }
    if ctx.objects.get() {
        reader.warn("部分绘图、图表或嵌入对象未导入");
    }
    ctx.charts.attach(result.into_inner(), reader)
}
