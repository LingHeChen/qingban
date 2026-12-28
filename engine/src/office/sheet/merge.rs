//! Lossless rectangular merges. Validation covers the *entire* operation
//! before any style or range changes, including a merge across each row.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    Cells,
    Center,
    EachRow,
    Remove,
}

fn intersects(a: Coord, b: Coord, c: Coord, d: Coord) -> bool {
    a.0 <= d.0 && a.1 <= d.1 && b.0 >= c.0 && b.1 >= c.1
}

impl Sheet {
    pub fn merge_cells(&mut self, lo: Coord, hi: Coord, how: Merge) -> Result<bool> {
        ensure!(
            lo.0 <= hi.0 && lo.1 <= hi.1 && hi.0 < ROWS && hi.1 < COLS,
            "选区超出工作表范围"
        );
        ensure!(
            !self.is_csv() && !self.readonly(),
            "当前工作表不支持合并单元格"
        );
        ensure!(
            !self.layout().invalid_merges,
            "工作表含有无法识别的合并区域，已保留原布局"
        );
        let mut ranges = dimensions::Merges::default();
        let mut removed = false;
        for (a, b) in self.merges().ranges() {
            if intersects(lo, hi, a, b) {
                ensure!(
                    how == Merge::Remove,
                    "选区与 {}:{} 重叠，请先取消合并",
                    address(a),
                    address(b)
                );
                removed = true;
            } else {
                ranges.add(a, b)
            }
        }
        if how == Merge::Remove {
            if !removed {
                return Ok(false);
            }
        } else {
            ensure!(
                lo != hi && (how != Merge::EachRow || lo.1 < hi.1),
                "请至少选择两个相邻单元格"
            );
            ensure!(
                (hi.0 - lo.0 + 1) * (hi.1 - lo.1 + 1) <= 100_000,
                "一次最多合并 10 万个单元格"
            );
            ensure!(
                !self.layout().tables,
                "工作表包含结构化表格，暂不支持新增合并区域"
            );
            ensure!(
                !self
                    .layout()
                    .auto_filter
                    .is_some_and(|(a, b)| intersects(lo, hi, a, b)),
                "合并区域不能与自动筛选重叠"
            );
            for r in lo.0..=hi.0 {
                ensure!(!self.row_hidden(r), "选区包含隐藏行，请先取消隐藏");
                for c in lo.1..=hi.1 {
                    let at = (r, c);
                    ensure!(!self.column_hidden(c), "选区包含隐藏列，请先取消隐藏");
                    ensure!(!self.locked(at), "{} 暂不支持合并", address(at));
                    if at != lo && !(how == Merge::EachRow && c == lo.1) {
                        ensure!(
                            self.input(at).is_empty(),
                            "{} 有内容，请先移走该值再合并",
                            address(at)
                        );
                    }
                }
            }
            if how == Merge::EachRow {
                for r in lo.0..=hi.0 {
                    ranges.add((r, lo.1), (r, hi.1));
                }
            } else {
                ranges.add(lo, hi);
                if how == Merge::Center {
                    let mut format = self.style(lo);
                    format.align = Some(Align::Center);
                    format.justify = false;
                    self.set_style(lo, format);
                }
            }
        }
        ranges.finish();
        self.merged = Some(Arc::new(ranges));
        Ok(true)
    }

    pub(super) fn merge_edit(
        &self,
        root: Node,
        data: Node,
    ) -> Result<Option<(Range<usize>, String)>> {
        let Some(ranges) = &self.merged else {
            return Ok(None);
        };
        let original = child(root, "mergeCells");
        let mut wanted: BTreeSet<_> = ranges.ranges().collect();
        let count = wanted.len();
        if count == 0 {
            return Ok(original.map(|n| (n.range(), String::new())));
        }
        let parent = original.unwrap_or(root);
        let prefix = qname(parent)
            .rsplit_once(':')
            .map(|(p, _)| format!("{p}:"))
            .unwrap_or_default();
        let mut body = String::new();
        let mut tail = String::new();
        if let Some(group) = original {
            for n in group.children() {
                if !tag(n, "mergeCell") {
                    tail.push_str(raw(n));
                    continue;
                }
                let span = attr(n, "ref")
                    .and_then(|s| s.split_once(':'))
                    .and_then(|(a, b)| Some((parse_address(a)?, parse_address(b)?)))
                    .context("合并区域无效，已保留原文件")?;
                if wanted.remove(&span) {
                    body.push_str(raw(n));
                }
            }
        }
        for (a, b) in wanted {
            body.push_str(&format!(
                r#"<{prefix}mergeCell ref="{}:{}"/>"#,
                address(a),
                address(b)
            ));
        }
        body.push_str(&tail);
        if let Some(group) = original {
            let open = replace_attrs(group, &[("count", count.to_string())]);
            return Ok(Some((
                group.range(),
                format!("{open}>{body}</{}>", qname(group)),
            )));
        }
        // CT_Worksheet places mergeCells after customSheetViews and before
        // conditional formatting, validations, hyperlinks and page setup.
        let at = data
            .next_siblings()
            .filter(Node::is_element)
            .take_while(|n| {
                matches!(
                    n.tag_name().name(),
                    "sheetData"
                        | "sheetCalcPr"
                        | "sheetProtection"
                        | "protectedRanges"
                        | "scenarios"
                        | "autoFilter"
                        | "sortState"
                        | "dataConsolidate"
                        | "customSheetViews"
                )
            })
            .last()
            .unwrap_or(data)
            .range()
            .end;
        Ok(Some((
            at..at,
            format!(r#"<{prefix}mergeCells count="{count}">{body}</{prefix}mergeCells>"#),
        )))
    }
}
