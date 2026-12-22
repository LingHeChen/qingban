use super::*;
use crate::office::sheet::{address, column};

enum Column<'a> {
    Text(&'a [String]),
    Values(&'a [Option<f64>], &'a str),
}
struct DataColumn<'a> {
    name: &'a str,
    data: Column<'a>,
}
pub(super) struct Grid<'a> {
    pub(super) sheet: bool,
    chart: &'a Chart,
    cols: Vec<DataColumn<'a>>,
    at: Vec<(usize, usize, Option<usize>)>,
    n: usize,
}
impl<'a> Grid<'a> {
    pub fn new(c: &'a Chart, sheet: bool) -> Self {
        let mut cols = vec![];
        let mut at = vec![];
        if c.series.iter().any(|s| !s.kind.xy()) {
            for group in c.levels.iter().rev() {
                cols.push(DataColumn {
                    name: "分组",
                    data: Column::Text(group),
                });
            }
            cols.push(DataColumn {
                name: "类别",
                data: Column::Text(&c.categories),
            });
        }
        for s in &c.series {
            let x = if s.kind.xy() {
                cols.push(DataColumn {
                    name: "X",
                    data: Column::Values(&s.x, "General"),
                });
                cols.len() - 1
            } else {
                0
            };
            let y = cols.len();
            cols.push(DataColumn {
                name: &s.name,
                data: Column::Values(&s.values, &s.format),
            });
            let z = (s.kind == ChartKind::Bubble).then(|| {
                cols.push(DataColumn {
                    name: "大小",
                    data: Column::Values(&s.sizes, "General"),
                });
                cols.len() - 1
            });
            at.push((x, y, z));
        }
        Self {
            sheet,
            chart: c,
            cols,
            at,
            n: c.points(),
        }
    }
    fn data(&self, i: usize, j: usize) -> Option<String> {
        match self.cols[j].data {
            Column::Text(labels) => Some(
                labels
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| (i + 1).to_string()),
            ),
            Column::Values(v, _) => v.get(i)?.map(|v| v.to_string()),
        }
    }
    pub fn name(&self, series: usize) -> String {
        let j = self.at[series].1;
        let col = column(j);
        if self.sheet {
            let name = esc(self.cols[j].name);
            return match &self.chart.series[series].references[0] {
                Some(link) => format!(
                    r#"<c:tx><c:strRef><c:f>{}</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{name}</c:v></c:pt></c:strCache></c:strRef></c:tx>"#,
                    esc(link)
                ),
                None => format!("<c:tx><c:v>{name}</c:v></c:tx>"),
            };
        }
        format!(
            r#"<c:tx><c:strRef><c:f>Sheet1!${col}$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{}</c:v></c:pt></c:strCache></c:strRef></c:tx>"#,
            esc(self.cols[j].name)
        )
    }
    fn cache(&self, key: &str, j: usize, series: usize, field: usize) -> String {
        let col = column(j);
        let (ty, format) = match self.cols[j].data {
            Column::Text(_) => ("str", ""),
            Column::Values(_, fmt) => ("num", if fmt.is_empty() { "General" } else { fmt }),
        };
        let link = if self.sheet {
            self.chart.series[series].references[field].clone()
        } else {
            Some(format!("Sheet1!${col}$2:${col}${}", self.n + 1))
        };
        let mut s = if let Some(f) = &link {
            format!("<c:{key}><c:{ty}Ref><c:f>{}</c:f><c:{ty}Cache>", esc(f))
        } else {
            format!("<c:{key}><c:{ty}Lit>")
        };
        if !format.is_empty() {
            s.push_str(&format!("<c:formatCode>{}</c:formatCode>", esc(format)));
        }
        s.push_str(&val("ptCount", self.n));
        for i in 0..self.n {
            if let Some(v) = self.data(i, j) {
                s.push_str(&format!(r#"<c:pt idx="{i}"><c:v>{}</c:v></c:pt>"#, esc(&v)));
            }
        }
        if link.is_some() {
            s.push_str(&format!("</c:{ty}Cache></c:{ty}Ref></c:{key}>"));
        } else {
            s.push_str(&format!("</c:{ty}Lit></c:{key}>"));
        }
        s
    }
    pub fn refs(&self, series: usize) -> String {
        let (a, v, z) = self.at[series];
        let xy = matches!(self.cols[a].data, Column::Values(..));
        let mut s = self.cache(if xy { "xVal" } else { "cat" }, a, series, 1);
        s.push_str(&self.cache(if xy { "yVal" } else { "val" }, v, series, 2));
        if let Some(j) = z {
            s.push_str(&self.cache("bubbleSize", j, series, 3));
        }
        s
    }
    pub fn bytes(&self) -> Result<Vec<u8>> {
        let pkg = Package::new(include_bytes!("../../../../assets/blank.xlsx").to_vec())?;
        let mut changes = Changes::new();
        let sheet = "xl/worksheets/sheet1.xml";
        let workbook = "xl/workbook.xml";
        let xml = pkg.xml(workbook)?;
        let doc = Document::parse(&xml)?;
        let name = desc(doc.root_element(), "sheet")
            .and_then(|s| s.attribute_node("name"))
            .context("缺少工作表名称")?;
        changes.insert(
            workbook.into(),
            patch(&xml, vec![(name.range_value(), "Sheet1".to_string())])?.into_bytes(),
        );
        let mut xml = format!(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:{}"/><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="16"/><cols><col min="1" max="{}" width="18" customWidth="1"/></cols><sheetData>"#,
            address((self.n, self.cols.len() - 1)),
            self.cols.len()
        );
        for r in 0..=self.n {
            xml.push_str(&format!(r#"<row r="{}">"#, r + 1));
            for (j, col) in self.cols.iter().enumerate() {
                let addr = address((r, j));
                let value = if r == 0 {
                    col.name.to_string()
                } else if let Some(t) = self.data(r - 1, j) {
                    t
                } else {
                    continue;
                };
                if r == 0 || matches!(col.data, Column::Text(_)) {
                    xml.push_str(&format!(
                        r#"<c r="{addr}" t="inlineStr"><is><t>{}</t></is></c>"#,
                        esc(&value)
                    ));
                } else {
                    xml.push_str(&format!(r#"<c r="{addr}"><v>{value}</v></c>"#));
                }
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        changes.insert(sheet.into(), xml.into_bytes());
        pkg.save(changes)
    }
}

/// Splice data-only and title-only edits into the producer's chart. Preserve
/// custom axes, formatting, drawing extensions, labels and trend lines.
pub(super) fn revise(
    xml: &str,
    old: &Chart,
    new: &Chart,
    grid: &Grid,
) -> Result<Option<(String, bool)>> {
    if old.series.len() != new.series.len() {
        return Ok(None);
    }
    let mut compare = old.clone();
    compare.title.clone_from(&new.title);
    compare.categories.clone_from(&new.categories);
    for (a, b) in compare.series.iter_mut().zip(&new.series) {
        a.name.clone_from(&b.name);
        a.values.clone_from(&b.values);
        a.x.clone_from(&b.x);
        a.sizes.clone_from(&b.sizes);
    }
    if &compare != new {
        return Ok(None);
    }
    let doc = Document::parse(xml)?;
    let root = doc.root_element();
    if root.lookup_namespace_uri(Some("c")) != Some(NS)
        || root.lookup_namespace_uri(Some("a")).is_none()
    {
        return Ok(None);
    }
    let chart = child(root, "chart").context("图表结构错误")?;
    let mut edits = Vec::new();
    if old.title != new.title {
        let t = child(chart, "title");
        let pos = chart.range().start + opening(chart).len() + 1;
        edits.push((t.map_or(pos..pos, |v| v.range()), title(&new.title)));
        if let Some(t) = child(chart, "autoTitleDeleted") {
            edits.push((
                t.range(),
                val("autoTitleDeleted", u8::from(new.title.is_empty())),
            ));
        }
    }
    let data = old.categories != new.categories || old.series != new.series;
    if data {
        if root.lookup_namespace_uri(Some("r")) != Some(REL) {
            return Ok(None);
        }
        let ext = child(root, "externalData");
        if !grid.sheet && ext.is_none() {
            return Ok(None);
        }
        let series = child(chart, "plotArea")
            .context("缺少绘图区")?
            .children()
            .filter(Node::is_element)
            .flat_map(|n| n.children().filter(|v| tag(*v, "ser")))
            .collect::<Vec<_>>();
        if series.len() != new.series.len() {
            return Ok(None);
        }
        for (i, s) in series.into_iter().enumerate() {
            let Some(tx) = child(s, "tx") else {
                return Ok(None);
            };
            let fields = s
                .children()
                .filter(|n| {
                    matches!(
                        n.tag_name().name(),
                        "cat" | "val" | "xVal" | "yVal" | "bubbleSize"
                    )
                })
                .collect::<Vec<_>>();
            let Some(first) = fields.first() else {
                return Ok(None);
            };
            edits.push((tx.range(), grid.name(i)));
            edits.push((first.range(), grid.refs(i)));
            for f in &fields[1..] {
                edits.push((f.range(), String::new()));
            }
        }
        if !grid.sheet
            && let Some(ext) = ext
        {
            edits.push((
                ext.range(),
                format!(
                    r#"<c:externalData r:id="{BOOK_ID}"><c:autoUpdate val="0"/></c:externalData>"#
                ),
            ));
        }
    }
    Ok(Some((patch(xml, edits)?, data && !grid.sheet)))
}
