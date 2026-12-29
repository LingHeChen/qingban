//! Geometry refinements shared by the viewport and print. Keep the graph's
//! original ports, arrow tips, source spans and semantic IDs intact.
use super::{LayoutContext, NOT_SUPPORTED, TOO_LARGE, mc};
use mc::{PathCommand as Path, Point, Primitive, SemanticId, SemanticRole};
use mermaid::{DiagramIr, parser::pie::PieIr};
use std::collections::HashMap;

pub(super) fn finish(
    scene: &mut mc::Scene,
    ir: &DiagramIr,
    ctx: &LayoutContext<'_>,
) -> Result<(), &'static str> {
    match ir {
        DiagramIr::Pie(pie) => legend(scene, pie, ctx)?,
        DiagramIr::Flowchart(flow) => {
            let allow_bends = !flow
                .extensions
                .styles
                .iter()
                .any(|r| r.properties.curve.is_some());
            for e in &mut scene.elements {
                match (&mut e.primitive, e.id.role) {
                    (Primitive::Rect(r), SemanticRole::Background) => {
                        // Short branch names such as 是 and 否 need horizontal
                        // padding, even when the line runs through the label.
                        r.rect.x -= 4.;
                        r.rect.width += 8.;
                        e.bounds = e.primitive.bounds(ctx.limits).map_err(|_| TOO_LARGE)?;
                        scene.bounds = scene.bounds.union(e.bounds);
                    }
                    (Primitive::Path(p), SemanticRole::Stroke) if allow_bends => {
                        soften(&mut p.commands)
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn soften(commands: &mut Vec<Path>) {
    if commands.len() < 3 || !commands[1..].iter().all(|p| matches!(p, Path::LineTo(_))) {
        return;
    }
    let mut out = Vec::with_capacity(commands.len());
    out.push(commands[0].clone());
    for w in commands.windows(3) {
        let [
            Path::MoveTo(a) | Path::LineTo(a),
            Path::LineTo(b),
            Path::LineTo(c),
        ] = w
        else {
            return;
        };
        let len = |p: &Point| (p.x - b.x).hypot(p.y - b.y);
        let (u, v) = (len(a), len(c));
        let cross = ((a.x - b.x) * (c.y - b.y) - (a.y - b.y) * (c.x - b.x)).abs();
        if u.min(v) < 4. || cross < 0.15 * u * v {
            out.push(Path::LineTo(*b));
            continue;
        }
        let radius = (0.33 * u.min(v)).min(10.);
        let towards = |p: &Point, d: f32| Point {
            x: b.x + (p.x - b.x) * radius / d,
            y: b.y + (p.y - b.y) * radius / d,
        };
        out.push(Path::LineTo(towards(a, u)));
        out.push(Path::QuadraticTo {
            control: *b,
            to: towards(c, v),
        });
    }
    out.push(commands[commands.len() - 1].clone());
    *commands = out;
}

fn percentage(fraction: f64) -> String {
    let x = fraction * 100.;
    if x > 0. && x < 0.1 {
        "<0.1%".into()
    } else if x > 99.9 && x < 100. {
        ">99.9%".into()
    } else {
        format!("{}%", (x * 10.).round() / 10.)
    }
}

fn legend(scene: &mut mc::Scene, pie: &PieIr, ctx: &LayoutContext<'_>) -> Result<(), &'static str> {
    let total: f64 = pie.slices.iter().map(|s| s.value).sum();
    if !total.is_finite() || total <= 0. {
        return Ok(());
    }
    // A separate right-aligned column remains legible for very small slices.
    // Keep any original showData values, including their original precision.
    let bold = mc::Emphasis::Bold.apply(&ctx.theme.text);
    let mut labels = HashMap::new();
    let mut widest = 0f32;
    for slice in &pie.slices {
        if ctx.cancellation.is_cancelled() {
            return Err(TOO_LARGE);
        }
        let text = percentage(slice.value / total);
        let metrics = ctx
            .measurer
            .measure(&text, &bold)
            .map_err(|_| NOT_SUPPORTED)?;
        widest = widest.max(metrics.advance_width);
        labels.insert(slice.id, (text, metrics));
    }
    let mut center = 0.;
    let mut legend_box: Option<mc::Rect> = None;
    for e in &scene.elements {
        match &e.primitive {
            Primitive::Path(path) if let Some(Path::MoveTo(p)) = path.commands.first() => {
                center = p.y
            }
            Primitive::Ellipse(a) => center = a.rect.y + a.rect.height * 0.5,
            Primitive::Rect(_) | Primitive::Text(_)
                if matches!(e.id.semantic, SemanticId::Anonymous { .. }) =>
            {
                legend_box = Some(legend_box.map_or(e.bounds, |b| b.union(e.bounds)));
            }
            _ => {}
        }
    }
    let Some(bounds) = legend_box else {
        return Ok(());
    };
    let dy = (center - bounds.y - bounds.height * 0.5).max(0.);
    let right = bounds.x + bounds.width + 24. + widest;
    for e in &mut scene.elements {
        let SemanticId::Anonymous { key, .. } = e.id.semantic else {
            continue;
        };
        match &mut e.primitive {
            Primitive::Path(p) => {
                let mut border = mc::Paint::stroked(ctx.theme.background, 1.75);
                if let Some(s) = &mut border.stroke {
                    s.join = mc::LineJoin::Round;
                }
                p.paint.stroke = border.stroke;
            }
            Primitive::Rect(r) => r.rect.y += dy,
            Primitive::Text(t) => {
                for line in &mut t.lines {
                    line.baseline.y += dy;
                }
                if let Some((text, metrics)) = labels.remove(&key)
                    && let Some(first) = t.lines.first()
                {
                    t.lines.push(mc::TextLine {
                        baseline: Point {
                            x: right - metrics.advance_width,
                            y: first.baseline.y,
                        },
                        text,
                        metrics,
                        emphasis: Some(mc::Emphasis::Bold),
                    });
                }
            }
            _ => continue,
        }
        e.bounds = e.primitive.bounds(ctx.limits).map_err(|_| TOO_LARGE)?;
        scene.bounds = scene.bounds.union(e.bounds);
    }
    Ok(())
}
