use super::*;
const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Dxf {
    pub(super) fill: Option<u32>,
    pub(super) color: Option<u32>,
    pub(super) bold: bool,
    pub(super) simple: bool,
}
fn color(n: Node) -> Option<u32> {
    rgb(attr(n, "rgb")?)
}
impl Dxf {
    fn read(n: Node) -> Self {
        let font = child(n, "font");
        let fill = child(n, "fill");
        let pattern = fill.and_then(|f| child(f, "patternFill"));
        let text = font.and_then(|f| child(f, "color"));
        let color_value = text.and_then(color);
        let bold = font
            .and_then(|f| child(f, "b"))
            .is_some_and(|b| !matches!(attr(b, "val"), Some("0" | "false")));
        let background = pattern.and_then(|n| {
            let primary = if attr(n, "patternType") == Some("solid") {
                "fgColor"
            } else {
                "bgColor"
            };
            child(n, primary)
                .or_else(|| child(n, "fgColor"))
                .or_else(|| child(n, "bgColor"))
                .and_then(color)
        });
        let simple = n
            .children()
            .filter(Node::is_element)
            .all(|c| tag(c, "font") || tag(c, "fill"))
            && font.is_none_or(|f| {
                f.children()
                    .filter(Node::is_element)
                    .all(|c| tag(c, "color") || tag(c, "b"))
            })
            && (text.is_none() || color_value.is_some())
            && (fill.is_none() || background.is_some())
            && pattern
                .is_none_or(|p| matches!(attr(p, "patternType"), None | Some("solid" | "none")))
            && (background.is_some() || color_value.is_some() || bold);
        Self {
            fill: background,
            color: color_value,
            bold,
            simple,
        }
    }
}
#[derive(Default)]
pub(in crate::office::sheet) struct Differentials(Vec<Dxf>);
impl Differentials {
    pub(in crate::office::sheet) fn read(root: Node) -> Self {
        Self(
            child(root, "dxfs")
                .into_iter()
                .flat_map(|n| n.children().filter(|&n| tag(n, "dxf")))
                .map(Dxf::read)
                .collect(),
        )
    }
    pub(super) fn get(&self, id: usize) -> Option<&Dxf> {
        self.0.get(id)
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::office::sheet) struct Palette([usize; 4]);

// Reuse exact differential styles across every sheet. New dxfs append only,
// leaving existing conditional rules, pivot tables and named styles intact.
pub(in crate::office::sheet) fn style_palette(
    styles: &str,
    sheets: &[Sheet],
) -> Result<(String, Palette)> {
    let mut ids = Palette::default();
    let doc = Document::parse(styles)?;
    let root = doc.root_element();
    let ns = esc(root.tag_name().namespace().unwrap_or(NS));
    let existing = Differentials::read(root);
    let mut next = existing.0.len();
    let mut added = String::new();
    let mut used = [false; 4];
    for rules in sheets.iter().filter_map(|sh| sh.conditional.as_deref()) {
        for r in rules.groups.iter().flat_map(|g| &g.rules) {
            if let Paint::New(accent) = r.paint {
                used[accent as usize] = true;
            }
        }
    }
    for a in Accent::ALL {
        if !used[a as usize] {
            continue;
        }
        let (fill, color, _) = a.colors();
        let style = Dxf {
            fill: Some(fill),
            color: Some(color),
            bold: false,
            simple: true,
        };
        let index=existing.0.iter().position(|d|*d==style).unwrap_or_else(||{
            let i=next;
            next+=1;
            added.push_str(&format!(r#"<dxf xmlns="{ns}"><font><color rgb="FF{color:06X}"/></font><fill><patternFill><bgColor rgb="FF{fill:06X}"/></patternFill></fill></dxf>"#));
            i
        });
        ids.0[a as usize] = index;
    }
    if added.is_empty() {
        return Ok((styles.to_owned(), ids));
    }
    ensure!(next <= 65536, "工作簿中的差异格式过多");
    let edit = if let Some(n) = child(root, "dxfs") {
        ensure!(
            n.children().filter(Node::is_element).all(|c| tag(c, "dxf")),
            "差异格式目录含不支持的内容"
        );
        let start = replace_attrs(n, &[("count", next.to_string())]);
        (
            n.range(),
            format!("{start}>{}{added}</{}>", contents(n), qname(n)),
        )
    } else {
        let at = root
            .children()
            .find(|n| matches!(n.tag_name().name(), "tableStyles" | "colors" | "extLst"))
            .map(|n| n.range().start)
            .or_else(|| styles.rfind("</"))
            .context("工作簿样式目录不完整")?;
        (
            at..at,
            format!(r#"<dxfs xmlns="{ns}" count="{next}">{added}</dxfs>"#),
        )
    };
    Ok((patch(styles, vec![edit])?, ids))
}

const OPS: [(Comparison, &str); 8] = [
    (Comparison::Greater, "greaterThan"),
    (Comparison::Less, "lessThan"),
    (Comparison::Equal, "equal"),
    (Comparison::AtLeast, "greaterThanOrEqual"),
    (Comparison::AtMost, "lessThanOrEqual"),
    (Comparison::Unequal, "notEqual"),
    (Comparison::Between, "between"),
    (Comparison::Outside, "notBetween"),
];

impl Rule {
    fn parse(n: Node) -> Option<Self> {
        let priority = attr(n, "priority")?.parse().ok()?;
        if !(1..=i32::MAX as u32).contains(&priority) {
            return None;
        }
        if !tag(n, "cfRule") || child(n, "extLst").is_some() {
            return None;
        }
        let kind = attr(n, "type")?;
        let (condition, paint) = match kind {
            "cellIs" | "duplicateValues" | "uniqueValues" => {
                let paint = Paint::Existing(attr(n, "dxfId")?.parse().ok()?);
                let condition = match kind {
                    "duplicateValues" => Condition::Duplicate,
                    "uniqueValues" => Condition::Unique,
                    _ => {
                        let op = OPS.iter().find(|(_, s)| Some(*s) == attr(n, "operator"))?.0;
                        let mut formulas = n.children().filter(|&n| tag(n, "formula"));
                        let number = |n: Node| {
                            n.text()?
                                .trim()
                                .parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite())
                        };
                        let a = number(formulas.next()?)?;
                        let b = if op.interval() {
                            number(formulas.next()?)?
                        } else {
                            0.
                        };
                        if formulas.next().is_some() || (op.interval() && a > b) {
                            return None;
                        }
                        Condition::Value(op, a, b)
                    }
                };
                (condition, paint)
            }
            "dataBar" | "colorScale" => {
                let form = child(n, kind)?;
                let mut points = form.children().filter(|&p| tag(p, "cfvo"));
                if attr(points.next()?, "type") != Some("min")
                    || attr(points.next()?, "type") != Some("max")
                    || points.next().is_some()
                {
                    return None;
                }
                let mut colors = form.children().filter(|&c| tag(c, "color"));
                let a = color(colors.next()?)?;
                if kind == "dataBar" {
                    if matches!(attr(form, "showValue"), Some("0" | "false")) {
                        return None;
                    }
                    let low = attr(form, "minLength").unwrap_or("10").parse::<u8>().ok()?;
                    let high = attr(form, "maxLength").unwrap_or("90").parse::<u8>().ok()?;
                    if low > high || high > 100 {
                        return None;
                    }
                    (
                        Condition::DataBar,
                        Paint::Bar {
                            color: a,
                            low: f32::from(low) / 100.,
                            high: f32::from(high) / 100.,
                        },
                    )
                } else {
                    (
                        Condition::ColorScale,
                        Paint::Scale(a, color(colors.next()?)?),
                    )
                }
            }
            _ => return None,
        };
        Some(Self {
            priority,
            condition,
            paint,
        })
    }
    fn serialize(&self, palette: Palette) -> Result<String> {
        let priority = self.priority;
        let points = r#"<cfvo type="min"/><cfvo type="max"/>"#;
        Ok(match self.paint {
            Paint::Bar { color, .. } => format!(
                r#"<cfRule type="dataBar" priority="{priority}"><dataBar minLength="0" maxLength="100">{points}<color rgb="FF{color:06X}"/></dataBar></cfRule>"#
            ),
            Paint::Scale(a, b) => format!(
                r#"<cfRule type="colorScale" priority="{priority}"><colorScale>{points}<color rgb="FF{a:06X}"/><color rgb="FF{b:06X}"/></colorScale></cfRule>"#
            ),
            Paint::New(accent) => {
                let id = palette.0[accent as usize];
                let attrs = format!(r#"dxfId="{id}" priority="{priority}""#);
                match self.condition {
                    Condition::Value(c, a, b) => {
                        let op = OPS
                            .iter()
                            .find(|(k, _)| *k == c)
                            .context("条件格式比较类型无效")?
                            .1;
                        let extra = if c.interval() {
                            format!("<formula>{b}</formula>")
                        } else {
                            String::new()
                        };
                        format!(
                            r#"<cfRule type="cellIs" {attrs} operator="{op}"><formula>{a}</formula>{extra}</cfRule>"#
                        )
                    }
                    Condition::Duplicate => format!(r#"<cfRule type="duplicateValues" {attrs}/>"#),
                    Condition::Unique => format!(r#"<cfRule type="uniqueValues" {attrs}/>"#),
                    _ => bail!("条件格式类型无效"),
                }
            }
            Paint::Existing(_) => bail!("无法重建外部条件格式"),
        })
    }
}

impl Rules {
    pub(in crate::office::sheet) fn read(root: Node) -> Self {
        let mut result = Self::default();
        let mut total = 0;
        let mut parse = |text: Option<&str>| -> Option<Vec<Area>> {
            let mut areas = Vec::new();
            for token in text?.split_whitespace() {
                total += 1;
                if total > LIMIT {
                    return None;
                }
                areas.push(area(token)?);
            }
            (!areas.is_empty()).then_some(areas)
        };
        let mut count = 0;
        for (i, group) in root
            .children()
            .filter(|&n| tag(n, "conditionalFormatting"))
            .enumerate()
        {
            let Some(areas) = parse(attr(group, "sqref")) else {
                result.blocked = true;
                break;
            };
            let mut unsupported = matches!(attr(group, "pivot"), Some("true" | "1"));
            let mut rules = Vec::new();
            for n in group.children().filter(Node::is_element) {
                count += 1;
                if count > LIMIT {
                    result.blocked = true;
                    break;
                }
                result.highest_id = result.highest_id.max(
                    attr(n, "priority")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0),
                );
                if let Some(rule) = Rule::parse(n) {
                    rules.push(rule);
                } else {
                    unsupported = true;
                }
            }
            unsupported |= rules.is_empty();
            result.groups.push(Group {
                areas,
                rules,
                original: Some(i),
                trimmed: false,
                unsupported,
            });
            if result.blocked {
                break;
            }
        }
        if let Some(extensions) = child(root, "extLst") {
            for group in extensions
                .descendants()
                .filter(|&n| tag(n, "conditionalFormatting"))
            {
                if let Some(regions) = parse(child(group, "sqref").and_then(|c| c.text())) {
                    result.protected.extend(regions);
                } else {
                    result.blocked = true;
                    break;
                }
            }
        }
        result
    }
}

impl Sheet {
    pub(in crate::office::sheet) fn conditional_edits(
        &self,
        root: Node,
        data: Node,
        ids: Palette,
    ) -> Result<Vec<(Range<usize>, String)>> {
        let Some(rules) = &self.conditional else {
            return Ok(Vec::new());
        };
        let refs = |g: &Group| {
            g.areas
                .iter()
                .copied()
                .map(reference)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut edits = Vec::new();
        let mut groups = rules.groups.iter().peekable();
        for (i, n) in root
            .children()
            .filter(|&n| tag(n, "conditionalFormatting"))
            .enumerate()
        {
            let Some(g) = groups.next_if(|g| g.original == Some(i)) else {
                edits.push((n.range(), String::new()));
                continue;
            };
            if g.trimmed {
                let range = n
                    .attribute_node("sqref")
                    .context("条件格式缺少有效区域")?
                    .range_value();
                edits.push((range, refs(g)));
            }
        }
        let ns = esc(root.tag_name().namespace().unwrap_or(NS));
        let mut extra = String::new();
        for group in groups {
            ensure!(
                group.original.is_none(),
                "源条件格式顺序已变化，无法安全保存"
            );
            let span = refs(group);
            let rule = group
                .rules
                .first()
                .context("规则内容为空")?
                .serialize(ids)?;
            extra.push_str(&format!(r#"<conditionalFormatting xmlns="{ns}" sqref="{span}">{rule}</conditionalFormatting>"#));
        }
        if !extra.is_empty() {
            let at = root
                .children()
                .rfind(|n| {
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
                            | "mergeCells"
                            | "phoneticPr"
                            | "conditionalFormatting"
                    )
                })
                .unwrap_or(data)
                .range()
                .end;
            edits.push((at..at, extra));
        }
        Ok(edits)
    }
}
