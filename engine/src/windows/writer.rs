//! Vector Office export. Each PDF contains just the glyphs it uses and
//! a Unicode map for selection, search and accessibility.
use super::font;
use crate::{Align, Style};
use anyhow::{Context, Result, ensure};
use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::{
    Content, Filter, Finish, Name, Pdf, Rect, Ref, Str,
    types::{CidFontType, FontFlags, SystemInfo, TextRenderingMode, UnicodeCmap},
};
use std::collections::BTreeMap;
use subsetter::GlyphRemapper;
use ttf_parser::{Face, GlyphId};

const ROOT: Ref = Ref::new(1);
const PAGES: Ref = Ref::new(2);
// One resource per face, shared by all pages in this PDF.
struct FontUse {
    id: Ref,
    resource: String,
    base_name: String,
    face: &'static Face<'static>,
    glyphs: GlyphRemapper,
    chars: BTreeMap<u16, char>,
    on_page: bool,
}

fn compress(data: &[u8]) -> Vec<u8> {
    compress_to_vec_zlib(data, 5)
}
fn color(value: u32) -> (f32, f32, f32) {
    let channel = |s: u32| ((value >> s) & 255) as f32 / 255.;
    (channel(16), channel(8), channel(0))
}

pub(crate) struct Writer {
    pdf: Pdf,
    next: Ref,
    pages: Vec<Ref>,
    current: Content,
    width: f32,
    height: f32,
    images: Vec<(String, Ref)>,
    fonts: BTreeMap<&'static str, FontUse>,
    opacity: BTreeMap<(u8, u8), Ref>,
    error: Option<anyhow::Error>,
}

impl Writer {
    pub fn new() -> Result<Self> {
        let mut pdf = Pdf::new();
        pdf.catalog(ROOT).pages(PAGES);
        Ok(Self {
            pdf,
            next: Ref::new(3),
            pages: vec![],
            current: Content::new(),
            width: 0.,
            height: 0.,
            images: vec![],
            fonts: BTreeMap::new(),
            opacity: BTreeMap::new(),
            error: None,
        })
    }
    pub fn page(&mut self, w: f32, h: f32) {
        self.end_page();
        self.width = w;
        self.height = h;
    }
    fn end_page(&mut self) {
        if self.width == 0. {
            return;
        }
        let id = self.next.bump();
        let stream = self.next.bump();
        self.pages.push(id);
        let bytes = std::mem::replace(&mut self.current, Content::new()).finish();
        self.pdf
            .stream(stream, &compress(bytes.as_slice()))
            .filter(Filter::FlateDecode);
        let mut page = self.pdf.page(id);
        page.media_box(Rect::new(0., 0., self.width, self.height))
            .parent(PAGES)
            .contents(stream);
        let mut resources = page.resources();
        if self.fonts.values().any(|f| f.on_page) {
            let mut fonts = resources.fonts();
            for f in self.fonts.values_mut().filter(|f| f.on_page) {
                fonts.pair(Name(f.resource.as_bytes()), f.id);
                f.on_page = false;
            }
        }
        if !self.opacity.is_empty() {
            let mut states = resources.ext_g_states();
            for (&(f, s), id) in &self.opacity {
                states.pair(Name(format!("Q{f}_{s}").as_bytes()), *id);
            }
        }
        if !self.images.is_empty() {
            let mut objects = resources.x_objects();
            for (name, id) in self.images.drain(..) {
                objects.pair(Name(name.as_bytes()), id);
            }
        }
    }
    pub(crate) fn begin_clip(&mut self, [x, y, w, h]: [f32; 4]) {
        self.current
            .save_state()
            .rect(x, self.height - y - h, w, h)
            .clip_nonzero()
            .end_path();
    }
    pub(crate) fn end_clip(&mut self) {
        self.current.restore_state();
    }
    pub(crate) fn transformed(
        &mut self,
        [x, y, w, h]: [f32; 4],
        angle: f32,
        flip: [bool; 2],
        paint: impl FnOnce(&mut Self),
    ) {
        if angle.abs() < 0.01 && !flip[0] && !flip[1] {
            return paint(self);
        }
        let (sin, cos) = (-angle.to_radians()).sin_cos();
        let [sx, sy] = flip.map(|f| if f { -1. } else { 1. });
        let (a, b, c, d) = (sx * cos, sx * sin, -sy * sin, sy * cos);
        let (x, y) = (x + w / 2., self.height - y - h / 2.);
        self.current
            .save_state()
            .transform([a, b, c, d, x - a * x - c * y, y - b * x - d * y]);
        paint(self);
        self.current.restore_state();
    }
    pub(crate) fn vector(
        &mut self,
        rect: [f32; 4],
        points: &[[f32; 2]],
        closed: bool,
        fill: Option<(u32, f32)>,
        line: Option<(u32, f32, f32, bool)>,
    ) {
        if points.len() < 2 || fill.is_none() && line.is_none() {
            return;
        }
        let [x, y, w, h] = rect;
        let [f, s] = [fill.map_or(1., |v| v.1), line.map_or(1., |v| v.2)]
            .map(|v| (v.clamp(0., 1.) * 255.).round() as u8);
        self.current.save_state();
        if f != 255 || s != 255 {
            self.opacity.entry((f, s)).or_insert_with(|| {
                let id = self.next.bump();
                self.pdf
                    .ext_graphics(id)
                    .non_stroking_alpha(f as f32 / 255.)
                    .stroking_alpha(s as f32 / 255.);
                id
            });
            self.current
                .set_parameters(Name(format!("Q{f}_{s}").as_bytes()));
        }
        let content = &mut self.current;
        if let Some((rgb, _)) = fill {
            let (r, g, b) = color(rgb);
            content.set_fill_rgb(r, g, b);
        }
        if let Some((rgb, width, _, dashed)) = line {
            let (r, g, b) = color(rgb);
            let width = width.max(0.05);
            content.set_stroke_rgb(r, g, b).set_line_width(width);
            if dashed {
                content.set_dash_pattern([3. * width, 2. * width], 0.);
            }
        }
        for (i, &[u, v]) in points.iter().enumerate() {
            let (px, py) = (x + w * u, self.height - y - h * v);
            if i == 0 {
                content.move_to(px, py);
            } else {
                content.line_to(px, py);
            }
        }
        if closed {
            content.close_path();
        }
        if fill.is_some() && line.is_some() {
            content.fill_nonzero_and_stroke();
        } else if fill.is_some() {
            content.fill_nonzero();
        } else {
            content.stroke();
        }
        content.restore_state();
    }
    pub fn geom(&mut self, kind: i32, [x, top, w, h]: [f32; 4], col: u32) {
        let (r, g, b) = color(col);
        let y = self.height - top - h;
        let c = &mut self.current;
        c.set_fill_rgb(r, g, b).set_stroke_rgb(r, g, b);
        match kind {
            0 => {
                c.rect(x, y, w, h).fill_nonzero();
            }
            1 => {
                let (cx, cy) = (x + w * 0.5, y + h * 0.5);
                let (kx, ky) = (w * 0.2761424, h * 0.2761424);
                c.move_to(x, cy)
                    .cubic_to(x, cy + ky, cx - kx, y + h, cx, y + h)
                    .cubic_to(cx + kx, y + h, x + w, cy + ky, x + w, cy)
                    .cubic_to(x + w, cy - ky, cx + kx, y, cx, y)
                    .cubic_to(cx - kx, y, x, cy - ky, x, cy)
                    .close_path()
                    .fill_nonzero();
            }
            2 => {
                c.move_to(x, y)
                    .line_to(x + w * 0.5, y + h)
                    .line_to(x + w, y)
                    .close_path()
                    .fill_nonzero();
            }
            3 => {
                c.set_line_width(1.)
                    .move_to(x, y + h)
                    .line_to(x + w, y)
                    .stroke();
            }
            _ => {
                c.set_line_width(0.5).rect(x, y, w, h).stroke();
            }
        }
    }
    pub fn picture(&mut self, bytes: &[u8], [x, y, w, h]: [f32; 4]) {
        if self.error.is_some() {
            return;
        }
        let image = match image::load_from_memory(bytes) {
            Ok(i) => i,
            Err(e) => {
                self.error = Some(e.into());
                return;
            }
        };
        let (iw, ih) = (image.width() as i32, image.height() as i32);
        let id = self.next.bump();
        let name = format!("I{}", self.images.len());
        let mask = if image.color().has_alpha() {
            let alpha: Vec<u8> = image.to_rgba8().chunks_exact(4).map(|v| v[3]).collect();
            let mid = self.next.bump();
            let buf = compress(&alpha);
            let mut a = self.pdf.image_xobject(mid, &buf);
            a.filter(Filter::FlateDecode);
            a.width(iw).height(ih).bits_per_component(8);
            a.color_space().device_gray();
            Some(mid)
        } else {
            None
        };
        let rgb;
        let (filter, data) =
            if bytes.starts_with(&[0xff, 0xd8]) && image.color() == image::ColorType::Rgb8 {
                (Filter::DctDecode, bytes)
            } else {
                rgb = compress(image.to_rgb8().as_raw());
                (Filter::FlateDecode, rgb.as_slice())
            };
        let mut obj = self.pdf.image_xobject(id, data);
        obj.filter(filter);
        obj.width(iw).height(ih).bits_per_component(8);
        obj.color_space().device_rgb();
        if let Some(mask) = mask {
            obj.s_mask(mask);
        }
        self.current
            .save_state()
            .transform([w, 0., 0., h, x, self.height - y - h])
            .x_object(Name(name.as_bytes()))
            .restore_state();
        self.images.push((name, id));
    }
    pub fn advance(&self, text: &str, style: Style) -> f32 {
        let mut width = 0.0;
        let (_, face) = font::select(style.font, text);
        font::lines(face, text, style.size, f32::MAX, |_, _, w| width = w);
        width
    }
    pub fn line_at(&mut self, s: &str, mut r: [f32; 4], style: Style, baseline: Option<f32>) {
        if let Some(b) = baseline {
            r[1] += b - style.size;
        }
        self.line(s, r, style);
    }
    pub fn line(&mut self, s: &str, r: [f32; 4], style: Style) {
        self.draw_text(s, r, style, true, false);
    }
    pub fn text(&mut self, s: &str, r: [f32; 4], style: Style, draw: bool) -> f32 {
        self.draw_text(s, r, style, draw, true)
    }
    fn draw_text(
        &mut self,
        s: &str,
        [x, top, w, h]: [f32; 4],
        style: Style,
        draw: bool,
        wrap: bool,
    ) -> f32 {
        let size = style.size.clamp(1., 512.);
        let y = self.height - top;
        let c = &mut self.current;
        let (r, g, b) = color(style.color);
        if draw {
            c.save_state()
                .rect(x, y - h, w, h)
                .clip_nonzero()
                .end_path();
            c.set_fill_rgb(r, g, b).set_stroke_rgb(r, g, b);
        }
        let (family, face) = font::select(style.font, s);
        let mut font = None;
        if draw {
            let n = self.fonts.len();
            font = Some(self.fonts.entry(family).or_insert_with(|| FontUse {
                id: self.next.bump(),
                resource: format!("QF{n}"),
                // The fixed face list has fewer than 26 entries.
                base_name: format!(
                    "QNGBA{}+{}",
                    (b'A' + n as u8) as char,
                    family.replace(' ', "")
                ),
                face,
                glyphs: GlyphRemapper::new(),
                chars: BTreeMap::new(),
                on_page: false,
            }));
        }
        let height = font::lines(
            face,
            s,
            size,
            if wrap { w } else { f32::MAX },
            |dy, glyphs, width| {
                let Some(f) = font.as_deref_mut() else {
                    return;
                };
                if dy >= h || glyphs.is_empty() {
                    return;
                }
                let x = x + match style.align {
                    Align::Left => 0.,
                    Align::Center => (w - width) * 0.5,
                    Align::Right => w - width,
                };
                let baseline = y - size - dy;
                f.on_page = true;
                let mut encoded = Vec::with_capacity(glyphs.len() * 2);
                for &(id, ch) in glyphs {
                    let cid = f.glyphs.remap(id.0);
                    f.chars.entry(cid).or_insert(ch);
                    encoded.extend_from_slice(&cid.to_be_bytes());
                }
                let skew = if style.italic { 0.18 } else { 0. };
                c.set_line_width(size * 0.028)
                    .begin_text()
                    .set_font(Name(f.resource.as_bytes()), size);
                if style.bold {
                    c.set_text_rendering_mode(TextRenderingMode::FillStroke);
                }
                c.set_text_matrix([1., 0., skew, 1., x, baseline])
                    .show(Str(&encoded))
                    .end_text();
                if style.underline {
                    let below = baseline - size * 0.12;
                    c.set_line_width(size * 0.05)
                        .move_to(x, below)
                        .line_to(x + width, below)
                        .stroke();
                }
            },
        );
        if draw {
            c.restore_state();
        }
        height
    }
    pub fn finish(mut self) -> Result<Vec<u8>> {
        if let Some(e) = self.error.take() {
            return Err(e.context("导出 PDF 图片失败"));
        }
        self.end_page();
        ensure!(!self.pages.is_empty(), "没有可导出的 PDF 页面");
        for font in self.fonts.values() {
            font.embed(&mut self.pdf, &mut self.next)?;
        }
        self.pdf
            .pages(PAGES)
            .count(self.pages.len() as i32)
            .kids(self.pages);
        Ok(self.pdf.finish())
    }
}

impl FontUse {
    fn embed(&self, pdf: &mut Pdf, next: &mut Ref) -> Result<()> {
        if self.chars.is_empty() {
            return Ok(());
        }
        let font = Name(self.base_name.as_bytes());
        let [cid_ref, desc, file, cmap] = std::array::from_fn(|_| next.bump());
        let system = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        };
        pdf.type0_font(self.id)
            .base_font(font)
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid_ref)
            .to_unicode(cmap);
        let mut cid = pdf.cid_font(cid_ref);
        cid.subtype(CidFontType::Type2)
            .base_font(font)
            .system_info(system)
            .font_descriptor(desc)
            .cid_to_gid_map_predefined(Name(b"Identity"));
        let k = 1000. / (self.face.units_per_em() as f32);
        let widths = self
            .glyphs
            .remapped_gids()
            .map(|g| self.face.glyph_hor_advance(GlyphId(g)).unwrap_or_default() as f32 * k);
        cid.widths().consecutive(0, widths);
        cid.finish();
        let bounds = self.face.global_bounding_box();
        pdf.font_descriptor(desc)
            .name(font)
            .flags(FontFlags::SYMBOLIC)
            .bbox(Rect::new(
                bounds.x_min as f32 * k,
                bounds.y_min as f32 * k,
                bounds.x_max as f32 * k,
                bounds.y_max as f32 * k,
            ))
            .ascent(self.face.ascender() as f32 * k)
            .descent(self.face.descender() as f32 * k)
            .cap_height(self.face.capital_height().unwrap_or(self.face.ascender()) as f32 * k)
            .italic_angle(0.)
            .stem_v(80.)
            .font_file2(file);
        let subset = subsetter::subset(self.face.raw_face().data, 0, &self.glyphs)
            .context("无法嵌入 PDF 字体")?;
        let data = compress(&subset);
        let mut stream = pdf.stream(file, &data);
        stream.filter(Filter::FlateDecode);
        stream.pair(Name(b"Length1"), subset.len() as i32);
        stream.finish();
        let mut map = UnicodeCmap::new(
            Name(b"Qingban-UCS"),
            SystemInfo {
                ordering: Str(b"UCS"),
                ..system
            },
        );
        for (&cid, &ch) in &self.chars {
            map.pair(cid, ch);
        }
        let map = compress(map.finish().as_slice());
        pdf.stream(cmap, &map).filter(Filter::FlateDecode);
        Ok(())
    }
}
