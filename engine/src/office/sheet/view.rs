//! The workbook can have several windows. Edit the first sheet view only,
//! keeping print settings, the other views and unrelated extension data.
use super::*;
pub(super) mod active;

#[derive(Default, Clone, Copy)]
pub(super) struct Changes {
    frozen: Option<Coord>,
    grid: Option<bool>,
}

pub(super) fn panes(root: Node) -> Coord {
    let pane = child(root, "sheetViews")
        .and_then(|views| child(views, "sheetView"))
        .and_then(|view| child(view, "pane"))
        .filter(|&p| matches!(attr(p, "state"), Some("frozen" | "frozenSplit")));
    let split = |key, limit| {
        pane.and_then(|p| number(p, key))
            .filter(|v| *v > 0. && *v < limit as f32 && v.fract() == 0.)
            .unwrap_or_default() as usize
    };
    (split("ySplit", ROWS), split("xSplit", COLS))
}

impl Sheet {
    /// Counts (rows, columns), or (0, 0) for an ordinary sheet.
    pub fn frozen_panes(&self) -> Coord {
        self.view.frozen.unwrap_or_else(|| self.data().frozen_panes)
    }
    pub fn frozen_header(&self) -> bool {
        self.frozen_panes().0 > 0
    }
    pub fn show_grid_lines(&self) -> bool {
        self.view.grid.unwrap_or_else(|| !self.data().hide_grid)
    }
    pub fn set_frozen_panes(&mut self, at: Coord) -> bool {
        if at.0 >= ROWS
            || at.1 >= COLS
            || self.is_csv()
            || self.readonly()
            || self.frozen_panes() == at
        {
            return false;
        }
        self.view.frozen = (at != self.data().frozen_panes).then_some(at);
        true
    }
    pub fn set_grid_lines(&mut self, visible: bool) -> bool {
        if self.is_csv() || self.readonly() || self.show_grid_lines() == visible {
            return false;
        }
        self.view.grid = (visible == self.data().hide_grid).then_some(visible);
        true
    }
}

impl Changes {
    pub(super) fn len(&self) -> usize {
        usize::from(self.frozen.is_some()) + usize::from(self.grid.is_some())
    }
    pub(super) fn edit(
        &self,
        root: Node,
        data: Node,
        selected: Option<bool>,
    ) -> Option<(Range<usize>, String)> {
        if self.len() == 0 && selected.is_none() {
            return None;
        }
        let views = child(root, "sheetViews");
        let view = views.and_then(|v| {
            v.children().find(|&n| {
                tag(n, "sheetView") && matches!(attr(n, "workbookViewId"), None | Some("0"))
            })
        });
        let prefix = qname(view.or(views).unwrap_or(root))
            .rsplit_once(':')
            .map(|(p, _)| format!("{p}:"))
            .unwrap_or_default();
        let mut attrs = Vec::new();
        if let Some(selected) = selected {
            attrs.push(("tabSelected", u8::from(selected).to_string()));
        }
        if let Some(visible) = self.grid {
            attrs.push(("showGridLines", u8::from(visible).to_string()));
        }
        if self.frozen.is_some() && view.is_some_and(|v| attr(v, "topLeftCell").is_some()) {
            attrs.push(("topLeftCell", "A1".into()));
        }
        let open = view.map_or_else(
            || {
                let mut s = format!(r#"<{prefix}sheetView workbookViewId="0""#);
                for (k, v) in &attrs {
                    s.push_str(&format!(r#" {k}="{v}""#));
                }
                s
            },
            |v| replace_attrs(v, &attrs),
        );
        let mut text = format!("{open}>");
        if let Some(at) = self.frozen {
            text.push_str(&pane_xml(&prefix, at));
        }
        if let Some(v) = view {
            for n in v.children() {
                if self.frozen.is_none() || !(tag(n, "pane") || tag(n, "selection")) {
                    text.push_str(raw(n));
                }
            }
        }
        text.push_str(&format!("</{prefix}sheetView>"));
        if let Some(v) = view {
            return Some((v.range(), text));
        }
        if let Some(v) = views {
            return Some((v.range(), wrap(v, &format!("{text}{}", contents(v)))));
        }
        let pos = root
            .children()
            .find(|&n| n.is_element() && !tag(n, "sheetPr") && !tag(n, "dimension"))
            .unwrap_or(data)
            .range()
            .start;
        Some((
            pos..pos,
            format!("<{prefix}sheetViews>{text}</{prefix}sheetViews>"),
        ))
    }
}

fn pane_xml(p: &str, at: Coord) -> String {
    let (rows, cols) = at;
    let pane = match (rows, cols) {
        (0, 0) => return String::new(),
        (0, _) => "topRight",
        (_, 0) => "bottomLeft",
        _ => "bottomRight",
    };
    let mut s = format!("<{p}pane");
    if cols != 0 {
        s.push_str(&format!(r#" xSplit="{cols}""#));
    }
    if rows != 0 {
        s.push_str(&format!(r#" ySplit="{rows}""#));
    }
    let cell = address(at);
    s.push_str(&format!(
        r#" topLeftCell="{cell}" activePane="{pane}" state="frozen"/>"#
    ));
    if rows > 0 && cols > 0 {
        s.push_str(&format!(
            r#"<{p}selection pane="topRight"/><{p}selection pane="bottomLeft"/>"#
        ));
    }
    s.push_str(&format!(
        r#"<{p}selection pane="{pane}" activeCell="{cell}" sqref="{cell}"/>"#
    ));
    s
}
