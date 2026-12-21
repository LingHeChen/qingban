//! Opt-in iteration on the trusted workspace source. There is no watch path
//! from CLI arguments, document contents, an MCP client or the release bundle.
use super::*;
use crate::editor::workspace::Model;
use crate::shell::WorkspaceEdit;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
    time::SystemTime,
};

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui/workspace.luau");

struct Watcher {
    source: String,
    stamp: Option<(SystemTime, u64)>,
    checked: Instant,
}

impl Watcher {
    fn new() -> Self {
        Self {
            source: include_str!("../../ui/workspace.luau").to_owned(),
            stamp: None,
            checked: Instant::now(),
        }
    }

    // Keep filesystem access and the Luau compiler off the window thread.
    // Recheck contents periodically even on filesystems with coarse mtimes.
    fn poll(&mut self, path: &Path) -> io::Result<Option<mlua::Result<WorkspaceEdit>>> {
        let info = fs::metadata(path)?;
        if !info.is_file() || info.len() > WorkspaceEdit::MAX_BYTES as u64 {
            return Err(io::Error::other("需要不超过 1 MiB 的工作区源码文件"));
        }
        let stamp = Some((info.modified()?, info.len()));
        if self.stamp == stamp && self.checked.elapsed() < Duration::from_secs(2) {
            return Ok(None);
        }
        let mut source = String::new();
        File::open(path)?
            .take(WorkspaceEdit::MAX_BYTES as u64 + 1)
            .read_to_string(&mut source)?;
        self.stamp = stamp;
        self.checked = Instant::now();
        if self.source == source {
            return Ok(None);
        }
        self.source = source;
        Ok(Some(WorkspaceEdit::compile(&self.source)))
    }
}

pub(super) fn watch(cx: &Context<View>) {
    cx.spawn(async move |view, cx| {
        let mut watcher = Watcher::new();
        let mut unavailable = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if view.upgrade().is_none() {
                break;
            }
            let (state, change) = cx
                .background_executor()
                .spawn(async move {
                    let change = watcher.poll(Path::new(FILE));
                    (watcher, change)
                })
                .await;
            watcher = state;
            let edit = match change {
                Ok(change) => {
                    unavailable = false;
                    let Some(edit) = change else { continue };
                    edit
                }
                Err(err) => {
                    if !unavailable {
                        eprintln!("[dev-ui] 无法读取 ui/workspace.luau，保留当前界面 · {err}");
                        unavailable = true;
                    }
                    continue;
                }
            };
            if view
                .update(cx, |v, cx| {
                    v.next_ui = Some(edit);
                    cx.notify()
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

impl View {
    pub(super) fn dev_frame(&mut self, model: Model) -> mlua::Result<Rc<crate::shell::Node>> {
        if !self.editor.blocked()
            && !self.editor.immersive()
            && !self.shell.has_popup()
            && self.input.marked.is_empty()
            && let Some(edit) = self.next_ui.take()
        {
            let start = Instant::now();
            match edit.and_then(|edit| self.shell.reload_compiled(&edit, &model)) {
                Ok(()) => eprintln!("[dev-ui] 已更新工作区 · 主线程 {:.2?}", start.elapsed()),
                Err(err) => {
                    eprintln!("[dev-ui] ui/workspace.luau · {err}");
                    self.editor
                        .error("Luau 脚本未通过检查，已保留当前界面".to_string());
                    self.layout.request_repaint();
                }
            }
        }
        self.shell.present(model.clone()).or_else(|err| {
            // A view not visible at reload time may have a broken render path.
            eprintln!("[dev-ui] ui/workspace.luau · {err}");
            let mut fallback = Shell::new()?;
            let root = fallback.present(model)?;
            self.shell = fallback;
            self.editor
                .error("Luau 组件无法渲染，已恢复内置界面".to_string());
            self.layout.request_repaint();
            Ok(root)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_deduplicates_and_recovers_after_failed_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.luau");
        let mut watcher = Watcher::new();
        assert!(watcher.poll(&path).is_err());
        fs::write(&path, &watcher.source).unwrap();
        assert!(watcher.poll(&path).unwrap().is_none());
        fs::write(&path, "local x: number = ").unwrap();
        assert!(watcher.poll(&path).unwrap().unwrap().is_err());
        assert!(watcher.poll(&path).unwrap().is_none());
        fs::write(&path, vec![b' '; WorkspaceEdit::MAX_BYTES + 1]).unwrap();
        assert!(watcher.poll(&path).is_err());
        fs::write(&path, "local x: number = 1; x += 1; return x").unwrap();
        assert!(watcher.poll(&path).unwrap().unwrap().is_ok());
        assert!(watcher.poll(&path).unwrap().is_none());
    }
}
