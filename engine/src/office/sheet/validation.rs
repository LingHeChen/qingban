//! Native worksheet validation. Edits subtract rectangles from the old sqref
//! without expanding every row, or rebuilding unrelated native rule markup.
use super::*;
type Area = (Coord, Coord);
const MAX_REGIONS: usize = 65534;
const MAX_SOURCE: usize = 2048;

#[derive(Clone, Debug, PartialEq)]
pub enum ValidationKind {
    List(Vec<String>),
    Source(Coord, Coord),
    Whole(f64, f64),
    Decimal(f64, f64),
    Length(usize, usize),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Validation {
    pub kind: ValidationKind,
    pub allow_blank: bool,
    pub strict: bool,
    pub dropdown: bool,
    pub prompt: String,
    pub error: String,
}
#[derive(Clone)]
struct Rule {
    areas: Vec<Area>,
    validation: Option<Validation>,
    original: Option<usize>,
    trimmed: bool,
}
#[derive(Clone, Default)]
pub(super) struct Rules {
    entries: Vec<Rule>,
    extensions: Vec<Area>,
    blocked: bool,
}
// A paste/fill is evaluated against one pre-edit snapshot. Avoid re-reading a
// paged source column for every destination row.
#[derive(Default)]
pub(super) struct Batch {
    sources: std::collections::BTreeMap<Area, BTreeSet<String>>,
    bytes: usize,
}
pub(super) fn area(s: &str) -> Option<Area> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let r = (parse_address(a)?, parse_address(b)?);
    valid(r).then_some(r)
}
pub(super) fn valid((lo, hi): Area) -> bool {
    lo.0 <= hi.0 && lo.1 <= hi.1 && hi.0 < ROWS && hi.1 < COLS
}
pub(super) fn overlaps((a, b): Area, (x, y): Area) -> bool {
    a.0 <= y.0 && x.0 <= b.0 && a.1 <= y.1 && x.1 <= b.1
}
pub(super) fn remove((a, b): Area, (x, y): Area, out: &mut Vec<Area>) {
    if !overlaps((a, b), (x, y)) {
        out.push((a, b));
        return;
    }
    if a.0 < x.0 {
        out.push((a, (x.0 - 1, b.1)))
    }
    if b.0 > y.0 {
        out.push(((y.0 + 1, a.1), b))
    }
    let first = a.0.max(x.0);
    let last = b.0.min(y.0);
    if a.1 < x.1 {
        out.push(((first, a.1), (last, x.1 - 1)))
    }
    if b.1 > y.1 {
        out.push(((first, y.1 + 1), (last, b.1)))
    }
}
pub(super) fn subtract(areas: &mut Vec<Area>, cuts: &[Area]) -> Result<bool> {
    let mut changed = false;
    for &cut in cuts {
        if !areas.iter().any(|&rect| overlaps(rect, cut)) {
            continue;
        }
        let mut next = Vec::with_capacity(areas.len());
        for &rect in areas.iter() {
            remove(rect, cut, &mut next)
        }
        ensure!(next.len() <= MAX_REGIONS, "拆分的验证区域过多，请缩小选区");
        *areas = next;
        changed = true;
    }
    Ok(changed)
}
pub(super) fn reference((a, b): Area) -> String {
    if a == b {
        address(a)
    } else {
        format!("{}:{}", address(a), address(b))
    }
}
fn absolute((r, c): Coord) -> String {
    format!("{}{}{}{}", '$', column(c), '$', r + 1)
}
fn truth(rule: Node, key: &str) -> bool {
    matches!(attr(rule, key), Some("1" | "true"))
}
fn checked(s: &str, limit: usize) -> bool {
    !s.chars().any(char::is_control) && s.encode_utf16().count() <= limit
}
impl ValidationKind {
    pub fn list(&self) -> bool {
        matches!(self, Self::List(_) | Self::Source(..))
    }
    pub fn source(text: &str) -> Result<Self> {
        let (a, b) = area(text.trim().trim_start_matches('='))
            .context("请输入本表单列或单行区域，如 D2:D20")?;
        let kind = Self::Source(a, b);
        kind.validate()?;
        Ok(kind)
    }
    fn validate(&self) -> Result<()> {
        use ValidationKind::*;
        match self {
            List(options) => {
                ensure!(
                    !options.is_empty()
                        && options.iter().all(|s| !s.trim().is_empty()
                            && !s.contains([',', '"'])
                            && checked(s, 255)),
                    "选项不能为空，也不能含英文逗号、双引号或换行"
                );
                ensure!(
                    options.join(",").encode_utf16().count() <= 255,
                    "选项合计超过 255 个字符，请改用本表区域"
                );
            }
            Source(a, b) => {
                ensure!(
                    valid((*a, *b))
                        && (a.0 == b.0 || a.1 == b.1)
                        && b.0 - a.0 + b.1 - a.1 < MAX_SOURCE,
                    "来源需为本表单行或单列，最多 {MAX_SOURCE} 个单元格"
                );
            }
            Whole(a, b) | Decimal(a, b) => {
                ensure!(
                    a.is_finite() && b.is_finite() && a <= b,
                    "请输入有效的最小值和最大值"
                );
                if matches!(self, Whole(..)) {
                    ensure!(a.fract() == 0. && b.fract() == 0., "上下限需填写整数")
                }
            }
            Length(a, b) => ensure!(a <= b && *b <= 32767, "长度范围应在 0 至 32767 之间"),
        }
        Ok(())
    }
    pub fn description(&self) -> String {
        match self {
            Self::List(options) => format!("请从 {} 个选项中选择", options.len()),
            Self::Source(a, b) => format!("请从 {} 中选择", reference((*a, *b))),
            Self::Whole(a, b) => format!("请输入 {a} 至 {b} 之间的整数"),
            Self::Decimal(a, b) => format!("请输入 {a} 至 {b} 之间的数值"),
            Self::Length(a, b) => format!("请输入 {a} 至 {b} 个字符"),
        }
    }
    fn read(n: Node) -> Option<Self> {
        let first = child(n, "formula1")?.text()?.trim();
        let second = child(n, "formula2").and_then(|f| f.text()).map(str::trim);
        let kind = match attr(n, "type")? {
            "list" if first.starts_with('"') && first.ends_with('"') && first.len() >= 2 => {
                Self::List(
                    first[1..first.len() - 1]
                        .split(',')
                        .map(str::to_owned)
                        .collect(),
                )
            }
            "list" => {
                let kind = Self::source(first).ok()?;
                if !first.split(':').all(|s| s.matches('$').count() == 2) {
                    return None;
                }
                kind
            }
            "whole" => Self::Whole(first.parse().ok()?, second?.parse().ok()?),
            "decimal" => Self::Decimal(first.parse().ok()?, second?.parse().ok()?),
            "textLength" => Self::Length(first.parse().ok()?, second?.parse().ok()?),
            _ => return None,
        };
        kind.validate().ok()?;
        Some(kind)
    }
}
impl Validation {
    pub fn new(kind: ValidationKind) -> Self {
        Self {
            kind,
            allow_blank: true,
            strict: true,
            dropdown: true,
            prompt: String::new(),
            error: String::new(),
        }
    }
    fn read(n: Node) -> Option<Self> {
        if attr(n, "operator").is_some_and(|s| s != "between")
            || n.children()
                .filter(Node::is_element)
                .any(|c| !matches!(c.tag_name().name(), "formula1" | "formula2"))
        {
            return None;
        }
        let message = |flag, key| {
            if truth(n, flag) {
                attr(n, key).unwrap_or_default().to_owned()
            } else {
                String::new()
            }
        };
        Some(Self {
            kind: ValidationKind::read(n)?,
            allow_blank: truth(n, "allowBlank"),
            strict: truth(n, "showErrorMessage")
                && attr(n, "errorStyle").is_none_or(|s| s == "stop"),
            dropdown: !truth(n, "showDropDown"),
            prompt: message("showInputMessage", "prompt"),
            error: message("showErrorMessage", "error"),
        })
    }
    fn xml(&self, prefix: &str, refs: &str) -> String {
        use ValidationKind::*;
        let (kind, first, second) = match &self.kind {
            List(items) => ("list", format!("\"{}\"", items.join(",")), None),
            Source(a, b) => ("list", format!("{}:{}", absolute(*a), absolute(*b)), None),
            Whole(a, b) => ("whole", a.to_string(), Some(b.to_string())),
            Decimal(a, b) => ("decimal", a.to_string(), Some(b.to_string())),
            Length(a, b) => ("textLength", a.to_string(), Some(b.to_string())),
        };
        let mut attrs = format!(
            r#"type="{kind}" allowBlank="{}" showErrorMessage="{}" sqref="{refs}""#,
            self.allow_blank as u8, self.strict as u8
        );
        if !self.prompt.is_empty() {
            attrs.push_str(&format!(
                r#" showInputMessage="1" prompt="{}""#,
                esc(&self.prompt)
            ))
        }
        if !self.error.is_empty() {
            attrs.push_str(&format!(r#" error="{}""#, esc(&self.error)))
        }
        if self.kind.list() && !self.dropdown {
            attrs.push_str(r#" showDropDown="1""#)
        }
        let end = second.map_or_else(String::new, |v| {
            format!("<{prefix}formula2>{v}</{prefix}formula2>")
        });
        format!(
            "<{prefix}dataValidation {attrs}><{prefix}formula1>{}</{prefix}formula1>{end}</{prefix}dataValidation>",
            esc(&first)
        )
    }
}

impl Rules {
    pub(super) fn read(root: Node) -> Self {
        let mut rules = Self::default();
        let mut total = 0;
        let mut parse = |value: Option<&str>| -> Option<Vec<Area>> {
            let mut result = vec![];
            for token in value?.split_whitespace() {
                total += 1;
                if total > MAX_REGIONS {
                    return None;
                }
                result.push(area(token)?);
            }
            (!result.is_empty()).then_some(result)
        };
        let mut groups = root.children().filter(|n| tag(*n, "dataValidations"));
        if let Some(group) = groups.next() {
            rules.blocked = groups.next().is_some();
            for (idx, n) in group
                .children()
                .filter(|c| tag(*c, "dataValidation"))
                .enumerate()
            {
                let Some(areas) = parse(attr(n, "sqref")) else {
                    rules.blocked = true;
                    break;
                };
                rules.entries.push(Rule {
                    areas,
                    validation: Validation::read(n),
                    original: Some(idx),
                    trimmed: false,
                });
            }
        }
        if let Some(ext) = child(root, "extLst") {
            for n in ext.descendants().filter(|c| tag(*c, "dataValidation")) {
                let Some(areas) = parse(desc(n, "sqref").and_then(|s| s.text())) else {
                    rules.blocked = true;
                    break;
                };
                rules.extensions.extend(areas);
            }
        }
        rules
    }
    fn get(&self, at: Coord) -> Option<&Rule> {
        self.entries
            .iter()
            .find(|rule| rule.areas.iter().any(|&r| overlaps(r, (at, at))))
    }
    fn check(&self, areas: &[Area]) -> Result<()> {
        let hit = |ranges: &[Area]| {
            ranges
                .iter()
                .any(|&r| areas.iter().any(|&a| overlaps(a, r)))
        };
        ensure!(!self.blocked, "原表含无法识别的验证区域，已保留原规则");
        ensure!(
            !hit(&self.extensions)
                && !self
                    .entries
                    .iter()
                    .any(|e| e.validation.is_none() && hit(&e.areas)),
            "选区含自定义公式或扩展验证，已保留原规则"
        );
        Ok(())
    }
}

impl Sheet {
    fn validation_rules(&self) -> &Rules {
        self.validations
            .as_deref()
            .unwrap_or_else(|| &self.layout().validations)
    }
    pub fn validation(&self, at: Coord) -> Option<&Validation> {
        self.validation_rules().get(at)?.validation.as_ref()
    }
    pub fn check_validation_areas(&self, areas: &[Area]) -> Result<()> {
        ensure!(
            !self.is_csv() && !self.chart_sheet(),
            "仅 XLSX 工作表支持数据验证"
        );
        ensure!(!self.readonly(), "工作表只读，无法修改验证规则");
        ensure!(
            !areas.is_empty() && areas.len() <= 64 && areas.iter().all(|&r| valid(r)),
            "请选择有效的单元格区域"
        );
        self.validation_rules().check(areas)
    }
    pub fn set_validation(&mut self, areas: &[Area], setting: Option<Validation>) -> Result<bool> {
        self.check_validation_areas(areas)?;
        if let Some(setting) = &setting {
            setting.kind.validate()?;
            ensure!(
                checked(&setting.prompt, 255) && checked(&setting.error, 225),
                "输入提示和错误提示请分别限制在 255 和 225 个字符内，不支持换行"
            );
            if let ValidationKind::Source(a, b) = setting.kind {
                ensure!(
                    !areas.iter().any(|&r| overlaps(r, (a, b))),
                    "下拉来源不能与设置区域重叠"
                );
            }
        }
        let mut spans = vec![];
        for &a in areas {
            let mut next = vec![a];
            subtract(&mut next, &spans)?;
            spans.extend(next);
        }
        let mut rules = self.validation_rules().clone();
        let mut changed = false;
        for old in &mut rules.entries {
            if subtract(&mut old.areas, &spans)? {
                changed = true;
                old.trimmed = true;
            }
        }
        rules.entries.retain(|e| !e.areas.is_empty());
        if let Some(v) = setting {
            changed = true;
            rules.entries.push(Rule {
                areas: spans,
                validation: Some(v),
                original: None,
                trimmed: false,
            });
        }
        if changed {
            ensure!(
                rules.entries.iter().map(|r| r.areas.len()).sum::<usize>() <= MAX_REGIONS,
                "验证区域过多，请分批操作"
            );
            self.validations = Some(Arc::new(rules));
        }
        Ok(changed)
    }
    fn source_options(&self, a: Coord, b: Coord) -> Result<Vec<String>> {
        let mut options = vec![];
        let mut seen = BTreeSet::new();
        let mut bytes = 0;
        for r in a.0..=b.0 {
            for c in a.1..=b.1 {
                let value = if self.is_formula((r, c)) {
                    self.cached((r, c))
                        .context("来源含无缓存公式，请先填入列表值")?
                } else {
                    self.literal_text((r, c))
                };
                if value.is_empty() {
                    continue;
                }
                bytes += value.len();
                ensure!(bytes <= 1024 * 1024, "下拉列表内容过多，请缩小来源区域");
                if seen.insert(value.to_string()) {
                    options.push(value.into_owned());
                }
            }
        }
        ensure!(self.load_error().is_none(), "下拉来源读取失败");
        Ok(options)
    }
    pub fn validation_options(&self, at: Coord) -> Result<Vec<String>> {
        match self.validation(at).map(|v| &v.kind) {
            Some(ValidationKind::List(values)) => Ok(values.clone()),
            Some(ValidationKind::Source(a, b)) => self.source_options(*a, *b),
            _ => bail!("当前单元格没有下拉列表"),
        }
    }
    pub fn validate_input(&self, at: Coord, raw: &str) -> Result<()> {
        self.validate_batch(at, raw, &mut Batch::default())
    }
    pub(super) fn validate_batch(&self, at: Coord, raw: &str, batch: &mut Batch) -> Result<()> {
        use ValidationKind::*;
        let Some(v) = self.validation(at).filter(|v| v.strict) else {
            return Ok(());
        };
        let text = raw.strip_prefix('\'').unwrap_or(raw);
        let passed = if text.is_empty() {
            v.allow_blank
        } else if raw.starts_with('=') && raw.len() > 1 {
            false
        } else {
            match &v.kind {
                List(options) => options.iter().any(|item| item.eq_ignore_ascii_case(text)),
                Source(a, b) => {
                    use std::collections::btree_map::Entry;
                    let source = match batch.sources.entry((*a, *b)) {
                        Entry::Occupied(entry) => entry.into_mut(),
                        Entry::Vacant(entry) => {
                            let values = self.source_options(*a, *b)?;
                            batch.bytes += values.iter().map(|s| s.len() + 48).sum::<usize>();
                            ensure!(
                                batch.bytes <= 8 * 1024 * 1024,
                                "验证列表内容过多，请分批操作"
                            );
                            entry.insert(
                                values
                                    .into_iter()
                                    .map(|mut s| {
                                        s.make_ascii_lowercase();
                                        s
                                    })
                                    .collect(),
                            )
                        }
                    };
                    source.contains(&text.to_ascii_lowercase())
                }
                Whole(a, b) | Decimal(a, b) => text.parse::<f64>().is_ok_and(|n| {
                    n >= *a && n <= *b && (matches!(v.kind, Decimal(..)) || n.fract() == 0.)
                }),
                Length(a, b) => (*a..=*b).contains(&text.chars().count()),
            }
        };
        if !passed {
            let message = if !v.error.is_empty() {
                v.error.clone()
            } else if text.is_empty() {
                "不允许空值".into()
            } else {
                v.kind.description()
            };
            bail!("{} · {message}", address(at))
        }
        Ok(())
    }
    pub fn pick_validation(&mut self, at: Coord, value: &str) -> Result<bool> {
        ensure!(
            self.validation_options(at)?.iter().any(|s| s == value),
            "选项已更新，请重新选择"
        );
        let text = if value.starts_with(['=', '\'']) {
            format!("'{value}")
        } else {
            value.to_string()
        };
        Ok(self.set_checked(at, text))
    }
}
impl Sheet {
    pub(super) fn validation_edit(
        &self,
        root: Node,
        data: Node,
    ) -> Result<Option<(Range<usize>, String)>> {
        let Some(current) = &self.validations else {
            return Ok(None);
        };
        let source = child(root, "dataValidations");
        let count = current.entries.len();
        let prefix = qname(source.unwrap_or(root))
            .rsplit_once(':')
            .map_or_else(String::new, |(p, _)| format!("{p}:"));
        let mut entries = current.entries.iter().peekable();
        let mut body = String::new();
        let mut tail = String::new();
        let refs = |rule: &Rule| {
            rule.areas
                .iter()
                .copied()
                .map(reference)
                .collect::<Vec<_>>()
                .join(" ")
        };
        if let Some(group) = source {
            let mut i = 0;
            for node in group.children() {
                if !tag(node, "dataValidation") {
                    tail.push_str(raw(node));
                    continue;
                }
                let index = i;
                i += 1;
                let Some(rule) = entries.next_if(|e| e.original == Some(index)) else {
                    continue;
                };
                if !rule.trimmed {
                    body.push_str(raw(node));
                } else {
                    let span = node
                        .attribute_node("sqref")
                        .context("源验证区域缺失")?
                        .range_value();
                    let start = node.range().start;
                    body.push_str(&patch(
                        raw(node),
                        vec![(span.start - start..span.end - start, refs(rule))],
                    )?);
                }
            }
        }
        for rule in entries {
            ensure!(
                rule.original.is_none(),
                "源数据验证顺序已变化，无法安全保存"
            );
            body.push_str(
                &rule
                    .validation
                    .as_ref()
                    .context("缺少验证规则")?
                    .xml(&prefix, &refs(rule)),
            );
        }
        if let Some(group) = source {
            if count == 0 && tail.trim().is_empty() {
                return Ok(Some((group.range(), String::new())));
            }
            let open = replace_attrs(group, &[("count", count.to_string())]);
            return Ok(Some((
                group.range(),
                format!("{open}>{body}{tail}</{}>", qname(group)),
            )));
        }
        if count == 0 {
            return Ok(None);
        }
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
                        | "mergeCells"
                        | "phoneticPr"
                        | "conditionalFormatting"
                )
            })
            .last()
            .unwrap_or(data)
            .range()
            .end;
        Ok(Some((
            at..at,
            format!(r#"<{prefix}dataValidations count="{count}">{body}</{prefix}dataValidations>"#),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PATH: &str = "xl/worksheets/sheet1.xml";
    fn fixture(xml: &str, paged: bool) -> Result<Book> {
        let pkg = Package::new(include_bytes!("../../../assets/blank.xlsx").to_vec())?;
        let base = pkg.xml(PATH)?.replace("<sheetData></sheetData>", xml);
        let source = Package::new(pkg.save(Changes::from([(PATH.into(), base.into_bytes())]))?)?;
        let mut book = Book::read_directory(source, &LoadProgress::default())?;
        if paged {
            let backing = Arc::get_mut(&mut book.sheets[0].base).unwrap();
            backing.pending.as_mut().unwrap().paged = true;
        }
        book.sheets[0].finish_index(&AtomicBool::new(false))?;
        assert_eq!(book.sheets[0].data().paged.is_some(), paged);
        Ok(book)
    }
    #[test]
    fn validation_preserves_unrelated_rules_and_splits_a_large_range_on_both_writers() -> Result<()>
    {
        let custom = r#"<dataValidation type="custom" sqref="F1:F90"><formula1>ISNUMBER(F1)</formula1></dataValidation>"#;
        let source = format!(
            r#"<sheetData><row r="1"><c r="A1"><v>7</v></c></row></sheetData><dataValidations count="2">{custom}<dataValidation type="list" showErrorMessage="1" allowBlank="1" errorTitle="原有标题" sqref="B2:D1048576"><formula1>"待办,通过"</formula1></dataValidation></dataValidations>"#
        );
        for paged in [false, true] {
            let mut book = fixture(&source, paged)?;
            let sh = &mut book.sheets[0];
            assert!(sh.set_validation(&[((0, 5), (0, 6))], None).is_err());
            assert!(sh.set_validation(&[((4, 2), (9, 2))], None)?);
            assert!(sh.validation((4, 2)).is_none());
            assert!(sh.validation((4, 1)).is_some());
            assert!(sh.validation((ROWS - 1, 3)).is_some());
            assert!(!sh.set((1, 1), "已归档".into()));
            assert!(sh.pick_validation((1, 1), "通过")?);
            let mut changed = Validation::new(ValidationKind::Whole(1., 9.));
            changed.prompt = "填写 1 至 9".into();
            changed.error = "整数 & 范围".into();
            sh.set_validation(&[((5, 2), (8, 2)), ((1, 7), (2, 7))], Some(changed.clone()))?;
            assert!(sh.paste((5, 2), "5\n8.5").is_err());
            assert_eq!(sh.input((5, 2)), "");
            let pkg = Package::new(book.bytes()?)?;
            let xml = pkg.xml(PATH)?;
            assert!(xml.contains(custom));
            assert!(xml.contains(r#"errorTitle="原有标题""#));
            assert!(xml.contains(r#"<dataValidations count="3">"#));
            let out = Book::read(pkg)?;
            let sheet = &out.sheets[0];
            assert_eq!(sheet.input((0, 0)), "7");
            assert_eq!(sheet.input((1, 1)), "通过");
            assert_eq!(sheet.validation((7, 2)), Some(&changed));
            assert_eq!(sheet.validation((2, 7)), Some(&changed));
            assert!(sheet.validation((9, 2)).is_none());
        }
        Ok(())
    }
    #[test]
    fn validation_sources_and_literal_options_never_become_formulas() -> Result<()> {
        let mut book = fixture("<sheetData/>", false)?;
        let sh = &mut book.sheets[0];
        sh.set((0, 2), "'=1+2".into());
        sh.set((1, 2), "研发".into());
        let choice = Validation::new(ValidationKind::source("C1:C2")?);
        sh.set_validation(&[((0, 0), (ROWS - 1, 0))], Some(choice.clone()))?;
        sh.pick_validation((0, 0), "=1+2")?;
        assert!(!sh.is_formula((0, 0)));
        let saved = Book::read(Package::new(book.bytes()?)?)?;
        let sh = &saved.sheets[0];
        assert_eq!(sh.validation((123, 0)), Some(&choice));
        assert_eq!(sh.validation_options((0, 0))?, ["=1+2", "研发"]);
        assert!(!sh.is_formula((0, 0)));
        Ok(())
    }
}
