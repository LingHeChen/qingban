//! Structural edits are staged into a new, private workbook. The live book and
//! undo history keep their previous sources, including all unsaved cell edits.
use super::*;
use std::sync::atomic::Ordering::Relaxed;
mod parts;
pub(super) use parts::needs_scan;
mod references;
use parts::Transform;
use references::References;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetAction {
    Rename(String),
    Duplicate(String),
    Position(usize),
    Hide,
    Show,
    Remove,
}
impl Sheet {
    pub fn can_unhide(&self) -> bool {
        self.hidden && !self.very_hidden
    }
}
impl Book {
    pub fn validate_sheet_name(&self, name: &str, except: Option<usize>) -> Result<()> {
        ensure!(!name.trim().is_empty(), "请输入工作表名称");
        ensure!(
            name.encode_utf16().count() <= 31,
            "工作表名称最长 31 个字符"
        );
        ensure!(
            !name.starts_with('\'')
                && !name.ends_with('\'')
                && !name.contains(['[', ']', ':', '*', '?', '/', '\\'])
                && !name.chars().any(char::is_control),
            "工作表名不能以单引号开头或结尾，也不能包含 [ ] : * ? / 或 \\"
        );
        ensure!(
            !name.eq_ignore_ascii_case("History"),
            "请使用非保留的工作表名称"
        );
        let lower = name.to_lowercase();
        ensure!(
            !self
                .sheets
                .iter()
                .enumerate()
                .any(|(i, s)| Some(i) != except && s.name.to_lowercase() == lower),
            "已有同名工作表"
        );
        Ok(())
    }
    pub fn duplicate_name(&self, index: usize) -> String {
        let prefix = self.sheets.get(index).map_or("工作表", |s| s.name.as_str());
        for n in 2.. {
            let suffix = format!(" ({n})");
            let mut remaining = 31 - suffix.len();
            let mut name = String::new();
            for c in prefix.chars() {
                if c.len_utf16() > remaining {
                    break;
                }
                remaining -= c.len_utf16();
                name.push(c);
            }
            name.push_str(&suffix);
            if self.validate_sheet_name(&name, None).is_ok() {
                return name;
            }
            if n > self.sheets.len() + 2 {
                break;
            }
        }
        "副本".into()
    }
}
mod directory;
mod resources;

impl Book {
    pub(super) fn uses_original_parts(&self) -> bool {
        self.sheets
            .iter()
            .all(|s| !s.base.path.is_empty() && s.edit_count() == 0 && !s.layer.changed())
    }
    pub(super) fn tab_source(&self) -> Result<Package> {
        let pkg = self.pkg.as_ref().context("CSV 没有工作表目录")?;
        if self.uses_original_parts() {
            return Ok(pkg.clone());
        }
        let mut file = tempfile::tempfile()?;
        let mut out = std::io::BufWriter::with_capacity(256 * 1024, &mut file);
        self.write_to(&mut out)?;
        out.flush()?;
        drop(out);
        Package::workbook_snapshot(file)
    }
    /// Validate structural edits on a private archive before presenting them
    /// as one undoable operation. The source path is never opened for writing.
    pub fn change_sheet(
        &self,
        index: usize,
        action: SheetAction,
        stop: &AtomicBool,
    ) -> Result<Self> {
        self.check_add_sheet()?;
        ensure!(!stop.load(Relaxed), "已取消工作表更改");
        let plan = directory::Plan::new(self, index, &action)?;
        let pkg = self.tab_source()?;
        let xml = pkg.xml(PART)?;
        let doc = Document::parse(&xml)?;
        let root = doc.root_element();
        let list = child(root, "sheets").context("没有工作表目录")?;
        let entries = list
            .children()
            .filter(|n| n.is_element())
            .collect::<Vec<_>>();
        ensure!(
            entries.len() == plan.count
                && entries
                    .iter()
                    .zip(&self.sheets)
                    .all(|(n, s)| tag(*n, "sheet") && attr(*n, "name") == Some(s.name.as_str())),
            "工作表目录已变化，无法安全更改"
        );
        let links = pkg.rels(PART)?;
        let names = entries
            .iter()
            .map(|n| {
                rid(*n)
                    .and_then(|id| links.get(id))
                    .map(String::as_str)
                    .context("无效的工作表关系")
            })
            .collect::<Result<Vec<_>>>()?;
        let target = names[index];
        ensure!(
            target.contains("/worksheets/"),
            "当前工作表类型暂不支持更改"
        );
        let mut streams = Streams::new();
        let mut changes = Changes::new();
        let mut cloned = None;
        if matches!(action, SheetAction::Duplicate(_) | SheetAction::Remove) {
            let mut parts = resources::Resources::new(&pkg)?;
            match &action {
                SheetAction::Duplicate(name) => {
                    cloned = Some(parts.duplicate(target, &entries, index, name)?)
                }
                SheetAction::Remove => {
                    parts.remove(target, rid(entries[index]).context("无效的工作表")?)?
                }
                _ => unreachable!(),
            }
            changes = parts.finish(&mut streams, plan.copied(), stop)?;
        }
        changes.insert(
            PART.to_string(),
            plan.workbook(&xml, root, list, &entries, cloned.as_deref())?
                .into_bytes(),
        );
        let selected = plan.order[plan.active];
        let original = child(root, "bookViews")
            .and_then(|n| child(n, "workbookView"))
            .and_then(|v| attr(v, "activeTab")?.parse::<usize>().ok())
            .unwrap_or_default();
        let deselect = names
            .get(original)
            .filter(|_| original != selected)
            .copied();
        let refs = plan.renamed();
        for path in pkg.part_names().filter(|s| s.starts_with("xl/")) {
            ensure!(!stop.load(Relaxed), "已取消工作表更改");
            if changes.contains_key(path) {
                continue;
            }
            let clear =
                deselect == Some(path) || matches!(action, SheetAction::Hide) && path == target;
            let pivot = path.starts_with("xl/pivotCache/pivotCacheDefinition");
            let formulas = path.ends_with(".xml")
                && (path.starts_with("xl/worksheets/")
                    || path.starts_with("xl/charts/")
                    || path.starts_with("xl/tables/")
                    || path.starts_with("xl/chartsheets/")
                    || path.starts_with("xl/drawings/"));
            let check = refs.is_some()
                && (pivot
                    || (formulas || path.ends_with(".rels"))
                        && parts::needs_scan(&pkg, path, stop)?);
            if clear || check {
                let t = Transform {
                    refs,
                    deselect: clear,
                    duplicate: false,
                };
                let source = &pkg;
                streams.insert(
                    path.to_owned(),
                    Box::new(move |w| {
                        t.write(source, path, w, stop)
                            .with_context(|| format!("不能安全更改引用 · {path}"))
                    }),
                );
            }
        }
        let mut file = tempfile::tempfile()?;
        pkg.write_to(&mut file, changes, streams)?;
        ensure!(!stop.load(Relaxed), "已取消工作表更改");
        let next = Self::read(Package::workbook_snapshot(file)?)?;
        ensure!(
            next.sheets.len() == plan.order.len()
                && next.active == plan.active
                && !next.sheets[next.active].hidden,
            "工作表目录校验失败，原工作簿已保留"
        );
        Ok(next)
    }
}
