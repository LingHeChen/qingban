//! Physical pages, logical document order and embedded objects. Native-only
//! features stay in the inventory when the other format cannot represent them.
mod geometry;
mod pdf;
mod word;
use super::{
    visual::{self, Book, Summary},
    *,
};
use std::{
    collections::{BTreeMap, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
};

const MAX_ITEMS: usize = 80_000;

#[derive(PartialEq, Eq, PartialOrd, Ord, Debug, Clone, Copy)]
pub enum Category {
    Pages,
    Outline,
    Body,
    Tables,
    Graphics,
    Review,
    Objects,
    Properties,
}
impl Category {
    pub const ALL: [Self; 8] = [
        Self::Pages,
        Self::Outline,
        Self::Body,
        Self::Tables,
        Self::Graphics,
        Self::Review,
        Self::Objects,
        Self::Properties,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Pages => "页面与版式",
            Self::Outline => "章节与目录",
            Self::Body => "段落与列表",
            Self::Tables => "表格",
            Self::Graphics => "图片与图形",
            Self::Review => "批注与引用",
            Self::Objects => "链接与对象",
            Self::Properties => "文档属性",
        }
    }
}
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum Delta {
    Same,
    Added,
    Removed,
    Modified,
    Moved,
    Inventory,
}
impl Delta {
    pub fn label(self) -> &'static str {
        match self {
            Self::Same => "一致",
            Self::Added => "新增",
            Self::Removed => "删除",
            Self::Modified => "修改",
            Self::Moved => "移动",
            Self::Inventory => "清单",
        }
    }
    pub fn changed(self) -> bool {
        !matches!(self, Self::Same | Self::Inventory)
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub detail: String,
    pub page: Option<usize>,
    pub part: Option<usize>,
    key: u64,
    value: u64,
    // Character offsets are comparable only when the text itself is unchanged.
    boundaries: Option<u64>,
}
impl Entry {
    fn new(s: impl Into<String>) -> Self {
        let s = s.into();
        let value = fingerprint(&s);
        Self {
            detail: short(&s, 260),
            key: value,
            value,
            boundaries: None,
            page: None,
            part: None,
        }
    }
    fn key(mut self, key: impl Hash) -> Self {
        self.key = fingerprint(&key);
        self
    }
    fn value(mut self, value: impl Hash) -> Self {
        self.value = fingerprint(&value);
        self
    }
    fn at(mut self, page: usize, part: Option<usize>) -> Self {
        self.page = Some(page);
        self.part = part;
        self
    }
    pub fn location(&self) -> String {
        match (self.page, self.part) {
            (Some(n), Some(p)) => format!("第 {} 页 · 第 {} 段", n + 1, p + 1),
            (Some(n), _) => format!("第 {} 页", n + 1),
            _ => "全篇".into(),
        }
    }
}
#[derive(Debug)]
pub struct Row {
    pub category: Category,
    pub name: &'static str,
    pub delta: Delta,
    pub sides: [Option<Entry>; 2],
    pub inferred: bool,
}
impl Row {
    pub fn label(&self, side: usize) -> String {
        self.sides[side].as_ref().map_or_else(
            || "—".to_owned(),
            |e| format!("{}    {}", e.location(), e.detail),
        )
    }
}

#[derive(Default)]
struct Inventory {
    geometry: geometry::Geometry,
    groups: BTreeMap<(Category, &'static str), Vec<Entry>>,
    warnings: Vec<String>,
    n: usize,
    incomplete: bool,
}
impl Inventory {
    fn add(&mut self, category: Category, name: &'static str, item: Entry) {
        if self.n >= MAX_ITEMS {
            if self.n == MAX_ITEMS {
                self.partial("结构条目超过 8 万，已保留前 8 万项");
            }
            self.n += 1;
            return;
        }
        self.groups.entry((category, name)).or_default().push(item);
        self.n += 1;
    }
    fn partial(&mut self, reason: &str) {
        self.incomplete = true;
        if self.warnings.len() < 4 && !self.warnings.iter().any(|s| s == reason) {
            self.warnings.push(reason.into());
        }
    }
    fn from_book(book: &Book, stop: &AtomicBool, inspect: Vec<usize>) -> Result<Self> {
        let mut data = Inventory::default();
        data.geometry.want.extend(inspect.iter().copied());
        if matches!(book, Book::Word(_)) {
            for page in inspect {
                visual::check(stop)?;
                data.geometry.word(book, page, stop);
            }
        }
        let result = match book {
            Book::Word(w) => word::collect(w, &mut data, stop),
            Book::Pdf(p) => pdf::collect(p, &mut data, stop),
        };
        visual::check(stop)?;
        if let Err(e) = result {
            data.partial(&format!("部分原生结构无法读取，{e}"));
        }
        Ok(data)
    }
}

fn fingerprint<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}
fn short(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for (i, c) in s.chars().enumerate() {
        if i == n {
            out.push('…');
            break;
        }
        if c.is_whitespace() || c.is_control() {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

#[derive(Default, Debug)]
pub struct Report {
    pub rows: Vec<Row>,
    pub notes: Vec<String>,
    pub mixed: bool,
}
impl Report {
    pub fn changes(&self) -> usize {
        self.rows.iter().filter(|r| r.delta.changed()).count()
    }
    pub fn compare(books: &[Book; 2], pages: &[Summary], stop: &AtomicBool) -> Result<Self> {
        let mut report = Self {
            mixed: matches!(&books[0], Book::Pdf(_)) != matches!(&books[1], Book::Pdf(_)),
            ..Self::default()
        };
        if report.mixed {
            report
                .notes
                .push("跨格式按页面对应。单一格式特有的结构仅列入清单，不计作增删。".into());
        }
        let need = books.iter().any(|b| matches!(b, Book::Pdf(_)));
        for p in pages {
            visual::check(stop)?;
            report.physical(p, need);
        }
        let changed = |i: usize| {
            pages
                .iter()
                .filter(|p| need && !p.regions.is_empty())
                .filter_map(|p| p.pair.pages[i])
                .collect()
        };
        let mut a = Inventory::from_book(&books[0], stop, changed(0))?;
        let mut b = Inventory::from_book(&books[1], stop, changed(1))?;
        if need {
            geometry::compare(&mut report, books, pages, [&a.geometry, &b.geometry], stop)?;
        }
        for (name, data) in [("原稿", &a), ("修订稿", &b)] {
            report
                .notes
                .extend(data.warnings.iter().map(|s| format!("{name} · {s}")));
        }
        let mut groups: Vec<_> = a.groups.keys().chain(b.groups.keys()).copied().collect();
        groups.sort();
        groups.dedup();
        let remap: HashMap<_, _> = pages
            .iter()
            .filter_map(|s| Some((s.pair.pages[0]?, s.pair.pages[1]?)))
            .collect();
        for key in groups {
            visual::check(stop)?;
            let mut left = a.groups.remove(&key).unwrap_or_default();
            let right = b.groups.remove(&key).unwrap_or_default();
            let native_only = report.mixed
                && (left.is_empty()
                    || right.is_empty()
                    || !matches!(
                        key.1,
                        "外部链接" | "大纲" | "文档标题" | "主题" | "作者" | "关键词"
                    ));
            // Avoid phantom deletions for features missing from an unreadable
            // PDF object tree or a format with no such semantic information.
            if native_only {
                let n = left.len().max(right.len());
                let (mut l, mut r) = (left.into_iter(), right.into_iter());
                for _ in 0..n {
                    report.rows.push(Row {
                        category: key.0,
                        name: key.1,
                        delta: Delta::Inventory,
                        sides: [l.next(), r.next()],
                        inferred: false,
                    });
                }
            } else if key.1 == "旋转与裁切" {
                // A run of identical A4 boxes has no stable identity of its
                // own. Match the sheets first so an insertion in the middle
                // doesn't turn every subsequent box into a separate move.
                let mut by_page = [left, right].map(|v| {
                    v.into_iter()
                        .filter_map(|e| Some((e.page?, e)))
                        .collect::<HashMap<_, _>>()
                });
                for p in pages {
                    let sides = std::array::from_fn(|i| by_page[i].remove(&p.pair.pages[i]?));
                    let delta = match &sides {
                        [Some(a), Some(b)] if a.value == b.value => Delta::Same,
                        [Some(_), Some(_)] => Delta::Modified,
                        // The page itself has already been counted.
                        _ => Delta::Inventory,
                    };
                    report.rows.push(Row {
                        category: key.0,
                        name: key.1,
                        delta,
                        sides,
                        inferred: false,
                    });
                }
            } else {
                if matches!(books[0], Book::Pdf(_)) && !report.mixed && key.0 != Category::Outline {
                    left.sort_by_key(|e| e.page.map(|n| remap.get(&n).copied().unwrap_or(n)));
                }
                let start = report.rows.len();
                report.semantic(key, &left, &right, &remap, stop)?;
                if a.incomplete || b.incomplete {
                    for row in &mut report.rows[start..] {
                        if a.incomplete && row.delta == Delta::Added
                            || b.incomplete && row.delta == Delta::Removed
                        {
                            row.delta = Delta::Inventory;
                        }
                    }
                }
            }
        }
        report.rows.sort_by_key(|r| {
            let item = r.sides[1].as_ref().or(r.sides[0].as_ref());
            let page = item.and_then(|v| v.page);
            let paragraph = item
                .and_then(|v| v.part)
                .or_else(|| r.sides[0].as_ref().and_then(|v| v.part));
            // Keep each table's shape, formatting and paragraphs together
            // in reading order. Prefer the source structure to an inference.
            let priority = match r.name {
                "页面" | "表格结构" | "分节" | "段落" | "列表项" | "图片" => 0,
                _ if r.inferred => 2,
                _ => 1,
            };
            (r.category, page, paragraph, priority)
        });
        Ok(report)
    }

    fn physical(&mut self, p: &Summary, has_pdf: bool) {
        // Measurements belong to the page. Navigation may use its first
        // paragraph as an anchor, but it isn't the provenance of a fill or grid.
        let entry = |s: usize, desc: String| Entry::new(desc).at(p.pair.pages[s].unwrap(), None);
        let sides = std::array::from_fn(|i| {
            p.sizes[i].map(|[w, h]| {
                let orientation = if w > h { "横向" } else { "纵向" };
                entry(
                    i,
                    format!(
                        "{orientation} · {:.1} × {:.1} mm",
                        w * 25.4 / 72.,
                        h * 25.4 / 72.
                    ),
                )
            })
        });
        let delta = match p.pair.pages {
            [None, _] => Delta::Added,
            [_, None] => Delta::Removed,
            _ if p.pair.moved => Delta::Moved,
            _ if p.resized() => Delta::Modified,
            _ => Delta::Same,
        };
        self.rows.push(Row {
            category: Category::Pages,
            name: "页面",
            delta,
            sides,
            inferred: false,
        });
        let [Some(a), Some(b)] = &p.layouts else {
            return;
        };
        let mut add = |category, name, desc: [String; 2]| {
            let delta = if desc[0] == desc[1] {
                Delta::Same
            } else {
                Delta::Modified
            };
            self.rows.push(Row {
                category,
                name,
                delta,
                sides: std::array::from_fn(|s| Some(entry(s, desc[s].clone()))),
                inferred: true,
            });
        };
        let empty = |l: &visual::Layout| l.bounds.is_none() && l.fills.is_empty();
        if empty(a) != empty(b) {
            add(
                Category::Pages,
                "页面内容",
                [a, b].map(|v| {
                    if empty(v) {
                        "空白页".into()
                    } else {
                        "有可见内容".into()
                    }
                }),
            );
        }
        if !a.grid.is_empty() || !b.grid.is_empty() {
            add(
                Category::Tables,
                "可见网格",
                [a, b].map(|v| {
                    if v.grid.is_empty() {
                        "未识别到连续网格".into()
                    } else {
                        v.grid
                            .iter()
                            .map(|[r, c]| format!("{r} 行 × {c} 列"))
                            .collect::<Vec<_>>()
                            .join("、")
                    }
                }),
            );
        }
        if !p.regions.is_empty() {
            if has_pdf && a.fills != b.fills {
                add(
                    Category::Pages,
                    "大面积底纹",
                    [a, b].map(|v| {
                        if v.fills.is_empty() {
                            "未见连续底纹".to_owned()
                        } else {
                            v.fills
                                .iter()
                                .map(|color| format!("#{color:06X}"))
                                .collect::<Vec<_>>()
                                .join("、")
                        }
                    }),
                );
            }
            if let (Some(x), Some(y)) = (a.bounds, b.bounds)
                && x.iter().zip(y).any(|(m, n)| m.abs_diff(n) > 20)
            {
                add(
                    Category::Pages,
                    "内容范围",
                    [x, y].map(|[l, t, r, b]| {
                        format!(
                            "留白 · 左 {:.1}% 上 {:.1}% 右 {:.1}% 下 {:.1}%",
                            l as f32 / 10.,
                            t as f32 / 10.,
                            r as f32 / 10.,
                            b as f32 / 10.
                        )
                    }),
                );
            }
            if a.columns != b.columns && a.columns.min(b.columns) > 0
                || a.bands != b.bands && a.bands.min(b.bands) > 0
            {
                add(
                    Category::Body,
                    "版面分区",
                    [a, b].map(|v| format!("{} 个横向内容带 · {} 个纵向分区", v.bands, v.columns)),
                );
            }
            for (name, x, y) in [
                ("页顶区域", a.header, b.header),
                ("页底区域", a.footer, b.footer),
            ] {
                if x != y {
                    add(
                        Category::Pages,
                        name,
                        [x, y].map(|v| {
                            if v {
                                "有独立内容".into()
                            } else {
                                "未见独立内容".into()
                            }
                        }),
                    );
                }
            }
        }
    }

    fn semantic(
        &mut self,
        (category, name): (Category, &'static str),
        a: &[Entry],
        b: &[Entry],
        map: &HashMap<usize, usize>,
        stop: &AtomicBool,
    ) -> Result<()> {
        for (i, j, moved) in correspondence(a, b, stop)? {
            let sides = [i.map(|k| a[k].clone()), j.map(|k| b[k].clone())];
            let delta = match &sides {
                [None, _] => Delta::Added,
                [_, None] => Delta::Removed,
                [Some(x), Some(y)] => {
                    let relocated = x
                        .page
                        .and_then(|n| map.get(&n))
                        .zip(y.page)
                        .is_some_and(|(&u, v)| u != v);
                    if x.key == y.key && x.boundaries != y.boundaries
                        || x.value != y.value
                            && !(self.mixed && name == "外部链接" && x.key == y.key)
                    {
                        Delta::Modified
                    } else if moved || relocated {
                        Delta::Moved
                    } else {
                        Delta::Same
                    }
                }
            };
            self.rows.push(Row {
                category,
                name,
                delta,
                sides,
                inferred: self.mixed && category != Category::Properties,
            });
        }
        Ok(())
    }

    pub fn summary(&self) -> String {
        let mut out = format!("文件结构    {} 处变化\n", self.changes());
        for warning in &self.notes {
            let _ = writeln!(out, "{warning}");
        }
        for cat in Category::ALL {
            let rows: Vec<_> = self.rows.iter().filter(|r| r.category == cat).collect();
            if rows.is_empty() {
                continue;
            }
            let [x, y] = [0, 1].map(|s| rows.iter().filter(|r| r.sides[s].is_some()).count());
            let _ = writeln!(out, "\n{}    原稿 {x} 项 · 修订稿 {y} 项", cat.label());
            for r in rows.iter().filter(|r| r.delta.changed()) {
                let _ = writeln!(
                    out,
                    "{} · {}{}\n  原稿    {}\n  修订稿  {}",
                    r.delta.label(),
                    r.name,
                    if r.inferred { "（推断）" } else { "" },
                    r.label(0),
                    r.label(1)
                );
            }
        }
        out
    }
}

// First anchor unique identities, separating moves from shifts. Repeated
// paragraphs and revised items are paired in their surrounding stable gaps.
type Match = (Option<usize>, Option<usize>, bool);
fn correspondence(a: &[Entry], b: &[Entry], stop: &AtomicBool) -> Result<Vec<Match>> {
    fn unique(items: &[Entry]) -> HashMap<u64, Option<usize>> {
        let mut map = HashMap::new();
        for (i, e) in items.iter().enumerate() {
            map.entry(e.key)
                .and_modify(|v| *v = None)
                .or_insert(Some(i));
        }
        map
    }
    let (left, right) = (unique(a), unique(b));
    let matches: Vec<_> = a
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            if left[&e.key] != Some(i) {
                return None;
            }
            Some((i, right.get(&e.key).copied().flatten()?))
        })
        .collect();
    let mut anchors = vec![];
    let mut used = [vec![false; a.len()], vec![false; b.len()]];
    let mut out = vec![];
    for ((x, y), ok) in matches.iter().copied().zip(visual::ordered(&matches)) {
        if ok {
            anchors.push((x, y));
        } else {
            used[0][x] = true;
            used[1][y] = true;
            out.push((Some(x), Some(y), true));
        }
    }
    anchors.push((a.len(), b.len()));
    let (mut x, mut y) = (0, 0);
    let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
    for (i, j) in anchors {
        visual::check(stop)?;
        let left: Vec<_> = (x..i).filter(|&n| !used[0][n]).collect();
        let right: Vec<_> = (y..j).filter(|&n| !used[1][n]).collect();
        if left.len() == right.len() && left.len() < 2 || left.is_empty() || right.is_empty() {
            out.extend(
                (0..left.len().max(right.len()))
                    .map(|n| (left.get(n).copied(), right.get(n).copied(), false)),
            );
        } else {
            let keys = |items: &[Entry], idx: &[usize]| {
                idx.iter().map(|&k| items[k].key).collect::<Vec<_>>()
            };
            for op in similar::capture_diff_slices_deadline(
                similar::Algorithm::Myers,
                &keys(a, &left),
                &keys(b, &right),
                Some(until),
            ) {
                let r = op.old_range();
                let s = op.new_range();
                for n in 0..r.len().max(s.len()) {
                    out.push((
                        left[r.clone()].get(n).copied(),
                        right[s.clone()].get(n).copied(),
                        false,
                    ));
                }
            }
        }
        if i < a.len() {
            out.push((Some(i), Some(j), false));
        }
        x = i + 1;
        y = j + 1;
    }
    out.sort_by_key(|&(x, y, _)| y.or(x));
    Ok(out)
}
