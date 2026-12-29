//! Mermaid fences enter the ordinary paginator as one unbreakable line. Keep
//! text as native PDF text and paths as vectors on both supported platforms.
use super::*;
use crate::{
    markdown::diagram::{self as charts, mc},
    office::slides::{Contour, Geometry, Outline, Paint, Shape},
};

fn text_style(s: &mc::TextStyle) -> Style {
    Style {
        size: s.font_size,
        bold: s.font_weight >= 600,
        italic: s.italic,
        ..Default::default()
    }
}

pub(super) fn line(source: &str, frame: Frame, writer: &Writer, stop: &AtomicBool) -> Option<Line> {
    let scene = charts::layout(source, false, 1., Some(stop), &|text, style| {
        writer.advance(text, text_style(style))
    })
    .ok()?;
    let b = scene.bounds;
    // Layout units are logical pixels. Fit the entire scene on a fresh
    // page, not just the remaining space below the preceding paragraph.
    // The optional outer rule lives inside this fixed gutter, independent
    // of the diagram's own shapes, fills and strokes.
    const PAD: f32 = 12.;
    let scale = ((frame.w - 2. * PAD) / b.width)
        .min((frame.h - 2. * PAD) / b.height)
        .min(72. / 96.);
    let (w, h) = (b.width * scale, b.height * scale);
    Some(Line {
        height: h + 2. * PAD,
        pieces: vec![
            Placed {
                rect: [0., 0., frame.w, h + 2. * PAD],
                content: Ink::BlockBorder(markdown::Border::Mermaid),
            },
            Placed {
                rect: [(frame.w - w) * 0.5, PAD, w, h],
                content: Ink::Diagram(scene),
            },
        ],
        page_break: false,
    })
}

fn rgb(c: mc::Color) -> u32 {
    u32::from_be_bytes([0, c.r, c.g, c.b])
}

fn shape(p: &mc::Paint) -> Shape {
    let mut item = Shape::textbox(0., 0., 1., 1., "");
    let d = Arc::make_mut(&mut item.design);
    let alpha = |c: mc::Color| c.a as f32 / 255. * p.opacity;
    if let Some(c) = p.fill {
        item.fill = Some(rgb(c));
        if alpha(c) < 1. {
            let mut fill = Paint::solid(rgb(c));
            fill.stops[0].alpha = alpha(c);
            d.paint = Some(fill);
        }
    }
    d.outline = p.stroke.as_ref().map(|s| Outline {
        color: rgb(s.color),
        alpha: alpha(s.color),
        width: s.width,
        dashed: !s.dash_array.is_empty(),
        start_arrow: false,
        end_arrow: false,
    });
    item
}

pub(super) fn draw(
    out: &mut Writer,
    scene: &mc::Scene,
    r: [f32; 4],
    stop: &AtomicBool,
) -> Result<()> {
    let b = scene.bounds;
    let scale = r[2] / b.width;
    let x = |v: f32| r[0] + (v - b.x) * scale;
    let y = |v: f32| r[1] + (v - b.y) * scale;
    let rect = |a: mc::Rect| [x(a.x), y(a.y), a.width * scale, a.height * scale];
    for element in &scene.elements {
        check(stop)?;
        match &element.primitive {
            mc::Primitive::Rect(a) => {
                let mut item = shape(&a.paint);
                rounded::corners(
                    &mut item,
                    [a.rect.width, a.rect.height],
                    a.corner_radius,
                    a.corner_radius,
                );
                slides::vector(out, &item, rect(a.rect), scale);
            }
            mc::Primitive::Ellipse(a) => {
                let mut item = shape(&a.paint);
                item.geom = Geometry::Ellipse;
                slides::vector(out, &item, rect(a.rect), scale);
            }
            mc::Primitive::Path(path) => {
                let mut item = shape(&path.paint);
                let contours = &mut Arc::make_mut(&mut item.design).contours;
                charts::contours(path, scale, |points, closed| {
                    let vertices = points
                        .iter()
                        .map(|p| [(p.x - b.x) / b.width, (p.y - b.y) / b.height])
                        .collect();
                    contours.push(Contour {
                        vertices,
                        closed,
                        fill: true,
                        stroke: true,
                    });
                });
                if !contours.is_empty() {
                    slides::vector(out, &item, r, scale);
                }
            }
            mc::Primitive::Text(label) => {
                for line in &label.lines {
                    let mut style = text_style(&line.style(&label.style));
                    style.color = rgb(label.color);
                    style.size *= scale;
                    let baseline = style.size * 1.15;
                    let pos = [
                        x(line.baseline.x),
                        y(line.baseline.y) - baseline,
                        line.metrics.advance_width * scale + style.size * 0.36,
                        style.size * 1.65,
                    ];
                    out.line_at(&line.text, pos, style, Some(baseline));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn markdown_mermaid_preview_and_pdf_keep_paths_labels_and_invalid_source() -> Result<()> {
    use crate::{Kind, native::Pdf};
    let data = "|项目|记录|\n|--|--|\n|一|二|\n\n```Mermaid\nflowchart LR\n A([开始]) --> B{核对}\n B -->|通过| C[完成]\n```\n\n~~~mermaid\ninvalidChart\n~~~\n\nUse `inlineCode`.\n\n    indentedCode\n\n```python\nblockCode\n```\n";
    let body = Body::read(Kind::Markdown, data.as_bytes().to_vec())?;
    let stop = AtomicBool::new(false);
    let mut plan = Plan::create(
        Source::capture(&body, None, SheetView::default())?,
        Settings::for_body(&body),
        String::new(),
        &stop,
    )?;
    assert_eq!(plan.pages(), 1);
    let preview = plan.render_report(&[0], &stop, |_| {})?.0;
    for bytes in [preview, crate::export::pdf(&body)?] {
        let pdf = Pdf::read(&bytes)?;
        let text = pdf.pages[0].text().replace(char::is_whitespace, "");
        for word in [
            "记录",
            "开始",
            "核对",
            "完成",
            "invalidChart",
            "inlineCode",
            "blockCode",
            "indentedCode",
        ] {
            assert!(text.contains(word), "{text}");
        }
        assert!(!text.contains("flowchart"));
        let doc = lopdf::Document::load_mem(&bytes)?;
        let content = doc.get_page_content(doc.get_pages()[&1]);
        let ops = lopdf::content::Content::decode(&content)?.operations;
        assert!(ops.iter().any(|op| op.operator == "l"));
        assert!(!ops.iter().any(|op| op.operator == "Do"));
    }
    // Either setting may suppress only its own strokes, never text, Mermaid
    // nodes, code-only pages or the fallback for an invalid diagram.
    let mut samples = vec![];
    for (code, mermaid) in [(false, false), (true, false), (false, true), (true, true)] {
        plan.set_markdown_borders(MarkdownBorders { code, mermaid });
        let pdf = Pdf::read(&plan.render(&[0], &stop, |_| {})?)?;
        assert_eq!(pdf.pages.len(), 1);
        let page = &pdf.pages[0];
        samples.push((page.text().to_owned(), page.render(600)?.1));
    }
    assert!(samples.iter().all(|s| s.0 == samples[0].0));
    let mut changed = [0usize; 2];
    for i in 0..samples[0].1.len() {
        let [plain, code, mermaid, both] = std::array::from_fn(|n| samples[n].1[i]);
        assert!(plain == code || plain == mermaid);
        assert_eq!(both, if plain == code { mermaid } else { code });
        changed[0] += usize::from(plain != code);
        changed[1] += usize::from(plain != mermaid);
    }
    assert!(changed.iter().all(|&n| n > 0));
    let only_code = Source::Markdown("~~~\ncodeOnly\n~~~".into(), None);
    let settings = Settings {
        markdown_borders: MarkdownBorders {
            code: false,
            mermaid: false,
        },
        ..Default::default()
    };
    let only = Plan::create(Arc::new(only_code), settings, String::new(), &stop)?;
    let pdf = Pdf::read(&only.render(&[0], &stop, |_| {})?)?;
    assert!(pdf.pages[0].text().contains("codeOnly"));
    assert_eq!(body.bytes()?, data.as_bytes());
    Ok(())
}
