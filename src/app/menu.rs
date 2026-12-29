//! Menu clicks and keyboard shortcuts use the same editor input queue. In
//! particular, quitting must take the dirty-tab and print-preview paths.
use super::*;
use crate::controls::{Event, Key, Modifiers};
use crate::field::{Copy, Cut, Paste, SelectAll};
use gpui::{
    App, InteractiveElement, KeyBinding, Menu, MenuItem as Item, OsAction, SystemMenuType, actions,
};

actions!(
    qingban_desktop,
    [
        Shortcuts,
        Preferences,
        CheckUpdates,
        Recovery,
        PasteOptions,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        New,
        Open,
        Close,
        Save,
        SaveAs,
        Export,
        Print,
        Undo,
        Redo,
        Find,
        Library,
        Larger,
        Smaller,
        Minimize,
        Zoom,
        Fullscreen
    ]
);
#[cfg(feature = "mcp")]
actions!(qingban_desktop, [McpSettings]);

pub(crate) fn install(cx: &mut App) {
    let when = Some("Qingban");
    cx.bind_keys([
        KeyBinding::new("cmd-,", Preferences, when),
        KeyBinding::new("cmd-h", Hide, when),
        KeyBinding::new("cmd-alt-h", HideOthers, when),
        KeyBinding::new("cmd-q", Quit, when),
        KeyBinding::new("cmd-n", New, when),
        KeyBinding::new("cmd-o", Open, when),
        KeyBinding::new("cmd-w", Close, when),
        KeyBinding::new("cmd-s", Save, when),
        KeyBinding::new("cmd-shift-s", SaveAs, when),
        KeyBinding::new("cmd-e", Export, when),
        KeyBinding::new("cmd-p", Print, when),
        KeyBinding::new("cmd-z", Undo, when),
        KeyBinding::new("cmd-shift-z", Redo, when),
        KeyBinding::new("cmd-x", Cut, when),
        KeyBinding::new("cmd-c", Copy, when),
        KeyBinding::new("cmd-v", Paste, when),
        KeyBinding::new("cmd-alt-v", PasteOptions, when),
        KeyBinding::new("cmd-a", SelectAll, when),
        KeyBinding::new("cmd-f", Find, when),
        KeyBinding::new("cmd-0", Library, when),
        KeyBinding::new("cmd-=", Larger, when),
        KeyBinding::new("cmd--", Smaller, when),
        KeyBinding::new("cmd-m", Minimize, when),
        KeyBinding::new("ctrl-cmd-f", Fullscreen, when),
    ]);
    cx.set_menus(vec![
        Menu {
            name: "轻办".into(),
            items: vec![
                Item::action("关于轻办与快捷键", Shortcuts),
                Item::action("设置…", Preferences),
                Item::action("检查更新…", CheckUpdates),
                #[cfg(feature = "mcp")]
                Item::action("MCP 连接与权限…", McpSettings),
                Item::separator(),
                Item::os_submenu("服务", SystemMenuType::Services),
                Item::separator(),
                Item::action("隐藏轻办", Hide),
                Item::action("隐藏其他应用", HideOthers),
                Item::action("全部显示", ShowAll),
                Item::separator(),
                Item::action("退出轻办", Quit),
            ],
        },
        Menu {
            name: "文件".into(),
            items: vec![
                Item::action("新建…", New),
                Item::action("打开…", Open),
                Item::action("关闭标签", Close),
                Item::separator(),
                Item::action("保存", Save),
                Item::action("另存为…", SaveAs),
                Item::action("备份与恢复…", Recovery),
                Item::action("导出 PDF…", Export),
                Item::separator(),
                Item::action("打印预览…", Print),
            ],
        },
        Menu {
            name: "编辑".into(),
            items: vec![
                Item::os_action("撤销", Undo, OsAction::Undo),
                Item::os_action("重做", Redo, OsAction::Redo),
                Item::separator(),
                Item::os_action("剪切", Cut, OsAction::Cut),
                Item::os_action("复制", Copy, OsAction::Copy),
                Item::os_action("粘贴", Paste, OsAction::Paste),
                Item::action("选择性粘贴…", PasteOptions),
                Item::os_action("全选", SelectAll, OsAction::SelectAll),
                Item::separator(),
                Item::action("查找", Find),
            ],
        },
        Menu {
            name: "显示".into(),
            items: vec![
                Item::action("返回首页", Library),
                Item::separator(),
                Item::action("放大", Larger),
                Item::action("缩小", Smaller),
                Item::separator(),
                Item::action("切换全屏幕", Fullscreen),
            ],
        },
        Menu {
            name: "窗口".into(),
            items: vec![Item::action("最小化", Minimize), Item::action("缩放", Zoom)],
        },
        Menu {
            name: "帮助".into(),
            items: vec![Item::action("快捷键与触控板", Shortcuts)],
        },
    ]);
}

impl View {
    fn menu_key(&mut self, key: Key, shift: bool, cx: &mut Context<Self>) {
        if self.shell.has_popup() {
            let _ = self.shell.dismiss();
            cx.notify();
        }
        if self.editor.has_dialog() {
            if matches!(key, Key::W | Key::Q) || (key == Key::N && self.editor.new_dialog()) {
                self.dispatch("dialog.cancel", "", cx);
            }
            return;
        }
        for pressed in [true, false] {
            self.input.events.push(Event::Key {
                key,
                pressed,
                modifiers: Modifiers {
                    command: true,
                    mac_cmd: true,
                    shift,
                    ..Default::default()
                },
            });
        }
        cx.notify();
    }
}

pub(super) fn attach<E: InteractiveElement>(root: E, cx: &Context<View>, view: &View) -> E {
    let root = root
        .key_context("Qingban")
        .on_action(|_: &Hide, _, cx| cx.hide())
        .on_action(|_: &HideOthers, _, cx| cx.hide_other_apps())
        .on_action(|_: &ShowAll, _, cx| cx.unhide_other_apps())
        .on_action(|_: &Minimize, w, _| w.minimize_window())
        .on_action(|_: &Zoom, w, _| w.zoom_window());
    if view.editor.panel_active() {
        return root;
    }
    let root = root
        .on_action(cx.listener(|v, _: &Quit, _, cx| v.menu_key(Key::Q, false, cx)))
        .on_action(cx.listener(|v, _: &Close, _, cx| v.menu_key(Key::W, false, cx)));
    let root = if view.editor.new_dialog() || !view.editor.blocked() && !view.editor.immersive() {
        root.on_action(cx.listener(|v, _: &New, _, cx| v.menu_key(Key::N, false, cx)))
    } else {
        root
    };
    let root = if view.editor.settings_open() || !view.editor.blocked() && !view.editor.immersive()
    {
        root.on_action(cx.listener(|v, _: &Preferences, _, cx| v.menu_key(Key::Comma, false, cx)))
    } else {
        root
    };
    if view.editor.has_dialog() {
        return root;
    }
    // Field actions bubble up only if a focused search field didn't consume
    // them. Native file dialogs are handled by the AppKit responder chain.
    let root = root
        .on_action(cx.listener(|v, _: &Cut, _, cx| {
            v.input.events.push(Event::Cut);
            cx.notify();
        }))
        .on_action(cx.listener(|v, _: &Copy, _, cx| {
            v.input.events.push(Event::Copy);
            cx.notify();
        }))
        .on_action(cx.listener(|v, _: &Paste, _, cx| {
            v.input.paste(cx);
            cx.notify();
        }))
        .on_action(cx.listener(|v, _: &SelectAll, _, cx| v.menu_key(Key::A, false, cx)));
    if view.editor.blocked() {
        return root;
    }
    let root = root.on_action(cx.listener(|v, _: &Print, _, cx| v.menu_key(Key::P, false, cx)));
    if view.editor.immersive() {
        return root;
    }
    let root = if view.editor.can_open_paste_options() {
        root.on_action(cx.listener(|v, _: &PasteOptions, _, cx| {
            v.input.command("paste_options".into(), String::new());
            cx.notify();
        }))
    } else {
        root
    };
    #[cfg(feature = "mcp")]
    let root = root.on_action(cx.listener(|v, _: &McpSettings, _, cx| {
        v.input.command("mcp".into(), String::new());
        cx.notify();
    }));
    let root = root
        .on_action(|_: &Fullscreen, w, _| w.toggle_fullscreen())
        .on_action(cx.listener(|v, _: &Recovery, _, cx| {
            if v.shell.has_popup() {
                let _ = v.shell.dismiss();
            }
            v.input.command("recovery".into(), String::new());
            cx.notify();
        }))
        .on_action(cx.listener(|v, _: &CheckUpdates, _, cx| {
            if v.shell.has_popup() {
                let _ = v.shell.dismiss();
            }
            v.input.command("updates".into(), String::new());
            cx.notify();
        }))
        .on_action(cx.listener(|v, _: &Shortcuts, _, cx| {
            if v.shell.has_popup() {
                let _ = v.shell.dismiss();
            }
            v.input.command("help".into(), String::new());
            cx.notify();
        }))
        .on_action(cx.listener(|v, _: &Open, _, cx| v.menu_key(Key::O, false, cx)))
        .on_action(cx.listener(|v, _: &Library, _, cx| v.menu_key(Key::Num0, false, cx)))
        .on_action(cx.listener(|v, _: &Find, _, cx| v.menu_key(Key::F, false, cx)));
    if !view.editor.editing() {
        return root;
    }
    let root = root
        .on_action(cx.listener(|v, _: &Save, _, cx| v.menu_key(Key::S, false, cx)))
        .on_action(cx.listener(|v, _: &SaveAs, _, cx| v.menu_key(Key::S, true, cx)))
        .on_action(cx.listener(|v, _: &Undo, _, cx| v.menu_key(Key::Z, false, cx)))
        .on_action(cx.listener(|v, _: &Redo, _, cx| v.menu_key(Key::Z, true, cx)))
        .on_action(cx.listener(|v, _: &Larger, _, cx| v.menu_key(Key::Equals, false, cx)))
        .on_action(cx.listener(|v, _: &Smaller, _, cx| v.menu_key(Key::Minus, false, cx)));
    if view.shell.has_action("export") {
        root.on_action(cx.listener(|v, _: &Export, _, cx| v.menu_key(Key::E, false, cx)))
    } else {
        root
    }
}
