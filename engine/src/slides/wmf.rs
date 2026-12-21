//! Bounded decoder for legacy Office vector previews. Convert a small set of
//! WMF drawing records directly to our shapes. Never pass records to GDI,
//! execute escapes or read the embedded enhanced metafile.
use super::{
    graphics::{block, caption, path, rule},
    *,
};
use std::f32::consts::TAU;

struct Words<'a>(&'a [u8]);
impl Words<'_> {
    fn word(&self, i: usize) -> Option<u16> {
        Some(u16::from_le_bytes(
            self.0.get(i * 2..i * 2 + 2)?.try_into().ok()?,
        ))
    }
    fn coord(&self, i: usize) -> Option<f32> {
        Some(self.word(i)? as i16 as f32)
    }
    fn number(&self, i: usize) -> Option<usize> {
        Some(usize::from(self.word(i)?) | (usize::from(self.word(i + 1)?) << 16))
    }
    fn color(&self, i: usize) -> Option<u32> {
        let b = self.0.get(i * 2..i * 2 + 3)?;
        Some(u32::from_be_bytes([0, b[0], b[1], b[2]]))
    }
}
#[derive(Clone, Copy)]
enum Tool {
    Pen(Option<Outline>),
    Brush(Option<u32>),
    Font(f32),
}
fn register(table: &mut [Option<Tool>], v: Tool) -> Option<()> {
    *table.iter_mut().find(|t| t.is_none())? = Some(v);
    Some(())
}
struct Window {
    origin: [f32; 2],
    unit: [f32; 2],
}
impl Window {
    fn at(&self, x: f32, y: f32) -> [f32; 2] {
        [
            (x - self.origin[0]) * self.unit[0],
            (y - self.origin[1]) * self.unit[1],
        ]
    }
    fn rect(&self, p: &Words, start: usize) -> Option<[f32; 4]> {
        let [x, y] = self.at(p.coord(start + 3)?, p.coord(start + 2)?);
        let [x1, y1] = self.at(p.coord(start + 1)?, p.coord(start)?);
        Some([x.min(x1), y.min(y1), (x1 - x).abs(), (y1 - y).abs()])
    }
}
fn arc(r: [f32; 4], a: [f32; 2], b: [f32; 2], clockwise: bool) -> Vec<[f32; 2]> {
    let [x, y, w, h] = r;
    let mid = [x + w * 0.5, y + h * 0.5];
    let angle = |p: [f32; 2]| ((p[1] - mid[1]) / h.max(0.01)).atan2((p[0] - mid[0]) / w.max(0.01));
    let t = angle(a);
    let mut sweep = (angle(b) - t).rem_euclid(TAU);
    if !clockwise {
        sweep -= TAU;
    }
    (0..=32)
        .map(|i| {
            let (sn, cs) = (t + sweep * i as f32 / 32.).sin_cos();
            [mid[0] + cs * w * 0.5, mid[1] + sn * h * 0.5]
        })
        .collect()
}

pub(super) fn render(file: &[u8], [w, h]: [f32; 2], budget: &mut usize) -> Option<Group> {
    if file.len() > 8_000_000 || w < 0.01 || h < 0.01 {
        return None;
    }
    let offset = if file.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a]) {
        22
    } else {
        0
    };
    let header = Words(file.get(offset..)?);
    if !matches!(header.word(0)?, 1 | 2) || header.word(1)? != 9 {
        return None;
    }
    let max = usize::from(header.word(5)?);
    if max > 2048 {
        return None;
    }
    let mut slots = vec![None; max];
    let mut data = header.0.get(18..header.number(3)?.checked_mul(2)?)?;
    let mut view = Window {
        origin: [0., 0.],
        unit: [1., 1.],
    };
    let mut objects = vec![];
    let mut pen = Some(rule(0, 0.6));
    let mut brush = Some(0xffffff);
    let mut ink = 0;
    let mut cursor = [0., 0.];
    let mut font = 10.;
    let mut align = 0;
    let mut cost = 0;
    let mut mapped = false;
    for _ in 0..50_000 {
        let record = Words(data);
        let end = record.number(0)?.checked_mul(2)?;
        let p = Words(data.get(6..end)?);
        data = data.get(end..)?;
        let op = record.word(2)?;
        if op == 0 {
            if !mapped || objects.is_empty() {
                return None;
            }
            *budget = budget.checked_sub(cost)?;
            return Some(Group {
                space: [0., 0., w, h],
                objects,
            });
        }
        let mut item = None;
        match op {
            0x20b => view.origin = [p.coord(1)?, p.coord(0)?],
            0x20c => {
                let (x, y) = (p.coord(1)?, p.coord(0)?);
                if x == 0. || y == 0. {
                    return None;
                }
                view.unit = [w / x, h / y];
                mapped = true;
            }
            0x2fa => {
                let style = p.word(0)? & 15;
                let mut outline = rule(
                    p.color(3)?,
                    (p.coord(1)? * view.unit[0]).abs().clamp(0.55, 96.),
                );
                outline.dashed = matches!(style, 1..=4);
                register(&mut slots, Tool::Pen((style != 5).then_some(outline)))?;
            }
            0x2fc => register(
                &mut slots,
                Tool::Brush((p.word(0)? != 1).then_some(p.color(1)?)),
            )?,
            0x2fb => register(
                &mut slots,
                Tool::Font((p.coord(0)? * view.unit[1]).abs().clamp(1., 240.)),
            )?,
            0x1f0 => *slots.get_mut(usize::from(p.word(0)?))? = None,
            0x12d => {
                let id = usize::from(p.word(0)?);
                let tool = match id {
                    0x8005 => Tool::Brush(None),
                    0x8008 => Tool::Pen(None),
                    0x8007 => Tool::Pen(Some(rule(0, 0.6))),
                    _ => slots.get(id).copied().flatten()?,
                };
                match tool {
                    Tool::Pen(v) => pen = v,
                    Tool::Brush(v) => brush = v,
                    Tool::Font(s) => font = s,
                }
            }
            0x209 => ink = p.color(0)?,
            0x12e => align = p.word(0)?,
            0x214 => cursor = view.at(p.coord(1)?, p.coord(0)?),
            0x213 => {
                let to = view.at(p.coord(1)?, p.coord(0)?);
                item = path(vec![cursor, to], None, pen, false);
                cursor = to;
            }
            0x324 | 0x325 => {
                let n = usize::from(p.word(0)?);
                cost += n;
                if n > 16384 || cost > (*budget).min(120_000) {
                    return None;
                }
                let mut vertices = Vec::with_capacity(n);
                for j in 0..n {
                    vertices.push(view.at(p.coord(j * 2 + 1)?, p.coord(j * 2 + 2)?))
                }
                let closed = op == 0x324;
                item = path(vertices, if closed { brush } else { None }, pen, closed);
            }
            0x418 | 0x41b => {
                let mut s = block(view.rect(&p, 0)?, brush);
                if op == 0x418 {
                    s.geom = Geometry::Ellipse;
                }
                Arc::make_mut(&mut s.design).outline = pen;
                item = Some(s)
            }
            0x817 => {
                let rect = view.rect(&p, 4)?;
                let a = view.at(p.coord(3)?, p.coord(2)?);
                let b = view.at(p.coord(1)?, p.coord(0)?);
                cost += 33;
                item = path(
                    arc(rect, a, b, view.unit[0] * view.unit[1] < 0.),
                    None,
                    pen,
                    false,
                )
            }
            0xa32 => {
                let [x, y] = view.at(p.coord(1)?, p.coord(0)?);
                let count = usize::from(p.word(2)?);
                if count > 4096 || p.word(3)? & 0x10 != 0 {
                    return None;
                }
                let start = if p.word(3)? & 6 != 0 { 16 } else { 8 };
                let text = std::str::from_utf8(p.0.get(start..start + count)?).ok()?;
                let width = count as f32 * font * 0.7;
                let x = x - match align & 6 {
                    6 => width / 2.,
                    2 => width,
                    _ => 0.,
                };
                let y = y - match align & 24 {
                    24 => font,
                    8 => font * 1.2,
                    _ => 0.,
                };
                let mut s = block([x, y, width, font * 1.2], None);
                caption(&mut s, text, font, ink, Align::Left, "Arial");
                item = Some(s)
            }
            // Map mode, compositing, fill mode, background, clip, and escape
            // metadata have no executable behavior in the preview.
            0x102..=0x107 | 0x12c | 0x201 | 0x416 | 0x626 => {}
            _ => return None,
        }
        if let Some(s) = item {
            cost += 1;
            if cost > *budget
                || objects.len() >= 8192
                || s.rect().iter().any(|v| v.abs() > 100_000.)
            {
                return None;
            }
            objects.push(s)
        }
    }
    None
}
