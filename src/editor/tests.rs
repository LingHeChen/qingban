mod clean;
mod comparison;
mod conditional;
mod desktop;
mod graphics;
mod grid_layout;
mod grid_paste;
mod markdown_live;
mod office_workflow;
mod pdf_content;
mod presentation;
mod runtime_bench;
mod settings_page;
mod trackpad;
mod word_forms;
use super::*;
use qingban::office::{sheet::Sheet, slides::Deck, word::Word};

struct Harness {
    ctx: CanvasContext,
    app: App,
    size: Delta,
    fullscreen: bool,
    copied: Option<String>,
    copied_png: Option<Vec<u8>>,
    copy_marker: Option<String>,
    opened_url: Option<String>,
    paste_requested: bool,
    cut_requested: bool,
}
impl Harness {
    fn new() -> Self {
        let ctx = CanvasContext::default();
        let app = App::new(&ctx);
        let mut h = Self {
            ctx,
            app,
            size: vec2(1160., 774.),
            fullscreen: false,
            copied: None,
            copied_png: None,
            copy_marker: None,
            opened_url: None,
            paste_requested: false,
            cut_requested: false,
        };
        h.idle();
        h
    }
    fn frame(&mut self, events: Vec<Event>) {
        let raw = FrameInput {
            // Native double-click handling uses the time of the actual input batch.
            time: Some(self.ctx.frame_id() as f64 / 60.),
            screen_rect: Some(Rect::from_min_size(Location::ZERO, self.size)),
            modifiers: events
                .iter()
                .find_map(|e| {
                    if let Event::Key { modifiers, .. } | Event::PointerButton { modifiers, .. } = e
                    {
                        Some(*modifiers)
                    } else {
                        None
                    }
                })
                .unwrap_or_default(),
            events,
            ..Default::default()
        };
        for cmd in self.draw_frame(raw).commands {
            match cmd {
                HostCommand::CopyPng(png) => {
                    self.copied_png = Some(png);
                    self.copied = None;
                    self.copy_marker = None;
                }
                HostCommand::CopyText(s) => {
                    self.copied_png = None;
                    self.copied = Some(s);
                    self.copy_marker = None;
                }
                HostCommand::CopyLocal(s, marker) => {
                    self.copied_png = None;
                    self.copied = Some(s);
                    self.copy_marker = Some(marker);
                }
                HostCommand::OpenLink(link) => self.opened_url = Some(link),
                HostCommand::RequestPaste => self.paste_requested = true,
                HostCommand::RequestCut => self.cut_requested = true,
                _ => (),
            }
        }
    }
    fn draw_frame(&mut self, mut input: FrameInput) -> DocumentFrame {
        // Input, timed playback and paint-only queries share one host window.
        // A fullscreen request takes effect on the following frame.
        input.fullscreen = self.fullscreen;
        let output = self.ctx.run(input, |ctx| self.app.draw(ctx));
        for cmd in &output.commands {
            if let HostCommand::Fullscreen(on) = cmd {
                self.fullscreen = *on;
            }
        }
        output
    }
    fn shell(&self) -> (crate::shell::Shell, std::rc::Rc<crate::shell::Node>) {
        let mut shell = crate::shell::Shell::new().unwrap();
        let root = shell
            .present(self.app.model(self.size.x as u32, self.size.y as u32))
            .unwrap();
        (shell, root)
    }
    fn activate(&mut self, id: &str) {
        let (mut shell, root) = self.shell();
        assert!(root.find(id).is_some(), "界面中找不到 {id}");
        let (cmd, arg) = shell.click(id, "").unwrap();
        self.app.action(&self.ctx, &cmd, &arg);
        self.idle();
    }
    fn click(&mut self, x: f32, y: f32) {
        self.press(pos2(x, y), PointerButton::Primary);
    }
    fn right(&mut self, name: &str) {
        let pos = self
            .painted(name, Rect::EVERYTHING)
            .unwrap_or_else(|| panic!("找不到 {name}"));
        self.press(pos, PointerButton::Secondary);
    }
    fn press(&mut self, pos: Location, button: PointerButton) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            }])
        }
        self.idle();
    }
    fn key(&mut self, k: Key, m: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key: k,
                pressed,
                modifiers: m,
            }]);
        }
        self.idle();
    }
    fn text(&mut self, text: &str) {
        self.frame(vec![Event::Text(text.to_string())]);
        self.idle();
    }
    fn idle(&mut self) {
        self.frame(vec![]);
        self.frame(vec![]);
    }
    fn run(&mut self, cmd: Command) {
        self.app.run(&self.ctx, cmd);
        self.idle();
    }
    fn tab(&self) -> &Tab {
        &self.app.tabs[self.app.current.unwrap()]
    }
    fn word(&self) -> &Word {
        let Body::Word(w) = &self.tab().body else {
            panic!()
        };
        w
    }
    fn sheet(&self) -> &Sheet {
        let Body::Sheet(b) = &self.tab().body else {
            panic!()
        };
        &b.sheets[self.tab().view.index]
    }
    fn deck(&self) -> &Deck {
        let Body::Slides(d) = &self.tab().body else {
            panic!()
        };
        d
    }
}
#[test]
fn new_word_typing_enter_and_undo() {
    let mut t = Harness::new();
    t.activate("new.docx");
    assert_eq!(t.word().lines.len(), 1);
    t.text("轻办");
    assert_eq!(t.word().lines[0].text, "轻办");
    t.key(Key::Enter, Modifiers::NONE);
    t.text("第二段");
    assert_eq!(t.word().lines[1].text, "第二段");
    t.key(Key::B, Modifiers::COMMAND);
    assert!(t.word().lines[1].style.bold);
    t.key(Key::Z, Modifiers::COMMAND);
    assert!(!t.word().lines[1].style.bold);
    t.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(t.word().lines[1].style.bold);
    t.key(Key::W, Modifiers::COMMAND);
    assert!(matches!(t.app.prompt, Some(Prompt::Close(0, false))));
    t.key(Key::Escape, Modifiers::NONE);
    assert!(t.app.prompt.is_none());
    t.key(Key::Q, Modifiers::COMMAND);
    assert!(matches!(t.app.prompt, Some(Prompt::Close(0, true))));
}
#[test]
fn visible_totals_deduplicate_ranges_copy_and_cancel_on_selection_change() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.activate("new.xlsx");
    h.frame(vec![Event::Paste("1\t=A1*2\n3\t4".into())]);
    let i = h.app.current.unwrap();
    h.app.tabs[i]
        .view
        .grid
        .select_addresses("A1:B1,B1:B2")
        .unwrap();
    h.idle();
    h.activate("metric.sum");
    assert_eq!(h.copied.as_deref(), Some("7"));
    h.activate("metric.count");
    assert_eq!(h.copied.as_deref(), Some("3"));
    let (_, root) = h.shell();
    let average = root.find("metric.average").unwrap();
    assert_eq!(average.label(), "平均  ≈2.33");
    assert!(average.tip.contains("2.3333333333"));
    h.activate("metric.average");
    assert_eq!(h.copied.as_deref(), Some("2.3333333333"));
    h.app.tabs[i]
        .view
        .grid
        .select_addresses("A1:B12000")
        .unwrap();
    h.idle();
    h.activate("metric.measure");
    h.wait_for(|tab| {
        tab.view
            .grid
            .metrics()
            .iter()
            .any(|(key, _, value)| *key == "sum" && value == "10")
    });
    h.activate("metric.average");
    assert_eq!(h.copied.as_deref(), Some("2.5"));
    h.app.tabs[i]
        .view
        .grid
        .select_addresses("A1:B50000")
        .unwrap();
    h.idle();
    h.activate("metric.measure");
    h.app.tabs[i].view.grid.select_addresses("A1").unwrap();
    h.idle();
    assert!(h.tab().view.grid.metrics().is_empty());
}
#[test]
fn number_format_toolbar_and_context_preserve_values() {
    use qingban::office::sheet::NumberStyle;
    let mut h = Harness::new();
    h.activate("new.xlsx");
    h.frame(vec![Event::Paste("12345.6789\t=A1*2".into())]);
    let i = h.app.current.unwrap();
    h.app.tabs[i].view.grid.select_addresses("A1:B1").unwrap();
    h.idle();
    let (_, root) = h.shell();
    assert_eq!(
        root.find("metric.sum").unwrap().label(),
        "合计  37,037.0367"
    );
    h.click_label("数字格式");
    h.click_label("金额");
    assert_eq!(
        h.sheet().style((0, 1)).number_style(),
        NumberStyle::Currency
    );
    h.right("¥12,345.68");
    h.click_label("数字格式");
    h.click_label("增加小数位");
    assert_eq!(h.sheet().style((0, 0)).decimal_places(), Some(3));
    assert_eq!(h.sheet().input((0, 0)), "12345.6789");
    assert_eq!(h.sheet().input((0, 1)), "=A1*2");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().style((0, 0)).decimal_places(), Some(2));
}
#[test]
fn sheet_borders_toolbar_context_and_undo() {
    use qingban::office::sheet::{Border, BorderStyle, Borders};
    let mut h = Harness::new();
    h.activate("new.xlsx");
    h.frame(vec![Event::Paste("标题\t数值\n样例\t42".into())]);
    let i = h.app.current.unwrap();
    h.app.tabs[i]
        .view
        .grid
        .select_addresses("A1:B2,D2:E3")
        .unwrap();
    h.idle();
    h.click_label("边框");
    h.click_label("全部边框");
    let thin = Some(Border::default());
    let all = Borders {
        left: thin,
        right: thin,
        top: thin,
        bottom: thin,
    };
    for at in [(0, 0), (1, 1), (1, 3), (2, 4)] {
        assert_eq!(h.sheet().style(at).borders, all);
    }
    assert_eq!(h.sheet().style((1, 2)).borders, Borders::default());
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().style((2, 4)).borders, Borders::default());
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.sheet().style((0, 0)).borders, all);
    h.right("样例");
    h.click_label("边框");
    h.click_label("粗外边框");
    let b = h.sheet().style((1, 0)).borders;
    assert_eq!(b.bottom.unwrap().style, BorderStyle::Thick);
    assert_eq!(b.top, thin);
    assert_eq!(
        h.sheet().style((2, 4)).borders.right.unwrap().style,
        BorderStyle::Thick
    );
    h.click_label("边框");
    h.click_label("无边框");
    assert_eq!(h.sheet().style((0, 0)).borders, Borders::default());
    assert_eq!(h.sheet().style((2, 4)).borders, Borders::default());
    assert_eq!(h.sheet().input((1, 1)), "42");
    // Clearing one cell also removes the opposing copies of its shared edges.
    h.key(Key::Z, Modifiers::COMMAND);
    h.app.tabs[i].view.grid.select_addresses("A1").unwrap();
    h.idle();
    h.click_label("边框");
    h.click_label("无边框");
    assert!(h.sheet().style((0, 1)).borders.left.is_none());
    assert!(h.sheet().style((1, 0)).borders.top.is_none());
    assert_eq!(h.sheet().style((1, 0)).borders.right, thin);
}
#[test]
fn grid_local_copy_keeps_formulas_while_plain_paste_stays_plain() {
    let mut h = Harness::new();
    h.activate("new.xlsx");
    h.frame(vec![Event::Paste("10\t=A1*2\n3\t".into())]);
    h.app.tabs[0].view.grid.select((0, 1));
    h.key(Key::B, Modifiers::COMMAND);
    assert!(h.sheet().style((0, 1)).bold);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("20"));
    let paste = |h: &mut Harness, values_only| {
        h.frame(vec![Event::PasteWithOptions {
            text: h.copied.clone().unwrap(),
            marker: h.copy_marker.clone(),
            values_only,
        }])
    };
    h.key(Key::ArrowDown, Modifiers::NONE);
    paste(&mut h, false);
    assert_eq!(h.sheet().input((1, 1)), "=A2*2");
    assert_eq!(
        qingban::office::formula::Calc::new(h.sheet()).display((1, 1)),
        "6"
    );
    assert!(h.sheet().style((1, 1)).bold);
    h.key(Key::ArrowRight, Modifiers::NONE);
    paste(&mut h, true);
    assert_eq!(h.sheet().input((1, 2)), "20");
    assert!(!h.sheet().style((1, 2)).bold);
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.frame(vec![Event::Paste("20".into())]);
    assert!(!h.sheet().is_formula((2, 2)));
    h.app.tabs[0].view.grid.select((0, 1));
    h.frame(vec![Event::Cut]);
    assert_eq!(h.sheet().input((0, 1)), "=A1*2");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().input((0, 1)), "=A1*2");
    h.frame(vec![Event::Cut]);
    h.key(Key::ArrowRight, Modifiers::NONE);
    paste(&mut h, false);
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.sheet().input((0, 1)), "");
    assert_eq!(h.sheet().input((0, 2)), "=A1*2");
    assert!(h.sheet().style((0, 2)).bold);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 1)), "=A1*2");
    assert_eq!(h.sheet().input((0, 2)), "");
    h.app.tabs[0].view.grid.select_addresses("A1:B1").unwrap();
    h.frame(vec![Event::Cut]);
    h.app.tabs[0].view.grid.select((3, 0));
    paste(&mut h, false);
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.sheet().input((3, 1)), "=A4*2");
    assert_eq!(
        qingban::office::formula::Calc::new(h.sheet()).display((3, 1)),
        "20"
    );
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 1)), "=A1*2");
    assert_eq!(h.sheet().input((3, 0)), "");
}
#[test]
fn grid_edit_and_paste() {
    let mut t = Harness::new();
    t.activate("new.xlsx");
    t.click(190., 200.);
    t.text("1");
    t.text("2");
    assert_eq!(t.sheet().input((1, 1)), "12");
    t.key(Key::Enter, Modifiers::NONE);
    t.frame(vec![Event::Paste("15\t=SUM(B2:B3)".to_owned())]);
    t.idle();
    assert_eq!(t.sheet().input((2, 1)), "15");
    assert_eq!(
        qingban::office::formula::Calc::new(t.sheet()).display((2, 2)),
        "27"
    );
    t.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(t.sheet().input((2, 1)), "");
    t.click(25., 724.);
    assert_eq!(t.tab().view.index, 1);
    t.click(78., 164.);
    t.click(78., 164.);
    t.text("新工作表");
    assert_eq!(t.sheet().input((0, 0)), "新工作表");
}
#[test]
fn edit_slide_and_switch() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Slides));
    t.click(423., 360.);
    t.click(423., 360.);
    assert!(t.tab().view.editing);
    t.text("新标题");
    assert_eq!(t.deck().slides[0].shapes[0].text, "新标题");
    t.key(Key::Escape, Modifiers::NONE);
    t.click(259., 67.);
    assert_eq!(t.deck().slides.len(), 2);
    assert_eq!(t.tab().view.index, 1);
    t.click(92., 143.);
    assert_eq!(t.tab().view.index, 0);
    t.key(Key::F5, Modifiers::NONE);
    assert!(t.tab().view.presentation.is_some());
    t.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 1);
    t.key(Key::Escape, Modifiers::NONE);
    assert!(t.tab().view.presentation.is_none());
}
#[test]
fn media_slideshow_click_does_not_advance_and_can_exit() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Slides));
    let i = t.app.current.unwrap();
    let Body::Slides(d) = &mut t.app.tabs[i].body else {
        panic!()
    };
    let mut object = qingban::office::slides::Shape::textbox(
        d.width * 0.2,
        d.height * 0.2,
        d.width * 0.6,
        d.height * 0.6,
        "",
    );
    object.editable = false;
    object.media = Some(qingban::office::slides::Media {
        kind: qingban::office::slides::MediaKind::Video,
        source: qingban::office::slides::MediaSource::Missing,
        name: "缺失媒体测试".into(),
        playback: Default::default(),
    });
    d.slides[0].shapes = vec![object];
    d.slides.push(qingban::office::slides::Slide::blank());
    t.key(Key::F5, Modifiers::NONE);
    assert!(t.tab().view.presentation.is_some());
    t.click(580., 387.);
    assert_eq!(t.tab().view.index, 0, "点击媒体不能同时翻页");
    assert!(t.tab().view.presentation.is_some());
    t.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 1);
    assert!(t.tab().view.media.key.is_none());
    t.key(Key::Escape, Modifiers::NONE);
    assert!(t.tab().view.presentation.is_none());
}

#[test]
fn media_settings_are_visible_editable_and_undoable() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Slides));
    let i = t.app.current.unwrap();
    let Body::Slides(d) = &mut t.app.tabs[i].body else {
        panic!()
    };
    let mut object = qingban::office::slides::Shape::textbox(180., 100., 450., 240., "");
    object.editable = false;
    object.media = Some(qingban::office::slides::Media {
        kind: qingban::office::slides::MediaKind::Video,
        source: qingban::office::slides::MediaSource::Missing,
        name: "设置测试".into(),
        playback: Default::default(),
    });
    d.slides[0].shapes = vec![object];
    t.app.tabs[i].view.selection = Some(0);
    t.app.tabs[i].view.edit();
    t.idle();
    let preview = t
        .painted("播放预览", Rect::EVERYTHING)
        .expect("编辑区必须提供可见预览入口");
    let looping = t.painted("循环播放直到切页", Rect::EVERYTHING).unwrap();
    t.click(looping.x, looping.y);
    assert!(
        t.deck().slides[0].shapes[0]
            .media
            .as_ref()
            .unwrap()
            .playback
            .looping
    );
    t.key(Key::Z, Modifiers::COMMAND);
    assert!(
        !t.deck().slides[0].shapes[0]
            .media
            .as_ref()
            .unwrap()
            .playback
            .looping
    );
    t.app.tabs[i].view.selection = Some(0);
    t.idle();
    let start = t.painted("点击媒体后播放", Rect::EVERYTHING).unwrap();
    t.click(start.x, start.y);
    let auto = t.painted("进入本页直接播放", Rect::EVERYTHING).unwrap();
    t.click(auto.x, auto.y);
    assert_eq!(
        t.deck().slides[0].shapes[0]
            .media
            .as_ref()
            .unwrap()
            .playback
            .start,
        qingban::office::slides::MediaStart::Automatic
    );
    t.click(preview.x, preview.y);
    assert!(t.tab().view.presentation.is_none(), "预览不能进入全屏放映");
    assert_eq!(t.tab().view.selection, Some(0), "控件点击不能落到画布");
}

#[test]
fn media_page_click_consumes_once_then_advances() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Slides));
    let i = t.app.current.unwrap();
    let Body::Slides(d) = &mut t.app.tabs[i].body else {
        panic!()
    };
    let mut object = qingban::office::slides::Shape::textbox(200., 200., 300., 200., "");
    object.editable = false;
    object.media = Some(qingban::office::slides::Media {
        kind: qingban::office::slides::MediaKind::Video,
        source: qingban::office::slides::MediaSource::Missing,
        name: "页面点击测试".into(),
        playback: qingban::office::slides::PlaybackSettings {
            start: qingban::office::slides::MediaStart::OnPageClick,
            looping: false,
        },
    });
    d.slides[0].shapes = vec![object];
    d.slides.push(qingban::office::slides::Slide::blank());
    t.key(Key::F5, Modifiers::NONE);
    t.click(30., 80.);
    assert_eq!(t.tab().view.index, 0, "首次页面点击启动媒体，不翻页");
    t.click(30., 80.);
    assert_eq!(t.tab().view.index, 1, "已触发媒体后可正常翻页");
    t.key(Key::ArrowLeft, Modifiers::NONE);
    t.key(Key::Space, Modifiers::NONE);
    assert_eq!(
        t.tab().view.index,
        0,
        "重新进入页面重置触发状态，空格也能播放"
    );
    t.key(Key::Enter, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 1);
    t.key(Key::Escape, Modifiers::NONE);
}

#[cfg(feature = "media-ffmpeg")]
#[test]
#[ignore = "requires QB_MEDIA_FIXTURES and a working macOS audio device"]
fn media_real_edit_preview_transport_and_auto_multiple() {
    use qingban::office::slides::{MediaStart, Slide};
    let fixtures = PathBuf::from(std::env::var_os("QB_MEDIA_FIXTURES").expect("QB_MEDIA_FIXTURES"));
    let mut t = Harness::new();
    t.run(Command::New(Kind::Slides));
    let i = t.app.current.unwrap();
    let Body::Slides(d) = &mut t.app.tabs[i].body else {
        panic!()
    };
    d.slides[0].shapes.clear();
    d.insert_media(0, &fixtures.join("h264-aac.mp4")).unwrap();
    d.slides[0].shapes[0]
        .media
        .as_mut()
        .unwrap()
        .playback
        .looping = true;
    d.insert_media(0, &fixtures.join("audio.mp3")).unwrap();
    for o in &mut d.slides[0].shapes {
        o.media.as_mut().unwrap().playback.start = MediaStart::Automatic;
    }
    d.slides.push(Slide::blank());
    t.app.tabs[i].view.selection = Some(0);
    t.idle();
    assert!(t.tab().view.media.key.is_none(), "编辑打开不自动播");
    let p = t.painted("播放预览", Rect::EVERYTHING).unwrap();
    t.click(p.x, p.y);
    t.app.tabs[i].view.media.test_mute();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        t.idle();
        let status = t.tab().view.media.test_snapshot();
        assert_eq!(status.len(), 1, "预览按钮必须真正启动一个播放器");
        assert!(status[0].1.error.is_none(), "{:?}", status[0].1.error);
        if status[0].1.position > 0.15 && status[0].2 {
            break;
        }
        assert!(Instant::now() < deadline, "编辑预览未输出视频帧");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(t.tab().view.presentation.is_none());
    let bar = t.tab().view.media.bar.expect("编辑区显示控制条");
    let p = bar.left_center() + vec2(26., 0.);
    t.click(p.x, p.y);
    std::thread::sleep(Duration::from_millis(80));
    t.idle();
    assert!(!t.tab().view.media.test_snapshot()[0].1.playing);
    let p = bar.right_center() - vec2(24., 0.);
    t.click(p.x, p.y);
    assert!(t.tab().view.media.key.is_none(), "编辑控制条应能停止");
    assert_eq!(t.tab().view.selection, Some(0));
    t.key(Key::F5, Modifiers::NONE);
    t.app.tabs[i].view.media.test_mute();
    assert_eq!(
        t.tab().view.media.test_snapshot().len(),
        2,
        "同页自动音视频应分别启动"
    );
    assert!(t.tab().view.media.bar.is_none(), "自动放映时默认隐藏控制条");
    t.key(Key::K, Modifiers::NONE);
    t.key(Key::B, Modifiers::NONE);
    std::thread::sleep(Duration::from_millis(60));
    assert!(t.tab().view.presentation.as_ref().unwrap().black);
    t.key(Key::B, Modifiers::NONE);
    std::thread::sleep(Duration::from_millis(80));
    t.idle();
    let current = t.tab().view.media.key.unwrap().1;
    for (id, status, _) in t.tab().view.media.test_snapshot() {
        assert_eq!(
            status.playing,
            id != current,
            "黑屏恢复不能启动手动暂停的对象"
        );
    }
    assert!(t.tab().view.media.bar.is_none());
    t.key(Key::C, Modifiers::NONE);
    assert!(t.tab().view.media.bar.is_some());
    t.key(Key::C, Modifiers::NONE);
    assert!(t.tab().view.media.bar.is_none());
    t.frame(vec![Event::PointerMoved(pos2(
        t.size.x / 2.,
        t.size.y - 14.,
    ))]);
    assert!(
        t.tab().view.media.bar.is_none(),
        "默认移动到屏幕底部也不能遮挡演示"
    );
    t.app.tabs[i].view.media.edge_controls = true;
    t.frame(vec![Event::PointerMoved(pos2(
        t.size.x / 2.,
        t.size.y - 15.,
    ))]);
    let bar = t
        .tab()
        .view
        .media
        .bar
        .expect("启用鼠标唤出后移入底部显示控制条");
    t.frame(vec![Event::PointerMoved(pos2(90., 65.))]);
    assert!(t.tab().view.media.bar.is_none());
    t.key(Key::C, Modifiers::NONE);
    t.frame(vec![Event::PointerMoved(pos2(150., 300.))]);
    assert!(t.tab().view.media.bar.is_some(), "按 C 后可移入控制条");
    let p = bar.right_center() - vec2(24., 0.);
    t.click(p.x, p.y);
    t.idle();
    assert_eq!(
        t.tab().view.media.test_snapshot().len(),
        1,
        "停止后不应每帧自动重新启动"
    );
    t.key(Key::ArrowRight, Modifiers::NONE);
    assert!(t.tab().view.media.key.is_none(), "切页应停止全部媒体");
    t.key(Key::ArrowLeft, Modifiers::NONE);
    t.app.tabs[i].view.media.test_mute();
    assert_eq!(
        t.tab().view.media.test_snapshot().len(),
        2,
        "重入页应重置自动播放"
    );
    t.key(Key::Escape, Modifiers::NONE);
    assert!(t.tab().view.media.key.is_none());
}

#[test]
fn search_tabs_and_resizing() {
    let mut t = Harness::new();
    for k in Kind::ALL {
        t.run(Command::Example(k));
    }
    t.run(Command::Switch(3));
    t.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 1);
    t.key(Key::Num1, Modifiers::COMMAND);
    assert_eq!(t.app.current, Some(0));
    t.key(Key::F, Modifiers::COMMAND);
    t.text("现场分工");
    assert!(t.tab().view.index > 4);
    t.key(Key::Escape, Modifiers::NONE);
    t.size = vec2(830., 555.);
    for i in 0..Kind::ALL.len() {
        t.run(Command::Switch(i));
        t.key(Key::Minus, Modifiers::COMMAND);
        t.key(Key::Equals, Modifiers::COMMAND);
    }
    t.key(Key::Num0, Modifiers::COMMAND);
    assert_eq!(t.app.current, None);
}

#[test]
fn blank_page_click_and_table_input() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Word));
    t.click(591., 453.);
    t.text("点击空白处输入");
    assert_eq!(t.word().lines[0].text, "点击空白处输入");
    t.key(Key::Enter, Modifiers::NONE);
    t.text("第二段");
    t.key(Key::Z, Modifiers::COMMAND);
    t.text("重写");
    assert_eq!(t.word().lines[1].text, "重写");
    // The paragraphs before the table wrap differently with platform fonts.
    t.size.y = 1300.;
    t.run(Command::Example(Kind::Word));
    t.click_label("环节");
    let cell = t.tab().view.index;
    assert_eq!(t.word().lines[cell].text, "环节");
    t.text("修订");
    let edited = &t.word().lines[cell];
    assert!(edited.cell.is_some() && edited.text.contains("修订"));
    assert_eq!(edited.text.replace("修订", ""), "环节");
    let Body::Word(reopened) = Body::read(Kind::Word, t.tab().body.bytes().unwrap()).unwrap()
    else {
        unreachable!()
    };
    assert!(reopened.lines[cell].cell.is_some());
    assert_eq!(reopened.lines[cell].text, edited.text);
}
#[test]
fn external_change_prevents_overwrite() {
    let mut t = Harness::new();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("文件.docx");
    std::fs::write(&path, Kind::Word.template()).unwrap();
    t.app.add(
        "文件.docx".into(),
        Some(path.clone()),
        Body::open(&path).unwrap(),
    );
    let tab = &mut t.app.tabs[0];
    let Body::Word(doc) = &mut tab.body else {
        unreachable!()
    };
    doc.lines[0].text = "本地编辑".into();
    tab.view.edit();
    tab.record();
    assert!(tab.dirty());
    let alias = temp.path().join("同一文件.docx");
    std::fs::hard_link(&path, &alias).unwrap();
    std::fs::write(&path, b"external").unwrap();
    // Make the modification deterministic on coarse timestamp filesystems.
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
    assert!(t.app.save(0, false, None).is_err());
    for target in [&path, &alias] {
        assert!(t.app.save_to(0, target.clone(), true, Some(false)).is_err());
        assert_eq!(std::fs::read(target).unwrap(), b"external");
        assert!(t.tab().dirty());
        assert_eq!(t.tab().path.as_ref(), Some(&path));
    }
    let copy = temp.path().join("新副本.docx");
    assert!(t.app.save_to(0, copy.clone(), true, None).unwrap());
    assert!(!t.tab().dirty());
    assert_eq!(t.tab().path.as_ref(), Some(&copy));
    let Body::Word(saved) = Body::open(&copy).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[0].text, "本地编辑");
    assert_eq!(std::fs::read(&path).unwrap(), b"external");
}
#[test]
fn keyboard_movement_and_edit_history() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Sheet));
    t.frame(vec![Event::Paste("1\t2\n3\t4".into())]);
    t.key(Key::ArrowRight, Modifiers::SHIFT);
    t.key(Key::ArrowDown, Modifiers::SHIFT);
    t.key(Key::Delete, Modifiers::NONE);
    assert_eq!(t.sheet().tsv((0, 0), (1, 1)), "\t\n\t");
    t.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(t.sheet().tsv((0, 0), (1, 1)), "1\t2\n3\t4");
    t.key(Key::Z, Modifiers::COMMAND);
    assert!(!t.tab().dirty());
}

#[test]
fn pdf_targets_cannot_be_open_documents() {
    let mut t = Harness::new();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("文档.pdf");
    std::fs::write(&path, Kind::Pdf.example().1).unwrap();
    let alias = temp.path().join("副本.pdf");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    #[cfg(windows)]
    std::fs::hard_link(&path, &alias).unwrap();
    t.app.add(
        "文档.pdf".into(),
        Some(path.clone()),
        Body::open(&path).unwrap(),
    );
    assert!(t.app.check_target(&path, None).is_err());
    assert!(t.app.check_target(&alias, None).is_err());
    assert!(t.app.check_target(&path, Some(0)).is_ok());
    assert!(
        t.app
            .check_target(&temp.path().join("新建.pdf"), None)
            .is_ok()
    );
}

#[test]
fn spreadsheet_navigation_handles_wide_reverse_selection() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Sheet));
    t.click(45., 110.);
    t.text("XFD2000:A1");
    t.key(Key::Enter, Modifiers::NONE);
    assert_eq!(t.tab().view.grid.region(), ((0, 0), (1999, 16383)));
    t.key(Key::G, Modifiers::COMMAND);
    t.text("A1:XFD2000");
    t.key(Key::Enter, Modifiers::NONE);
    assert_eq!(t.tab().view.grid.region(), ((0, 0), (1999, 16383)));
    t.key(Key::G, Modifiers::COMMAND);
    t.text("ab24");
    t.key(Key::Enter, Modifiers::NONE);
    t.text("定位到这里");
    assert_eq!(t.sheet().input((23, 27)), "定位到这里");
    t.key(Key::Enter, Modifiers::NONE);
    t.key(Key::ArrowUp, Modifiers::NONE);
    t.key(Key::W, Modifiers::COMMAND);
    t.key(Key::Delete, Modifiers::NONE);
    assert_eq!(t.sheet().input((23, 27)), "定位到这里");
}

#[test]
fn sheet_wrap_reflows_visible_rows_and_undo_restores_height() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Sheet));
    t.frame(vec![Event::Paste(
        "列宽有限时需要显示完整的段落和说明\n下一行".into(),
    )]);
    t.idle();
    let next = |t: &mut Harness| t.painted("下一行", Rect::EVERYTHING).unwrap().y;
    let before = next(&mut t);
    t.press(pos2(75., 165.), PointerButton::Secondary);
    t.click_label("自动换行");
    t.idle();
    assert!(t.sheet().style((0, 0)).wrap);
    assert!(next(&mut t) > before);
    t.key(Key::Z, Modifiers::COMMAND);
    t.idle();
    assert!(!t.sheet().style((0, 0)).wrap);
    assert_eq!(next(&mut t), before);
}

#[test]
fn drag_and_undo_column_width() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Sheet));
    let a = pos2(156., 140.);
    let b = pos2(224., 140.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    t.frame(vec![Event::PointerMoved(a)]);
    t.frame(vec![button(a, true)]);
    t.frame(vec![Event::PointerMoved(b)]);
    t.frame(vec![button(b, false)]);
    t.idle();
    assert_eq!(t.sheet().column_width(0), 174.);
    t.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(t.sheet().column_width(0), 106.);
}

#[test]
fn multiline_paste_preserves_paragraphs_and_caret() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Word));
    t.text("开尾");
    t.key(Key::ArrowLeft, Modifiers::NONE);
    t.frame(vec![Event::Paste("头\r\n中间\n收".into())]);
    t.idle();
    assert_eq!(
        t.word()
            .lines
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>(),
        vec!["开头", "中间", "收尾"]
    );
    t.text("个");
    assert_eq!(t.word().lines[2].text, "收个尾");
    t.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 1);
    t.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 0);
    t.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 1);
    t.key(Key::Enter, Modifiers::SHIFT);
    assert_eq!(t.word().lines.len(), 3);
    assert!(t.word().lines[1].text.contains('\n'));
    t.key(Key::Z, Modifiers::COMMAND);
    t.key(Key::Z, Modifiers::COMMAND);
    t.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(t.word().lines.len(), 1);
    assert_eq!(t.word().lines[0].text, "开尾");
}

#[test]
fn leaving_pdf_releases_previews_and_keeps_edits() {
    let mut t = Harness::new();
    t.run(Command::Example(Kind::Pdf));
    assert!(!t.app.tabs[0].view.rendered.is_empty());
    t.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(t.tab().view.index, 1);
    t.run(Command::New(Kind::Sheet));
    assert!(t.app.tabs[0].view.rendered.is_empty());
    t.run(Command::Switch(0));
    assert!(!t.tab().view.rendered.is_empty());
    assert_eq!(t.tab().view.index, 1);
}

#[test]
fn word_layout_invalidation_and_offscreen_jump() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Word));
    let content = (1..=450)
        .map(|n| format!("文档段落 {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    t.frame(vec![Event::Paste(content)]);
    t.idle();
    assert_eq!(t.word().lines.len(), 450);
    assert_eq!(t.tab().view.index, 449);
    assert!(t.tab().view.paper.is_some());
    t.text("尾");
    assert_eq!(t.word().lines[449].text, "文档段落 450尾");
    t.key(Key::Z, Modifiers::COMMAND);
    t.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(t.word().lines.len(), 1);
    t.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(t.word().lines.len(), 450);
    t.key(Key::F, Modifiers::COMMAND);
    t.text("段落 399");
    assert_eq!(t.tab().view.index, 398);
    assert!(!t.tab().view.jump);
    t.key(Key::Escape, Modifiers::NONE);
    t.key(Key::Equals, Modifiers::COMMAND);
    assert!(t.tab().view.paper.is_some());
}

impl Harness {
    fn rendered(&mut self) -> crate::controls::DocumentFrame {
        let input = FrameInput {
            screen_rect: Some(Rect::from_min_size(Location::ZERO, self.size)),
            ..Default::default()
        };
        self.draw_frame(input)
    }
    fn painted(&mut self, text: &str, area: Rect) -> Option<Location> {
        // Prefer the visible menu item over a namesake in the underlying toolbar.
        self.rendered()
            .shapes
            .iter()
            .filter_map(|s| {
                let Primitive::Text(t) = &s.shape else {
                    return None;
                };
                let pos = t.visual_bounding_rect().center();
                (t.paragraph.text().trim_end() == text
                    && s.clip_rect.contains(pos)
                    && area.contains(pos))
                .then_some((s.order, pos))
            })
            .min_by_key(|(layer, _)| std::cmp::Reverse(*layer))
            .map(|(_, pt)| pt)
    }
    fn has_row(&mut self, row: usize) -> bool {
        let band = Rect::from_min_max(pos2(0., 155.), pos2(68., 703.));
        self.painted(&(row + 1).to_string(), band).is_some()
    }
    fn wait_for(&mut self, done: impl Fn(&Tab) -> bool) {
        let start = Instant::now();
        loop {
            self.frame(vec![]);
            if self.app.current.is_some() && done(self.tab()) {
                break;
            }
            assert!(
                !self.app.toast.as_ref().is_some_and(|t| t.2),
                "UI reported an error"
            );
            assert!(start.elapsed() < Duration::from_secs(60), "UI timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
        self.idle();
    }
}

#[test]
fn navigation_shows_very_distant_rows() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Sheet));
    let Body::Sheet(b) = &mut t.app.tabs[0].body else {
        unreachable!()
    };
    let bottom = 999_998;
    b.sheets[0].set((bottom, 25), "末尾".into());
    t.key(Key::ArrowDown, Modifiers::COMMAND);
    assert_eq!(t.tab().view.grid.region().0, (bottom, 0));
    assert!(t.has_row(bottom));
    t.key(Key::ArrowRight, Modifiers::COMMAND);
    assert_eq!(t.tab().view.grid.region().0, (bottom, 25));
    assert!(
        t.painted(
            "末尾",
            Rect::from_min_size(pos2(70., 155.), vec2(1080., 540.))
        )
        .is_some()
    );
    t.key(Key::F, Modifiers::COMMAND);
    t.size = vec2(830., 555.);
    t.idle();
    let small_body = Rect::from_min_max(pos2(68., 200.), pos2(830., 486.));
    assert!(
        t.painted("末尾", small_body).is_some(),
        "展开查找栏并缩小窗口时仍能看到原选区"
    );
    t.key(Key::Escape, Modifiers::NONE);
    t.key(Key::Home, Modifiers::COMMAND);
    assert!(t.has_row(0));
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn large_sheet_native_layout() {
    let mut t = Harness::new();
    let source: PathBuf = std::env::var_os("QINGBAN_TEST_XLSX").unwrap().into();
    let started = Instant::now();
    t.run(Command::Path(source.clone()));
    t.run(Command::Path(source));
    t.wait_for(|_| true);
    let first = started.elapsed();
    eprintln!("First sheet painted after {first:.2?}");
    if let Ok(row) = std::env::var("QINGBAN_TEST_HEADER") {
        t.wait_for(|tab| matches!(&tab.body,Body::Sheet(b) if b.sheets[tab.view.index].ready(12)));
        t.click_label("筛选");
        assert!(
            t.painted(&format!("第 {row} 行"), Rect::EVERYTHING)
                .is_some(),
            "incorrect automatic header"
        );
        t.key(Key::Escape, Modifiers::NONE);
        assert!(t.painted("筛选与排序", Rect::EVERYTHING).is_none());
        assert!(!t.tab().dirty());
        eprintln!("First sheet header detected at row {row}");
    }
    let Body::Sheet(b) = &t.tab().body else {
        unreachable!()
    };
    let i = b
        .sheets
        .iter()
        .rposition(|sh| sh.paged() && !sh.hidden)
        .expect("no large sheet");
    let name = b.sheets[i].name.clone();
    if b.active != i {
        assert!(!b.sheets[i].initialized());
    }
    let started = Instant::now();
    let pos = t
        .painted(
            &name,
            Rect::from_min_max(pos2(50., 704.), pos2(1155., 743.)),
        )
        .expect("tab not visible");
    t.click(pos.x, pos.y);
    assert_eq!(t.tab().view.index, i);
    t.wait_for(|tab| matches!(&tab.body,Body::Sheet(b) if b.sheets[i].ready(20)));
    let (bottom, last_col) = t.sheet().view_extent();
    let page = t.sheet().stats();
    assert!(!page.complete && page.indexed_through < bottom);
    let large = started.elapsed();
    eprintln!(
        "Large sheet painted after {:.2?}, {} rows indexed ({} uncompressed bytes)",
        large, page.indexed_through, page.decompressed_bytes
    );
    let frozen = t.sheet().frozen_header();
    assert!(t.has_row(0));
    if std::env::var_os("QINGBAN_BENCH_PLAN").is_some() && last_col == 4 {
        let headers = Rect::from_min_max(pos2(68., 127.), pos2(1160., 155.));
        let col = t.painted("J", headers).expect("窄表应填满窗口宽度");
        t.click(col.x, 202.);
        assert_eq!(t.tab().view.grid.at.1, 9);
        t.click(98., 173.);
        assert_eq!(t.tab().view.grid.at, (0, 0));
    }
    // Opening a cell/column menu must not touch a distant page just to
    // decide whether an action is enabled or to draw a range.
    let start = Instant::now();
    t.press(pos2(100., 201.), PointerButton::Secondary);
    assert!(t.painted("按此值筛选", Rect::EVERYTHING).is_some());
    t.key(Key::Escape, Modifiers::NONE);
    let col = t
        .painted("A", Rect::from_min_max(pos2(48., 127.), pos2(1020., 155.)))
        .unwrap();
    t.press(col, PointerButton::Secondary);
    assert!(t.painted("两列对账…", Rect::EVERYTHING).is_some());
    t.click_label("筛选此列…");
    assert!(t.painted("筛选与排序", Rect::EVERYTHING).is_some());
    t.key(Key::Escape, Modifiers::NONE);
    assert!(t.painted("筛选与排序", Rect::EVERYTHING).is_none());
    let st = t.sheet().stats();
    assert!(!st.complete && st.indexed_through < 1000);
    assert!(!t.tab().dirty());
    eprintln!(
        "Cell, column context menus and inspector in {:.2?}, {} rows indexed",
        start.elapsed(),
        st.indexed_through
    );
    let started = Instant::now();
    t.key(Key::ArrowDown, Modifiers::COMMAND);
    let dispatch = started.elapsed();
    eprintln!("Key handled in {dispatch:.2?}");
    t.wait_for(|tab| {
        tab.view.grid.region().0.0 == bottom
            && matches!(&tab.body,Body::Sheet(b) if b.sheets[i].ready(bottom))
    });
    assert!(t.has_row(bottom));
    if frozen {
        assert!(t.has_row(0));
    }
    let jump = started.elapsed();
    eprintln!(
        "Jumped to row {} and painted it in {:.2?}",
        bottom + 1,
        jump
    );
    for pos in [(bottom / 2, 0), (bottom, last_col), (0, 0)] {
        t.key(Key::G, Modifiers::COMMAND);
        t.text(&qingban::office::sheet::address(pos));
        t.key(Key::Enter, Modifiers::NONE);
        assert_eq!(t.tab().view.grid.region().0, pos);
        t.wait_for(|tab| matches!(&tab.body,Body::Sheet(b) if b.sheets[i].ready(pos.0)));
        assert!(t.has_row(pos.0));
        if frozen {
            assert!(t.has_row(0));
        }
    }
    assert_eq!(t.app.tabs.len(), 1);
    assert!(!t.tab().dirty());
    // Put a unique test value into the unsaved overlay only. Locate it by
    // searching from A1, then undo. Never save to the input file.
    let marker = "qingban-unique-search-test-marker";
    let tab = &mut t.app.tabs[0];
    let Body::Sheet(b) = &mut tab.body else {
        unreachable!()
    };
    assert!(b.sheets[i].set((bottom, last_col), marker.into()));
    tab.view.edit();
    tab.record();
    t.key(Key::F, Modifiers::COMMAND);
    t.text("another-test-value");
    assert!(t.tab().view.find.busy());
    t.key(Key::Escape, Modifiers::NONE);
    assert!(!t.tab().view.find.busy());
    t.key(Key::F, Modifiers::COMMAND);
    t.key(Key::A, Modifiers::COMMAND);
    t.text(marker);
    let scan = Instant::now();
    t.wait_for(|tab| !tab.view.find.busy());
    assert_eq!(t.tab().view.grid.region().0, (bottom, last_col));
    assert!(t.has_row(bottom));
    let find = scan.elapsed();
    eprintln!("Found and selected the last cell in {find:.2?}");
    let ms = |d: Duration| d.as_micros() as f64 / 1000.;
    let layout = serde_json::json!({
        "first_ms": ms(first), "large_sheet_ms": ms(large),
        "dispatch_ms": ms(dispatch), "jump_ms": ms(jump), "find_ms": ms(find),
        "initial_indexed": page.indexed_through, "initial_decoded_bytes": page.decompressed_bytes,
        "last_row": bottom + 1,
    });
    println!("QBL {layout}");
    t.key(Key::Escape, Modifiers::NONE);
    t.key(Key::Z, Modifiers::COMMAND);
    assert!(!t.tab().dirty());
    t.run(Command::Close(0));
    assert!(t.app.tabs.is_empty());
}

#[test]
#[ignore = "requires a local XLSX path in QINGBAN_TEST_XLSX"]
fn large_sheet_cancel_jump_and_first_edit() {
    let mut t = Harness::new();
    let source = PathBuf::from(std::env::var_os("QINGBAN_TEST_XLSX").unwrap());
    t.run(Command::Path(source));
    t.wait_for(|_| true);
    let Body::Sheet(b) = &t.tab().body else {
        unreachable!()
    };
    let i = b
        .sheets
        .iter()
        .rposition(|s| s.paged() && !s.hidden)
        .unwrap();
    let tab = &mut t.app.tabs[0];
    tab.view.goto(i);
    tab.view.grid.select((0, 0));
    t.wait_for(|tab| matches!(&tab.body,Body::Sheet(b) if b.sheets[i].ready(20)));
    let page = t.sheet().stats();
    assert!(page.indexed_through < 1000);
    for _ in 0..6 {
        t.frame(vec![
            Event::PointerMoved(pos2(390., 340.)),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., -510.),
                modifiers: Modifiers::NONE,
            },
        ]);
        t.idle();
    }
    for _ in 0..30 {
        t.idle();
    }
    assert!(
        t.sheet().indexed_through() > 64,
        "scroll did not request new rows"
    );
    t.wait_for(|tab| matches!(&tab.body,Body::Sheet(b) if b.sheets[i].ready(96)));
    let after = t.sheet().stats();
    assert!(after.indexed_through < 300 && !after.complete);
    eprintln!(
        "After scrolling: {} rows indexed, {} bytes decompressed",
        after.indexed_through, after.decompressed_bytes
    );
    // Scrolling keeps row 1 on screen only for a frozen header.
    assert_eq!(t.has_row(0), t.sheet().frozen_header());
    t.key(Key::Home, Modifiers::COMMAND);
    t.key(Key::ArrowDown, Modifiers::COMMAND);
    t.wait_for(|tab| matches!(&tab.body,Body::Sheet(b) if b.sheets[i].indexed_through()>5000));
    t.key(Key::Escape, Modifiers::NONE);
    for _ in 0..6 {
        t.idle();
        std::thread::sleep(Duration::from_millis(8));
    }
    let stopped = t.sheet().indexed_through();
    assert!(!t.sheet().complete());
    t.idle();
    assert_eq!(t.sheet().indexed_through(), stopped);
    eprintln!("Stopped distant jump at row {stopped}");
    t.key(Key::G, Modifiers::COMMAND);
    t.text("B2");
    t.key(Key::Enter, Modifiers::NONE);
    assert_eq!(t.tab().view.grid.region().0, (1, 1));
    let initial = t.sheet().input((1, 1)).into_owned();
    t.text("lazy-test");
    assert!(t.tab().view.grid.preparing());
    t.text("-second");
    t.wait_for(|tab| !tab.view.grid.preparing());
    assert!(
        t.sheet().input((1, 1)) == "lazy-test-second",
        "typed content did not survive verification"
    );
    assert!(t.tab().dirty());
    t.key(Key::Enter, Modifiers::NONE);
    t.key(Key::Z, Modifiers::COMMAND);
    assert!(
        t.sheet().input((1, 1)) == initial,
        "undo did not restore original"
    );
    assert!(!t.tab().dirty());
}

#[cfg(windows)]
#[test]
fn windows_shortcuts_match_control_accelerators() {
    assert_eq!(theme::shortcut("另存为   ⇧⌘S"), "另存为   Ctrl+Shift+S");
    assert_eq!(theme::shortcut("⌘ O   /   ⌘ N"), "Ctrl+O   /   Ctrl+N");
}

#[test]
fn native_window_close_cancels_with_dirty_edits() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Word));
    t.text("尚未保存");
    assert!(!t.app.can_close());
    let mut raw = FrameInput {
        screen_rect: Some(Rect::from_min_size(Location::ZERO, t.size)),
        ..Default::default()
    };
    raw.close_requested = true;
    let output = t.ctx.run(raw, |ctx| t.app.draw(ctx));
    assert!(
        output
            .commands
            .iter()
            .any(|cmd| matches!(cmd, HostCommand::CancelClose))
    );
    assert!(matches!(t.app.prompt, Some(Prompt::Close(0, true))));
    t.key(Key::Escape, Modifiers::NONE);
    assert_eq!(t.word().lines[0].text, "尚未保存");
    assert!(!t.app.closing);
}

impl Harness {
    fn click_label(&mut self, name: &str) {
        let pt = self
            .painted(name, Rect::EVERYTHING)
            .unwrap_or_else(|| panic!("缺少按钮 {name}"));
        self.click(pt.x, pt.y);
    }
    fn md(&self) -> &qingban::markdown::Markdown {
        let Body::Markdown(d) = &self.tab().body else {
            panic!()
        };
        d
    }
}

#[test]
fn csv_formula_warning_requires_a_decision_before_writing() -> Result<()> {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let Body::Sheet(book) = &mut h.app.tabs[0].body else {
        unreachable!()
    };
    book.sheets[0].set((0, 0), "=1/0".into());
    book.sheets[0].set((1, 0), "5".into());
    let book = book.clone();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("已存在.csv");
    std::fs::write(&path, b"unchanged")?;
    let (_, selected) = book.stage_csv_report(0, &path, Some(&[1]))?;
    assert!(!selected.needs_review());
    h.app.tabs[0].view.grid.select((1, 0));
    for confirm in [false, true] {
        h.app
            .io
            .export_csv(0, path.clone(), book.clone(), 0, None)?;
        let start = Instant::now();
        while h.painted("仍然导出 CSV", Rect::EVERYTHING).is_none() {
            h.idle();
            assert!(start.elapsed() < Duration::from_secs(8));
        }
        h.idle();
        assert_eq!(std::fs::read(&path)?, b"unchanged");
        h.click_label(if confirm {
            "仍然导出 CSV"
        } else {
            "返回核对"
        });
        h.idle();
        assert!(!h.app.io.saving());
        if confirm {
            assert!(std::fs::read_to_string(&path)?.contains("#DIV/0!"));
        } else {
            assert_eq!(std::fs::read(&path)?, b"unchanged");
            assert_eq!(h.tab().view.grid.at, (0, 0));
        }
    }
    Ok(())
}

#[test]
fn markdown_view_live_and_save() {
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("行前说明.md");
    let sample = Kind::Markdown.example().1;
    let eol = if sample.windows(2).any(|s| s == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    std::fs::write(&file, sample).unwrap();
    h.run(Command::Path(file.clone()));
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Live);
    h.click_label("查看");
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Preview);
    assert!(h.painted("白灯塔", Rect::EVERYTHING).is_some());
    h.text("不能改动");
    assert!(!h.tab().dirty());
    h.click_label("即时编辑");
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Live);
    assert!(!h.tab().dirty());
    h.key(Key::A, Modifiers::COMMAND);
    h.text("# 新标题\n\n首段");
    assert_eq!(h.md().text, "# 新标题\n\n首段");
    assert!(h.painted("新标题", Rect::EVERYTHING).is_some());
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.tab().dirty());
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    h.click_label("查看");
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Preview);
    assert!(h.tab().dirty());
    h.key(Key::S, Modifiers::COMMAND);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("# 新标题{eol}{eol}首段")
    );
    h.key(Key::W, Modifiers::COMMAND);
    h.run(Command::New(Kind::Markdown));
    h.text("轻办笔记");
    assert_eq!(h.md().text, "轻办笔记");
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::B, Modifiers::COMMAND);
    assert_eq!(h.md().text, "**轻办笔记**");
    h.key(Key::V, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Preview);
}

#[test]
fn csv_filter_click_and_edit_stays_on_physical_row() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.click_label("差额");
    h.click_label("数据");
    h.click_label("当前列降序");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(h.tab().view.grid.rows().unwrap()[1], 4);
    h.click_label("000004");
    h.click_label("000004");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("000099");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((4, 0)), "000099");
    assert_eq!(h.sheet().input((1, 0)), "000001");
    h.click_label("恢复原表");
    assert!(!h.tab().view.grid.projected());
    assert_eq!(h.sheet().input((4, 0)), "000099");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((4, 0)), "000004");
}

#[test]
fn word_selection_format_and_undo() {
    let mut t = Harness::new();
    t.run(Command::New(Kind::Word));
    t.text("开头和结尾");
    t.key(Key::ArrowLeft, Modifiers::SHIFT);
    t.key(Key::ArrowLeft, Modifiers::SHIFT);
    t.key(Key::B, Modifiers::COMMAND);
    let line = &t.word().lines[0];
    assert!(!line.style_at(2).bold);
    assert!(line.style_at(3).bold && line.style_at(4).bold);
    t.key(Key::I, Modifiers::COMMAND);
    assert!(t.word().lines[0].style_at(3).italic);
    assert!(!t.word().lines[0].style_at(0).italic);
    t.key(Key::Z, Modifiers::COMMAND);
    assert!(t.word().lines[0].style_at(3).bold);
    assert!(!t.word().lines[0].style_at(3).italic);
}
#[test]
fn filter_replacement_does_not_change_hidden_rows() {
    let mut t = Harness::new();
    t.run(Command::Example(Kind::Csv));
    t.click_label("状态");
    t.click_label("筛选");
    t.click_label("输入条件");
    t.text("待核对");
    t.click_label("应用");
    t.wait_for(|tab| tab.view.grid.projected());
    assert_eq!(&**t.tab().view.grid.rows().unwrap(), &[0, 2, 4, 6]);
    t.key(Key::F, Modifiers::COMMAND);
    t.text("核对");
    t.click_label("替换");
    assert!(t.ctx.memory(|m| m.has_focus(Id::new("replace-input"))));
    t.text("确认");
    t.click_label("替换可见行");
    t.wait_for(|tab| tab.dirty());
    assert_eq!(t.sheet().input((4, 6)), "待确认");
    assert_eq!(t.sheet().input((5, 6)), "已核对");
    t.key(Key::Escape, Modifiers::NONE);
    t.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(t.sheet().input((4, 6)), "待核对");
}

#[test]
fn markdown_jump_anchor_and_search_across_long_preview() {
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("长文.md");
    let mut text = String::from("# 整理\n\n[跳至末尾](#末尾)\n\n");
    for i in 0..1400 {
        text.push_str(&format!("第 {i} 条记录 · **金额**与摘要\n\n"));
    }
    text.push_str("## 末尾\n\n核对记录结束\n");
    std::fs::write(&file, &text).unwrap();
    h.run(Command::Path(file));
    h.click_label("查看");
    assert!(h.painted("核对记录结束", Rect::EVERYTHING).is_none());
    h.click_label("跳至末尾");
    assert!(h.painted("核对记录结束", Rect::EVERYTHING).is_some());
    h.key(Key::Home, Modifiers::NONE);
    assert!(h.painted("跳至末尾", Rect::EVERYTHING).is_some());
    h.key(Key::F, Modifiers::COMMAND);
    h.text("820 条记录");
    assert!(
        h.painted("第 820 条记录 · 金额与摘要", Rect::EVERYTHING)
            .is_some()
    );
    h.key(Key::Escape, Modifiers::NONE);
    h.click_label("即时编辑");
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Live);
    assert!(
        h.painted("第 820 条记录 · 金额与摘要", Rect::EVERYTHING)
            .is_some()
    );
    assert!(!h.tab().dirty());
    assert_eq!(h.md().text, text);
}
#[test]
fn csv_insert_delete_undo_in_menu() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.click_label("000002");
    h.click_label("数据");
    h.click_label("插入或删除行列");
    h.click_label("在上方插入行");
    h.wait_for(|tab| !tab.view.grid.preparing());
    assert_eq!(h.sheet().input((2, 0)), "");
    assert_eq!(h.sheet().input((3, 0)), "000002");
    h.click_label("数据");
    h.click_label("插入或删除行列");
    h.click_label("删除当前行");
    h.wait_for(|tab| !tab.view.grid.preparing());
    assert_eq!(h.sheet().input((2, 0)), "000002");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((2, 0)), "");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((2, 0)), "000002");
    assert!(!h.tab().dirty());
}

#[test]
fn column_reconciliation_in_small_window() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.run(Command::Example(Kind::Csv));
    h.click_label("应收");
    h.click_label("数据");
    h.click_label("两列对账…");
    h.click_label("应用");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(&**h.tab().view.grid.rows().unwrap(), &[0, 2, 4, 6]);
    assert!(!h.tab().dirty());
    h.click_label("恢复原表");
    assert!(!h.tab().view.grid.projected());
}

#[test]
fn csv_multiline_expand_type_and_undo() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.click_label("000001");
    h.click(h.size.x - 22., 110.);
    h.key(Key::A, Modifiers::COMMAND);
    h.text("首行");
    h.key(Key::Enter, Modifiers::NONE);
    h.text("次行");
    h.key(Key::Enter, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((1, 0)), "首行\n次行");
    assert_eq!(h.sheet().input((2, 0)), "000002");
    h.key(Key::F2, Modifiers::NONE);
    h.text("新增");
    assert_eq!(h.sheet().input((1, 0)), "首行\n次行新增");
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "首行\n次行");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((1, 0)), "000001");
}

#[test]
fn markdown_live_search_includes_hidden_urls() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Markdown));
    h.text("# 目录\n\n[文档](https://example.org/readme)\n");
    let pos = h.painted("文档", Rect::EVERYTHING).unwrap();
    h.frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        h.frame(vec![Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::COMMAND,
        }]);
    }
    assert_eq!(h.opened_url.as_deref(), Some("https://example.org/readme"));
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.key(Key::F, Modifiers::COMMAND);
    h.text("example.org");
    assert!(h.painted("1 / 1", Rect::EVERYTHING).is_some());
    assert!(
        h.painted("[文档](https://example.org/readme)", Rect::EVERYTHING)
            .is_some()
    );
    h.click_label("替换");
    h.click_label("替换为");
    h.text("example.net");
    h.click_label("全部替换");
    assert!(h.md().text.contains("example.net/readme"));
    h.key(Key::Escape, Modifiers::NONE);
    h.click_label("查看");
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Preview);
    assert!(h.painted("文档", Rect::EVERYTHING).is_some());
    assert!(
        h.painted("[文档](https://example.net/readme)", Rect::EVERYTHING)
            .is_none()
    );
}

#[test]
fn filter_without_matches_never_leaves_old_rows_editable() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.click_label("状态");
    h.click_label("筛选");
    h.click_label("第 1 行");
    h.click_label("无表头");
    h.click_label("输入条件");
    h.text("查不到的内容");
    h.click_label("应用");
    h.wait_for(|t| t.view.grid.projected());
    assert!(h.tab().view.grid.rows().unwrap().is_empty());
    h.text("新值");
    assert!(!h.tab().dirty());
    h.click_label("恢复原表");
    assert!(!h.tab().view.grid.projected());
    assert_eq!(h.sheet().input((0, 0)), "订单号");
}

#[test]
fn context_grid_selection_copy_cut_paste() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.click_label("000001");
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    h.right("000001");
    assert_eq!(h.tab().view.grid.region(), ((1, 0), (2, 0)));
    h.click_label("复制");
    assert_eq!(h.copied.as_deref(), Some("000001\n000002"));
    assert!(!h.tab().dirty());
    h.right("000003");
    assert_eq!(h.tab().view.grid.region(), ((3, 0), (3, 0)));
    h.click_label("剪切");
    assert_eq!(h.copied.as_deref(), Some("000003"));
    assert_eq!(h.sheet().input((3, 0)), "000003");
    assert!(!h.tab().dirty());
    h.key(Key::Escape, Modifiers::NONE);
    assert_eq!(h.sheet().input((3, 0)), "000003");
    h.right("000004");
    h.click_label("粘贴");
    assert!(h.paste_requested);
    h.frame(vec![Event::Paste("001234".into())]);
    assert_eq!(h.sheet().input((4, 0)), "001234");
    let pos = h
        .painted(
            "001234",
            Rect::from_min_max(pos2(45., 157.), h.size.to_pos2()),
        )
        .unwrap();
    h.press(pos, PointerButton::Secondary);
    h.click_label("编辑单元格");
    h.idle();
    h.key(Key::A, Modifiers::COMMAND);
    h.text("005678");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((4, 0)), "005678");
}

#[test]
fn context_quick_filter_sort_and_clear_in_original_row() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.right("待核对");
    h.click_label("按此值筛选");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(&**h.tab().view.grid.rows().unwrap(), &[0, 2, 4, 6]);
    assert!(h.painted("筛选与排序", Rect::EVERYTHING).is_none());
    h.right("F");
    assert_eq!(h.tab().view.grid.region(), ((0, 5), (3, 5)));
    h.click_label("降序");
    h.wait_for(|t| t.view.grid.rows().is_some_and(|rows| rows[1] == 4));
    assert_eq!(&**h.tab().view.grid.rows().unwrap(), &[0, 4, 6, 2]);
    h.right("000006");
    h.click_label("清空内容");
    assert_eq!(h.sheet().input((6, 0)), "");
    assert_eq!(h.sheet().input((2, 0)), "000002");
    h.right("000004");
    h.click_label("恢复原表");
    assert!(!h.tab().view.grid.projected());
    assert_eq!(h.sheet().input((6, 0)), "");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((6, 0)), "000006");
}

#[test]
fn context_row_header_and_column_commands() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    let pt = h
        .painted("4", Rect::from_min_max(pos2(0., 155.), pos2(48., 600.)))
        .unwrap();
    h.press(pt, PointerButton::Secondary);
    assert_eq!(h.tab().view.grid.region(), ((3, 0), (3, 7)));
    h.click_label("设为表头行…");
    assert!(h.painted("第 4 行", Rect::EVERYTHING).is_some());
    h.click_label("重置");
    h.right("B");
    h.click_label("在左侧插入列");
    h.wait_for(|t| !t.view.grid.preparing());
    assert_eq!(h.sheet().input((0, 2)), "日期");
    assert_eq!(h.sheet().input((0, 1)), "");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((0, 1)), "日期");
    h.right("D");
    h.click_label("两列对账…");
    assert!(h.painted("不同于列", Rect::EVERYTHING).is_some());
    h.click_label("应用");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(&**h.tab().view.grid.rows().unwrap(), &[0, 2, 4, 6]);
}

#[test]
fn filter_detects_header_after_report_title_and_keeps_formula_bar_clear() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "账单\n记录说明\n\n一、核对\n项目\t应收\t实收\nA\t32\t31\nB\t98\t98".into(),
    )]);
    h.idle();
    let original = h
        .painted(
            "项目",
            Rect::from_min_max(pos2(48., 155.), h.size.to_pos2()),
        )
        .unwrap();
    h.click_label("筛选");
    assert!(h.painted("第 5 行", Rect::EVERYTHING).is_some());
    assert_eq!(
        h.painted(
            "项目",
            Rect::from_min_max(pos2(48., 155.), h.size.to_pos2())
        )
        .unwrap()
        .y,
        original.y
    );
    h.click_label("应用");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(&**h.tab().view.grid.rows().unwrap(), &[4, 5, 6]);
    assert!(h.painted("筛选与排序", Rect::EVERYTHING).is_none());
    h.click_label("恢复原表");
    assert_eq!(h.sheet().input((0, 0)), "账单");
    assert_eq!(
        h.painted(
            "项目",
            Rect::from_min_max(pos2(48., 155.), h.size.to_pos2())
        )
        .unwrap()
        .y,
        original.y
    );
}

#[test]
fn context_text_clipboard_and_undo() {
    for kind in [Kind::Word, Kind::Markdown] {
        let mut h = Harness::new();
        h.run(Command::New(kind));
        h.text("中文选区");
        h.key(Key::A, Modifiers::COMMAND);
        h.right("中文选区");
        h.click_label("复制");
        assert_eq!(h.copied.as_deref(), Some("中文选区"));
        h.right("中文选区");
        h.click_label("全选");
        h.right("中文选区");
        h.click_label("粘贴");
        assert!(h.paste_requested);
        h.frame(vec![Event::Paste("替换文本".into())]);
        h.idle();
        let content = |h: &Harness| {
            if kind == Kind::Word {
                h.word().lines[0].text.clone()
            } else {
                h.md().text.clone()
            }
        };
        assert_eq!(content(&h), "替换文本");
        h.key(Key::A, Modifiers::COMMAND);
        h.right("替换文本");
        h.click_label("剪切");
        assert!(h.cut_requested);
        h.frame(vec![Event::Cut]);
        h.idle();
        assert_eq!(content(&h), "");
        assert_eq!(h.copied.as_deref(), Some("替换文本"));
        h.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(content(&h), "替换文本");
    }
}

#[test]
fn context_markdown_edit_here_starts_at_the_selected_table_cell() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Markdown));
    h.click_label("查看");
    h.right("白灯塔");
    h.click_label("复制单元格");
    assert_eq!(h.copied.as_deref(), Some("白灯塔"));
    assert!(!h.tab().dirty());
    h.right("白灯塔");
    h.click_label("编辑此处");
    h.idle();
    assert_eq!(h.tab().view.md.mode, markdown::Mode::Live);
    assert!(!h.tab().dirty());
    let original = h.md().text.clone();
    h.text("标记");
    assert_eq!(
        h.md().text,
        original.replacen("| 白灯塔 |", "| 标记白灯塔 |", 1)
    );
    assert!(h.painted("标记白灯塔", Rect::EVERYTHING).is_some());
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.md().text, original);
}

#[test]
fn context_docx_selection_format_and_table() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.text("右键加粗");
    h.key(Key::A, Modifiers::COMMAND);
    h.right("右键加粗");
    h.click_label("加粗");
    assert!(h.word().lines[0].style_at(1).bold);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.word().lines[0].style_at(1).bold);
    h.click_label("表格");
    h.click_label("在本段后插入表格");
    h.text("表格右键");
    let n = h.word().lines.len();
    assert!(n >= 10);
    h.right("表格右键");
    h.click_label("在下方插入行");
    assert_eq!(h.word().lines.len(), n + 3);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines.len(), n);
}

#[test]
fn context_slides_objects_and_thumbnails() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    h.press(pos2(423., 360.), PointerButton::Secondary);
    h.click_label("编辑文字");
    h.text("右键修改标题");
    assert_eq!(h.deck().slides[0].shapes[0].text, "右键修改标题");
    h.key(Key::Escape, Modifiers::NONE);
    h.press(pos2(92., 143.), PointerButton::Secondary);
    h.click_label("复制幻灯片");
    assert_eq!(h.deck().slides.len(), 2);
    assert_eq!(h.tab().view.index, 1);
    assert_eq!(h.deck().slides[1].shapes[0].text, "右键修改标题");
    h.press(pos2(423., 360.), PointerButton::Secondary);
    h.click_label("删除对象");
    assert_eq!(
        h.deck().slides[1].shapes.len() + 1,
        h.deck().slides[0].shapes.len()
    );
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(
        h.deck().slides[1].shapes.len(),
        h.deck().slides[0].shapes.len()
    );
}

#[test]
fn context_pdf_pages_rotate_insert_delete() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Pdf));
    let info = |t: &Harness| {
        let Body::Pdf(d) = &t.tab().body else {
            panic!()
        };
        (d.pages.len(), d.pages[t.tab().view.index].size())
    };
    let (n, [w, h0]) = info(&h);
    h.press(pos2(632., 281.), PointerButton::Secondary);
    h.click_label("顺时针旋转 90°");
    assert_eq!(info(&h), (n, [h0, w]));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(info(&h), (n, [w, h0]));
    h.press(pos2(75., 175.), PointerButton::Secondary);
    h.click_label("在后面插入空白页");
    assert_eq!(info(&h).0, n + 1);
    assert_eq!(h.tab().view.index, 1);
    h.press(pos2(632., 281.), PointerButton::Secondary);
    h.click_label("删除本页");
    assert_eq!(info(&h).0, n);
}

#[test]
fn context_tabs_keep_pending_edits_safe() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Sheet));
    let tab = Rect::from_min_max(pos2(50., 700.), pos2(1100., 740.));
    let sheet_name = h.sheet().name.clone();
    let pos = h.painted(&sheet_name, tab).unwrap();
    h.press(pos, PointerButton::Secondary);
    h.click_label("复制工作表名称");
    assert_eq!(h.copied.as_deref(), Some(sheet_name.as_str()));
    h.press(pos, PointerButton::Secondary);
    h.click_label("新建工作表");
    assert_eq!(h.tab().view.index, 2);
    assert!(h.tab().dirty());
    h.run(Command::Close(0));
    assert!(matches!(h.app.prompt, Some(Prompt::Close(0, false))));
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.tab().dirty());
}

#[test]
fn context_at_bottom_right_remains_visible_and_esc_only_dismisses_menu() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.run(Command::New(Kind::Sheet));
    h.press(pos2(799., 463.), PointerButton::Secondary);
    let view = Rect::from_min_size(Location::ZERO, h.size);
    for name in ["编辑单元格", "复制", "按此值筛选", "插入或删除行列"] {
        assert!(h.painted(name, view).is_some(), "menu clipped: {name}");
    }
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.painted("清空内容", view).is_none());
    h.click_label("筛选");
    assert!(h.painted("筛选与排序", view).is_some());
    h.press(pos2(300., 268.), PointerButton::Secondary);
    assert!(h.painted("清空内容", view).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.painted("清空内容", view).is_none());
    assert!(h.painted("筛选与排序", view).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.painted("筛选与排序", view).is_none());
    assert!(!h.tab().dirty());
}

#[test]
fn context_filter_input_and_inline_cell_preserve_text_focus() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.click_label("状态");
    h.click_label("筛选");
    h.right("输入条件");
    h.click_label("粘贴");
    assert!(h.paste_requested);
    h.frame(vec![Event::Paste("待核对".into())]);
    h.idle();
    assert!(!h.tab().dirty());
    h.click_label("应用");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(h.tab().view.grid.rows().unwrap().as_slice(), [0, 2, 4, 6]);
    h.right("000006");
    h.click_label("编辑单元格");
    h.key(Key::A, Modifiers::COMMAND);
    let pos = h
        .painted(
            "000006",
            Rect::from_min_max(pos2(48., 155.), h.size.to_pos2()),
        )
        .unwrap();
    h.press(pos, PointerButton::Secondary);
    h.click_label("复制");
    assert_eq!(h.copied.as_deref(), Some("000006"));
    h.press(pos, PointerButton::Secondary);
    h.paste_requested = false;
    h.click_label("粘贴");
    assert!(h.paste_requested);
    h.frame(vec![Event::Paste("000099".into())]);
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.sheet().input((6, 0)), "000099");
    assert_eq!(h.sheet().input((3, 0)), "000003");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((6, 0)), "000006");
}

#[test]
fn context_home_recent_and_inactive_document_tab() {
    let mut h = Harness::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("右键菜单示例.md");
    std::fs::write(&path, "# 标题").unwrap();
    h.run(Command::Path(path.clone()));
    h.run(Command::Home);
    h.app.action(&h.ctx, "section", "0");
    h.app.action(&h.ctx, "copy_file", "0");
    h.idle();
    assert!(same_file(Path::new(h.copied.as_deref().unwrap()), &path));
    h.app.action(&h.ctx, "forget", "0");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# 标题");
    assert!(h.app.home.files.recent.is_empty());
    h.run(Command::New(Kind::Word));
    h.text("当前编辑的标签");
    h.app.action(&h.ctx, "switch", "1");
    h.idle();
    assert_eq!(h.md().text, "# 标题");
    assert!(h.app.tabs[1].dirty());
}

#[test]
fn context_quick_filter_uses_exact_formula_value_and_padded_identifier() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste(
        "金额\t编号\n=1/3\t0001\n=0.3333333333\t1\n=1/3\t0002".into(),
    )]);
    h.idle();
    h.right("0.3333333333");
    h.click_label("按此值筛选");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(h.tab().view.grid.rows().unwrap().as_slice(), [0, 1, 3]);
    h.click_label("恢复原表");
    h.right("0001");
    h.click_label("按此值筛选");
    h.wait_for(|t| t.view.grid.projected());
    assert_eq!(h.tab().view.grid.rows().unwrap().as_slice(), [0, 1]);
}

#[test]
fn context_word_blank_paper_paste_and_copy_all() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.press(pos2(520., 411.), PointerButton::Secondary);
    h.click_label("粘贴");
    assert!(h.paste_requested);
    h.frame(vec![Event::Paste("第一段\n第二段".into())]);
    h.idle();
    assert_eq!(h.word().lines.len(), 2);
    assert_eq!(h.word().lines[1].text, "第二段");
    h.press(pos2(520., 411.), PointerButton::Secondary);
    h.click_label("复制全文");
    assert_eq!(h.copied.as_deref(), Some("第一段\n第二段"));
}

impl Harness {
    fn print_button(&mut self, name: &str) {
        let pos = self
            .painted(name, Rect::EVERYTHING)
            .unwrap_or_else(|| panic!("未找到 {name}"));
        self.click(pos.x, pos.y);
    }
    fn wait_preview(&mut self) {
        let start = Instant::now();
        loop {
            self.idle();
            let preview = self
                .app
                .preview
                .as_ref()
                .expect("print preview should stay open");
            if preview.capturable() {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "print preview timed out"
            );
            std::thread::sleep(Duration::from_millis(12))
        }
        assert!(self.painted("暂时无法预览", Rect::EVERYTHING).is_none());
    }
}

#[test]
fn print_preview_modal_shortcuts_preserve_unsaved_word_and_undo() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.text("第一段");
    h.key(Key::Enter, Modifiers::NONE);
    h.text("第二段");
    let undo = h.tab().at;
    h.key(Key::P, Modifiers::COMMAND);
    h.wait_preview();
    assert!(h.painted("打印预览", Rect::EVERYTHING).is_some());
    assert!(h.painted("210 × 297 mm", Rect::EVERYTHING).is_some());
    h.print_button("横向");
    h.wait_preview();
    assert!(h.painted("297 × 210 mm", Rect::EVERYTHING).is_some());
    h.print_button("重置");
    h.wait_preview();
    assert!(h.painted("210 × 297 mm", Rect::EVERYTHING).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.app.preview.is_none());
    assert_eq!(h.tab().at, undo);
    assert!(h.tab().dirty());
    assert_eq!(h.word().lines[1].text, "第二段");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_ne!(h.word().lines[1].text, "第二段");
}

#[test]
fn print_preview_sheet_commands_and_invalid_page_range() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let Body::Sheet(book) = &mut h.app.tabs[0].body else {
        unreachable!()
    };
    book.sheets[0].set((119, 5), "最后一行".into());
    h.key(Key::E, Modifiers::COMMAND);
    h.wait_preview();
    h.print_button("当前页");
    h.key(Key::PageDown, Modifiers::NONE);
    h.wait_preview();
    assert!(
        h.painted("仅输出当前页 · 第 2 页", Rect::EVERYTHING)
            .is_some()
    );
    h.print_button("指定");
    h.click(135., 190.);
    h.text("999");
    assert!(
        h.rendered().shapes.iter().any(
            |s| matches!(&s.shape,Primitive::Text(t) if t.paragraph.text().contains("页码应在"))
        )
    );
    h.key(Key::A, Modifiers::COMMAND);
    h.text("1, 3-4");
    assert!(h.rendered().shapes.iter().any(
        |s| matches!(&s.shape,Primitive::Text(t) if t.paragraph.text().contains("已选 3 页"))
    ));
    h.print_button("全部");
    h.print_button("重复表头");
    h.wait_preview();
    h.print_button("更多表格设置");
    assert!(h.painted("分页行", Rect::EVERYTHING).is_some());
    h.key(Key::W, Modifiers::COMMAND);
    assert!(h.app.preview.is_none());
    assert_eq!(h.app.tabs.len(), 1);
    assert_eq!(h.sheet().input((119, 5)), "最后一行");
}

#[test]
fn markdown_border_switches_keep_all_pages_and_source() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    let input = format!(
        "# Summary\n\nUse `run`.\n\n~~~rust\n{}~~~\n\nEnd\n",
        "    run();\n".repeat(56)
    );
    let body = Body::read(Kind::Markdown, input.as_bytes().to_vec()).unwrap();
    h.app.add("notes.md".into(), None, body);
    h.key(Key::E, Modifiers::COMMAND);
    h.wait_preview();
    assert!(h.painted("已选 2 页 · 共 2 页", Rect::EVERYTHING).is_some());
    for button in ["代码块边框", "Mermaid 边框", "重置"] {
        h.print_button(button);
        h.wait_preview();
        assert!(h.painted("已选 2 页 · 共 2 页", Rect::EVERYTHING).is_some());
    }
    h.print_button("返回");
    assert_eq!(h.tab().body.bytes().unwrap(), input.as_bytes());
}

#[test]
fn print_preview_minimum_size_for_each_format() {
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    for kind in Kind::ALL {
        h.run(Command::Example(kind));
        h.key(Key::P, Modifiers::COMMAND);
        h.wait_preview();
        for name in ["返回", "打印设置", "导出 PDF", "打印…"] {
            assert!(
                h.painted(name, Rect::from_min_size(Location::ZERO, h.size))
                    .is_some(),
                "{kind:?} {name}"
            );
        }
        h.print_button("返回");
        assert!(h.app.preview.is_none());
        assert_eq!(h.tab().body.kind(), kind);
    }
}

#[test]
fn colored_selections_drag_toggle_and_edit_only_the_marked_cells() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    let at = |h: &mut Harness, name: &str| {
        h.painted(name, Rect::from_min_max(pos2(48., 156.), h.size.to_pos2()))
            .unwrap()
    };
    let add = |h: &mut Harness, pos: Location, end: Option<Location>| {
        let event = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::COMMAND,
        };
        h.frame(vec![Event::PointerMoved(pos)]);
        h.frame(vec![event(pos, true)]);
        if let Some(to) = end {
            h.frame(vec![
                Event::PointerMoved(pos + vec2(0., 10.)),
                Event::Key {
                    key: Key::F16,
                    pressed: true,
                    modifiers: Modifiers::COMMAND,
                },
            ]);
            h.frame(vec![Event::PointerMoved(to)]);
        }
        h.frame(vec![event(end.unwrap_or(pos), false)]);
        h.idle();
    };
    h.click_label("000001");
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    let b = at(&mut h, "双人票");
    let c = at(&mut h, "个人票");
    add(&mut h, b, Some(c));
    let areas = h.tab().view.grid.areas();
    assert_eq!(
        areas.iter().map(|a| a.address(None)).collect::<Vec<_>>(),
        ["A2:A3", "H2:H4"]
    );
    assert_eq!(areas[0].swatch().name, "蓝色");
    assert_eq!(areas[1].swatch().english, "orange");
    let (_, root) = h.shell();
    let legend = root.find("status.details").unwrap().label();
    assert!(legend.contains("1 蓝色  A2:A3") && legend.contains("2 橙色  H2:H4"));
    assert!(
        h.painted("1 蓝色  A2:A3", Rect::EVERYTHING).is_none(),
        "编辑面不应重复绘制 GPUI 状态栏"
    );
    h.frame(vec![Event::Copy]);
    assert_eq!(
        h.copied.as_deref(),
        Some("000001\n000002\n\n双人票\n早鸟票,核对优惠\n个人票")
    );
    let d = at(&mut h, "000004");
    add(&mut h, d, None);
    let third = h.tab().view.grid.active_area();
    assert_eq!(third.number(), 3);
    add(&mut h, b, None);
    assert_eq!(h.tab().view.grid.areas(), vec![areas[0], third]);
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.sheet().input((1, 0)), "");
    assert_eq!(h.sheet().input((2, 0)), "");
    assert_eq!(h.sheet().input((3, 0)), "000003");
    assert_eq!(h.sheet().input((4, 0)), "");
    assert_eq!(h.sheet().input((1, 7)), "双人票");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.sheet().input((4, 0)), "000004");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.tab().view.grid.multiple());
}

#[cfg(feature = "mcp")]
mod agent_checks;

#[test]
fn colored_selections_accept_addresses_and_keep_the_remaining_colors_stable() {
    let mut h = Harness::new();
    h.run(Command::Example(Kind::Csv));
    h.key(Key::G, Modifiers::COMMAND);
    h.text("A2:A1，C2:C4");
    h.key(Key::Enter, Modifiers::NONE);
    let initial = h.tab().view.grid.areas();
    assert_eq!(initial[0].address(None), "A1:A2");
    assert_eq!(initial[1].address(None), "C2:C4");
    let col = h.painted("A", Rect::EVERYTHING).unwrap();
    for expected in [3, 2] {
        h.frame(vec![Event::PointerMoved(col)]);
        for pressed in [true, false] {
            h.frame(vec![Event::PointerButton {
                pos: col,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::COMMAND,
            }]);
        }
        h.idle();
        let now = h.tab().view.grid.areas();
        assert_eq!(now.len(), expected);
        assert_eq!(&now[..2], &initial);
        if expected == 3 {
            assert_eq!(now[2].address(None), "A1:A8");
        }
    }
    let i = h.app.current.unwrap();
    let grid = &mut h.app.tabs[i].view.grid;
    assert!(grid.select_addresses("A1:B2，B2:A1").is_err());
    assert_eq!(grid.areas(), initial);
    grid.select_addresses("A1,A2,A3,A4,B1,B2,B3,B4,C1,C2,C3,C4")
        .unwrap();
    let all = grid.areas();
    assert_eq!(all.len(), 12);
    for (i, a) in all.iter().enumerate() {
        assert!(
            all[..i]
                .iter()
                .all(|b| b.color() != a.color() && b.swatch().name != a.swatch().name)
        );
    }
    assert!(
        grid.select_addresses("A1,A2,A3,A4,B1,B2,B3,B4,C1,C2,C3,C4,D1")
            .is_err()
    );
    assert_eq!(grid.areas(), all);
}

#[test]
fn fast_drag_delivered_in_one_native_frame_selects_all_cells() {
    use crate::app::input::batches;
    let mut h = Harness::new();
    h.activate("file.1");
    let a = pos2(250., 169.);
    let b = pos2(510., 230.);
    let press = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let events = vec![
        Event::PointerMoved(a),
        press(a, true),
        Event::PointerMoved(b),
        press(b, false),
    ];
    for events in batches(events) {
        h.frame(events);
    }
    h.idle();
    assert_eq!(h.tab().view.grid.active_area().address(None), "B1:D3");
}
