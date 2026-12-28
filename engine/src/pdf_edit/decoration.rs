//! Page decorations are real PDF Form XObjects. The original content
//! streams, annotation tree, metadata and user fonts are not replaced.
//! A single invocation per kind remains stable across edit/remove/re-add.
use super::*;
use crate::native::Note;
use lopdf::{Dictionary, Object, Stream, dictionary};
use std::{collections::HashMap, fmt::Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecorationKind {
    Watermark,
    Header,
    Footer,
}

impl DecorationKind {
    fn name(self) -> &'static str {
        match self {
            Self::Watermark => "Watermark",
            Self::Header => "Header",
            Self::Footer => "Footer",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageDecoration {
    pub kind: DecorationKind,
    pub text: String,
    pub size: u16,
    pub color: u32,
    pub opacity: u8,
    pub angle: i16,
    pub align: TextAlign,
    pub inset: u16,
    pub remove: bool,
}

impl PageDecoration {
    pub fn new(kind: DecorationKind) -> Self {
        let mark = kind == DecorationKind::Watermark;
        Self {
            kind,
            text: match kind {
                DecorationKind::Watermark => "内部资料".into(),
                DecorationKind::Header => String::new(),
                DecorationKind::Footer => "第 {页码} 页 / 共 {总页数} 页".into(),
            },
            size: if mark { 48 } else { 11 },
            color: 0x20292c,
            opacity: if mark { 20 } else { 100 },
            angle: if mark { 30 } else { 0 },
            align: TextAlign::Center,
            inset: 20,
            remove: false,
        }
    }

    fn validate(&self) -> Result<()> {
        if self.remove {
            return Ok(());
        }
        ensure!(
            !self.text.trim().is_empty()
                && self.text.chars().count() <= 128
                && !self.text.chars().any(char::is_control),
            "请填写 1 至 128 个字符的单行文字"
        );
        ensure!(
            (6..=144).contains(&self.size)
                && (1..=100).contains(&self.opacity)
                && (-90..=90).contains(&self.angle)
                && (4..=144).contains(&self.inset),
            "字号、角度、边距或不透明度超出范围"
        );
        ensure!(
            self.kind == DecorationKind::Watermark || self.angle == 0,
            "页眉和页脚不支持旋转"
        );
        Ok(())
    }
}

pub struct DecorationInput {
    base: FormInput,
    notes: Vec<Vec<Note>>,
}

impl Pdf {
    pub fn decoration_input(&self) -> Result<DecorationInput> {
        Ok(DecorationInput {
            base: self.form_input()?,
            notes: self.pages.iter().map(|p| p.notes.clone()).collect(),
        })
    }
}

#[derive(Clone, Copy)]
struct Fragment {
    object: ObjectId,
    width: f32,
    height: f32,
}

#[derive(Default)]
struct Fragments(HashMap<String, Fragment>);

impl Fragments {
    // Lines shared by hundreds of pages (and the ten possible page-number
    // digits) only embed their glyphs once per transaction.
    fn get(&mut self, doc: &mut Document, spec: &PageDecoration, text: &str) -> Result<Fragment> {
        if let Some(f) = self.0.get(text) {
            return Ok(*f);
        }
        let style = TextStyle::default();
        let size = f32::from(spec.size);
        let [width, height] = objects::text_size_with_style(text, size, 50_000., style)?;
        ensure!(width > 0. && height <= size * 1.26, "请缩短文字或减小字号");
        let item = Item {
            id: Id::New,
            rect: [0., 0., width + 0.1, height],
            content: Content::Text(text.to_owned()),
            size,
            style,
            color: spec.color,
        };
        let mut resources = Dictionary::new();
        let mut out = String::new();
        let bleed = objects::paint(doc, &mut resources, &mut out, &item)?;
        let mut x = Stream::new(
            dictionary! {
                "Type"=>"XObject", "Subtype"=>"Form","FormType"=>1,
                "BBox"=>objects::nums([-bleed,-bleed,width+bleed,height+bleed]),
                "Resources"=>resources,
            },
            out.into_bytes(),
        );
        x.compress()?;
        let result = Fragment {
            object: doc.add_object(x),
            width,
            height,
        };
        self.0.insert(text.to_owned(), result);
        Ok(result)
    }

    fn line(
        &mut self,
        doc: &mut Document,
        spec: &PageDecoration,
        index: usize,
        total: usize,
    ) -> Result<Vec<Fragment>> {
        let template = spec.text.replace("{总页数}", &total.to_string());
        let mut pieces = Vec::new();
        for (i, fixed) in template.split("{页码}").enumerate() {
            if i != 0 {
                for digit in (index + 1).to_string().chars() {
                    pieces.push(self.get(doc, spec, &digit.to_string())?);
                }
            }
            if !fixed.is_empty() {
                pieces.push(self.get(doc, spec, fixed)?);
            }
        }
        Ok(pieces)
    }
}

fn appearance(
    doc: &mut Document,
    space: Space,
    fragments: &[Fragment],
    spec: &PageDecoration,
) -> Result<ObjectId> {
    let mut resources = dictionary! {};
    let mut paint = String::new();
    if !spec.remove {
        let [pw, ph] = space.size();
        let w = fragments.iter().map(|f| f.width).sum::<f32>();
        let h = fragments.iter().map(|f| f.height).fold(0., f32::max);
        let mark = spec.kind == DecorationKind::Watermark;
        let inset = if mark { 4. } else { f32::from(spec.inset) };
        let angle = f32::from(spec.angle).to_radians();
        let (sn, cs) = angle.sin_cos();
        ensure!(
            w * cs.abs() + h * sn.abs() + 2. * inset <= pw
                && w * sn.abs() + h * cs.abs() + 2. * inset <= ph,
            "页面放不下，请缩短文字、减小字号或边距"
        );
        let cx = match (mark, spec.align) {
            (false, TextAlign::Left) => inset + w * 0.5,
            (false, TextAlign::Right) => pw - inset - w * 0.5,
            _ => pw * 0.5,
        };
        let cy = match spec.kind {
            DecorationKind::Watermark => ph * 0.5,
            DecorationKind::Header => inset + h * 0.5,
            DecorationKind::Footer => ph - inset - h * 0.5,
        };
        let [x, y] = space.to_pdf([cx, cy]);
        let (b, a) = (angle + (space.rotation as f32).to_radians()).sin_cos();
        let left = x - (a * w - b * h) * 0.5;
        let bottom = y - (b * w + a * h) * 0.5;
        writeln!(
            paint,
            "/Artifact << /Type /Pagination /Subtype /{} >> BDC\nq\n{a:.7} {b:.7} {:.7} {a:.7} {left:.5} {bottom:.5} cm",
            spec.kind.name(),
            -b
        )?;
        if spec.opacity < 100 {
            objects::transparency(doc);
            let alpha = f32::from(spec.opacity) / 100.;
            resources.set(
                "ExtGState",
                dictionary! {"Opacity"=>dictionary!{"Type"=>"ExtGState", "ca"=>alpha,"CA"=>alpha}},
            );
            paint.push_str("/Opacity gs\n");
        }
        let mut objects = Dictionary::new();
        let mut x = 0.;
        for (i, f) in fragments.iter().enumerate() {
            objects.set(format!("Run{i}"), f.object);
            writeln!(paint, "q 1 0 0 1 {x:.5} 0 cm /Run{i} Do Q")?;
            x += f.width;
        }
        paint.push_str("Q\nEMC\n");
        resources.set("XObject", objects);
    }
    let mut layer = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","FormType"=>1,
            "BBox"=>objects::nums(space.crop),"Resources"=>resources,
            "QBDecoration"=>spec.kind.name(),"QBDecorationVersion"=>1,
            "QBVisible"=> !spec.remove
        },
        paint.into_bytes(),
    );
    layer.compress()?;
    Ok(doc.add_object(layer))
}

// A name collision with third-party artwork is never an instruction to
// replace it. Only update our own explicitly versioned layer.
fn existing(
    doc: &Document,
    page: ObjectId,
    spec: &PageDecoration,
    key: &str,
) -> Result<Option<bool>> {
    let Some(r) = objects::resources(doc, page)? else {
        return Ok(None);
    };
    let Some(x) = objects::xobjects(doc, r)? else {
        return Ok(None);
    };
    if !x.has(key.as_bytes()) {
        return Ok(None);
    }
    let stream = x.get_deref(key.as_bytes(), doc)?.as_stream()?;
    let d = &stream.dict;
    ensure!(
        d.get(b"QBDecoration").and_then(Object::as_name).ok() == Some(spec.kind.name().as_bytes())
            && d.get(b"QBDecorationVersion").and_then(Object::as_i64).ok() == Some(1)
            && d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form"),
        "同名资源由其他程序生成，已保留原稿"
    );
    Ok(Some(d.get(b"QBVisible")?.as_bool()?))
}

impl DecorationInput {
    pub fn preview(
        &self,
        index: usize,
        spec: &PageDecoration,
        width: usize,
    ) -> Result<([usize; 2], Vec<u8>)> {
        let revision = self.write(&[index], spec, true)?;
        let (ordinal, turns) = self.base.pages[index];
        let mut pdf = transaction::reopen(revision.updated)?;
        let page = pdf.pages.get_mut(ordinal).context("预览页码无效")?;
        page.turns = turns;
        page.notes = self.notes[index].clone();
        page.render(width.clamp(128, 1200))
    }
    pub fn prepare(&self, pages: &[usize], spec: &PageDecoration) -> Result<PdfRevision> {
        self.write(pages, spec, false)
    }
    fn write(&self, pages: &[usize], spec: &PageDecoration, preview: bool) -> Result<PdfRevision> {
        spec.validate()?;
        ensure!(
            (1..=crate::printing::MAX_OUTPUT_PAGES).contains(&pages.len())
                && pages.windows(2).all(|p| p[0] < p[1])
                && pages.last().is_some_and(|&i| i < self.base.pages.len()),
            "页码不合法或范围过大"
        );
        let mut doc = page::open(&self.base.bytes)?;
        forms::validate_passive(&doc)?;
        let ids = doc
            .page_iter()
            .take(self.base.pages.len() + 1)
            .collect::<Vec<_>>();
        ensure!(ids.len() == self.base.pages.len(), "PDF 页数已变化");
        let mut cache = Fragments::default();
        let mut changed = Vec::new();
        let key = format!("QBDecoration{}", spec.kind.name());
        for &index in pages {
            let (ordinal, turns) = self.base.pages[index];
            let id = ids[ordinal];
            let present = existing(&doc, id, spec, &key)?;
            if spec.remove && present != Some(true) {
                continue;
            }
            let space = Space::read(&doc, id, turns)?;
            let parts = if spec.remove {
                Vec::new()
            } else {
                cache.line(&mut doc, spec, index, ids.len())?
            };
            let object = appearance(&mut doc, space, &parts, spec)
                .with_context(|| format!("第 {} 页", index + 1))?;
            let mut resources = objects::resources(&doc, id)?.cloned().unwrap_or_default();
            let mut x = objects::xobjects(&doc, &resources)?
                .cloned()
                .unwrap_or_default();
            x.set(key.clone(), object);
            resources.set("XObject", x);
            if present.is_none() {
                objects::invoke(&mut doc, id, &key)?;
            }
            doc.get_dictionary_mut(id)?.set("Resources", resources);
            changed.push((id, object, doc.get_dictionary(id)?.clone()));
        }
        ensure!(
            preview || !changed.is_empty(),
            "所选页面没有轻办添加的同类内容"
        );
        let updated = if changed.is_empty() {
            self.base.bytes.to_vec()
        } else {
            let bytes = page::write(doc)?;
            let check = page::open(&bytes)?;
            ensure!(check.page_iter().eq(ids), "添加后页序变化，已保留原稿");
            for (page, object, dict) in changed {
                ensure!(
                    check.get_dictionary(page)? == &dict
                        && check.get_object(object)?.as_stream().is_ok()
                        && existing(&check, page, spec, &key)? == Some(!spec.remove),
                    "内容层未通过重开检查，已保留原稿"
                );
            }
            bytes
        };
        Ok(PdfRevision {
            original: self.base.bytes.clone(),
            updated,
            pages: self.base.pages.clone(),
        })
    }
}
