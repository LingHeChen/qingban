use super::*;

fn render(
    ctx: &CanvasContext,
    d: &mut Markdown,
    v: &mut View,
    events: Vec<Event>,
) -> DocumentFrame {
    let input = FrameInput {
        screen_rect: Some(Rect::from_min_size(Location::ZERO, vec2(1100., 760.))),
        events,
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        let mut cmd = Command::None;
        show(&mut Pane::root(ctx), d, v, None, &mut cmd);
        assert!(matches!(cmd, Command::None));
    })
}

fn label_position(frame: &DocumentFrame, needle: &str) -> Option<Location> {
    frame.shapes.iter().find_map(|s| {
        let Primitive::Text(t) = &s.shape else {
            return None;
        };
        let c = t.visual_bounding_rect().center();
        (t.paragraph.text().contains(needle) && s.clip_rect.contains(c)).then_some(c)
    })
}

#[test]
fn mermaid_toggle_and_copy_leave_original_bytes_intact() {
    let ctx = CanvasContext::default();
    let source = "```Mermaid\r\nflowchart LR\r\n A([开始]) --> B{核对结果}\r\n B -->|通过| C[完成]\r\n B -->|否| D[复核]\r\n```\r\n";
    let mut doc = Markdown::read(source.as_bytes().to_owned()).unwrap();
    let mut v = View::new(Kind::Markdown);
    v.md.mode = Mode::Preview;
    let mut frame = render(&ctx, &mut doc, &mut v, vec![]);
    let start = label_position(&frame, "开始").unwrap();
    let end = label_position(&frame, "完成").unwrap();
    assert!(start.x < end.x);
    assert!(label_position(&frame, "flowchart").is_none());
    assert!(
        frame
            .shapes
            .iter()
            .any(|s| matches!(s.shape, Primitive::Path { .. }))
    );
    for (action, expect_code) in [("代码", true), ("图表", false), ("复制", false)] {
        let pos = label_position(&frame, action).unwrap();
        render(&ctx, &mut doc, &mut v, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let output = render(
                &ctx,
                &mut doc,
                &mut v,
                vec![Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                }],
            );
            if action == "复制" && !pressed {
                assert!(output.commands.iter().any(|cmd| {
                    matches!(cmd, HostCommand::CopyText(text) if *text == v.md.blocks[0].content.text)
                }));
            }
        }
        frame = render(&ctx, &mut doc, &mut v, vec![]);
        assert_eq!(label_position(&frame, "flowchart").is_some(), expect_code);
    }
    assert!(!v.changed);
    assert_eq!(doc.bytes().unwrap(), source.as_bytes());
}

#[test]
fn mermaid_live_preview_recovers_after_correcting_invalid_source() {
    let ctx = CanvasContext::default();
    let mut v = View::new(Kind::Markdown);
    v.md.mode = Mode::Live;
    let mut doc = Markdown::read(b"```mermaid\nunknownChart\n```".to_vec()).unwrap();
    let frame = render(&ctx, &mut doc, &mut v, vec![]);
    assert!(label_position(&frame, "已显示代码").is_some());
    assert!(label_position(&frame, "unknownChart").is_some());
    doc.text = "```mermaid\nflowchart TD\n A[已更新] --> B[已保存]\n```".to_owned();
    v.md.invalidate();
    let frame = render(&ctx, &mut doc, &mut v, vec![]);
    let pos = label_position(&frame, "代码").unwrap();
    assert!(pos.x > 550.);
    assert!(label_position(&frame, "已显示代码").is_none());
}

#[test]
fn mermaid_enabled_diagrams_cache_scenes_per_theme() {
    let ctx = CanvasContext::default();
    let ui = Pane::root(&ctx);
    let mut cache = diagram::Cache::default();
    for source in [
        "%%{init: {'theme': 'base'}}%%\ngraph TD\n A[取数] --> B[汇总]",
        "sequenceDiagram\n participant A as 轻办\n A->>B: 请求\n B-->>A: 收到",
        "pie title 支付渠道占比\n \"移动支付\" : 63\n \"银行卡\" : 37",
        "stateDiagram-v2\n [*] --> Running\n Running --> [*]",
        "classDiagram\n User --> Order",
        "erDiagram\n USER ||--o{ ORDER : submits",
        "mindmap\n  root((核对))\n    银行\n    订单",
        "gantt\ndateFormat YYYY-MM-DD\n导入 : a, 2026-12-10, 1d",
        "gitGraph\n commit\n branch audit\n commit",
        "timeline\n 2026 : 第一期\n 2027 : 第二期",
        "xychart-beta\n x-axis [Q1,Q2]\n bar [30,42]",
        "journey\n section 导入\n 打开表格: 4: 用户",
        "block-beta\n columns 2\n a[订单] b[收据]",
    ] {
        let scene = cache
            .scene(&ui, source)
            .unwrap_or_else(|e| panic!("{source}: {e}"));
        assert!(!scene.elements.is_empty());
        if source.starts_with("pie") {
            for expected in ["63%", "37%"] {
                assert!(scene.elements.iter().any(|e| matches!(&e.primitive,
                    md::diagram::mc::Primitive::Text(t) if t.lines.iter().any(|l| l.text == expected)
                )));
            }
        }
        assert!(Arc::ptr_eq(&scene, &cache.scene(&ui, source).unwrap()));
    }
    assert!(cache.scene(&ui, &"A".repeat(64 * 1024)).is_err());
    let source = "flowchart TD\nA --> B";
    let previous = dark();
    let before = cache.scene(&ui, source).unwrap();
    set_dark(!previous);
    let after = cache.scene(&ui, source);
    set_dark(previous);
    let after = after.unwrap();
    assert_eq!(before.bounds, after.bounds);
    assert_ne!(before.elements, after.elements);
}
