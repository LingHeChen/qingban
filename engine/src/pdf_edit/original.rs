//! Locate and change actual text-showing operands in a page's content streams.
//! A PDF text object is a sequence of positioned runs, not a paragraph. Work
//! on adjacent same-style runs, leaving images, other operators and shared resources
//! untouched. Unknown encodings and text used for clipping are never guessed.
mod font;
mod fragments;
mod lines;
pub(super) mod stream;

use super::{Content, Id, Item, Space, layout};
use anyhow::{Context, Result, ensure};
use font::Font;
use lopdf::{
    Dictionary, Document, Object, ObjectId, StringFormat,
    content::{Content as Operators, Operation},
};
use std::collections::{BTreeMap, HashMap};
use stream::Patch;

pub(super) const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn scan(doc: &Document, page: ObjectId, space: Space) -> Result<Vec<Item>> {
    scan_with_fonts(doc, page, space, None)
}

pub(super) fn scan_with_fonts(
    doc: &Document,
    page: ObjectId,
    space: Space,
    cache: Option<&super::Cache>,
) -> Result<Vec<Item>> {
    let resources = cache.and_then(|_| Resources::read(doc, page).ok());
    let mut fonts = HashMap::new();
    let mut items = Vec::new();
    lines::each(doc, page, space, false, |line| {
        if let Some(resources) = resources.as_ref()
            && let Id::Original(index) = line.item.id
            && let Some(font) = resources.lookup(b"Font", &line.font)
            && let Ok(base) = font.get(b"BaseFont").and_then(Object::as_name)
            && base.len() <= 256
        {
            let base = if base.len() > 7
                && base[6] == b'+'
                && base[..6].iter().all(u8::is_ascii_uppercase)
            {
                &base[7..]
            } else {
                base
            };
            let name = String::from_utf8_lossy(base);
            if !name.trim().is_empty() && !name.chars().any(char::is_control) {
                fonts.insert(index, name.into_owned());
            }
        }
        items.push(line.item);
        Ok(true)
    })?;
    if let Some(cache) = cache {
        let _ = cache.fonts.set(fonts);
    }
    Ok(items)
}

/// Calculate all edits against the same text matrices. Each content stream
/// is rewritten just once, even when a page contains hundreds of matches.
/// For a font substitution, return the *actual* original baseline, including
/// text rise and page transformations, so it can be preserved precisely.
pub(super) fn change_many(
    doc: &mut Document,
    page: ObjectId,
    space: Space,
    edits: &HashMap<Id, (&Item, Option<&Item>)>,
    items: &[Item],
) -> Result<HashMap<Id, layout::Original>> {
    if edits.is_empty() {
        return Ok(HashMap::new());
    }
    // Collapse a changed line into the first command, compensating each
    // old advance. Later commands that used the same text cursor stay put.
    let mut members = HashMap::new();
    let mut found = 0;
    lines::each(doc, page, space, false, |line| {
        if let Some(&(before, _)) = edits.get(&line.item.id) {
            ensure!(before == &line.item, "所选文字已变化，请重新选择");
            let Id::Original(first) = before.id else {
                unreachable!()
            };
            for n in first..=line.last {
                members.insert(Id::Original(n), before.id);
            }
            found += 1;
        }
        Ok(found < edits.len())
    })?;
    ensure!(found == edits.len(), "找不到对应原文字，请重新选择");
    let mut patches = BTreeMap::new();
    let mut processed = 0;
    let mut fallback = HashMap::new();
    walk(doc, page, space, |item, target| {
        let Some(&owner) = members.get(&item.id) else {
            return Ok(true);
        };
        let (before, after) = if owner == item.id {
            edits[&owner]
        } else {
            (&item, None)
        };
        let max_width = if after.is_some() && target.horizontal() {
            layout::available(before, items, space, target.following)
        } else {
            f32::INFINITY
        };
        let (replacement, finished) = target.replacement(before, after, max_width)?;
        if !finished {
            let [_, baseline] = target.matrix.point(space, 0., target.style.rise);
            fallback.insert(
                item.id,
                layout::Original {
                    baseline,
                    max_width,
                },
            );
        }
        let patch = patches
            .entry((target.slot, target.operation))
            .or_insert_with(|| Patch {
                slot: target.slot,
                operation: target.operation,
                replacement: target.split.unwrap_or_default().to_vec(),
            });
        if target.split.is_some() {
            patch.replacement[target.sub] = replacement;
        } else {
            patch.replacement.push(replacement);
        }
        processed += 1;
        Ok(processed < members.len())
    })?;
    ensure!(processed == members.len(), "找不到对应原文字，请重新选择");
    stream::rewrite_text(doc, page, patches.into_values().collect())?;
    Ok(fallback)
}

#[cfg(test)]
fn change(
    doc: &mut Document,
    page: ObjectId,
    space: Space,
    before: &Item,
    after: Option<&Item>,
) -> Result<bool> {
    Ok(change_many(
        doc,
        page,
        space,
        &HashMap::from([(before.id, (before, after))]),
        &[],
    )?
    .is_empty())
}

pub(super) fn find(
    doc: &Document,
    page: ObjectId,
    space: Space,
    mut visit: impl FnMut(Item, Option<Vec<super::search::Glyph>>) -> bool,
) -> Result<()> {
    lines::each(doc, page, space, true, |line| {
        Ok(visit(line.item, line.glyphs))
    })
}

fn number(v: &Object) -> Option<f64> {
    v.as_float_f64().ok().filter(|n| n.is_finite())
}
pub(super) fn numbers<const N: usize>(args: &[Object]) -> Result<[f64; N]> {
    ensure!(args.len() == N, "本页文字指令参数数量异常");
    let mut values = [0.; N];
    for (v, a) in values.iter_mut().zip(args) {
        *v = number(a).context("本页文字位置无法识别")?;
    }
    Ok(values)
}

#[derive(Clone, Copy)]
pub(super) struct Matrix(pub(super) [f64; 6]);
impl Matrix {
    pub(super) const UNIT: Self = Self([1., 0., 0., 1., 0., 0.]);
    pub(super) fn concat(self, [u, v, w, h, x, y]: [f64; 6]) -> Self {
        let [a, b, c, d, e, f] = self.0;
        Self([
            a * u + c * v,
            b * u + d * v,
            a * w + c * h,
            b * w + d * h,
            a * x + c * y + e,
            b * x + d * y + f,
        ])
    }
    fn translate(self, x: f64, y: f64) -> Self {
        self.concat([1., 0., 0., 1., x, y])
    }
    pub(super) fn point(self, space: Space, x: f64, y: f64) -> [f32; 2] {
        let [a, b, c, d, e, f] = self.0;
        space.to_view([(a * x + c * y + e) as f32, (b * x + d * y + f) as f32])
    }
    pub(super) fn rect(self, space: Space, bounds: [f64; 4]) -> [f32; 4] {
        let [left, bottom, right, top] = bounds;
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for x in [left, right] {
            for y in [bottom, top] {
                let p = self.point(space, x, y);
                if !p.into_iter().all(f32::is_finite) {
                    return [0.; 4];
                }
                for a in 0..2 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
        }
        [lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]]
    }
}

// q/Q save the text parameters and transformation, not Tm or Tlm.
#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Vec<u8>,
    size: f64,
    scale: f64,
    spacing: f64,
    word: f64,
    rise: f64,
    leading: f64,
    mode: i64,
    color: u32,
    visible_fill: bool,
    visible_stroke: bool,
}
impl State {
    fn new() -> Self {
        Self {
            ctm: Matrix::UNIT,
            font: Vec::new(),
            size: 0.,
            scale: 1.,
            spacing: 0.,
            word: 0.,
            rise: 0.,
            leading: 0.,
            mode: 0,
            color: 0,
            visible_fill: true,
            visible_stroke: true,
        }
    }
    fn paints_text(&self) -> bool {
        match self.mode {
            0 => self.visible_fill,
            1 => self.visible_stroke,
            2 => self.visible_fill || self.visible_stroke,
            _ => false, // invisible OCR or clipping outlines
        }
    }
    fn units(&self) -> f64 {
        self.size * self.scale / 1000.
    }
}

pub(super) struct Resources<'a> {
    doc: &'a Document,
    pub(super) dict: Option<&'a Dictionary>,
}
impl<'a> Resources<'a> {
    pub(super) fn read(doc: &'a Document, page: ObjectId) -> Result<Self> {
        let (direct, ids) = doc.get_page_resources(page)?;
        let dict = direct.or_else(|| doc.get_dictionary(*ids.first()?).ok());
        Ok(Self { doc, dict })
    }
    pub(super) fn lookup(&self, kind: &[u8], key: &[u8]) -> Option<&'a Dictionary> {
        self.dict?
            .get_deref(kind, self.doc)
            .ok()?
            .as_dict()
            .ok()?
            .get_deref(key, self.doc)
            .ok()?
            .as_dict()
            .ok()
    }
}

struct Cursor {
    tm: Option<Matrix>,
    line: Matrix,
    active: bool,
    marked: Vec<bool>,
    state: State,
    stack: Vec<State>,
}
fn rgb(r: f64, g: f64, b: f64) -> u32 {
    let byte = |x: f64| (x.clamp(0., 1.) * 255.).round() as u32;
    (byte(r) << 16) | (byte(g) << 8) | byte(b)
}
impl Cursor {
    fn new() -> Self {
        Self {
            tm: None,
            line: Matrix::UNIT,
            active: false,
            marked: vec![],
            state: State::new(),
            stack: vec![],
        }
    }
    fn position(&mut self, op: &Operation, resources: &Resources<'_>) -> Result<()> {
        let args = op.operands.as_slice();
        let s = &mut self.state;
        match op.operator.as_str() {
            "q" => {
                ensure!(self.stack.len() < 256, "本页图形层级过深");
                self.stack.push(s.clone())
            }
            "Q" => *s = self.stack.pop().context("本页图形状态不完整")?,
            "cm" => s.ctm = s.ctm.concat(numbers(args)?),
            "gs" => {
                let Some(gs) = args
                    .first()
                    .and_then(|key| resources.lookup(b"ExtGState", key.as_name().ok()?))
                else {
                    s.font.clear();
                    return Ok(());
                };
                if gs.has(b"Font") {
                    // /Font in an ExtGState is an object, not the Tf resource
                    // name. A previous Tf no longer identifies this font.
                    s.font.clear();
                }
                for (key, visible) in [(b"ca", &mut s.visible_fill), (b"CA", &mut s.visible_stroke)]
                {
                    if let Ok(alpha) = gs.get_deref(key, resources.doc) {
                        *visible = number(alpha).is_some_and(|v| v > 0.);
                    }
                }
            }
            "BT" => {
                self.active = true;
                self.line = Matrix::UNIT;
                self.tm = Some(self.line);
            }
            "ET" => {
                self.active = false;
                self.tm = None;
            }
            "Tm" => {
                self.line = Matrix(numbers(args)?);
                self.tm = Some(self.line);
            }
            "Td" | "TD" => {
                let [x, y] = numbers(args)?;
                if op.operator == "TD" {
                    s.leading = -y;
                }
                self.line = self.line.translate(x, y);
                self.tm = Some(self.line);
            }
            "T*" | "'" | "\"" => {
                if op.operator == "\"" {
                    let [word, spacing] = numbers(args.get(..2).context("本页文字间隔缺失")?)?;
                    s.word = word;
                    s.spacing = spacing;
                }
                self.line = self.line.translate(0., -s.leading);
                self.tm = Some(self.line);
            }
            "Tf" => {
                let [key, size] = args else {
                    anyhow::bail!("本页字体指令不完整")
                };
                let name = key.as_name()?;
                ensure!(name.len() <= 1024, "本页字体名称过长");
                s.font = name.to_vec();
                s.size = number(size).context("本页字号异常")?;
            }
            "Tc" => [s.spacing] = numbers(args)?,
            "Tw" => [s.word] = numbers(args)?,
            "TL" => [s.leading] = numbers(args)?,
            "Ts" => [s.rise] = numbers(args)?,
            "Tz" => {
                let [scale] = numbers(args)?;
                s.scale = scale / 100.;
            }
            "Tr" => s.mode = args.first().context("本页文字模式异常")?.as_i64()?,
            "g" => {
                let [v] = numbers(args)?;
                s.color = rgb(v, v, v);
            }
            "rg" => {
                let [r, g, b] = numbers(args)?;
                s.color = rgb(r, g, b);
            }
            "k" => {
                let [c, m, y, k] = numbers(args)?;
                s.color = rgb(1. - c - k, 1. - m - k, 1. - y - k);
            }
            "sc" | "scn" => match args {
                [gray] if number(gray).is_some() => {
                    let [v] = numbers(args)?;
                    s.color = rgb(v, v, v);
                }
                [_, _, b] if number(b).is_some() => {
                    let [r, g, b] = numbers(args)?;
                    s.color = rgb(r, g, b);
                }
                _ => {}
            },
            "BDC" | "BMC" => {
                ensure!(self.marked.len() < 256, "本页标记层级过深");
                // Do not change visual glyphs while keeping conflicting tagged
                // accessibility text or an optional-content layer's semantics.
                self.marked.push(
                    args.first().and_then(|o| o.as_name().ok()) == Some(b"OC")
                        || args.get(1).is_some_and(|o| {
                            o.as_dict()
                                .ok()
                                .or_else(|| resources.lookup(b"Properties", o.as_name().ok()?))
                                .is_none_or(|d| d.has(b"ActualText") || d.has(b"OC"))
                        }),
                );
            }
            "EMC" => {
                self.marked.pop();
            }
            _ => {}
        }
        Ok(())
    }
}

struct Run {
    text: String,
    units: f64,
    left: f64,
    right: f64,
}
impl Run {
    fn read(parts: &[Object], font: &Font, s: &State) -> Option<Self> {
        if s.size <= 0. || s.scale <= 0. {
            return None;
        }
        let mut run = Self {
            text: String::new(),
            units: 0.,
            left: f64::INFINITY,
            right: f64::NEG_INFINITY,
        };
        for part in parts {
            if let Ok(bytes) = part.as_str() {
                run.text.push_str(&font.read_string(bytes)?);
                if run.text.len() > 64 * 1024 {
                    return None;
                }
                let advance =
                    font.measure(bytes, 1000. * s.spacing / s.size, 1000. * s.word / s.size)?;
                if !bytes.is_empty() {
                    run.left = run.left.min(run.units);
                    run.right = run.right.max(run.units + advance);
                }
                run.units += advance;
            } else {
                run.units -= number(part)?;
            }
        }
        run.units.is_finite().then_some(run)
    }
    fn item(
        &self,
        id: Id,
        font: &Font,
        s: &State,
        transform: Matrix,
        space: Space,
    ) -> Option<Item> {
        if self.text.trim().is_empty() || self.left >= self.right || !s.paints_text() {
            return None;
        }
        let [_, _, c, d, _, _] = transform.0;
        let size = (s.size * c.hypot(d)) as f32;
        let rect = transform.rect(
            space,
            [
                self.left * s.units(),
                font.descent * s.size + s.rise,
                self.right * s.units(),
                font.ascent * s.size + s.rise,
            ],
        );
        let [w, h] = space.size();
        let [x, y, rw, rh] = rect;
        if !(0.1..=4096.).contains(&size)
            || rw <= 0.
            || rh <= 0.
            || !rw.is_finite()
            || !rh.is_finite()
            || x >= w
            || y >= h
            || x + rw <= 0.
            || y + rh <= 0.
        {
            return None;
        }
        Some(Item {
            id,
            rect,
            content: Content::Text(self.text.clone()),
            color: s.color,
            size,
            style: font.style(),
        })
    }
}

fn follows(operations: &[Operation], slot: usize, last: usize) -> bool {
    for op in operations {
        match op.operator.as_str() {
            "Tj" | "TJ" => return true,
            "ET" | "BT" | "Tm" | "Td" | "TD" | "T*" | "'" | "\"" => return false,
            _ => {}
        }
    }
    // A text object may be split across adjacent /Contents streams.
    slot + 1 < last
}

fn hex(data: Vec<u8>) -> Object {
    Object::String(data, StringFormat::Hexadecimal)
}

// Keep explicit TJ kerning, including leading offsets, whenever we can
// distribute the replacement among the same number of encoded glyphs.
fn replace_glyphs(parts: &[Object], encoded: Vec<u8>) -> Vec<Object> {
    let strings = parts.iter().filter_map(|o| o.as_str().ok());
    if strings.map(<[u8]>::len).sum::<usize>() == encoded.len() {
        let mut pos = 0;
        return parts
            .iter()
            .map(|o| {
                if let Ok(old) = o.as_str() {
                    let start = pos;
                    pos += old.len();
                    hex(encoded[start..pos].to_vec())
                } else {
                    o.clone()
                }
            })
            .collect();
    }
    let mut prefix = parts
        .iter()
        .take_while(|o| o.as_str().is_err())
        .cloned()
        .collect::<Vec<_>>();
    prefix.push(hex(encoded));
    prefix
}

struct Target<'a, 'd> {
    slot: usize,
    operation: usize,
    split: Option<&'a [Operation]>,
    sub: usize,
    boundary: usize,
    font: &'a Font<'d>,
    style: &'a State,
    original: &'a Run,
    parts: &'a [Object],
    matrix: Matrix,
    space: Space,
    following: bool,
}
impl Target<'_, '_> {
    fn horizontal(&self) -> bool {
        let [x, y] = self.matrix.point(self.space, 0., 0.);
        let [a, b] = self.matrix.point(self.space, self.style.size, 0.);
        let [c, d] = self.matrix.point(self.space, 0., self.style.size);
        a > x && (b - y).abs() < 0.05 && (c - x).abs() < 0.05 && d < y
    }

    fn positions(&self) -> Option<Vec<super::search::Glyph>> {
        let s = self.style;
        let mut glyphs = Vec::new();
        let mut at = 0usize;
        let mut offset = 0.;
        for part in self.parts {
            let Ok(bytes) = part.as_str() else {
                offset -= number(part)?;
                continue;
            };
            for code in bytes.chunks_exact(self.font.stride()) {
                let text = self.font.read_string(code)?;
                let step =
                    self.font
                        .measure(code, 1000. * s.spacing / s.size, 1000. * s.word / s.size)?;
                let rect = self.matrix.rect(
                    self.space,
                    [
                        offset * s.units(),
                        self.font.descent * s.size + s.rise,
                        (offset + step) * s.units(),
                        self.font.ascent * s.size + s.rise,
                    ],
                );
                at += text.len();
                glyphs.push(super::search::Glyph { end: at, rect });
                offset += step;
            }
        }
        (at == self.original.text.len()).then_some(glyphs)
    }

    fn replacement(
        &self,
        before: &Item,
        after: Option<&Item>,
        max_width: f32,
    ) -> Result<(Operation, bool)> {
        let direct = after
            .filter(|item| {
                item.size == before.size
                    && item.color == before.color
                    && item.rect == before.rect
                    && item.style == before.style
            })
            .and_then(|item| match &item.content {
                Content::Text(s) if !s.contains(['\n', '\r']) => self.font.encode(s),
                _ => None,
            });
        let mut finished = direct.is_some() || after.is_none();
        let mut parts = direct
            .map(|value| replace_glyphs(self.parts, value))
            .unwrap_or_default();
        let mut delta = -self.original.units;
        if !parts.is_empty() {
            let run = Run::read(&parts, self.font, self.style).context("无法确认替换文字的宽度")?;
            delta += run.units;
            let changed = run
                .item(before.id, self.font, self.style, self.matrix, self.space)
                .context("替换文字不在可见页面内")?;
            let [x, y, w, h] = changed.rect;
            let [pw, ph] = self.space.size();
            if self.horizontal() && w > max_width + 0.01 {
                // A single Tj cannot wrap. Let the same embedded text layout
                // used by preview handle wrapping and overlap checks.
                parts.clear();
                delta = -self.original.units;
                finished = false;
            } else {
                ensure!(
                    x >= -0.05 && y >= -0.05 && x + w <= pw + 0.05 && y + h <= ph + 0.05,
                    "替换文字超出页面，请缩短或减小字号"
                );
                ensure!(
                    !self.following
                        || run.right <= self.original.right + 30.
                        || self.horizontal() && w <= before.rect[2] + self.style.size as f32 * 0.03,
                    "这段文字后面还有紧邻的内容，请缩短文字以免重叠"
                );
            }
        }
        if !finished {
            ensure!(
                self.horizontal(),
                "这段文字已旋转，替换字形会改变方向，请保留原字号、颜色和字体支持的字符"
            );
        }
        // A text-showing operator advances the text matrix, but not the
        // line matrix. A PDF TJ number is subtracted from that advance.
        // Compensate even for deletion when a later show uses the cursor.
        if self.following && delta.abs() > 0.0001 {
            ensure!(
                delta.is_finite() && delta.abs() <= 1e9,
                "无法保持后续文字的位置"
            );
            parts.push(Object::Real((delta * 10000.).round() / 10000.));
        }
        let replacement = if parts.len() == 1 && parts[0].as_str().is_ok() {
            Operation::new("Tj", parts)
        } else {
            Operation::new("TJ", vec![Object::Array(parts)])
        };
        Ok((replacement, finished))
    }
}

fn walk(
    doc: &Document,
    page: ObjectId,
    space: Space,
    mut visit: impl FnMut(Item, Target<'_, '_>) -> Result<bool>,
) -> Result<()> {
    let streams = stream::contents(doc, page)?;
    let resources = Resources::read(doc, page)?;
    let mut used = BTreeMap::new();
    let mut count = 0;
    let mut cursor = Cursor::new();
    let mut left = MAX_BYTES;
    let mut sequence = 0;
    let mut n_ops = 0;
    for (slot, &id) in streams.iter().enumerate() {
        let stream = doc.get_object(id)?.as_stream()?;
        ensure!(
            !stream.dict.has(b"F"),
            "本页内容由外部文件提供，无法可靠修改正文"
        );
        let bytes = stream
            .get_plain_content_with_limit(left)
            .context("本页内容过大或使用了暂不支持的压缩方式")?;
        left -= bytes.len();
        let ops = Operators::decode_strict(&bytes)
            .context("本页内容指令无法可靠识别")?
            .operations;
        n_ops += ops.len();
        ensure!(n_ops <= 500_000, "本页内容指令过多，暂不支持修改原文");
        let mut inline_image = false;
        let mut boundary = 0;
        for (operation, op) in ops.iter().enumerate() {
            cursor.position(op, &resources)?;
            if !matches!(op.operator.as_str(), "Tj" | "TJ" | "Tm" | "Td" | "Tf") {
                boundary = operation + 1;
            }
            let parts = match (op.operator.as_str(), op.operands.as_slice()) {
                ("BI", _) => {
                    inline_image = true;
                    continue;
                }
                ("Tj" | "'", [arg]) | ("\"", [_, _, arg]) => std::slice::from_ref(arg),
                ("TJ", [Object::Array(parts)]) => parts.as_slice(),
                ("Tj" | "TJ" | "'" | "\"", _) => anyhow::bail!("原文字指令不完整，已暂停编辑"),
                _ => continue,
            };
            sequence += 1;
            let Some(initial_tm) = cursor.tm.take() else {
                continue;
            };
            let s = &cursor.state;
            if !used.contains_key(&s.font) {
                let Some(definition) = resources.lookup(b"Font", &s.font) else {
                    continue;
                };
                ensure!(used.len() < 256, "本页字体过多，暂不支持修改原文");
                used.insert(s.font.clone(), Font::read(doc, definition));
            }
            let Some(font) = used.get(&s.font).and_then(Option::as_ref) else {
                continue;
            };
            let mut initial = Run::read(parts, font, s);
            let editable = cursor.active
                && !inline_image
                && !cursor.marked.iter().any(|&b| b)
                && matches!(op.operator.as_str(), "Tj" | "TJ");
            let split = if editable && initial.is_none() {
                fragments::split(parts, font)
            } else {
                None
            };
            let n = split.as_ref().map_or(1, Vec::len);
            let first = sequence - 1;
            sequence += n - 1;
            ensure!(sequence <= 500_000, "本页文字指令过多，暂不支持修改原文");
            cursor.tm = Some(initial_tm);
            for sub in 0..n {
                let Some(tm) = cursor.tm.take() else { break };
                let (parts, run) = if let Some(ops) = &split {
                    let group = ops[sub].operands[0].as_array()?.as_slice();
                    (group, Run::read(group, font, s))
                } else {
                    (parts, initial.take())
                };
                let Some(run) = run else {
                    cursor.tm = fragments::advance(parts, font, s)
                        .map(|units| tm.translate(units * s.units(), 0.));
                    continue;
                };
                cursor.tm = Some(tm.translate(run.units * s.units(), 0.));
                if !editable {
                    continue;
                }
                let matrix = s.ctm.concat(tm.0);
                let Some(item) = run.item(Id::Original(first + sub), font, s, matrix, space) else {
                    continue;
                };
                count += 1;
                ensure!(count <= 20_000, "本页文字块过多，暂不支持修改原文");
                let target = Target {
                    boundary,
                    slot,
                    operation,
                    font,
                    style: s,
                    original: &run,
                    parts,
                    matrix,
                    space,
                    split: split.as_deref(),
                    sub,
                    following: sub + 1 < n || follows(&ops[operation + 1..], slot, streams.len()),
                };
                if !visit(item, target)? {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
