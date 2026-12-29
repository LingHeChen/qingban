use super::*;
use crate::shell::Node;
use std::rc::Rc;

fn part<'a>(root: &'a Node, key: &str) -> &'a Rc<Node> {
    root.children
        .iter()
        .find(|n| n.component.as_deref() == Some(key))
        .unwrap()
}

fn count_text(frame: &DocumentFrame, label: &str) -> usize {
    frame
        .shapes
        .iter()
        .filter(|shape| matches!(&shape.shape, Primitive::Text(t) if t.paragraph.text() == label))
        .count()
}

#[test]
fn windows_caption_keeps_a_drag_target_and_reserved_buttons_with_or_without_tabs() {
    let mut h = Harness::new();
    let mut shell = crate::shell::Shell::new().unwrap();
    let windows = |h: &Harness, width, height| {
        let mut model = h.app.model(width, height);
        model.mac = false;
        model.caption_width = workspace::CAPTION_WIDTH;
        model.mcp = "on";
        model.update_badge = "增量更新 v0.6.14".into();
        model
    };
    let check = |root: &Node| {
        let bar = part(root, "documents");
        assert_eq!(bar.style.height, Some(workspace::TAB_HEIGHT));
        assert!(bar.children.iter().any(|n| n.style.drag && n.style.grow));
        let slot = bar.children.last().unwrap();
        assert_eq!(slot.id, "caption.reserve");
        assert_eq!(slot.style.width, Some(workspace::CAPTION_WIDTH as f32));
        assert!(bar.find("updates").is_some() && bar.find("mcp").is_some());
    };
    for (w, hgt) in [(1180, 648), (830, 555), (651, 312)] {
        let root = shell.present(windows(&h, w, hgt)).unwrap();
        check(&root);
        assert!(part(&root, "documents").find("open").is_some());
        assert!(part(&root, "library").find("open").is_none());
        assert_eq!(shell.click("open", "").unwrap().0, "open");
    }
    for _ in 0..7 {
        h.run(Command::New(Kind::Word));
    }
    let active = format!("tab.{}", h.tab().id);
    for width in [1180, 1000, 830, 740, 651] {
        let mut model = windows(&h, width, 555);
        let root = shell.present(model.clone()).unwrap();
        check(&root);
        let tab = root.find(&active).unwrap();
        assert!(tab.style.width.unwrap() > 66.);
        assert!(root.find("open.tab").is_some() && root.find("prev").is_some());
        model.immersive = true;
        assert!(
            shell
                .present(model)
                .unwrap()
                .find("caption.reserve")
                .is_none()
        );
    }
    let mut mac = windows(&h, 1180, 648);
    mac.mac = true;
    mac.caption_width = 0;
    assert!(
        shell
            .present(mac)
            .unwrap()
            .find("caption.reserve")
            .is_none()
    );
}

#[test]
fn trackpad_help_and_shortcuts_share_the_dialog_without_mutating_the_document() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.run(Command::New(Kind::Sheet));
    h.run(Command::Help);
    let (mut shell, root) = h.shell();
    assert!(root.find("dialog.keys.touch").is_some());
    for (section, term) in [
        ("touch", "双指"),
        ("sheet", "插入函数"),
        ("word", "审阅"),
        ("slides", "总览"),
        ("pdf", "调整页序"),
        ("general", "Markdown"),
    ] {
        let cmd = shell.click(&format!("dialog.keys.{section}"), "").unwrap();
        assert!(cmd.0.is_empty());
        let root = shell.present(h.app.model(830, 555)).unwrap();
        assert!(
            root.find("dialog.overlay").unwrap().label().contains(term),
            "{section}"
        );
        assert!(root.find("dialog.updates").is_some());
        assert_eq!(root.find("dialog.swipes.off").is_some(), section == "touch");
    }
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.shell().1.find("dialog.overlay").is_none());
    assert!(!h.tab().dirty());
}

#[test]
fn trackpad_page_swipes_update_in_place_and_keep_existing_library_entries() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.app.home.files =
        serde_json::from_str(r#"{"recent":["notes.docx"],"stars":["slides.pptx"]}"#).unwrap();
    h.run(Command::New(Kind::Sheet));
    h.app.action(&h.ctx, "page_swipes", "off");
    assert_eq!(h.app.home.files.page_swipes, PageSwipes::Both);
    h.run(Command::Help);
    let mut shell = crate::shell::Shell::new().unwrap();
    let model = |h: &Harness| {
        let mut m = h.app.model(830, 555);
        m.mac = false;
        m.dialog.as_mut().unwrap().media = true;
        m
    };
    shell.present(model(&h)).unwrap();
    shell.click("dialog.keys.touch", "").unwrap();
    let root = shell.present(model(&h)).unwrap();
    let card = root.find("dialog.card").unwrap();
    assert!(card.label().contains("Ctrl 滚动"));
    let height = 2. * card.style.padding
        + card
            .children
            .iter()
            .map(|n| {
                n.style
                    .height
                    .unwrap_or_else(|| (n.style.font_size.unwrap() * 1.42).round())
            })
            .sum::<f32>();
    assert!(height <= h.size.y, "help dialog height {height}");
    let selected = card
        .find("dialog.swipes.both")
        .unwrap()
        .style
        .background
        .clone();
    assert!(selected.is_some());
    let generation = h.app.home.generation;
    for (key, mode) in [
        ("horizontal", PageSwipes::Horizontal),
        ("both", PageSwipes::Both),
        ("off", PageSwipes::Off),
    ] {
        let id = format!("dialog.swipes.{key}");
        let (cmd, arg) = shell.click(&id, "").unwrap();
        h.app.action(&h.ctx, &cmd, &arg);
        h.idle();
        let root = shell.present(model(&h)).unwrap();
        assert_eq!(root.find(&id).unwrap().style.background, selected);
        assert_eq!(h.ctx.input(|i| i.page_swipes), mode);
    }
    let bytes = serde_json::to_vec(&h.app.home.files).unwrap();
    let saved: home::Library = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved.page_swipes, PageSwipes::Off);
    assert_eq!(h.app.home.generation, generation);
    assert_eq!(saved.recent, [PathBuf::from("notes.docx")]);
    assert_eq!(saved.stars, [PathBuf::from("slides.pptx")]);
    assert_eq!(h.tab().states.len(), 1);
    assert!(!h.tab().dirty());
}

#[test]
fn every_kind_can_be_created_by_luau_saved_and_read_by_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.activate("help");
    let (_, root) = h.shell();
    assert!(
        root.find("dialog.overlay")
            .unwrap()
            .label()
            .contains("Markdown")
    );
    h.activate("dialog.cancel");
    for kind in Kind::ALL {
        h.key(Key::N, Modifiers::COMMAND);
        h.activate(&format!("dialog.new.{}", kind.ext()));
        assert_eq!(h.tab().body.kind(), kind);
        let path = dir.path().join(format!("中文 新建.{}", kind.ext()));
        let i = h.app.current.unwrap();
        assert!(h.app.save_to(i, path.clone(), false, None).unwrap());
        assert!(!h.tab().dirty());
        assert_eq!(Body::open(&path).unwrap().kind(), kind);
    }
    assert_eq!(h.app.tabs.len(), 6);
    let (_, root) = h.shell();
    assert!(root.find("prev").is_some());
    assert!(root.find("tab.6").is_some());
    h.activate("prev");
    assert!(h.app.current.unwrap() < 5);
    assert!(h.shell().1.find("next").is_some());
}

#[test]
fn luau_reuses_unmodified_chrome_but_rebinds_current_actions() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Sheet));
    let (mut shell, first) = h.shell();
    let model = h.app.model(1160, 774);
    assert!(Rc::ptr_eq(&first, &shell.present(model.clone()).unwrap()));
    for (key, height) in [("documents", 43.), ("commands", 49.)] {
        assert_eq!(part(&first, key).style.height, Some(height));
    }
    let mut m = model.clone();
    m.finding = true;
    let find = shell.present(m.clone()).unwrap();
    assert!(Rc::ptr_eq(
        part(&first, "documents"),
        part(&find, "documents")
    ));
    assert!(!Rc::ptr_eq(
        part(&first, "commands"),
        part(&find, "commands")
    ));
    m.tabs[0].dirty = true;
    let dirty = shell.present(m.clone()).unwrap();
    assert!(!Rc::ptr_eq(
        part(&find, "documents"),
        part(&dirty, "documents")
    ));
    assert!(Rc::ptr_eq(
        part(&find, "commands"),
        part(&dirty, "commands")
    ));
    assert_eq!(dirty.find("close.1").unwrap().children[0].icon, "dot");
    shell.context("tab", 1, 1140., 760.).unwrap();
    assert!(shell.has_popup());
    let (_, arg) = shell.click("context.save_as", "").unwrap();
    assert_eq!(arg, "1");
    assert!(!shell.has_popup());
    let unchanged = shell.present(m).unwrap();
    assert!(Rc::ptr_eq(
        part(&unchanged, "commands"),
        part(&dirty, "commands")
    ));
    assert!(Rc::ptr_eq(
        part(&unchanged, "documents"),
        part(&dirty, "documents")
    ));
    h.run(Command::Example(Kind::Pdf));
    let pdf = shell.present(h.app.model(830, 555)).unwrap();
    assert!(pdf.find("export").is_none());
    assert!(pdf.find("save").is_some());
    assert_eq!(
        shell.click("tab.1", "").unwrap(),
        ("switch".into(), "1".into())
    );
}

#[test]
fn dialog_commands_cannot_bypass_close_or_replace_the_wrong_tab() {
    let mut h = Harness::new();
    h.activate("new.docx");
    h.text("暂时保留");
    h.key(Key::W, Modifiers::COMMAND);
    assert!(!h.app.can_close());
    h.app.action(&h.ctx, "dialog_new", "xlsx");
    h.app.action(&h.ctx, "new", "xlsx");
    assert!(h.app.has_dialog());
    h.text("不应插入正文");
    h.activate("dialog.back");
    assert_eq!(h.word().lines[0].text, "暂时保留");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("保留.docx");
    h.app.save_to(0, path.clone(), false, None).unwrap();
    h.text("并保存");
    assert_eq!(
        h.word().lines[0].text,
        "暂时保留并保存",
        "取消关闭后继续在插入点编辑"
    );
    h.key(Key::N, Modifiers::COMMAND);
    h.activate("dialog.new.docx");
    h.text("第二份");
    assert_eq!(h.word().lines[0].text, "第二份");
    assert!(h.app.tabs.iter().all(Tab::dirty));
    h.run(Command::CloseAll);
    h.activate("dialog.save");
    assert!(matches!(h.app.prompt, Some(Prompt::Close(0, true))));
    assert_eq!(h.word().lines[0].text, "第二份");
    let Body::Word(first) = Body::open(&path).unwrap() else {
        panic!()
    };
    assert_eq!(first.lines[0].text, "暂时保留并保存");
    h.activate("dialog.discard");
    assert!(h.app.closing && h.app.tabs.is_empty());
}

#[test]
fn stale_file_sizes_and_shifted_indexes_cannot_retarget_a_context_action() {
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("甲.md");
    let b = dir.path().join("乙.md");
    std::fs::write(&a, b"first").unwrap();
    std::fs::write(&b, b"second").unwrap();
    h.app.home.record(&a);
    let (mut shell, root) = h.shell();
    let file_id = root.find("file.0").unwrap().key;
    shell.context("file", file_id, 350., 200.).unwrap();
    let (generation, stale) = h.app.files_to_check().unwrap().read();
    h.app.home.record(&b);
    h.app.file_sizes(generation, stale);
    assert!(h.app.home.sizes.is_empty());
    shell.present(h.app.model(1160, 774)).unwrap();
    let (cmd, arg) = shell.click("context.star", "").unwrap();
    h.app.action(&h.ctx, &cmd, &arg);
    assert_eq!(h.app.home.files.stars, vec![a.clone()]);
    std::fs::remove_file(&a).unwrap();
    let (generation, sizes) = h.app.files_to_check().unwrap().read();
    h.app.file_sizes(generation, sizes);
    assert!(h.app.files_to_check().is_none());
    let ready = h.app.model(1160, 774);
    assert!(!ready.files[1].available && ready.files[0].available);
    h.app.action(&h.ctx, "forget", &arg);
    h.app.action(&h.ctx, "forget", &arg);
    assert_eq!(h.app.home.files.recent, vec![b]);
}

#[cfg(feature = "mcp")]
#[test]
fn luau_dialog_commands_have_no_authority_in_mcp_settings() {
    let mut h = Harness::new();
    h.activate("mcp");
    for cmd in [
        "dialog_cancel",
        "dialog_save",
        "dialog_discard",
        "dialog_new",
        "allow",
        "request_access",
    ] {
        h.app.action(&h.ctx, cmd, "xlsx");
    }
    assert!(matches!(h.app.prompt, Some(Prompt::Agent)));
    let m = h.app.model(830, 555);
    assert!(m.modal && m.dialog.is_none());
    assert!(h.app.tabs.is_empty() && !h.app.agent.enabled() && !h.app.agent.granted());
}

#[test]
fn hot_reload_preserves_document_history_and_rejects_invalid_replacements() {
    let mut h = Harness::new();
    h.activate("new.docx");
    h.text("仍在编辑的中文");
    let (mut shell, root) = h.shell();
    assert!(root.find("home").is_some());
    let model = h.app.model(1160, 774);
    let source = include_str!("../../../ui/workspace.luau");
    let changed = source.replace("text(\"首页\",13", "text(\"主页\",13");
    assert_ne!(source, changed);
    let changed = format!(
        r#"
        local version: number = 1
        version += 1
        assert(version == 2 and require('./native-ui') == require('./ui'))
        assert(io == nil and os == nil and debug == nil and package == nil)
        assert(_G == nil and getfenv == nil and setfenv == nil and loadstring == nil)
        assert(rawset == nil and getmetatable == nil and dofile == nil and loadfile == nil)
        assert(not pcall(function() return rawset({{}}, 'key', 1) end))
        assert(not pcall(function() return getmetatable('') end))
        assert(not pcall(require, '../Cargo.toml'))
        assert(not pcall(function() table.insert = nil end))
        assert(not pcall(function() leaked = 1 end))
        {changed}"#
    );
    shell.reload(&changed, &model).unwrap();
    let next = shell.present(model.clone()).unwrap();
    assert_eq!(next.find("home").unwrap().label(), "主页");
    for wrong in [
        "not valid Luau!",
        "return {}",
        "while true do end",
        "return require('unregistered-file')",
        "return require('./../../workspace')",
        "return os.execute('')",
        "return io.open('')",
        &" ".repeat(1024 * 1024 + 1),
    ] {
        assert!(shell.reload(wrong, &model).is_err());
        assert!(Rc::ptr_eq(&next, &shell.present(model.clone()).unwrap()));
    }
    assert_eq!(h.word().lines[0].text, "仍在编辑的中文");
    let (cmd, arg) = shell.click("undo", "").unwrap();
    h.app.action(&h.ctx, &cmd, &arg);
    h.idle();
    assert!(h.word().lines[0].text.is_empty());
    shell.present(h.app.model(1160, 774)).unwrap();
    let (cmd, arg) = shell.click("redo", "").unwrap();
    h.app.action(&h.ctx, &cmd, &arg);
    h.idle();
    assert_eq!(h.word().lines[0].text, "仍在编辑的中文");
}

#[test]
fn luau_nested_mount_rollback_retains_old_events_and_cleans_up_once() {
    let h = Harness::new();
    let (mut shell, _) = h.shell();
    let model = h.app.model(1160, 774);
    let source = r#"
        local ui = require("./native-ui")
        local mode, title = ui.state("ready"), ui.state("loading")
        local events: {string} = {}
        local function record(event: string) table.insert(events, event) end
        local function child(name: string)
            return ui.component{
                key=name, cache=true,
                render=function() return ui.Button{id=name,text=title:get(),onClick=function()
                    mode:set("hidden")
                end} end,
                onMount=function()
                    record("mount " .. name)
                    title:set(name)
                    if name == "bad" then error("mount failed") end
                    return function() record("clean " .. name) end
                end,
                onUnmount=function() record("unmount " .. name) end
            }
        end
        local ready, bad = child("ready"), child("bad")
        local function empty() return ui.Div{} end
        local row = {}
        for _,key in ipairs({"documents","commands","library","context","dialog"}) do
            table.insert(row, ui.component{key=key,cache=true,render=empty})
        end
        table.insert(row, ui.component{key="status",cache=true,render=function()
            local view = mode:get()
            return ui.Row{
                ui.Button{id="fail",onClick=function() mode:set("bad") end},
                ui.Button{id="show",onClick=function() mode:set("ready") end},
                if view=="ready" then ready elseif view=="bad" then bad else ui.Div{}
            }
        end})
        local app = ui.app{root=ui.Column(row)}
        function app.present() end
        function app.context() end
        function app.dismiss() end
        function app.click(id, value)
            if id == "trace" then return mode:get(), table.concat(events, ",") end
            app.dispatch(id, value)
            return mode:get(), title:get()
        end
        return app"#;
    shell.reload(source, &model).unwrap();
    let first = shell.present(model.clone()).unwrap();
    assert_eq!(first.find("ready").unwrap().text, "ready");
    // A no-op transaction reuses the entire root. The next child update
    // must still be able to find each unchanged descendant in the cache.
    assert_eq!(shell.click("trace", "").unwrap().1, "mount ready");
    assert!(Rc::ptr_eq(&first, &shell.present(model.clone()).unwrap()));
    assert!(
        shell
            .click("fail", "")
            .unwrap_err()
            .to_string()
            .contains("mount failed")
    );
    assert!(Rc::ptr_eq(&first, &shell.present(model.clone()).unwrap()));
    assert_eq!(
        shell.click("trace", "").unwrap(),
        ("ready".into(), "mount ready,mount bad,unmount bad".into())
    );
    assert_eq!(
        shell.click("ready", "").unwrap(),
        ("hidden".into(), "ready".into())
    );
    assert!(shell.click("ready", "").is_err());
    assert!(
        shell
            .present(model.clone())
            .unwrap()
            .find("ready")
            .is_none()
    );
    shell.click("show", "").unwrap();
    assert_eq!(
        shell.click("trace", "").unwrap().1,
        "mount ready,mount bad,unmount bad,clean ready,unmount ready,mount ready"
    );
    assert!(Rc::ptr_eq(
        part(&first, "documents"),
        part(&shell.present(model).unwrap(), "documents")
    ));
}

fn native_input(
    h: &mut Harness,
    input: &mut crate::app::input::Input,
    close: bool,
    files: Vec<std::path::PathBuf>,
) -> DocumentFrame {
    let raw = FrameInput {
        screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
        dropped_files: files,
        ..Default::default()
    };
    input.run_layout(&h.ctx, &mut h.app, raw, close, false)
}

#[test]
fn ime_uses_keyboard_cell_and_keeps_candidates_out_of_the_workbook() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    let mut input = crate::app::input::Input::default();
    let anchor = native_input(&mut h, &mut input, false, vec![]).ime.unwrap();
    let key = |key| Event::Key {
        key,
        pressed: true,
        modifiers: Modifiers::NONE,
    };
    input.events.push(key(Key::ArrowRight));
    let second = native_input(&mut h, &mut input, false, vec![]).ime.unwrap();
    assert!(second.left() > anchor.left() && second.top() == anchor.top());
    assert_eq!(h.tab().view.grid.at, (0, 1));
    for (mark, event) in [
        ("ri", Key::ArrowDown),
        ("riqi", Key::Backspace),
        ("日期", Key::Enter),
        ("", Key::ArrowUp),
    ] {
        input.mark(None, mark, None);
        if !mark.is_empty() {
            input.events.push(key(event));
        }
        let next = native_input(&mut h, &mut input, false, vec![]);
        if mark.is_empty() {
            assert_eq!(next.ime, Some(second));
        } else {
            let caret = next.ime.unwrap();
            assert!(caret.left() > second.left() && caret.left() < second.left() + 96.);
            let cell_text: Vec<_> = next
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let Primitive::Text(t) = &shape.shape
                        && t.visual_bounding_rect().contains(second.center())
                    {
                        Some(t.paragraph.text())
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(cell_text, [mark], "预编辑不能与旧值重叠");
        }
        assert_eq!(h.tab().view.grid.at, (0, 1));
        assert_eq!(h.sheet().input((0, 1)), "日期");
        assert!(!h.tab().dirty());
    }
    input.mark(None, "baoming", None);
    input.commit("报名日期");
    native_input(&mut h, &mut input, false, vec![]);
    assert_eq!(h.sheet().input((0, 1)), "报名日期");
    assert_eq!(h.tab().at, 1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 1)), "日期");
    assert!(!h.tab().dirty());
    h.key(Key::F, Modifiers::COMMAND);
    let search = native_input(&mut h, &mut input, false, vec![]).ime.unwrap();
    assert!(search.top() < anchor.top(), "查找框优先于表格候选位置");
    input.mark(None, "ni", None);
    let preview = native_input(&mut h, &mut input, false, vec![]);
    assert_eq!(count_text(&preview, "ni"), 1);
    assert_eq!(count_text(&preview, "查找内容"), 0);
    assert!(count_text(&preview, "日期") >= 1);
}

#[test]
fn ime_previews_replacing_a_selection_without_changing_undo_or_text() {
    let mut h = Harness::new();
    let mut input = crate::app::input::Input::default();
    h.activate("new.docx");
    h.text("前甲乙后");
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.key(Key::ArrowLeft, Modifiers::SHIFT);
    h.key(Key::ArrowLeft, Modifiers::SHIFT);
    let old = h.tab().at;
    input.mark(None, "nihao", None);
    let frame = native_input(&mut h, &mut input, false, vec![]);
    assert_eq!(count_text(&frame, "前nihao后"), 1);
    assert_eq!(count_text(&frame, "前甲乙后"), 0);
    assert_eq!(h.word().lines[0].text, "前甲乙后");
    input.mark(None, "", None);
    let frame = native_input(&mut h, &mut input, false, vec![]);
    assert_eq!(count_text(&frame, "前甲乙后"), 1);
    assert_eq!(h.tab().at, old);
    input.mark(None, "nihao", None);
    input.commit("你好");
    native_input(&mut h, &mut input, false, vec![]);
    assert_eq!(h.word().lines[0].text, "前你好后");
}

#[test]
fn native_page_change_updates_toolbar_and_highlight_without_mouse_motion() {
    for kind in [Kind::Slides, Kind::Pdf] {
        let mut h = Harness::new();
        h.size = vec2(920., 640.);
        h.run(Command::Example(kind));
        let mut input = crate::app::input::Input::default();
        let rail = Rect::from_min_max(pos2(0., 92.), pos2(154., 580.));
        let pos = h.painted("2", rail).expect("第二张缩略图的页码");
        let pos = pos2(72., pos.y + if kind == Kind::Pdf { -74. } else { 15. });
        for pressed in [true, false] {
            input.events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let frame = native_input(&mut h, &mut input, false, vec![]);
        assert_eq!(h.tab().view.index, 1, "{kind:?}");
        fn toolbar(output: &DocumentFrame, label: &str) -> bool {
            output.shapes.iter().any(|s| {
                matches!(&s.shape, Primitive::Text(t)
                    if t.origin.y < 92. && t.paragraph.text() == label)
            })
        }
        assert!(toolbar(&frame, "2 / 3"), "{kind:?} 切页后未刷新工具栏");
        assert!(!toolbar(&frame, "1 / 3"));
        assert!(frame.shapes.iter().any(|s| {
            matches!(&s.shape, Primitive::Quad{rect, border, ..} if rect.contains(pos) && rect.right() < 154. && border.color == GREEN)
        }), "{kind:?} 切页后未刷新高亮");
        input.events.push(Event::Key {
            key: Key::PageUp,
            pressed: true,
            modifiers: Default::default(),
        });
        let frame = native_input(&mut h, &mut input, false, vec![]);
        assert_eq!(h.tab().view.index, 0);
        assert!(toolbar(&frame, "1 / 3"));
        let old = h.ctx.frame_id();
        native_input(&mut h, &mut input, false, vec![]);
        assert_eq!(h.ctx.frame_id(), old + 1, "静止时不重复排版");
    }
}

#[test]
fn native_paste_then_luau_save_in_same_frame_writes_the_new_text() {
    let mut h = Harness::new();
    h.activate("new.docx");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("同帧保存.docx");
    h.app.save_to(0, path.clone(), false, None).unwrap();
    let (mut shell, _) = h.shell();
    let mut input = crate::app::input::Input::default();
    input.events.push(Event::Paste("保留剪贴板内容".into()));
    let (cmd, arg) = shell.click("save", "").unwrap();
    input.command(cmd, arg);
    input.events.push(Event::Text("，继续输入".into()));
    native_input(&mut h, &mut input, false, vec![]);
    let Body::Word(word) = Body::open(&path).unwrap() else {
        panic!()
    };
    assert_eq!(word.lines[0].text, "保留剪贴板内容");
    assert_eq!(h.word().lines[0].text, "保留剪贴板内容，继续输入");
    assert!(h.tab().dirty());
}

#[test]
fn native_paste_then_close_cannot_discard_the_last_event() {
    let mut h = Harness::new();
    h.activate("new.docx");
    let mut input = crate::app::input::Input::default();
    input.events.push(Event::Paste("保留".into()));
    let out = native_input(&mut h, &mut input, true, vec![]);
    assert_eq!(h.word().lines[0].text, "保留");
    assert!(h.app.has_dialog() && !h.app.can_close());
    assert!(
        out.commands
            .iter()
            .any(|cmd| matches!(cmd, HostCommand::CancelClose))
    );
    h.activate("dialog.back");
    input.events.push(Event::Text("补充".into()));
    input.command("close".into(), "1".into());
    native_input(&mut h, &mut input, false, vec![]);
    assert_eq!(h.word().lines[0].text, "保留补充");
    assert!(matches!(h.app.prompt, Some(Prompt::Close(0, false))));
    h.activate("dialog.discard");
    assert!(h.app.can_close());
    let out = native_input(&mut h, &mut input, true, vec![]);
    assert!(
        out.commands
            .iter()
            .any(|cmd| matches!(cmd, HostCommand::Close))
    );
}

#[test]
fn native_drop_after_typing_keeps_text_in_the_original_tab() {
    let mut h = Harness::new();
    h.activate("new.docx");
    let dir = tempfile::tempdir().unwrap();
    let second = dir.path().join("拖入.md");
    std::fs::write(&second, "# 第二个文件").unwrap();
    let mut input = crate::app::input::Input::default();
    input.events.push(Event::Text("第一个文件".into()));
    native_input(&mut h, &mut input, false, vec![second]);
    assert_eq!(h.md().text, "# 第二个文件");
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Live);
    assert!(!h.tab().dirty());
    h.activate("tab.1");
    assert_eq!(h.word().lines[0].text, "第一个文件");
    assert!(h.tab().dirty());
}

#[test]
fn selection_status_uses_the_same_color_ids_as_mcp_and_only_invalidates_the_footer() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.run(Command::Example(Kind::Csv));
    let (mut shell, first) = h.shell();
    assert_eq!(part(&first, "status").style.height, Some(32.));
    assert!(part(&first, "status").label().contains("CSV"));
    assert!(first.find("zoom.fit").is_none());
    let before = h.app.model(830, 555);
    h.app.tabs[0]
        .view
        .grid
        .select_addresses("D2:D8,E2:E8,G2:G5")
        .unwrap();
    h.idle();
    let model = h.app.model(830, 555);
    let legend = &model.status.as_ref().unwrap().areas;
    assert_eq!(legend.len(), 3);
    for (a, l) in h.tab().view.grid.areas().iter().zip(legend) {
        assert_eq!(l.caption, a.caption(None));
        assert_eq!(l.color, format!("#{:06X}", a.swatch().rgb));
        assert_eq!(l.english, a.swatch().english);
    }
    assert_ne!(before.status, model.status);
    let state = shell.present(model).unwrap();
    for key in ["documents", "commands", "library", "context", "dialog"] {
        assert!(
            Rc::ptr_eq(part(&first, key), part(&state, key)),
            "不应更新 {key}"
        );
    }
    assert!(!Rc::ptr_eq(part(&first, "status"), part(&state, "status")));
    let labels = &state.find("status.details").unwrap().tip;
    for expected in ["蓝色  D2:D8", "橙色  E2:E8", "紫色  G2:G5", "blue  #1764D9"] {
        assert!(labels.contains(expected), "{labels}");
    }
    h.app.tabs[0]
        .view
        .grid
        .select_addresses("A1,A2,A3,A4,B1,B2,B3,B4,C1,C2,C3,C4")
        .unwrap();
    h.idle();
    let narrow = shell.present(h.app.model(830, 555)).unwrap();
    let text = narrow.find("status.details").unwrap();
    assert!(text.label().contains('+'));
    assert!(text.tip.contains("12 灰色  C4"));
    let wide = shell.present(h.app.model(2600, 855)).unwrap();
    assert!(
        wide.find("status.details")
            .unwrap()
            .label()
            .contains("12 灰色  C4")
    );
}

#[test]
fn native_zoom_actions_follow_the_current_document_through_tab_changes() {
    let mut h = Harness::new();
    h.activate("new.xlsx");
    h.activate("zoom.in");
    assert_eq!(h.tab().view.zoom, 1.1);
    assert!(
        h.shell()
            .1
            .find("zoom.reset")
            .unwrap()
            .label()
            .contains("110%")
    );
    h.activate("zoom.out");
    h.activate("zoom.out");
    assert_eq!(h.tab().view.zoom, 0.9);
    h.activate("zoom.reset");
    assert_eq!(h.tab().view.zoom, 1.);
    assert!(!h.tab().dirty());
    h.run(Command::Example(Kind::Pdf));
    h.activate("zoom.reset");
    assert!(!h.tab().view.fit);
    h.activate("zoom.fit");
    assert!(h.tab().view.fit);
    assert!(!h.tab().dirty());
    h.activate("tab.1");
    assert!(h.shell().1.find("zoom.fit").is_none());
    assert_eq!(h.tab().view.zoom, 1.);
    h.activate("home");
    assert!(h.shell().1.find("zoom.in").is_none());
}

#[test]
fn leaving_presentation_only_restores_fullscreen_when_it_was_entered_by_f5() {
    for already in [false, true] {
        let mut h = Harness::new();
        h.run(Command::New(Kind::Slides));
        for (key, wanted) in [(Key::F5, true), (Key::Escape, false)] {
            let raw = FrameInput {
                screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
                fullscreen: already || !wanted,
                events: vec![Event::Key {
                    key,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            };
            let out = h.ctx.run(raw, |ctx| h.app.draw(ctx));
            let changes: Vec<_> = out
                .commands
                .into_iter()
                .filter_map(|c| match c {
                    HostCommand::Fullscreen(on) => Some(on),
                    _ => None,
                })
                .collect();
            assert_eq!(h.tab().view.presentation.is_some(), wanted);
            assert_eq!(changes, if already { vec![] } else { vec![wanted] });
            h.idle();
        }
    }
}

#[cfg(feature = "media-ffmpeg")]
#[test]
#[ignore = "requires QB_MEDIA_FIXTURES"]
fn first_video_click_requests_a_frame_without_a_second_mouse_move() {
    use std::sync::{Arc, Mutex};
    let fixtures = PathBuf::from(std::env::var_os("QB_MEDIA_FIXTURES").unwrap());
    let wakes = Arc::new(Mutex::new(Vec::new()));
    let capture = wakes.clone();
    let mut h = Harness::new();
    h.ctx = CanvasContext::with_wake(move |delay| capture.lock().unwrap().push(delay));
    h.run(Command::New(Kind::Slides));
    let i = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[i].body else {
        unreachable!()
    };
    d.slides[0].shapes.clear();
    d.insert_media(0, &fixtures.join("h264-aac.mp4")).unwrap();
    d.slides.push(qingban::office::slides::Slide::blank());
    h.key(Key::F5, Modifiers::NONE);
    assert!(h.tab().view.media.key.is_none());
    let pos = pos2(h.size.x / 2., h.size.y / 2.);
    let mut input = crate::app::input::Input::default();
    for pressed in [true, false] {
        wakes.lock().unwrap().clear();
        input.events.push(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        native_input(&mut h, &mut input, false, vec![]);
    }
    h.app.tabs[i].view.media.test_mute();
    assert_eq!(h.tab().view.media.key, Some((0, 0)));
    assert!(h.tab().view.media.bar.is_none());
    assert!(
        wakes
            .lock()
            .unwrap()
            .iter()
            .any(|&d| d <= Duration::from_millis(100))
    );
    h.key(Key::K, Modifiers::NONE);
    std::thread::sleep(Duration::from_millis(90));
    h.idle();
    assert!(!h.tab().view.media.test_snapshot()[0].1.playing);
    h.key(Key::C, Modifiers::NONE);
    let bar = h.tab().view.media.bar.unwrap();
    let track = |ratio: f32| bar.left_center() + vec2(90. + 273. * ratio, 0.);
    let pointer = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(track(0.1))]);
    h.frame(vec![pointer(track(0.1), true)]);
    h.frame(vec![Event::PointerMoved(track(0.56))]);
    h.frame(vec![Event::PointerMoved(track(0.74))]);
    h.frame(vec![pointer(track(0.74), false)]);
    let start = Instant::now();
    loop {
        h.idle();
        let s = &h.tab().view.media.test_snapshot()[0].1;
        assert!(s.error.is_none() && !s.playing);
        if !s.seeking && (s.position / s.duration - 0.74).abs() < 0.01 {
            let timestamp = h
                .tab()
                .view
                .media
                .frame_time()
                .expect("暂停时要解出真实画面");
            assert!(
                (timestamp - s.position).abs() < 0.05,
                "PTS={timestamp}, playhead={}",
                s.position
            );
            eprintln!(
                "暂停拖动至 {:.3} 秒，实际画面时间 {:.3} 秒",
                s.position, timestamp
            );
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "定位超时，进度 {} / {}",
            s.position,
            s.duration
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.tab().view.index, 0, "拖动不能切页");
    h.key(Key::C, Modifiers::NONE);
    for (key, at_end) in [(Key::L, true), (Key::J, false)] {
        h.key(key, Modifiers::NONE);
        h.wait_for(|tab| {
            let status = &tab.view.media.test_snapshot()[0].1;
            let target = if at_end { status.duration } else { 0. };
            !status.seeking
                && !status.playing
                && (target - status.position).abs() < 0.01
                && tab
                    .view
                    .media
                    .frame_time()
                    .is_some_and(|pts| (pts - target).abs() < 0.05)
        });
        assert!(
            h.tab().view.media.bar.is_none(),
            "键盘快进或后退不会呼出控制条"
        );
        assert_eq!(h.tab().view.index, 0);
    }
    wakes.lock().unwrap().clear();
    h.idle();
    assert!(
        wakes
            .lock()
            .unwrap()
            .iter()
            .all(|delay| *delay > Duration::from_millis(100)),
        "停止操作后暂停画面不应持续请求高频刷新"
    );
    h.key(Key::K, Modifiers::NONE);
    std::thread::sleep(Duration::from_millis(80));
    h.idle();
    assert!(h.tab().view.media.test_snapshot()[0].1.playing);
    h.key(Key::End, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 1);
    assert!(h.tab().view.media.key.is_none());
    h.key(Key::Home, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 0);
    h.key(Key::Escape, Modifiers::NONE);
}

#[test]
fn presentation_menu_plays_from_first_or_current_and_mouse_reveal_is_opt_in() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let i = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[i].body else {
        unreachable!()
    };
    d.slides.push(qingban::office::slides::Slide::blank());
    h.app.tabs[i].view.goto(1);
    h.idle();
    let label = h.painted("放映", Rect::EVERYTHING).expect("放映按钮");
    let more = label + vec2(39., 0.);
    assert!(!h.tab().view.media.edge_controls);
    h.click(more.x, more.y);
    h.click_label("移至底部显示媒体控制条");
    assert!(h.tab().view.media.edge_controls);
    if !Popup::is_any_open(&h.ctx) {
        h.click(more.x, more.y);
    }
    h.click_label("在窗口中放映");
    assert!(h.app.presenting());
    assert_eq!(h.tab().view.index, 1);
    h.key(Key::Escape, Modifiers::NONE);
    h.click(more.x, more.y);
    h.click_label("从头放映");
    assert!(h.app.presenting());
    assert_eq!(h.tab().view.index, 0);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.tab().dirty());
    assert!(h.tab().view.media.edge_controls);
    h.click_label("放映");
    assert!(h.app.presenting());
}

#[test]
fn presentation_numbers_blackout_and_windowed_mode_do_not_mutate_slides() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let i = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[i].body else {
        unreachable!()
    };
    d.slides
        .extend((1..12).map(|_| qingban::office::slides::Slide::blank()));
    h.idle();
    let out = h.ctx.run(
        FrameInput {
            screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
            modifiers: Modifiers::SHIFT,
            events: vec![Event::Key {
                key: Key::F5,
                pressed: true,
                modifiers: Modifiers::SHIFT,
            }],
            ..Default::default()
        },
        |ctx| h.app.draw(ctx),
    );
    assert!(h.app.presenting());
    assert!(
        !out.commands
            .iter()
            .any(|c| matches!(c, HostCommand::Fullscreen(_)))
    );
    h.idle();
    let run = |h: &mut Harness, keys: &[Key]| {
        for &k in keys {
            h.key(k, Modifiers::NONE);
        }
    };
    run(&mut h, &[Key::Num1, Key::Num9, Key::Enter]);
    assert_eq!(h.tab().view.index, 0);
    assert!(
        h.painted("请输入 1 至 12 之间的页码", Rect::EVERYTHING)
            .is_some()
    );
    run(
        &mut h,
        &[Key::Num1, Key::Num9, Key::Backspace, Key::Num2, Key::Enter],
    );
    assert_eq!(h.tab().view.index, 11);
    run(&mut h, &[Key::Num1, Key::Num2, Key::Enter]);
    assert!(h.app.presenting(), "在最后一页输入本页页码不能退出");
    run(&mut h, &[Key::Num1, Key::Enter, Key::B, Key::ArrowRight]);
    assert_eq!(h.tab().view.index, 0);
    assert!(h.tab().view.presentation.as_ref().unwrap().black);
    h.click(130., 170.);
    assert!(!h.tab().view.presentation.as_ref().unwrap().black);
    assert_eq!(h.tab().view.index, 0, "解除黑屏不翻页");
    run(&mut h, &[Key::Num2, Key::Enter, Key::B, Key::Escape]);
    assert!(!h.app.presenting());
    assert_eq!(h.tab().view.index, 1);
    assert!(!h.tab().dirty());
    h.key(Key::F5, Modifiers::SHIFT);
    assert!(!h.tab().view.presentation.as_ref().unwrap().black);
}
