use super::*;
mod presets;
use crate::office::slides::{
    drawing::{Canvas, fill_node},
    theme::{Theme, flag},
};
type Xml<'a> = Node<'a, 'a>;

fn line(n: Node, theme: &Theme) -> Option<Outline> {
    let pr = child(n, "ln").or_else(|| child(n, "lnRef")).unwrap_or(n);
    let base = if tag(pr, "lnRef") {
        theme.matrix(pr).unwrap_or(pr)
    } else {
        pr
    };
    if child(base, "noFill").is_some() || attr(pr, "idx") == Some("0") {
        return None;
    }
    let width = points(base, "w").unwrap_or(0.75).clamp(0., 1584.);
    if width == 0. {
        return None;
    }
    let color = theme
        .color(pr, None)
        .or_else(|| theme.solid(base))
        .or_else(|| {
            fill_node(base)
                .and_then(|f| theme.paint(f, None))
                .map(|p| p.sample(0.5))
        });
    Some(Outline {
        alpha: color.map_or(1., |s| s.alpha),
        dashed: child(base, "prstDash")
            .and_then(|d| attr(d, "val"))
            .is_some_and(|v| v != "solid"),
        ..rule(color.map_or(0, |s| s.color), width)
    })
}

#[derive(Default)]
struct Cascade {
    ink: Option<u32>,
    bold: Option<bool>,
    italic: Option<bool>,
    fill: Option<Paint>,
    edges: [Option<Outline>; 6],
}
impl Cascade {
    fn apply(&mut self, region: Node, theme: &Theme, inside: [bool; 4]) {
        if let Some(tx) = child(region, "tcTxStyle") {
            if let Some(c) = theme.color(tx, None) {
                self.ink = Some(c.color);
            }
            self.bold = flag(tx, "b").or(self.bold);
            self.italic = flag(tx, "i").or(self.italic);
        }
        let Some(style) = child(region, "tcStyle") else {
            return;
        };
        if let Some(f) = child(style, "fill")
            .and_then(fill_node)
            .or_else(|| child(style, "fillRef"))
        {
            self.fill = theme.paint(f, None);
        }
        if let Some(edges) = child(style, "tcBdr") {
            for (i, key) in ["left", "right", "top", "bottom", "tl2br", "tr2bl"]
                .iter()
                .enumerate()
            {
                let inner = if i < 2 { "insideV" } else { "insideH" };
                let middle = inside.get(i) == Some(&true) && tag(region, "wholeTbl");
                if let Some(n) = middle
                    .then(|| child(edges, inner))
                    .flatten()
                    .or_else(|| child(edges, key))
                {
                    self.edges[i] = line(n, theme);
                }
            }
        }
    }
}

fn inherit_text(n: Node, body: &mut Shape, d: &mut Design, style: &Cascade) {
    let Some(text) = d.text.as_mut() else {
        return;
    };
    let props = child(n, "txBody")
        .into_iter()
        .flat_map(|tx| tx.children())
        .filter(|p| tag(*p, "p"))
        .flat_map(|p| {
            p.children()
                .filter(|r| tag(*r, "r") || tag(*r, "fld") || tag(*r, "br"))
                .map(move |r| {
                    (
                        child(r, "rPr"),
                        child(p, "pPr").and_then(|v| child(v, "defRPr")),
                    )
                })
        });
    let mut pr = props.into_iter();
    for run in text.paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
        let (local, para) = pr.next().unwrap_or_default();
        let explicit = |k| local.into_iter().chain(para).any(|r| attr(r, k).is_some());
        if let Some(c) = style.ink
            && !local
                .into_iter()
                .chain(para)
                .any(|r| fill_node(r).is_some())
        {
            run.style.color = c;
        }
        if let Some(b) = style.bold
            && !explicit("b")
        {
            run.style.bold = b;
        }
        if let Some(i) = style.italic
            && !explicit("i")
        {
            run.style.italic = i;
        }
    }
    if let Some(first) = text.paragraphs.iter().flat_map(|p| &p.runs).next() {
        body.style = first.style;
    } else {
        body.style.bold = style.bold.unwrap_or(body.style.bold);
        body.style.color = style.ink.unwrap_or(body.style.color);
    }
    text.base = body.style;
}

pub(in crate::office::slides) fn read<'a>(
    canvas: &mut Canvas<'a, '_>,
    tbl: Xml<'a>,
) -> Result<Option<SlideTable>> {
    let trs = tbl
        .children()
        .filter(|v| tag(*v, "tr"))
        .take(MAX_AXIS + 1)
        .collect::<Vec<_>>();
    let mut widths = child(tbl, "tblGrid")
        .into_iter()
        .flat_map(|g| g.children())
        .filter(|n| tag(*n, "gridCol"))
        .take(MAX_AXIS + 1)
        .map(|c| points(c, "w").unwrap_or(72.).max(0.01))
        .collect::<Vec<_>>();
    let n = trs
        .iter()
        .map(|r| r.children().filter(|c| tag(*c, "tc")).count())
        .max()
        .unwrap_or_default();
    if dimensions(trs.len(), widths.len().max(n)).is_err() {
        return Ok(None);
    }
    if widths.len() < n {
        widths.resize(n, 72.);
    }
    let (rows, cols) = (trs.len(), widths.len());
    let heights = trs
        .iter()
        .map(|r| points(*r, "h").unwrap_or(28.).max(0.01))
        .collect();
    let pr = child(tbl, "tblPr");
    let enabled = |k| pr.and_then(|p| flag(p, k)).unwrap_or(false);
    let (header, banded, first_col) =
        (enabled("firstRow"), enabled("bandRow"), enabled("firstCol"));
    let theme = canvas.text.theme;
    let styles = canvas.table_styles.and_then(|s| Document::parse(s).ok());
    let root = styles.as_ref().map(Document::root_element);
    let id = pr
        .and_then(|p| child(p, "tableStyleId"))
        .and_then(|v| v.text())
        .or_else(|| root.and_then(|n| attr(n, "def")))
        .unwrap_or("");
    let master = pr.and_then(|p| child(p, "tblStyle")).or_else(|| {
        root?
            .children()
            .find(|n| attr(*n, "styleId").is_some_and(|s| s.eq_ignore_ascii_case(id)))
    });
    let preset = presets::Preset::lookup(id, theme);
    let accent = preset
        .as_ref()
        .map_or_else(|| theme.value("accent1").unwrap_or(0x4472c4), |p| p.accent);
    let mut grid = SlideTable {
        widths,
        heights,
        header,
        banded,
        accent,
        rtl: enabled("rtl"),
        cells: Vec::new(),
        spans: Vec::new(),
        row_origins: (0..rows).map(Some).collect(),
        col_origins: (0..cols).map(Some).collect(),
    };
    let mut occupied = vec![false; rows * cols];
    for (r, tr) in trs.into_iter().enumerate() {
        let mut row = Vec::with_capacity(cols);
        for (c, n) in tr.children().filter(|v| tag(*v, "tc")).enumerate() {
            let mut cell = TableCell::blank();
            cell.origin = Some((r, c));
            let span = |k, limit| {
                attr(n, k)
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, limit)
            };
            let (nr, nc) = (span("rowSpan", rows - r), span("gridSpan", cols - c));
            if (nr > 1 || nc > 1)
                && !occupied[r * cols + c]
                && flag(n, "vMerge") != Some(true)
                && flag(n, "hMerge") != Some(true)
            {
                if (r..r + nr).any(|j| occupied[j * cols + c..j * cols + c + nc].iter().any(|v| *v))
                {
                    return Ok(None);
                }
                for j in r..r + nr {
                    occupied[j * cols + c..j * cols + c + nc].fill(true);
                }
                grid.spans.push(TableSpan {
                    row: r,
                    col: c,
                    rows: nr,
                    cols: nc,
                });
            }
            let (top, bottom, left, right) = (
                r == 0 && header,
                r + nr == rows && enabled("lastRow"),
                c == 0 && first_col,
                c + nc == cols && enabled("lastCol"),
            );
            let band_row = if r % 2 == usize::from(header) {
                "band1H"
            } else {
                "band2H"
            };
            let band_col = if c % 2 == usize::from(first_col) {
                "band1V"
            } else {
                "band2V"
            };
            let mut cascade = Cascade::default();
            if let Some(master) = master {
                for (active, key) in [
                    (true, "wholeTbl"),
                    (banded, band_row),
                    (enabled("bandCol"), band_col),
                    (right, "lastCol"),
                    (left, "firstCol"),
                    (bottom, "lastRow"),
                    (top, "firstRow"),
                    (top && left, "nwCell"),
                    (top && right, "neCell"),
                    (bottom && left, "swCell"),
                    (bottom && right, "seCell"),
                ] {
                    if active && let Some(region) = child(master, key) {
                        cascade.apply(region, theme, [c > 0, c + nc < cols, r > 0, r + nr < rows]);
                    }
                }
            } else if let Some(style) = &preset {
                let stripe =
                    banded && band_row == "band1H" || enabled("bandCol") && band_col == "band1V";
                cascade = style.cell(
                    [top, bottom, left || right, stripe],
                    [c > 0, c + nc < cols, r > 0, r + nr < rows],
                );
            } else if !id.is_empty() {
                let colored = top || bottom || left || right;
                let stripe =
                    banded && band_row == "band1H" || enabled("bandCol") && band_col == "band1V";
                let fill = if colored {
                    accent
                } else {
                    blend(0xffffff, accent, if stripe { 0.2 } else { 0.08 })
                };
                cascade.fill = Some(Paint::solid(fill));
                cascade.ink = Some(if colored {
                    contrast(fill)
                } else {
                    theme.value("tx1").unwrap_or(0)
                });
                cascade.bold = Some(colored);
                cascade.edges[..4].fill(Some(rule(0xffffff, 1.)));
            }
            let mut d = Design {
                locked: true,
                paint: cascade.fill.take(),
                ..Default::default()
            };
            cell.edges = cascade.edges;
            cell.body.fill = d.paint.as_ref().map(|p| p.sample(0.5).color);
            d.text = canvas.text.parse(&mut cell.body, &[n], "");
            inherit_text(n, &mut cell.body, &mut d, &cascade);
            cell.anchor = d.text.as_ref().map_or(Anchor::Top, |t| t.anchor);
            cell.direction = d
                .text
                .as_ref()
                .map_or(TextDirection::Horizontal, |t| t.direction);
            if let Some(p) = child(n, "tcPr") {
                if let Some(f) = fill_node(p) {
                    canvas.fill(&mut cell.body, &mut d, f);
                }
                for (k, key) in ["lnL", "lnR", "lnT", "lnB", "lnTlToBr", "lnBlToTr"]
                    .iter()
                    .enumerate()
                {
                    if let Some(edge) = child(p, key) {
                        cell.edges[k] = line(edge, theme);
                    }
                }
                for (i, key) in ["marL", "marT", "marR", "marB"].iter().enumerate() {
                    if let Some(v) = points(p, key) {
                        cell.margins[i] = v;
                    }
                }
                cell.anchor = match attr(p, "anchor") {
                    Some("ctr" | "just" | "dist") => Anchor::Center,
                    Some("b") => Anchor::Bottom,
                    Some("t") => Anchor::Top,
                    _ => cell.anchor,
                };
                cell.direction = match attr(p, "vert") {
                    Some("vert" | "eaVert") => TextDirection::Down,
                    Some("vert270") => TextDirection::Up,
                    _ => cell.direction,
                };
            }
            cell.body.design = Arc::new(d);
            row.push(cell);
        }
        row.resize_with(cols, TableCell::blank);
        grid.cells.push(row);
    }
    let budget = rows * cols;
    *canvas.remaining = canvas
        .remaining
        .checked_sub(budget)
        .context("表格单元格数量超过限制")?;
    Ok(Some(grid))
}
