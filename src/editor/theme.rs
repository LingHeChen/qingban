use super::*;
pub const fn pair(light: u32, dark: u32) -> Ink {
    Ink::pair(light, dark)
}
pub const INK: Ink = pair(0x20292c, 0xeff4f4);
pub const TEXT: Ink = pair(0x3e484c, 0xd8e1e2);
pub const SUB: Ink = pair(0x717c82, 0xa5b3b8);
pub const LIGHT: Ink = pair(0xa0a9ae, 0x86969c);
pub const LINE: Ink = pair(0xe4e8ea, 0x394347);
pub const WORK: Ink = pair(0xf2f4f5, 0x14181b);
pub const PALE: Ink = pair(0xf7f9fa, 0x191e21);
pub const HOVER: Ink = pair(0xeff2f3, 0x2d363a);
pub const GREEN: Ink = pair(0x087a68, 0x66d9bc);
pub const MINT: Ink = pair(0xe3f4ef, 0x183f38);
pub const RED: Ink = pair(0xc7423b, 0xff938c);
pub const WHITE: Ink = Ink::PANEL;
pub const PAPER: Ink = Ink::WHITE;
pub const CLEAR: Ink = Ink::TRANSPARENT;
pub const fn rgb(n: u32) -> Ink {
    Ink::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
pub fn accent(k: Kind) -> (Ink, Ink) {
    match k {
        Kind::Word => (pair(0x3971db, 0x8abbff), rgb(0xeef4ff)),
        Kind::Sheet => (pair(0x14835e, 0x77d9ad), rgb(0xe9f7ef)),
        Kind::Slides => (pair(0xd56a32, 0xffab76), rgb(0xfff2e7)),
        Kind::Pdf => (pair(0xcf4d50, 0xff8d98), rgb(0xfdeff0)),
        Kind::Markdown => (pair(0x6062ad, 0xb8aaff), rgb(0xf1f1fc)),
        Kind::Csv => (pair(0x237c92, 0x76cadd), rgb(0xe9f6fa)),
    }
}
pub fn font(size: f32) -> Typeface {
    Typeface::proportional(size)
}
pub fn heavy(size: f32) -> Typeface {
    Typeface::bold(size)
}
pub fn label(p: &Brush, pt: Location, anchor: Align2, s: impl ToString, f: Typeface, col: Ink) {
    p.text(pt, anchor, s, f, col);
}
pub fn line(p: &Brush, a: Location, b: Location, col: Ink) {
    p.line_segment([a, b], Stroke::new(1.0_f32, col));
}
pub fn frame(p: &Brush, r: Rect, rad: u8, bg: Ink, border: Ink) {
    p.rect(r, rad, bg, Stroke::new(1.0_f32, border), StrokeKind::Inside);
}
pub fn sub(ui: &mut Pane, r: Rect, salt: impl std::hash::Hash) -> Pane {
    let mut child = ui.child(ui.id().with(salt), r, Layout::top_down(Align::Min));
    child.set_clip_rect(ui.clip_rect().intersect(r));
    child
}
pub fn strip(ui: &mut Pane, r: Rect, salt: impl std::hash::Hash) -> Pane {
    let mut u = ui.child(ui.id().with(salt), r, Layout::left_to_right(Align::Center));
    u.set_clip_rect(r.intersect(ui.clip_rect()));
    u.spacing_mut().item_spacing.x = 3.;
    u
}
pub fn hit(ui: &mut Pane, r: Rect, id: impl std::hash::Hash) -> Hit {
    ui.interact(r, ui.id().with(id), Interaction::click())
        .on_hover_cursor(Cursor::PointingHand)
}
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Print,
    Folder,
    Home,
    Save,
    SaveAs,
    Export,
    Search,
    Plus,
    Minus,
    Close,
    Undo,
    Redo,
    Star,
    Clock,
    Book,
    Key,
    Info,
    Left,
    Right,
    Up,
    Down,
    More,
    Trash,
    Duplicate,
    Image,
    Text,
    PlaySolid,
    Pause,
    Stop,
    Volume,
    Muted,
    Repeat,
    Rotate,
    Panel,
    Note,
    Merge,
    Extract,
    Fit,
    AlignL,
    AlignC,
    AlignR,
    AlignJ,
    Wrap,
    Bold,
    Italic,
    Under,
    Paint,
    Copy,
    Check,
    Expand,
    Filter,
    Grid,
    Link,
}
pub fn icon(p: &Brush, id: Icon, r: Rect, col: Ink) {
    let sc = r.width() / 24.;
    let pt = |x: f32, y: f32| r.min + vec2(x, y) * sc;
    let s = Stroke::new((1.78 * sc).max(1.18), col);
    let path = |pts: &[(i32, i32)]| {
        p.add(Primitive::line(
            pts.iter().map(|&(x, y)| pt(x as f32, y as f32)).collect(),
            s,
        ));
    };
    let rect = |x: f32, y: f32, w: f32, h: f32| {
        p.rect_stroke(
            Rect::from_min_size(pt(x, y), vec2(w, h) * sc),
            1.4,
            s,
            StrokeKind::Middle,
        );
    };
    let circle = |x: f32, y: f32, a: f32| {
        p.circle_stroke(pt(x, y), a * sc, s);
    };
    use Icon::*;
    match id {
        Print => {
            path(&[(6, 9), (6, 3), (18, 3), (18, 9)]);
            path(&[(6, 17), (2, 17), (2, 9), (22, 9), (22, 17), (18, 17)]);
            rect(6., 14., 12., 7.);
            path(&[(17, 12), (19, 12)])
        }
        Home => {
            path(&[(2, 11), (12, 3), (22, 11)]);
            path(&[
                (5, 9),
                (5, 21),
                (10, 21),
                (10, 14),
                (14, 14),
                (14, 21),
                (19, 21),
                (19, 9),
            ])
        }
        Folder => {
            path(&[
                (3, 19),
                (2, 5),
                (9, 5),
                (11, 8),
                (21, 8),
                (21, 11),
                (6, 11),
                (3, 19),
                (20, 19),
                (22, 11),
                (20, 11),
            ]);
        }
        Save | SaveAs => {
            path(&[(4, 3), (17, 3), (21, 7), (21, 21), (3, 21), (3, 3), (4, 3)]);
            path(&[(8, 3), (8, 9), (16, 9), (16, 3)]);
            if id == Save {
                path(&[(7, 21), (7, 14), (17, 14), (17, 21)])
            } else {
                path(&[(9, 16), (15, 16)]);
                path(&[(12, 13), (12, 19)])
            }
        }
        Export => {
            path(&[(6, 9), (3, 9), (3, 21), (21, 21), (21, 9), (18, 9)]);
            path(&[(12, 15), (12, 2)]);
            path(&[(6, 8), (12, 2), (18, 8)])
        }
        Search => {
            circle(10.5, 10.5, 7.);
            path(&[(16, 16), (22, 22)])
        }
        Plus => {
            path(&[(4, 12), (20, 12)]);
            path(&[(12, 4), (12, 20)])
        }
        Minus => path(&[(4, 12), (20, 12)]),
        Close => {
            path(&[(5, 5), (19, 19)]);
            path(&[(19, 5), (5, 19)])
        }
        Undo | Redo => {
            let f = |x| if id == Undo { x } else { 24 - x };
            path(&[(f(9), 4), (f(3), 10), (f(9), 16)]);
            let mut curve = vec![pt(f(3) as f32, 10.)];
            for j in 0..=16 {
                let rad = (j as f32 / 16. - 1.) * 1.57;
                curve.push(pt(
                    f(13) as f32 + if id == Undo { 1. } else { -1. } * rad.cos() * 8.,
                    18. + rad.sin() * 8.,
                ))
            }
            p.add(Primitive::line(curve, s));
        }
        Star => {
            let pts = (0..=10)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 5. - 0.5);
                    pt(12., 12.) + vec2(a.cos(), a.sin()) * sc * if i % 2 == 0 { 10. } else { 5.2 }
                })
                .collect();
            p.add(Primitive::line(pts, s));
        }
        Clock => {
            circle(12., 12., 9.);
            path(&[(12, 6), (12, 12), (16, 15)])
        }
        Book => path(&[
            (12, 6),
            (9, 4),
            (2, 4),
            (2, 19),
            (9, 19),
            (12, 21),
            (15, 19),
            (22, 19),
            (22, 4),
            (15, 4),
            (12, 6),
            (12, 21),
        ]),
        Key => {
            rect(1., 5., 22., 14.);
            for x in [5., 9.7, 14.4, 19.] {
                for y in [9., 12.] {
                    p.circle_filled(pt(x, y), sc, col);
                }
            }
            path(&[(7, 16), (17, 16)])
        }
        Info => {
            circle(12., 12., 9.);
            path(&[(12, 11), (12, 17)]);
            p.circle_filled(pt(12., 7.5), sc * 1.2, col);
        }
        Left => path(&[(15, 5), (8, 12), (15, 19)]),
        Right => path(&[(9, 5), (16, 12), (9, 19)]),
        Up => path(&[(5, 15), (12, 8), (19, 15)]),
        Down => path(&[(5, 9), (12, 16), (19, 9)]),
        More => {
            for x in [5., 12., 19.] {
                p.circle_filled(pt(x, 12.), sc * 1.55, col);
            }
        }
        Trash => {
            path(&[(2, 6), (22, 6)]);
            path(&[(9, 6), (9, 3), (15, 3), (15, 6)]);
            path(&[(5, 7), (6, 21), (18, 21), (19, 7)]);
            path(&[(10, 10), (10, 18)]);
            path(&[(14, 10), (14, 18)])
        }
        Duplicate | Copy => {
            rect(8., 8., 13., 13.);
            path(&[(4, 16), (3, 16), (3, 3), (16, 3), (16, 5)])
        }
        Image => {
            rect(3., 3., 18., 18.);
            circle(8., 8., 1.6);
            path(&[(4, 18), (10, 12), (13, 15), (17, 11), (21, 15)])
        }
        Text => {
            path(&[(4, 8), (4, 4), (20, 4), (20, 8)]);
            path(&[(12, 4), (12, 20)]);
            path(&[(8, 20), (16, 20)])
        }
        PlaySolid => {
            p.add(Primitive::convex_polygon(
                vec![pt(6., 3.), pt(21., 12.), pt(6., 21.)],
                col,
                Stroke::NONE,
            ));
        }
        Pause => {
            for x in [5., 14.] {
                p.rect_filled(Rect::from_min_size(pt(x, 4.), vec2(5., 16.) * sc), 1., col);
            }
        }
        Stop => {
            p.rect_filled(
                Rect::from_min_size(pt(4., 4.), vec2(16., 16.) * sc),
                2.,
                col,
            );
        }
        Volume | Muted => {
            path(&[(3, 9), (7, 9), (12, 5), (12, 19), (7, 15), (3, 15), (3, 9)]);
            if id == Muted {
                path(&[(16, 10), (21, 15)]);
                path(&[(21, 10), (16, 15)]);
            } else {
                for radius in [5., 9.] {
                    let pts = (-6..=6)
                        .map(|j| {
                            let a = j as f32 * 0.126;
                            pt(12., 12.) + vec2(a.cos(), a.sin()) * radius * sc
                        })
                        .collect();
                    p.add(Primitive::line(pts, s));
                }
            }
        }
        Repeat => {
            path(&[(3, 11), (3, 9), (4, 7), (6, 6), (20, 6)]);
            path(&[(16, 2), (20, 6), (16, 10)]);
            path(&[(21, 13), (21, 15), (20, 17), (18, 18), (4, 18)]);
            path(&[(8, 14), (4, 18), (8, 22)]);
        }
        Rotate => {
            let pts = (0..=38)
                .map(|i| {
                    let a = i as f32 * 0.134;
                    pt(12., 13.) + vec2(a.cos(), a.sin()) * 8.3 * sc
                })
                .collect();
            p.add(Primitive::line(pts, s));
            path(&[(14, 1), (18, 6), (12, 9)])
        }
        Panel => {
            rect(2., 4., 20., 16.);
            path(&[(9, 4), (9, 20)])
        }
        Note => path(&[
            (3, 3),
            (21, 3),
            (21, 14),
            (14, 21),
            (3, 21),
            (3, 3),
            (3, 4),
            (3, 21),
            (14, 21),
            (14, 14),
            (21, 14),
        ]),
        Merge => {
            rect(3., 2., 13., 16.);
            rect(8., 7., 13., 15.);
            path(&[(11, 13), (18, 13)]);
            path(&[(14, 10), (14, 17)])
        }
        Extract => {
            rect(3., 3., 14., 18.);
            path(&[(11, 12), (22, 12)]);
            path(&[(18, 8), (22, 12), (18, 16)])
        }
        Fit => {
            rect(4., 3., 16., 18.);
            path(&[(7, 12), (17, 12)]);
            path(&[(10, 9), (7, 12), (10, 15)]);
            path(&[(14, 9), (17, 12), (14, 15)])
        }
        Wrap => {
            path(&[(3, 5), (21, 5)]);
            path(&[(3, 11), (18, 11), (21, 13), (21, 16), (18, 18), (11, 18)]);
            path(&[(14, 15), (11, 18), (14, 21)]);
            path(&[(3, 18), (8, 18)]);
        }
        AlignL | AlignC | AlignR | AlignJ => {
            for (i, y) in [5, 10, 15, 20].iter().enumerate() {
                let w = if i % 2 == 0 || id == AlignJ { 18 } else { 12 };
                let x = if id == AlignL {
                    3
                } else if id == AlignC {
                    12 - w / 2
                } else {
                    21 - w
                };
                path(&[(x, *y), (x + w, *y)]);
            }
        }
        Bold => label(
            p,
            r.center(),
            Align2::CENTER_CENTER,
            "B",
            heavy(21. * sc),
            col,
        ),
        Italic => {
            path(&[(10, 4), (19, 4)]);
            path(&[(5, 20), (14, 20)]);
            path(&[(15, 4), (9, 20)])
        }
        Under => {
            label(
                p,
                pt(12., 10.),
                Align2::CENTER_CENTER,
                "U",
                font(19. * sc),
                col,
            );
            path(&[(4, 21), (20, 21)])
        }
        Paint => {
            path(&[(4, 19), (12, 3), (20, 19)]);
            path(&[(7, 14), (17, 14)]);
            path(&[(3, 22), (21, 22)])
        }
        Check => path(&[(3, 12), (9, 18), (21, 5)]),
        Expand => {
            path(&[(3, 10), (3, 3), (10, 3)]);
            path(&[(14, 3), (21, 3), (21, 10)]);
            path(&[(3, 14), (3, 21), (10, 21)]);
            path(&[(14, 21), (21, 21), (21, 14)])
        }
        Filter => path(&[
            (3, 4),
            (21, 4),
            (14, 12),
            (14, 18),
            (10, 20),
            (10, 12),
            (3, 4),
        ]),
        Grid => {
            rect(3., 3., 18., 18.);
            path(&[(3, 9), (21, 9)]);
            path(&[(3, 15), (21, 15)]);
            path(&[(10, 3), (10, 21)])
        }
        Link => {
            path(&[(6, 18), (19, 5), (10, 5)]);
            path(&[(19, 5), (19, 14)])
        }
    }
}
pub fn on_center(p: &Brush, id: Icon, pt: Location, size: f32, col: Ink) {
    icon(p, id, Rect::from_center_size(pt, Delta::splat(size)), col)
}
pub fn shortcut(s: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(windows) && s.contains(['⌘', '⇧']) {
        s.replace("⇧ ⌘ ", "Ctrl+Shift+")
            .replace("⌥ ⌘ ", "Ctrl+Alt+")
            .replace("⇧⌘", "Ctrl+Shift+")
            .replace("⌘ ", "Ctrl+")
            .replace('⌘', "Ctrl+")
            .replace("⇧ ", "Shift+")
            .replace('−', "-")
            .into()
    } else {
        s.into()
    }
}
pub fn button(ui: &mut Pane, id: Icon, tip: &str, selected: bool, enabled: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(
        vec2(30., 30.),
        if enabled {
            Interaction::click()
        } else {
            Interaction::hover()
        },
    );
    let over = resp.hovered() && enabled;
    let p = ui.painter();
    if selected || over {
        p.rect_filled(r, 5, if selected { MINT } else { HOVER });
    }
    on_center(
        p,
        id,
        r.center(),
        18.,
        if !enabled {
            pair(0xc1c8cb, 0x59686d)
        } else if selected {
            GREEN
        } else {
            TEXT
        },
    );
    if over {
        ui.ctx().set_cursor_icon(Cursor::PointingHand)
    }
    resp.on_hover_text(shortcut(tip)).clicked() && enabled
}
pub fn tool(ui: &mut Pane, id: Icon, tip: &str) -> bool {
    button(ui, id, tip, false, true)
}
pub fn sep(ui: &mut Pane) {
    let (r, _) = ui.allocate_exact_size(vec2(13., 20.), Interaction::hover());
    line(ui.painter(), r.center_top(), r.center_bottom(), LINE);
}
pub fn action(ui: &mut Pane, icon: Option<Icon>, text: &str, primary: bool) -> bool {
    let g = ui.painter().layout_no_wrap(text.into(), font(13.5), WHITE);
    let (r, resp) = ui.allocate_exact_size(
        vec2(g.size().x + if icon.is_some() { 43. } else { 23. }, 31.),
        Interaction::click(),
    );
    let hovered = resp.hovered();
    let (bg, fg) = if primary {
        (
            if hovered {
                pair(0x006654, 0x8ae6cd)
            } else {
                GREEN
            },
            WHITE,
        )
    } else {
        (if hovered { HOVER } else { WHITE }, TEXT)
    };
    frame(ui.painter(), r, 6, bg, if primary { CLEAR } else { LINE });
    if let Some(id) = icon {
        on_center(ui.painter(), id, r.left_center() + vec2(18., 0.), 16., fg)
    }
    label(
        ui.painter(),
        r.center() + vec2(if icon.is_some() { 10. } else { 0. }, 0.),
        Align2::CENTER_CENTER,
        text,
        font(13.5),
        fg,
    );
    resp.on_hover_cursor(Cursor::PointingHand).clicked()
}
pub fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.into()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}
