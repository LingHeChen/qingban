//! Insert page objects into the destination's existing page tree. The merge
//! runs without native UI handles. Only a validated revision can edit the tab.
use super::*;
use lopdf::{Dictionary, Object};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

mod outline;

const MAX_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone)]
pub struct MergeDocument {
    data: Arc<Vec<u8>>,
    count: usize,
}

pub struct MergeInput(FormInput);

pub struct MergeRevision {
    original: FormInput,
    data: Vec<u8>,
    added: Range<usize>,
}

fn active(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "已取消合并");
    Ok(())
}

#[derive(PartialEq)]
struct Geometry {
    crop: [f32; 4],
    rotation: i32,
    annotations: usize,
}

fn geometry(doc: &Document, id: ObjectId) -> Result<Geometry> {
    let Space { crop, rotation } = Space::read(doc, id, 0)?;
    let page = doc.get_dictionary(id)?;
    let annotations = if page.has(b"Annots") {
        page.get_deref(b"Annots", doc)?.as_array()?.len()
    } else {
        0
    };
    Ok(Geometry {
        crop,
        rotation,
        annotations,
    })
}

impl MergeDocument {
    pub fn read(data: Vec<u8>) -> Result<Self> {
        ensure!(data.len() <= MAX_BYTES, "待插入文件超过 256 MiB");
        let doc = Pdf::read(&data)?;
        ensure!(
            doc.editable() && doc.pages.iter().all(Page::copyable) && !doc.has_form_hint(),
            "受保护、已签名或带有交互表单的 PDF 无法合并"
        );
        Ok(Self {
            count: doc.pages.len(),
            data: Arc::new(data),
        })
    }
    pub fn page_count(&self) -> usize {
        self.count
    }
}

impl Pdf {
    pub fn merge_input(&self) -> Result<MergeInput> {
        ensure!(!self.has_form_hint(), "不能合并交互表单，已保留原件");
        Ok(MergeInput(self.form_input()?))
    }
}

fn inspect(doc: &Document, total: usize, import: bool) -> Result<Vec<ObjectId>> {
    let root = doc.catalog()?;
    ensure!(
        !root.has(b"AcroForm") && !root.has(b"Perms"),
        "表单或签名 PDF 无法合并"
    );
    ensure!(
        !root.has(b"PageLabels") && !root.has(b"StructTreeRoot") && !root.has(b"OCProperties"),
        "无法保留自定义页码、结构标签或可选图层，已停止合并"
    );
    ensure!(!root.has(b"AA"), "文档含自动动作，已停止合并");
    if let Ok(action) = root.get_deref(b"OpenAction", doc) {
        ensure!(
            action.as_array().is_ok()
                || action.as_dict().is_ok_and(|a| {
                    matches!(
                        a.get_deref(b"S", doc).and_then(Object::as_name),
                        Ok(b"GoTo")
                    ) && !a.has(b"Next")
                }),
            "文档含启动动作，已停止合并"
        );
    }
    if root.has(b"Names") {
        let names = root.get_deref(b"Names", doc)?.as_dict()?;
        ensure!(!names.has(b"JavaScript"), "文档含脚本，已停止合并");
        ensure!(
            !import || names.iter().all(|(k, _)| k == b"Dests"),
            "待插入文档含附件或复杂命名对象"
        );
    }
    ensure!(
        !import
            || ![b"AF".as_slice(), b"Collection", b"Threads"]
                .iter()
                .any(|k| root.has(k)),
        "待插入文档含附件或跨页结构"
    );
    let ids: Vec<_> = doc.page_iter().take(total + 1).collect();
    ensure!(
        ids.len() == total && ids.iter().collect::<HashSet<_>>().len() == total,
        "PDF 页序或页数异常"
    );
    Ok(ids)
}

/// Reparenting must not change inherited page boxes, fonts or rotation.
/// Materialize a shared direct resource dictionary only once per parent.
fn attach(source: &mut Document, selected: &[ObjectId], parent: ObjectId) -> Result<()> {
    let mut resources = HashMap::new();
    for &id in selected {
        let space = Space::read(source, id, 0)?;
        let old = source.get_dictionary(id)?;
        let from = old.get(b"Parent")?.as_reference()?;
        let has_resources = old.has(b"Resources");
        let media = assembly::inherited(source, id, b"MediaBox")?.context("缺少页面尺寸")?;
        let crop = assembly::inherited(source, id, b"CropBox")?.unwrap_or_else(|| media.clone());
        if !has_resources && !resources.contains_key(&from) {
            let original = assembly::inherited(source, from, b"Resources")?
                .unwrap_or_else(|| Object::Dictionary(Dictionary::new()));
            let shared = match original {
                Object::Reference(id) => id,
                _ => source.add_object(original),
            };
            resources.insert(from, shared);
        }
        let page = source.get_dictionary_mut(id)?;
        if !has_resources {
            page.set("Resources", resources[&from]);
        }
        page.set("MediaBox", media);
        page.set("CropBox", crop);
        page.set("Rotate", space.rotation);
        page.set("Parent", parent);
    }
    Ok(())
}

fn splice(
    doc: &mut Document,
    parent: ObjectId,
    neighbor: ObjectId,
    after: bool,
    add: &[ObjectId],
) -> Result<()> {
    let mut kids = doc
        .get_dictionary(parent)?
        .get_deref(b"Kids", doc)?
        .as_array()?
        .clone();
    let at = kids
        .iter()
        .position(|x| x.as_reference().ok() == Some(neighbor))
        .context("找不到 PDF 插入位置")?
        + usize::from(after);
    kids.splice(at..at, add.iter().copied().map(Object::Reference));
    doc.get_dictionary_mut(parent)?.set("Kids", kids);
    let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
    let mut node = parent;
    for _ in 0..128 {
        let tree = doc.get_dictionary(node)?;
        let count = tree.get_deref(b"Count", doc)?.as_i64()?;
        ensure!((1..=50_000).contains(&count), "页面树计数无效");
        doc.get_dictionary_mut(node)?
            .set("Count", count + add.len() as i64);
        if node == root {
            return Ok(());
        }
        node = doc.get_dictionary(node)?.get(b"Parent")?.as_reference()?;
    }
    bail!("页面树层次异常")
}

impl MergeInput {
    /// 'at' is a zero-based insertion slot, including before the first and
    /// after the last page. Each input contains sorted, unique page indices.
    pub fn prepare(
        self,
        at: usize,
        files: Vec<(MergeDocument, Vec<usize>)>,
        stop: &AtomicBool,
    ) -> Result<MergeRevision> {
        active(stop)?;
        let original = self.0;
        let n = original.pages.len();
        ensure!(
            n > 0 && at <= n && !files.is_empty(),
            "请选择要插入的文件及位置"
        );
        let mut len = original.bytes.len();
        let mut count = n;
        for (file, pages) in &files {
            ensure!(
                !pages.is_empty()
                    && pages.windows(2).all(|p| p[0] < p[1])
                    && pages.last().is_some_and(|&p| p < file.count),
                "请选择按原页序排列的不重复页码"
            );
            len = len.saturating_add(file.data.len());
            count = count.saturating_add(pages.len());
            ensure!(
                len <= MAX_BYTES && count <= 50_000,
                "合并上限为 50000 页、源文件合计 256 MiB"
            );
        }
        // Turn previously reordered or rotated pages into the same physical
        // order visible in the editor. Draft notes remain editable on apply.
        let mut doc = if original.pages.iter().copied().eq((0..n).map(|i| (i, 0))) {
            page::open(&original.bytes)?
        } else {
            let native = Pdf::read(&original.bytes)?;
            ensure!(native.pages.len() == n, "原稿页数变化");
            let ordered = Pdf {
                pages: original
                    .pages
                    .iter()
                    .map(|&(i, turns)| {
                        let mut page = native.pages[i].clone();
                        page.turns = turns;
                        page
                    })
                    .collect(),
            };
            page::open(&ordered.reordered_bytes()?)?
        };
        let mut order = inspect(&doc, n, false)?;
        let mut layout = order
            .iter()
            .map(|&id| Ok((id, geometry(&doc, id)?)))
            .collect::<Result<HashMap<_, _>>>()?;
        let mut bookmark_count = outline::read(&doc, &order, stop)?.len();
        let anchor = order[at.min(n - 1)];
        let parent = doc.get_dictionary(anchor)?.get(b"Parent")?.as_reference()?;
        let mut added = Vec::new();
        let mut omitted = Vec::new();
        for (file, pages) in files {
            active(stop)?;
            let mut source = page::open(&file.data)?;
            ensure!(
                u32::MAX - doc.max_id > source.max_id.saturating_add(200_000),
                "PDF 对象过多"
            );
            source.renumber_objects_with(doc.max_id + 1);
            ensure!(
                source
                    .objects
                    .first_key_value()
                    .is_some_and(|(id, _)| id.0 > doc.max_id),
                "合并文件的对象编号冲突，已保留原稿"
            );
            let ids = inspect(&source, file.count, true)?;
            let selected = pages.iter().map(|&i| ids[i]).collect::<Vec<_>>();
            for &id in &selected {
                layout.insert(id, geometry(&source, id)?);
            }
            let allowed = selected.iter().copied().collect::<HashSet<_>>();
            omitted.extend(ids.iter().filter(|id| !allowed.contains(id)).copied());
            outline::annotations(&mut source, &selected, &allowed, stop)?;
            // Reserve the complete source ID space before adding outline nodes.
            // New inherited resource dictionaries are added before reservation.
            attach(&mut source, &selected, parent)?;
            doc.max_id = source.max_id;
            bookmark_count += outline::append(&mut doc, &source, &ids, &allowed, stop)?;
            ensure!(bookmark_count <= navigation::LIMIT, "合并后的书签数量过多");
            if source.version > doc.version {
                doc.version = source.version.clone();
            }
            doc.objects.append(&mut source.objects);
            added.extend(selected);
        }
        active(stop)?;
        splice(&mut doc, parent, anchor, at == n, &added)?;
        order.splice(at..at, added);
        let marks = outline::read(&doc, &order, stop)?;
        ensure!(marks.len() == bookmark_count, "无法完整合并书签");
        if !marks.is_empty() {
            let root = bookmark::root(&mut doc)?;
            bookmark::counts(&mut doc, root, &marks)?;
        }
        let data = page::write(doc)?;
        active(stop)?;
        let reopened = page::open(&data)?;
        ensure!(
            reopened
                .page_iter()
                .take(count + 1)
                .eq(order.iter().copied()),
            "合并后页序发生变化"
        );
        ensure!(
            omitted.iter().all(|id| !reopened.objects.contains_key(id)),
            "所选页依赖其他未选页面，请一并选择相关页"
        );
        ensure!(
            outline::read(&reopened, &order, stop)? == marks,
            "合并后书签目标发生变化"
        );
        for (i, id) in order.iter().enumerate() {
            active(stop)?;
            ensure!(
                geometry(&reopened, *id)? == layout[id],
                "合并后第 {} 页的裁剪、旋转或批注发生变化，已保留原稿",
                i + 1
            );
        }
        Ok(MergeRevision {
            original,
            data,
            added: at..at + count - n,
        })
    }
}

impl MergeRevision {
    pub fn apply(self, doc: &mut Pdf) -> Result<Range<usize>> {
        ensure!(
            doc.editable()
                && doc.complete_source()
                && doc.pages.iter().all(Page::copyable)
                && doc
                    .pages
                    .iter()
                    .map(|p| (p.ordinal(), p.turns))
                    .eq(self.original.pages)
                && doc.pages[0].source_bytes()? == self.original.bytes.as_ref(),
            "当前 PDF 已变化，请重新合并"
        );
        let mut next =
            transaction::reopen(self.data).context("无法重开合并后的 PDF，已保留原稿")?;
        ensure!(
            next.pages.len() == doc.pages.len() + self.added.len()
                && next.editable()
                && next.pages.iter().all(Page::copyable)
                && !next.has_form_hint(),
            "合并后页数或权限异常，已保留原稿"
        );
        for (i, page) in next.pages.iter_mut().enumerate() {
            page.merged = true;
            if !self.added.contains(&i) {
                let old = &doc.pages[if i < self.added.start {
                    i
                } else {
                    i - self.added.len()
                }];
                page.notes = old.notes.clone();
                page.preserve_content |= old.preserves_content();
            }
        }
        *doc = next;
        Ok(self.added)
    }
}
