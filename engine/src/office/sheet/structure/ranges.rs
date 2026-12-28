//! Keep native A1 ranges linked to the same records during a row/column edit.
//! Reject references we cannot rewrite without guessing. XML edits touch only
//! addresses, never styles, rule options, custom prompts or defined-name IDs.
use super::*;

type Edits = Vec<(Range<usize>, String)>;
const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";

#[derive(Clone, Copy)]
struct Endpoint<'a> {
    raw: &'a str,
    row: Option<usize>,
    col: Option<usize>,
}

impl<'a> Endpoint<'a> {
    fn parse(raw: &'a str) -> Option<Self> {
        let bare = raw.strip_prefix('$').unwrap_or(raw);
        let (row, col) = if let Some((r, c)) = parse_address(raw) {
            (Some(r), Some(c))
        } else if !bare.is_empty() && bare.bytes().all(|b| b.is_ascii_digit()) {
            let r = bare.parse::<usize>().ok()?.checked_sub(1)?;
            if r >= ROWS {
                return None;
            }
            (Some(r), None)
        } else if (1..=3).contains(&bare.len()) && bare.bytes().all(|b| b.is_ascii_alphabetic()) {
            // Adding a dummy row before checking the letters would turn A0 into A01.
            (None, Some(parse_address(&format!("{bare}1"))?.1))
        } else {
            return None;
        };
        Some(Self { raw, row, col })
    }

    fn index(self, rows: bool) -> Option<usize> {
        if rows { self.row } else { self.col }
    }

    // Only replace the component that actually moved, keeping both '$' markers
    // and the original spelling of the other component.
    fn write(self, out: &mut String, rows: bool, index: usize) {
        if self.index(rows) == Some(index) {
            out.push_str(self.raw);
        } else if rows {
            out.push_str(self.raw.trim_end_matches(|c: char| c.is_ascii_digit()));
            out.push_str(&(index + 1).to_string());
        } else {
            let bare = self.raw.strip_prefix('$').unwrap_or(self.raw);
            let n = bare.bytes().take_while(u8::is_ascii_alphabetic).count();
            let mut letters = column(index);
            if bare[..n].bytes().all(|b| b.is_ascii_lowercase()) {
                letters.make_ascii_lowercase();
            }
            out.push_str(&self.raw[..self.raw.len() - bare.len()]);
            out.push_str(&letters);
            out.push_str(&bare[n..]);
        }
    }
}

fn parse_area(s: &str) -> Result<(Endpoint<'_>, Endpoint<'_>)> {
    let (a, b) = s.split_once(':').map_or((s, None), |(a, b)| (a, Some(b)));
    let first = Endpoint::parse(a).context("区域起点无效")?;
    let last = if let Some(b) = b {
        let last = Endpoint::parse(b).context("区域终点无效")?;
        ensure!(
            first.row.is_some() == last.row.is_some() && first.col.is_some() == last.col.is_some(),
            "区域两端的地址类型不一致"
        );
        last
    } else {
        ensure!(
            first.row.is_some() && first.col.is_some(),
            "不支持单独的行号或列名"
        );
        first
    };
    Ok((first, last))
}

impl Move {
    // Some applications save a validation or print area all the way to the
    // end of the sheet. Inserting into it must not produce an address past XFD.
    pub(super) fn bounded_span(self, a: usize, b: usize) -> Result<Option<(usize, usize)>> {
        if b < a {
            return self.bounded_span(b, a).map(|s| s.map(|(lo, hi)| (hi, lo)));
        }
        let limit = if self.action.row() { ROWS } else { COLS };
        ensure!(b < limit, "区域超出工作表边界");
        if a < b && b + 1 == limit {
            let start = if !self.action.delete() && self.at == 0 && a == 0 {
                0
            } else {
                self.index(a)?.unwrap_or(self.at)
            };
            if self.action.delete() && a >= self.at && self.at + self.count > b {
                return Ok(None);
            }
            return Ok(Some((start, b)));
        }
        self.span(a, b)
    }

    /// Single addresses or two-ended ranges, including whole rows/columns.
    pub(super) fn area(self, s: &str) -> Result<Option<String>> {
        let (first, last) = parse_area(s)?;
        let rows = self.action.row();
        let (Some(a), Some(b)) = (first.index(rows), last.index(rows)) else {
            return Ok(Some(s.into()));
        };
        let Some((lo, hi)) = self.bounded_span(a, b)? else {
            return Ok(None);
        };
        let mut value = String::with_capacity(s.len());
        first.write(&mut value, rows, lo);
        if s.contains(':') {
            value.push(':');
            last.write(&mut value, rows, hi);
        }
        Ok(Some(value))
    }

    pub(super) fn names(self, root: Node, target: &str) -> Result<Edits> {
        let mut edits = Edits::new();
        let Some(names) = child(root, "definedNames") else {
            return Ok(edits);
        };
        let links = pivot_link::records(root);
        for n in names.children().filter(|&n| tag(n, "definedName")) {
            if let Some(replacement) = links
                .get(&n.range().start)
                .and_then(|link| link.structural_edit(n, target, self.action, self.at, self.count))
            {
                edits.push((n.range(), replacement));
                continue;
            }
            ensure!(
                n.children().all(|c| c.is_text()) && n.children().count() == 1,
                "命名区域内容不完整或过于复杂"
            );
            let original = n.text().context("命名区域内容缺失")?;
            let name = attr(n, "name").unwrap_or_default();
            let value = original.trim().strip_prefix('=').unwrap_or(original.trim());
            if value.parse::<f64>().is_ok()
                || value.len() >= 2
                    && value.starts_with('"')
                    && value.ends_with('"')
                    && !value[1..value.len() - 1].contains('"')
            {
                continue;
            }
            let mut quoted = false;
            let mut begin = 0;
            let mut changes = Edits::new();
            for (i, c) in value
                .char_indices()
                .chain(std::iter::once((value.len(), ',')))
            {
                if c == '\'' {
                    quoted = !quoted;
                }
                if quoted || c != ',' {
                    continue;
                }
                let part = value[begin..i].trim();
                begin = i + 1;
                let (tab, range) = part
                    .rsplit_once('!')
                    .with_context(|| format!("暂不支持调整命名公式「{name}」"))?;
                let decoded =
                    if let Some(t) = tab.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
                        let plain = t.replace("''", "'");
                        ensure!(plain.replace('\'', "''") == t, "不支持的工作表名称");
                        plain
                    } else {
                        ensure!(
                            !tab.is_empty()
                                && tab
                                    .chars()
                                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')),
                            "命名公式「{name}」过于复杂，未调整行列"
                        );
                        tab.to_owned()
                    };
                ensure!(
                    !decoded.is_empty() && !decoded.contains(['[', ']', ':']),
                    "不支持含三维或外部引用的命名区域"
                );
                if decoded.eq_ignore_ascii_case(target) {
                    let moved = self
                        .area(range)?
                        .with_context(|| format!("所选区域仍被「{name}」引用，无法删除"))?;
                    if moved != range {
                        // The slice is from the decoded text, not the raw XML. Patch it
                        // first so quoted sheet names, '=' and separators survive intact.
                        let start = range.as_ptr() as usize - original.as_ptr() as usize;
                        changes.push((start..start + range.len(), moved));
                    }
                } else {
                    parse_area(range)?;
                }
            }
            ensure!(!quoted, "命名区域不完整");
            if !changes.is_empty() {
                let next = patch(original, changes)?;
                edits.push((n.range(), wrap(n, &esc(&next))));
            }
        }
        Ok(edits)
    }

    fn ranges(self, node: Node, key: &str, edits: &mut Edits) -> Result<bool> {
        let a = node.attribute_node(key).context("规则缺少作用区域")?;
        ensure!(!a.value().trim().is_empty(), "规则缺少作用区域");
        let mut ranges = Vec::new();
        for s in a.value().split_ascii_whitespace() {
            if let Some(range) = self.area(s)? {
                ranges.push(range);
            }
        }
        if ranges.is_empty() {
            return Ok(false);
        }
        let next = ranges.join(" ");
        if next != a.value() {
            edits.push((a.range_value(), next));
        }
        Ok(true)
    }

    fn formulas(self, node: Node, current: bool, target: &str, edits: &mut Edits) -> Result<()> {
        for element in node.descendants().filter(Node::is_element) {
            let value = if matches!(
                element.tag_name().name(),
                "formula" | "formula1" | "formula2"
            ) || element.has_tag_name((XM, "f"))
            {
                element.text().unwrap_or_default()
            } else if tag(element, "cfvo") && attr(element, "type") == Some("formula") {
                attr(element, "val").context("条件格式公式为空")?
            } else {
                continue;
            };
            ensure!(
                element.children().all(|c| c.is_text()) && element.children().count() <= 1,
                "不支持嵌套的规则公式"
            );
            if value.is_empty() || !current && !value.contains('!') {
                continue;
            }
            let body = value.strip_prefix('=').unwrap_or(value);
            let mut next = self.formula(body, target, current)?;
            if body == next {
                continue;
            }
            if value.starts_with('=') {
                next.insert(0, '=');
            }
            if tag(element, "cfvo") {
                let a = element.attribute_node("val").context("条件格式公式为空")?;
                edits.push((a.range_value(), esc(&next).replace('\'', "&apos;")));
            } else {
                edits.push((element.range(), wrap(element, &esc(&next))));
            }
        }
        Ok(())
    }

    pub(super) fn rules(
        self,
        root: Node,
        current: bool,
        target: &str,
        edits: &mut Edits,
    ) -> Result<()> {
        // Excel stores some cross-sheet validation sources in x14:formula1
        // wrappers. Only rewrite the nested xm:f. The sibling xm:sqref
        // belongs to the unchanged worksheet, not the sheet being moved.
        if !current && let Some(ext) = child(root, "extLst") {
            for f in ext.descendants().filter(|n| {
                n.has_tag_name((XM, "f"))
                    && n.ancestors()
                        .any(|a| tag(a, "dataValidation") || tag(a, "conditionalFormatting"))
            }) {
                self.formulas(f, false, target, edits)?;
            }
        }
        for group in root.children().filter(|&n| tag(n, "conditionalFormatting")) {
            if current && !self.ranges(group, "sqref", edits)? {
                edits.push((group.range(), String::new()));
            } else {
                self.formulas(group, current, target, edits)?;
            }
        }
        if let Some(group) = child(root, "dataValidations") {
            let mut local = Edits::new();
            let mut remaining = 0usize;
            for validation in group.children().filter(Node::is_element) {
                ensure!(tag(validation, "dataValidation"), "不支持扩展数据验证");
                if current && !self.ranges(validation, "sqref", &mut local)? {
                    local.push((validation.range(), String::new()));
                } else {
                    self.formulas(validation, current, target, &mut local)?;
                    remaining += 1;
                }
            }
            if current && remaining == 0 {
                edits.push((group.range(), String::new()));
            } else {
                if current && let Some(count) = group.attribute_node("count") {
                    edits.push((count.range_value(), remaining.to_string()));
                }
                edits.extend(local);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Shift::*;

    fn shift(action: Shift, at: usize, count: usize) -> Move {
        Move { action, at, count }
    }

    #[test]
    fn external_dropdown_keeps_the_local_target_and_moves_the_source_only() -> Result<()> {
        let source = r#"<worksheet><sheetData/><extLst><ext uri="keep">
          <x14:dataValidation xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"
             xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main" type="list">
             <x14:formula1><xm:f>'原始表'!$B$2:$B$3</xm:f></x14:formula1><xm:sqref>B2:B3</xm:sqref>
          </x14:dataValidation></ext></extLst></worksheet>"#;
        let rows = shift(InsertRow, 1, 1).sheet(source, "原始表", false, (0, 0))?;
        let cols = shift(InsertCol, 1, 1).sheet(&rows, "原始表", false, (0, 0))?;
        assert_eq!(cols, source.replace("$B$2:$B$3", "$C$3:$C$4"));
        assert!(
            shift(DeleteCol, 1, 1)
                .sheet(source, "原始表", false, (0, 0))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn malformed_cells_never_become_whole_columns() {
        for s in [
            "A0:A0",
            "$A0:$B0",
            "A$:B$",
            "$$1:2",
            "A1:C",
            "A:1",
            ":",
            "A",
            "$1",
            "A1:B2:C3",
            "XFE:XFE",
            "0:1",
            "1:1048577",
        ] {
            for action in [InsertCol, DeleteRow] {
                assert!(shift(action, 0, 1).area(s).is_err(), "{s}");
            }
        }
    }

    #[test]
    fn whole_axes_shift_clip_or_disappear_without_changing_case() -> Result<()> {
        let rows = shift(InsertRow, 1, 2);
        let cols = shift(InsertCol, 1, 2);
        assert_eq!(rows.area("$b:$z")?.as_deref(), Some("$b:$z"));
        assert_eq!(cols.area("$2:5")?.as_deref(), Some("$2:5"));
        assert_eq!(rows.area("$5:$1")?.as_deref(), Some("$7:$1"));
        assert_eq!(cols.area("$z:$b")?.as_deref(), Some("$ab:$d"));
        assert_eq!(rows.area("aB$2:$c9")?.as_deref(), Some("aB$4:$c11"));
        assert_eq!(cols.area("$a$1:b$9")?.as_deref(), Some("$a$1:d$9"));
        assert_eq!(rows.area("$1:$1048576")?.as_deref(), Some("$1:$1048576"));
        assert_eq!(cols.area("a:xfd")?.as_deref(), Some("a:xfd"));
        let delete = shift(DeleteRow, 1, 3);
        assert_eq!(delete.area("$2:4")?, None);
        assert_eq!(delete.area("$3:6")?.as_deref(), Some("$2:3"));
        assert_eq!(delete.area("$4:1")?.as_deref(), Some("$1:1"));
        let delete = shift(DeleteCol, 1, 3);
        assert_eq!(delete.area("$b:$d")?, None);
        assert_eq!(delete.area("$f:$c")?.as_deref(), Some("$c:$b"));
        Ok(())
    }

    #[test]
    fn print_names_only_patch_matching_addresses() -> Result<()> {
        let rewrite = |text: &str| -> Result<String> {
            let src = format!(
                r#"<workbook><definedNames><definedName name="_xlnm.Print_Titles" localSheetId="0">{text}</definedName></definedNames></workbook>"#
            );
            let doc = Document::parse(&src)?;
            let edits = shift(DeleteRow, 1, 1).names(doc.root_element(), "O'Brien, Data")?;
            let next = patch(&src, edits)?;
            let doc = Document::parse(&next)?;
            Ok(doc
                .descendants()
                .find(|&n| tag(n, "definedName"))
                .unwrap()
                .text()
                .unwrap()
                .to_owned())
        };
        assert_eq!(
            rewrite("  ='O''BRIEN, Data'!$1:$4 ,  Other!$2:$2,'O''Brien, Data'!$b:$c  ")?,
            "  ='O''BRIEN, Data'!$1:$3 ,  Other!$2:$2,'O''Brien, Data'!$b:$c  "
        );
        for unsupported in [
            "'O''Brien, Data'!$2:$2",
            "Other!A0:A0",
            "SUM(Other!A1)",
            "Other!A1<!--x-->,Other!C2",
            "Other!A1,",
            "'[Old]Other'!A2",
            "'Unfinished!A1",
        ] {
            assert!(rewrite(unsupported).is_err(), "{unsupported}");
        }
        Ok(())
    }

    #[test]
    fn reject_collapsed_merged_cells_and_keep_formula_attributes_well_formed() -> Result<()> {
        let rewrite = |body: &str| {
            let src = format!("<worksheet><sheetData/>{body}</worksheet>");
            shift(DeleteRow, 1, 1).sheet(&src, "Data", true, (0, 0))
        };
        for body in [
            r#"<mergeCells><mergeCell ref="$a$1:A2"/></mergeCells>"#,
            r#"<autoFilter ref="A1:a2"/>"#,
            r#"<autoFilter ref="A:A"/>"#,
            r#"<conditionalFormatting sqref=""/>"#,
        ] {
            assert!(rewrite(body).is_err(), "{body}");
        }
        let xml = rewrite(
            r#"<conditionalFormatting sqref="A1:A5"><cfRule><cfvo type="formula" val='&apos;Data&apos;!$a3'/></cfRule></conditionalFormatting>"#,
        )?;
        let doc = Document::parse(&xml)?;
        let cfvo = doc.descendants().find(|&n| tag(n, "cfvo")).unwrap();
        assert_eq!(attr(cfvo, "val"), Some("'Data'!$a2"));
        Ok(())
    }
}
