//! The screen and PDF consume the same styled geometry. Work with semantic
//! owners here so graph direction and translated labels don't affect colour.
use super::mc::{self, Color, Paint, Primitive, SemanticId, SemanticRole as Role};
use mermaid::{
    DiagramIr,
    parser::flowchart::{NodeShape, StyleTarget},
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub night: bool,
}

#[derive(Clone, Copy)]
enum Tone {
    Entry,
    Step,
    Outcome,
    Decision,
    Data,
}

fn rgb(value: u32) -> Color {
    let [_, r, g, b] = value.to_be_bytes();
    Color::rgb(r, g, b)
}

impl Palette {
    fn color(self, day: u32, night: u32) -> Color {
        rgb(if self.night { night } else { day })
    }

    pub fn base(self) -> mc::Theme {
        mc::Theme {
            background: self.color(0xffffff, 0x202528),
            surface: self.color(0xe6f6f0, 0x193e38),
            foreground: self.color(0x243746, 0xe5edf0),
            stroke: self.color(0x667e8e, 0x9fb6c4),
            text: mc::TextStyle {
                font_size: 15.,
                ..Default::default()
            },
        }
    }

    fn paints(self, tone: Tone) -> [Color; 3] {
        // Body, outline, type. Dark variants deliberately keep the paper
        // contrast low while retaining a crisp outline at smaller scales.
        let [fill, line, text] = match (tone, self.night) {
            (Tone::Entry, false) => [0x087969, 0x087969, 0xffffff],
            (Tone::Entry, true) => [0x79e1c1, 0x79e1c1, 0x103e35],
            (Tone::Step, false) => [0xeef4ff, 0x84a4dc, 0x294e89],
            (Tone::Step, true) => [0x263952, 0x7298d0, 0xd0e3ff],
            (Tone::Outcome, false) => [0xe5f6ef, 0x65b49a, 0x0b5d4c],
            (Tone::Outcome, true) => [0x193e38, 0x58b7a0, 0xb7f4de],
            (Tone::Decision, false) => [0xfff4df, 0xe0a54d, 0x814d0e],
            (Tone::Decision, true) => [0x48351f, 0xe2af62, 0xffdc99],
            (Tone::Data, false) => [0xf3f0ff, 0xa599d6, 0x58449a],
            (Tone::Data, true) => [0x3a3153, 0xa697db, 0xe2d6ff],
        };
        [fill, line, text].map(rgb)
    }

    // Use the same swatch for marks, lines and their legends.
    const SERIES: [(u32, u32); 6] = [
        (0x188b79, 0x5ac8ab),
        (0x557fc9, 0x83aaf3),
        (0xe5a03e, 0xf3bf6c),
        (0x9572be, 0xc4a3ed),
        (0xd66a68, 0xf58e91),
        (0x3897ae, 0x6ac5db),
    ];

    fn swatch(self, i: usize) -> Color {
        let (day, night) = Self::SERIES[i % Self::SERIES.len()];
        self.color(day, night)
    }

    fn series(self, color: Color) -> Color {
        (0..Self::SERIES.len())
            .find(|&i| color == mc::series_color(i, self.night))
            .map(|i| self.swatch(i))
            .unwrap_or(color)
    }

    pub fn apply(self, scene: &mut mc::Scene, ir: &DiagramIr, base: &mc::Theme) {
        let mut tones = HashMap::new();
        let mut accents = HashMap::new();
        let mut mindmap_root = None;
        match ir {
            DiagramIr::Flowchart(flow) => {
                let incoming: HashSet<_> = flow.edges.iter().map(|e| &e.to).collect();
                let outgoing: HashSet<_> = flow.edges.iter().map(|e| &e.from).collect();
                for node in &flow.nodes {
                    use NodeShape::*;
                    let tone = match node.shape {
                        Diamond | Hexagon => Tone::Decision,
                        Cylinder | DataStore | HorizontalCylinder | LinedCylinder | StoredData
                        | Document | Documents | LeanLeft | LeanRight => Tone::Data,
                        Text | Fork | FilledCircle => continue,
                        _ if !incoming.contains(&node.id) && outgoing.contains(&node.id) => {
                            Tone::Entry
                        }
                        _ if !outgoing.contains(&node.id) => Tone::Outcome,
                        _ => Tone::Step,
                    };
                    tones.insert(node.id.0.as_str(), tone);
                }
                // Respect user-supplied style and classDef rules, including
                // rules which set only the outline or only the foreground.
                for rule in &flow.extensions.styles {
                    if matches!(&rule.target, StyleTarget::ClassDefinition(name) if name == "default")
                    {
                        tones.clear();
                        break;
                    }
                    if let StyleTarget::Objects(ids)
                    | StyleTarget::ClassAssignment { objects: ids, .. } = &rule.target
                    {
                        for id in ids {
                            tones.remove(id.as_str());
                        }
                    }
                }
            }
            DiagramIr::Sequence(sequence) => {
                let cycle = [Tone::Outcome, Tone::Step, Tone::Data, Tone::Decision];
                for (i, participant) in sequence.participants.iter().enumerate() {
                    tones.insert(participant.id.0.as_str(), cycle[i % cycle.len()]);
                }
            }
            DiagramIr::Journey(journey) => self.journey(scene, journey, base),
            DiagramIr::Gantt(chart) => {
                // Bars, milestones and vertical tasks share a state priority.
                // Index tasks only, leaving the axes and today marker intact.
                for task in &chart.tasks {
                    let color = if task.state.critical {
                        self.swatch(4)
                    } else if task.state.done {
                        self.swatch(0)
                    } else if task.state.active {
                        self.swatch(1)
                    } else {
                        self.color(0x8398ab, 0x718998)
                    };
                    accents.insert(task.span, color);
                }
            }
            DiagramIr::Mindmap(map) => {
                // Nodes follow source indentation order. The incoming edge is
                // owned by the child, even for nodes with no explicit ID.
                let mut branch = 0;
                for node in &map.nodes {
                    if node.parent == Some(0) {
                        branch += 1;
                    }
                    if node.classes.is_empty() {
                        if node.parent.is_none() {
                            mindmap_root = Some(node.span);
                        } else {
                            accents.insert(node.span, self.swatch(branch));
                        }
                    }
                }
            }
            _ => {}
        }
        for e in &mut scene.elements {
            let (ns, key) = match &e.id.semantic {
                SemanticId::Named { namespace, key } => (namespace.as_str(), key.as_str()),
                SemanticId::Anonymous { namespace, .. } => (namespace.as_str(), ""),
            };
            let role = e.id.role;
            let tone = match ns {
                "flowchart-node" | "sequence-participant" => tones.get(key).copied(),
                "class" | "er" | "state" | "block" if key.starts_with("node/") => Some(Tone::Step),
                "mindmap/node" if e.source.first() == mindmap_root.as_ref() => Some(Tone::Outcome),
                _ => None,
            };
            let edge = matches!(ns, "flowchart-edge" | "flowchart-edge-explicit");
            let paint = match &mut e.primitive {
                Primitive::Text(t) => {
                    if t.color == base.foreground {
                        if let Some(tone) = tone {
                            t.color = self.paints(tone)[2];
                        } else if edge {
                            t.color = self.color(0x41596c, 0xd6e6f0);
                        }
                    }
                    continue;
                }
                Primitive::Rect(r) => {
                    let radius: f32 = match (ns, role) {
                        ("flowchart-group", _) => 12.,
                        (_, Role::Background) if edge => 6.,
                        (
                            "flowchart-node"
                            | "sequence-participant"
                            | "block"
                            | "state"
                            | "class"
                            | "er"
                            | "mindmap/node",
                            Role::Body,
                        ) => 9.,
                        (_, Role::Body)
                            if ns.starts_with("pie/")
                                || ns.starts_with("xychart/")
                                || ns.starts_with("gantt/") =>
                        {
                            4.
                        }
                        (_, Role::Body)
                            if ns.starts_with("timeline/") || ns.starts_with("journey/") =>
                        {
                            7.
                        }
                        _ => 0.,
                    };
                    r.corner_radius = r
                        .corner_radius
                        .max(radius.min(r.rect.width.min(r.rect.height) * 0.5));
                    if edge && role == Role::Background && r.paint.fill == Some(base.background) {
                        r.paint.fill = Some(self.color(0xeaf0f5, 0x34444f));
                    }
                    &mut r.paint
                }
                Primitive::Path(path) => &mut path.paint,
                Primitive::Ellipse(a) => &mut a.paint,
            };
            if (role == Role::Stroke || ns.starts_with("gantt/"))
                && let Some(&color) = e.source.first().and_then(|s| accents.get(s))
            {
                if let Some(fill) = &mut paint.fill {
                    *fill = color;
                }
                if let Some(s) = &mut paint.stroke {
                    s.color = color;
                }
            } else if role == Role::Lifeline {
                if let Some(s) = &mut paint.stroke {
                    s.color = self.color(0x9eb4bf, 0x607784);
                }
            } else if let Some(tone) = tone {
                let [fill, line, _] = self.paints(tone);
                if paint.fill == Some(base.surface) {
                    paint.fill = Some(fill);
                }
                if let Some(s) = &mut paint.stroke
                    && s.color == base.stroke
                {
                    s.color = line;
                }
            } else if ns.starts_with("pie/")
                || ns.starts_with("xychart/")
                || ns == "git"
                || ns == "flowchart-group"
            {
                self.apply_series(paint);
            }
        }
    }

    fn journey(
        self,
        scene: &mut mc::Scene,
        ir: &mermaid::parser::journey::JourneyIr,
        base: &mc::Theme,
    ) {
        // A repeated section and its task share an ID, but keep distinct
        // source spans. Legend entries have no source and reuse label indices.
        let scores: HashMap<_, _> = ir.tasks.iter().map(|t| (t.span, t.score)).collect();
        for e in &mut scene.elements {
            let Some(span) = e.source.first() else {
                continue;
            };
            if let Some(&score) = scores.get(span) {
                match &mut e.primitive {
                    Primitive::Rect(r) => r.paint.fill = Some(self.color(0xf1f5f8, 0x2c363e)),
                    Primitive::Ellipse(a) => {
                        // Low to high sentiment. With the paper colour for
                        // digits, all six pairs retain contrast in both themes.
                        a.paint.fill = Some(match score {
                            0 => self.color(0x9d364e, 0xff99ac),
                            1 => self.color(0xb84448, 0xffaaa0),
                            2 => self.color(0xb15219, 0xffbc83),
                            3 => self.color(0x90630c, 0xf3cd7c),
                            4 => self.color(0x267586, 0x85cedc),
                            _ => self.color(0x087969, 0x79e1c1),
                        });
                    }
                    Primitive::Text(t) if e.id.local_index == 2 => t.color = base.background,
                    _ => {}
                }
            } else if let Primitive::Rect(r) = &mut e.primitive {
                self.apply_series(&mut r.paint);
                // Full saturation for actor keys, a soft section background
                // behind the regular theme foreground (including empty groups).
                if span.start != span.end
                    && let Some(c) = &mut r.paint.fill
                {
                    let paper = base.background;
                    let tint = |p: u8, s: u8| ((2 * p as u16 + s as u16) / 3) as u8;
                    *c = Color::rgb(tint(paper.r, c.r), tint(paper.g, c.g), tint(paper.b, c.b));
                }
            }
        }
    }

    fn apply_series(self, paint: &mut Paint) {
        paint.fill = paint.fill.map(|c| self.series(c));
        if let Some(s) = &mut paint.stroke {
            s.color = self.series(s.color);
        }
    }
}
