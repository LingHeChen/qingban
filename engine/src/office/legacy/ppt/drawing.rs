use super::*;
use crate::Picture;
mod table;

// Coordinates are in eighths of a point until a group establishes its own
// child coordinate system. The short ClientAnchor stores top before left.
#[derive(Clone, Copy)]
struct Transform {
    scale: [f32; 2],
    offset: [f32; 2],
}
impl Transform {
    fn rect(self, points: [f32; 4]) -> [f32; 4] {
        let [x, y, r, b] = points;
        let [sx, sy] = self.scale;
        [
            self.offset[0] + x.min(r) * sx,
            self.offset[1] + y.min(b) * sy,
            (r - x).abs() * sx,
            (b - y).abs() * sy,
        ]
    }
    fn child(self, rect: [f32; 4], bounds: [f32; 4]) -> Self {
        let [x, y, w, h] = self.rect(rect);
        let [left, top, right, bottom] = bounds;
        if right <= left || bottom <= top {
            return self;
        }
        let sx = w / (right - left);
        let sy = h / (bottom - top);
        Self {
            scale: [sx, sy],
            offset: [x - left * sx, y - top * sy],
        }
    }
}
fn anchor(b: &[u8], client: bool) -> Result<[f32; 4]> {
    let mut points = [0.; 4];
    for (i, v) in points.iter_mut().enumerate() {
        *v = if b.len() == 8 {
            word(b, 2 * i)? as i16 as f32
        } else {
            dword(b, 4 * i)? as i32 as f32
        };
    }
    if client {
        points.swap(0, 1);
    }
    Ok(points)
}
fn color(raw: usize) -> Option<u32> {
    if raw >> 24 != 0 {
        return None;
    }
    Some(((raw as u32 & 255) << 16) | (raw as u32 & 0xff00) | ((raw as u32 >> 16) & 255))
}
#[derive(Default)]
struct Object<'a> {
    preset: usize,
    flags: usize,
    table: usize,
    line_color: Option<u32>,
    line_width: Option<f32>,
    dashed: bool,
    no_line: bool,
    align: usize,
    anchor: Option<[f32; 4]>,
    bounds: Option<[f32; 4]>,
    fill: Option<u32>,
    no_fill: bool,
    picture: Option<usize>,
    text: Option<Record<'a>>,
    inset: [f32; 2],
}
impl<'a> Object<'a> {
    fn read(r: Record<'a>, palette: &[u32]) -> Result<Self> {
        let mut obj = Self::default();
        for atom in r.children() {
            let a = atom?;
            let b = a.data;
            match a.kind {
                0xf009 => obj.bounds = Some(anchor(b, false)?),
                0xf00a => {
                    obj.preset = a.instance;
                    obj.flags = dword(b, 4)?;
                }
                0xf00b | 0xf121 | 0xf122 => {
                    for prop in slice(b, 0, a.instance * 6)?.chunks_exact(6) {
                        let id = word(prop, 0)?;
                        if id & 0x8000 != 0 {
                            continue;
                        }
                        let v = dword(prop, 2)?;
                        match id & 0x3fff {
                            0x81 | 0x82 => {
                                obj.inset[(id & 0x3fff) - 0x81] =
                                    (v as i32 as f32 / 12700.).clamp(0., 1024.)
                            }
                            0x87 => obj.align = v,
                            0x39f => obj.table = v,
                            0x1c0 => {
                                obj.line_color = if v >> 24 == 8 {
                                    palette.get(v & 255).copied()
                                } else {
                                    color(v)
                                }
                            }
                            0x1cb => obj.line_width = Some((v as f32 / 12700.).clamp(0.1, 24.)),
                            0x1ce => obj.dashed = v != 0,
                            0x1ff if v & 0x80000 != 0 => obj.no_line = v & 8 == 0,
                            0x104 => obj.picture = Some(v),
                            0x186 if v != 0 && obj.picture.is_none() => obj.picture = Some(v),
                            0x181 => {
                                obj.fill = if v >> 24 == 8 {
                                    palette.get(v & 255).copied()
                                } else {
                                    color(v)
                                }
                            }
                            0x1bf if v & 0x100000 != 0 => obj.no_fill = v & 0x10 == 0,
                            _ => {}
                        }
                    }
                }
                0xf00d => obj.text = Some(a),
                0xf00f | 0xf010 => obj.anchor = Some(anchor(b, a.kind == 0xf010)?),
                _ => {}
            }
        }
        if obj.no_fill {
            obj.fill = None;
        }
        Ok(obj)
    }
}

struct Canvas<'a, 'r> {
    slide: Slide,
    page: &'a Page<'a>,
    used: BTreeSet<usize>,
    palette: Vec<u32>,
    pictures: &'a [Option<Picture>],
    size: [f32; 2],
    reader: &'a mut Reader<'r>,
    budget: &'a mut usize,
}
impl Canvas<'_, '_> {
    fn fallback(&self) -> [f32; 4] {
        let [w, h] = self.size;
        let row = self.slide.shapes.len();
        let step = (h * 0.88 / self.page.outline.len().max(4) as f32).max(12.);
        [w * 0.06, h * 0.06 + row as f32 * step, w * 0.88, step]
    }
    fn push(&mut self, shape: Shape) -> Result<()> {
        ensure!(self.slide.shapes.len() < 8192, "单页对象过多");
        *self.budget = self
            .budget
            .checked_sub(1024 + shape.image.as_ref().map_or(0, |p| p.bytes.len()))
            .context("演示文稿展开后过大")?;
        self.slide.shapes.push(shape);
        Ok(())
    }
    fn label(&mut self, obj: &Object<'_>) -> Result<(String, Style)> {
        let mut content = None;
        if let Some(box_record) = obj.text {
            let mut block = text::Block::default();
            for atom in box_record.children() {
                let a = atom?;
                if a.kind == 0xf9e {
                    let i = dword(a.data, 0)?;
                    if let Some(outline) = self.page.outline.get(i) {
                        self.used.insert(i);
                        content = Some(outline.read(self.budget, &self.palette)?);
                    }
                } else {
                    block.accept(a)?;
                }
            }
            if content.is_none() {
                content = Some(block.read(self.budget, &self.palette)?);
            }
        }
        Ok(content.unwrap_or_default())
    }
    fn paint(&mut self, obj: Object<'_>, transform: Transform) -> Result<()> {
        if obj.flags & 0x8 != 0 {
            return Ok(());
        }
        if obj.flags & 0x400 != 0 {
            if let Some(color) = obj.fill {
                self.slide.background = color;
            }
            if let Some(i) = obj.picture {
                if let Some(Some(pic)) = self.pictures.get(i) {
                    let [w, h] = self.size;
                    let mut background = Shape::image(pic.clone(), w, h);
                    (background.x, background.y, background.w, background.h) = (0., 0., w, h);
                    self.push(background)?;
                    self.slide.shapes.rotate_right(1);
                } else {
                    self.reader.warn("部分背景图片未导入");
                }
            }
            return Ok(());
        }
        let (text, style) = self.label(&obj)?;
        let image = obj.picture.and_then(|i| self.pictures.get(i)?.clone());
        if obj.picture.is_some() && image.is_none() {
            self.reader.warn("部分图片或嵌入对象未导入");
        }
        if text.is_empty() && image.is_none() && obj.fill.is_none() && obj.preset != 20 {
            return Ok(());
        }
        let [x, y, w, h] = obj
            .anchor
            .map(|a| transform.rect(a))
            .unwrap_or_else(|| self.fallback());
        ensure!(
            [x, y, w, h]
                .iter()
                .all(|n| n.is_finite() && n.abs() < 100_000.),
            "PPT 图形坐标异常"
        );
        let mut shape = Shape::textbox(x, y, w.max(0.5), h.max(0.5), &text);
        shape.style = style;
        shape.inset = obj.inset;
        shape.fill = obj.fill;
        shape.geom = match obj.preset {
            3 => Geometry::Ellipse,
            5 | 6 => Geometry::Triangle,
            20 => Geometry::Line,
            _ => Geometry::Rect,
        };
        shape.image = image;
        shape.editable = shape.image.is_none();
        self.push(shape)
    }

    fn group(&mut self, r: Record<'_>, mut transform: Transform, depth: usize) -> Result<()> {
        ensure!(depth < 32, "PPT 图形嵌套过深");
        for record in r.children() {
            self.reader.progress.check()?;
            let record = record?;
            match record.kind {
                0xf002 | 0xf003 => self.group(record, transform, depth + 1)?,
                0xf004 => {
                    let obj = Object::read(record, &self.palette)?;
                    if obj.flags & 1 != 0 {
                        if let (Some(rect), Some(bounds)) = (obj.anchor, obj.bounds) {
                            transform = transform.child(rect, bounds);
                            if obj.table & 1 != 0 && r.kind == 0xf003 {
                                if let Some(frame) = self.table(r, transform, obj.table & 4 != 0)? {
                                    return self.push(frame);
                                }
                                self.reader.warn("部分旧版表格按独立图形导入");
                            }
                        }
                    } else {
                        self.paint(obj, transform)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
pub(super) fn slide(
    src: Record<'_>,
    page: &Page<'_>,
    pictures: &[Option<Picture>],
    size: [f32; 2],
    budget: &mut usize,
    reader: &mut Reader<'_>,
) -> Result<Slide> {
    let mut canvas = Canvas {
        slide: Slide::blank(),
        page,
        used: BTreeSet::new(),
        palette: Vec::new(),
        pictures,
        size,
        reader,
        budget,
    };
    for item in src.children() {
        let record = item?;
        if record.kind == 0x7f0 && record.instance == 1 && record.data.len() == 32 {
            for c in record.data.chunks_exact(4) {
                canvas
                    .palette
                    .push(u32::from_be_bytes([0, c[0], c[1], c[2]]));
            }
            break;
        }
    }
    let transform = Transform {
        scale: [0.125; 2],
        offset: [0.; 2],
    };
    for atom in src.children() {
        let atom = atom?;
        if atom.kind == 0x40c {
            canvas.group(atom, transform, 0)?;
        }
    }
    for (i, block) in page.outline.iter().enumerate() {
        if !canvas.used.contains(&i) {
            let (text, style) = block.read(canvas.budget, &canvas.palette)?;
            if !text.is_empty() && !canvas.slide.shapes.iter().any(|s| s.text == text) {
                let [x, y, w, h] = canvas.fallback();
                let mut shape = Shape::textbox(x, y, w, h, &text);
                shape.style = style;
                canvas.push(shape)?;
                canvas.reader.warn("部分大纲文本已重新排版");
            }
        }
    }
    Ok(canvas.slide)
}
