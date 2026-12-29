use super::*;

fn edit(s: &str, keycode: Key, shift: bool) -> (String, bool) {
    let (left, right) = s.split_once('|').unwrap();
    let at = left.chars().count();
    let mut text = [left, right].concat();
    let result = key(&mut text, at, at, keycode, shift);
    let (a, c, changed) = result.unwrap_or((at, at, false));
    assert_eq!(changed, text != [left, right].concat());
    assert_eq!(a, c);
    assert!(c <= text.chars().count());
    let at = bytes(&text, c, c).start;
    text.insert(at, '|');
    (text, result.is_some())
}

#[test]
fn continue_and_exit_containers() {
    for (input, expected) in [
        ("清单\n- 条目|", "清单\n- 条目\n- |"),
        ("  * 子项|拆分", "  * 子项\n  * |拆分"),
        ("+ [x] 完成|", "+ [x] 完成\n+ [ ] |"),
        (">  09) [X] 中文|", ">  09) [X] 中文\n>  10) [ ] |"),
        ("9. 九|", "9. 九\n10. |"),
        ("- [ ] |", "|"),
        ("> - [ ] |", "> |"),
        ("> > 外文|", "> > 外文\n> > |"),
        ("> > |", "> |"),
        ("> |", "|"),
    ] {
        assert_eq!(edit(input, Key::Enter, false), (expected.to_owned(), true));
    }
    for input in [
        "说明|",
        "---|",
        "- - -|",
        "2026.12.29|",
        "a) 文本|",
        "1.编号|",
    ] {
        assert!(!edit(input, Key::Enter, false).1);
    }
}

#[test]
fn special_keys_respect_markdown_context() {
    let enter = |s| edit(s, Key::Enter, true).0;
    assert_eq!(enter("前文|后文"), "前文  \n|后文");
    assert_eq!(enter("前文  |"), "前文  \n|");
    assert_eq!(enter("> - 内容|"), "> - 内容  \n>   |");
    assert_eq!(edit("- |保留正文", Key::Backspace, false).0, "|保留正文");
    assert!(!edit("- 正文|", Key::Backspace, false).1);
    assert!(!edit("~~~\n- |\n~~~", Key::Backspace, false).1);
    assert_eq!(
        edit("```sh\n  - x|\n```", Key::Enter, false).0,
        "```sh\n  - x\n  |\n```"
    );
    assert_eq!(enter("~~~~\n~~~\n1. 代码|"), "~~~~\n~~~\n1. 代码\n|");
    assert_eq!(
        edit("~~~\n~~~\n- x|", Key::Enter, false).0,
        "~~~\n~~~\n- x\n- |"
    );
}

#[test]
fn indent_preserves_selection_and_excludes_next_line() {
    let mut text = String::from(" - A\n> - 💡\n>段落\n末行");
    let old = text.clone();
    let n = text.chars().count() - 2;
    let sel = key(&mut text, n, 0, Key::Tab, false).unwrap();
    assert_eq!(text, "   - A\n>   - 💡\n>  段落\n末行");
    assert_eq!(sel, (n + 6, 2, true));
    assert_eq!(
        key(&mut text, sel.0, sel.1, Key::Tab, true),
        Some((n, 0, true))
    );
    assert_eq!(text, old);
    assert_eq!(edit("- 单项|", Key::Tab, false).0, "  - 单项|");
    assert_eq!(edit("  - 单项|", Key::Tab, true).0, "- 单项|");
    assert_eq!(edit("前|后", Key::Tab, false).0, "前  |后");
    let mut flush = String::from("段落");
    assert_eq!(key(&mut flush, 2, 0, Key::Tab, true), Some((2, 0, false)));
}

#[test]
fn balanced_emphasis_keeps_unicode_and_direction() {
    let mut s = String::from("前 中文💡 后");
    let sel = wrap(&mut s, 5, 2, "**", "**", "文字");
    assert_eq!(s, "前 **中文💡** 后");
    assert_eq!(sel, (7, 4));
    let sel = wrap(&mut s, sel.0, sel.1, "*", "*", "文字");
    assert_eq!(s, "前 ***中文💡*** 后");
    let sel = wrap(&mut s, sel.0, sel.1, "*", "*", "文字");
    assert_eq!(s, "前 **中文💡** 后");
    assert_eq!(wrap(&mut s, sel.0, sel.1, "**", "**", "文字"), (5, 2));
    assert_eq!(s, "前 中文💡 后");
    let mut s = String::from("**前** 和 **后**");
    let end = s.len();
    assert_eq!(unmark(&mut s, 0..end, "**", false), None);
    assert_eq!(s, "**前** 和 **后**");
}

#[test]
fn templates_and_embedded_code_ticks_preserve_original_text() {
    let mut s = String::from("前后");
    let selected = wrap(&mut s, 1, 1, "\n~~~\n", "\n~~~\n", "代码");
    assert_eq!(s, "前\n~~~\n代码\n~~~\n后");
    assert_eq!(selected, (6, 8));
    let mut s = String::from("x`y`");
    let sel = wrap(&mut s, 0, 4, "`", "`", "代码");
    assert_eq!(s, "`` x`y` ``");
    assert_eq!(wrap(&mut s, sel.0, sel.1, "`", "`", "代码"), (0, 4));
    assert_eq!(s, "x`y`");
}

#[test]
fn keep_quoted_fence_and_line_boundaries() {
    assert_eq!(
        edit("> ~~~\n> - 项|\n> ~~~", Key::Enter, false).0,
        "> ~~~\n> - 项\n> |\n> ~~~"
    );
    let mut code = String::from("首\n甲\n~~~\n尾");
    let sel = wrap(&mut code, 8, 2, "\n~~~\n", "\n~~~\n", "代码");
    assert_eq!(code, "首\n~~~~\n甲\n~~~\n~~~~\n尾");
    assert_eq!(&code[bytes(&code, sel.0, sel.1)], "甲\n~~~");
    let mut tasks = String::from("首\n甲\n乙\n尾");
    let sel = wrap(&mut tasks, 2, 6, "- [ ] ", "", "待办事项");
    assert_eq!(tasks, "首\n- [ ] 甲\n- [ ] 乙\n尾");
    assert_eq!(&tasks[bytes(&tasks, sel.0, sel.1)], "甲\n- [ ] 乙");
}
