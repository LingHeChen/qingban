//! AcroForm values stay in the form tree and their appearances in /AP.
//! Neither the page content nor any field action is executed or flattened.
use super::*;
use lopdf::{Dictionary, Object};
use std::collections::{HashMap, HashSet};

mod appearance;
mod read;

const MAX_FIELDS: usize = 10_000;
const MAX_TEXT: usize = 16_384;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormKind {
    Text { multiline: bool, max_len: usize },
    Check,
    Radio,
    Dropdown(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormValue {
    Text(String),
    Selected(Option<usize>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormField {
    pub name: String,
    pub kind: FormKind,
    pub value: FormValue,
    pub required: bool,
    id: ObjectId,
    // Choice exports can differ from the visible labels. Button on-state
    // names are PDF names, not necessarily Unicode text or the word "Yes".
    exports: Vec<Vec<u8>>,
    style: appearance::Style,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormWidget {
    pub field: usize,
    pub page: usize,
    pub rect: [f32; 4],
    pub option: usize,
    size: [f32; 2],
    id: ObjectId,
}

pub struct FormInput {
    pub(super) bytes: Arc<[u8]>,
    pub(super) pages: Vec<(usize, i32)>,
}

#[derive(Default, PartialEq)]
struct Fields {
    fields: Vec<FormField>,
    widgets: Vec<FormWidget>,
    skipped: usize,
    nodes: HashSet<ObjectId>,
}

pub struct Form {
    input: FormInput,
    fields: Fields,
}

pub struct PdfRevision {
    pub(super) original: Arc<[u8]>,
    pub(super) updated: Vec<u8>,
    pub(super) pages: Vec<(usize, i32)>,
}

impl Pdf {
    /// The native reader can detect an interactive catalog without
    /// decoding the entire object graph on the UI thread.
    pub fn has_form_hint(&self) -> bool {
        self.pages.first().is_some_and(|p| p.src.form_hint)
    }

    pub fn form_input(&self) -> Result<FormInput> {
        ensure!(
            self.editable() && self.pages.iter().all(Page::copyable),
            "此 PDF 受保护或已签名"
        );
        ensure!(
            self.complete_source(),
            "请将整理后的 PDF 另存并重开，再进行此操作"
        );
        let data = self.pages[0].source_bytes()?;
        ensure!(
            data.len() <= 256 * 1024 * 1024,
            "文件超过 256 MiB，暂不支持此操作"
        );
        Ok(FormInput {
            bytes: Arc::from(data),
            pages: self.pages.iter().map(|p| (p.ordinal(), p.turns)).collect(),
        })
    }
}

pub(super) fn validate_passive(doc: &Document) -> Result<()> {
    let catalog = doc.catalog()?;
    if catalog.has(b"AcroForm") {
        read::check_passive(doc, catalog.get_deref(b"AcroForm", doc)?.as_dict()?)?;
    }
    Ok(())
}

impl FormInput {
    pub fn read(self) -> Result<Form> {
        let doc = page::open(&self.bytes)?;
        let fields = read::inspect(&doc, &self.pages)?;
        ensure!(
            !fields.fields.is_empty(),
            "没有可填写的普通字段。受限字段、签名和复杂外观保持只读"
        );
        Ok(Form {
            input: self,
            fields,
        })
    }
}

impl FormField {
    fn validate(&self, value: &FormValue) -> Result<()> {
        match (&self.kind, value) {
            (FormKind::Text { multiline, max_len }, FormValue::Text(text)) => {
                ensure!(
                    text.encode_utf16().count() <= *max_len,
                    "最多填写 {max_len} 个字符"
                );
                ensure!(
                    !text
                        .chars()
                        .any(|c| c.is_control() && (!multiline || c != '\n')),
                    "此字段不接受换行或控制字符"
                );
            }
            (
                FormKind::Check | FormKind::Radio | FormKind::Dropdown(_),
                FormValue::Selected(option),
            ) => {
                ensure!(
                    option.is_none_or(|i| i < self.exports.len()),
                    "找不到所选选项"
                );
                if matches!(self.kind, FormKind::Radio | FormKind::Dropdown(_)) {
                    ensure!(option.is_some(), "请选择一项");
                }
            }
            _ => bail!("输入类型与表单字段不一致"),
        }
        Ok(())
    }
    fn set_value(&self, doc: &mut Document, value: &FormValue) -> Result<()> {
        self.validate(value)?;
        let field = doc.get_dictionary_mut(self.id)?;
        let object = match value {
            FormValue::Text(text) => lopdf::text_string(&text.replace('\n', "\r")),
            FormValue::Selected(Some(i)) if matches!(self.kind, FormKind::Dropdown(_)) => {
                field.set("I", vec![Object::Integer(*i as i64)]);
                lopdf::text_string(std::str::from_utf8(&self.exports[*i])?)
            }
            FormValue::Selected(i) => {
                Object::Name(i.map_or_else(|| b"Off".to_vec(), |i| self.exports[i].clone()))
            }
        };
        field.set("V", object);
        Ok(())
    }
}

impl Form {
    pub fn fields(&self) -> &[FormField] {
        &self.fields.fields
    }
    pub fn widgets(&self) -> &[FormWidget] {
        &self.fields.widgets
    }
    pub fn skipped(&self) -> usize {
        self.fields.skipped
    }

    /// The editable snapshot owns immutable source bytes and can be
    /// validated on a worker without sending any PDFKit/PDFium handles.
    pub fn prepare(&self, values: &[FormValue]) -> Result<PdfRevision> {
        ensure!(
            values.len() == self.fields().len(),
            "表单内容与字段数不一致"
        );
        let mut doc = page::open(&self.input.bytes)?;
        let mut changes = 0;
        for (field, value) in self.fields().iter().zip(values) {
            if field.value != *value {
                changes += 1;
                field
                    .set_value(&mut doc, value)
                    .with_context(|| field.name.clone())?;
            }
        }
        ensure!(changes != 0, "表单内容没有变化");
        for widget in self.widgets() {
            let field = &self.fields()[widget.field];
            let value = &values[widget.field];
            if field.value == *value {
                continue;
            }
            let display = match value {
                FormValue::Text(s) => s.as_str(),
                FormValue::Selected(Some(i)) if matches!(field.kind, FormKind::Dropdown(_)) => {
                    let FormKind::Dropdown(labels) = &field.kind else {
                        unreachable!()
                    };
                    &labels[*i]
                }
                FormValue::Selected(selected) => {
                    let state = if *selected == Some(widget.option) {
                        field.exports[widget.option].clone()
                    } else {
                        b"Off".to_vec()
                    };
                    doc.get_dictionary_mut(widget.id)?
                        .set("AS", Object::Name(state));
                    continue;
                }
            };
            appearance::set(&mut doc, field, widget, display)
                .with_context(|| field.name.clone())?;
        }
        // Compare all terminal and non-terminal dictionaries, including
        // unsupported fields. Page identities and their original stream
        // references must survive the serialization unchanged.
        let ids = doc.page_iter().collect::<Vec<_>>();
        let graph = self
            .fields
            .nodes
            .iter()
            .chain(&ids)
            .map(|&id| Ok((id, doc.get_dictionary(id)?.clone())))
            .collect::<Result<Vec<_>>>()?;
        let updated = page::write(doc)?;
        let fresh = page::open(&updated)?;
        ensure!(
            fresh.page_iter().eq(ids)
                && graph
                    .iter()
                    .all(|(id, dict)| fresh.get_dictionary(*id).is_ok_and(|d| d == dict)),
            "字段或页面结构变化，已保留原件"
        );
        let checked = read::inspect(&fresh, &self.input.pages)?;
        ensure!(
            checked.widgets == self.fields.widgets
                && checked.fields.len() == values.len()
                && checked.skipped == self.skipped()
                && checked.fields.iter().zip(self.fields()).zip(values).all(
                    |((after, before), value)| after.id == before.id
                        && after.name == before.name
                        && after.kind == before.kind
                        && after.value == *value
                ),
            "表单值或位置未通过重开校验，已保留原件"
        );
        Ok(PdfRevision {
            original: self.input.bytes.clone(),
            updated,
            pages: self.input.pages.clone(),
        })
    }
}

impl PdfRevision {
    pub fn apply(self, d: &mut Pdf) -> Result<()> {
        self.apply_checked(d, |_, source, page| {
            ensure!(page.size() == source.size(), "页面尺寸变化，已保留原件");
            Ok(())
        })
    }

    pub(super) fn apply_checked(
        self,
        d: &mut Pdf,
        validate: impl Fn(usize, &Page, &mut Page) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            d.editable()
                && d.complete_source()
                && d.pages
                    .iter()
                    .map(|p| (p.ordinal(), p.turns))
                    .eq(self.pages)
                && d.pages[0].source_bytes()? == self.original.as_ref(),
            "原 PDF 已变化，请重新操作"
        );
        let output =
            transaction::reopen(self.updated).context("无法重新打开修改后的 PDF，已保留原件")?;
        ensure!(
            output.pages.len() == d.pages.len()
                && output.editable()
                && output.pages.iter().all(Page::copyable),
            "页面或权限异常，已保留原件"
        );
        let mut pages = Vec::with_capacity(d.pages.len());
        for (index, source) in d.pages.iter().enumerate() {
            let mut page = output.pages[source.ordinal()].clone();
            page.turns = source.turns;
            page.notes = source.notes.clone();
            page.preserve_content |= source.preserves_content();
            page.merged = source.merged;
            validate(index, source, &mut page)?;
            pages.push(page);
        }
        d.pages = pages;
        Ok(())
    }
}

/// Keep the original catalog (attachments, destinations, form fields)
/// and only import the native rendering of *new* notes. The final writer
/// prunes unused intermediate objects, including the native catalog.
pub(super) fn merge_notes(pdf: &Pdf, bytes: Vec<u8>) -> Result<Vec<u8>> {
    ensure!(pdf.complete_source(), "无法拆分交互表单");
    let mut doc = page::open(pdf.pages[0].source_bytes()?)?;
    let mut generated = page::open(&bytes)?;
    drop(bytes);
    ensure!(doc.max_id < u32::MAX - generated.max_id - 1, "PDF 对象过多");
    generated.renumber_objects_with(doc.max_id + 1);
    let original = doc.page_iter().collect::<Vec<_>>();
    let output = generated.page_iter().collect::<Vec<_>>();
    let pages = pdf
        .pages
        .iter()
        .map(|p| (p.ordinal(), p.turns))
        .collect::<Vec<_>>();
    let expected = pdf
        .has_form_hint()
        .then(|| read::inspect(&doc, &pages))
        .transpose()?;
    ensure!(
        original.len() == pages.len() && original.len() == output.len(),
        "添加批注后页数变化，已保留原稿"
    );
    for (i, page) in pdf.pages.iter().enumerate() {
        ensure!(page.ordinal() == i, "批注的页序不一致，已保留原稿");
        let id = original[i];
        if page.turns != 0 {
            let rotation = Space::read(&doc, id, page.turns)?.rotation;
            doc.get_dictionary_mut(id)?.set("Rotate", rotation);
        }
        if page.notes.is_empty() {
            continue;
        }
        let before = Space::read(&doc, id, 0)?;
        let after = Space::read(&generated, output[i], 0)?;
        ensure!(
            before.rotation == after.rotation
                && before
                    .crop
                    .iter()
                    .zip(after.crop)
                    .all(|(a, b)| (a - b).abs() < 0.05),
            "第 {} 页的批注位置无法确认，已保留原稿",
            i + 1
        );
        let mut refs = read::item(&doc, doc.get_dictionary(id)?, b"Annots")?
            .map(Object::as_array)
            .transpose()?
            .cloned()
            .unwrap_or_default();
        let additions = generated
            .get_dictionary(output[i])?
            .get_deref(b"Annots", &generated)?
            .as_array()?;
        ensure!(additions.len() <= 50_000, "页面批注过多");
        let mut selected = Vec::new();
        for annotation in additions.iter().rev() {
            if selected.len() == page.notes.len() {
                break;
            }
            let item = generated.dereference(annotation)?.1.as_dict()?;
            let note = &page.notes[page.notes.len() - 1 - selected.len()];
            let kind = if note.inline {
                b"FreeText".as_slice()
            } else {
                b"Text"
            };
            if item.get_deref(b"Subtype", &generated)?.as_name()? != kind {
                continue;
            }
            let Some(contents) = read::item(&generated, item, b"Contents")? else {
                continue;
            };
            if lopdf::decode_text_string(contents)?
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                != note.text.replace("\r\n", "\n").replace('\r', "\n")
            {
                continue;
            }
            let mut copy = item.clone();
            for key in [b"Popup".as_slice(), b"AA", b"A", b"IRT"] {
                copy.remove(key);
            }
            copy.set("P", id);
            selected.push(copy);
        }
        ensure!(
            selected.len() == page.notes.len(),
            "无法完整保存第 {} 页的批注，已保留原稿",
            i + 1
        );
        for annotation in selected.into_iter().rev() {
            refs.push(Object::Reference(generated.add_object(annotation)));
        }
        doc.get_dictionary_mut(id)?.set("Annots", refs);
    }
    doc.objects.append(&mut generated.objects);
    doc.max_id = generated.max_id;
    let saved = page::write(doc)?;
    let reopened = page::open(&saved)?;
    let order = (0..pages.len()).map(|i| (i, 0)).collect::<Vec<_>>();
    if let Some(expected) = expected {
        ensure!(
            read::inspect(&reopened, &order)? == expected,
            "批注改变了表单或位置，已保留原稿"
        );
    }
    drop(reopened);
    let verified = Pdf::read(&saved).context("批注后的 PDF 无法重开，已保留原稿")?;
    ensure!(
        verified.pages.len() == pages.len(),
        "批注后页数不一致，已保留原稿"
    );
    Ok(saved)
}
