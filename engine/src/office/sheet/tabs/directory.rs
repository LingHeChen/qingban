//! sheetId and relationship ids are stable; activeTab, firstSheet and
//! definedName/@localSheetId are *positions* and must move with the sheet.
use super::*;

pub(super) struct Plan<'a> {
    pub index: usize,
    pub order: Vec<usize>,
    pub active: usize,
    pub selected: &'a SheetAction,
    pub old: &'a str,
    pub count: usize,
}

impl<'a> Plan<'a> {
    pub fn new(book: &'a Book, index: usize, op: &'a SheetAction) -> Result<Self> {
        use SheetAction::*;
        let sheet = book.sheets.get(index).context("找不到该工作表")?;
        let count = book.sheets.len();
        let mut order = (0..count).collect::<Vec<_>>();
        ensure!(
            !sheet.very_hidden && sheet.hidden == matches!(op, Show),
            "无法操作此隐藏工作表"
        );
        let mut current = book.active;
        match op {
            Rename(name) => book.validate_sheet_name(name, Some(index))?,
            Duplicate(name) => {
                book.validate_sheet_name(name, None)?;
                order.insert(index + 1, count);
                current = count;
            }
            Position(to) => {
                ensure!(*to < count, "无效的目标位置");
                order.remove(index);
                order.insert(*to, index);
                current = index;
            }
            Show => current = index,
            Remove | Hide => {
                let next = (index + 1..count)
                    .chain((0..index).rev())
                    .find(|&i| !book.sheets[i].hidden)
                    .context("请至少保留一张可见工作表")?;
                if current == index {
                    current = next
                }
                if matches!(op, Remove) {
                    order.remove(index);
                }
            }
        }
        let active = order
            .iter()
            .position(|&v| v == current)
            .context("活动工作表无效")?;
        Ok(Self {
            order,
            active,
            selected: op,
            index,
            old: &sheet.name,
            count,
        })
    }
    pub fn renamed(&self) -> Option<References<'a>> {
        let to = match self.selected {
            SheetAction::Rename(name) => Some(name.as_str()),
            SheetAction::Remove => None,
            _ => return None,
        };
        Some(References { from: self.old, to })
    }
    pub fn copied(&self) -> Option<References<'a>> {
        if let SheetAction::Duplicate(name) = self.selected {
            Some(References {
                from: self.old,
                to: Some(name),
            })
        } else {
            None
        }
    }
    fn remap(&self, old: usize) -> Option<usize> {
        self.order.iter().position(|&v| v == old)
    }
    fn names(&self, names: Node) -> Result<String> {
        let mut output = String::new();
        let links = matches!(self.selected, SheetAction::Remove)
            .then(|| pivot_link::records(names.document().root_element()));
        for n in names.children().filter(|n| n.is_element()) {
            if !tag(n, "definedName") {
                output.push_str(raw(n));
                continue;
            }
            let local = attr(n, "localSheetId")
                .map(str::parse::<usize>)
                .transpose()?;
            ensure!(
                local.is_none_or(|i| i < self.count),
                "命名区域中的工作表编号无效"
            );
            let text = n.text().unwrap_or("");
            if local == Some(self.index) && matches!(self.selected, SheetAction::Remove) {
                continue;
            }
            if links
                .as_ref()
                .and_then(|links| links.get(&n.range().start))
                .is_some_and(|r| r.link.spec.sheet == self.index)
            {
                // Keep the materialized values when their source sheet goes away.
                continue;
            }
            let mut render = |scope: Option<usize>, refs: Option<References<'_>>| -> Result<()> {
                let mut fields = vec![];
                if let Some(scope) = scope
                    && Some(scope) != local
                {
                    fields.push(("localSheetId", scope.to_string()));
                }
                let replacement = refs.map(|r| r.formula(text)).transpose()?;
                if fields.is_empty() && replacement.as_deref().is_none_or(|s| s == text) {
                    output.push_str(raw(n));
                } else {
                    ensure!(
                        !n.children().any(|n| n.is_element()),
                        "无法安全更改复杂的命名区域"
                    );
                    output.push_str(&format!(
                        "{}>{}</{}>",
                        replace_attrs(n, &fields),
                        esc(replacement.as_deref().unwrap_or(text)),
                        qname(n)
                    ));
                }
                Ok(())
            };
            render(local.and_then(|i| self.remap(i)), self.renamed())?;
            if local == Some(self.index)
                && let Some(copy) = self.copied()
            {
                render(Some(self.active), Some(copy))?;
            }
        }
        Ok(wrap(names, &output))
    }
    pub fn workbook(
        &self,
        xml: &str,
        root: Node,
        list: Node,
        sheets: &[Node],
        duplicate: Option<&str>,
    ) -> Result<String> {
        let mut content = String::new();
        for &original in &self.order {
            if original == self.count {
                content.push_str(duplicate.context("无法生成工作表副本")?);
                continue;
            }
            let n = sheets[original];
            let field = if original == self.index {
                match self.selected {
                    SheetAction::Rename(name) => Some(("name", name.clone())),
                    SheetAction::Show => Some(("state", "visible".into())),
                    SheetAction::Hide => Some(("state", "hidden".into())),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(field) = field {
                content.push_str(&element(n, &[field]));
            } else {
                content.push_str(raw(n));
            }
        }
        let mut edits = vec![(list.range(), wrap(list, &content))];
        if let Some(views) = child(root, "bookViews") {
            for (i, n) in views
                .children()
                .filter(|&n| tag(n, "workbookView"))
                .enumerate()
            {
                let remap = |key| {
                    attr(n, key)
                        .unwrap_or("0")
                        .parse::<usize>()
                        .ok()
                        .and_then(|j| self.remap(j))
                        .filter(|&pos| {
                            let old = self.order[pos];
                            old == self.count
                                || if old == self.index
                                    && matches!(
                                        self.selected,
                                        SheetAction::Show | SheetAction::Hide
                                    )
                                {
                                    matches!(self.selected, SheetAction::Show)
                                } else {
                                    !matches!(
                                        attr(sheets[old], "state"),
                                        Some("hidden" | "veryHidden")
                                    )
                                }
                        })
                        .unwrap_or(self.active)
                };
                let active = if i == 0 {
                    self.active
                } else {
                    remap("activeTab")
                };
                let first = remap("firstSheet").min(active);
                edits.push((
                    n.range(),
                    element(
                        n,
                        &[
                            ("activeTab", active.to_string()),
                            ("firstSheet", first.to_string()),
                        ],
                    ),
                ));
            }
        } else {
            let prefix = qname(root).strip_suffix("workbook").unwrap_or_default();
            let pos = list.range().start;
            edits.push((pos..pos,format!(r#"<{prefix}bookViews><{prefix}workbookView activeTab="{}"/></{prefix}bookViews>"#,self.active)));
        }
        if let Some(names) = child(root, "definedNames") {
            edits.push((names.range(), self.names(names)?));
        }
        if matches!(
            self.selected,
            SheetAction::Remove
                | SheetAction::Duplicate(_)
                | SheetAction::Position(_)
                | SheetAction::Rename(_)
        ) && let Some(calc) = child(root, "calcPr")
        {
            edits.push((
                calc.range(),
                element(calc, &[("fullCalcOnLoad", "1".into())]),
            ));
        }
        patch(xml, edits)
    }
}

fn element(n: Node, fields: &[(&str, String)]) -> String {
    let start = replace_attrs(n, fields);
    if raw(n).ends_with("/>") {
        format!("{start}/>")
    } else {
        format!("{start}>{}</{}>", contents(n), qname(n))
    }
}
