//! Number formats are view styles. Applying one must not round the stored
//! number, replace a formula, or turn existing identifiers into numbers.
use super::*;
use qingban::office::sheet::{Format, NumberStyle};

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Preset(NumberStyle),
    Places(bool),
}

const PRESETS: [(NumberStyle, &str, &str); 8] = [
    (NumberStyle::General, "常规", "1234.5"),
    (NumberStyle::Number, "数值", "1234.50"),
    (NumberStyle::Grouped, "千分位", "1,234.50"),
    (NumberStyle::Currency, "金额", "¥1,234.50"),
    (NumberStyle::Percent, "百分比", "12.50%"),
    (NumberStyle::Date, "日期", "2026-01-01"),
    (NumberStyle::DateTime, "日期时间", "01-01 12:30"),
    (NumberStyle::Text, "文本", "001234"),
];

pub(super) fn menu(u: &mut Pane, fmt: Format) -> Option<Choice> {
    let mut selected = None;
    for (kind, title, example) in PRESETS {
        let (r, hit) = u.allocate_exact_size(vec2(170., 27.), Interaction::click());
        let active = kind == fmt.number_style();
        if hit.hovered() || active {
            u.painter()
                .rect_filled(r, 4, if active { MINT } else { HOVER });
        }
        hit.on_hover_cursor(Cursor::PointingHand);
        if kind == NumberStyle::Text {
            hit.on_hover_text("后续输入将按文本保留，已有公式和数字不转换");
        }
        label(
            u.painter(),
            r.left_center() + vec2(9., 0.),
            Align2::LEFT_CENTER,
            title,
            font(13.5),
            if active { GREEN } else { INK },
        );
        label(
            u.painter(),
            r.right_center() - vec2(8., 0.),
            Align2::RIGHT_CENTER,
            example,
            font(12.),
            SUB,
        );
        if hit.clicked() {
            selected = Some(Choice::Preset(kind));
            u.close();
        }
    }
    u.separator();
    let places = fmt.decimal_places();
    let general = fmt.number_style() == NumberStyle::General;
    for (name, more, enabled) in [
        (
            "增加小数位",
            true,
            general || places.is_some_and(|n| n < 15),
        ),
        (
            "减少小数位",
            false,
            general || places.is_some_and(|n| n > 0),
        ),
    ] {
        if menus::item(u, name, "", enabled) {
            selected = Some(Choice::Places(more));
        }
    }
    selected
}

pub(super) fn apply(v: &mut View, sheet: &mut Sheet, choice: Choice) {
    each(v, sheet, move |s, at| {
        let mut f = s.style(at);
        match choice {
            Choice::Preset(kind) => f.set_number_style(kind),
            Choice::Places(more) => {
                let n = f.decimal_places().unwrap_or_else(|| {
                    let input = s.input(at);
                    input
                        .split_once('.')
                        .filter(|_| input.parse::<f64>().is_ok())
                        .map_or(0, |(_, tail)| {
                            tail.bytes().take_while(u8::is_ascii_digit).count().min(15)
                        })
                });
                f.set_decimal_places(if more { n + 1 } else { n.saturating_sub(1) });
            }
        }
        s.set_style(at, f)
    })
}
