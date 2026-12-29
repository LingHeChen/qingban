use super::*;
#[path = "../../../engine/tests/support/word_form.rs"]
mod sample;

fn open(count: usize) -> Harness {
    let mut h = Harness::new();
    h.size = vec2(1240., 1450.);
    h.app.add(
        "form.docx".into(),
        None,
        Body::read(Kind::Word, sample::form(count)).unwrap(),
    );
    h.idle();
    h
}

#[test]
fn word_form_has_one_outline_per_cell_at_different_zooms() {
    let mut h = open(30);
    for zoom in [0.55, 1.25, 1.] {
        h.app.tabs[0].view.zoom = zoom;
        h.idle();
        let scene = h.rendered();
        let s = 1.28 * zoom;
        let mut logos = 0;
        let mut rules = Vec::new();
        for item in &scene.shapes {
            match &item.shape {
                Primitive::Picture(rect, _) if (rect.width() / s - 120.).abs() < 0.1 => logos += 1,
                Primitive::Quad { rect, fill, .. }
                    if *fill == rgb(0) && (rect.width() / s - 450.5).abs() < 0.1 =>
                {
                    rules.push(rect.top())
                }
                _ => {}
            }
        }
        assert_eq!(logos, 1);
        assert_eq!(
            rules.len(),
            2,
            "there should be no border between paragraphs in the last cell"
        );
        assert!(((rules[1] - rules[0]) / s - 480.5).abs() < 0.1);
        let (a, b) = (
            h.painted("Code", Rect::EVERYTHING).unwrap(),
            h.painted("Date", Rect::EVERYTHING).unwrap(),
        );
        assert!((b.x - a.x) / s > 218.);
    }
    let code = h.painted("Code", Rect::EVERYTHING).unwrap();
    h.click(code.x + 118., code.y);
    h.text("QA");
    assert_eq!(h.word().lines[2].text, "QA");
    let row = h.painted("Row008", Rect::EVERYTHING).unwrap();
    h.click(row.x + 110., row.y);
    h.text("+");
    assert_eq!(h.word().lines[12].text, "Row008+");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[12].text, "Row008");
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[2].text, "QA");
    assert_eq!(saved.lines[2].style.font, Some("Georgia"));
    assert!(saved.lines[2].style.bold);
    assert_eq!(saved.lines[12].text, "Row008");
}

#[test]
fn word_form_continuation_remains_editable_and_uses_the_same_width() {
    let mut h = open(55);
    h.app.tabs[0].view.zoom = 0.55;
    h.idle();
    let start = h.painted("Row000", Rect::EVERYTHING).unwrap();
    let last = h.painted("Row054", Rect::EVERYTHING).unwrap();
    assert!((last.x - start.x).abs() < 0.05);
    assert!(last.y - start.y > 55. * 16. * 0.55 * 1.28);
    h.click(last.x + 25., last.y);
    h.text("X");
    assert_eq!(h.word().lines[58].text, "Row054X");
}

#[test]
fn word_repeated_heading_is_a_view_of_the_original_row() {
    let mut h = open(55);
    h.app.tabs[0].view.zoom = 0.55;
    h.idle();
    let mut headings: Vec<_> = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|item| {
            let Primitive::Text(t) = &item.shape else {
                return None;
            };
            (t.paragraph.text() == "Code").then_some(t.visual_bounding_rect().center())
        })
        .collect();
    headings.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(headings.len(), 2);
    assert!((headings[0].x - headings[1].x).abs() < 0.1);
    h.click(headings[1].x, headings[1].y);
    h.text("Z");
    assert_eq!(h.word().lines[1].text, "ZCode");
    assert_eq!(h.word().lines.len(), 60);
    h.idle();
    assert_eq!(
        h.rendered()
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape,Primitive::Text(t) if t.paragraph.text()=="ZCode"))
            .count(),
        2
    );
}

#[test]
fn word_one_editable_paragraph_can_flow_between_columns() {
    let mut h = Harness::new();
    h.size = vec2(1000., 1100.);
    h.app.add(
        "sections.docx".into(),
        None,
        Body::read(Kind::Word, sample::columns()).unwrap(),
    );
    h.idle();
    let f = h.rendered();
    let block = f
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Primitive::Text(t) if t.paragraph.text().starts_with("line00") => Some(t),
            _ => None,
        })
        .unwrap();
    let rows = &block.paragraph.rows;
    assert_eq!(rows.len(), 20);
    let second = rows.windows(2).position(|w| w[1].y < w[0].y).unwrap() + 1;
    let row = &rows[second];
    let x = row.x_for(row.start());
    assert!(x > 100.);
    let at = block.origin + vec2(x + 1., row.y + row.height * 0.5);
    h.click(at.x, at.y);
    h.text("X");
    let expected = format!("Xline{second:02}");
    assert!(h.word().lines[1].text.contains(&expected));
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.word().lines[1].text.contains(&expected));
    let close = h.painted("Closing", Rect::EVERYTHING).unwrap();
    h.click(close.x, close.y);
    h.text("!");
    assert!(h.word().lines[2].text.contains('!'));
}

#[test]
fn word_picture_cover_uses_paper_coordinates_at_each_zoom() {
    let mut h = Harness::new();
    h.size = vec2(1100., 1150.);
    let mut doc = Body::read(Kind::Word, sample::picture_cover()).unwrap();
    let Body::Word(w) = &mut doc else {
        unreachable!()
    };
    w.lines[3].style.align = qingban::Align::Center;
    h.app.add("cover.docx".into(), None, doc);
    for zoom in [0.8, 1.25] {
        h.app.tabs[0].view.zoom = zoom;
        h.idle();
        let scene = h.rendered();
        let scale = 1.28 * zoom;
        let mut images: Vec<_> = scene
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Primitive::Picture(rect, _) if (rect.height() / scale - 12.).abs() < 0.01 => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        images.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert_eq!(images.len(), 3);
        let [top, mid, inline] = [images[0], images[1], images[2]];
        assert!(((mid.top() - top.top()) / scale - 21.).abs() < 0.1);
        assert!(((mid.center().x - top.center().x) / scale - 10.).abs() < 0.1);
        assert!((inline.center().x - top.center().x).abs() < 0.1);
    }
}

#[test]
fn word_inline_math_and_notes_keep_text_offsets() {
    let mut h = Harness::new();
    h.size = vec2(900., 900.);
    h.app.add(
        "objects.docx".into(),
        None,
        Body::read(Kind::Word, sample::objects(2)).unwrap(),
    );
    h.idle();
    let at = |h: &mut Harness, s: &str| h.painted(s, Rect::EVERYTHING).unwrap();
    let body = at(&mut h, "LeftRight");
    let end = at(&mut h, "i  EndRemark");
    let foot = at(&mut h, "1  Foot000");
    assert!(body.y < end.y && end.y < foot.y);
    let f = h.rendered();
    let mut width = 0.;
    let mut click = None;
    for item in &f.shapes {
        if let Primitive::Text(t) = &item.shape
            && t.paragraph.text() == "LeftRight"
        {
            let row = &t.paragraph.rows[0];
            assert_eq!(row.objects.len(), 2);
            width = row.objects[0].2.x;
            click = Some(t.origin.x + row.x_for(2));
            assert!(row.x_for(4) - row.x_for(3) > width);
        }
    }
    assert!(width > 8.);
    h.click(click.unwrap(), body.y);
    h.text("X");
    assert_eq!(h.word().lines[0].text, "LeXftRight");
    assert_eq!(h.word().lines[0].drawings[0].at, 5);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[0].drawings[0].at, 4);
}

#[test]
fn word_vertical_merge_keeps_neighbouring_rows_and_caret_aligned() {
    let mut h = Harness::new();
    h.size = vec2(1100., 1180.);
    h.app.add(
        "merged.docx".into(),
        None,
        Body::read(Kind::Word, sample::merged_report()).unwrap(),
    );
    h.idle();
    for zoom in [0.8, 1.15] {
        h.app.tabs[0].view.zoom = zoom;
        h.idle();
        let top = h.painted("Top", Rect::EVERYTHING).unwrap();
        let bottom = h.painted("Bottom", Rect::EVERYTHING).unwrap();
        let next = h.painted("Next", Rect::EVERYTHING).unwrap();
        let spacing = (bottom.y - top.y) / (zoom * 1.28);
        assert!(
            (spacing - 30.5).abs() < 0.05,
            "spacing {spacing}, zoom {zoom}"
        );
        assert!(next.y - top.y > 200. * zoom * 1.28);
    }
    let entry = h.painted("Gamma", Rect::EVERYTHING).unwrap();
    h.click(entry.x + 60., entry.y);
    h.text("B");
    assert_eq!(h.word().lines[2].text, "GammaB");
    assert!(h.word().lines[4].text.is_empty());
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[2].text, "Gamma");
    let top = h.painted("Top", Rect::EVERYTHING).unwrap();
    h.click(top.x + 50., top.y);
    h.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 5);
    h.key(Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 3);
    h.key(Key::ArrowDown, Modifiers::NONE);
    h.text("X");
    assert!(h.word().lines[5].text.contains('X'));
    assert!(h.word().lines[4].text.is_empty());
}

#[test]
fn word_selection_crosses_paragraphs_formats_replaces_and_undoes_as_one_edit() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("前言\n中间\n结尾".into())]);
    h.idle();
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.key(Key::ArrowUp, Modifiers::SHIFT);
    h.key(Key::ArrowUp, Modifiers::SHIFT);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("言\n中间\n结"));
    assert!(h.copy_marker.is_some());
    let excerpt = h.tab().view.word_selection.print_excerpt(h.word()).unwrap();
    assert_eq!(
        excerpt.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        ["言", "中间", "结"]
    );
    h.key(Key::B, Modifiers::COMMAND);
    assert!(!h.word().lines[0].style_at(0).bold);
    assert!(h.word().lines[0].style_at(1).bold);
    assert!(h.word().lines[1].style_at(0).bold);
    assert!(h.word().lines[2].style_at(0).bold);
    assert!(!h.word().lines[2].style_at(1).bold);
    h.text("新");
    assert_eq!(h.word().lines.len(), 1);
    assert_eq!(h.word().lines[0].text, "前新尾");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines.len(), 3);
    assert!(h.word().lines[1].style_at(0).bold);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.word().lines[1].style_at(0).bold);
}

#[test]
fn word_select_all_rich_cut_paste_plain_paste_and_reopen() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("第一段\n第二段".into())]);
    h.idle();
    h.key(Key::ArrowLeft, Modifiers::SHIFT);
    h.key(Key::I, Modifiers::COMMAND);
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Cut]);
    h.idle();
    assert_eq!(h.copied.as_deref(), Some("第一段\n第二段"));
    assert_eq!(h.word().lines.len(), 1);
    assert!(h.word().lines[0].text.is_empty());
    for values_only in [false, true] {
        h.frame(vec![Event::PasteWithOptions {
            text: h.copied.clone().unwrap(),
            marker: h.copy_marker.clone(),
            values_only,
        }]);
        h.idle();
        assert_eq!(h.word().lines.len(), 2);
        assert_eq!(h.word().lines[1].style_at(2).italic, !values_only);
        let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(saved.lines[1].text, "第二段");
        assert_eq!(saved.lines[1].style_at(2).italic, !values_only);
        h.key(Key::A, Modifiers::COMMAND);
        h.key(Key::Delete, Modifiers::NONE);
    }
}

#[test]
fn word_select_paragraph_mark_only_and_keep_embedded_tables_safe() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("甲\n乙".into())]);
    h.idle();
    h.key(Key::Home, Modifiers::NONE);
    h.key(Key::ArrowLeft, Modifiers::SHIFT);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("\n"));
    h.key(Key::Backspace, Modifiers::NONE);
    assert_eq!(h.word().lines[0].text, "甲乙");
    h.click_label("表格");
    h.click_label("在本段后插入表格");
    h.text("表格内容");
    let before = h.tab().body.bytes().unwrap();
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Copy]);
    assert!(h.copied.as_ref().unwrap().contains("表格内容"));
    h.frame(vec![Event::Cut]);
    h.text("不得修改");
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.tab().body.bytes().unwrap(), before);
}

fn word_position(h: &mut Harness, text: &str, offset: usize) -> Location {
    h.rendered()
        .shapes
        .iter()
        .find_map(|item| {
            let Primitive::Text(t) = &item.shape else {
                return None;
            };
            if t.paragraph.text() != text {
                return None;
            }
            let row = t.paragraph.rows.first()?;
            Some(t.origin + vec2(row.x_for(offset) + 0.5, row.y + row.height * 0.5))
        })
        .unwrap_or_else(|| panic!("missing paragraph {text:?}, active {}", h.tab().view.index))
}

#[test]
fn word_mouse_drag_shift_click_context_and_typing() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("甲乙丙\n第二行\n丁戊己".into())]);
    h.idle();
    let a = word_position(&mut h, "甲乙丙", 1);
    let b = word_position(&mut h, "丁戊己", 2);
    let pointer = |pos, pressed, modifiers| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    };
    h.frame(vec![
        Event::PointerMoved(a),
        pointer(a, true, Modifiers::NONE),
    ]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![pointer(b, false, Modifiers::NONE)]);
    h.idle();
    h.right("第二行");
    h.click_label("复制");
    assert_eq!(h.copied.as_deref(), Some("乙丙\n第二行\n丁戊"));
    h.click(b.x, b.y);
    h.frame(vec![
        Event::PointerMoved(a),
        pointer(a, true, Modifiers::SHIFT),
    ]);
    h.frame(vec![pointer(a, false, Modifiers::SHIFT)]);
    h.idle();
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("乙丙\n第二行\n丁戊"));
    h.text("新");
    assert_eq!(h.word().lines.len(), 1);
    assert_eq!(h.word().lines[0].text, "甲新己");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines.len(), 3);
}

#[test]
fn word_fonts_paragraph_controls_and_headings_survive_reopen() {
    use qingban::office::word::{LineSpacing, editor_fonts};
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("标题和说明\n第二段介绍".into())]);
    h.idle();
    h.key(Key::A, Modifiers::COMMAND);
    let initial = h.word().lines[0].style.font;
    let current = editor_fonts()
        .iter()
        .find(|(_, f)| Some(*f) == initial)
        .map_or("字体", |(name, _)| *name);
    h.click_label(&truncate(current, 9));
    h.click_label("宋体");
    let song = editor_fonts()
        .iter()
        .find(|(name, _)| *name == "宋体")
        .unwrap()
        .1;
    assert_eq!(h.word().lines[0].style.font, Some(song));
    h.click_label("段落");
    h.click_label("首行 2 字");
    h.click_label("1.5 倍");
    h.click_label("两端对齐");
    h.click_label("段中不分页");
    h.key(Key::Escape, Modifiers::NONE);
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    for p in &saved.lines {
        assert_eq!(p.style.font, Some(song));
        assert_eq!(p.line_rule(), LineSpacing::Multiple(1.5));
        assert_eq!(p.first_indent_chars(), 2.);
        assert!(p.justified());
        assert!(p.keep_lines());
    }
    h.click_label("标题和说明");
    h.key(
        Key::Num2,
        Modifiers {
            alt: true,
            ..Modifiers::COMMAND
        },
    );
    assert_eq!(h.word().lines[0].heading_level(), Some(2));
    assert_eq!(h.word().lines[1].heading_level(), None);
    h.key(Key::End, Modifiers::NONE);
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.word().lines[1].heading_level(), None);
    assert!(!h.word().lines[1].keep_next());
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[0].heading_level(), Some(2));
    assert!(saved.lines[0].keep_next());
}

#[test]
fn word_drag_scroll_extends_beyond_the_visible_page() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste(
        (0..80)
            .map(|i| format!("第{i}段"))
            .collect::<Vec<_>>()
            .join("\n"),
    )]);
    h.idle();
    h.key(Key::Home, Modifiers::COMMAND);
    let start = word_position(&mut h, "第0段", 0);
    let edge = pos2(start.x + 40., h.size.y - 17.);
    h.frame(vec![
        Event::PointerMoved(start),
        Event::PointerButton {
            pos: start,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    h.frame(vec![Event::PointerMoved(edge)]);
    let first = h.tab().view.index;
    for _ in 0..18 {
        h.frame(vec![]);
    }
    h.frame(vec![Event::PointerButton {
        pos: edge,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.idle();
    assert!(
        h.tab().view.index > first,
        "drag should reach additional paragraphs"
    );
    h.frame(vec![Event::Copy]);
    assert!(h.copied.as_ref().unwrap().starts_with("第0段\n第1段"));
    assert_eq!(h.word().lines.len(), 80);
}

#[test]
fn word_table_navigation_append_insert_and_repeating_headers_round_trip() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.click_label("表格");
    h.click_label("在本段后插入表格");
    h.text("名称");
    let initial = h.word().lines.len();
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 2);
    h.text("数量");
    h.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(h.tab().view.index, 1);
    h.click_label("表格");
    h.click_label("跨页重复首行");
    assert_eq!(h.word().lines[1].first_row_header(), Some(true));
    for _ in 0..9 {
        h.key(Key::Tab, Modifiers::NONE);
    }
    assert_eq!(h.word().lines.len(), initial + 3);
    assert_eq!(h.tab().view.index, 10);
    h.text("末行");
    h.right("末行");
    h.click_label("在左侧插入列");
    assert_eq!(h.tab().view.index, 13);
    assert_eq!(h.word().lines[14].text, "末行");
    h.text("标记");
    h.right("标记");
    h.click_label("在上方插入行");
    assert_eq!(h.word().lines.len(), 22);
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[1].first_row_header(), Some(true));
    assert_eq!(saved.lines[2].text, "名称");
    assert_eq!(saved.lines[3].text, "数量");
    assert_eq!(saved.lines[17].text, "标记");
    assert_eq!(saved.lines[18].text, "末行");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[13].text, "标记");
}

#[test]
fn word_page_setup_draft_apply_undo_and_reopen() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.text("待提交的报告");
    let original = h.tab().body.bytes().unwrap();
    h.click_label("页面");
    h.click_label("横向");
    h.click_label("取消");
    assert_eq!(h.tab().body.bytes().unwrap(), original);
    h.click_label("页面");
    h.click_label("A4");
    h.click_label("横向");
    h.click_label("窄边距");
    h.click_label("页眉");
    h.click_label("输入页眉文字，也可插入页码");
    h.text("研发月报");
    h.click_label("页脚");
    h.click_label("第 N 页 / 共 M 页");
    h.click_label("右对齐");
    assert_eq!(h.tab().body.bytes().unwrap(), original);
    h.click_label("应用页面设置");
    let Body::Word(reopened) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap()
    else {
        unreachable!()
    };
    let page = reopened.page_setup(0).unwrap();
    assert_eq!(page.size, [842., 595.]);
    assert_eq!(page.margins, [36.; 4]);
    assert_eq!(page.bands[0].as_ref().unwrap().text, "研发月报");
    assert_eq!(
        page.bands[1].as_ref().unwrap().text,
        "第 {页码} 页 / 共 {总页数} 页"
    );
    assert_eq!(page.bands[1].as_ref().unwrap().align, Justify::Right);
    assert_eq!(reopened.lines[0].text, "待提交的报告");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.tab().body.bytes().unwrap(), original);
}

#[test]
fn word_picture_menu_scales_just_the_clicked_frame_and_undoes() {
    let mut h = Harness::new();
    let Body::Word(mut w) = Body::read(Kind::Word, Kind::Word.template().to_vec()).unwrap() else {
        unreachable!()
    };
    let mut bytes = std::io::Cursor::new(vec![]);
    image::RgbImage::new(160, 80)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let p = Picture::from_bytes(bytes.into_inner()).unwrap();
    w.insert_image(0, p.clone()).unwrap();
    w.insert_image(2, p).unwrap();
    h.app.add("图文.docx".into(), None, Body::Word(w));
    h.idle();
    let position = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|s| match s.shape {
            Primitive::Picture(r, _) if (r.width() - 153.6).abs() < 1. => Some(r.center()),
            _ => None,
        })
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    h.press(position, PointerButton::Secondary);
    h.click_label("缩至一半");
    assert_eq!(h.word().lines[1].drawings[0].size, [120., 60.]);
    assert_eq!(h.word().lines[3].drawings[0].size, [60., 30.]);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[3].drawings[0].size, [120., 60.]);
}

#[test]
fn word_brush_drag_mixed_text_clear_format_and_undo() {
    let mut h = Harness::new();
    h.size = vec2(1310., 780.);
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste(
        "格式来源\n甲乙丙\n中间段\n丁戊己".into(),
    )]);
    h.idle();
    h.click_label("中间段");
    h.key(Key::I, Modifiers::COMMAND);
    h.click_label("格式来源");
    h.key(Key::B, Modifiers::COMMAND);
    h.click_label("段落");
    h.click_label("首行 2 字");
    h.key(Key::Escape, Modifiers::NONE);
    h.click_label("格式刷");
    assert!(h.tab().view.word_brush.is_some());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.tab().view.word_brush.is_none());
    h.click_label("格式刷");
    let a = word_position(&mut h, "甲乙丙", 1);
    let b = word_position(&mut h, "丁戊己", 2);
    let pointer = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(a), pointer(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![pointer(b, false)]);
    h.idle();
    assert!(h.tab().view.word_brush.is_none());
    assert!(!h.word().lines[1].style_at(0).bold);
    assert!(h.word().lines[1].style_at(1).bold);
    assert!(h.word().lines[2].style_at(0).bold);
    assert!(!h.word().lines[2].style_at(0).italic);
    assert!(h.word().lines[3].style_at(1).bold);
    assert!(!h.word().lines[3].style_at(2).bold);
    assert_eq!(h.word().lines[1].first_indent_chars(), 0.);
    assert_eq!(h.word().lines[2].first_indent_chars(), 2.);
    assert_eq!(h.word().lines[3].first_indent_chars(), 0.);
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert!(saved.lines[1].style_at(1).bold);
    assert!(!saved.lines[3].style_at(2).bold);
    assert_eq!(saved.lines[2].first_indent_chars(), 2.);
    h.right("中间段");
    h.click_label("清除格式");
    assert!(!h.word().lines[1].style_at(1).bold);
    assert!(!h.word().lines[2].style_at(1).bold);
    assert_eq!(h.word().lines[2].first_indent_chars(), 0.);
    assert!(h.word().lines[0].style_at(0).bold);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.word().lines[2].style_at(0).bold);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.word().lines[2].style_at(0).italic);
    assert!(!h.word().lines[2].style_at(0).bold);
}

#[test]
fn word_review_dialog_links_marks_jump_and_comment_undo() {
    let mut h = Harness::new();
    h.size = vec2(900., 700.);
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("查看文档\n下一章".into())]);
    h.idle();
    h.click_label("审阅");
    h.click_label("书签");
    assert!(h.tab().view.word_review.is_some());
    h.text("章节一");
    h.click_label("添加书签");
    assert!(h.tab().view.word_review.is_none());
    assert_eq!(h.word().review().unwrap().bookmarks[0].name, "章节一");
    h.click_label("查看文档");
    h.key(Key::Home, Modifiers::NONE);
    h.key(Key::End, Modifiers::SHIFT);
    h.key(Key::K, Modifiers::COMMAND);
    h.text("#章节一");
    h.click_label("保存链接");
    assert!(h.tab().view.word_review.is_none());
    let review = h.word().review().unwrap();
    assert_eq!(review.links[0].target, "#章节一");
    assert_eq!(review.links[0].span.text(h.word()).unwrap(), "查看文档");
    assert!(h.opened_url.is_none());
    h.key(Key::K, Modifiers::COMMAND);
    h.click_label("跳到书签");
    assert_eq!(h.tab().view.index, 1);
    h.key(
        Key::M,
        Modifiers {
            alt: true,
            ..Modifiers::COMMAND
        },
    );
    h.text("请修改");
    h.click_label("保存批注");
    assert!(h.tab().view.word_review.is_none());
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    let review = saved.review().unwrap();
    assert_eq!(review.comments[0].text, "请修改");
    assert_eq!(review.comments[0].span.unwrap().start.0, 1);
    assert_eq!(review.links.len(), 1);
    assert_eq!(saved.lines[1].text, "下一章");
    h.key(Key::Z, Modifiers::COMMAND);
    let review = h.word().review().unwrap();
    assert!(review.comments.is_empty());
    assert_eq!(review.links.len(), 1);
    h.key(Key::Z, Modifiers::COMMAND);
    let review = h.word().review().unwrap();
    assert!(review.links.is_empty());
    assert_eq!(review.bookmarks.len(), 1);
}

#[test]
fn word_cells_paste_column_format_reopen_and_undo() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.click_label("表格");
    h.click_label("在本段后插入表格");
    h.frame(vec![Event::Paste(
        "甲\t乙\t丙\n丁\t戊\t己\n庚\t辛\t壬".into(),
    )]);
    h.idle();
    assert_eq!(h.word().lines[5].text, "戊");
    h.click_label("戊");
    h.click_label("表格");
    h.click_label("选择当前列");
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("乙\n戊\n辛"));
    h.frame(vec![Event::Paste("一\n二\n三".into())]);
    h.idle();
    h.key(Key::B, Modifiers::COMMAND);
    assert_eq!(h.word().lines[5].text, "二");
    assert!(h.word().lines[2].style.bold);
    assert!(h.word().lines[8].style.bold);
    assert!(!h.word().lines[6].style.bold);
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.word().lines[2].text, "");
    assert_eq!(h.word().lines[6].text, "己");
    h.key(Key::Z, Modifiers::COMMAND);
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[8].text, "三");
    assert_eq!(saved.lines[2].text, "一");
    assert!(saved.lines[5].style_at(0).bold);
}
#[test]
fn word_cells_insert_clipboard_drag_rect_and_cut() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.click_label("表格");
    h.click_label("从剪贴板插入表格");
    assert!(h.paste_requested);
    h.frame(vec![Event::Paste("甲\t乙\t丙\n丁\t戊\t己".into())]);
    h.idle();
    assert_eq!(h.word().lines[5].text, "戊");
    let a = word_position(&mut h, "戊", 0);
    let b = word_position(&mut h, "甲", 0);
    let pointer = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(a), pointer(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    h.frame(vec![pointer(b, false)]);
    h.idle();
    h.frame(vec![Event::Cut]);
    assert_eq!(h.copied.as_deref(), Some("甲\t乙\n丁\t戊"));
    assert_eq!(h.word().lines[5].text, "");
    assert_eq!(h.word().lines[3].text, "丙");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[1].text, "甲");
}

#[test]
fn word_toc_insert_jump_refresh_undo_and_reopen() {
    use qingban::office::word::TocStatus;
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("文件说明\n段落文字\n使用步骤".into())]);
    h.idle();
    for (heading, key) in [("使用步骤", Key::Num2), ("文件说明", Key::Num1)] {
        h.click_label(heading);
        h.key(
            key,
            Modifiers {
                alt: true,
                ..Modifiers::COMMAND
            },
        );
    }
    h.click_label("页面");
    h.click_label("自动目录");
    h.click_label("插入目录");
    h.idle();
    assert_eq!(h.word().toc_status(), TocStatus::Editable(3));
    assert_eq!(h.word().lines[1].text, "文件说明\t1");
    assert_eq!(h.word().lines[2].text, "使用步骤\t1");
    let link = word_position(&mut h, "使用步骤\t1", 1);
    h.click(link.x, link.y);
    assert_eq!(h.tab().view.index, 5);
    h.key(Key::End, Modifiers::NONE);
    h.text("更新");
    h.click_label("页面");
    h.click_label("自动目录");
    h.click_label("刷新目录");
    h.idle();
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[2].text, "使用步骤更新\t1");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[2].text, "使用步骤\t1");
    assert_eq!(h.word().lines[5].text, "使用步骤更新");
}

#[test]
fn word_find_each_occurrence_replace_next_case_and_undo() {
    let mut h = Harness::new();
    h.size = vec2(900., 760.);
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("甲Cat乙cat丙\nCAT".into())]);
    h.idle();
    h.key(Key::F, Modifiers::COMMAND);
    h.text("cat");
    assert_eq!(h.tab().view.find.word_hits(0).0, &[(0, 1, 4), (0, 5, 8)]);
    assert_eq!(h.tab().view.find.word_hits(0).1, Some(0));
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.tab().view.find.word_hits(0).1, Some(1));
    h.click_label("Aa");
    assert_eq!(h.tab().view.find.word_hits(0).0, &[(0, 5, 8)]);
    h.click_label("Aa");
    h.click_label("替换");
    h.text("猫");
    h.click_label("替换当前");
    assert_eq!(h.word().lines[0].text, "甲猫乙cat丙");
    assert_eq!(h.tab().view.find.word_hits(0).1, Some(0));
    h.click_label("全部替换");
    assert_eq!(h.word().lines[0].text, "甲猫乙猫丙");
    assert_eq!(h.word().lines[1].text, "猫");
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[0].text, "甲猫乙猫丙");
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[0].text, "甲猫乙cat丙");
    assert_eq!(h.word().lines[1].text, "CAT");
}

#[test]
fn word_cells_format_from_table_menu_applies_only_to_selected_column() {
    let mut h = Harness::new();
    h.size = vec2(1160., 810.);
    h.run(Command::New(Kind::Word));
    h.click_label("表格");
    h.click_label("在本段后插入表格");
    h.text("首格");
    h.click_label("表格");
    h.click_label("选择当前列");
    h.click_label("表格");
    h.click_label("单元格格式");
    h.click_label("无边框");
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[1].text, "首格");
    assert_eq!(
        saved.lines[7].table_row(300.).unwrap().columns[0]
            .rules(30.)
            .count(),
        0
    );
    assert_eq!(
        saved.lines[7].table_row(300.).unwrap().columns[2]
            .rules(30.)
            .count(),
        4
    );
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(
        h.word().lines[7].table_row(300.).unwrap().columns[0]
            .rules(30.)
            .count(),
        4
    );
}

#[test]
fn word_review_revision_dialog_reject_accept_reopen_undo() {
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
      <w:r><w:t>标题</w:t></w:r>
      <w:del w:id="1" w:author="测试"><w:r><w:delText>删除内容</w:delText></w:r></w:del>
      <w:ins w:id="2" w:author="测试"><w:r><w:t>新增内容</w:t></w:r></w:ins>
    </w:p><w:p><w:r><w:t>正文</w:t></w:r></w:p></w:body></w:document>"#;
    let mut h = Harness::new();
    h.app.add(
        "修改文档.docx".into(),
        None,
        Body::read(Kind::Word, sample::package(xml.to_owned())).unwrap(),
    );
    h.idle();
    h.click_label("审阅");
    h.click_label("修订记录");
    h.click_label("全部拒绝");
    h.click_label("确认处理");
    assert_eq!(h.word().lines[0].text, "标题删除内容");
    assert!(h.word().review().unwrap().revisions.is_empty());
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().review().unwrap().revisions.len(), 2);
    h.click_label("审阅");
    h.click_label("修订记录");
    h.click_label("拒绝修订");
    assert_eq!(h.word().lines[0].text, "标题删除内容新增内容");
    h.click_label("接受修订");
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert!(saved.review().unwrap().revisions.is_empty());
    assert_eq!(saved.lines[0].text, "标题删除内容新增内容");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().review().unwrap().revisions.len(), 1);
}

#[test]
fn word_page_break_menu_stats_reopen_and_undo() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.text("段前段后");
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.click_label("页面");
    h.click_label("插入分页符");
    assert_eq!(h.word().lines[0].text, "段前\n段后");
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert!(saved.lines[0].page_break_at(3));
    h.click_label("页面");
    h.click_label("删除分页符");
    assert_eq!(h.word().lines[0].text, "段前段后");
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.word().lines[0].page_break_at(3));
    h.click_label("审阅");
    h.click_label("字数统计");
    assert!(h.painted("正文   4 字", Rect::EVERYTHING).is_some());
}

#[test]
fn word_table_scroll_drag_reaches_offscreen_columns_and_rows() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.click_label("表格");
    h.click_label("从剪贴板插入表格");
    let input = (0..80)
        .map(|r| format!("A{r}\tB{r}\tC{r}\tD{r}"))
        .collect::<Vec<_>>()
        .join("\n");
    h.frame(vec![Event::Paste(input)]);
    h.app.tabs[0].view.zoom = 2.5;
    h.app.tabs[0].view.goto(1);
    h.idle();
    let a = word_position(&mut h, "A0", 0);
    let b = pos2(h.size.x - 5., h.size.y - 16.);
    let click = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(a), click(a, true)]);
    h.frame(vec![Event::PointerMoved(b)]);
    let first = h.tab().view.index;
    for _ in 0..36 {
        h.frame(vec![]);
    }
    h.frame(vec![click(b, false)]);
    h.idle();
    let last = h.tab().view.index;
    assert!(last > first, "{first}, {last}");
    h.frame(vec![Event::Copy]);
    let copied = h.copied.as_ref().unwrap();
    assert!(copied.starts_with("A0\tB0\tC0\tD0\n"), "{copied}");
    assert_eq!(h.tab().view.index, last);
    assert_eq!(h.word().lines[1].text, "A0");
    // A fast trackpad drag on a later page can deliver the last move and
    // release in one frame. The guide must use the scrolled paper origin.
    h.app.tabs[0].view.zoom = 1.2;
    h.app.tabs[0].view.goto(1 + 70 * 4);
    h.idle();
    let a = word_position(&mut h, "A70", 0);
    let b = word_position(&mut h, "B70", 0);
    let start = h
        .rendered()
        .shapes
        .iter()
        .find_map(|shape| {
            if let Primitive::Quad { rect, fill, .. } = &shape.shape
                && *fill == rgb(0xb9c8ca)
                && rect.width() < 2.
                && rect.center().x > a.x
                && rect.center().x < b.x
                && rect.contains(pos2(rect.center().x, a.y))
            {
                Some(pos2(rect.center().x, a.y))
            } else {
                None
            }
        })
        .unwrap();
    let end = start + vec2(28., 0.);
    h.frame(vec![Event::PointerMoved(start), click(start, true)]);
    h.frame(vec![Event::PointerMoved(end), click(end, false)]);
    h.idle();
    let now = word_position(&mut h, "B70", 0);
    assert!((now.x - b.x - 28.).abs() < 0.3, "{b:?} → {now:?}");
    assert_eq!(
        h.word().lines[1].cell_size(300.).unwrap().width,
        h.word().lines[1 + 70 * 4].cell_size(300.).unwrap().width
    );
}

#[cfg(target_os = "macos")]
#[test]
fn word_trackpad_zoom_anchors_to_text_after_many_page_gaps() {
    let paragraphs = (0..9)
        .map(|i| {
            format!("<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>第{i}页</w:t></w:r></w:p>")
        })
        .collect::<String>();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{paragraphs}</w:body></w:document>"#
    );
    let mut h = Harness::new();
    h.app.add(
        "缩放.docx".into(),
        None,
        Body::read(Kind::Word, sample::package(xml)).unwrap(),
    );
    h.app.tabs[0].view.zoom = 1.7;
    h.app.tabs[0].view.goto(7);
    h.idle();
    let anchor = word_position(&mut h, "第7页", 1);
    h.frame(vec![
        Event::PointerMoved(anchor),
        Event::Magnify {
            delta: 0.32,
            smart: false,
        },
    ]);
    h.idle();
    let zoomed = word_position(&mut h, "第7页", 1);
    assert!((h.tab().view.zoom - 1.7 * 1.32).abs() < 0.02, "{anchor:?}");
    assert!(
        (zoomed.x - anchor.x).abs() < 3. && (zoomed.y - anchor.y).abs() < 3.,
        "{anchor:?}, {zoomed:?}"
    );
    // Dragging from the post-pinch glyph to the next page must start at
    // the same character, even while no paragraph is visible in the gap.
    let edge = pos2(zoomed.x + 112., h.size.y - 17.);
    let click = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(zoomed), click(zoomed, true)]);
    h.frame(vec![Event::PointerMoved(edge)]);
    for _ in 0..95 {
        h.frame(vec![]);
        if h.tab().view.index == 8 {
            break;
        }
    }
    h.frame(vec![click(edge, false)]);
    h.idle();
    assert_eq!(h.tab().view.index, 8);
    h.frame(vec![Event::Copy]);
    let copied = h.copied.as_deref().unwrap();
    assert!(copied.starts_with("7页\n"), "{copied:?}");
    assert!(!h.tab().dirty());
}

#[test]
fn word_review_tracking_records_text_undo_reopen_and_reject() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.text("初稿");
    h.click_label("审阅");
    h.click_label("修订作者");
    h.click_label("轻办");
    h.key(Key::A, Modifiers::COMMAND);
    h.text("林 & 周");
    h.click_label("应用");
    h.click_label("审阅");
    h.click_label("开启文字修订");
    h.text("文字");
    h.text("补充");
    assert_eq!(h.word().lines[0].text, "初稿文字补充");
    let review = h.word().review().unwrap();
    assert_eq!(review.revisions.len(), 1);
    assert_eq!(review.revisions[0].text, "文字补充");
    assert_eq!(review.revisions[0].author, "林 & 周");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[0].text, "初稿");
    assert!(h.word().review().unwrap().revisions.is_empty());
    h.key(Key::ArrowLeft, Modifiers::SHIFT);
    h.frame(vec![Event::Paste("步方案".into())]);
    h.idle();
    assert_eq!(h.word().lines[0].text, "初步方案");
    h.click_label("结束修订");
    let Body::Word(mut reopened) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap()
    else {
        unreachable!()
    };
    let review = reopened.review().unwrap();
    assert_eq!(review.revisions.len(), 2);
    reopened.resolve_all_revisions(&review, true).unwrap();
    assert_eq!(reopened.lines[0].text, "初步方案");
    h.click_label("审阅");
    h.click_label("修订记录");
    h.click_label("全部拒绝");
    h.click_label("确认处理");
    assert_eq!(h.word().lines[0].text, "初稿");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[0].text, "初步方案");
    assert_eq!(h.word().review().unwrap().revisions.len(), 2);
}

#[test]
fn word_review_tracking_preserves_paragraphs_on_unsupported_cross_selection() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("第一段\n第二段".into())]);
    h.idle();
    let original = h.tab().body.bytes().unwrap();
    h.click_label("审阅");
    h.click_label("开启文字修订");
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Cut]);
    h.frame(vec![Event::Paste("错误".into())]);
    h.key(Key::Delete, Modifiers::NONE);
    h.text("错误");
    assert_eq!(h.tab().body.bytes().unwrap(), original);
}

#[test]
fn word_list_menu_tab_continuation_blank_exit_undo_and_reopen() {
    use qingban::office::word::ListState;
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("主项\n子项".into())]);
    h.idle();
    h.key(Key::A, Modifiers::COMMAND);
    h.click_label("段落");
    h.click_label("1. 编号");
    h.idle();
    assert!(h.word().lines.iter().all(|p| p.list_level() == Some(1)));
    h.click_label("子项");
    h.key(Key::End, Modifiers::NONE);
    h.key(Key::Tab, Modifiers::NONE);
    assert_eq!(h.word().lines[1].list_level(), Some(2));
    h.key(Key::Enter, Modifiers::NONE);
    h.text("第二个子项");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.word().lines[3].list_level(), Some(2));
    h.key(Key::Tab, Modifiers::SHIFT);
    assert_eq!(h.word().lines[3].list_level(), Some(1));
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.word().lines.len(), 4);
    assert_eq!(h.word().lines[3].list_level(), None);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[3].list_level(), Some(1));
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    let mut state = ListState::default();
    assert_eq!(
        saved
            .lines
            .iter()
            .map(|p| state.advance(p))
            .collect::<Vec<_>>(),
        ["1.", "1.1.", "1.2.", "2."]
    );
    assert_eq!(saved.lines[2].text, "第二个子项");
}

#[test]
fn word_list_existing_native_levels_use_original_formats_and_fail_atomically() {
    use qingban::office::word::ListState;
    let rows=(0..3).map(|i| format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="4"/></w:numPr></w:pPr><w:r><w:t>Entry{i}</w:t></w:r></w:p>"#)).collect::<String>();
    let bytes = sample::package(format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{rows}</w:body></w:document>"#
    ));
    let Body::Word(mut d) = Body::read(Kind::Word, bytes).unwrap() else {
        unreachable!()
    };
    d.change_list_level(1..2, true).unwrap();
    assert!(d.change_list_level(0..2, true).is_err());
    let mut state = ListState::default();
    let Body::Word(doc) = Body::read(Kind::Word, d.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(
        doc.lines
            .iter()
            .map(|p| state.advance(p))
            .collect::<Vec<_>>(),
        ["7)", "7.a)", "8)"]
    );
    assert_eq!(doc.lines[1].inset(), 36.);
    let mut doc = doc;
    assert!(doc.renumber(2, true).unwrap());
    let Body::Word(mut doc) = Body::read(Kind::Word, doc.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    let mut state = ListState::default();
    assert_eq!(
        doc.lines
            .iter()
            .map(|p| state.advance(p))
            .collect::<Vec<_>>(),
        ["7)", "7.a)", "1)"]
    );
    assert!(doc.renumber(2, false).unwrap());
    let Body::Word(doc) = Body::read(Kind::Word, doc.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    let mut state = ListState::default();
    assert_eq!(
        doc.lines
            .iter()
            .map(|p| state.advance(p))
            .collect::<Vec<_>>(),
        ["7)", "7.a)", "8)"]
    );
}

#[test]
fn word_effects_font_menu_preserves_selection_undo_and_reopen() {
    use qingban::office::word::editor_fonts;
    use qingban::{FontScript, Highlight, Strike};
    fn open_font(h: &mut Harness) {
        h.idle();
        let font = h.word().lines[0].style_at(1).font;
        let caption = editor_fonts()
            .iter()
            .find(|(_, name)| Some(*name) == font)
            .map_or("字体", |(label, _)| *label);
        h.click_label(&truncate(caption, 9));
    }
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.text("H2O");
    h.key(Key::End, Modifiers::NONE);
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.key(Key::ArrowLeft, Modifiers::SHIFT);
    open_font(&mut h);
    h.click_label("下标");
    assert_eq!(
        h.word().lines[0].style_at(1).effects.script,
        FontScript::Subscript
    );
    assert_eq!(
        h.word().lines[0].style_at(2).effects.script,
        FontScript::Baseline
    );
    open_font(&mut h);
    h.click_label("文字高亮");
    let pos = h
        .rendered()
        .shapes
        .iter()
        .find_map(|q| match q.shape {
            Primitive::Quad { fill, rect, .. } if fill == rgb(0xffff00) => Some(rect.center()),
            _ => None,
        })
        .expect("yellow highlight chip");
    h.click(pos.x, pos.y);
    assert_eq!(
        h.word().lines[0].style_at(1).effects.highlight,
        Highlight::Yellow
    );
    assert_eq!(
        h.word().lines[0].style_at(0).effects.highlight,
        Highlight::None
    );
    open_font(&mut h);
    h.click_label("删除线");
    assert_eq!(h.word().lines[0].style_at(1).effects.strike, Strike::Single);
    h.key(Key::Z, Modifiers::COMMAND);
    let Body::Word(d) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    let fx = d.lines[0].style_at(1).effects;
    assert_eq!(fx.strike, Strike::None);
    assert_eq!(fx.highlight, Highlight::Yellow);
    assert_eq!(fx.script, FontScript::Subscript);
}

#[test]
fn word_cells_merge_selected_split_and_undo() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.click_label("表格");
    h.click_label("从剪贴板插入表格");
    h.frame(vec![Event::Paste("甲\t乙\n丙\t丁".into())]);
    h.idle();
    h.click_label("表格");
    h.click_label("合并单元格");
    h.idle();
    assert!(h.word().lines[1].merged_cell());
    assert!(h.tab().view.word_selection == Default::default());
    h.click_label("丙");
    h.key(Key::End, Modifiers::NONE);
    h.text("改");
    h.click_label("表格");
    h.click_label("拆分单元格");
    h.idle();
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert!(!saved.lines[1].merged_cell());
    assert_eq!(saved.lines[3].text, "丙改");
    assert_eq!(saved.lines[4].text, "丁");
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.word().lines[1].merged_cell());
    assert_eq!(h.word().lines[3].text, "丙改");
}

#[test]
fn word_formatting_heading_chain_moves_with_its_three_line_paragraph() {
    let contents=["a\nb","Heading","Subtitle","One\nTwo\nThree"].iter().enumerate().map(|(i,s)|{
        let keep=if i==1||i==2{"<w:keepNext/>"}else{""};
        let text=s.replace('\n',"</w:t><w:br/><w:t>");
        format!(r#"<w:p><w:pPr>{keep}<w:widowControl/><w:spacing w:lineRule="exact" w:line="320" w:before="0" w:after="0"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    }).collect::<String>();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{contents}<w:sectPr><w:pgSz w:w="7200" w:h="3200"/><w:pgMar w:top="720" w:right="600" w:left="600" w:bottom="720"/></w:sectPr></w:body></w:document>"#
    );
    let mut h = Harness::new();
    h.size = vec2(1060., 1080.);
    h.app.add(
        "标题和正文.docx".into(),
        None,
        Body::read(Kind::Word, sample::package(xml)).unwrap(),
    );
    for zoom in [0.8, 1.25] {
        h.app.tabs[0].view.zoom = zoom;
        h.idle();
        let y = |h: &mut Harness, s| word_position(h, s, 0).y / (1.28 * zoom);
        let prev = y(&mut h, "a\nb");
        let title = y(&mut h, "Heading");
        let subtitle = y(&mut h, "Subtitle");
        let paragraph = y(&mut h, "One\nTwo\nThree");
        assert!(title - prev > 150., "{prev} → {title}");
        assert!((subtitle - title - 16.).abs() < 0.1);
        assert!((paragraph - subtitle - 16.).abs() < 0.1);
    }
    assert!(!h.tab().dirty());
}

#[test]
fn word_cells_drag_dimensions_cancel_precise_height_and_undo_in_small_window() {
    let mut h = Harness::new();
    h.size = vec2(900., 555.);
    h.run(Command::New(Kind::Word));
    h.click_label("表格");
    h.click_label("从剪贴板插入表格");
    h.frame(vec![Event::Paste(
        "左格甲\t中格乙\t右格丙\n左下丁\t中下戊\t右下己".into(),
    )]);
    h.idle();
    h.click_label("左格甲");
    let a = word_position(&mut h, "左格甲", 0);
    let b = word_position(&mut h, "中格乙", 0);
    let c = word_position(&mut h, "右格丙", 0);
    let lines = h
        .rendered()
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Primitive::Quad { rect, fill, .. } if *fill == rgb(0xb9c8ca) => Some(*rect),
            _ => None,
        })
        .collect::<Vec<_>>();
    let x = lines
        .iter()
        .find(|r| {
            r.width() < 2.
                && r.center().x > a.x
                && r.center().x < b.x
                && r.contains(pos2(r.center().x, a.y))
        })
        .unwrap()
        .center()
        .x;
    let y = lines
        .iter()
        .find(|r| r.height() < 2. && r.center().y > a.y && r.contains(pos2(a.x, r.center().y)))
        .unwrap()
        .center()
        .y;
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let drag = |h: &mut Harness, p: Location, d: Delta, cancel: bool| {
        h.frame(vec![Event::PointerMoved(p)]);
        h.frame(vec![button(p, true)]);
        h.frame(vec![Event::PointerMoved(p + d)]);
        let mid = word_position(h, "中格乙", 0);
        if cancel {
            h.key(Key::Escape, Modifiers::NONE);
        }
        h.frame(vec![button(p + d, false)]);
        h.idle();
        mid
    };
    let anchor = pos2(x, a.y);
    drag(&mut h, anchor, vec2(36., 0.), true);
    assert!((word_position(&mut h, "中格乙", 0).x - b.x).abs() < 0.1);
    let mid = drag(&mut h, anchor, vec2(36., 0.), false);
    assert!((mid.x - b.x).abs() < 0.1);
    assert!((word_position(&mut h, "中格乙", 0).x - b.x - 36.).abs() < 0.3);
    assert!((word_position(&mut h, "右格丙", 0).x - c.x).abs() < 0.1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!((word_position(&mut h, "中格乙", 0).x - b.x).abs() < 0.1);
    let d = word_position(&mut h, "左下丁", 0);
    drag(&mut h, pos2(a.x + 25., y), vec2(0., 33.), false);
    assert!((word_position(&mut h, "左下丁", 0).y - d.y - 33.).abs() < 0.3);
    h.key(Key::Z, Modifiers::COMMAND);
    h.click_label("左格甲");
    h.click_label("表格");
    h.click_label("行高与列宽");
    h.click_label("0 pt");
    h.text("42");
    h.click_label("应用尺寸");
    h.idle();
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert_eq!(saved.lines[1].cell_size(300.).unwrap().minimum_height, 42.);
    assert_eq!(saved.lines[2].text, "中格乙");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(
        h.word().lines[1].cell_size(300.).unwrap().minimum_height,
        0.
    );
}

#[test]
fn word_ruler_moves_native_indents_once_for_selected_paragraphs() {
    fn handles(h: &mut Harness) -> Vec<Location> {
        h.rendered()
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Primitive::Path {
                    points,
                    closed: true,
                    stroke,
                    ..
                } if points.len() == 5
                    && stroke.color == WHITE
                    && (points[0].x - points[1].x).abs() == 12. =>
                {
                    Some(pos2(points[3].x, (points[0].y + points[3].y) * 0.5))
                }
                _ => None,
            })
            .collect()
    }
    let mut h = Harness::new();
    h.size = vec2(900., 555.);
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:r><w:t>第一段</w:t></w:r></w:p>
        <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>第二段</w:t></w:r></w:p>
        </w:body></w:document>"#;
    h.app.add(
        "标尺.docx".into(),
        None,
        Body::read(Kind::Word, sample::package(xml.to_owned())).unwrap(),
    );
    h.idle();
    assert!(handles(&mut h).is_empty());
    h.click_label("第一段");
    h.key(Key::A, Modifiers::COMMAND);
    h.click_label("页面");
    h.click_label("显示标尺");
    h.idle();
    assert!(!h.tab().dirty());
    assert!(h.tab().view.word_ruler);
    let initial = handles(&mut h);
    assert_eq!(initial.len(), 3);
    let text = word_position(&mut h, "第一段", 0);
    assert!((text.x - initial[0].x).abs() < 1.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let drag = |h: &mut Harness, index: usize, dx: f32, cancel: bool| {
        let p = handles(h)[index];
        let end = p + vec2(dx, 0.);
        h.frame(vec![Event::PointerMoved(p), button(p, true)]);
        h.frame(vec![Event::PointerMoved(end)]);
        let marker = handles(h)[index];
        assert!((marker.x - end.x).abs() < 0.2, "{marker:?} / {end:?}");
        if cancel {
            h.key(Key::Escape, Modifiers::NONE);
        }
        h.frame(vec![button(end, false)]);
        h.idle();
    };
    drag(&mut h, 1, 38.4, true);
    assert!(!h.tab().dirty());
    assert_eq!(h.word().lines[0].indent, 0.);
    drag(&mut h, 1, 38.4, false);
    assert!(h.word().lines.iter().all(|p| p.indent == 30.));
    drag(&mut h, 0, -12.8, false);
    assert!(h.word().lines.iter().all(|p| p.first_indent() == -10.));
    let first_line = word_position(&mut h, "第一段", 0);
    assert!((first_line.x - text.x - 25.6).abs() < 0.2);
    drag(&mut h, 2, -25.6, false);
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        unreachable!()
    };
    assert!(
        saved
            .lines
            .iter()
            .all(|p| p.indent == 30. && p.first_indent() == -10. && p.right_indent() == 20.)
    );
    assert!(saved.lines[1].style_at(0).bold);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(
        h.word()
            .lines
            .iter()
            .all(|p| p.right_indent() == 0. && p.first_indent() == -10.)
    );
    h.click_label("第一段");
    h.app.tabs[0].view.zoom = 1.5;
    h.idle();
    h.frame(vec![
        Event::PointerMoved(pos2(300., 300.)),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(-42., 0.),
            modifiers: Modifiers::NONE,
        },
    ]);
    h.idle();
    let marker = handles(&mut h)[0];
    assert!((word_position(&mut h, "第一段", 0).x - marker.x).abs() < 1.);
    drag(&mut h, 0, 57.6, false);
    assert_eq!(h.word().lines[0].first_indent(), 20.);
    assert_eq!(h.word().lines[1].first_indent(), -10.);
}

#[test]
fn word_ruler_rejects_mixed_unsafe_selection_without_partial_changes() {
    let mut h = Harness::new();
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:r><w:t>普通段落</w:t></w:r></w:p>
        <w:p><w:pPr><w:ind w:leftChars="200"/></w:pPr><w:r><w:t>按字符缩进</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:numId w:val="999"/></w:numPr></w:pPr><w:r><w:t>未解析的列表</w:t></w:r></w:p>
        </w:body></w:document>"#;
    h.app.add(
        "受保护的缩进.docx".into(),
        None,
        Body::read(Kind::Word, sample::package(xml.into())).unwrap(),
    );
    h.app.tabs[0].view.word_ruler = true;
    h.idle();
    assert!(h.word().can_adjust_indents(0));
    assert!(!h.word().can_adjust_indents(1) && !h.word().can_adjust_indents(2));
    h.click_label("普通段落");
    h.key(Key::A, Modifiers::COMMAND);
    let start = pos2(
        word_position(&mut h, "普通段落", 0).x,
        h.painted("厘米", Rect::EVERYTHING).unwrap().y + 7.,
    );
    let end = start + vec2(40., 0.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(start), button(start, true)]);
    h.frame(vec![Event::PointerMoved(end), button(end, false)]);
    h.idle();
    assert!(!h.tab().dirty());
    assert!(h.word().lines.iter().all(|p| p.indent == 0.));
}

#[test]
fn word_shift_drag_across_pages_uses_display_time_and_stops_on_release_or_blur() {
    let mut h = Harness::new();
    h.size = vec2(940., 600.);
    let body = (0..24)
        .map(|n| {
            let page = if n == 8 {
                "<w:pPr><w:pageBreakBefore/></w:pPr>"
            } else {
                ""
            };
            format!("<w:p>{page}<w:r><w:t>段落{n}</w:t></w:r></w:p>")
        })
        .collect::<String>();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    h.app.add(
        "跨页拖选.docx".into(),
        None,
        Body::read(Kind::Word, sample::package(xml)).unwrap(),
    );
    h.app.tabs[0].view.zoom = 1.8;
    h.idle();
    let anchor = word_position(&mut h, "段落0", 1);
    let start = word_position(&mut h, "段落1", 0);
    h.click(anchor.x, anchor.y);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::SHIFT,
    };
    let frame = |h: &mut Harness, time: f64, focused, events| {
        let raw = FrameInput {
            screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
            time: Some(time),
            focused,
            events,
            modifiers: Modifiers::SHIFT,
            ..Default::default()
        };
        let scene = h.ctx.run(raw, |ctx| h.app.draw(ctx));
        scene
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Primitive::Quad { rect, fill, .. }
                    if *fill == PAPER && rect.height() > h.size.y =>
                {
                    Some((rect.top(), s.clip_rect))
                }
                _ => None,
            })
            .expect("visible page")
    };
    let (_, clip) = frame(
        &mut h,
        1.,
        true,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    let edge = pos2(anchor.x + 90., clip.bottom() + 28.);
    let mut now = 2.;
    frame(&mut h, now, true, vec![Event::PointerMoved(edge)]);
    now += 1. / 120.;
    let (a, _) = frame(&mut h, now, true, vec![]);
    let (b, _) = frame(&mut h, now, true, vec![]);
    let (c, _) = frame(&mut h, now, true, vec![]);
    // The GPUI host performs a second layout at the same time if the head
    // moved. One 120 Hz tick must advance once, half as far as a 60 Hz tick.
    assert!((a - b - 14.).abs() < 0.1 && b == c, "{a} -> {b} -> {c}");
    for _ in 0..100 {
        now += 1. / 60.;
        frame(&mut h, now, true, vec![]);
        if h.tab().view.index >= 10 {
            break;
        }
    }
    assert!(h.tab().view.index >= 10);
    let top = pos2(edge.x, clip.top() + 2.);
    frame(&mut h, now, true, vec![Event::PointerMoved(top)]);
    for _ in 0..150 {
        now += 1. / 60.;
        frame(&mut h, now, true, vec![]);
        if h.tab().view.index < 8 {
            break;
        }
    }
    assert!((1..8).contains(&h.tab().view.index));
    frame(&mut h, now, true, vec![button(top, false)]);
    let (stopped, _) = frame(&mut h, now + 0.1, true, vec![]);
    assert_eq!(stopped, frame(&mut h, now + 0.5, true, vec![]).0);
    h.frame(vec![Event::Copy]);
    assert!(h.copied.as_deref().unwrap().starts_with("落0\n段落1"));
    h.key(Key::Home, Modifiers::COMMAND);
    let start = word_position(&mut h, "段落0", 1);
    frame(
        &mut h,
        now + 1.,
        true,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    frame(&mut h, now + 1.1, true, vec![Event::PointerMoved(edge)]);
    let head = h.tab().view.index;
    let (paused, _) = frame(&mut h, now + 1.2, false, vec![]);
    frame(
        &mut h,
        now + 1.3,
        true,
        vec![Event::PointerMoved(top), button(top, false)],
    );
    assert_eq!(paused, frame(&mut h, now + 1.5, true, vec![]).0);
    assert_eq!(h.tab().view.index, head);
    assert!(!h.tab().dirty());
}

#[test]
fn word_multiclick_drag_and_copy_across_paragraphs_preserves_document() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("one two\nthree four\nfive six".into())]);
    h.idle();
    let changes = h.tab().states.len();
    let before = word_position(&mut h, "one two", 5);
    let middle = word_position(&mut h, "three four", 8);
    let after = word_position(&mut h, "five six", 2);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for (count, via, end, expected) in [
        (2, after, before, "two\nthree four"),
        (3, before, after, "three four\nfive six"),
        (2, before, middle, "four"),
        (3, after, middle, "three four"),
    ] {
        h.frame(vec![button(middle, true), Event::ClickCount(count)]);
        h.frame(vec![Event::PointerMoved(via)]);
        h.frame(vec![button(end, false)]);
        h.idle();
        h.copied = None;
        h.frame(vec![Event::Copy]);
        assert_eq!(h.copied.as_deref(), Some(expected));
    }
    assert_eq!(h.tab().states.len(), changes);
}

#[test]
fn word_paste_options_across_documents_preserve_history_and_ignore_stale_markers() {
    let mut h = Harness::new();
    h.size = vec2(850., 580.);
    let document = |body: &str| {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#
        );
        Body::read(Kind::Word, sample::package(xml)).unwrap()
    };
    let source = document(
        r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Georgia"/><w:b/><w:color w:val="9A1246"/></w:rPr><w:t>Alpha</w:t></w:r></w:p><w:p><w:r><w:rPr><w:i/></w:rPr><w:t>Beta</w:t></w:r></w:p>"#,
    );
    let target = document(
        r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Arial"/><w:color w:val="006552"/></w:rPr><w:t>Target</w:t></w:r></w:p>"#,
    );
    h.app.add("源文档.docx".into(), None, source);
    h.idle();
    h.click_label("Alpha");
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("Alpha\nBeta"));
    let marker = h.copy_marker.clone().unwrap();
    h.app.add("目标.docx".into(), None, target);
    h.idle();
    assert!(h.app.has_special_paste());
    for (label, source_format, emphasis) in [
        ("保留源格式", true, true),
        ("匹配目标格式", false, true),
        ("粘贴为纯文本", false, false),
    ] {
        h.click_label("Target");
        h.key(Key::A, Modifiers::COMMAND);
        h.right("Target");
        h.click_label("粘贴选项");
        h.click_label(label);
        h.frame(vec![Event::PasteWithOptions {
            text: "Alpha\nBeta".into(),
            marker: Some(marker.clone()),
            values_only: !source_format,
        }]);
        h.idle();
        assert_eq!(h.word().lines.len(), 2, "{label}");
        assert_eq!(h.tab().at, 1, "{label}");
        let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap()
        else {
            unreachable!()
        };
        for d in [h.word(), &saved] {
            let st = d.lines[0].style_at(0);
            assert_eq!(
                st.font,
                Some(if source_format { "Georgia" } else { "Arial" }),
                "{label}"
            );
            assert_eq!(
                st.color,
                if source_format { 0x9a1246 } else { 0x006552 },
                "{label}"
            );
            assert_eq!(st.bold, emphasis, "{label}");
            assert_eq!(d.lines[1].style_at(0).italic, emphasis, "{label}");
            assert_eq!(d.lines[1].text, "Beta");
        }
        h.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(h.word().lines[0].text, "Target");
        assert!(!h.tab().dirty());
    }
    h.click_label("Target");
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::PasteWithOptions {
        text: "External".into(),
        marker: Some("qingban-obsolete".into()),
        values_only: false,
    }]);
    assert_eq!(h.word().lines[0].text, "External");
    assert!(!h.word().lines[0].style_at(0).bold);
}

#[test]
fn word_outline_navigates_folded_sections_tracks_scroll_and_edits_only_safe_levels() {
    let paragraphs = (0..18).map(|i| {
        let page = if i > 0 { "<w:pageBreakBefore/>" } else { "" };
        format!(r#"<w:p><w:pPr>{page}<w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Part {i:02}</w:t></w:r></w:p>
            <w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Item {i:02}</w:t></w:r></w:p>
            <w:p><w:pPr><w:outlineLvl w:val="2"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="204466"/></w:rPr><w:t>Step {i:02}</w:t></w:r></w:p>
            <w:p><w:r><w:t>Body {i:02}</w:t></w:r></w:p>"#)
    }).collect::<String>();
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{paragraphs}
        <w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:fldSimple w:instr="DATE"><w:r><w:t>Field</w:t></w:r></w:fldSimple></w:p>
        <w:sectPr><w:pgSz w:w="7200" w:h="6800"/><w:pgMar w:top="400" w:right="400" w:left="400" w:bottom="400"/></w:sectPr></w:body></w:document>"#
    );
    let mut h = Harness::new();
    h.size = vec2(830., 555.);
    h.app.add(
        "章节.docx".into(),
        None,
        Body::read(Kind::Word, sample::package(xml)).unwrap(),
    );
    h.app.tabs[0].view.sidebar = true;
    h.idle();
    let rail = Rect::from_min_max(pos2(0., 95.), pos2(207., 520.));
    let body = Rect::from_min_max(pos2(217., 95.), pos2(830., 520.));
    assert!(h.painted("Step 00", rail).is_some());
    h.click_label("显示层级");
    h.click_label("全部折叠");
    assert!(h.painted("Item 00", rail).is_none());
    h.click_label("搜索标题");
    h.text("step 15");
    assert!(h.painted("Step 15", rail).is_some());
    assert!(h.painted("16", rail).is_some());
    h.key(Key::Enter, Modifiers::NONE);
    let target = 15 * 4 + 2;
    assert_eq!(h.tab().view.index, target);
    assert!(h.painted("Step 15", body).is_some());
    assert!(!h.tab().dirty());
    h.click_label("step 15");
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.painted("Part 15", rail).is_some());
    h.click_label("显示层级");
    h.click_label("显示到 2 级");
    let item = h.painted("Item 15", rail).unwrap();
    assert!(h.painted("Step 15", rail).is_none());
    h.click(32., item.y);
    let step = h.painted("Step 15", rail).unwrap();
    h.press(step, PointerButton::Secondary);
    h.click_label("提升一级");
    assert_eq!(h.word().lines[target].heading_level(), Some(2));
    let Body::Word(saved) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
        panic!()
    };
    assert_eq!(saved.lines[target].heading_level(), Some(2));
    assert_eq!(saved.lines[target].style_at(0).color, 0x204466);
    assert!(saved.lines[target].style_at(0).bold);
    assert!(!saved.can_adjust_heading(72)); // Contains a Word field.
    h.click_label("搜索标题");
    h.text("step");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[target].heading_level(), Some(2));
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.word().lines[target].heading_level(), Some(3));
    h.frame(vec![
        Event::PointerMoved(pos2(400., 262.)),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., 50_000.),
            modifiers: Modifiers::NONE,
        },
    ]);
    h.idle();
    assert!(h.painted("Part 00", rail).is_some());
    assert_eq!(h.tab().view.index, target); // No caret move on manual scrolling.
    assert!(!h.tab().dirty());
}

#[test]
fn word_mail_merge_inserts_at_caret_previews_rows_and_exports_independent_copies() -> Result<()> {
    fn wait(h: &mut Harness, label: &str) {
        let limit = Instant::now() + Duration::from_secs(8);
        while h.painted(label, Rect::EVERYTHING).is_none() {
            assert!(Instant::now() < limit, "没有出现「{label}」");
            h.frame(vec![]);
            std::thread::sleep(Duration::from_millis(4));
        }
        h.idle();
    }
    let work = tempfile::tempdir()?;
    let mut h = Harness::new();
    h.size = vec2(1510., 720.);
    h.app.add(
        "名册.csv".into(),
        None,
        Body::read(
            Kind::Csv,
            "姓名,部门\n王林,销售\n陈璐,研发\n".as_bytes().to_vec(),
        )?,
    );
    h.run(Command::New(Kind::Word));
    h.text("你好，");
    h.click_label("邮件合并");
    wait(&mut h, "选择已打开的工作表");
    assert!(h.app.blocked() && !h.app.can_close());
    h.click_label("选择已打开的工作表");
    h.click_label("名册.csv");
    wait(&mut h, "插入合并域");
    h.click_label("插入合并域");
    assert_eq!(h.word().lines[0].text, "你好，{{姓名}}");
    h.text("！来自{{部门}}");
    let text = h.word().lines[0].text.clone();
    assert_eq!(text, "你好，{{姓名}}！来自{{部门}}");
    h.click_label("邮件合并");
    h.size = vec2(830., 555.);
    wait(&mut h, "预览合并");
    let go = h.painted("预览合并", Rect::EVERYTHING).unwrap();
    assert!(go.y + 16. <= h.size.y && go.x < h.size.x);
    h.click_label("预览合并");
    wait(&mut h, "你好，王林！来自销售");
    h.click_label("下一条");
    wait(&mut h, "你好，陈璐！来自研发");
    h.click_label("生成 2 份…");
    let done = h
        .app
        .take_panel()
        .unwrap()
        .select_folder(work.path().into());
    h.app.complete_panel(&h.ctx, done);
    wait(&mut h, "已生成并校验 2 份 DOCX");
    h.click_label("完成");
    assert_eq!(text, h.word().lines[0].text);
    assert!(!h.app.blocked());
    let folder = std::fs::read_dir(work.path())?.next().unwrap()?.path();
    let Body::Word(doc) = Body::open(&folder.join("003.docx"))? else {
        panic!()
    };
    assert_eq!(doc.lines[0].text, "你好，陈璐！来自研发");
    Ok(())
}

#[test]
fn word_paragraph_alignment_and_adaptive_menus_keep_all_commands_reachable() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Word));
    h.frame(vec![Event::Paste("第一行\n第二行".into())]);
    h.key(Key::A, Modifiers::COMMAND);
    for (width, mode, align) in [
        (830., "两端对齐", Justify::Left),
        (1180., "居中", Justify::Center),
        (1310., "右对齐", Justify::Right),
        (1510., "左对齐", Justify::Left),
    ] {
        h.size = vec2(width, 555.);
        h.idle();
        for name in ["插入", "段落", "页面", "表格", "审阅"] {
            assert!(
                h.painted(name, Rect::EVERYTHING).is_some(),
                "{width} {name}"
            );
        }
        h.click_label("段落");
        h.click_label(mode);
        h.key(Key::Escape, Modifiers::NONE);
        let Body::Word(doc) = Body::read(Kind::Word, h.tab().body.bytes().unwrap()).unwrap() else {
            unreachable!()
        };
        for p in &doc.lines {
            assert_eq!(p.style.align, align, "{width} {mode}");
            assert_eq!(p.justified(), mode == "两端对齐");
        }
    }
}
