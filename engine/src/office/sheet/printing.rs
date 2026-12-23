//! Read only explicit Excel print metadata that has a direct equivalent in
//! the preview. Do not evaluate arbitrary named formulas or scan sheet tails.
use super::*;

#[derive(Clone, Default)]
pub(crate) struct PrintLayout {
    pub landscape: Option<bool>,
    pub paper: Option<u16>,
    pub scale: Option<u16>,
    pub grid_lines: Option<bool>,
    pub margins_mm: Option<[f32; 4]>,
    pub row_breaks: Vec<usize>,
}

impl PrintLayout {
    pub(super) fn read(root: Node) -> Self {
        let mut setup = Self {
            grid_lines: child(root, "printOptions")
                .and_then(|p| attr(p, "gridLines"))
                .map(|v| matches!(v, "1" | "true")),
            ..Self::default()
        };
        if let Some(p) = child(root, "pageSetup") {
            let fit = child(root, "sheetPr")
                .and_then(|pr| child(pr, "pageSetUpPr"))
                .is_some_and(|pr| matches!(attr(pr, "fitToPage"), Some("true" | "1")));
            if !fit {
                setup.scale = attr(p, "scale")
                    .and_then(|n| n.parse().ok())
                    .filter(|n| (10..=200).contains(n));
            }
            setup.landscape = match attr(p, "orientation") {
                Some("landscape") => Some(true),
                Some("portrait") => Some(false),
                _ => None,
            };
            setup.paper = attr(p, "paperSize").and_then(|s| s.parse().ok());
            setup.margins_mm = child(root, "pageMargins").and_then(|n| {
                let points = [
                    number(n, "top")?,
                    number(n, "right")?,
                    number(n, "bottom")?,
                    number(n, "left")?,
                ];
                points
                    .iter()
                    .all(|v| v.is_finite() && *v >= 0.)
                    .then(|| points.map(|v| (v * 254.).round() / 10.))
            });
        }
        if let Some(breaks) = child(root, "rowBreaks") {
            // A break id is the zero-based row after the break.
            setup.row_breaks = breaks
                .children()
                .filter(|&n| tag(n, "brk") && !matches!(attr(n, "man"), Some("0" | "false")))
                .filter_map(|n| attr(n, "id")?.parse::<usize>().ok())
                .filter(|&i| i > 0 && i < ROWS)
                .take(1000)
                .collect();
        }
        setup
    }
}

impl Sheet {
    pub(crate) fn print_layout(&self) -> Option<&PrintLayout> {
        self.initialized().then(|| &self.layout().print)
    }
    pub(crate) fn read_print_names(root: Node, sheets: &mut [Self]) {
        let Some(names) = child(root, "definedNames") else {
            return;
        };
        for n in names.children().filter(|&n| tag(n, "definedName")) {
            let Some(i) = attr(n, "localSheetId").and_then(|s| s.parse::<usize>().ok()) else {
                continue;
            };
            let Some(sheet) = sheets.get_mut(i) else {
                continue;
            };
            let Some((tab, range)) = n.text().and_then(|s| s.trim().rsplit_once('!')) else {
                continue;
            };
            let tab = tab.trim_start_matches('=');
            let name = tab
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .map(|s| s.replace("''", "'"))
                .unwrap_or_else(|| tab.into());
            if name != sheet.name {
                continue;
            }
            let (a, b) = range.split_once(':').unwrap_or((range, range));
            match attr(n, "name") {
                Some("_xlnm.Print_Area") => {
                    if let (Some(first), Some(last)) = (parse_address(a), parse_address(b))
                        && first.0 <= last.0
                        && first.1 <= last.1
                    {
                        sheet.print_area = Some((first, last))
                    }
                }
                Some("_xlnm.Print_Titles") => {
                    let row = |s: &str| {
                        s.trim_start_matches('$')
                            .parse::<usize>()
                            .ok()
                            .filter(|n| (1..=ROWS).contains(n))
                    };
                    if let (Some(first), Some(last)) = (row(a), row(b))
                        && first <= last
                    {
                        sheet.print_titles = Some((first - 1, last - 1))
                    }
                }
                _ => {}
            }
        }
    }
}
