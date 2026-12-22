//! Layout of Office Math boxes. Keep all OMML in the original XML. Only
//! text and rules are sent to the shared vector drawing surface.
use super::super::slides::{Shape, Slide};
use super::*;
use crate::native::Writer;

#[derive(Default)]
struct Block {
    w: f32,
    h: f32,
    axis: f32,
    shapes: Vec<Shape>,
}

impl Block {
    fn new(w: f32, h: f32) -> Self {
        Self {
            w,
            h,
            axis: h * 0.5,
            shapes: Vec::new(),
        }
    }
    fn place(&mut self, mut b: Self, x: f32, y: f32) {
        for s in &mut b.shapes {
            s.x += x;
            s.y += y;
        }
        self.shapes.extend(b.shapes);
    }
    fn row(parts: Vec<Self>) -> Self {
        let above = parts.iter().map(|p| p.axis).fold(0., f32::max);
        let below = parts.iter().map(|p| p.h - p.axis).fold(0., f32::max);
        let mut row = Self::new(0., above + below);
        row.axis = above;
        for b in parts {
            let (w, y) = (b.w, above - b.axis);
            row.place(b, row.w, y);
            row.w += w;
        }
        row
    }
    fn rule(&mut self, x: f32, y: f32, w: f32, style: Style) {
        let mut s = Shape::textbox(x, y, w, (style.size * 0.052).max(0.35), "");
        s.fill = Some(style.color);
        s.editable = false;
        self.shapes.push(s);
    }
    fn fraction(a: Self, b: Self, style: Style, bar: bool) -> Self {
        let gap = style.size * 0.11;
        let w = a.w.max(b.w) + 4. * gap;
        let mut block = Self::new(w, a.h + b.h + 2. * gap);
        block.axis = a.h + gap;
        let (ax, bx, by) = ((w - a.w) * 0.5, (w - b.w) * 0.5, block.h - b.h);
        block.place(a, ax, 0.);
        block.place(b, bx, by);
        if bar {
            block.rule(gap, block.axis - 0.025 * style.size, w - 2. * gap, style);
        }
        block
    }
    fn scripts(base: Self, sup: Self, sub: Self) -> Self {
        let dy = (sup.h - base.axis * 0.86).max(0.);
        let x = base.w;
        let axis = dy + base.axis;
        let y = axis + 0.18 * (base.h - base.axis);
        let mut block = Self::new(x + sup.w.max(sub.w), (base.h + dy).max(y + sub.h));
        block.axis = axis;
        block.place(base, 0., dy);
        block.place(sup, x, 0.);
        block.place(sub, x, y);
        block
    }
    fn stack(rows: Vec<Self>, gap: f32) -> Self {
        let w = rows.iter().map(|p| p.w).fold(0., f32::max);
        let mut block = Self::new(w, 0.);
        for b in rows {
            if b.h == 0. {
                continue;
            }
            if block.h > 0. {
                block.h += gap;
            }
            let (x, h) = ((w - b.w) * 0.5, b.h);
            block.place(b, x, block.h);
            block.h += h;
        }
        block.axis = block.h * 0.5;
        block
    }
}

fn script(style: Style) -> Style {
    Style {
        size: (style.size * 0.72).max(5.),
        ..style
    }
}
fn val<'a>(n: Node<'a, 'a>, prop: &str, key: &str) -> Option<&'a str> {
    attr(child(child(n, prop)?, key)?, "val")
}

struct Layout<'a> {
    metrics: &'a Writer,
    remaining: usize,
    small_fractions: bool,
}

impl Layout<'_> {
    fn text(&self, text: &str, style: Style) -> Block {
        if text.is_empty() {
            return Block::default();
        }
        let width = self.metrics.advance(text, style).max(1.) + style.size * 0.1;
        // Adjacent math boxes share their fonts' external leading. Use the em
        // for stacking and leave a full line box for glyphs with descenders.
        let h = style.size;
        let mut b = Block::new(width, h);
        let mut s = Shape::textbox(0., -0.12 * h, width, h * 1.3, text);
        s.style = style;
        s.editable = false;
        b.shapes.push(s);
        b
    }
    fn node(&mut self, n: Node, style: Style, depth: usize) -> Option<Block> {
        if depth > 48 {
            return None;
        }
        self.remaining = self.remaining.checked_sub(1)?;
        let sz = style.size;
        let small = script(style);
        let get = |this: &mut Self, key: &str, st| match child(n, key) {
            None => Some(Block::default()),
            Some(c) => this.node(c, st, depth + 1),
        };
        let b = match n.tag_name().name() {
            "r" => {
                let mut st = style;
                let plain = n.children().any(|p| {
                    tag(p, "rPr")
                        && (child(p, "nor").is_some()
                            || child(p, "sty").and_then(|s| attr(s, "val")) == Some("p"))
                });
                let text = n
                    .children()
                    .filter(|&c| tag(c, "t"))
                    .filter_map(|c| c.text())
                    .collect::<String>();
                if text.len() > 16_384 {
                    return None;
                }
                st.italic = !plain && text.chars().any(|c| c.is_ascii_alphabetic());
                for pr in n.children().filter(|&c| tag(c, "rPr")) {
                    read_props(pr, &mut st)
                }
                self.text(&text, st)
            }
            "f" => {
                let operand = if self.small_fractions { small } else { style };
                let a = get(self, "num", operand)?;
                let b = get(self, "den", operand)?;
                match val(n, "fPr", "type") {
                    Some("lin" | "skw") => Block::row(vec![a, self.text("/", style), b]),
                    t => Block::fraction(a, b, style, t != Some("noBar")),
                }
            }
            "sSup" | "sSub" | "sSubSup" => Block::scripts(
                get(self, "e", style)?,
                get(self, "sup", small)?,
                get(self, "sub", small)?,
            ),
            "rad" => {
                let expr = get(self, "e", style)?;
                let tick = self.text(
                    "√",
                    Style {
                        size: expr.h.clamp(sz, sz * 2.4),
                        ..style
                    },
                );
                let mut b = Block::new(tick.w + expr.w + 1., tick.h.max(expr.h + sz * 0.17));
                let x = tick.w;
                let y = b.h - expr.h;
                b.axis = expr.axis + y;
                b.rule(x - sz * 0.1, y * 0.5, expr.w + sz * 0.14, style);
                b.place(tick, 0., 0.);
                b.place(expr, x, y);
                if val(n, "radPr", "degHide") != Some("1") {
                    b.place(get(self, "deg", small)?, 0., 0.);
                }
                b
            }
            "nary" => {
                let op = val(n, "naryPr", "chr").unwrap_or("∫");
                let sub = get(self, "sub", small)?;
                let sup = get(self, "sup", small)?;
                let base = self.text(
                    op,
                    Style {
                        size: sz * 1.55,
                        ..style
                    },
                );
                let left = if val(n, "naryPr", "limLoc") == Some("subSup") || op == "∫" {
                    Block::scripts(base, sup, sub)
                } else {
                    Block::stack(vec![sup, base, sub], 0.)
                };
                Block::row(vec![left, get(self, "e", style)?])
            }
            "d" => {
                let mut parts = vec![];
                for e in n.children().filter(|&c| tag(c, "e")) {
                    if !parts.is_empty() {
                        parts.push(self.text(val(n, "dPr", "sepChr").unwrap_or("|"), style))
                    }
                    parts.push(self.node(e, style, depth + 1)?);
                }
                let body = Block::row(parts);
                let brace = Style {
                    size: (body.h * 0.8).clamp(sz, sz * 3.),
                    ..style
                };
                Block::row(vec![
                    self.text(val(n, "dPr", "begChr").unwrap_or("("), brace),
                    body,
                    self.text(val(n, "dPr", "endChr").unwrap_or(")"), brace),
                ])
            }
            "m" | "eqArr" => {
                let mut rows = vec![];
                let mut widths = vec![];
                for row in n.children().filter(|&p| tag(p, "mr") || tag(p, "e")) {
                    let mut cells = vec![];
                    for col in row
                        .children()
                        .filter(|&c| tag(c, "e") || tag(row, "e") && tag(c, "r"))
                    {
                        let b = self.node(col, style, depth + 1)?;
                        if cells.len() == widths.len() {
                            widths.push(0.0f32)
                        }
                        widths[cells.len()] = widths[cells.len()].max(b.w);
                        cells.push(b);
                    }
                    rows.push(cells);
                }
                let rows = rows
                    .into_iter()
                    .map(|r| {
                        Block::row(
                            r.into_iter()
                                .enumerate()
                                .map(|(j, b)| {
                                    let mut cell = Block::new(widths[j] + sz * 0.8, b.h);
                                    cell.axis = b.axis;
                                    let x = (cell.w - b.w) * 0.5;
                                    cell.place(b, x, 0.);
                                    cell
                                })
                                .collect(),
                        )
                    })
                    .collect();
                Block::stack(rows, sz * 0.06)
            }
            "bar" => {
                let mut b = get(self, "e", style)?;
                b.rule(
                    0.,
                    if val(n, "barPr", "pos") == Some("bot") {
                        b.h - 0.6
                    } else {
                        0.
                    },
                    b.w,
                    style,
                );
                b
            }
            "limLow" => Block::stack(vec![get(self, "e", style)?, get(self, "lim", small)?], 0.),
            "limUpp" => Block::stack(vec![get(self, "lim", small)?, get(self, "e", style)?], 0.),
            _ => {
                let mut parts = vec![];
                for c in n
                    .children()
                    .filter(|n| n.is_element() && !n.tag_name().name().ends_with("Pr"))
                {
                    parts.push(self.node(c, style, depth + 1)?);
                }
                Block::row(parts)
            }
        };
        Some(b)
    }
}

pub(super) fn layout(
    n: Node,
    at: usize,
    mut style: Style,
    metrics: &Writer,
    budget: &mut usize,
    small_fractions: bool,
) -> Option<Drawing> {
    style.font = Some("Times New Roman");
    style.align = Align::Center;
    style.bold = false;
    let mut layout = Layout {
        metrics,
        remaining: (*budget).min(4096),
        small_fractions: small_fractions || !n.parent().is_some_and(|p| tag(p, "oMathPara")),
    };
    let mut b = layout.node(n, style, 0)?;
    if b.shapes.is_empty() || b.w <= 0. || b.h <= 0. {
        return None;
    }
    *budget = budget.checked_sub(b.shapes.len())?;
    let mut scene = Slide::blank();
    scene.shapes = std::mem::take(&mut b.shapes);
    let align = if let Some(p) = n.parent().filter(|&p| tag(p, "oMathPara")) {
        match val(p, "oMathParaPr", "jc") {
            Some("left") => Align::Left,
            Some("right") => Align::Right,
            _ => Align::Center,
        }
    } else {
        Align::Center
    };
    Some(Drawing {
        at,
        size: [b.w, b.h],
        content: Graphic::Equation(Arc::new(scene)),
        align,
    })
}
