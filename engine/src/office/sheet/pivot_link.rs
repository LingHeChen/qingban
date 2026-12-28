//! A refreshable result is still a normal worksheet. The only link lives in
//! a sheet-local, hidden defined name; no pivot cache or cell data is embedded.
use super::*;
use query::{Aggregate, Pivot, PivotSort};
use std::fmt::Write as _;

const NAME: &str = "_Qingban_Pivot_v1";
const VERSION: &str = "qingban.pivot/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PivotLink {
    pub spec: Pivot,
    pub last: Coord,
    pub digest: [u8; 32],
}

impl Sheet {
    pub fn pivot_link(&self) -> Option<PivotLink> {
        self.pivot.as_deref().copied()
    }
    pub(super) fn set_pivot_link(&mut self, link: PivotLink) {
        if self.pivot_link() != Some(link) {
            self.pivot = Some(Arc::new(link));
            self.pivot_dirty = true;
        }
    }
}

fn absolute((r, c): Coord) -> String {
    format!("${}${}", column(c), r + 1)
}
fn cell(value: &str) -> Option<Coord> {
    let coord = parse_address(value)?;
    absolute(coord).eq_ignore_ascii_case(value).then_some(coord)
}
fn area(value: &str) -> Option<(Coord, Coord)> {
    let (a, b) = value.split_once(':')?;
    Some((cell(a)?, cell(b)?))
}

impl PivotLink {
    fn valid(self, result: usize) -> bool {
        let s = self.spec;
        let ((top, left), (bottom, right)) = s.range;
        let columns = left..=right;
        let (rows, cols) = self.last;
        s.sheet != result
            && top < ROWS
            && top + usize::from(s.header) <= bottom
            && bottom < ROWS
            && right < COLS
            && columns.contains(&s.group)
            && columns.contains(&s.value)
            && s.split.is_none_or(|c| columns.contains(&c) && c != s.group)
            && rows > usize::from(s.totals)
            && rows < ROWS
            && cols > usize::from(s.totals && s.split.is_some())
            && cols < COLS
            && (s.split.is_some() || cols == 1)
            && (rows + 1)
                .checked_mul(cols + 1)
                .is_some_and(|size| size <= 250_000)
    }

    /// Each field is a separate absolute range, so Excel and the ordinary
    /// reference shifter can move columns without rewriting the options.
    fn formula(self, name: &str) -> String {
        let s = self.spec;
        let ((top, left), (bottom, right)) = s.range;
        let quoted = name.replace('\'', "''");
        let cols = |a, b| {
            format!(
                "'{quoted}'!{}:{}",
                absolute((top, a)),
                absolute((bottom, b))
            )
        };
        let mut text = cols(left, right);
        for col in [Some(s.group), Some(s.value), s.split]
            .into_iter()
            .flatten()
        {
            text.push(',');
            text.push_str(&cols(col, col));
        }
        text
    }
    fn comment(self) -> String {
        use Aggregate::*;
        use PivotSort::*;
        let s = self.spec;
        let op = match s.aggregate {
            Sum => "sum",
            Mean => "mean",
            Count => "count",
            CountNumbers => "numbers",
            Min => "min",
            Max => "max",
        };
        let order = match s.sort {
            Name => "name",
            Ascending => "asc",
            Descending => "desc",
        };
        let flags = u8::from(s.header)
            | (u8::from(s.skip_blank) << 1)
            | (u8::from(s.totals) << 2)
            | (u8::from(s.split.is_some()) << 3);
        let mut out = format!(
            "{VERSION}|{op}|{order}|{flags:x}|$A$1:{}|",
            absolute(self.last)
        );
        for byte in self.digest {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }
}

// A sheet name can contain a comma or '!', as well as doubled apostrophes.
fn qualifier(text: &str) -> Option<(&str, String)> {
    if let Some(name) = text.strip_prefix('\'') {
        let mut it = name.char_indices().peekable();
        while let Some((i, ch)) = it.next() {
            if ch == '\'' {
                if it.peek().is_some_and(|(_, c)| *c == '\'') {
                    it.next();
                } else {
                    return name[i + 1..]
                        .starts_with('!')
                        .then(|| (&text[..i + 3], name[..i].replace("''", "'")));
                }
            }
        }
        None
    } else {
        let (name, _) = text.split_once('!')?;
        name.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
            .then(|| (&text[..name.len() + 1], name.into()))
    }
}

pub(super) struct Record<'a> {
    pub result: usize,
    pub result_name: &'a str,
    pub source: &'a str,
    pub link: PivotLink,
}

impl Record<'_> {
    // Normal movement follows the ordinary A1 name rewriter. If a field, its
    // header, or the output rectangle itself is destroyed, drop just the link.
    pub(super) fn structural_edit(
        &self,
        n: Node,
        target: &str,
        action: Shift,
        at: usize,
        count: usize,
    ) -> Option<String> {
        let last = self.link.last;
        if self.result_name == target && at <= if action.row() { last.0 } else { last.1 } {
            return Some(String::new());
        }
        if self.source != target {
            return None;
        }
        let s = self.link.spec;
        let ((first, _), (end, _)) = s.range;
        let deleted = at..at + count;
        match action {
            Shift::DeleteCol
                if deleted.contains(&s.group)
                    || deleted.contains(&s.value)
                    || s.split.is_some_and(|i| deleted.contains(&i)) =>
            {
                Some(String::new())
            }
            Shift::DeleteRow
                if s.header && deleted.contains(&first)
                    || deleted.contains(&(first + usize::from(s.header)))
                        && deleted.contains(&end) =>
            {
                Some(String::new())
            }
            // A full Excel column normally remains A1:A1048576 on insertion
            // at the top. Here the original first row is the field header.
            Shift::InsertRow if at == 0 && first == 0 && end == ROWS - 1 && s.header => {
                let mut changed = self.link;
                changed.spec.range.0.0 = count;
                Some(wrap(n, &esc(&changed.formula(self.source))))
            }
            _ => None,
        }
    }
}

fn decode<'a>(
    node: Node,
    result: usize,
    names: &[&'a str],
    map: &HashMap<String, Option<usize>>,
) -> Option<Record<'a>> {
    if node.attribute("name") != Some(NAME)
        || !matches!(node.attribute("hidden"), Some("1" | "true"))
        || !node.children().all(|n| n.is_text())
        || node.children().count() != 1
    {
        return None;
    }
    let comment = node.attribute("comment")?;
    if comment.len() > 180 {
        return None;
    }
    let mut fields = comment.split('|');
    if fields.next()? != VERSION {
        return None;
    }
    let aggregate = match fields.next()? {
        "sum" => Aggregate::Sum,
        "mean" => Aggregate::Mean,
        "count" => Aggregate::Count,
        "numbers" => Aggregate::CountNumbers,
        "min" => Aggregate::Min,
        "max" => Aggregate::Max,
        _ => return None,
    };
    let sort = match fields.next()? {
        "name" => PivotSort::Name,
        "asc" => PivotSort::Ascending,
        "desc" => PivotSort::Descending,
        _ => return None,
    };
    let bits = fields.next()?;
    if bits.len() != 1 {
        return None;
    }
    let flags = u8::from_str_radix(bits, 16).ok()?;
    let ((0, 0), last) = area(fields.next()?)? else {
        return None;
    };
    let hex = fields.next()?;
    if fields.next().is_some() || hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut digest = [0u8; 32];
    for (i, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    let text = node.text()?.trim();
    if text.len() > 1024 {
        return None;
    }
    let text = text.strip_prefix('=').unwrap_or(text);
    let (prefix, raw_name) = qualifier(text)?;
    let sheet = (*map.get(&raw_name.to_lowercase())?)?;
    let separator = format!(",{prefix}");
    let mut parts = text.strip_prefix(prefix)?.split(&separator);
    let range = area(parts.next()?)?;
    let mut col = || {
        let ((r, c), (end, right)) = area(parts.next()?)?;
        (c == right && r == range.0.0 && end == range.1.0).then_some(c)
    };
    let spec = Pivot {
        sheet,
        range,
        aggregate,
        sort,
        group: col()?,
        value: col()?,
        split: if flags & 8 != 0 { Some(col()?) } else { None },
        header: flags & 1 != 0,
        skip_blank: flags & 2 != 0,
        totals: flags & 4 != 0,
    };
    let link = PivotLink { spec, last, digest };
    if parts.next().is_some() || !link.valid(result) {
        return None;
    }
    Some(Record {
        result,
        result_name: names.get(result)?,
        source: names[sheet],
        link,
    })
}

fn named(n: Node) -> bool {
    tag(n, "definedName")
        && n.attribute("name")
            .is_some_and(|name| name.eq_ignore_ascii_case(NAME))
}

/// Keyed by node offset, so removal can only affect the exact, verified name.
pub(super) fn records<'a>(root: Node<'a, 'a>) -> HashMap<usize, Record<'a>> {
    let Some(container) = child(root, "definedNames") else {
        return HashMap::new();
    };
    if !container.children().any(named) {
        return HashMap::new();
    }
    let names: Vec<_> = child(root, "sheets")
        .into_iter()
        .flat_map(|list| list.children())
        .filter(|&n| tag(n, "sheet"))
        .map(|n| n.attribute("name").unwrap_or_default())
        .collect();
    let mut lookup = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        lookup
            .entry(name.to_lowercase())
            .and_modify(|v| *v = None)
            .or_insert(Some(i));
    }
    let mut scoped = HashMap::new();
    for n in container.children().filter(|&n| named(n)) {
        if let Some(owner) = n
            .attribute("localSheetId")
            .and_then(|s| s.parse::<usize>().ok())
        {
            scoped
                .entry(owner)
                .and_modify(|v| *v = None)
                .or_insert(Some(n));
        }
    }
    scoped
        .into_iter()
        .filter_map(|(owner, node)| {
            let node = node?;
            Some((node.range().start, decode(node, owner, &names, &lookup)?))
        })
        .collect()
}

pub(super) fn read(root: Node, sheets: &mut [Sheet]) {
    for record in records(root).into_values() {
        if let Some(sheet) = sheets.get_mut(record.result) {
            sheet.pivot = Some(Arc::new(record.link));
        }
    }
}

pub(super) fn save(
    root: Node,
    sheets: &[Sheet],
    edits: &mut Vec<(Range<usize>, String)>,
) -> Result<()> {
    if !sheets.iter().any(|sh| sh.pivot_dirty) {
        return Ok(());
    }
    let names = child(root, "definedNames");
    let known = records(root);
    let mut existing = HashMap::new();
    for n in names
        .into_iter()
        .flat_map(|names| names.children())
        .filter(|&n| named(n))
    {
        if let Some(i) = n
            .attribute("localSheetId")
            .and_then(|v| v.parse::<usize>().ok())
            && sheets.get(i).is_some_and(|sh| sh.pivot_dirty)
        {
            ensure!(
                known.contains_key(&n.range().start),
                "工作表存在同名区域，无法安全保存透视链接"
            );
            existing.insert(i, n);
        }
    }
    let prefix = qname(names.unwrap_or(root))
        .rsplit_once(':')
        .map_or("", |(p, _)| p);
    let tag_name = |name: &str| {
        if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}:{name}")
        }
    };
    let tag = tag_name("definedName");
    let mut added = String::new();
    for (owner, sheet) in sheets.iter().enumerate().filter(|(_, s)| s.pivot_dirty) {
        let link = sheet.pivot_link().context("透视链接信息不完整")?;
        let source = sheets.get(link.spec.sheet).context("透视源工作表不存在")?;
        ensure!(
            link.valid(owner) && !source.name.is_empty(),
            "透视链接范围无效"
        );
        let text = esc(&link.formula(&source.name));
        let comment = link.comment();
        if let Some(&n) = existing.get(&owner) {
            let attrs = replace_attrs(n, &[("comment", comment)]);
            edits.push((n.range(), format!("{attrs}>{text}</{}>", qname(n))));
        } else {
            write!(
                added,
                r#"<{tag} name="{NAME}" hidden="1" localSheetId="{owner}" comment="{comment}">{text}</{tag}>"#
            )?;
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    if let Some(n) = names {
        if raw(n).ends_with("/>") {
            edits.push((n.range(), wrap(n, &added)));
        } else {
            let at = n.range().start + raw(n).rfind("</").context("工作簿名称目录损坏")?;
            edits.push((at..at, added));
        }
    } else {
        let at = root
            .children()
            .rfind(|n| {
                matches!(
                    n.tag_name().name(),
                    "sheets" | "functionGroups" | "externalReferences"
                )
            })
            .context("缺少工作表目录")?
            .range()
            .end;
        let container = tag_name("definedNames");
        edits.push((at..at, format!("<{container}>{added}</{container}>")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Result<(Book, PivotLink)> {
        let mut b = Book::read(Package::new(
            include_bytes!("../../../assets/blank.xlsx").to_vec(),
        )?)?;
        for (at, value) in [
            ((0, 0), "标题"),
            ((0, 1), "类别"),
            ((0, 2), "地区"),
            ((0, 3), "金额"),
            ((2, 3), "19"),
        ] {
            assert!(b.sheets[0].set(at, value.into()));
        }
        let result = b.add_sheet();
        assert!(b.sheets[result].set((0, 0), "往期汇总".into()));
        assert!(b.sheets[result].set((3, 2), "419".into()));
        let link = PivotLink {
            spec: Pivot {
                sheet: 0,
                range: ((0, 0), (ROWS - 1, 3)),
                group: 1,
                split: Some(2),
                value: 3,
                header: true,
                aggregate: Aggregate::CountNumbers,
                sort: PivotSort::Descending,
                skip_blank: true,
                totals: true,
            },
            last: (3, 2),
            digest: [0xf3; 32],
        };
        b.sheets[result].set_pivot_link(link);
        Ok((b, link))
    }

    #[test]
    fn pivot_link_reopens_and_follows_renames_moves_and_column_edits() -> Result<()> {
        let (b, mut expected) = sample()?;
        let mut b = Book::read(Package::new(b.bytes()?)?)?;
        assert_eq!(b.sheets[1].pivot_link(), Some(expected));
        assert_eq!(b.sheets[1].edit_count(), 0);
        expected.spec.sort = PivotSort::Ascending;
        expected.digest = [55; 32];
        b.sheets[1].set_pivot_link(expected);
        assert_eq!(b.sheets[1].edit_count(), 1);
        let stop = AtomicBool::new(false);
        let b = b.change_sheet(0, SheetAction::Rename("O'Brien, ! & 页".into()), &stop)?;
        let b = b.change_sheet(1, SheetAction::Position(0), &stop)?;
        expected.spec.sheet = 1;
        assert_eq!(b.sheets[0].pivot_link(), Some(expected));
        let b = b.shifted(1, (0, 2), Shift::InsertCol)?;
        expected.spec.range.1.1 = 4;
        expected.spec.split = Some(3);
        expected.spec.value = 4;
        assert_eq!(b.sheets[0].pivot_link(), Some(expected));
        let b = b.shifted(1, (0, 0), Shift::InsertRow)?;
        expected.spec.range.0.0 = 1;
        assert_eq!(b.sheets[0].pivot_link(), Some(expected));
        let lost_field = b.shifted(1, (0, 1), Shift::DeleteCol)?;
        assert!(lost_field.sheets[0].pivot_link().is_none());
        let snapshot = b.change_sheet(1, SheetAction::Remove, &stop)?;
        assert_eq!(snapshot.sheets[0].input((3, 2)), "419");
        assert!(snapshot.sheets[0].pivot_link().is_none());
        Ok(())
    }

    #[test]
    fn pivot_link_unrecognized_or_foreign_names_are_never_consumed() -> Result<()> {
        let (b, link) = sample()?;
        let pkg = Package::new(b.bytes()?)?;
        let xml = pkg.xml(PART)?;
        let foreign = r#"<definedName name="KeepMe" hidden="1" localSheetId="1">'工作表 1'!$B$1:$D$5</definedName>"#;
        let xml = xml.replace("</definedNames>", &format!("{foreign}</definedNames>"));
        let workbook = |xml: &str| {
            Book::read(Package::new(pkg.save(Changes::from([(
                PART.to_owned(),
                xml.as_bytes().to_vec(),
            )]))?)?)
        };
        let mut invalid = workbook(&xml.replace(VERSION, "qingban.pivot/2"))?;
        assert!(invalid.sheets[1].pivot_link().is_none());
        assert_eq!(invalid.sheets[1].edit_count(), 0);
        assert!(Package::new(invalid.bytes()?)?.xml(PART)?.contains(foreign));
        invalid.sheets[1].set_pivot_link(link);
        assert!(invalid.bytes().is_err());
        let mut valid = workbook(&xml)?;
        let mut changed = link;
        changed.spec.split = None;
        changed.last.1 = 1;
        changed.spec.range.1.0 = 20;
        valid.sheets[1].set_pivot_link(changed);
        let saved = Package::new(valid.bytes()?)?;
        assert!(saved.xml(PART)?.contains(foreign));
        let updated = Book::read(saved)?;
        assert_eq!(updated.sheets[1].pivot_link(), Some(changed));
        assert!(
            updated
                .change_sheet(0, SheetAction::Remove, &AtomicBool::new(false))
                .is_err()
        );
        Ok(())
    }
}
