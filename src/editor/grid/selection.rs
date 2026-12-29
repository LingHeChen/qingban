//! Rectangles are kept in view coordinates. A slot identifies a colour and
//! a label for the life of that selection, even when another one is removed.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::editor) struct Area {
    pub lo: Coord,
    pub hi: Coord,
    pub slot: usize,
}

#[derive(Clone, Copy)]
pub(in crate::editor) struct Swatch {
    pub name: &'static str,
    pub english: &'static str,
    pub rgb: u32,
}

// Slot zero is the ordinary, ungrouped selection. Don't recycle a colour
// while it is in use: an agent must be able to address each area by name.
const PALETTE: &[(&str, &str, u32)] = &[
    ("绿色", "green", 0x087a68),
    ("蓝色", "blue", 0x1764d9),
    ("橙色", "orange", 0xd45a00),
    ("紫色", "purple", 0x8337ca),
    ("绿色", "green", 0x128346),
    ("红色", "red", 0xd32439),
    ("青色", "cyan", 0x008da3),
    ("金色", "gold", 0xab7900),
    ("粉色", "pink", 0xcf2183),
    ("藏蓝色", "navy", 0x293974),
    ("黄绿色", "lime", 0x6c8810),
    ("棕色", "brown", 0x85452d),
    ("灰色", "gray", 0x586472),
];
pub(super) const MAX_AREAS: usize = PALETTE.len() - 1;

impl Area {
    pub(super) fn bounds((r, c): Coord, (x, y): Coord) -> (Coord, Coord) {
        ((r.min(x), c.min(y)), (r.max(x), c.max(y)))
    }
    pub fn contains(self, (r, c): Coord) -> bool {
        (self.lo.0..=self.hi.0).contains(&r) && (self.lo.1..=self.hi.1).contains(&c)
    }
    pub fn number(self) -> usize {
        self.slot.max(1)
    }
    pub fn swatch(self) -> Swatch {
        let (name, english, rgb) = PALETTE[self.slot];
        Swatch { name, english, rgb }
    }
    pub fn color(self) -> Ink {
        if self.slot == 0 {
            GREEN
        } else {
            rgb(self.swatch().rgb)
        }
    }
    pub(super) fn tint(self) -> Ink {
        self.color().fade(if self.slot == 0 { 0.11 } else { 0.16 })
    }
    pub fn address(self, rows: Option<&[usize]>) -> String {
        let a = address(filter::mapped(rows, self.lo));
        let b = address(filter::mapped(rows, self.hi));
        if a == b {
            a
        } else if rows.is_some() && self.lo.0 != self.hi.0 {
            format!("{a}…{b}（可见 {} 行）", self.hi.0 - self.lo.0 + 1)
        } else {
            format!("{a}:{b}")
        }
    }
    pub fn caption(self, rows: Option<&[usize]>) -> String {
        format!(
            "{} {}  {}",
            self.number(),
            self.swatch().name,
            self.address(rows)
        )
    }
}

/// Keep badges in the headers, never on top of a value. A row or column
/// shared by several ranges gets a segmented rule instead of an arbitrary tint.
pub(super) fn paint_header(
    p: &Brush,
    r: Rect,
    text: impl ToString,
    areas: &[Area],
    index: usize,
    row: bool,
) {
    let includes = |a: &&Area| {
        if row {
            (a.lo.0..=a.hi.0).contains(&index)
        } else {
            (a.lo.1..=a.hi.1).contains(&index)
        }
    };
    let mut selected = areas.iter().filter(includes);
    let count = selected.clone().count();
    let first = selected.next();
    let (bg, fg) = match (count, first) {
        (0, _) => (PALE, SUB),
        (1, Some(a)) if a.slot == 0 => (MINT, GREEN),
        (1, Some(a)) => (
            WHITE.mix(a.color(), (a.tint().0 & 255) as f32 / 255.),
            if dark() {
                a.color().mix(PAPER, 0.63)
            } else {
                a.color().mix(Ink::BLACK, 0.23)
            },
        ),
        _ => (pair(0xeff2f6, 0x303944), TEXT),
    };
    p.rect_filled(r, 0, bg);
    label(p, r.center(), Align2::CENTER_CENTER, text, font(12.), fg);
    line(p, r.left_bottom(), r.max, LINE);
    line(p, r.right_top(), r.max, LINE);
    let start = if row { r.right_top() } else { r.left_bottom() };
    let delta = (r.max - start) / count.max(1) as f32;
    for (i, a) in areas.iter().filter(includes).enumerate() {
        let from = start + delta * i as f32;
        line(p, from, from + delta, a.color());
        if !row && areas.len() > 1 && a.lo.1 == index && r.width() >= 78. && count <= 2 {
            let pos = if i == 0 {
                r.left_center() + vec2(15., 0.)
            } else {
                r.right_center() - vec2(15., 0.)
            };
            let tag = Rect::from_center_size(pos, vec2(17., 15.));
            p.rect_filled(tag, 4, a.color());
            label(
                p,
                pos,
                Align2::CENTER_CENTER,
                a.number(),
                heavy(10.5),
                PAPER,
            );
        }
    }
}

impl GridState {
    pub(in crate::editor) fn multiple(&self) -> bool {
        !self.previous.is_empty()
    }
    pub(in crate::editor) fn active_area(&self) -> Area {
        let (lo, hi) = self.region();
        Area {
            lo,
            hi,
            slot: self.slot,
        }
    }
    pub(in crate::editor) fn areas(&self) -> Vec<Area> {
        if self.empty_projection() {
            return vec![];
        }
        self.previous
            .iter()
            .copied()
            .chain([self.active_area()])
            .collect()
    }
    pub(super) fn clear_others(&mut self) {
        self.previous.clear();
        self.slot = 0;
    }
    pub(super) fn extend_to(&mut self, at: Coord, extend: bool) {
        if extend {
            self.reset();
            self.at = at;
        } else {
            self.select(at);
        }
    }
    // A modified click on an existing area deselects it. A modified
    // drag is always a new rectangle, including when rectangles overlap.
    pub(super) fn pick(&mut self, at: Coord, anchor: Coord, append: bool, toggle: bool) -> bool {
        if !append {
            self.select(at);
            self.anchor = anchor;
            return true;
        }
        if toggle && self.multiple() {
            // A header click should only toggle the whole matching row or
            // column, even if a smaller selection includes its first cell.
            let matches = |a: &Area| {
                if at == anchor {
                    a.contains(at)
                } else {
                    (a.lo, a.hi) == Area::bounds(at, anchor)
                }
            };
            if matches(&self.active_area()) {
                let next = self.previous.pop().unwrap();
                self.slot = next.slot;
                self.at = next.hi;
                self.anchor = next.lo;
                self.reset();
                return true;
            }
            if let Some(i) = self.previous.iter().rposition(matches) {
                self.previous.remove(i);
                return true;
            }
        }
        if toggle && self.region() == Area::bounds(at, anchor) {
            return true;
        }
        if self.previous.len() + 1 >= MAX_AREAS {
            return false;
        }
        self.slot = self.slot.max(1);
        self.previous.push(self.active_area());
        self.slot = (1..=MAX_AREAS)
            .find(|&n| self.previous.iter().all(|a| a.slot != n))
            .unwrap();
        self.at = at;
        self.anchor = anchor;
        self.reset();
        true
    }
    pub(in crate::editor) fn select_addresses(&mut self, text: &str) -> Result<()> {
        let mut blocks = vec![];
        for part in text.split([',', '，']) {
            let (a, b) = part.split_once(':').unwrap_or((part, part));
            let lo = parse_address(a.trim()).context("请输入有效地址，如 A1:A20,D1:D20")?;
            let hi = parse_address(b.trim()).context("请输入有效地址，如 A1:A20,D1:D20")?;
            ensure!(blocks.len() < MAX_AREAS, "最多同时选择 {MAX_AREAS} 个区域");
            let region = Area::bounds(lo, hi);
            ensure!(
                !blocks.iter().any(|&(a, b)| Area::bounds(a, b) == region),
                "请勿重复指定同一选区"
            );
            blocks.push((lo, hi));
        }
        self.clear_projection();
        for (i, (at, anchor)) in blocks.into_iter().enumerate() {
            self.pick(at, anchor, i != 0, false);
        }
        Ok(())
    }
}
