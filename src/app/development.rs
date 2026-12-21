//! Opt-in iteration on the trusted workspace source. There is no watch path
//! from CLI arguments, document contents, an MCP client or the release bundle.
use super::*;
use crate::editor::workspace::Model;
use std::fs;

const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui/workspace.lua");

pub(super) fn watch(cx: &Context<View>) {
    cx.spawn(async move |view, cx| {
        let mut previous = include_str!("../../ui/workspace.lua").to_owned();
        let mut unavailable = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            if view.upgrade().is_none() {
                break;
            }
            let source = cx
                .background_executor()
                .spawn(async {
                    let info = fs::metadata(FILE).ok()?;
                    if !info.is_file() || info.len() > 1024 * 1024 {
                        return None;
                    }
                    fs::read_to_string(FILE).ok()
                })
                .await;
            let Some(source) = source else {
                if !unavailable {
                    eprintln!("[dev-ui] 无法读取 ui/workspace.lua，保留当前界面");
                    unavailable = true;
                }
                continue;
            };
            unavailable = false;
            if source == previous {
                continue;
            }
            previous = source.clone();
            if view
                .update(cx, |v, cx| {
                    v.next_ui = Some(source);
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
            && let Some(source) = self.next_ui.take()
        {
            match self.shell.reload(&source, &model) {
                Ok(()) => eprintln!("[dev-ui] 已更新工作区"),
                Err(err) => {
                    eprintln!("[dev-ui] {err}");
                    self.editor
                        .error("Lua 脚本未通过检查，已保留当前界面".to_string());
                    self.layout.request_repaint();
                }
            }
        }
        self.shell.present(model.clone()).or_else(|err| {
            // A view not visible at reload time may have a broken render path.
            eprintln!("[dev-ui] {err}");
            let mut fallback = Shell::new()?;
            let root = fallback.present(model)?;
            self.shell = fallback;
            self.editor
                .error("Lua 组件无法渲染，已恢复内置界面".to_string());
            self.layout.request_repaint();
            Ok(root)
        })
    }
}
