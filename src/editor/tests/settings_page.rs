use super::*;

#[test]
fn short_settings_scrolls_the_page_below_fixed_navigation_and_close() {
    for height in [360., 420., 500.] {
        let mut h = Harness::new();
        h.size = vec2(830., 555.);
        h.activate("settings");
        h.size.y = height;
        h.idle();
        let screen = Rect::from_min_size(Location::ZERO, h.size);
        assert!(h.painted("仅手动翻页", screen).is_none());
        h.frame(vec![
            Event::PointerMoved(pos2(420., height * 0.5)),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -500.),
                modifiers: Modifiers::NONE,
            },
        ]);
        h.click_label("仅手动翻页");
        let saved = serde_json::to_value(&h.app.home.files).unwrap();
        assert_eq!(saved["preferences"]["manual_slides"], true);
        h.click_label("关于与更新");
        assert!(h.painted("检查更新", screen).is_some());
        h.click(777., 67.);
        assert!(h.app.prompt.is_none());
    }
}

#[test]
fn settings_apply_immediately_and_keep_the_existing_file_and_library() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.app.home.files =
        serde_json::from_str(r#"{"recent":["one.doc"],"stars":["keep.xls"]}"#).unwrap();
    h.app.system_appearance(true);
    h.idle();
    assert!(dark());
    h.activate("settings");
    assert!(matches!(h.app.prompt, Some(Prompt::Settings)));
    h.click_label("浅色");
    assert!(!dark());
    h.click_label("深色");
    h.app.system_appearance(false);
    assert!(dark());
    h.click_label("跟随系统");
    assert!(!dark());
    h.click_label("125%");
    h.click_label("仅横滑");
    h.click_label("减少动态效果");
    h.click_label("阅读与目录");
    assert!(h.painted("PDF 连续滚动", Rect::EVERYTHING).is_none());
    h.click_label("适合页宽");
    h.click_label("查看");
    h.click_label("显示 PDF 侧栏");
    h.click_label("备份与隐私");
    h.click_label("记录最近使用的文件");
    h.click_label("清空记录");
    h.click_label("取消");
    h.app.home.record(Path::new("private.csv"));
    h.key(Key::Comma, Modifiers::COMMAND);
    assert!(h.app.prompt.is_none());
    let mut saved = serde_json::to_value(&h.app.home.files).unwrap();
    assert!(saved["preferences"].get("continuous_pdf").is_none());
    assert_eq!(saved["preferences"]["markdown"], "preview");
    let mut live = saved.clone();
    live["preferences"]["markdown"] = "live".into();
    for old in ["source", "split"] {
        let mut prior = saved.clone();
        prior["preferences"]["markdown"] = old.into();
        let migrated: home::Library = serde_json::from_value(prior).unwrap();
        assert_eq!(serde_json::to_value(migrated).unwrap(), live);
    }
    let mut h = Harness::new();
    saved["preferences"]["continuous_pdf"] = false.into();
    h.app.home.files = serde_json::from_value(saved).unwrap();
    assert_eq!(h.app.home.files.recent, [PathBuf::from("one.doc")]);
    assert_eq!(h.app.home.files.page_swipes, PageSwipes::Horizontal);
    h.run(Command::Example(Kind::Markdown));
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Preview);
    assert_eq!(h.tab().view.zoom, 1.25);
    h.run(Command::Example(Kind::Slides));
    assert!(h.tab().view.reduce_motion);
    h.run(Command::Example(Kind::Pdf));
    assert!(h.tab().view.fit && h.tab().view.pdf.width_mode && !h.tab().view.sidebar);
    h.activate("settings");
    h.click_label("备份与隐私");
    h.click_label("清空记录");
    h.click_label("确认清空");
    assert!(h.app.home.files.recent.is_empty());
    assert_eq!(h.app.home.files.stars, [PathBuf::from("keep.xls")]);
    h.key(Key::W, Modifiers::COMMAND);
    assert!(h.app.prompt.is_none());
    assert_eq!(h.app.tabs.len(), 3);
    assert!(h.app.tabs.iter().all(|tab| !tab.dirty()));
}

#[test]
fn repeat_shortcuts_dismiss_panels_without_committing_or_losing_the_caret() {
    let mut h = Harness::new();
    let cmd = Modifiers::COMMAND;
    let shift = cmd | Modifiers::SHIFT;
    h.key(Key::N, cmd);
    assert!(h.app.new_dialog());
    h.key(Key::N, cmd);
    assert!(h.app.prompt.is_none() && h.app.tabs.is_empty());
    h.run(Command::New(Kind::Markdown));
    h.text("初稿");
    let original = h.ctx.memory(|m| m.focused());
    assert!(original.is_some());
    h.key(Key::F, cmd);
    assert!(h.tab().view.find.open);
    h.text("初");
    h.key(Key::F, cmd);
    assert!(!h.tab().view.find.open);
    assert_eq!(h.ctx.memory(|m| m.focused()), original);
    h.text("续");
    assert_eq!(h.md().text, "初稿续");
    h.key(Key::F, cmd);
    assert!(h.painted("初", Rect::EVERYTHING).is_some());
    let (replace, mods) = if cfg!(target_os = "macos") {
        (Key::F, Modifiers { alt: true, ..cmd })
    } else {
        (Key::H, cmd)
    };
    h.key(replace, mods);
    assert!(h.tab().view.find.replace && h.tab().view.find.open);
    h.key(replace, mods);
    assert!(!h.tab().view.find.open);
    for (key, mods, prompt) in [
        (Key::P, shift, Prompt::Palette),
        (Key::Comma, cmd, Prompt::Settings),
    ] {
        h.key(key, mods);
        assert!(h.app.prompt == Some(prompt));
        h.key(key, mods);
        assert!(h.app.prompt.is_none());
        assert_eq!(h.ctx.memory(|m| m.focused()), original);
    }
    h.key(Key::P, cmd);
    assert!(h.app.preview.is_some());
    h.key(Key::P, cmd);
    assert!(h.app.preview.is_none());
    h.run(Command::New(Kind::Sheet));
    h.key(Key::G, cmd);
    h.text("F4");
    h.key(Key::G, cmd);
    assert_eq!(h.tab().view.grid.at, (0, 0));
    assert!(h.ctx.memory(|m| m.focused()).is_none());
    h.key(Key::G, cmd);
    h.text("C5");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.grid.at, (4, 2));
    assert!(!h.tab().dirty());
    h.text("临时输入");
    h.key(Key::Comma, cmd);
    assert!(h.app.prompt == Some(Prompt::Settings));
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.app.prompt.is_none());
    assert_eq!(h.sheet().input((4, 2)), "临时输入");
    h.text("继续");
    assert_eq!(h.sheet().input((4, 2)), "临时输入继续");
}

#[test]
fn outline_gestures_remember_width_per_format_and_double_click_to_reset() {
    let mut h = Harness::new();
    h.size = vec2(1000., 680.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for (kind, width, new) in [(Kind::Markdown, 190., 317.), (Kind::Pdf, 174., 291.)] {
        h.run(Command::Example(kind));
        let start = pos2(width, 242.);
        let end = pos2(new, 241.);
        h.frame(vec![Event::PointerMoved(start)]);
        h.frame(vec![button(start, true)]);
        h.frame(vec![Event::PointerMoved(end), button(end, false)]);
        h.idle();
        assert_eq!(h.tab().view.rail.preferred, Some(new), "{kind:?}");
        assert!(!h.tab().dirty());
    }
    for (kind, w) in [(Kind::Markdown, 317.), (Kind::Pdf, 291.)] {
        h.run(Command::Example(kind));
        assert_eq!(h.tab().view.rail.preferred, Some(w));
        for _ in 0..2 {
            h.click(w, 215.);
        }
        assert_eq!(h.tab().view.rail.preferred, None);
        assert!(!h.tab().dirty());
    }
}
