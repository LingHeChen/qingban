//! One bounded, inert Mermaid scene for the desktop preview and PDF writer.
//! Both supply the actual text advances of the fonts they will draw.
use mc::TextMeasurer;
pub use mermaid::core as mc;
use mermaid::{
    layout::{LayoutContext, LayoutOptions},
    parser::ParseOptions,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod accents;
mod style;

pub type Drawing = Result<Arc<mc::Scene>, &'static str>;
pub const MAX_BYTES: usize = 48 * 1024;
pub const TOO_LARGE: &str = "图表较复杂，已显示代码";
const NOT_SUPPORTED: &str = "语法有误或暂不支持，已显示代码";

struct Metrics<'a> {
    ppp: f32,
    advance: &'a dyn Fn(&str, &mc::TextStyle) -> f32,
}
impl TextMeasurer for Metrics<'_> {
    fn environment_key(&self) -> mc::TextEnvironmentKey {
        mc::TextEnvironmentKey {
            measurer_id: "qingban-native".into(),
            font_epoch: 0,
            pixels_per_point_bits: self.ppp.to_bits(),
            metric_scale_bits: 1f32.to_bits(),
        }
    }
    fn measure(&self, s: &str, style: &mc::TextStyle) -> Result<mc::TextMetrics, mc::MeasureError> {
        let mut m = mc::ApproximateTextMeasurer.measure(s, style)?;
        let w = (self.advance)(s, style);
        m.ink_bounds.width = w + (m.ink_bounds.width - m.advance_width).max(0.);
        m.advance_width = w;
        // Split the line gap above and below the glyphs. The fallback
        // measurer puts the entire gap underneath, visibly lifting CJK text.
        m.ascent += m.line_gap * 0.5;
        m.descent += m.line_gap * 0.5;
        m.line_gap = 0.;
        Ok(m)
    }
}

struct Deadline<'a>(Instant, Option<&'a AtomicBool>);
impl mc::Cancellation for Deadline<'_> {
    fn is_cancelled(&self) -> bool {
        // Only the interactive canvas has a frame deadline. A cold font
        // lookup on a print worker can exceed it. Use the deterministic scene
        // and work limits plus the job's cancellation flag there so export and
        // print preview cannot disagree based on machine load.
        match self.1 {
            Some(stop) => stop.load(Ordering::Relaxed),
            None => self.0.elapsed() > Duration::from_millis(100),
        }
    }
}

pub fn layout(
    source: &str,
    night: bool,
    ppp: f32,
    stop: Option<&AtomicBool>,
    advance: &dyn Fn(&str, &mc::TextStyle) -> f32,
) -> Drawing {
    if source.len() > MAX_BYTES {
        return Err(TOO_LARGE);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scene(source, night, stop, Metrics { ppp, advance })
    }))
    .unwrap_or(Err(NOT_SUPPORTED))
}

fn scene(
    mut source: &str,
    night: bool,
    stop: Option<&AtomicBool>,
    measurer: Metrics<'_>,
) -> Drawing {
    // Legacy Mermaid exports often include a JS renderer configuration.
    // Ignore only a complete, leading init directive. Source and copy retain it.
    while let Some((config, rest)) = source
        .trim_start()
        .strip_prefix("%%{")
        .and_then(|s| s.split_once("}%%"))
        && config
            .split_once(':')
            .is_some_and(|(name, _)| matches!(name.trim(), "init" | "initialize"))
    {
        source = rest;
    }

    let options = ParseOptions {
        limits: mc::Limits {
            input_bytes: MAX_BYTES,
            tokens: 12_000,
            nodes: 256,
            edges: 480,
            events: 512,
            nesting: 24,
            label_bytes: 2048,
            diagnostics: 16,
            layout_dummies: 2560,
            work_units: 850_000,
            scene_elements: 4096,
            path_commands: 25_000,
            ..Default::default()
        },
        ..Default::default()
    };
    let palette = style::Palette { night };
    let theme = palette.base();
    let deadline = Deadline(Instant::now(), stop);
    let parsed = mermaid::parse_document(source, &options, &deadline).map_err(|err| match err {
        mermaid::Error::Parse(
            mermaid::parser::ParseFailure::Cancelled
            | mermaid::parser::ParseFailure::LimitExceeded(_),
        ) => TOO_LARGE,
        _ => NOT_SUPPORTED,
    })?;
    if !parsed.is_complete(source) {
        return Err(NOT_SUPPORTED);
    }
    let ir = parsed.ir.ok_or(NOT_SUPPORTED)?;
    let mut spacing = LayoutOptions::default();
    match &ir {
        mermaid::DiagramIr::Flowchart(_) => {
            spacing.padding = 13.;
            spacing.node_gap = 34.;
            spacing.rank_gap = 52.;
        }
        mermaid::DiagramIr::Sequence(_) => {
            spacing.padding = 14.;
            spacing.node_gap = 42.;
        }
        _ => {}
    }
    let ctx = LayoutContext {
        measurer: &measurer,
        theme: &theme,
        options: &spacing,
        limits: &options.limits,
        cancellation: &deadline,
        metadata: mc::SceneMetadata {
            document: Default::default(),
            instance_id: mc::DiagramInstanceId(0),
            source_revision: mc::SourceRevision(0),
            config_revision: 0,
            text_environment: measurer.environment_key(),
            completeness: mc::PreviewCompleteness::Complete,
        },
    };
    // Keep the parsed graph until paint is resolved. Entry/exit roles come
    // from the graph, independent of the language, node order and direction.
    let mut scene = mermaid::layout_document(&ir, &ctx)
        .map_err(|err| match err {
            mermaid::layout::LayoutError::LimitExceeded(_)
            | mermaid::layout::LayoutError::Cancelled => TOO_LARGE,
            _ => NOT_SUPPORTED,
        })?
        .scene;
    scene.validate_source(source).map_err(|_| NOT_SUPPORTED)?;
    palette.apply(&mut scene, &ir, &theme);
    accents::finish(&mut scene, &ir, &ctx)?;
    scene
        .validate_with(&options.limits, &deadline)
        .map_err(|_| TOO_LARGE)?;
    let b = scene.bounds;
    if scene.elements.is_empty() || !b.is_valid() || b.width <= 0. || b.height <= 0. {
        return Err(NOT_SUPPORTED);
    }
    if b.width.max(b.height) > 50_000. {
        return Err(TOO_LARGE);
    }
    Ok(Arc::new(scene))
}

/// Walk each nonempty path in scene coordinates. Tessellate at the drawing
/// scale so native PDF vectors and the GPUI preview follow the same curves.
pub fn contours(path: &mc::PathPrimitive, scale: f32, mut visit: impl FnMut(&[mc::Point], bool)) {
    use mc::{PathCommand::*, Point};
    let mut points = Vec::new();
    let mut flush = |p: &mut Vec<Point>, closed| {
        if p.len() >= 2 {
            visit(p, closed);
        }
        p.clear();
    };
    let mix = |a: Point, b: Point, t: f32| Point {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    };
    let curve = |p: &mut Vec<Point>, b: Point, c: Point, end: Point| {
        let Some(&a) = p.last() else { return };
        let d = |x: Point, y: Point| (x.x - y.x).hypot(x.y - y.y);
        let steps =
            (((d(a, b) + d(b, c) + d(c, end)) * scale).sqrt() * 1.4).clamp(4., 40.) as usize;
        for n in 1..=steps {
            let t = n as f32 / steps as f32;
            let mid = mix(b, c, t);
            p.push(mix(
                mix(mix(a, b, t), mid, t),
                mix(mid, mix(c, end, t), t),
                t,
            ));
        }
    };
    for cmd in &path.commands {
        match *cmd {
            MoveTo(a) => {
                flush(&mut points, false);
                points.push(a);
            }
            LineTo(a) => points.push(a),
            QuadraticTo { control, to } => {
                if let Some(&a) = points.last() {
                    curve(
                        &mut points,
                        mix(a, control, 2. / 3.),
                        mix(to, control, 2. / 3.),
                        to,
                    );
                }
            }
            CubicTo {
                control1,
                control2,
                to,
            } => curve(&mut points, control1, control2, to),
            Close => flush(&mut points, true),
        }
    }
    flush(&mut points, false);
}
