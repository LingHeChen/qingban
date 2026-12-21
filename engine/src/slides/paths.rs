//! Flatten bounded custom DrawingML paths once, never per animation frame.
use super::*;

fn mix(a: [f32; 2], b: [f32; 2], u: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u]
}
pub(super) fn read(g: Node, remaining: &mut usize) -> Result<Vec<Contour>> {
    let mut out = Vec::new();
    let Some(list) = child(g, "pathLst") else {
        return Ok(out);
    };
    for path in list.children().filter(|p| tag(*p, "path")) {
        let w = number(path, "w").unwrap_or(1.).max(1.);
        let h = number(path, "h").unwrap_or(1.).max(1.);
        let point = |p: Node| {
            let dim = |k: &str, den: f32| match attr(p, k)? {
                "r" | "w" | "b" | "h" => Some(1.),
                "hc" | "vc" | "wd2" | "hd2" => Some(0.5),
                "l" | "t" => Some(0.),
                _ => Some((number(p, k)? / den).clamp(-100., 100.)),
            };
            Some([dim("x", w)?, dim("y", h)?])
        };
        let mut vertices = Vec::new();
        let mut flush = |v: &mut Vec<[f32; 2]>, closed: bool| -> Result<()> {
            if v.len() >= 2 {
                let weight = v.len().div_ceil(32);
                ensure!(*remaining >= weight, "自定义图形过于复杂");
                *remaining -= weight;
                out.push(Contour {
                    vertices: std::mem::take(v),
                    closed,
                    fill: attr(path, "fill") != Some("none"),
                    stroke: theme::flag(path, "stroke") != Some(false),
                });
            }
            v.clear();
            Ok(())
        };
        for action in path.children().filter(Node::is_element) {
            let mut pts = action
                .children()
                .filter(|c| tag(*c, "pt"))
                .filter_map(point);
            match action.tag_name().name() {
                "moveTo" => {
                    flush(&mut vertices, false)?;
                    vertices.extend(pts.next())
                }
                "lnTo" => vertices.extend(pts.next()),
                "cubicBezTo" | "quadBezTo" => {
                    let (Some(&a), Some(b), Some(c)) = (vertices.last(), pts.next(), pts.next())
                    else {
                        continue;
                    };
                    let d = pts.next();
                    for i in 1..=12 {
                        let t = i as f32 / 12.;
                        let p = mix(mix(a, b, t), mix(b, c, t), t);
                        vertices.push(if let Some(d) = d {
                            mix(p, mix(mix(b, c, t), mix(c, d, t), t), t)
                        } else {
                            p
                        });
                    }
                }
                "arcTo" => {
                    let Some(&[x, y]) = vertices.last() else {
                        continue;
                    };
                    let (Some(rx), Some(ry), Some(from), Some(extent)) = (
                        number(action, "wR"),
                        number(action, "hR"),
                        number(action, "stAng"),
                        number(action, "swAng"),
                    ) else {
                        continue;
                    };
                    let angle = (from / 60000.).to_radians();
                    let sweep = (extent / 60000.).clamp(-360., 360.).to_radians();
                    let pt = |a: f32| {
                        [
                            x + (a.cos() - angle.cos()) * rx / w,
                            y + (a.sin() - angle.sin()) * ry / h,
                        ]
                    };
                    let steps = (sweep.abs() * 10.).ceil().clamp(2., 64.) as usize;
                    vertices
                        .extend((1..=steps).map(|i| pt(angle + sweep * i as f32 / steps as f32)));
                }
                "close" => flush(&mut vertices, true)?,
                _ => {}
            }
            ensure!(vertices.len() < 100_000, "单个图形路径过长");
        }
        flush(&mut vertices, false)?;
    }
    Ok(out)
}
