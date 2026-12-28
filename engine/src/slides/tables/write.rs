use super::*;
use crate::office::slides::{frame::emu, splice, write::fill_xml};
type Xml<'a> = Node<'a, 'a>;
const SIDES: [&str; 6] = ["lnL", "lnR", "lnT", "lnB", "lnTlToBr", "lnBlToTr"];

fn run_text(cell: &TableCell) -> String {
    let s = cell.body.style;
    let a = match s.align {
        Align::Left => "l",
        Align::Center => "ctr",
        Align::Right => "r",
    };
    let mut tx = String::from("<a:txBody><a:bodyPr/><a:lstStyle/>");
    let font = cell.body.font_xml();
    for line in cell.body.text.split('\n') {
        tx.push_str(&format!(r#"<a:p><a:pPr algn="{a}"/><a:r><a:rPr sz="{}" b="{}" i="{}" u="{}">{}{font}</a:rPr><a:t>{}</a:t></a:r></a:p>"#,
            (s.size*100.).round().clamp(100.,400000.) as i64,u8::from(s.bold),u8::from(s.italic),
            if s.underline{"sng"}else{"none"},fill_xml(Some(s.color)),esc(line)));
    }
    tx.push_str("</a:txBody>");
    tx
}

fn props(c: &TableCell, src: Option<Xml>, prev: Option<&TableCell>) -> String {
    let mut fields = vec![];
    if prev.is_none_or(|p| p.anchor != c.anchor) {
        fields.push((
            "anchor",
            match c.anchor {
                Anchor::Top => "t",
                Anchor::Center => "ctr",
                Anchor::Bottom => "b",
            }
            .into(),
        ));
    }
    if prev.is_none_or(|p| p.direction != c.direction) {
        fields.push((
            "vert",
            match c.direction {
                TextDirection::Horizontal => "horz",
                TextDirection::Down => "vert",
                TextDirection::Up => "vert270",
            }
            .into(),
        ));
    }
    for (i, k) in ["marL", "marT", "marR", "marB"].into_iter().enumerate() {
        if prev.is_none_or(|p| p.margins[i] != c.margins[i]) {
            fields.push((k, emu(c.margins[i]).to_string()));
        }
    }
    let fill = prev.is_none_or(|p| {
        p.body.fill != c.body.fill || p.body.design.paint.is_some() && c.body.design.paint.is_none()
    });
    if fields.is_empty() && !fill && prev.is_some_and(|p| p.edges == c.edges) {
        return src.map_or("", raw).into();
    }
    let start = src.map_or_else(
        || {
            let mut s = String::from("<a:tcPr");
            for (k, v) in &fields {
                s.push_str(&format!(r#" {k}="{v}""#));
            }
            s
        },
        |n| replace_attrs(n, &fields),
    );
    let mut inner = String::new();
    for (i, key) in SIDES.iter().enumerate() {
        if prev.is_some_and(|p| p.edges[i] == c.edges[i]) {
            if let Some(n) = src.and_then(|p| child(p, key)) {
                inner.push_str(raw(n));
            }
        } else if let Some(edge) = c.edges[i] {
            let dash = if edge.dashed { "dash" } else { "solid" };
            inner.push_str(&format!(
                r#"<a:{key} w="{}">{}<a:prstDash val="{dash}"/></a:{key}>"#,
                emu(edge.width),
                fill_xml(Some(edge.color))
            ));
        } else if i < 4 || prev.is_some() {
            inner.push_str(&format!("<a:{key}><a:noFill/></a:{key}>"));
        }
    }
    if let Some(cell3d) = src.and_then(|p| child(p, "cell3D")) {
        inner.push_str(raw(cell3d));
    }
    if fill {
        inner.push_str(&fill_xml(c.body.fill));
    } else if let Some(f) = src.and_then(drawing::fill_node) {
        inner.push_str(raw(f));
    }
    for n in src
        .into_iter()
        .flat_map(|p| p.children())
        .filter(Node::is_element)
    {
        let name = n.tag_name().name();
        if !SIDES.contains(&name)
            && name != "cell3D"
            && drawing::fill_node(n.parent().unwrap()) != Some(n)
        {
            inner.push_str(raw(n));
        }
    }
    format!("{start}>{inner}</{}>", src.map_or("a:tcPr", qname))
}

fn sizes(values: &[f32], length: f32) -> Vec<i64> {
    let total = values.iter().map(|v| f64::from(*v)).sum::<f64>();
    let end = emu(length).max(values.len() as i64);
    let (mut at, mut prev) = (0., 0_i64);
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            at += f64::from(*v);
            let next = ((at / total * end as f64).round() as i64)
                .clamp(prev + 1, end - (values.len() - 1 - i) as i64);
            let size = next - prev;
            prev = next;
            size
        })
        .collect()
}
fn size_node(src: Option<Xml>, tag: &str, key: &str, size: i64) -> String {
    src.map_or_else(
        || format!(r#"<a:{tag} {key}="{size}"/>"#),
        |n| {
            format!(
                "{}>{}</{}>",
                replace_attrs(n, &[(key, size.to_string())]),
                contents(n),
                qname(n)
            )
        },
    )
}

pub(in crate::office::slides) fn xml(
    table: &SlideTable,
    size: [f32; 2],
    source: Option<(Xml, &SlideTable)>,
) -> Result<String> {
    let map = table.map()?;
    let src = source.map(|s| s.0);
    let mut xml = String::from(
        r#"<a:graphicData xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" uri="http://schemas.openxmlformats.org/drawingml/2006/table">"#,
    );
    xml.push_str(src.map_or("<a:tbl", opening));
    xml.push('>');
    let flags = [
        ("firstRow", table.header),
        ("bandRow", table.banded),
        ("rtl", table.rtl),
    ];
    if let Some(pr) = src.and_then(|n| child(n, "tblPr")) {
        let old = source.unwrap().1;
        if (old.header, old.banded, old.rtl) == (table.header, table.banded, table.rtl) {
            xml.push_str(raw(pr));
        } else {
            let fields = flags.map(|(k, v)| (k, u8::from(v).to_string()));
            xml.push_str(&format!(
                "{}>{}</{}>",
                replace_attrs(pr, &fields),
                contents(pr),
                qname(pr)
            ));
        }
    } else {
        xml.push_str(&format!(r#"<a:tblPr firstRow="{}" bandRow="{}" rtl="{}"><a:tableStyleId>{{2D5ABB26-0587-4C30-8999-92F81FD0307C}}</a:tableStyleId></a:tblPr>"#,u8::from(table.header),u8::from(table.banded),u8::from(table.rtl)));
    }
    let original_cols = src
        .and_then(|s| child(s, "tblGrid"))
        .into_iter()
        .flat_map(|n| n.children().filter(|c| tag(*c, "gridCol")))
        .collect::<Vec<_>>();
    let original_rows = src
        .into_iter()
        .flat_map(|n| n.children().filter(|c| tag(*c, "tr")))
        .collect::<Vec<_>>();
    let cells = original_rows
        .iter()
        .map(|tr| tr.children().filter(|n| tag(*n, "tc")).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    xml.push_str("<a:tblGrid>");
    for (c, w) in sizes(&table.widths, size[0]).into_iter().enumerate() {
        let col = table.col_origins[c]
            .and_then(|i| original_cols.get(i))
            .copied();
        xml.push_str(&size_node(col, "gridCol", "w", w));
    }
    xml.push_str("</a:tblGrid>");
    for (r, h) in sizes(&table.heights, size[1]).into_iter().enumerate() {
        let tr = table.row_origins[r]
            .and_then(|i| original_rows.get(i))
            .copied();
        xml.push_str(&tr.map_or_else(
            || format!(r#"<a:tr h="{h}">"#),
            |n| format!("{}>", replace_attrs(n, &[("h", h.to_string())])),
        ));
        for (c, cell) in table.cells[r].iter().enumerate() {
            let tc = cell.origin.and_then(|(i, j)| cells.get(i)?.get(j)).copied();
            let old = cell
                .origin
                .and_then(|(i, j)| source?.1.cells.get(i)?.get(j));
            let s = map[r * table.cols() + c];
            let span = s.unwrap_or(TableSpan {
                row: r,
                col: c,
                rows: 1,
                cols: 1,
            });
            let cover = (span.row != r, span.col != c);
            let attrs = [
                ("rowSpan", if cover.0 { 1 } else { span.rows }),
                ("gridSpan", if cover.1 { 1 } else { span.cols }),
                ("hMerge", usize::from(cover.1)),
                ("vMerge", usize::from(cover.0)),
            ];
            let mut begin = tc.map_or_else(|| "<a:tc".into(), |n| opening(n).to_string());
            let mut fields = vec![];
            for (key, value) in attrs {
                if value > usize::from(key.ends_with("Span"))
                    || tc.is_some_and(|n| attr(n, key).is_some())
                {
                    if tc.is_some() {
                        fields.push((key, value.to_string()));
                    } else {
                        begin.push_str(&format!(r#" {key}="{value}""#));
                    }
                }
            }
            if let Some(n) = tc {
                begin = replace_attrs(n, &fields);
            }
            xml.push_str(&begin);
            xml.push('>');
            if let (Some(body), Some(prev)) = (tc.and_then(|n| child(n, "txBody")), old) {
                xml.push_str(&splice::edited_body(body, &prev.body, &cell.body)?);
            } else {
                xml.push_str(&run_text(cell));
            }
            xml.push_str(&props(cell, tc.and_then(|n| child(n, "tcPr")), old));
            if let Some(ext) = tc.and_then(|n| child(n, "extLst")) {
                xml.push_str(raw(ext));
            }
            xml.push_str(&format!("</{}>", tc.map_or("a:tc", qname)));
        }
        if let Some(ext) = tr.and_then(|n| child(n, "extLst")) {
            xml.push_str(raw(ext));
        }
        xml.push_str(&format!("</{}>", tr.map_or("a:tr", qname)));
    }
    xml.push_str(&format!(
        "</{}></a:graphicData>",
        src.map_or("a:tbl", qname)
    ));
    Ok(xml)
}
