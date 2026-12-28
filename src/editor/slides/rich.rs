//! Render one paragraph at a time. Invisible builds reserve their original
//! line boxes so revealing a bullet never reflows the text below it.
use super::animation::{Sample, State};
use super::*;
use qingban::office::slides::{Anchor, Paragraph, RichText, Run};
use std::sync::Arc;

struct Block {
    layout: Arc<ParagraphLayout>,
    left: f32,
    y: f32,
    bullet: Option<(f32, Arc<ParagraphLayout>)>,
}

fn format(
    ui: &Pane,
    r: &Run,
    cjk: bool,
    height: f32,
    s: f32,
    state: State,
    fx: State,
) -> TextFormat {
    let size = (r.style.size * s).clamp(1., 512.);
    let mut face = if r.style.bold {
        heavy(size)
    } else {
        font(size)
    };
    let family = if cjk { &r.east_asian } else { &r.latin };
    face.family = ui.text_system(|ts| ts.family(family));
    // Arial has a wider advance than Calibri. Match the line length when
    // neither Calibri nor a metric-compatible replacement is installed.
    // Keep the original paragraph leading for the imported slide grid.
    if face.family == Some("Arial")
        && (family.eq_ignore_ascii_case("Calibri") || family.eq_ignore_ascii_case("Calibri Light"))
    {
        face.size *= if r.style.bold { 0.87 } else { 0.92 };
    } else if r.style.bold
        && face.family == Some("Lucida Grande")
        && family.eq_ignore_ascii_case("Lucida Sans Unicode")
    {
        face.size *= 0.94;
    }
    let color = rgb(fx.tint(state.tint(r.style.color, true), true)).fade(r.alpha);
    let stroke = Stroke::new((size * 0.05).max(0.5), color);
    TextFormat {
        font_id: face,
        baseline_shift: 0.,
        color,
        italics: r.style.italic,
        underline: if r.style.underline {
            stroke
        } else {
            Stroke::NONE
        },
        strikethrough: if r.strike { stroke } else { Stroke::NONE },
        background: r.highlight.map_or(CLEAR, rgb),
        line_height: Some((size * height).max(1.)),
    }
}
fn line(
    ui: &Pane,
    p: &Paragraph,
    shape: &Object,
    width: f32,
    s: f32,
    state: State,
    fx: State,
) -> Block {
    let mut job = AttributedText::default();
    let indent = if p.bullet.is_none() { p.indent } else { 0. };
    let margin = (p.left + indent.min(0.)).max(0.) * s;
    let space = (width - p.right * s - margin).max(1.);
    let rest = (p.left * s - margin).max(0.);
    let first = ((p.left + indent) * s - margin).max(0.);
    let mut tab_stops = p
        .tab_stops
        .iter()
        .map(|x| x * s - margin)
        .collect::<Vec<_>>();
    if rest > first {
        tab_stops.insert(tab_stops.partition_point(|&x| x < rest), rest);
    }
    let settings = ParagraphFormat {
        first,
        rest,
        tab_stops,
        tab_interval: (p.tab_interval * s).max(0.1),
        tab_origin: -margin,
        justify: p.justify,
        hanging_spaces: false,
        inline: vec![],
        word_tabs: vec![],
        cuts: Default::default(),
    };
    if shape.design.text.as_ref().is_some_and(|r| r.wrap) {
        job.width = space + 0.5;
    }
    for run in &p.runs {
        let Some(text) = shape.text.get(run.range.clone()) else {
            continue;
        };
        let text = run.display(text);
        let mut first = 0;
        let mut asian = None;
        for (i, ch) in text.char_indices() {
            let cjk = if ch.is_whitespace() {
                asian.unwrap_or(false)
            } else {
                ch as u32 >= 0x2e80
            };
            if let Some(prev) = asian
                && prev != cjk
            {
                job.append(
                    &text[first..i],
                    format(ui, run, prev, p.line_height, s, state, fx),
                );
                first = i;
            }
            asian = Some(cjk);
        }
        job.append(
            &text[first..],
            format(ui, run, asian.unwrap_or(false), p.line_height, s, state, fx),
        );
    }
    if p.runs.is_empty() {
        job.append(
            "",
            TextFormat {
                font_id: font((p.font_size * s).max(1.)),
                line_height: Some((p.font_size * p.line_height * s).max(1.)),
                ..Default::default()
            },
        );
    }
    let mut layout = ui.text_system(|t| t.layout_paragraph(job, settings));
    let max = layout.size().x;
    let align = |w: f32| match p.align {
        Justify::Left => 0.,
        Justify::Center => w * 0.5,
        Justify::Right => w,
    };
    if p.align != Justify::Left
        && let Some(g) = Arc::get_mut(&mut layout)
    {
        for row in &mut g.rows {
            for fragment in &mut row.parts {
                fragment.x += align(max - row.width)
            }
        }
    }
    let left = margin + align(space - max);
    let bullet = p.bullet.as_ref().filter(|_| !p.runs.is_empty()).map(|tag| {
        let c = p.bullet_color.unwrap_or(p.runs[0].style.color);
        let a = ui.painter().layout_no_wrap(
            tag.clone(),
            font((s * p.font_size * p.bullet_scale).clamp(1., 512.)),
            rgb(fx.tint(state.tint(c, true), true)).fade(p.runs[0].alpha),
        );
        let hanging = (p.left + p.indent) * s;
        (hanging.min(left - a.size().x - s * p.font_size * 0.16), a)
    });
    Block {
        layout,
        left,
        y: 0.,
        bullet,
    }
}

struct Body<'a> {
    ui: &'a Pane,
    shape: &'a Object,
    rich: &'a RichText,
    sample: Option<&'a Sample>,
    state: State,
    area: Rect,
    stretch: Delta,
}
impl Body<'_> {
    fn fx(&self, i: usize) -> State {
        self.sample
            .map(|f| f.paragraph(self.shape.shape_id(), i))
            .unwrap_or_default()
    }
    fn layout(&self, s: f32) -> (Vec<Block>, f32) {
        let mut y = 0.;
        let mut blocks = Vec::with_capacity(self.rich.paragraphs.len());
        for (i, p) in self.rich.paragraphs.iter().enumerate() {
            let mut b = line(
                self.ui,
                p,
                self.shape,
                self.area.width(),
                s,
                self.state,
                self.fx(i),
            );
            if i > 0 {
                y += p.before * s;
            }
            b.y = y;
            y += b.layout.size().y;
            if i + 1 < self.rich.paragraphs.len() {
                y += p.after * s;
            }
            blocks.push(b);
        }
        (blocks, y)
    }
    fn paint(&self, cache: &mut edit::ImageCache, object: geometry::Box2, page: Rect, s: f32) {
        let (mut blocks, mut height) = self.layout(s);
        if self.rich.fit && height > self.area.height() + 1. && self.area.height() > 0. {
            let mut hi = 1.;
            let mut lo = (self.area.height() / height).clamp(0.5, 1.);
            (blocks, height) = self.layout(s * lo);
            // A single additional wrap is not a reason to halve the font.
            for _ in 0..4 {
                let mid = (lo + hi) * 0.5;
                let (candidate, h) = self.layout(s * mid);
                if h <= self.area.height() + 0.5 {
                    lo = mid;
                    blocks = candidate;
                    height = h;
                } else {
                    hi = mid;
                }
            }
        } else if self.rich.grow
            && self.rich.wrap
            && height > self.area.height() + 1.5
            && self.area.height() > 0.
        {
            // PowerPoint saved the already-grown text box. Missing Office
            // fonts can wrap a title on an extra line and cover other objects.
            // Only compensate when a small correction recovers that line.
            for ratio in [0.97, 0.94, 0.91, 0.88] {
                let (candidate, h) = self.layout(s * ratio);
                if h <= self.area.height() * 1.01 && h < height - 0.5 {
                    blocks = candidate;
                    height = h;
                    break;
                }
            }
        }
        let start = self.area.min
            + vec2(
                0.,
                match self.rich.anchor {
                    Anchor::Top => 0.,
                    Anchor::Center => (self.area.height() - height) * 0.5,
                    Anchor::Bottom => self.area.height() - height,
                },
            );
        for (i, b) in blocks.into_iter().enumerate() {
            let fx = self.fx(i);
            if fx.alpha <= 0. {
                continue;
            }
            let r = Rect::from_min_size(
                start + vec2(0., b.y),
                vec2(self.area.width(), b.layout.size().y),
            );
            let center = object.rect.center();
            let block = Rect::from_center_size(
                center + (r.center() - center) * self.stretch,
                r.size() * self.stretch,
            );
            let rect = fx.bounds(block, page);
            let stretch = (fx.scale * self.stretch).max(Delta::splat(0.001));
            self.ui.ctx().composite(fx.alpha, fx.mask(rect), || {
                let marker = b.bullet.as_ref().map(|(x, tag)| {
                    let h = b.layout.rows.first().map_or(0., |row| row.height);
                    (rect.min + vec2(*x, (h - tag.size().y) * 0.5) * stretch, tag)
                });
                let at = rect.min + vec2(b.left * stretch.x, 0.);
                if object.angle.abs() >= 0.01
                    || fx.rotation.abs() >= 0.01
                    || stretch != Delta::splat(1.)
                {
                    let mut labels = vec![(at, b.layout.as_ref())];
                    if let Some((pos, tag)) = marker {
                        labels.push((pos, tag.as_ref()));
                    }
                    if rotated::paint(self.ui, cache, object, fx.rotation, stretch, &labels) {
                        return;
                    }
                }
                if let Some((pos, tag)) = marker {
                    self.ui.painter().paragraph(pos, tag.clone());
                }
                self.ui.painter().paragraph(at, b.layout);
            });
        }
    }
}
pub(super) fn draw(
    ui: &Pane,
    cache: &mut edit::ImageCache,
    shape: &Object,
    object: geometry::Box2,
    page: Rect,
    (scale, stretch): (f32, Delta),
    sample: Option<&Sample>,
) {
    // Break lines once in the natural box, then transform the shaped glyphs.
    // A horizontal stretch animation must not turn a title into a column.
    let r = Rect::from_center_size(object.rect.center(), object.rect.size() / stretch);
    let state = sample
        .map(|s| s.object(shape.shape_id()))
        .unwrap_or_default();
    if let Some(rich) = shape.rich_text() {
        let [x, y, w, h] = rich.line_box(
            [r.left(), r.top(), r.width(), r.height()],
            shape.inset,
            scale,
        );
        let area = Rect::from_min_size(pos2(x, y), vec2(w, h));
        let object = geometry::Box2 {
            angle: object.angle + rich.angle(),
            ..object
        };
        let stretch = if rich.direction == qingban::office::slides::TextDirection::Horizontal {
            stretch
        } else {
            vec2(stretch.y, stretch.x)
        };
        if area.width() > 0. {
            Body {
                ui,
                shape,
                rich,
                sample,
                state,
                area,
                stretch,
            }
            .paint(cache, object, page, scale)
        }
    } else {
        let min = r.min + vec2(shape.inset[0], shape.inset[1]) * scale;
        let r = Rect::from_min_max(min, r.max);
        if !r.is_positive() {
            return;
        }
        let mut style = shape.style;
        style.color = state.tint(style.color, true);
        let gal = edit::layout(ui, &shape.text, style, r.width(), scale, 1.2);
        let x = edit::align(style.align)
            .align_size_within_range(gal.size().x, r.x_range())
            .start;
        let center = object.rect.center();
        let at = center + (pos2(x, r.top()) - center) * stretch;
        if rotated::paint(ui, cache, object, 0., stretch, &[(at, gal.as_ref())]) {
            return;
        }
        ui.painter()
            .with_clip_rect(r)
            .paragraph(pos2(x, r.top()), gal)
    }
}
