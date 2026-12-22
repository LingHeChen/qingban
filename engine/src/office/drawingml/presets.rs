//! Adjustable DrawingML primitives used by cached diagram drawings. Coordinates
//! are normalized, including the result of adjustments in short-side units.
use super::super::{Node, attr, child};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
type P = [f32; 2];

struct Adjust<'a> {
    node: Node<'a, 'a>,
}
impl Adjust<'_> {
    fn get(&self, key: &str, default: f32) -> f32 {
        self.node
            .children()
            .find(|g| attr(*g, "name") == Some(key))
            .and_then(|g| {
                attr(g, "fmla")?
                    .strip_prefix("val ")?
                    .trim()
                    .parse::<f32>()
                    .ok()
            })
            .filter(|x| x.is_finite())
            .unwrap_or(default)
    }
    fn frac(&self, key: &str, default: f32) -> f32 {
        (self.get(key, default) / 100000.).clamp(0., 100.)
    }
    fn angle(&self, key: &str, default: f32) -> f32 {
        (self.get(key, default * 60000.) / 60000.)
            .clamp(-360., 360.)
            .to_radians()
    }
}
fn at(r: P, a: f32) -> P {
    [0.5 + r[0] * a.cos(), 0.5 + r[1] * a.sin()]
}
fn arc(p: &mut Vec<P>, r: P, start: f32, sweep: f32) {
    let n = (sweep.abs() * 16.).ceil().clamp(3., 128.) as usize;
    p.extend((0..=n).map(|i| at(r, start + sweep * i as f32 / n as f32)));
}
fn sweep(start: f32, end: f32) -> f32 {
    let s = (end - start).rem_euclid(TAU);
    if s < 1e-6 { TAU } else { s }
}
fn gear(adj: &Adjust, n: usize, size: P) -> Vec<P> {
    let depth = adj
        .frac("adj1", if n == 6 { 15000. } else { 10000. })
        .min(0.2);
    let bevel = adj
        .frac("adj2", if n == 6 { 3526. } else { 1763. })
        .min(0.05);
    let root = size.map(|k| 0.5 - k * depth);
    let pitch = TAU / n as f32;
    let half = (pitch * 0.27).min(0.31);
    let tip = (half - 2. * bevel).max(0.01);
    let mut points = Vec::with_capacity(n * 14);
    for i in 0..n {
        let a = i as f32 * pitch - FRAC_PI_2;
        points.push(at(root, a - half));
        points.push(at([0.5; 2], a - tip));
        points.push(at([0.5; 2], a + tip));
        arc(&mut points, root, a + half, pitch - 2. * half);
    }
    points
}
fn circular_arrow(adj: &Adjust, left: bool, size: P) -> Vec<P> {
    let sign = if left { -1. } else { 1. };
    let head = adj.frac("adj5", 12500.).min(0.25);
    let width = adj.frac("adj1", 12500.).min(head * 2.);
    let r = |v: f32| size.map(|k| (0.5 - k * v).max(0.));
    let end = adj.angle("adj3", 340.96);
    let start = adj.angle("adj4", 180.);
    let delta = sign * sweep(sign * start, sign * end);
    let angle = adj.angle("adj2", 19.04).abs().clamp(0.001, FRAC_PI_2);
    let mut v = vec![];
    arc(&mut v, r(head - width * 0.5), start, delta);
    v.push(at(r(0.), end));
    v.push(at(r(head), end + sign * angle));
    v.push(at(r(2. * head), end));
    arc(&mut v, r(head + width * 0.5), end, -delta);
    v
}
fn brace(adj: &Adjust, size: P, reverse: bool) -> Vec<P> {
    let center = adj.frac("adj2", 50000.).min(1.);
    let h = (adj.frac("adj1", 8333.) * size[1]).min(0.5 * center.min(1. - center));
    let mut points = vec![];
    for (part, (x, y, sign)) in [
        (1., h, -1.),
        (0., center - h, 1.),
        (0., center + h, 1.),
        (1., 1. - h, -1.),
    ]
    .into_iter()
    .enumerate()
    {
        for j in 0..=10 {
            let p = FRAC_PI_2 * (j as f32 / 10. - 1.);
            let dx = if part % 2 == 0 { p.cos() } else { -p.sin() };
            let dy = if part % 2 == 0 { p.sin() } else { p.cos() };
            let px = x + sign * dx * 0.5;
            points.push([if reverse { 1. - px } else { px }, y + h * dy]);
        }
    }
    points
}
pub(in crate::office) fn path(n: Node, [w, h]: P) -> Option<(Vec<P>, bool)> {
    if w <= 0. || h <= 0. {
        return None;
    }
    let name = attr(n, "prst")?;
    let adj = Adjust {
        node: child(n, "avLst").unwrap_or(n),
    };
    let size = [w.min(h) / w, w.min(h) / h];
    let mut closed = true;
    let p = match name {
        "pie" | "arc" | "chord" | "blockArc" | "donut" | "pieWedge" => {
            let (start, turn) = match name {
                "donut" => (0., TAU),
                "pieWedge" => (PI, FRAC_PI_2),
                "blockArc" => {
                    let a = adj.angle("adj1", 180.);
                    (a, sweep(a, adj.angle("adj2", 0.)))
                }
                _ => {
                    let pie = name == "pie";
                    let a = adj.angle("adj1", if pie { 0. } else { 270. });
                    (a, sweep(a, adj.angle("adj2", if pie { 270. } else { 0. })))
                }
            };
            let mut p = vec![];
            arc(&mut p, [0.5; 2], start, turn);
            if matches!(name, "pie" | "pieWedge") {
                p.push([0.5; 2]);
            } else if name == "arc" {
                closed = false;
            } else if matches!(name, "blockArc" | "donut") {
                let thickness = adj
                    .frac(if name == "donut" { "adj" } else { "adj3" }, 25000.)
                    .min(0.5);
                arc(
                    &mut p,
                    size.map(|k| 0.5 - thickness * k),
                    start + turn,
                    -turn,
                );
            }
            p
        }
        "gear6" | "gear9" => gear(&adj, if name == "gear6" { 6 } else { 9 }, size),
        "circularArrow" | "leftCircularArrow" => {
            circular_arrow(&adj, name == "leftCircularArrow", size)
        }
        "leftBrace" | "rightBrace" => {
            closed = false;
            brace(&adj, size, name == "rightBrace")
        }
        "trapezoid" => {
            let k = (adj.frac("adj", 25000.) * size[0]).min(0.5);
            vec![[0., 1.], [k, 0.], [1. - k, 0.], [1., 1.]]
        }
        "hexagon" => {
            let k = (adj.frac("adj", 25000.) * size[0]).min(0.5);
            vec![
                [0., 0.5],
                [k, 0.],
                [1. - k, 0.],
                [1., 0.5],
                [1. - k, 1.],
                [k, 1.],
            ]
        }
        "homePlate" | "chevron" => {
            let k = (adj.frac("adj", 50000.) * size[0]).min(1.);
            let mut v = vec![[0., 0.], [1. - k, 0.], [1., 0.5], [1. - k, 1.], [0., 1.]];
            if name == "chevron" {
                v.push([k, 0.5]);
            }
            v
        }
        "rightArrow" | "leftArrow" | "upArrow" | "downArrow" => {
            let vertical = matches!(name, "upArrow" | "downArrow");
            let reverse = matches!(name, "upArrow" | "leftArrow");
            let k = 1. - (adj.frac("adj2", 50000.) * size[usize::from(vertical)]).min(1.);
            let y = (1. - adj.frac("adj1", 50000.).min(1.)) * 0.5;
            [
                [0., y],
                [k, y],
                [k, 0.],
                [1., 0.5],
                [k, 1.],
                [k, 1. - y],
                [0., 1. - y],
            ]
            .into_iter()
            .map(|[x, y]| {
                let x = if reverse { 1. - x } else { x };
                if vertical { [y, x] } else { [x, y] }
            })
            .collect()
        }
        "flowChartExtract" => vec![[0., 1.], [0.5, 0.], [1., 1.]],
        "flowChartMerge" => vec![[0., 0.], [0.5, 1.], [1., 0.]],
        _ => return None,
    };
    Some((p, closed))
}

#[test]
fn presets_honor_short_side_and_clockwise_angles() {
    let parse = |s: &str| {
        path(
            roxmltree::Document::parse(s).unwrap().root_element(),
            [300., 100.],
        )
        .unwrap()
        .0
    };
    let trapezoid =
        parse(r#"<g prst="trapezoid"><avLst><gd name="adj" fmla="val 75000"/></avLst></g>"#);
    assert_eq!(trapezoid[1], [0.25, 0.]);
    let arc = parse(
        r#"<g prst="pie"><avLst><gd name="adj1" fmla="val 16200000"/><gd name="adj2" fmla="val 0"/></avLst></g>"#,
    );
    assert!(arc.iter().all(|&[x, y]| x >= 0.4999 && y <= 0.5001));
    assert_eq!(arc.last(), Some(&[0.5, 0.5]));
}
