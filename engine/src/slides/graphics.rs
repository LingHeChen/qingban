//! Cached drawings are read-only within a graphic frame. Never flatten their
//! XML into the slide or access an external workbook or diagram data source.
use super::{
    drawing::{Canvas, Layer},
    text::TextSource,
    *,
};

pub(super) fn block([x, y, w, h]: [f32; 4], fill: Option<u32>) -> Shape {
    let mut s = Shape::textbox(x, y, w.max(0.01), h.max(0.01), "");
    s.editable = false;
    s.fill = fill;
    Arc::make_mut(&mut s.design).locked = true;
    s
}
pub(super) fn rule(color: u32, width: f32) -> Outline {
    Outline {
        color,
        width,
        alpha: 1.,
        start_arrow: false,
        end_arrow: false,
        dashed: false,
    }
}
pub(super) fn caption(
    s: &mut Shape,
    label: &str,
    size: f32,
    color: u32,
    align: Align,
    latin: &str,
) {
    let style = Style {
        size,
        color,
        align,
        ..Default::default()
    };
    s.style = style;
    s.text = label.to_owned();
    let run = Run {
        style,
        range: 0..label.len(),
        latin: latin.to_string(),
        east_asian: String::new(),
        alpha: 1.,
        strike: false,
        uppercase: false,
        symbol: false,
        highlight: None,
        field: None,
    };
    let p = Paragraph {
        runs: vec![run],
        align,
        justify: false,
        tab_interval: 72.,
        tab_stops: vec![],
        indent: 0.,
        left: 0.,
        right: 0.,
        before: 0.,
        after: 0.,
        line_height: 1.1,
        bullet: None,
        bullet_color: None,
        bullet_scale: 1.,
        font_size: size,
    };
    Arc::make_mut(&mut s.design).text = Some(RichText {
        original: s.text.clone(),
        base: style,
        paragraphs: vec![p],
        anchor: Anchor::Center,
        fit: true,
        wrap: true,
        ..Default::default()
    });
}

pub(super) fn path(
    vertices: Vec<[f32; 2]>,
    fill: Option<u32>,
    outline: Option<Outline>,
    closed: bool,
) -> Option<Shape> {
    if vertices.len() < 2 || (fill.is_none() && outline.is_none()) {
        return None;
    }
    let mut min = vertices[0];
    let mut max = vertices[0];
    for v in &vertices {
        for axis in 0..2 {
            min[axis] = min[axis].min(v[axis]);
            max[axis] = max[axis].max(v[axis]);
        }
    }
    let [x, y] = min;
    let mut s = block([x, y, max[0] - x, max[1] - y], fill);
    let vertices = vertices
        .into_iter()
        .map(|[a, b]| [(a - x) / s.w, (b - y) / s.h])
        .collect();
    let d = Arc::make_mut(&mut s.design);
    d.outline = outline;
    d.contours.push(Contour {
        vertices,
        closed,
        fill: fill.is_some(),
        stroke: outline.is_some(),
    });
    Some(s)
}

/// Use the Office generated drawing when present. Its shape IDs refer to
/// a different part and must not participate in slide timing or editing.
fn cached_diagram(parent: &mut Canvas<'_, '_>, path: &str, [w, h]: [f32; 2]) -> Option<Group> {
    let xml = parent.pkg.xml(path).ok()?;
    let doc = Document::parse(&xml).ok()?;
    let root = doc.root_element();
    if !tag(root, "drawing") {
        return None;
    }
    let tree = child(root, "spTree")?;
    let links = Relations::new();
    let layer = Layer {
        path,
        root,
        links: &links,
    };
    let mut drawing = Canvas {
        pkg: parent.pkg,
        sources: &[layer],
        theme_part: None,
        size: [w, h],
        pictures: parent.pictures,
        remaining: parent.remaining,
        unsupported: parent.unsupported,
        text: TextSource {
            theme: parent.text.theme,
            master: None,
            presentation: None,
            index: parent.text.index,
        },
    };
    let mut objects = vec![];
    for n in drawing_nodes(tree) {
        let mut object = drawing.object(layer, n, 0).ok()?;
        let d = Arc::make_mut(&mut object.design);
        d.id = 0;
        d.locked = true;
        // Office's left-facing SmartArt labels keep the text upright.
        if d.preset == "homePlate" && (d.rotation.abs() - 180.).abs() < 0.01 {
            d.rotation = 0.;
            let tip = (0.5 * object.h / object.w).clamp(0., 0.5);
            d.contours = vec![Contour {
                vertices: vec![[0., 0.5], [tip, 0.], [1., 0.], [1., 1.], [tip, 1.]],
                closed: true,
                fill: true,
                stroke: true,
            }];
        }
        if let Some(rich) = &mut d.text {
            rich.fit = true;
        }
        objects.push(object);
    }
    (!objects.is_empty()).then_some(Group {
        space: [0., 0., w, h],
        objects,
    })
}

pub(super) fn diagram(
    parent: &mut Canvas<'_, '_>,
    layer: Layer<'_>,
    ids: Node,
    size: [f32; 2],
) -> Option<Group> {
    let part = |name: &str| layer.links.get(attr(ids, name)?);
    let data = parent.pkg.xml(part("dm")?).ok()?;
    let doc = Document::parse(&data).ok()?;
    let root = doc.root_element();
    if let Some(drawing) = desc(root, "dataModelExt")
        .and_then(|n| attr(n, "relId"))
        .and_then(|i| layer.links.get(i))
        && let Some(g) = cached_diagram(parent, drawing, size)
    {
        return Some(g);
    }
    // Some producers write an empty drawing. Only infer a layout when its
    // diagram schema is recognized, retaining one level of child cells.
    let xml = parent.pkg.xml(part("lo")?).ok()?;
    let layout = Document::parse(&xml).ok()?;
    if !attr(layout.root_element(), "uniqueId")?.ends_with("/hList3") {
        return None;
    }
    let mut nodes = vec![];
    for n in child(root, "ptLst")?
        .children()
        .filter(|n| tag(*n, "pt") && attr(*n, "type").unwrap_or("node") == "node")
    {
        let id = attr(n, "modelId")?;
        let value = n
            .descendants()
            .filter(|t| tag(*t, "t") && t.tag_name().namespace() != n.tag_name().namespace())
            .filter_map(|t| t.text())
            .collect::<String>();
        if nodes.len() >= 128 || value.len() > 4096 {
            return None;
        }
        nodes.push((id, value));
    }
    let [(head, title), cells @ ..] = nodes.as_slice() else {
        return None;
    };
    if cells.is_empty() {
        return None;
    }
    let links = child(root, "cxnLst")?;
    if !cells.iter().all(|(id, _)| {
        links
            .children()
            .any(|c| attr(c, "srcId") == Some(*head) && attr(c, "destId") == Some(*id))
    }) {
        return None;
    }
    let [w, h] = size;
    let accent = parent.text.theme.value("accent1").unwrap_or(0x4f81bd);
    let dark = blend(accent, 0, 0.1);
    let mut header = block([0., 0., w, h * 0.3 - 1.], Some(dark));
    let font = parent.text.theme.font("+mn-lt", false);
    caption(&mut header, title, 16., 0xffffff, Align::Center, &font);
    let mut objects = vec![header];
    let cell_width = w / cells.len() as f32;
    for (i, (_, v)) in cells.iter().enumerate() {
        let mut s = block(
            [i as f32 * cell_width, h * 0.3, cell_width - 1., 0.625 * h],
            Some(accent),
        );
        caption(&mut s, v, 16., 0xffffff, Align::Center, &font);
        objects.push(s);
    }
    objects.push(block([0., 0.925 * h + 1., w, 0.075 * h - 1.], Some(dark)));
    *parent.remaining = parent.remaining.checked_sub(objects.len())?;
    Some(Group {
        space: [0., 0., w, h],
        objects,
    })
}

/// Resolve a theme's two colors once per bitmap. The result is a display
/// resource. Its source relationship and the stored image are never changed.
pub(super) fn duotone(
    pic: &Picture,
    dark: Stop,
    light: Stop,
    budget: &mut usize,
) -> Option<Picture> {
    let cost = ((pic.width / 0.75).round() as usize * (pic.height / 0.75).round() as usize)
        .div_ceil(256)
        + 32;
    *budget = budget.checked_sub(cost)?;
    let mut image = image::load_from_memory(&pic.bytes).ok()?.into_rgba8();
    let table: [[u8; 4]; 256] = std::array::from_fn(|i| {
        let t = i as f32 / 255.;
        let [_, r, g, b] = blend(dark.color, light.color, t).to_be_bytes();
        [
            r,
            g,
            b,
            (255. * (dark.alpha * (1. - t) + light.alpha * t)).round() as u8,
        ]
    });
    for pixel in image.pixels_mut() {
        let [r, g, b, a] = pixel.0.map(usize::from);
        let y = (299 * r + 587 * g + 114 * b + 500) / 1000;
        let [r, g, b, alpha] = table[y];
        pixel.0 = [r, g, b, ((a * usize::from(alpha) + 127) / 255) as u8];
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    Picture::from_bytes(bytes.into_inner()).ok()
}

/// Compose repeating backgrounds only once per source, shape and extent.
/// The slide's XML relationship still points to the original image on save.
pub(super) fn tile(
    pic: &Picture,
    design: &Design,
    size: [f32; 2],
    tile: Node,
    budget: &mut usize,
) -> Option<Picture> {
    let [w, h] = size;
    let s = (2048. / w.max(h)).min(3.);
    let [width, height] = [w, h].map(|n| (n * s).round().clamp(1., 2048.) as u32);
    let preset = design.preset.as_str();
    let paths = design
        .contours
        .iter()
        .filter(|c| c.fill)
        .collect::<Vec<_>>();
    let complexity = paths
        .iter()
        .map(|c| c.vertices.len())
        .sum::<usize>()
        .div_ceil(12)
        .max(1);
    let cost = (width as usize * height as usize)
        .div_ceil(256)
        .checked_mul(complexity)?
        + 32;
    *budget = budget.checked_sub(cost)?;
    let source = image::load_from_memory(&pic.bytes).ok()?.into_rgba8();
    let tw = pic.width * theme::fraction(tile, "sx").unwrap_or(1.).clamp(0.001, 100.);
    let th = pic.height * theme::fraction(tile, "sy").unwrap_or(1.).clamp(0.001, 100.);
    let alignment = attr(tile, "algn").unwrap_or("tl");
    let anchor = match alignment {
        "tl" => [0., 0.],
        "t" => [0.5, 0.],
        "tr" => [1., 0.],
        "l" => [0., 0.5],
        "r" => [1., 0.5],
        "bl" => [0., 1.],
        "b" => [0.5, 1.],
        "br" => [1., 1.],
        _ => [0.5, 0.5],
    };
    let start = [
        points(tile, "tx").unwrap_or(0.) + anchor[0] * (w - tw),
        points(tile, "ty").unwrap_or(0.) + anchor[1] * (h - th),
    ];
    let flip = attr(tile, "flip").unwrap_or("");
    let sample = |p: f32, axis: &str| {
        if (flip == axis || flip == "xy") && p.floor().rem_euclid(2.) > 0. {
            1. - p.rem_euclid(1.)
        } else {
            p.rem_euclid(1.)
        }
    };
    let vertices = preset_vertices(preset);
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        let u = (x as f32 + 0.5) / width as f32;
        let v = (y as f32 + 0.5) / height as f32;
        let inside = if !paths.is_empty() {
            paths.iter().any(|c| inside_polygon(&c.vertices, [u, v]))
        } else if preset == "ellipse" {
            (u - 0.5).hypot(v - 0.5) < 0.5
        } else {
            inside_polygon(vertices, [u, v])
        };
        if !inside {
            return image::Rgba([0; 4]);
        }
        let a = sample((w * u - start[0]) / tw, "x");
        let b = sample((h * v - start[1]) / th, "y");
        let mut pixel =
            image::imageops::sample_bilinear(&source, a, b).unwrap_or(image::Rgba([0; 4]));
        pixel[3] = (pixel[3] as f32 * design.image_alpha.unwrap_or(1.)).round() as u8;
        pixel
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    Picture::from_bytes(bytes.into_inner()).ok()
}
