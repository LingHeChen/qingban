use super::*;
use qingban::office::sheet::Accent;

fn select(h: &mut Harness, range: &str) {
    let i = h.app.current.unwrap();
    h.app.tabs[i].view.grid.select_addresses(range).unwrap();
    h.idle();
}
fn menu(h: &mut Harness) {
    h.click_label("格式");
    h.click_label("条件格式");
}
fn fills(h: &mut Harness, color: Ink) -> usize {
    h.rendered().shapes.iter().filter(|item| matches!(&item.shape,Primitive::Quad {fill,rect,..} if *fill==color && rect.width()>5.)).count()
}

#[test]
fn conditional_threshold_redraws_on_edit_and_undo_reopens() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste("4\n6\n9".into())]);
    select(&mut h, "A1:A3");
    menu(&mut h);
    h.click_label("输入阈值");
    h.text("5");
    h.click_label("应用到选区");
    let red = rgb(Accent::Red.colors().0);
    assert_eq!(fills(&mut h, red), 2);
    assert_eq!(h.sheet().style((1, 0)).fill, None);
    let Body::Sheet(reopened) = Body::read(Kind::Sheet, h.tab().body.bytes().unwrap()).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        reopened.sheets[0].condition_label((0, 0)).as_deref(),
        Some("大于 5")
    );
    select(&mut h, "A1");
    h.frame(vec![Event::Paste("10".into())]);
    h.idle();
    assert_eq!(fills(&mut h, red), 3);
    menu(&mut h);
    h.click_label("清除选区规则");
    assert_eq!(fills(&mut h, red), 2);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(fills(&mut h, red), 3);
    assert_eq!(h.sheet().input((0, 0)), "10");
}

#[test]
fn conditional_bars_and_duplicates_refresh_after_edit() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    h.frame(vec![Event::Paste("10\n10\n20".into())]);
    select(&mut h, "A1:A3");
    let wait = |h: &mut Harness, color, n| {
        for _ in 0..80 {
            if fills(h, color) == n {
                return;
            }
            h.idle();
            std::thread::yield_now();
        }
        assert_eq!(fills(h, color), n);
    };
    menu(&mut h);
    h.click_label("重复值");
    h.click_label("应用到选区");
    wait(&mut h, rgb(Accent::Red.colors().0), 2);
    select(&mut h, "A3");
    h.frame(vec![Event::Paste("10".into())]);
    h.idle();
    wait(&mut h, rgb(Accent::Red.colors().0), 3);
    select(&mut h, "A1:A3");
    menu(&mut h);
    h.click_label("数据条");
    h.click_label("应用到选区");
    wait(&mut h, rgb(Accent::Red.colors().2).fade(0.44), 3);
    assert_eq!(fills(&mut h, rgb(Accent::Red.colors().0)), 0);
}
