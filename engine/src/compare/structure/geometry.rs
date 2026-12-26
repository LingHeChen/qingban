//! The word processor and PDF viewer share a physical representation at print
//! time. Match identical phrases and placed objects there, never conflating
//! inferred geometry with native section/table tags.
use super::*;
use crate::{
    pdf_edit::{self, Content},
    printing,
};
use lopdf::{Document as PdfData, LoadOptions, ObjectId};
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

#[derive(Default)]
pub(super) struct Geometry {
    pub want: HashSet<usize>,
    pages: HashMap<usize, Placed>,
    records: usize,
}
#[derive(Default)]
struct Placed {
    words: Vec<Fragment>,
    images: Vec<[f32; 4]>,
}
struct Fragment {
    key: u64,
    prefix: u64,
    name: String,
    rect: [f32; 4],
    size: f32,
    color: u32,
    bold: bool,
    italic: bool,
}
fn visible(c: char) -> char {
    char::from_u32(diff::normalize(
        c,
        Options {
            fold_width: false,
            ignore_space: false,
        },
        Kind::Pdf,
    ))
    .unwrap_or(c)
}
fn normalized(s: &str) -> String {
    s.chars()
        .map(visible)
        .nfkc()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect()
}
impl Geometry {
    pub fn word(&mut self, book: &Book, page: usize, stop: &AtomicBool) {
        if self.records >= MAX_ITEMS {
            return;
        }
        let Ok(p) = book.page(page, stop) else { return };
        let Ok(bytes) = p.source_bytes() else { return };
        if let Ok(doc) = PdfData::load_mem_with_options(
            bytes,
            LoadOptions::with_max_decompressed_size(64 * 1024 * 1024),
        ) {
            let id = doc.page_iter().next();
            if let Some(id) = id {
                self.read(&doc, id, 0, page);
            }
        }
    }
    pub fn read(&mut self, doc: &PdfData, id: ObjectId, turns: i32, page: usize) {
        if self.records >= MAX_ITEMS {
            return;
        }
        let Ok(items) = pdf_edit::comparison_objects(doc, id, turns) else {
            return;
        };
        let mut positioned = Placed::default();
        for item in items.into_iter().take(MAX_ITEMS - self.records) {
            self.records += 1;
            match item.content {
                Content::Text(s) => {
                    let key = normalized(&s);
                    if key.is_empty() {
                        continue;
                    }
                    let name = short(&s.chars().map(visible).take(60).collect::<String>(), 40);
                    positioned.words.push(Fragment {
                        key: fingerprint(&key),
                        prefix: fingerprint(&key.chars().take(8).collect::<String>()),
                        name,
                        rect: item.rect,
                        size: item.size,
                        color: item.color,
                        bold: item.style.bold,
                        italic: item.style.italic,
                    });
                }
                Content::Image(_) | Content::EmbeddedImage { .. } => {
                    positioned.images.push(item.rect)
                }
                _ => (),
            }
        }
        positioned
            .images
            .sort_by(|a, b| a[1].total_cmp(&b[1]).then_with(|| a[0].total_cmp(&b[0])));
        self.pages.insert(page, positioned);
    }
}

fn overlaps(rect: [f32; 4], r: &visual::Region) -> bool {
    let [x, y, w, h] = rect;
    let [l, t, rw, rh] = r.rect;
    let area = ((x + w).min(l + rw) - x.max(l)).max(0.) * ((y + h).min(t + rh) - y.max(t)).max(0.);
    area > 0.2 && area > 0.18 * (w * h).min(rw * rh)
}
fn changed(a: f32, b: f32) -> bool {
    (a - b).abs() > 1.4
}
fn position(rect: [f32; 4]) -> String {
    let [x, y, _, _] = rect;
    format!("左 {x:.1} · 上 {y:.1} pt")
}

fn part_index(book: &Book) -> HashMap<(usize, u64), (usize, bool)> {
    let mut index = HashMap::new();
    if let Book::Word(word) = book
        && let printing::Source::Word(lines, _) = word.source.as_ref()
    {
        for (i, p) in lines.iter().enumerate().take(MAX_ITEMS) {
            let page = word.plan.start_page(i);
            for s in p.text.split(['\n', '\t']).take(32) {
                let key = normalized(s);
                if key.is_empty() {
                    continue;
                }
                for id in [
                    fingerprint(&key),
                    fingerprint(&key.chars().take(8).collect::<String>()),
                ] {
                    index.entry((page, id)).or_insert((i, p.cell.is_some()));
                }
            }
            if !p.images.is_empty() {
                index.entry((page, 0)).or_insert((i, p.cell.is_some()));
            }
        }
    }
    index
}

impl Fragment {
    fn font(&self) -> String {
        format!(
            "{} pt{}{} · #{:06X}",
            self.size.round(),
            if self.bold { " 粗体" } else { "" },
            if self.italic { " 斜体" } else { "" },
            self.color & 0xffffff
        )
    }
    fn style_diff(&self, b: &Self) -> bool {
        (self.size - b.size).abs() > 0.55
            || self.bold != b.bold
            || self.italic != b.italic
            || (0..3).any(|i| {
                (((self.color >> (8 * i)) & 255) as i32 - ((b.color >> (8 * i)) & 255) as i32).abs()
                    > 8
            })
    }
}

pub(super) fn compare(
    report: &mut Report,
    books: &[Book; 2],
    pages: &[Summary],
    data: [&Geometry; 2],
    stop: &AtomicBool,
) -> Result<()> {
    let indices = books.each_ref().map(part_index);
    for page in pages {
        visual::check(stop)?;
        let [Some(left), Some(right)] = page.pair.pages else {
            continue;
        };
        let (Some(a), Some(b)) = (data[0].pages.get(&left), data[1].pages.get(&right)) else {
            continue;
        };
        let mut emit = |cat, name, keys: [u64; 2], labels: [String; 2]| {
            let mut table = false;
            let entries = std::array::from_fn(|side| {
                let p = [left, right][side];
                let part =
                    keys.iter()
                        .find_map(|k| indices[side].get(&(p, *k)))
                        .map(|&(i, cell)| {
                            table |= cell;
                            i
                        });
                Some(Entry::new(&labels[side]).at(p, part))
            });
            let (cat, name) = if table && cat == Category::Body {
                (Category::Tables, "表内文字版式")
            } else {
                (cat, name)
            };
            report.rows.push(Row {
                category: cat,
                name,
                delta: Delta::Modified,
                sides: entries,
                inferred: true,
            });
        };
        // Do not claim that missing extractable text on one side is deleted.
        let mut by_key = HashMap::<u64, std::collections::VecDeque<&Fragment>>::new();
        for f in &b.words {
            by_key.entry(f.key).or_default().push_back(f);
        }
        let mut seen = HashSet::new();
        for x in &a.words {
            let Some(y) = by_key.get_mut(&x.key).and_then(|v| v.pop_front()) else {
                continue;
            };
            let moved = changed(x.rect[0], y.rect[0]) || changed(x.rect[1], y.rect[1]);
            let style = x.style_diff(y);
            if !moved && !style {
                continue;
            }
            if !page
                .regions
                .iter()
                .any(|r| overlaps(x.rect, r) || overlaps(y.rect, r))
            {
                continue;
            }
            // Runs moving as a unit are one layout change, even on a long page.
            let dx = ((x.rect[0] - y.rect[0]) / 2.).round() as i32;
            let dy = ((x.rect[1] - y.rect[1]) / 2.).round() as i32;
            if !seen.insert((dx, dy, style.then(|| (x.font(), y.font())))) {
                continue;
            }
            let (cat, name) = if x.size.max(y.size) >= 23. {
                (Category::Outline, "标题版式")
            } else if x.rect[1] < page.canvas[1] * 0.08 {
                (Category::Pages, "页顶文字")
            } else if x.rect[1] > page.canvas[1] * 0.90 {
                (Category::Pages, "页底文字")
            } else {
                (
                    Category::Body,
                    if moved {
                        "文字块位置"
                    } else {
                        "文字块样式"
                    },
                )
            };
            let labels = [x, y].map(|v| {
                let mut description = short(&v.name, 18);
                if moved {
                    let _ = write!(description, " · {}", position(v.rect));
                }
                if style {
                    let _ = write!(description, " · {}", v.font());
                }
                description
            });
            emit(cat, name, [x.key, x.prefix], labels);
        }
        if a.images.len() != b.images.len() && report.mixed {
            // With a flattened image on one side only the observable count
            // can be stated. Don't claim a specific source object was deleted.
            let labels = [a, b].map(|v| format!("页面可识别图片 {} 幅", v.images.len()));
            let sides =
                std::array::from_fn(|i| Some(Entry::new(&labels[i]).at([left, right][i], None)));
            report.rows.push(Row {
                category: Category::Graphics,
                name: "图片数量",
                delta: Delta::Modified,
                sides,
                inferred: true,
            });
        }
        let bounds = [a, b].map(|v| {
            v.images
                .iter()
                .map(|r| Entry::new("").key(r.map(|n| n.round() as i32)))
                .collect::<Vec<_>>()
        });
        for (i, j, _) in correspondence(&bounds[0], &bounds[1], stop)? {
            let (Some(i), Some(j)) = (i, j) else { continue };
            let (x, y) = (a.images[i], b.images[j]);
            let moved = x.into_iter().zip(y).any(|(u, v)| changed(u, v));
            let hit = page
                .regions
                .iter()
                .any(|r| overlaps(x, r) || overlaps(y, r));
            if !hit {
                continue;
            }
            let labels = if moved {
                [x, y].map(|r| format!("{} · {:.1} × {:.1} pt", position(r), r[2], r[3]))
            } else {
                [
                    format!("原图 · {:.1} × {:.1} pt · {}", x[2], x[3], position(x)),
                    "同位置的图像区域有变化，请查看页面".into(),
                ]
            };
            let sides = std::array::from_fn(|s| {
                let p = [left, right][s];
                let part = ([a, b][s].images.len() == 1)
                    .then(|| indices[s].get(&(p, 0)).map(|v| v.0))
                    .flatten();
                Some(Entry::new(&labels[s]).at(p, part))
            });
            report.rows.push(Row {
                category: Category::Graphics,
                name: if moved {
                    "图片位置"
                } else {
                    "图片区域"
                },
                delta: Delta::Modified,
                sides,
                inferred: true,
            });
        }
    }
    if data.iter().any(|v| v.records >= MAX_ITEMS) {
        report
            .notes
            .push("版面对象较多，部分位置未单独列出，可继续对照页面。".into());
    }
    Ok(())
}
