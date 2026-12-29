//! A Mermaid fence is data, never executable content. Paint only the four
//! geometry primitives from the validated scene. Actions, links, media and
//! embedded scripts in a diagram never reach the OS or a web view.
use super::*;
use md::diagram::{self as charts, Drawing, MAX_BYTES, mc};
use std::collections::VecDeque;

mod draw;

/// Use the resolved diagram, including Mermaid aliases and init directives.
pub(super) fn kind(scene: &mc::Scene) -> Option<&'static str> {
    let ns = match &scene.elements.first()?.id.semantic {
        mc::SemanticId::Named { namespace, .. } | mc::SemanticId::Anonymous { namespace, .. } => {
            namespace
        }
    };
    match ns.split(['-', '/']).next()? {
        "flowchart" => Some("流程图"),
        "sequence" => Some("时序图"),
        "mindmap" => Some("思维导图"),
        "state" => Some("状态图"),
        "class" => Some("类图"),
        "er" => Some("实体关系图"),
        "pie" => Some("饼图"),
        "gantt" => Some("甘特图"),
        "git" => Some("分支图"),
        "timeline" => Some("时间线"),
        "xychart" => Some("坐标图"),
        "journey" => Some("用户旅程图"),
        "block" => Some("块图"),
        _ => None,
    }
}

struct Entry {
    source: String,
    dark: bool,
    drawing: Drawing,
}
/// Only touch diagrams which enter the viewport. A small content cache also
/// keeps diagrams stable while typing in unrelated blocks in split mode.
#[derive(Default)]
pub(super) struct Cache {
    entries: VecDeque<Entry>,
}

impl Cache {
    pub(super) fn scene(&mut self, ui: &Pane, source: &str) -> Drawing {
        if source.len() > MAX_BYTES {
            return Err(charts::TOO_LARGE);
        }
        let night = dark();
        if let Some(at) = self
            .entries
            .iter()
            .position(|e| e.dark == night && e.source == source)
            && let Some(entry) = self.entries.remove(at)
        {
            let scene = entry.drawing.clone();
            self.entries.push_front(entry);
            return scene;
        }
        let drawing = charts::layout(
            source,
            night,
            ui.ctx().pixels_per_point(),
            None,
            &|s, style| run(ui, s, style, 1., INK).size().x,
        );
        self.entries.push_front(Entry {
            source: source.to_owned(),
            dark: night,
            drawing: drawing.clone(),
        });
        self.entries.truncate(12);
        drawing
    }
}

fn run(ui: &Pane, s: &str, style: &mc::TextStyle, z: f32, color: Ink) -> Arc<ParagraphLayout> {
    let size = style.font_size * z;
    let mut job = text::AttributedText::default();
    job.append(
        s,
        TextFormat {
            font_id: if style.font_weight >= 600 {
                heavy(size)
            } else {
                font(size)
            },
            italics: style.italic,
            color,
            line_height: Some(style.line_height * size),
            ..Default::default()
        },
    );
    ui.text_system(|ts| ts.layout_job(job))
}

/// Shrink small overflows to fit, but retain legible text on wide graphs.
/// In that case the chart owns a horizontal scroller, prose stays in place.
pub(super) struct Figure<'a> {
    scene: &'a mc::Scene,
    scale: f32,
    size: Delta,
}

impl<'a> Figure<'a> {
    pub(super) fn new(scene: &'a mc::Scene, width: f32, zoom: f32) -> Self {
        let scale = (width / scene.bounds.width).clamp(0.80 * zoom, zoom);
        Self {
            scene,
            scale,
            size: vec2(scene.bounds.width, scene.bounds.height) * scale,
        }
    }
    pub(super) fn height(&self) -> f32 {
        self.size.y
    }

    pub(super) fn show(&self, ui: &mut Pane, area: Rect, find: &search::Find) {
        if self.size.x > area.width() + 0.5 {
            let mut chart = sub(ui, area.expand2(vec2(0., 6.)), "chart");
            Scroller::horizontal()
                .id_salt("mermaid")
                .auto_shrink([false, false])
                .show(&mut chart, |child| {
                    child.set_min_width(self.size.x);
                    child.set_min_height(area.height());
                    draw::paint(child, pos2(child.max_rect().left(), area.top()), self, find);
                });
        } else {
            let origin = area.center() - self.size * 0.5;
            draw::paint(ui, origin, self, find);
        }
    }
}
