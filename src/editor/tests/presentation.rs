use super::*;
use qingban::office::{Package, slides::*};
use std::sync::Arc;

fn object(id: u32, x: f32) -> Shape {
    let mut o = Shape::textbox(x, 48., 112., 48., "标题");
    o.fill = Some(0xcc5733);
    Arc::make_mut(&mut o.design).id = id;
    o
}
fn effect(target: u32, change: Change) -> Effect {
    Effect {
        target,
        paragraphs: None,
        phase: Phase::Enter,
        change,
        delay: 0.,
        duration: 1.,
        reverse: false,
        repeats: 1.,
        accel: 0.,
        decel: 0.,
        reset: false,
    }
}
fn step(effects: Vec<Effect>) -> Step {
    let duration = effects.iter().map(Effect::end).fold(0., f64::max);
    Step { effects, duration }
}
fn scene(items: Vec<Slide>) -> Harness {
    start_show(items, false)
}
fn start_show(items: Vec<Slide>, windowed: bool) -> Harness {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let t = &mut h.app.tabs[h.app.current.unwrap()];
    let Body::Slides(deck) = &mut t.body else {
        unreachable!()
    };
    deck.slides = items;
    deck.width = 800.;
    deck.height = 450.;
    // Geometry tests use an 800 × 450 slide viewport. In windowed mode the
    // Windows caption occupies additional space above that viewport.
    h.size = vec2(800., 450.);
    if windowed && cfg!(windows) {
        h.size.y += workspace::TAB_HEIGHT;
    }
    h.idle();
    h.key(
        Key::F5,
        if windowed {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        },
    );
    assert!(h.app.presenting());
    assert_eq!(h.fullscreen, !windowed);
    h
}

fn frame(h: &mut Harness, time: f64, key: Option<Key>) -> Vec<Draw> {
    let events = key
        .into_iter()
        .flat_map(|key| {
            [true, false].map(move |pressed| Event::Key {
                key,
                pressed,
                modifiers: Modifiers::NONE,
            })
        })
        .collect();
    h.draw_frame(FrameInput {
        events,
        time: Some(time),
        screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
        ..Default::default()
    })
}
fn paint(h: &mut Harness, time: f64) -> Vec<Draw> {
    frame(h, time, None)
}
fn colors(draws: &[Draw], color: u32) -> Vec<(Rect, f32)> {
    draws
        .iter()
        .filter_map(|d| match d.shape {
            Primitive::Quad { rect, fill, .. } if fill == rgb(color) => Some((rect, d.opacity)),
            _ => None,
        })
        .collect()
}
fn click(h: &mut Harness, time: f64, key: Key) {
    frame(h, time, Some(key));
}

#[test]
fn simultaneous_objects_finish_on_click_then_step_back_without_page_turn() {
    let mut page = Slide::blank();
    page.shapes = vec![object(2, 25.), object(3, 225.)];
    let a = &mut Arc::make_mut(&mut page.scene).animation;
    let mut out = effect(2, Change::Fade);
    out.phase = Phase::Exit;
    a.steps = vec![
        Step::default(),
        step(vec![
            effect(2, Change::Fade),
            effect(3, Change::Fly(Direction::Left)),
        ]),
        step(vec![out]),
    ];
    let mut h = scene(vec![page, Slide::blank()]);
    assert!(colors(&paint(&mut h, 1.), 0xcc5733).is_empty());
    click(&mut h, 2., Key::ArrowRight);
    let half = colors(&paint(&mut h, 2.5), 0xcc5733);
    assert_eq!(half.len(), 2);
    assert!((half[0].1 - 0.5).abs() < 0.002);
    assert!((half[1].0.left() - 56.5).abs() < 0.1);
    click(&mut h, 2.6, Key::Space);
    assert_eq!(colors(&paint(&mut h, 2.61), 0xcc5733)[0].1, 1.);
    click(&mut h, 3., Key::Enter);
    assert_eq!(colors(&paint(&mut h, 4.1), 0xcc5733).len(), 1);
    click(&mut h, 5., Key::ArrowLeft);
    assert_eq!(colors(&paint(&mut h, 5.1), 0xcc5733).len(), 2);
    assert_eq!(h.tab().view.index, 0);
    assert!(!h.tab().dirty());
}

#[test]
fn automatic_build_blackout_and_hidden_pages_share_a_clock() {
    let mut first = Slide::blank();
    first.shapes.push(object(2, 40.));
    let scene_a = Arc::make_mut(&mut first.scene);
    scene_a.transition.after = Some(2.);
    scene_a.transition.on_click = false;
    let mut fx = effect(2, Change::Fade);
    fx.delay = 1.;
    scene_a.animation.steps = vec![step(vec![fx])];
    let mut hidden = Slide::blank();
    Arc::make_mut(&mut hidden.scene).hidden = true;
    let mut third = Slide::blank();
    Arc::make_mut(&mut third.scene).transition = Transition {
        kind: TransitionKind::Wipe,
        duration: 1.,
        ..Default::default()
    };
    let mut h = scene(vec![first, hidden, third]);
    let before = colors(&paint(&mut h, 1.5), 0xcc5733);
    assert!(before[0].1 > 0.1 && before[0].1 < 0.6);
    click(&mut h, 1.5, Key::B);
    assert_eq!(paint(&mut h, 45.).len(), 1);
    click(&mut h, 71.5, Key::B);
    let after = colors(&paint(&mut h, 71.5), 0xcc5733);
    assert!((before[0].1 - after[0].1).abs() < 1e-5);
    paint(&mut h, 73.9);
    assert_eq!(h.tab().view.index, 0);
    paint(&mut h, 74.5);
    assert_eq!(h.tab().view.index, 2);
    let mask = paint(&mut h, 75.).into_iter().find_map(|d| d.mask).unwrap();
    assert_eq!(mask.len(), 1);
    assert!((mask[0].width() - 400.).abs() < 0.1);
    click(&mut h, 75.1, Key::ArrowRight);
    assert!(h.app.presenting());
    assert!(paint(&mut h, 75.11).iter().all(|d| d.mask.is_none()));
    click(&mut h, 76., Key::PageUp);
    assert_eq!(h.tab().view.index, 0);
    click(&mut h, 77., Key::Num2);
    click(&mut h, 78., Key::Enter);
    assert_eq!(h.tab().view.index, 1);
}
#[test]
fn presenter_data_is_private_and_next_excludes_hidden_slides() {
    let mut page = Slide::blank();
    let note = "只在演讲者窗口可见";
    Arc::make_mut(&mut page.scene).notes = note.to_owned();
    let mut hidden = Slide::blank();
    Arc::make_mut(&mut hidden.scene).hidden = true;
    let mut h = scene(vec![page, hidden, Slide::blank()]);
    assert!(h.app.speaker_page().is_none());
    h.key(Key::P, Modifiers::NONE);
    let preview = h.app.speaker_page().unwrap();
    assert_eq!(preview.next, Some(2));
    assert_eq!(preview.notes, note);
    assert!(h.painted(note, Rect::EVERYTHING).is_none());
    assert!(!h.app.presentation_trace().unwrap().contains(note));
    h.key(Key::B, Modifiers::NONE);
    assert!(h.app.speaker_page().unwrap().black);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.app.speaker_key().is_none());
    assert!(!h.tab().dirty());
}

#[test]
fn morph_moves_one_object_while_blending_background() {
    let mut left = Slide::blank();
    left.background = 0;
    left.shapes.push(object(4, 20.));
    let mut right = Slide::blank();
    right.background = 0xffffff;
    right.shapes.push(object(4, 420.));
    Arc::make_mut(&mut right.scene).transition = Transition {
        kind: TransitionKind::Morph,
        duration: 2.,
        ..Default::default()
    };
    let mut h = scene(vec![left, right]);
    click(&mut h, 2., Key::ArrowRight);
    let mid = paint(&mut h, 3.);
    let shapes = colors(&mid, 0xcc5733);
    assert_eq!(shapes.len(), 1);
    assert!((shapes[0].0.left() - 220.).abs() < 0.01);
    assert_eq!(colors(&mid, 0x808080).len(), 1);
    assert!((colors(&paint(&mut h, 4.5), 0xcc5733)[0].0.left() - 420.).abs() < 0.01);
}

#[test]
fn morph_replaces_one_label_at_a_time_and_does_not_move_into_a_hidden_answer() {
    fn page(x: f32, title: &str) -> Slide {
        let mut page = Slide::blank();
        let mut heading = object(1, x);
        Arc::make_mut(&mut heading.design).name = "标题".into();
        heading.text = title.into();
        let mut answer = object(2, x);
        answer.fill = Some(0x114477);
        answer.y = 180.;
        page.shapes = vec![heading, answer];
        page
    }
    let left = page(15., "开始");
    let mut right = page(415., "结束");
    right.transition_mut().set_kind(TransitionKind::Morph);
    right.transition_mut().duration = 2.;
    Arc::make_mut(&mut right.scene).animation.steps = vec![
        Step::default(),
        step(vec![effect(2, Change::Fly(Direction::Down))]),
    ];
    let mut h = scene(vec![left, right]);
    click(&mut h, 2., Key::ArrowRight);
    for (time, expected) in [(2.5, vec!["开始"]), (3., vec![]), (3.5, vec!["结束"])] {
        let draws = paint(&mut h, time);
        let titles: Vec<_> = draws
            .iter()
            .filter_map(|d| match &d.shape {
                Primitive::Text(g) if matches!(g.paragraph.text(), "开始" | "结束") => {
                    Some(g.paragraph.text())
                }
                _ => None,
            })
            .collect();
        assert_eq!(titles, expected);
        let body = colors(&draws, 0xcc5733);
        assert_eq!(body.len(), 1);
        assert_eq!(body[0].1, 1.);
        let traces = colors(&draws, 0x114477);
        if time < 3. {
            assert_eq!(traces.len(), 1);
            assert!((traces[0].0.left() - 15.).abs() < 0.01);
        } else {
            assert!(traces.is_empty());
        }
    }
    assert!(colors(&paint(&mut h, 4.3), 0x114477).is_empty());
    click(&mut h, 5., Key::ArrowRight);
    assert_eq!(colors(&paint(&mut h, 6.5), 0x114477)[0].0.left(), 415.);
}

#[test]
fn morph_resolves_nested_child_spaces_and_isolates_the_masters_timeline() {
    use qingban::office::slides::Group;
    fn page(end: bool) -> Slide {
        let mut page = Slide::blank();
        let factor = if end { 2. } else { 1. };
        let mut dot = object(4, if end { 500. } else { 100. });
        dot.w = 40. * factor;
        dot.h = 40. * factor;
        dot.y = 20. * factor;
        dot.text.clear();
        Arc::make_mut(&mut dot.design).name = "!!节点".into();
        let mut children = vec![dot];
        if end {
            let mut hidden = object(5, 250.);
            hidden.fill = Some(0x951246);
            children.push(hidden);
            Arc::make_mut(&mut page.scene).animation.steps =
                vec![Step::default(), step(vec![effect(5, Change::Fade)])];
            page.transition_mut().set_kind(TransitionKind::Morph);
            page.transition_mut().duration = 2.;
        }
        let mut inner = Shape::textbox(if end { 75. } else { 25. }, 20., 200., 90., "");
        let design = Arc::make_mut(&mut inner.design);
        design.id = 3;
        design.group = Some(Group {
            space: [100., 0., 400. * factor, 180. * factor],
            objects: children,
        });
        let mut group = Shape::textbox(if end { 200. } else { 0. }, 70., 400., 180., "");
        let design = Arc::make_mut(&mut group.design);
        design.id = 2;
        design.group = Some(Group {
            space: [0., 0., 400., 180.],
            objects: vec![inner],
        });
        page.shapes.push(group);
        let mut logo = object(5, 600.);
        logo.fill = Some(0x182345);
        Arc::make_mut(&mut page.scene).underlay.push(logo);
        page
    }
    let mut h = scene(vec![page(false), page(true)]);
    click(&mut h, 2., Key::ArrowRight);
    for (time, x) in [(2., 25.), (3., 200.), (4.1, 375.)] {
        let draws = paint(&mut h, time);
        let moving = colors(&draws, 0xcc5733);
        assert_eq!(moving.len(), 1);
        assert!((moving[0].0.left() - x).abs() < 0.01);
        assert!((moving[0].0.width() - 20.).abs() < 0.01);
        assert_eq!(moving[0].1, 1.);
        let logo = colors(&draws, 0x182345);
        assert_eq!(logo.len(), 1);
        assert_eq!(logo[0].1, 1.);
        assert!(colors(&draws, 0x951246).is_empty());
    }
    click(&mut h, 5., Key::Space);
    assert_eq!(colors(&paint(&mut h, 6.1), 0x951246).len(), 1);
}

#[test]
fn opening_transition_precedes_auto_build_and_can_be_skipped() {
    let mut slide = Slide::blank();
    slide.shapes = vec![object(10, 32.)];
    slide.transition_mut().set_kind(TransitionKind::Airplane);
    slide.transition_mut().duration = 2.;
    slide
        .add_timed_build(0, BuildKind::Fade, 1000, BuildStart::With, 0)
        .unwrap();
    let mut h = scene(vec![slide.clone()]);
    h.app.tabs[h.app.current.unwrap()].view.goto(0);
    paint(&mut h, 3.);
    let start = paint(&mut h, 3.5);
    assert!(colors(&start, 0xcc5733).is_empty());
    assert!(start.iter().any(|d| d.mask.is_some()));
    let folded = paint(&mut h, 4.5);
    assert!(
        folded
            .iter()
            .any(|d| matches!(d.shape, Primitive::Path { .. }))
    );
    let half = colors(&paint(&mut h, 5.5), 0xcc5733);
    assert_eq!(half.len(), 1);
    assert!((half[0].1 - 0.5).abs() < 0.01);
    assert_eq!(colors(&paint(&mut h, 6.2), 0xcc5733)[0].1, 1.);
    let mut h = scene(vec![slide]);
    paint(&mut h, 0.2);
    click(&mut h, 0.4, Key::ArrowRight);
    assert!(h.app.presenting());
    assert!((colors(&paint(&mut h, 0.9), 0xcc5733)[0].1 - 0.5).abs() < 0.01);
}

#[test]
fn trigger_only_reveals_its_target_and_does_not_advance_slide() {
    let mut page = Slide::blank();
    page.shapes = vec![object(10, 30.), object(20, 400.)];
    Arc::make_mut(&mut page.scene).animation.triggers.insert(
        10,
        vec![Step::default(), step(vec![effect(20, Change::Fade)])],
    );
    for windowed in [false, true] {
        let mut h = start_show(vec![page.clone(), Slide::blank()], windowed);
        let top = h.size.y - 450.;
        let before = colors(&paint(&mut h, 0.3), 0xcc5733);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].0.min, pos2(30., top + 48.));
        if top > 0. {
            h.click(60., top / 2.);
            assert_eq!(h.tab().view.index, 0);
        }
        h.click(60., top + 70.);
        assert_eq!(h.tab().view.index, 0);
        assert_eq!(colors(&paint(&mut h, 5.), 0xcc5733).len(), 2);
    }
}

// The bundled template always runs in CI. scripts/check_pptx.py enables the
// offline, checksum-verified corpus. Ignore all files outside its manifest.
#[test]
fn pptx_frame_corpus() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let mut cases = vec![("template".to_owned(), h.deck().clone())];
    let external = std::env::var_os("QINGBAN_PPTX_FIXTURES");
    if let Some(root) = &external {
        let files: std::collections::BTreeMap<String, serde_json::Value> =
            serde_json::from_str(include_str!("../../../scripts/pptx-fixtures.json")).unwrap();
        for name in files.keys() {
            let bytes = std::fs::read(Path::new(root).join(name)).unwrap();
            let deck = Deck::read(Package::new(bytes).unwrap());
            if name == "py-prs-slide-masters.pptx" {
                assert!(deck.is_err());
                continue;
            }
            cases.push((name.clone(), deck.unwrap()));
        }
    }
    let mut pages = 0;
    let mut builds = 0;
    let mut switches = 0;
    let mut draws = 0;
    let mut frames = 0;
    let check = |list: Vec<Draw>| -> usize {
        assert!(!list.is_empty());
        for d in &list {
            assert!(d.opacity.is_finite() && (0.0..=1.0).contains(&d.opacity));
            if let Some(mask) = &d.mask {
                assert!(
                    mask.iter()
                        .all(|r| r.width().is_finite() && r.height().is_finite())
                );
            }
            match &d.shape {
                Primitive::Quad { rect, .. } | Primitive::Picture(rect, _) => {
                    assert!(rect.width().is_finite() && rect.height().is_finite())
                }
                Primitive::Text(text) => {
                    assert!(text.origin.x.is_finite() && text.origin.y.is_finite())
                }
                Primitive::Path { points, .. } => {
                    assert!(points.iter().all(|p| p.x.is_finite() && p.y.is_finite()))
                }
                _ => {}
            }
        }
        list.len()
    };
    for (name, deck) in cases {
        let all = deck.slides.len();
        let tab = h.app.current.unwrap();
        h.app.tabs[tab] = Tab::new(1, name.clone(), None, Body::Slides(deck));
        h.app.tabs[tab].view.manual_slides = true;
        h.idle();
        h.key(Key::F5, Modifiers::SHIFT);
        let mut now = 5.;
        for i in 0..all {
            h.app.tabs[tab].view.goto(i);
            let scene = h.deck().slides[i].scene.clone();
            let steps = &scene.animation.steps;
            let mut render = |h: &mut Harness, time: f64| {
                let list = paint(h, time);
                assert!(h.app.presenting(), "{name} p{} ended early", i + 1);
                draws += check(list);
                frames += 1;
            };
            render(&mut h, now);
            if scene.transition.duration > 0. {
                // The direct jump above resets the player to a fresh opening.
                // Sample the first transition too, even in single-slide files.
                if i == 0 && name != "template" {
                    for t in [0.25, 0.5, 0.75] {
                        render(&mut h, now + scene.transition.duration * t);
                    }
                    assert!(
                        h.app
                            .presentation_trace()
                            .unwrap()
                            .contains("transition=true")
                    );
                    switches += 1;
                }
                now += scene.transition.duration + 0.01;
                render(&mut h, now);
            }
            for (n, group) in steps.iter().enumerate() {
                if n > 0 {
                    click(&mut h, now, Key::ArrowRight);
                }
                for effect in &group.effects {
                    if let Change::Keyframes(tracks) = &effect.change {
                        let sample =
                            |t| tracks.sample(effect.progress(effect.delay + effect.duration * t));
                        let mid = sample(0.5);
                        if name.contains("Performance_Up") {
                            // The second width/position channels start at 500 ms.
                            // These must not be averaged together or eased twice.
                            assert!(matches!(i + 1, 4 | 6));
                            assert_eq!(effect.paragraphs, Some(0..1));
                            assert_eq!(effect.duration, 1.);
                            assert!((sample(0.25).rotation + 30.).abs() < 0.001);
                            assert!((sample(0.25).shift[0] - 0.4 / 3.).abs() < 0.001);
                            assert!(mid.rotation.abs() < 0.001);
                            assert!(
                                (mid.scale[0] - 0.05).abs() < 0.001
                                    && (mid.shift[1] - 0.1).abs() < 0.001
                            );
                            assert!((mid.opacity - 2. / 3.).abs() < 0.001);
                            assert!((sample(0.75).scale[0] - sample(0.25).scale[0]).abs() < 0.001);
                        } else if name.contains("HowWeRefactor") {
                            assert_eq!(i + 1, 10);
                            // The parent has decel=100000. Half the time
                            // corresponds to 75% of the distance.
                            assert_eq!(effect.decel, 1.);
                            assert_eq!(mid.scale, [0.75, 0.75]);
                            assert_eq!(mid.rotation, 90.);
                            assert_eq!(mid.opacity, 0.75);
                        }
                        let last = sample(1.);
                        assert_eq!(last.shift, [0.; 2]);
                        assert_eq!(last.scale, [1.; 2]);
                        assert_eq!(last.opacity, 1.);
                        assert!(last.rotation.abs() < 0.001);
                    }
                }
                // Keep the clock monotonic for parallel groups with different
                // delays. Include both sides of keyframe handoffs.
                let mut samples = Vec::new();
                for effect in &group.effects {
                    samples.extend([0.25, 0.5, 0.75].map(|p| effect.delay + effect.duration * p));
                }
                samples.sort_by(f64::total_cmp);
                samples.dedup();
                for t in samples {
                    render(&mut h, now + t);
                }
                now += group.duration + 0.01;
                render(&mut h, now);
                assert_eq!(h.tab().view.index, i, "{name} p{} build {n}", i + 1);
                assert!(
                    h.app
                        .presentation_trace()
                        .unwrap()
                        .contains(&format!("step={n} "))
                );
            }
            if let Some(next) = (i + 1..all).find(|&j| !h.deck().slides[j].scene.hidden) {
                let transition = h.deck().slides[next].scene.transition.duration;
                click(&mut h, now, Key::ArrowRight);
                assert_eq!(
                    h.tab().view.index,
                    next,
                    "{name} p{} did not advance",
                    i + 1
                );
                if transition > 0. {
                    for t in [0.25, 0.5, 0.75] {
                        render(&mut h, now + transition * t);
                    }
                    now += transition + 0.01;
                    render(&mut h, now);
                    if name != "template" {
                        switches += 1;
                    }
                }
            }
            if name != "template" {
                pages += 1;
                builds += scene.animation.clicks();
            }
            now += 1.;
        }
        click(&mut h, now, Key::Escape);
        assert!(!h.tab().dirty());
    }
    if external.is_some() {
        assert_eq!(pages, 232);
        assert_eq!((builds, switches), (77, 64));
    }
    println!(
        "PPTX_FRAMES pages={pages} click_groups={builds} animated_page_changes={switches} frames_with_template={frames} draws_with_template={draws}"
    );
}

fn canvas_harness() -> Harness {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let mut d = h.deck().clone();
    d.slides = vec![Slide::blank(), Slide::blank()];
    d.width = 800.;
    d.height = 450.;
    d.slides[0].shapes = vec![object(1, 100.), object(2, 444.), object(3, 635.)];
    d.slides[0].shapes[2].y += 60.;
    let mut underlay = object(10, 100.);
    underlay.fill = Some(0xaabbcc);
    Arc::make_mut(&mut d.slides[0].scene)
        .underlay
        .push(underlay);
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(1, "尺寸.pptx".into(), None, Body::Slides(d));
    h.app.tabs[index].view.sidebar = false;
    h.idle();
    h
}

fn reopen(deck: &Deck) -> Deck {
    Deck::read(Package::new(deck.bytes().unwrap()).unwrap()).unwrap()
}

#[test]
fn slide_background_editor_applies_to_selected_or_all_and_undo_is_atomic() {
    let mut h = canvas_harness();
    let i = h.app.current.unwrap();
    let mut d = h.deck().clone();
    d.slides.push(Slide::blank());
    d.set_background(&[0, 1, 2], SlideBackground::Solid(0x527391))
        .unwrap();
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(200, 90)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let pic = qingban::Picture::from_bytes(bytes.into_inner()).unwrap();
    let mut item = Shape::image(pic, d.width, d.height);
    (item.x, item.y, item.w, item.h) = (340., 260., 140., 63.);
    d.slides[0].shapes.push(item);
    h.app.tabs[i] = Tab::new(5, "页面背景.pptx".into(), None, Body::Slides(d));
    h.idle();
    let second = h
        .painted("2", Rect::from_min_max(pos2(0., 90.), pos2(35., 695.)))
        .unwrap()
        + vec2(56., 23.);
    h.frame(vec![Event::PointerMoved(second)]);
    for pressed in [true, false] {
        h.frame(vec![Event::PointerButton {
            pos: second,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::SHIFT,
        }]);
    }
    h.idle();
    h.press(second, PointerButton::Secondary);
    h.click_label("设置背景");
    h.click_label("恢复版式");
    h.click_label("应用到所选页");
    let saved = reopen(h.deck());
    assert_eq!(
        saved
            .slides
            .iter()
            .map(|p| p.background)
            .collect::<Vec<_>>(),
        [0xffffff, 0xffffff, 0x527391]
    );
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.deck().slides.iter().all(|s| s.background == 0x527391));
    h.app.tabs[i].view.goto(0);
    h.app.tabs[i].view.sidebar = false;
    h.idle();
    let pos = colors(&paint(&mut h, 1.), 0xcc5733)
        .first()
        .unwrap()
        .0
        .center();
    let scale = h.tab().view.zoom;
    h.press(
        pos + vec2(410. - 156., 291.5 - 72.) * scale,
        PointerButton::Secondary,
    );
    h.click_label("用原图设置背景");
    h.click_label("拉伸铺满");
    h.click_label("全部应用");
    let saved = reopen(h.deck());
    assert!(saved.slides.iter().all(|page| {
        page.backdrop()
            .is_some_and(|bg| bg.image.is_some() && bg.design.crop == [0.; 4])
    }));
    assert_eq!(saved.slides[0].shapes.len(), 4);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.deck().slides.iter().all(|s| s.background == 0x527391));
}

#[test]
fn selection_pane_can_target_obscured_objects_reorder_hide_and_undo() {
    let mut h = canvas_harness();
    let mut deck = h.deck().clone();
    for (shape, name) in deck.slides[0]
        .shapes
        .iter_mut()
        .zip(["底稿", "中层", "封面"])
    {
        shape.x = 100.;
        shape.y = 48.;
        Arc::make_mut(&mut shape.design).name = name.into();
    }
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(1, "选择窗格.pptx".into(), None, Body::Slides(reopen(&deck)));
    h.app.tabs[index].view.sidebar = false;
    h.idle();
    h.click_label("选择窗格");
    let band = Rect::from_min_max(pos2(880., 190.), pos2(1160., 390.));
    let bottom = h.painted("底稿", band).unwrap();
    let top = h.painted("封面", band).unwrap();
    h.press(bottom, PointerButton::Primary);
    assert_eq!(h.tab().view.selection, Some(0));
    assert_eq!(h.painted("底稿", band), Some(bottom));
    h.press(bottom, PointerButton::Primary);
    h.text("底稿修订");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.deck().slides[0].shapes[0].object_name(), "底稿修订");
    drag(
        &mut h,
        bottom,
        vec2(0., top.y - bottom.y - 10.),
        Modifiers::NONE,
    );
    assert_eq!(h.tab().view.selection, Some(2));
    assert_eq!(
        reopen(h.deck()).slides[0].shapes[2].object_name(),
        "底稿修订"
    );
    let first = Rect::from_min_max(pos2(880., top.y - 7.), pos2(1160., top.y + 7.));
    let hide = h.painted("隐藏", first).unwrap();
    h.press(hide, PointerButton::Primary);
    assert_eq!(h.tab().view.selection, None);
    let saved = reopen(h.deck());
    assert!(saved.slides[0].shapes[2].design.hidden);
    assert_eq!(saved.slides[0].shapes[2].text, "标题");
    assert_eq!(
        saved.slides[0]
            .visual_objects()
            .filter(|o| o.text == "标题")
            .count(),
        2
    );
    let show = h.painted("显示", first).unwrap();
    h.press(show, PointerButton::Primary);
    assert_eq!(h.tab().view.selection, Some(2));
    assert!(!reopen(h.deck()).slides[0].shapes[2].design.hidden);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.deck().slides[0].shapes[2].design.hidden);
    assert_eq!(h.tab().view.selection, None);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.deck().slides[0].shapes[2].design.hidden);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes[0].object_name(), "底稿修订");
}

#[test]
fn selection_pane_locks_a_range_in_one_undo_and_protects_it_during_editing() {
    let mut h = canvas_harness();
    let mut deck = h.deck().clone();
    for (shape, name) in deck.slides[0]
        .shapes
        .iter_mut()
        .zip(["底稿", "中层", "封面"])
    {
        Arc::make_mut(&mut shape.design).name = name.into();
    }
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(1, "锁定.pptx".into(), None, Body::Slides(reopen(&deck)));
    h.app.tabs[index].view.sidebar = false;
    h.size = vec2(890., 640.);
    h.idle();
    h.key(Key::L, Modifiers::COMMAND);
    let band = Rect::from_min_max(pos2(560., 170.), pos2(890., 390.));
    let bottom = h.painted("底稿", band).unwrap();
    let top = h.painted("封面", band).unwrap();
    h.press(bottom, PointerButton::Primary);
    h.frame(vec![Event::PointerMoved(top)]);
    for pressed in [true, false] {
        h.frame(vec![Event::PointerButton {
            pos: top,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::SHIFT,
        }]);
    }
    h.idle();
    let rev = h.tab().at;
    h.key(Key::L, Modifiers::COMMAND);
    assert_eq!(h.tab().at, rev + 1);
    assert!(h.deck().slides[0].shapes.iter().all(Shape::object_locked));
    assert!(h.tab().view.selection.is_none());
    let mut saved = reopen(h.deck());
    assert!(saved.slides[0].shapes.iter().all(Shape::object_locked));
    assert!(saved.slides[0].duplicate_objects(&[0], [10., 0.]).is_err());
    assert!(
        saved.slides[0].shapes[0]
            .replace_text_span(0, 1, "改")
            .is_err()
    );
    let mut show = scene(vec![saved.slides[0].clone()]);
    assert_eq!(colors(&paint(&mut show, 1.), 0xcc5733).len(), 3);
    h.key(Key::A, Modifiers::COMMAND);
    assert_eq!(h.tab().view.selection, None);
    let pos = colors(&h.rendered().shapes, 0xcc5733)[0].0.center();
    drag(&mut h, pos, vec2(27., 5.), Modifiers::COMMAND);
    assert_eq!(h.tab().at, rev + 1);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.deck().slides[0].shapes.iter().any(Shape::object_locked));
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    let first = Rect::from_min_max(pos2(560., top.y - 8.), pos2(890., top.y + 8.));
    let unlock = h.painted("解锁", first).unwrap();
    h.press(unlock, PointerButton::Primary);
    assert_eq!(h.tab().view.selection, Some(2));
    let saved = reopen(h.deck());
    assert!(!saved.slides[0].shapes[2].object_locked());
    assert!(saved.slides[0].shapes[0].object_locked());
}

#[test]
fn hidden_native_tables_groups_and_replaced_pictures_retain_their_content() {
    let h = canvas_harness();
    let mut deck = h.deck().clone();
    let picture = |w| {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(w, 40)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        qingban::Picture::from_bytes(out.into_inner()).unwrap()
    };
    let mut table = SlideTable::new(2, 2).unwrap();
    table.cells[0][0].set_text("待核对");
    let mut frame = Shape::from_graphic([80., 70., 280., 100.], Graphic::Table(table)).unwrap();
    assert!(frame.set_object_hidden(true));
    let slide = &mut deck.slides[0];
    slide.shapes = vec![
        Shape::image(picture(40), 800., 450.),
        frame,
        object(3, 60.),
        object(4, 180.),
    ];
    let group = slide.group_objects(&[2, 3]).unwrap();
    assert!(slide.shapes[group].set_object_hidden(true));
    let mut deck = reopen(&deck);
    let shapes = &mut deck.slides[0].shapes;
    assert!(shapes[group].is_group() && shapes[group].design.hidden);
    assert_eq!(
        shapes[group].design.group.as_ref().unwrap().objects.len(),
        2
    );
    assert!(shapes[1].design.hidden);
    let Some(Graphic::Table(t)) = shapes[1].graphic() else {
        panic!()
    };
    assert_eq!(t.cells[0][0].body.text, "待核对");
    let mut t = t.clone();
    t.cells[0][0].set_text("已核对");
    shapes[1].set_graphic(Graphic::Table(t)).unwrap();
    assert!(shapes[1].set_object_hidden(false));
    let replacement = picture(80);
    shapes[0].replace_picture(replacement.clone()).unwrap();
    let crop = shapes[0].design.crop;
    assert!(shapes[0].set_object_hidden(true));
    for shape in shapes.iter_mut() {
        assert!(shape.set_object_locked(true));
    }
    let saved = reopen(&deck);
    let shapes = &saved.slides[0].shapes;
    assert!(shapes.iter().all(Shape::object_locked));
    assert!(!shapes[0].can_replace_picture());
    assert_eq!(shapes[0].design.crop, crop);
    assert_eq!(shapes[0].image.as_ref().unwrap().bytes, replacement.bytes);
    assert!(shapes[0].design.hidden);
    assert!(!shapes[1].design.hidden);
    let Some(Graphic::Table(t)) = shapes[1].graphic() else {
        panic!()
    };
    assert_eq!(t.cells[0][0].body.text, "已核对");
}

#[test]
fn table_drag_selects_cells_while_editing_without_moving_the_object() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    h.click_label("插入");
    h.click_label("表格");
    h.key(Key::Enter, Modifiers::NONE);
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Paste("区域\t收入\n华北\t220".into())]);
    h.idle();
    let bounds = Rect::from_min_max(pos2(192., 95.), pos2(h.size.x - 325., h.size.y - 30.));
    let first = h.painted("区域", bounds).unwrap();
    let last = h.painted("220", bounds).unwrap();
    let frame = |h: &Harness| {
        let s = h.deck().slides[0].shapes.last().unwrap();
        (s.x, s.y, s.w, s.h)
    };
    let before = frame(&h);
    drag(&mut h, first, last - first, Modifiers::NONE);
    assert_eq!(h.tab().view.graphic.cell, (0, 0));
    assert_eq!(h.tab().view.graphic.end, (1, 1));
    assert_eq!(frame(&h), before);
    drag(&mut h, last, first - last, Modifiers::NONE);
    assert_eq!(h.tab().view.graphic.cell, (1, 1));
    assert_eq!(h.tab().view.graphic.end, (0, 0));
    assert_eq!(frame(&h), before);
    // A single click restores a cell range. Keyboard navigation and delete
    // belong to that range even when no text field has the focus.
    h.press(last, PointerButton::Primary);
    h.key(Key::ArrowLeft, Modifiers::NONE);
    h.key(Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(h.tab().view.graphic.cell, (1, 0));
    assert_eq!(h.tab().view.graphic.end, (0, 0));
    h.key(Key::Delete, Modifiers::NONE);
    h.key(Key::Backspace, Modifiers::NONE);
    let saved = reopen(h.deck());
    let Some(Graphic::Table(table)) = saved.slides[0].shapes.last().unwrap().graphic() else {
        panic!("清空单元格不应删除整表")
    };
    assert!(table.cells[0][0].body.text.is_empty());
    assert!(table.cells[1][0].body.text.is_empty());
    assert_eq!(table.cells[1][1].body.text, "220");
    assert_eq!(frame(&h), before);
    h.key(Key::Z, Modifiers::COMMAND);
    let Some(Graphic::Table(t)) = h.deck().slides[0].shapes.last().unwrap().graphic() else {
        unreachable!()
    };
    assert_eq!(t.cells[1][0].body.text, "华北");
}

#[test]
fn slide_table_dividers_and_bulk_rows_keep_bounds_merges_and_unselected_cells() {
    let mut h = canvas_harness();
    let mut d = h.deck().clone();
    let mut table = SlideTable::new(4, 4).unwrap();
    table.rtl = true;
    table.widths = vec![160., 100., 170., 130.];
    table.heights = vec![50., 60., 70., 60.];
    table.cells[0][0].set_text("合并表头");
    table
        .merge(TableSpan {
            row: 0,
            col: 0,
            rows: 1,
            cols: 2,
        })
        .unwrap();
    table.cells[1][0].set_fill(Some(0x16a2bf));
    table.cells[3][0].set_text("保留末行");
    let rect = [85., 68., 560., 240.];
    d.slides[0].shapes = vec![Shape::from_graphic(rect, Graphic::Table(table)).unwrap()];
    let tab = h.app.current.unwrap();
    h.app.tabs[tab] = Tab::new(5, "表格.pptx".into(), None, Body::Slides(reopen(&d)));
    let v = &mut h.app.tabs[tab].view;
    v.sidebar = false;
    v.selection = Some(0);
    v.graphic.open(graphic::Target::Slide(0, 0), v.revision);
    h.idle();
    let mark = |h: &mut Harness| {
        colors(&h.rendered().shapes, 0x16a2bf)
            .into_iter()
            .find(|(r, _)| r.width() > 30.)
            .unwrap()
            .0
    };
    let read = |h: &Harness| {
        let deck = reopen(h.deck());
        let obj = &deck.slides[0].shapes[0];
        assert_eq!([obj.x, obj.y, obj.w, obj.h], rect);
        let Some(Graphic::Table(t)) = obj.graphic() else {
            unreachable!()
        };
        assert!(t.rtl);
        assert_eq!(t.span_at(0, 1).cols, 2);
        assert_eq!(t.cells[0][0].body.text, "合并表头");
        t.clone()
    };
    let scale = h.tab().view.zoom;
    let edge = mark(&mut h).left_center();
    drag(
        &mut h,
        edge - vec2(0., 55. * scale),
        vec2(-18., 0.) * scale,
        Modifiers::NONE,
    );
    assert_eq!(read(&h).widths, [160., 100., 170., 130.]);
    drag(&mut h, edge, vec2(-18., 0.) * scale, Modifiers::NONE);
    let t = read(&h);
    assert!((t.widths[0] - 178.).abs() < 0.01);
    assert!((t.widths[1] - 82.).abs() < 0.01);
    let row = mark(&mut h).center_bottom();
    drag(&mut h, row, vec2(0., 9.) * scale, Modifiers::NONE);
    let t = read(&h);
    assert!((t.heights[1] - 69.).abs() < 0.01);
    assert!((t.heights[2] - 61.).abs() < 0.01);
    let state = &mut h.app.tabs[tab].view.graphic;
    state.pick((1, 1), false);
    state.pick((2, 2), true);
    h.click_label("行列");
    h.click_label("均分列宽");
    let t = read(&h);
    for (actual, expected) in t.widths.iter().zip([178., 126., 126., 130.]) {
        assert!((actual - expected).abs() < 0.01);
    }
    assert!((t.heights[1] - 69.).abs() < 0.01);
    h.click_label("删2行");
    let t = read(&h);
    assert_eq!(t.rows(), 2);
    assert_eq!(t.cells[1][0].body.text, "保留末行");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(read(&h).rows(), 4);
    for _ in 0..3 {
        h.key(Key::Z, Modifiers::COMMAND);
    }
    let mut t = read(&h);
    assert_eq!(t.widths, [160., 100., 170., 130.]);
    assert_eq!(t.heights, [50., 60., 70., 60.]);
    t.cells[0][1].set_text("导入文件保留的内容");
    assert!(t.remove_column(0).is_err());
    assert_eq!(t.span_at(0, 1).cols, 2);
    assert_eq!(t.cells[0][1].body.text, "导入文件保留的内容");
}

#[test]
fn object_drag_applies_last_trackpad_move_batched_with_release() {
    let mut h = canvas_harness();
    let r = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    let start = r.center();
    let end = start + vec2(31., 13.) * h.tab().view.zoom;
    let click = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers {
            alt: true,
            ..Modifiers::NONE
        },
    };
    h.frame(vec![Event::PointerMoved(start)]);
    h.frame(vec![click(start, true)]);
    h.frame(vec![Event::PointerMoved(start + vec2(10., 5.))]);
    h.frame(vec![Event::PointerMoved(end), click(end, false)]);
    h.idle();
    let o = &h.deck().slides[0].shapes[0];
    assert!(
        (o.x - 131.).abs() < 0.01 && (o.y - 61.).abs() < 0.01,
        "{} {}",
        o.x,
        o.y
    );
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes[0].x, 100.);
}

#[test]
fn object_drag_cancel_preserves_geometry_and_release_does_not_turn_the_page() {
    let mut h = canvas_harness();
    let original = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        modifiers: Modifiers::NONE,
        button: PointerButton::Primary,
    };
    h.press(original.center(), PointerButton::Primary);
    for start in [original.center(), original.max] {
        let end = start + vec2(73., 32.);
        h.frame(vec![Event::PointerMoved(start), button(start, true)]);
        h.frame(vec![Event::PointerMoved(end)]);
        let preview = colors(&h.rendered().shapes, 0xcc5733)[0].0;
        assert!(preview.right() > original.right() + 50.);
        h.key(Key::Escape, Modifiers::NONE);
        h.frame(vec![button(end, false)]);
        h.idle();
        assert_eq!(colors(&h.rendered().shapes, 0xcc5733)[0].0, original);
        assert_eq!(h.tab().view.selection, Some(0));
        assert!(!h.tab().dirty());
    }
    let start = original.center();
    let end = start + vec2(69., 29.);
    h.frame(vec![Event::PointerMoved(start), button(start, true)]);
    h.frame(vec![Event::PointerMoved(end)]);
    h.frame(vec![
        button(end, false),
        Event::ScrollBegan,
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -85.),
            modifiers: Modifiers::NONE,
        },
    ]);
    assert_eq!(h.tab().view.index, 0);
    assert!(h.deck().slides[0].shapes[0].x > 130.);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.tab().dirty());
}

#[test]
fn zoomed_canvas_keeps_drag_and_marquee_anchored_while_panning_at_the_edge() {
    for (marquee, copy) in [(false, false), (true, false), (false, true)] {
        let mut h = canvas_harness();
        let tab = h.app.current.unwrap();
        let v = &mut h.app.tabs[tab].view;
        v.fit = false;
        v.zoom = 2.5;
        h.idle();
        h.frame(vec![
            Event::PointerMoved(pos2(400., 360.)),
            Event::ScrollBegan,
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(1800., 1300.),
                modifiers: Modifiers::NONE,
            },
        ]);
        let rect = colors(&h.rendered().shapes, 0xcc5733)[0].0;
        let start = if marquee {
            rect.min - vec2(12., 12.)
        } else {
            rect.center()
        };
        let end = pos2(
            h.size.x - 2.,
            if marquee {
                rect.bottom() + 10.
            } else {
                start.y
            },
        );
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: if copy {
                Modifiers::COMMAND
            } else {
                Modifiers::NONE
            },
        };
        h.frame(vec![Event::PointerMoved(start)]);
        h.frame(vec![button(start, true)]);
        h.frame(vec![Event::PointerMoved(end)]);
        let before = h.deck().slides[0].shapes[0].x;
        for _ in 0..28 {
            h.frame(vec![]);
        }
        assert!(!h.tab().dirty());
        if !marquee && !copy {
            // The press has scrolled off screen. Holding at the opposite
            // edge must bring its position (the fixed underlay) back.
            h.frame(vec![Event::PointerMoved(pos2(2., start.y))]);
            for _ in 0..34 {
                h.frame(vec![]);
            }
            let fixed = colors(&h.rendered().shapes, 0xaabbcc)[0].0;
            assert!((fixed.center().x - start.x).abs() < 1.);
            h.frame(vec![Event::PointerMoved(end)]);
            for _ in 0..28 {
                h.frame(vec![]);
            }
        }
        if copy {
            assert!(h.tab().view.status.contains("复制 1 个对象"));
            assert_eq!(h.deck().slides[0].shapes.len(), 3);
        }
        h.frame(vec![button(end, false)]);
        h.idle();
        assert_eq!(h.tab().view.index, 0);
        if marquee {
            assert!(h.tab().view.objects.multiple());
            h.key(Key::D, Modifiers::COMMAND);
            assert_eq!(h.deck().slides[0].shapes.len(), 5);
        } else if copy {
            let items = &h.deck().slides[0].shapes;
            assert_eq!(items.len(), 4);
            assert_eq!(items[0].x, 100.);
            assert!(items[3].x > before + 40.);
            assert_eq!(h.tab().view.selection, Some(3));
            let held = colors(&h.rendered().shapes, 0xcc5733).last().unwrap().0;
            assert!((held.center().x - end.x).abs() < 5.);
        } else {
            assert!(h.deck().slides[0].shapes[0].x > before + 40.);
            let held = colors(&h.rendered().shapes, 0xcc5733)[0].0;
            assert!((held.center().x - end.x).abs() < 5.);
        }
        h.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(h.deck().slides[0].shapes[0].x, 100.);
        assert_eq!(h.deck().slides[0].shapes.len(), 3);
    }
}

#[test]
fn picture_replace_and_reframe_keep_the_other_reference_and_undo() {
    let picture = |w| {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(w, 40)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        qingban::Picture::from_bytes(out.into_inner()).unwrap()
    };
    let mut h = canvas_harness();
    let mut d = h.deck().clone();
    let original = picture(40);
    let replacement = picture(80);
    let mut a = Shape::image(original.clone(), d.width, d.height);
    (a.x, a.y, a.w, a.h) = (50., 60., 140., 140.);
    a.crop_picture([0.1; 4]).unwrap();
    let mut b = a.clone();
    b.x = 330.;
    d.slides[0].shapes = vec![a, b];
    let mut d = reopen(&d);
    let a = &mut d.slides[0].shapes[0];
    assert_eq!(a.design.crop, [0.1; 4]);
    a.replace_picture(replacement.clone()).unwrap();
    let d = reopen(&d);
    let [a, b] = d.slides[0].shapes.as_slice() else {
        panic!()
    };
    assert_eq!((a.x, a.y, a.w, a.h), (50., 60., 140., 140.));
    assert_eq!(a.design.crop, [0.25, 0., 0.25, 0.]);
    assert_eq!(a.image.as_ref().unwrap().bytes, replacement.bytes);
    assert_eq!(b.image.as_ref().unwrap().bytes, original.bytes);
    assert_eq!(b.design.crop, [0.1; 4]);
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(1, "图片.pptx".into(), None, Body::Slides(d));
    let view = &mut h.app.tabs[index].view;
    view.sidebar = false;
    view.selection = Some(0);
    h.idle();
    h.click_label("裁剪");
    h.click_label("适应");
    assert_eq!(
        reopen(h.deck()).slides[0].shapes[0].design.crop,
        [0., -0.5, 0., -0.5]
    );
    h.click_label("重置裁剪");
    assert_eq!(reopen(h.deck()).slides[0].shapes[0].design.crop, [0.; 4]);
    let pt = h.painted("重置裁剪", Rect::EVERYTHING).unwrap();
    let left = h
        .painted(
            "填充",
            Rect::from_min_max(pos2(760., pt.y - 10.), pos2(1160., pt.y + 10.)),
        )
        .unwrap();
    h.press(left, PointerButton::Primary);
    let preview = pos2((pt.x + left.x) * 0.5, pt.y - 78.);
    drag(&mut h, preview, vec2(20., 0.), Modifiers::NONE);
    let crop = reopen(h.deck()).slides[0].shapes[0].design.crop;
    assert!(crop[0] < 0.25 && crop[2] > 0.25);
    #[cfg(target_os = "macos")]
    {
        let zoom = h.tab().view.zoom;
        h.frame(vec![
            Event::PointerMoved(preview),
            Event::Magnify {
                delta: 0.25,
                smart: false,
            },
        ]);
        h.idle();
        let z = reopen(h.deck()).slides[0].shapes[0].design.crop;
        assert!(z[1] > 0.09 && z[3] > 0.09);
        assert_eq!(zoom, h.tab().view.zoom);
        h.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(reopen(h.deck()).slides[0].shapes[0].design.crop, crop);
    }
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(
        h.deck().slides[0].shapes[0].design.crop,
        [0.25, 0., 0.25, 0.]
    );
}

#[test]
fn native_layouts_reflow_placeholders_without_adding_prompt_text_to_files_or_show() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    h.click_label("版式");
    h.click_label("两栏内容");
    let d = reopen(h.deck());
    assert_eq!(d.slides.len(), 2);
    assert_eq!(d.slides[1].shapes.len(), 3);
    assert!(d.slides[1].shapes.iter().all(|s| s.text.is_empty()));
    let title = h.painted("双击添加标题", Rect::EVERYTHING).unwrap();
    h.press(title, PointerButton::Primary);
    h.press(title, PointerButton::Primary);
    h.text("季度计划");
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Escape, Modifiers::NONE);
    h.click_label("版式");
    h.click_label("标题和内容");
    let d = reopen(h.deck());
    assert_eq!(d.slides.len(), 2);
    let page = &d.slides[1];
    assert_eq!(page.shapes.len(), 2);
    assert!(page.shapes.iter().any(|s| s.text == "季度计划"));
    assert!(
        page.shapes
            .iter()
            .any(|s| s.text.is_empty() && s.w > d.width * 0.65)
    );
    let mut d = d;
    let s = d.slides[1]
        .shapes
        .iter_mut()
        .find(|s| s.text.is_empty())
        .unwrap();
    s.text = "不被更简单的版式删除".into();
    s.sync_text();
    let geom = (s.x, s.y, s.w, s.h);
    let choices = d.page_layouts(1).unwrap();
    let empty = choices.iter().find(|s| s.kind == "blank").unwrap();
    let blank = reopen(&d.with_layout(1, empty, false).unwrap());
    let s = blank.slides[1]
        .shapes
        .iter()
        .find(|s| s.text == "不被更简单的版式删除")
        .unwrap();
    assert_eq!((s.x, s.y, s.w, s.h), geom);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[1].shapes.len(), 3);
    h.key(Key::F5, Modifiers::SHIFT);
    assert!(h.app.presenting());
    assert!(h.painted("双击添加内容", Rect::EVERYTHING).is_none());
}

#[test]
fn reuse_native_pages_preserves_chart_media_notes_and_destination_history() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let mut donor = h.deck().clone();
    let mut first = Slide::blank();
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(128, 64)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    let image = qingban::Picture::from_bytes(out.into_inner()).unwrap();
    first.shapes = vec![
        object(2, 12.),
        Shape::image(image.clone(), donor.width, donor.height),
        Shape::from_graphic(
            [100., 112., 405., 190.],
            Graphic::chart(Chart::new(ChartKind::Column)),
        )
        .unwrap(),
    ];
    *first.notes_mut().unwrap() = "甲的备注".into();
    let mut second = Slide::blank();
    second.shapes.push(object(2, 90.));
    second.shapes[0].text = "第二张".into();
    second.set_hidden(true);
    donor.slides = vec![first, second];
    let source = ReuseSource::read(donor.bytes().unwrap()).unwrap();
    let index = h.app.current.unwrap();
    let tab = &mut h.app.tabs[index];
    let Body::Slides(dest) = &mut tab.body else {
        panic!()
    };
    dest.slides[0].shapes = vec![object(2, 22.)];
    dest.slides[0].shapes[0].text = "未保存编辑".into();
    tab.view.edit();
    h.idle();
    let selected = h.deck().reuse_pages(0, &source, &[1]).unwrap();
    assert_eq!(selected.slides[1].shapes[0].text, "第二张");
    assert!(selected.slides[1].scene.hidden);
    assert!(selected.reuse_pages(0, &source, &[5]).is_err());
    h.app.tabs[index]
        .view
        .inspector
        .reuse_source(source, "可编辑.pptx".into());
    h.idle();
    h.click_label("全选");
    h.click_label("插入所选页");
    assert_eq!(h.deck().slides.len(), 3);
    let mut merged = reopen(h.deck());
    assert_eq!(merged.slides[0].shapes[0].text, "未保存编辑");
    assert_eq!(merged.slides[1].notes(), "甲的备注");
    assert!(merged.slides[1].scene.master.is_some());
    assert_eq!(
        merged.slides[1].shapes[1].image.as_ref().unwrap().bytes,
        image.bytes
    );
    let Some(Graphic::Chart(chart)) = merged.slides[1].shapes[2].graphic().cloned() else {
        panic!()
    };
    let mut updated = chart;
    updated.series[0].values[0] = Some(820.);
    merged.slides[1].shapes[2]
        .set_graphic(Graphic::Chart(updated))
        .unwrap();
    *merged.slides[1].notes_mut().unwrap() = "已修改".into();
    merged.slides.swap(0, 1);
    let d = reopen(&merged);
    assert_eq!(d.slides[0].notes(), "已修改");
    let Some(Graphic::Chart(chart)) = d.slides[0].shapes[2].graphic() else {
        panic!()
    };
    assert_eq!(chart.series[0].values[0], Some(820.));
    assert_eq!(d.slides[1].shapes[0].text, "未保存编辑");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides.len(), 1);
    assert_eq!(h.deck().slides[0].shapes[0].text, "未保存编辑");
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(reopen(h.deck()).slides[1].notes(), "甲的备注");
}

#[test]
fn thumbnail_multi_select_drag_duplicate_hide_delete_and_roundtrip() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let mut deck = h.deck().clone();
    deck.slides = ["A", "B", "C", "D"]
        .map(|name| {
            let mut page = Slide::blank();
            let mut title = object(2, 46.);
            title.text = name.into();
            page.shapes.push(title);
            *page.notes_mut().unwrap() = format!("备注 {name}");
            page
        })
        .to_vec();
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(4, "排序.pptx".into(), None, Body::Slides(reopen(&deck)));
    h.idle();
    let label = |h: &mut Harness, n: usize| {
        h.painted(
            &n.to_string(),
            Rect::from_min_max(pos2(0., 90.), pos2(35., 695.)),
        )
        .unwrap()
            + vec2(56., 23.)
    };
    let press = |h: &mut Harness, n, modifiers| {
        let pos = label(h, n);
        h.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            h.frame(vec![Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers,
            }]);
        }
        h.idle();
    };
    let order = |deck: &Deck| {
        deck.slides
            .iter()
            .map(|p| p.shapes[0].text.as_str())
            .collect::<String>()
    };
    press(&mut h, 1, Modifiers::NONE);
    press(&mut h, 3, Modifiers::SHIFT);
    assert!(h.tab().view.status.contains("已选 3 页"));
    press(&mut h, 2, Modifiers::COMMAND);
    assert!(h.tab().view.status.contains("已选 2 页"));
    assert!(!h.tab().dirty());
    let from = label(&mut h, 1);
    let to = label(&mut h, 4) + vec2(0., 28.);
    drag(&mut h, from, to - from, Modifiers::NONE);
    assert_eq!(order(h.deck()), "BDAC");
    assert_eq!(h.tab().view.index, 3);
    let third = label(&mut h, 3);
    h.press(third, PointerButton::Secondary);
    h.click_label("隐藏所选页");
    assert!(h.deck().slides[2..].iter().all(|s| s.scene.hidden));
    h.key(Key::D, Modifiers::COMMAND);
    let saved = reopen(h.deck());
    assert_eq!(order(&saved), "BDACAC");
    for page in &saved.slides {
        assert_eq!(page.notes(), format!("备注 {}", page.shapes[0].text));
    }
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(order(h.deck()), "BDAC");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(order(h.deck()), "BDACAC");
    press(&mut h, 1, Modifiers::NONE);
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(order(h.deck()), "BDACAC");
    press(&mut h, 1, Modifiers::NONE);
    press(&mut h, 2, Modifiers::SHIFT);
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(order(&reopen(h.deck())), "ACAC");
}

#[test]
fn slide_sorter_edits_sections_and_multi_page_order_in_native_history() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let mut d = h.deck().clone();
    d.slides = ["甲", "乙", "丙", "丁", "戊", "己"]
        .map(|title| {
            let mut page = Slide::blank();
            *page.notes_mut().unwrap() = title.into();
            page
        })
        .to_vec();
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(4, "分节.pptx".into(), None, Body::Slides(reopen(&d)));
    h.idle();
    let order = |deck: &Deck| deck.slides.iter().map(|s| s.notes()).collect::<String>();
    h.click_label("浏览");
    h.key(Key::ArrowRight, Modifiers::SHIFT);
    assert!(h.tab().view.status.contains("已选 2 页"));
    assert!(!h.tab().dirty());
    let grid = Rect::from_min_max(pos2(10., 100.), pos2(1140., 690.));
    let start = h.painted("1", grid).unwrap() + vec2(50., -44.);
    let end = h.painted("4", grid).unwrap() + vec2(150., -44.);
    drag(&mut h, start, end - start, Modifiers::NONE);
    assert_eq!(order(h.deck()), "丙丁甲乙戊己");
    h.click_label("新增节");
    h.text("复盘");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.deck().sections()[1].pages, 3..6);
    assert_eq!(h.deck().sections()[1].name, "复盘");
    h.size = vec2(740., 640.);
    h.idle();
    h.click_label("复盘");
    assert!(h.tab().view.status.contains("已选 3 页"));
    h.right("复盘");
    h.click_label("上移节");
    let moved = reopen(h.deck());
    assert_eq!(order(&moved), "乙戊己丙丁甲");
    assert_eq!(moved.sections()[0].name, "复盘");
    // These shortcuts are disabled in the toolbar when all slides are
    // selected. They must neither regroup the deck nor add an undo entry.
    h.key(Key::A, Modifiers::COMMAND);
    assert!(h.tab().view.status.contains("已选 6 页"));
    for key in [Key::ArrowUp, Key::ArrowDown] {
        h.key(key, Modifiers::COMMAND);
        h.key(key, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(h.deck().sections(), moved.sections());
    }
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(order(h.deck()), "丙丁甲乙戊己");
    assert_eq!(h.deck().sections()[1].name, "复盘");
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(order(h.deck()), order(&moved));
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.tab().view.status.contains("幻灯片浏览"));
    assert!(
        h.painted("复盘", Rect::from_min_max(pos2(0., 90.), pos2(154., 590.)))
            .is_some()
    );
}

#[test]
fn trackpad_turns_once_in_editor_and_show_but_pans_a_zoomed_slide() {
    let wheel = |y| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(1., y),
        modifiers: Modifiers::NONE,
    };
    let mut h = canvas_harness();
    let tab = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[tab].body else {
        unreachable!()
    };
    d.slides.push(Slide::blank());
    let pointer = Event::PointerMoved(pos2(500., 365.));
    h.frame(vec![pointer.clone(), Event::ScrollBegan, wheel(-18.)]);
    assert_eq!(h.tab().view.index, 0);
    h.frame(vec![wheel(-45.)]);
    h.frame(vec![wheel(-160.)]);
    assert_eq!(h.tab().view.index, 1);
    h.frame(vec![Event::ScrollBegan, wheel(75.)]);
    assert_eq!(h.tab().view.index, 0);
    let side = Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(-90., 3.),
        modifiers: Modifiers::NONE,
    };
    h.app.home.files.page_swipes = PageSwipes::Horizontal;
    h.frame(vec![Event::ScrollBegan, wheel(-110.)]);
    assert_eq!(h.tab().view.index, 0);
    h.frame(vec![Event::ScrollBegan, side.clone()]);
    assert_eq!(h.tab().view.index, 1);
    h.app.home.files.page_swipes = PageSwipes::Off;
    h.frame(vec![Event::ScrollBegan, side]);
    assert_eq!(h.tab().view.index, 1);
    h.app.home.files.page_swipes = PageSwipes::Both;
    h.frame(vec![Event::ScrollBegan, wheel(75.)]);
    assert_eq!(h.tab().view.index, 0);
    h.app.tabs[tab].view.fit = false;
    h.app.tabs[tab].view.zoom = 2.0;
    h.idle();
    h.frame(vec![Event::ScrollBegan, wheel(-2000.)]);
    h.frame(vec![wheel(-150.)]);
    assert_eq!(h.tab().view.index, 0);
    h.key(Key::F5, Modifiers::SHIFT);
    assert!(h.app.presenting());
    h.frame(vec![pointer, Event::ScrollBegan, wheel(-80.)]);
    h.frame(vec![wheel(-95.)]);
    assert_eq!(h.tab().view.index, 1);
    h.frame(vec![Event::ScrollBegan, wheel(-75.)]);
    assert_eq!(h.tab().view.index, 2);
    h.frame(vec![Event::ScrollBegan, wheel(-75.)]);
    assert!(h.app.presenting());
    h.frame(vec![Event::ScrollBegan, wheel(55.)]);
    assert_eq!(h.tab().view.index, 1);
    assert!(!h.tab().dirty());
}

#[test]
fn notes_shortcut_and_hide_template_art_keep_content_and_visibility_independent() {
    let mut h = canvas_harness();
    let scene = &h.deck().slides[0].scene;
    assert_eq!(scene.underlay.len(), 1);
    let point = colors(&h.rendered().shapes, 0xcc5733)[0].0.right_bottom() + vec2(40., 30.);
    h.press(point, PointerButton::Secondary);
    h.click_label("演讲者备注");
    h.text("讲解要点");
    assert_eq!(h.deck().slides[0].notes(), "讲解要点");
    h.click_label("对象");
    h.click_label("隐藏背景图形");
    assert!(h.deck().slides[0].scene.underlay.is_empty());
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert!(!h.deck().slides[0].scene.hidden);
    let mut d = reopen(h.deck());
    assert!(d.slides[0].scene.suppressed_underlay.is_some());
    assert_eq!(d.slides[0].notes(), "讲解要点");
    d.slides[0].set_hidden(true);
    d.slides[0].set_template_art_hidden(false);
    let d = reopen(&d);
    assert!(d.slides[0].scene.suppressed_underlay.is_none());
    assert!(d.slides[0].scene.hidden);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].scene.underlay.len(), 1);
    assert_eq!(h.deck().slides[0].notes(), "讲解要点");
}

#[test]
fn presentation_font_replacement_groups_cells_and_locked_text_are_one_edit() {
    let mut h = canvas_harness();
    let mut d = h.deck().clone();
    for o in &mut d.slides[0].shapes {
        o.style.font = Some("Missing Office Face");
        o.text = "标题 Title".into();
    }
    assert!(d.slides[0].shapes[2].set_object_locked(true));
    d.slides[0].group_objects(&[0, 1]).unwrap();
    let mut table = SlideTable::new(2, 2).unwrap();
    table.cells[0][0].set_text("学校 School");
    table.cells[0][0].body.style.font = Some("Missing Office Face");
    table.cells[1][0].set_text("校区");
    table.cells[1][0].body.style.font = Some("Verdana");
    d.slides[1]
        .shapes
        .push(Shape::from_graphic([100., 50., 325., 131.], Graphic::Table(table)).unwrap());
    let mut single = object(20, 110.);
    single.text = "公告 Alert".into();
    single.style.font = Some("Missing Office Face");
    d.slides[1].shapes.push(single);
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(1, "字体.pptx".into(), None, Body::Slides(reopen(&d)));
    h.app.tabs[index].view.sidebar = false;
    h.size = vec2(1800., 680.);
    h.idle();
    let missing = |d: &Deck| {
        d.font_usage()
            .into_iter()
            .find(|u| u.family == "Missing Office Face")
            .map(|u| (u.slides, u.objects))
    };
    assert_eq!(missing(h.deck()), Some((2, 4)));
    h.click_label("替换字体");
    h.size = vec2(850., 640.);
    h.idle();
    h.click_label("选择目标字体");
    h.click_label("Arial");
    h.click_label("全部替换");
    assert_eq!(h.tab().at, 1);
    assert_eq!(missing(h.deck()), None);
    let saved = reopen(h.deck());
    let usage = saved.font_usage();
    assert!(
        usage
            .iter()
            .any(|u| u.family == "Arial" && u.slides == 2 && u.objects == 4)
    );
    let keep = saved.slides[0]
        .shapes
        .iter()
        .find(|o| o.object_locked())
        .unwrap();
    assert_eq!(
        keep.rich_text().unwrap().paragraphs[0].runs[0].latin,
        "Missing Office Face"
    );
    let Some(Graphic::Table(table)) = saved.slides[1].shapes[0].graphic() else {
        panic!()
    };
    assert_eq!(table.cells[0][0].body.text, "学校 School");
    assert_eq!(
        table.cells[1][0].body.rich_text().unwrap().paragraphs[0].runs[0].east_asian,
        "Verdana"
    );
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(missing(h.deck()), Some((2, 4)));
}

#[test]
fn text_box_layout_and_fonts_survive_reflow_and_roundtrip() {
    let mut h = canvas_harness();
    let first = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    h.press(first.center(), PointerButton::Primary);
    h.click_label("文字");
    h.click_label("文本框内自动换行");
    assert!(!h.deck().slides[0].shapes[0].text_box_style().wrap);
    h.key(Key::Escape, Modifiers::NONE);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.deck().slides[0].shapes[0].text_box_style().wrap);
    let mut deck = h.deck().clone();
    let mut item = object(2, 90.);
    let mut flow = item.text_box_style();
    flow.anchor = Anchor::Center;
    flow.line_percent = 150;
    flow.after = 7.5;
    item.style.font = Some("Arial");
    item.set_text_box_style(flow);
    deck.slides[0].shapes = vec![item];
    let mut deck = reopen(&deck);
    let s = &mut deck.slides[0].shapes[0];
    assert!(s.text_box_style() == flow);
    assert_eq!(s.rich_text().unwrap().paragraphs[0].runs[0].latin, "Arial");
    s.text.push_str("\n第二段");
    s.style.font = Some("Verdana");
    s.style.color = 0x662233;
    s.sync_text();
    flow.wrap = false;
    flow.anchor = Anchor::Bottom;
    flow.before = 6.;
    s.set_text_box_style(flow);
    let mut deck = reopen(&deck);
    let s = &mut deck.slides[0].shapes[0];
    assert!(s.text_box_style() == flow);
    assert_eq!(s.text, "标题\n第二段");
    for p in &s.rich_text().unwrap().paragraphs {
        assert!((p.line_height - 1.8).abs() < 0.001);
        assert_eq!((p.before, p.after), (6., 7.5));
        assert_eq!(p.runs[0].latin, "Verdana");
        assert_eq!(p.runs[0].east_asian, "Verdana");
        assert_eq!(p.runs[0].style.color, 0x662233);
    }
    flow.line_percent = 100;
    flow.after = 0.;
    s.set_text_box_style(flow);
    assert!(reopen(&deck).slides[0].shapes[0].text_box_style() == flow);
}

#[test]
fn list_controls_and_format_brush_keep_content_and_live_numbering() {
    let mut h = canvas_harness();
    let mut d = h.deck().clone();
    let first = &mut d.slides[0].shapes[0];
    first.text = "甲\n乙".into();
    first.style.size = 15.;
    first.style.bold = true;
    first.set_text_list(TextList::Bullet);
    first.set_fill(Some(0x337766));
    first.set_text_box_style(TextBoxStyle {
        after: 5.,
        ..Default::default()
    });
    d.slides[0].shapes[1].text = "一\n二\n三".into();
    let index = h.app.current.unwrap();
    h.app.tabs[index] = Tab::new(1, "格式刷.pptx".into(), None, Body::Slides(reopen(&d)));
    h.app.tabs[index].view.sidebar = false;
    h.idle();
    let source = colors(&h.rendered().shapes, 0x337766)[0].0.center();
    let target = colors(&h.rendered().shapes, 0xcc5733)[0].0.center();
    h.press(source, PointerButton::Primary);
    assert_eq!(h.deck().slides[0].shapes[0].text_list(), TextList::Bullet);
    h.click_label("文字");
    h.click_label("1. 编号");
    h.key(Key::Escape, Modifiers::NONE);
    if h.tab().view.selection.is_none() {
        h.press(source, PointerButton::Primary);
    }
    assert_eq!(h.deck().slides[0].shapes[0].text_list(), TextList::Numbered);
    h.click_label("格式刷");
    h.press(target, PointerButton::Primary);
    let mut d = reopen(h.deck());
    let t = &mut d.slides[0].shapes[1];
    assert_eq!((t.text.as_str(), t.x, t.y), ("一\n二\n三", 444., 48.));
    assert_eq!(t.fill, Some(0x337766));
    assert!(t.style.bold);
    assert_eq!((t.style.size, t.text_box_style().after), (15., 5.));
    assert_eq!(t.text_list(), TextList::Numbered);
    assert_eq!(
        t.rich_text().unwrap().paragraphs[2].bullet.as_deref(),
        Some("3.")
    );
    t.text.push_str("\n四");
    t.sync_text();
    assert_eq!(
        t.rich_text().unwrap().paragraphs[3].bullet.as_deref(),
        Some("4.")
    );
    let mut d = reopen(&d);
    let t = &mut d.slides[0].shapes[1];
    assert_eq!(
        t.rich_text().unwrap().paragraphs[3].bullet.as_deref(),
        Some("4.")
    );
    t.set_text_list(TextList::None);
    let d = reopen(&d);
    assert!(
        d.slides[0].shapes[1]
            .rich_text()
            .unwrap()
            .paragraphs
            .iter()
            .all(|p| { p.bullet.is_none() && p.left == 0. && p.indent == 0. })
    );
    h.key(Key::Z, Modifiers::COMMAND);
    let t = &h.deck().slides[0].shapes[1];
    assert_eq!(t.text_list(), TextList::None);
    assert_eq!(t.fill, Some(0xcc5733));
}

#[test]
fn edit_a_group_member_by_double_click_without_splitting_the_group() {
    let mut h = canvas_harness();
    let index = h.app.current.unwrap();
    let mut deck = h.deck().clone();
    let slide = &mut deck.slides[0];
    slide.shapes = vec![object(2, 35.), object(3, 207.), object(4, 390.)];
    slide.group_objects(&[0, 1]).unwrap();
    slide.group_objects(&[0, 1]).unwrap();
    h.app.tabs[index] = Tab::new(5, "组内改稿.pptx".into(), None, Body::Slides(reopen(&deck)));
    h.app.tabs[index].view.sidebar = false;
    h.idle();
    let second = colors(&h.rendered().shapes, 0xcc5733)[1].0.center();
    h.press(second, PointerButton::Primary);
    h.press(second, PointerButton::Primary);
    assert!(h.tab().view.inspector.visible());
    h.text("组内改稿");
    let saved = reopen(h.deck());
    assert_eq!(saved.slides[0].shapes.len(), 1);
    let group = saved.slides[0].shapes[0].design.group.as_ref().unwrap();
    let inner = &group.objects[0].design.group.as_ref().unwrap().objects;
    assert_eq!(inner[0].text, "标题");
    assert_eq!(inner[1].text, "组内改稿");
    assert_eq!(group.objects[1].text, "标题");
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(!h.tab().dirty());
}

#[test]
fn native_groups_roundtrip_retain_editable_children_and_undo() {
    let mut h = canvas_harness();
    let tab = h.app.current.unwrap();
    let mut d = h.deck().clone();
    for (i, o) in d.slides[0].shapes.iter_mut().enumerate() {
        Arc::make_mut(&mut o.design).id = i as u32 + 2;
        o.text = format!("正文 {i}");
    }
    let mut imported = reopen(&d);
    imported.slides[0].shapes[1].text = "修改过的标题".into();
    h.app.tabs[tab] = Tab::new(2, "分组.pptx".into(), None, Body::Slides(imported));
    h.idle();
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::G, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 1);
    assert!(h.deck().slides[0].shapes[0].is_group());
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    h.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::ArrowRight, Modifiers::SHIFT);
    let saved = reopen(h.deck());
    assert!(saved.slides[0].shapes[0].is_group());
    h.app.tabs[tab] = Tab::new(3, "分组.pptx".into(), None, Body::Slides(saved));
    h.idle();
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::G, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert!(h.tab().view.objects.multiple());
    let children = &reopen(h.deck()).slides[0].shapes;
    for (i, o) in children.iter().enumerate() {
        assert!(o.editable);
        assert_eq!(o.shape_id(), i as u32 + 2);
        assert!((o.x - d.slides[0].shapes[i].x - 10.).abs() < 0.001);
    }
    assert_eq!(children[1].text, "修改过的标题");
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.deck().slides[0].shapes[0].is_group());
}

#[test]
fn nested_groups_copy_and_split_preserve_layers_and_transforms() {
    let h = canvas_harness();
    let mut d = h.deck().clone();
    d.slides[0].shapes = vec![object(2, 20.), object(3, 200.), object(4, 320.)];
    let mut d = reopen(&d);
    let s = &mut d.slides[0];
    let grouped = s.group_objects(&[2, 0]).unwrap();
    assert_eq!(grouped, 1);
    assert_eq!(s.shapes[0].shape_id(), 3);
    s.group_objects(&[0, 1]).unwrap();
    s.duplicate_objects(&[0], [20., 30.]).unwrap();
    let mut d = reopen(&d);
    let s = &mut d.slides[0];
    assert_eq!(s.shapes.len(), 2);
    s.ungroup_object(1).unwrap();
    assert!(s.shapes[2].is_group());
    let inner = &mut s.shapes[2];
    inner.w *= 1.5;
    Arc::make_mut(&mut inner.design).rotation = 90.;
    Arc::make_mut(&mut inner.design).flip_x = true;
    let (cx, cy) = (inner.x + inner.w / 2., inner.y + inner.h / 2.);
    s.ungroup_object(2).unwrap();
    s.shapes[2].text = "仅改副本".into();
    let d = reopen(&d);
    let shapes = &d.slides[0].shapes;
    let old = &shapes[0].design.group.as_ref().unwrap().objects[1]
        .design
        .group
        .as_ref()
        .unwrap()
        .objects;
    assert_eq!(old[0].text, "标题");
    let copy = &shapes[2];
    assert!(copy.shape_id() > 6 && copy.shape_id() != shapes[3].shape_id());
    assert_eq!(copy.text, "仅改副本");
    assert!(copy.design.flip_x && (copy.design.rotation - 90.).abs() < 0.001);
    assert!((copy.w - 168.).abs() < 0.001 && (copy.h - 48.).abs() < 0.001);
    assert!((copy.x + 84. - cx).abs() < 0.001 && (copy.y + 24. - cy - 225.).abs() < 0.001);
}

fn drag(h: &mut Harness, start: Location, d: Delta, mods: Modifiers) {
    h.frame(vec![Event::PointerMoved(start)]);
    h.frame(vec![Event::PointerButton {
        pos: start,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: mods,
    }]);
    for i in 1..=5 {
        let out = h.ctx.run(
            FrameInput {
                time: Some(h.ctx.frame_id() as f64 / 60.),
                screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
                modifiers: mods,
                events: vec![Event::PointerMoved(start + d * (i as f32 / 5.))],
                ..Default::default()
            },
            |ctx| h.app.draw(ctx),
        );
        assert!(!out.shapes.is_empty());
    }
    h.frame(vec![Event::PointerButton {
        pos: start + d,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: mods,
    }]);
    h.idle();
}
#[test]
fn slide_object_all_handles_anchor_opposite_edge_and_undo_each_gesture() {
    for (x, y) in [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ] {
        let mut h = canvas_harness();
        let (r, _) = colors(&h.rendered().shapes, 0xcc5733)[0];
        h.click(r.center().x, r.center().y);
        assert_eq!(h.tab().view.selection, Some(0));
        let zoom = h.tab().view.zoom;
        let mode = vec2(x as f32, y as f32);
        drag(
            &mut h,
            r.center() + mode * r.size() * 0.5,
            mode * 10. * zoom,
            Modifiers {
                alt: true,
                ..Default::default()
            },
        );
        let o = &h.deck().slides[0].shapes[0];
        assert!(
            (o.w - (112. + 10. * mode.x.abs())).abs() < 0.05,
            "{x} {y} width {}",
            o.w
        );
        assert!(
            (o.h - (48. + 10. * mode.y.abs())).abs() < 0.05,
            "{x} {y} height {}",
            o.h
        );
        assert!((o.x - (100. + 10. * mode.x.min(0.))).abs() < 0.05);
        assert!((o.y - (48. + 10. * mode.y.min(0.))).abs() < 0.05);
        assert_eq!(h.tab().at, 1);
        h.key(Key::Z, Modifiers::COMMAND);
        let o = &h.deck().slides[0].shapes[0];
        assert_eq!([o.x, o.y, o.w, o.h], [100., 48., 112., 48.]);
    }
}
#[test]
fn slide_multiselect_nudge_duplicate_reorder_and_delete_do_not_change_page() {
    let mut h = canvas_harness();
    let objects = colors(&h.rendered().shapes, 0xcc5733);
    let p = objects[0].0.center();
    h.click(p.x, p.y);
    let q = objects[1].0.center();
    h.frame(vec![Event::PointerMoved(q)]);
    for pressed in [true, false] {
        h.frame(vec![Event::PointerButton {
            pos: q,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::SHIFT,
        }]);
    }
    h.idle();
    h.key(Key::ArrowDown, Modifiers::SHIFT);
    h.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(h.tab().view.index, 0);
    let objs = &h.deck().slides[0].shapes;
    assert_eq!([objs[0].y, objs[1].y, objs[2].y], [58., 58., 108.]);
    assert_eq!([objs[0].x, objs[1].x, objs[2].x], [101., 445., 635.]);
    h.key(Key::D, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 5);
    h.key(Key::ArrowDown, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.deck().slides[0].shapes[0].x, 115.);
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert_eq!(h.deck().slides[0].scene.underlay[0].x, 100.);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 5);
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::Backspace, Modifiers::NONE);
    assert!(h.deck().slides[0].shapes.is_empty());
    assert_eq!(h.deck().slides[0].scene.underlay.len(), 1);
}
#[test]
fn command_drag_copies_only_on_release_and_preserves_the_selection_on_cancel() {
    let mut h = canvas_harness();
    let all = colors(&h.rendered().shapes, 0xcc5733);
    let [a, b, c] = [0, 1, 2].map(|j| all[j].0.center());
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::COMMAND,
    };
    h.press(a, PointerButton::Primary);
    h.frame(vec![Event::PointerMoved(b), button(b, true)]);
    h.frame(vec![button(b + vec2(1., 1.), false)]);
    h.idle();
    assert_eq!(h.tab().view.selection, Some(1));
    assert!(h.tab().view.objects.multiple());
    for cancel in [false, true] {
        h.frame(vec![Event::PointerMoved(c), button(c, true)]);
        h.frame(vec![Event::PointerMoved(c + vec2(12., 23.))]);
        if cancel {
            h.key(Key::Escape, Modifiers::NONE);
        }
        let end = if cancel { c + vec2(18., 32.) } else { c };
        h.frame(vec![button(end, false)]);
        h.idle();
        assert_eq!(h.deck().slides[0].shapes.len(), 3);
        assert_eq!(h.tab().view.selection, Some(1));
        assert!(h.tab().view.objects.multiple());
        assert!(!h.tab().dirty());
    }
    let z = h.tab().view.zoom;
    drag(
        &mut h,
        a,
        vec2(21., 85.) * z,
        Modifiers {
            alt: true,
            ..(Modifiers::COMMAND | Modifiers::SHIFT)
        },
    );
    let items = &h.deck().slides[0].shapes;
    assert_eq!(items.len(), 5);
    assert_eq!(h.tab().view.selection, Some(4));
    assert!(h.tab().view.objects.multiple());
    for j in 0..2 {
        assert_eq!(items[j].y, 48.);
        assert!((items[j + 3].x - items[j].x).abs() < 0.01);
        assert!((items[j + 3].y - 133.).abs() < 0.01);
        assert_ne!(items[j + 3].shape_id(), items[j].shape_id());
    }
    let saved = reopen(h.deck());
    assert_eq!(saved.slides[0].shapes.len(), 5);
    assert!((saved.slides[0].shapes[4].y - 133.).abs() < 0.01);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert!(!h.tab().dirty());

    // A fast command-drag can cross the threshold on mouse-up. Without
    // Alt, the new copy aligns with the centre of the third shape.
    h.frame(vec![Event::PointerMoved(a), button(a, true)]);
    h.frame(vec![button(a + vec2(0., 85.) * z, false)]);
    h.idle();
    assert!((h.deck().slides[0].shapes[3].y - 132.).abs() < 0.01);
    h.key(Key::Z, Modifiers::COMMAND);

    let tab = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[tab].body else {
        unreachable!()
    };
    Arc::make_mut(&mut d.slides[0].shapes[2].design).placeholder = Some("title".into());
    h.idle();
    drag(&mut h, c, vec2(0., 28.), Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert_eq!(h.deck().slides[0].shapes[2].y, 108.);
    assert!(
        h.app
            .toast
            .as_ref()
            .is_some_and(|t| t.0.contains("无法拖动复制"))
    );
    assert!(!h.tab().dirty());
}

#[test]
fn spacing_guides_and_axis_lock_move_only_the_selection() {
    let mut h = canvas_harness();
    let third = colors(&h.rendered().shapes, 0xcc5733)[2].0.center();
    let scale = h.tab().view.zoom;
    drag(&mut h, third, vec2(-361., -60.) * scale, Modifiers::NONE);
    let o = &h.deck().slides[0].shapes;
    assert!((o[2].x - 272.).abs() < 0.01);
    assert!((o[2].y - 48.).abs() < 0.01);
    h.key(Key::A, Modifiers::COMMAND);
    let pt = colors(&h.rendered().shapes, 0xcc5733)[0].0.center();
    drag(&mut h, pt, vec2(38., 11.) * scale, Modifiers::SHIFT);
    let moved = &h.deck().slides[0].shapes;
    assert!(moved.iter().all(|o| (o.y - 48.).abs() < 0.01));
    assert!((moved[0].x - 138.).abs() < 0.01);
    assert!((moved[1].x - moved[2].x - 172.).abs() < 0.01);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!((h.deck().slides[0].shapes[0].x - 100.).abs() < 0.01);
}

#[test]
fn thumbnail_drag_holds_at_both_edges_and_escape_cancels() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let tab = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[tab].body else {
        unreachable!()
    };
    d.slides = vec![Slide::blank(); 14];
    d.slides[0].shapes.push(object(2, 36.));
    h.idle();
    let rail = h
        .rendered()
        .shapes
        .iter()
        .find_map(|s| {
            let Primitive::Text(t) = &s.shape else {
                return None;
            };
            (t.paragraph.text() == "1" && t.visual_bounding_rect().center().x < 40.)
                .then_some(s.clip_rect)
        })
        .unwrap();
    let point = |h: &mut Harness, n: &str| h.painted(n, rail).unwrap() + vec2(65., 23.);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    for (from, to, y, cancel) in [
        ("1", "14", rail.bottom() + 18., false),
        ("14", "1", rail.top() - 18., true),
        ("14", "1", rail.top() - 18., false),
    ] {
        let start = point(&mut h, from);
        h.frame(vec![Event::PointerMoved(start), button(start, true)]);
        h.frame(vec![Event::PointerMoved(pos2(start.x, y))]);
        for _ in 0..56 {
            h.frame(vec![]);
        }
        assert!(h.painted(to, rail).is_some(), "未能滚到第 {to} 页");
        if cancel {
            h.key(Key::Escape, Modifiers::SHIFT);
        }
        let end = pos2(start.x, y.clamp(rail.top() + 2., rail.bottom() - 2.));
        h.frame(vec![button(end, false)]);
        h.idle();
        let active = if cancel { from } else { to }.parse::<usize>().unwrap() - 1;
        assert_eq!(h.tab().view.index, active);
        assert_eq!(h.deck().slides[active].shapes.len(), 1);
        if cancel {
            h.key(Key::End, Modifiers::NONE);
        }
    }
}

#[test]
fn scrolling_the_thumbnail_rail_does_not_turn_the_slide_or_skip_keyboard_reveal() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let tab = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[tab].body else {
        unreachable!()
    };
    d.slides = vec![Slide::blank(); 225];
    h.idle();
    let rail = Rect::from_min_max(pos2(0., 90.), pos2(42., 700.));
    assert!(h.painted("1", rail).is_some());
    h.frame(vec![
        Event::PointerMoved(pos2(68., 252.)),
        Event::ScrollBegan,
    ]);
    for _ in 0..6 {
        h.frame(vec![Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -85.),
            modifiers: Modifiers::NONE,
        }]);
    }
    h.idle();
    assert_eq!(h.tab().view.index, 0);
    assert!(h.painted("1", rail).is_none());
    let pt = h.painted("7", rail).unwrap() + vec2(45., 20.);
    h.press(pt, PointerButton::Primary);
    assert_eq!(h.tab().view.index, 6);
    h.key(Key::End, Modifiers::NONE);
    h.idle();
    assert_eq!(h.tab().view.index, 224);
    assert!(h.painted("225", rail).is_some());
    assert!(!h.tab().dirty());
}

#[test]
fn slide_snap_and_aspect_use_original_geometry() {
    let mut h = canvas_harness();
    let r = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    let s = h.tab().view.zoom;
    let off = 400. - 100. - 112. / 2. - 2.;
    drag(&mut h, r.center(), vec2(off * s, 0.), Modifiers::NONE);
    assert!((h.deck().slides[0].shapes[0].x - 344.).abs() < 0.01);
    let r = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    drag(&mut h, r.max, vec2(52., 14.), Modifiers::SHIFT);
    let o = &h.deck().slides[0].shapes[0];
    assert!(o.w > 112.);
    assert!((o.w / o.h - 112. / 48.).abs() < 0.001);
}

#[test]
fn grouped_rotated_links_skip_hidden_pages_and_preserve_builds() {
    let mut first = Slide::blank();
    let mut parent = object(2, 100.);
    // At 90 degrees the right half of the group is its lower half.
    let label = Shape::textbox(52., 0., 48., 50., "下一页");
    let mut link = label;
    Arc::make_mut(&mut link.design).jump = Some(Jump::Next);
    let d = Arc::make_mut(&mut parent.design);
    d.rotation = 90.;
    d.group = Some(qingban::office::slides::Group {
        space: [0., 0., 100., 50.],
        objects: vec![link],
    });
    first.shapes = vec![parent, object(4, 300.)];
    Arc::make_mut(&mut first.scene).animation.steps = vec![
        Step::default(),
        step(vec![effect(4, Change::Wipe(Direction::Right))]),
    ];
    let mut middle = Slide::blank();
    Arc::make_mut(&mut middle.scene).hidden = true;
    let mut last = Slide::blank();
    let mut master = object(2, 400.);
    Arc::make_mut(&mut master.design).jump = Some(Jump::Back);
    Arc::make_mut(&mut last.scene).underlay.push(master);
    let mut h = scene(vec![first, middle, last]);
    h.idle();
    h.click(156., 110.);
    assert_eq!(h.tab().view.index, 2);
    h.idle();
    h.click(440., 68.);
    assert_eq!(h.tab().view.index, 0);
    assert!(h.app.presentation_trace().unwrap().contains("step=0 "));
    h.click(156., 50.);
    assert_eq!(h.tab().view.index, 0);
    assert!(h.app.presentation_trace().unwrap().contains("step=1 "));
    assert!(!h.tab().dirty());
}

#[test]
fn link_on_hidden_animation_target_is_not_active_until_revealed() {
    let mut a = Slide::blank();
    let mut link = object(7, 20.);
    Arc::make_mut(&mut link.design).jump = Some(Jump::Last);
    a.shapes.push(link);
    Arc::make_mut(&mut a.scene).animation.steps = vec![
        Step::default(),
        step(vec![effect(7, Change::Wipe(Direction::Right))]),
    ];
    let mut h = scene(vec![a, Slide::blank(), Slide::blank()]);
    h.idle();
    h.click(120., 70.);
    assert_eq!(h.tab().view.index, 0);
    h.click(120., 70.);
    assert_eq!(h.tab().view.index, 0);
    h.click(120., 70.);
    assert_eq!(h.tab().view.index, 2);
}

#[test]
fn rotation_grip_and_local_resize_are_independent_undo_gestures() {
    let mut h = canvas_harness();
    let r = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    h.click(r.center().x, r.center().y);
    let zoom = h.tab().view.zoom;
    let grip = r.center() - vec2(0., r.height() * 0.5 + 22.);
    let target = r.center() + vec2(r.height() * 0.5 + 22., 0.);
    drag(
        &mut h,
        grip,
        target - grip,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    let o = &h.deck().slides[0].shapes[0];
    assert_eq!(o.design.rotation, 90.);
    assert_eq!(h.tab().at, 1);
    // At +90°, the right handle is now below the center.
    let handle = r.center() + vec2(0., r.width() * 0.5);
    drag(&mut h, handle, vec2(0., 24. * zoom), Modifiers::default());
    let o = &h.deck().slides[0].shapes[0];
    assert!((o.w - 136.).abs() < 0.05 && (o.h - 48.).abs() < 0.05);
    assert!((o.x + o.w * 0.5 - 156.).abs() < 0.05);
    assert!((o.y + o.h * 0.5 - o.w * 0.5 - 16.).abs() < 0.05);
    assert_eq!(h.tab().at, 2);
    h.key(Key::Z, Modifiers::COMMAND);
    let o = &h.deck().slides[0].shapes[0];
    assert_eq!([o.w, o.h, o.design.rotation], [112., 48., 90.]);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes[0].design.rotation, 0.);
}

#[test]
fn private_jump_and_build_previews_do_not_advance_or_unblank_the_audience() {
    let mut page = Slide::blank();
    page.shapes.push(object(1, 40.));
    page.add_build(0, BuildKind::Fade, 300).unwrap();
    let mut end = Slide::blank();
    end.shapes.push(object(2, 200.));
    end.shapes[0].fill = Some(0x006674);
    end.transition_mut().after = Some(12.);
    *end.notes_mut().unwrap() = "讲者私有".into();
    let mut h = scene(vec![page, end]);
    click(&mut h, 3., Key::P);
    let s = h.app.speaker_page().unwrap();
    let mut previews = SlidePreviews::new(CanvasContext::default());
    assert_eq!(s.preview(true), PreviewTarget::Build(1));
    assert_eq!(s.preview(false), PreviewTarget::Page(1));
    let slots = [
        Rect::from_min_size(pos2(0., 0.), vec2(400., 225.)),
        Rect::from_min_size(pos2(400., 0.), vec2(400., 225.)),
    ];
    let draws = previews.render(&s, h.size, 1., slots, s.preview(true));
    assert!(colors(&draws, 0x006674).is_empty());
    let red = colors(&draws, 0xcc5733);
    assert_eq!(red.len(), 1);
    assert!(red[0].0.left() > 400.);
    let draws = previews.render(&s, h.size, 1., slots, s.preview(false));
    assert_eq!(colors(&draws, 0x006674).len(), 1);
    assert!(colors(&draws, 0xcc5733).is_empty());
    assert!(colors(&paint(&mut h, 3.2), 0xcc5733).is_empty());
    click(&mut h, 4., Key::B);
    h.app.speaker_jump(999);
    paint(&mut h, 4.1);
    assert_eq!(h.tab().view.index, 0);
    h.app.speaker_jump(1);
    let dark = paint(&mut h, 7.);
    assert!(colors(&dark, 0x006674).is_empty());
    let s = h.app.speaker_page().unwrap();
    assert!(s.black);
    assert_eq!(s.notes, "讲者私有");
    assert_eq!(s.preview(true), PreviewTarget::End);
    assert_eq!(s.countdown(55.), Some(12));
    click(&mut h, 60., Key::B);
    assert_eq!(colors(&paint(&mut h, 63.), 0x006674).len(), 1);
    assert_eq!(h.app.speaker_page().unwrap().countdown(63.), Some(9));
    assert!(!h.tab().dirty());
}

#[test]
fn presenter_laser_uses_the_current_image_not_the_slot_or_the_next_slide() {
    let mut h = scene(vec![Slide::blank(), Slide::blank()]);
    click(&mut h, 1., Key::P);
    let key = h.app.speaker_key().unwrap();
    let slot = Rect::from_min_size(pos2(20., 80.), vec2(400., 320.));
    let image = h.app.speaker_page().unwrap().preview_rect(slot);
    assert_eq!(image.size(), vec2(400., 225.));
    assert!(!h.app.speaker_point(key, slot.min, image, 1.1));
    let at = image.min + image.size() * vec2(0.25, 0.75);
    assert!(h.app.speaker_point(key, at, image, 1.2));
    assert_eq!(h.app.speaker_key(), Some(key));
    let point = colors(&paint(&mut h, 1.3), 0xe52828);
    assert_eq!(point.len(), 1);
    assert_eq!(point[0].0.center(), pos2(200., 337.5));
    assert_eq!(h.app.speaker_marker(), Some((vec2(0.25, 0.75), 1.)));
    assert_eq!(h.tab().view.index, 0);
    paint(&mut h, 2.28);
    assert!((h.app.speaker_marker().unwrap().1 - 0.5).abs() < 1e-5);
    assert_eq!(paint(&mut h, 2.45).len(), 2);
    assert!(h.app.speaker_marker().is_none());
    assert!(h.app.speaker_point(key, at, image, 2.5));
    h.app.clear_speaker_pointer();
    assert!(colors(&paint(&mut h, 2.6), 0xe52828).is_empty());
    assert!(h.app.speaker_point(key, at, image, 2.7));
    click(&mut h, 2.8, Key::B);
    assert!(
        !h.app
            .speaker_point(h.app.speaker_key().unwrap(), at, image, 2.9)
    );
    assert_eq!(paint(&mut h, 3.).len(), 1);
    click(&mut h, 3.1, Key::B);
    assert!(colors(&paint(&mut h, 3.2), 0xe52828).is_empty());
    let before = h.app.speaker_key().unwrap();
    assert!(h.app.speaker_point(before, at, image, 3.3));
    click(&mut h, 3.4, Key::PageDown);
    assert!(!h.app.speaker_point(before, at, image, 3.5));
    assert!(colors(&paint(&mut h, 3.6), 0xe52828).is_empty());
    assert_eq!(h.tab().view.index, 1);
    assert!(!h.tab().dirty());
}

#[test]
fn slide_exact_dimensions_respect_ratio_history_and_unedited_precision() {
    let mut h = canvas_harness();
    let tab = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[tab].body else {
        unreachable!()
    };
    d.slides[0].shapes[0].x = 100.12345;
    let r = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    h.press(r.right_bottom() + vec2(66., 30.), PointerButton::Secondary);
    h.click_label("切换、动画和备注");
    h.click_label("对象");
    let r = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    h.press(r.center(), PointerButton::Primary);
    h.click_label("X  100.12");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.deck().slides[0].shapes[0].x, 100.12345);
    assert!(!h.tab().dirty());
    h.click_label("锁定宽高比");
    h.click_label("宽  112");
    h.text("168");
    h.key(Key::Enter, Modifiers::NONE);
    let shape = &h.deck().slides[0].shapes[0];
    assert_eq!(
        (shape.x, shape.y, shape.w, shape.h),
        (100.12345, 48., 168., 72.)
    );
    assert!(h.tab().dirty());
    h.key(Key::Z, Modifiers::COMMAND);
    let shape = &h.deck().slides[0].shapes[0];
    assert_eq!((shape.w, shape.h), (112., 48.));
    // The inspector also paints a 15pt swatch in the shape's fill color.
    let r = colors(&h.rendered().shapes, 0xcc5733)
        .into_iter()
        .find(|(r, _)| r.width() > 80.)
        .expect("the selected object on the slide")
        .0;
    assert_eq!(h.tab().view.selection, Some(0));
    assert!(!h.tab().view.editing);
    let amount = vec2(56., 0.) * h.tab().view.zoom;
    drag(&mut h, r.right_center(), amount, Modifiers::NONE);
    let shape = &h.deck().slides[0].shapes[0];
    assert!(
        (shape.w - 168.).abs() < 0.03 && (shape.h - 72.).abs() < 0.03,
        "rect {r:?} -> {:?}",
        [shape.x, shape.y, shape.w, shape.h]
    );
    assert!((shape.y - 36.).abs() < 0.03);
}

#[test]
fn marquee_reverse_add_and_cancel_exclude_locked_hidden_and_master_shapes() {
    let mut h = canvas_harness();
    let tab = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[tab].body else {
        unreachable!()
    };
    let mut locked = object(8, 320.);
    Arc::make_mut(&mut locked.design).locked = true;
    let mut concealed = object(9, 240.);
    Arc::make_mut(&mut concealed.design).hidden = true;
    d.slides[0].shapes.extend([locked, concealed]);
    let r = colors(&h.rendered().shapes, 0xcc5733);
    let pad = vec2(19., 19.);
    let start = r[1].0.max + pad;
    let end = r[0].0.min - pad;
    drag(&mut h, start, end - start, Modifiers::NONE);
    assert_eq!(h.tab().view.selection, Some(1));
    assert!(h.tab().view.status.contains("已选 2 个对象"));
    assert!(!h.tab().dirty());
    let third = r[2].0.expand(20.);
    drag(&mut h, third.min, third.size(), Modifiers::SHIFT);
    assert_eq!(h.tab().view.selection, Some(2));
    assert!(h.tab().view.status.contains("已选 3 个对象"));
    let press = |pressed| Event::PointerButton {
        pos: if pressed { end } else { start },
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(end), press(true)]);
    h.frame(vec![Event::PointerMoved(start)]);
    h.key(Key::Escape, Modifiers::NONE);
    h.frame(vec![press(false)]);
    h.idle();
    assert_eq!(h.tab().view.selection, Some(2));
    assert!(!h.tab().dirty());
    h.key(Key::ArrowRight, Modifiers::NONE);
    let slide = &h.deck().slides[0];
    assert_eq!(
        slide.shapes.iter().map(|o| o.x).collect::<Vec<_>>(),
        [101., 445., 636., 320., 240.]
    );
    assert_eq!(slide.scene.underlay[0].x, 100.);
}

#[test]
fn marquee_uses_rotated_bounds_and_the_mouse_up_position() {
    let mut h = canvas_harness();
    let r = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    let tab = h.app.current.unwrap();
    let Body::Slides(d) = &mut h.app.tabs[tab].body else {
        unreachable!()
    };
    Arc::make_mut(&mut d.slides[0].shapes[0].design).rotation = 90.;
    h.idle();
    let short = r.expand(8.);
    drag(&mut h, short.min, short.size(), Modifiers::NONE);
    assert_eq!(h.tab().view.selection, None);
    let cover = Rect::from_center_size(r.center(), vec2(r.height(), r.width())).expand(8.);
    for pressed in [true, false] {
        let pos = if pressed { cover.max } else { cover.min };
        h.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    assert_eq!(h.tab().view.selection, Some(0));
    assert!(!h.tab().dirty());
}

#[test]
fn arrange_menu_and_inspector_share_the_same_aspect_lock() {
    let mut h = canvas_harness();
    h.size = vec2(830., 555.);
    let object = colors(&h.rendered().shapes, 0xcc5733)[0].0;
    h.press(object.center(), PointerButton::Primary);
    h.click_label("排列");
    h.click_label("锁定宽高比");
    h.click_label("高  48");
    h.text("72");
    h.key(Key::Enter, Modifiers::NONE);
    let shape = &h.deck().slides[0].shapes[0];
    assert_eq!((shape.w, shape.h), (168., 72.));
    if Popup::is_any_open(&h.ctx) {
        h.key(Key::Escape, Modifiers::NONE);
    }
    h.click(665., 65.);
    h.click_label("对象");
    h.click_label("宽  168");
    h.text("140");
    h.key(Key::Enter, Modifiers::NONE);
    let shape = &h.deck().slides[0].shapes[0];
    assert_eq!((shape.w, shape.h), (140., 60.));
}

#[test]
fn presentation_buttons_do_not_move_or_clip_with_object_selection() {
    for width in [830., 897., 944., 1040., 1160., 1200., 1500.] {
        let mut h = canvas_harness();
        h.size = vec2(width, 555.);
        h.idle();
        let play = |h: &mut Harness| {
            h.rendered()
                .shapes
                .into_iter()
                .find_map(|d| match d.shape {
                    Primitive::Quad { rect, fill, .. } if fill == GREEN && rect.height() == 31. => {
                        assert_eq!(d.clip_rect.intersect(rect), rect);
                        assert_eq!(rect.right(), width - workspace::TOOLBAR_RIGHT);
                        Some(rect)
                    }
                    _ => None,
                })
                .expect("play button")
        };
        let before = play(&mut h);
        let object = colors(&h.rendered().shapes, 0xcc5733)[0].0;
        h.press(object.center(), PointerButton::Primary);
        assert_eq!(h.tab().view.selection, Some(0));
        assert_eq!(play(&mut h), before);
        if width == 830. {
            // A narrow window keeps Arrange on the first strip and exposes
            // Insert Shape by scrolling; paging controls remain pinned.
            let arrange = h.painted("排列", Rect::EVERYTHING).unwrap();
            h.frame(vec![
                Event::PointerMoved(arrange),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(-1200., 0.),
                    modifiers: Modifiers::NONE,
                },
            ]);
            h.idle();
            h.click_label("形状");
            assert!(h.painted("矩形", Rect::EVERYTHING).is_some());
            h.key(Key::Escape, Modifiers::NONE);
            assert_eq!(play(&mut h), before);
        }
        h.press(before.left_center() - vec2(17., 0.), PointerButton::Primary);
        assert!(h.painted("切换", Rect::EVERYTHING).is_some(), "{width}");
        assert!(!h.app.presenting());
        h.press(before.left_center() + vec2(15., 0.), PointerButton::Primary);
        assert!(h.app.presenting(), "{width}");
    }
}

#[test]
fn footer_controls_use_native_fields_and_keep_the_first_page_hidden_after_reorder() {
    let mut h = canvas_harness();
    h.click_label("页脚与页码");
    h.click_label("幻灯片编号");
    h.click_label("首页不显示");
    h.click_label("全部应用");
    let mut d = reopen(h.deck());
    assert_eq!(d.slides[0].shapes.len(), 4);
    assert!(d.slides[0].shapes[3].design.hidden);
    assert!(d.slides[0].footer_settings().number);
    assert_eq!(d.slides[1].shapes[0].text, "2");
    assert_eq!(
        d.slides[1].shapes[0].design.placeholder.as_deref(),
        Some("sldNum")
    );
    assert_eq!(
        d.slides[1].shapes[0].rich_text().unwrap().paragraphs[0].runs[0]
            .field
            .as_deref(),
        Some("slidenum")
    );
    d.slides.swap(0, 1);
    d.refresh_numbers(0..2);
    assert!(d.slides[0].shapes[0].design.hidden);
    assert!(!d.slides[1].shapes[3].design.hidden);
    assert_eq!(d.slides[1].shapes[3].text, "2");
    let inserted = d.blank_after(1).unwrap();
    d.slides.push(inserted);
    let saved = reopen(&d);
    assert_eq!(saved.slides[2].shapes[0].text, "3");
    assert_eq!(saved.slides[1].shapes[3].text, "2");
    assert!(saved.slides[0].shapes[0].design.hidden);
    assert_eq!(saved.slides[1].shapes[0].text, "标题");
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert!(h.deck().slides[1].shapes.is_empty());
}
#[test]
fn single_slide_footer_changes_preserve_handwritten_text_and_fixed_or_live_dates() {
    let h = canvas_harness();
    let mut d = h.deck().clone();
    let mut manual = Shape::textbox(500., 435., 60., 24., "1");
    Arc::make_mut(&mut manual.design).name = "幻灯片编号".to_string();
    d.slides[0].shapes.push(manual);
    let mut settings = SlideFooter {
        footer: Some("研发 & 设计".into()),
        date: Some("2026-12-26".into()),
        number: true,
        ..Default::default()
    };
    d.apply_footer(0, false, &settings).unwrap();
    let mut d = reopen(&d);
    assert_eq!(d.slides[0].footer_settings(), settings);
    assert_eq!(d.slides[0].shapes[3].text, "1");
    assert_eq!(d.slides[1].footer_settings(), SlideFooter::default());
    settings.automatic_date = true;
    settings.date = Some(SlideFooter::today());
    settings.footer = Some("新内容".into());
    d.apply_footer(0, false, &settings).unwrap();
    let mut d = reopen(&d);
    assert_eq!(d.slides[0].footer_settings(), settings);
    settings.automatic_date = false;
    settings.date = Some("2026/12/31".into());
    settings.number = false;
    d.apply_footer(0, false, &settings).unwrap();
    let saved = reopen(&d);
    assert_eq!(saved.slides[0].footer_settings(), settings);
    assert_eq!(saved.slides[0].shapes[3].text, "1");
    assert_eq!(saved.slides[0].shapes.len(), 7);
}

#[test]
fn editor_link_targets_a_specific_new_page_after_reordering_and_removal() {
    let mut h = canvas_harness();
    let hit = colors(&h.rendered().shapes, 0xcc5733)[0].0.center();
    h.press(hit, PointerButton::Primary);
    h.key(Key::K, Modifiers::COMMAND);
    h.click_label("应用链接");
    let mut deck = h.deck().clone();
    let target = deck.slides[0].shapes[0].design.jump.clone().unwrap();
    assert_eq!(deck.link_index(&target), Some(1));
    let copy = deck.slides[1].duplicate();
    deck.slides.insert(1, copy);
    assert_eq!(deck.link_index(&target), Some(2));
    let mut saved = reopen(&deck);
    let target = saved.slides[0].shapes[0].design.jump.clone().unwrap();
    assert_eq!(saved.link_index(&target), Some(2));
    let mut player = scene(saved.slides.clone());
    player.idle();
    player.click(152., 70.);
    assert_eq!(player.tab().view.index, 2);
    saved.set_link(0, 0, None).unwrap();
    assert!(reopen(&saved).slides[0].shapes[0].design.jump.is_none());
    deck.slides.pop();
    assert!(reopen(&deck).slides[0].shapes[0].design.jump.is_none());
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.deck().slides[0].shapes[0].design.jump.is_none());
}

#[test]
fn web_links_follow_grouped_objects_and_only_open_after_confirmation() {
    let h = canvas_harness();
    let mut d = h.deck().clone();
    for bad in [
        "javascript:evil",
        "file:///tmp/example",
        "https://user:pass@host.tld",
        "https://example.org\\fake",
        "https://\nexample.org",
        "//example.org",
    ] {
        assert!(d.set_link(0, 0, Some(Jump::Web(bad.into()))).is_err());
    }
    let url = "https://example.org/report?campaign=slide&year=2026";
    d.set_link(0, 0, Some(Jump::Web(url.into()))).unwrap();
    let group = d.slides[0].group_objects(&[0, 1]).unwrap();
    d.slides[0].shapes[group]
        .replace_member_text_span(&[0], 0, 2, "汇报📌")
        .unwrap();
    let mut saved = reopen(&d);
    let item = &saved.slides[0].shapes[group];
    let mut labels = vec![];
    item.visit_text(|path, o| {
        labels.push((path.to_vec(), o.text.clone()));
        true
    });
    assert_eq!(labels[0], (vec![0], "汇报📌".to_owned()));
    let child = &item.design.group.as_ref().unwrap().objects[0];
    assert_eq!(child.design.jump, Some(Jump::Web(url.into())));
    let mut player = scene(saved.slides.clone());
    player.idle();
    player.click(152., 70.);
    assert_eq!(player.opened_url, None);
    assert_eq!(player.tab().view.index, 0);
    player.click_label("取消");
    assert_eq!(player.opened_url, None);
    player.click(152., 70.);
    player.click_label("打开网页");
    assert_eq!(player.opened_url.as_deref(), Some(url));
    assert_eq!(player.tab().view.index, 0);
    let children = saved.slides[0].ungroup_object(group).unwrap();
    saved.set_link(0, children[0], Some(Jump::Next)).unwrap();
    assert_eq!(
        reopen(&saved).slides[0].shapes[children[0]].design.jump,
        Some(Jump::Next)
    );
}

fn paste_clipboard_objects(h: &mut Harness) {
    h.frame(vec![Event::PasteWithOptions {
        text: h.copied.clone().unwrap(),
        marker: h.copy_marker.clone(),
        values_only: false,
    }]);
    h.idle();
}

#[test]
fn spreadsheet_to_slide_preserves_display_values_multiline_and_editable_table() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let source = h.app.current.unwrap();
    h.frame(vec![Event::Paste(
        "项目名称及说明\t数量\n\"A1\n延后\"\t=6*7\nB2\t7".into(),
    )]);
    h.idle();
    h.app.tabs[source]
        .view
        .grid
        .select_addresses("A1:B3")
        .unwrap();
    h.frame(vec![Event::Copy]);
    assert!(h.copy_marker.is_some());
    h.run(Command::New(Kind::Slides));
    let original = h.deck().slides[0].shapes.len();
    paste_clipboard_objects(&mut h);
    assert_eq!(h.deck().slides[0].shapes.len(), original + 1);
    let saved = reopen(h.deck());
    let shape = &saved.slides[0].shapes[original];
    assert!(shape.x > 0. && shape.y > 0. && shape.x + shape.w < saved.width);
    let Some(Graphic::Table(t)) = shape.graphic() else {
        panic!("应为原生可编辑表格")
    };
    assert_eq!((t.rows(), t.cols()), (3, 2));
    assert_eq!(t.cells[1][0].body.text, "A1\n延后");
    assert_eq!(t.cells[1][1].body.text, "42");
    assert_eq!(t.cells[1][1].body.style.align, qingban::Align::Right);
    assert!(t.widths[0] > t.widths[1]);
    assert!(t.heights[1] > t.heights[2]);
    // A second paste while editing the table belongs to the cell selection.
    h.frame(vec![Event::Paste("名称\t合计".into())]);
    h.idle();
    assert_eq!(h.deck().slides[0].shapes.len(), original + 1);
    let Some(Graphic::Table(updated)) = h.deck().slides[0].shapes[original].graphic() else {
        unreachable!()
    };
    assert_eq!(updated.cells[0][1].body.text, "合计");
    h.key(Key::Z, Modifiers::COMMAND);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), original);
    h.frame(vec![Event::PasteWithOptions {
        text: h.copied.clone().unwrap(),
        marker: h.copy_marker.clone(),
        values_only: true,
    }]);
    assert!(h.deck().slides[0].shapes[original].graphic().is_none());
    h.run(Command::Switch(source));
    assert_eq!(h.sheet().input((1, 1)), "=6*7");
}

#[test]
fn slide_paste_respects_single_cell_single_column_and_oversize_boundaries() {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Sheet));
    let source = h.app.current.unwrap();
    h.frame(vec![Event::Paste("\"备忘\n\"\"确认\"\"\"\n下一行".into())]);
    h.idle();
    h.app.tabs[source].view.grid.select((0, 0));
    h.frame(vec![Event::Copy]);
    h.run(Command::New(Kind::Slides));
    let target = h.app.current.unwrap();
    let original = h.deck().slides[0].shapes.len();
    paste_clipboard_objects(&mut h);
    assert_eq!(h.deck().slides[0].shapes[original].text, "备忘\n\"确认\"");
    h.run(Command::Switch(source));
    h.app.tabs[source]
        .view
        .grid
        .select_addresses("A1:A2")
        .unwrap();
    h.frame(vec![Event::Copy]);
    h.run(Command::Switch(target));
    paste_clipboard_objects(&mut h);
    let Some(Graphic::Table(t)) = h.deck().slides[0].shapes[original + 1].graphic() else {
        panic!("应识别轻办复制的单列区域")
    };
    assert_eq!((t.rows(), t.cols()), (2, 1));
    assert_eq!(t.cells[1][0].body.text, "下一行");
    h.key(Key::Z, Modifiers::COMMAND);
    h.frame(vec![Event::Paste("部门\t收入\r\n华北\t5\r\n".into())]);
    h.idle();
    let Some(Graphic::Table(t)) = h.deck().slides[0].shapes[original + 1].graphic() else {
        panic!("应识别外部表格")
    };
    assert_eq!((t.rows(), t.cols()), (2, 2));
    h.key(Key::Z, Modifiers::COMMAND);
    h.frame(vec![Event::Paste("过大\t5\n".repeat(30000))]);
    assert_eq!(h.deck().slides[0].shapes.len(), original + 1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), original);
}

#[test]
fn slide_clipboard_preserves_objects_across_pages_and_tabs_and_requires_marker() {
    let mut h = canvas_harness();
    let source = h.app.current.unwrap();
    h.key(Key::A, Modifiers::COMMAND);
    h.frame(vec![Event::Copy]);
    assert_eq!(h.copied.as_deref(), Some("标题\n标题\n标题"));
    assert!(h.copy_marker.is_some());
    h.app.tabs[source].view.goto(1);
    h.idle();
    paste_clipboard_objects(&mut h);
    assert_eq!(h.deck().slides[1].shapes.len(), 3);
    assert!(h.tab().view.objects.multiple());
    assert_eq!(h.deck().slides[1].shapes[0].x, 100.);
    assert_eq!(reopen(h.deck()).slides[1].shapes.len(), 3);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(h.deck().slides[1].shapes.is_empty());
    h.run(Command::New(Kind::Slides));
    let before = h.deck().slides[0].shapes.len();
    paste_clipboard_objects(&mut h);
    assert_eq!(h.deck().slides[0].shapes.len(), before + 3);
    assert_eq!(h.deck().slides[0].shapes[before].fill, Some(0xcc5733));
    h.frame(vec![Event::Paste(h.copied.clone().unwrap())]);
    assert_eq!(h.deck().slides[0].shapes.len(), before + 4);
    assert_eq!(
        h.deck().slides[0].shapes[before + 3].text,
        "标题\n标题\n标题"
    );
    h.run(Command::Switch(source));
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
}

#[test]
fn slide_cut_waits_for_paste_and_is_atomic_and_undoable() {
    let mut h = canvas_harness();
    let source = h.app.current.unwrap();
    let (r, _) = colors(&h.rendered().shapes, 0xcc5733)[0];
    h.press(r.center(), PointerButton::Secondary);
    h.click_label("剪切");
    assert_eq!(h.copied.as_deref(), Some("标题"));
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    h.app.tabs[source].view.goto(1);
    h.idle();
    paste_clipboard_objects(&mut h);
    assert_eq!(h.deck().slides[0].shapes.len(), 2);
    assert_eq!(h.deck().slides[1].shapes.len(), 1);
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert!(h.deck().slides[1].shapes.is_empty());
    h.app.tabs[source].view.goto(0);
    h.idle();
    h.press(r.center(), PointerButton::Primary);
    h.frame(vec![Event::Cut]);
    h.key(Key::ArrowRight, Modifiers::NONE);
    h.app.tabs[source].view.goto(1);
    h.idle();
    paste_clipboard_objects(&mut h);
    assert_eq!(h.deck().slides[0].shapes.len(), 3);
    assert!(h.deck().slides[1].shapes.is_empty());
}

fn custom_panel(h: &mut Harness) {
    h.size = vec2(830., 700.);
    h.idle();
    let play = h
        .rendered()
        .shapes
        .into_iter()
        .find_map(|d| match d.shape {
            Primitive::Quad { rect, fill, .. }
                if fill == GREEN
                    && rect.height() == 31.
                    && rect.right() == h.size.x - workspace::TOOLBAR_RIGHT =>
            {
                Some(rect)
            }
            _ => None,
        })
        .expect("play menu");
    h.press(play.right_center() - vec2(12., 0.), PointerButton::Primary);
    h.click_label("自定义放映");
}

#[test]
fn custom_show_editor_uses_actual_menu_and_one_undo_per_action() {
    let mut h = canvas_harness();
    custom_panel(&mut h);
    h.click_label("新建方案");
    let id = h.deck().custom_shows()[0].id;
    assert_eq!(h.deck().custom_pages(id), Some(vec![0]));
    h.click_label("添加幻灯片…");
    h.click_label("添加全部非隐藏页");
    assert_eq!(h.deck().custom_pages(id), Some(vec![0, 0, 1]));
    h.click_label("上移");
    assert_eq!(h.tab().at, 3);
    assert_eq!(reopen(h.deck()).custom_pages(id), Some(vec![0, 1, 0]));
    h.click_label("移出");
    assert_eq!(h.deck().custom_pages(id), Some(vec![0, 0]));
    h.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(h.deck().custom_pages(id), Some(vec![0, 1, 0]));
    assert_eq!(h.deck().slides.len(), 2);
}

#[test]
fn custom_show_navigation_overview_and_speaker_use_ordered_slots() {
    let mut h = canvas_harness();
    let mut d = h.deck().clone();
    d.slides.push(Slide::blank());
    d.slides.push(Slide::blank());
    d.slides[1].set_hidden(true);
    *d.slides[0].notes_mut().unwrap() = "演示".to_owned();
    *d.slides[2].notes_mut().unwrap() = "开场".to_owned();
    d.slides[2].shapes.push(object(8, 50.));
    Arc::make_mut(&mut d.slides[2].scene).animation.steps =
        vec![Step::default(), step(vec![effect(8, Change::Fade)])];
    d.set_custom_show(None, "报告", &[2, 1, 0, 2]).unwrap();
    let i = h.app.current.unwrap();
    h.app.tabs[i] = Tab::new(1, "方案.pptx".into(), None, Body::Slides(d));
    h.app.tabs[i].view.sidebar = false;
    custom_panel(&mut h);
    h.click_label("演讲者视图");
    let s = h.app.speaker_page().unwrap();
    assert_eq!((s.index, s.total, s.next, s.notes), (0, 3, Some(1), "开场"));
    assert_eq!(h.tab().view.index, 2);
    click(&mut h, 5., Key::ArrowRight);
    assert_eq!(h.app.speaker_page().unwrap().step, 1);
    click(&mut h, 7., Key::PageDown);
    assert_eq!(h.tab().view.index, 0);
    assert_eq!(h.app.speaker_page().unwrap().notes, "演示");
    click(&mut h, 8., Key::PageUp);
    assert_eq!(h.tab().view.index, 2);
    click(&mut h, 9., Key::End);
    let s = h.app.speaker_page().unwrap();
    assert_eq!((s.index, s.next), (2, None));
    click(&mut h, 10., Key::G);
    let tiles = paint(&mut h, 10.1);
    let has = |s: &str| {
        tiles
            .iter()
            .any(|d| matches!(&d.shape,Primitive::Text(t) if t.paragraph.text()==s))
    };
    assert!(has("第 3 页 · 当前") && has("第 2 页") && !has("第 4 页"));
    click(&mut h, 11., Key::ArrowLeft);
    click(&mut h, 12., Key::Enter);
    assert_eq!(h.tab().view.index, 0);
    h.app.speaker_jump(2);
    paint(&mut h, 13.);
    assert_eq!(h.app.speaker_page().unwrap().index, 2);
    click(&mut h, 14., Key::Num2);
    click(&mut h, 14.1, Key::Enter);
    assert_eq!(h.tab().view.index, 0);
    click(&mut h, 15., Key::Escape);
    assert!(!h.app.presenting());
    assert!(h.painted("开始放映", Rect::EVERYTHING).is_some());
    h.key(Key::F5, Modifiers::SHIFT);
    click(&mut h, 16., Key::End);
    assert_eq!(h.tab().view.index, 3);
    assert!(!h.tab().dirty());
}

#[test]
fn slideshow_overview_pauses_navigation_skips_hidden_and_keeps_notes_private() {
    let mut slides = vec![Slide::blank(), Slide::blank(), Slide::blank()];
    slides[0].shapes.push(object(2, 60.));
    Arc::make_mut(&mut slides[0].scene).transition.after = Some(3.);
    *slides[0].notes_mut().unwrap() = "只给演讲者的备注".into();
    slides[1].set_hidden(true);
    let mut h = scene(slides);
    click(&mut h, 1.5, Key::G);
    let overview = paint(&mut h, 61.5);
    let has = |s: &str| {
        overview
            .iter()
            .any(|d| matches!(&d.shape,Primitive::Text(t) if t.paragraph.text()==s))
    };
    assert!(has("幻灯片总览"));
    assert!(has("第 3 页"));
    assert!(!has("第 2 页"));
    assert!(!has("只给演讲者的备注"));
    assert_eq!(h.tab().view.index, 0);
    click(&mut h, 62., Key::Escape);
    assert!(h.app.presenting());
    paint(&mut h, 62.3);
    assert_eq!(h.tab().view.index, 0);
    click(&mut h, 62.4, Key::G);
    click(&mut h, 62.5, Key::ArrowRight);
    assert_eq!(h.tab().view.index, 0);
    click(&mut h, 62.6, Key::Enter);
    assert_eq!(h.tab().view.index, 2);
    assert!(!h.tab().dirty());
}

#[test]
fn slideshow_overview_two_finger_scroll_does_not_advance_until_a_tile_is_chosen() {
    let mut h = scene((0..24).map(|_| Slide::blank()).collect());
    h.key(Key::G, Modifiers::NONE);
    assert!(h.painted("第 10 页", Rect::EVERYTHING).is_none());
    h.frame(vec![
        Event::PointerMoved(pos2(280., 214.)),
        Event::ScrollBegan,
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., -478.),
            modifiers: Modifiers::NONE,
        },
    ]);
    h.frame(vec![Event::ScrollEnded]);
    h.idle();
    assert_eq!(h.tab().view.index, 0);
    h.click_label("第 10 页");
    assert_eq!(h.tab().view.index, 9);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.app.presenting());
}

#[test]
fn slideshow_ink_tracks_the_page_and_can_be_undone_without_editing_the_document() {
    let mut h = scene(vec![Slide::blank(), Slide::blank()]);
    let mark = |h: &mut Harness| {
        h.rendered().shapes.into_iter().find_map(|s| match s.shape {
            Primitive::Path { points, stroke, .. } if stroke.color == rgb(0xe32d30) => Some(points),
            _ => None,
        })
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let draw = |h: &mut Harness| {
        h.frame(vec![
            button(pos2(100., 135.), true),
            Event::PointerMoved(pos2(184., 171.)),
            button(pos2(244., 213.), false),
        ]);
        h.idle();
    };
    h.key(Key::I, Modifiers::NONE);
    h.press(pos2(118., 163.), PointerButton::Primary);
    assert_eq!(h.tab().view.index, 0);
    draw(&mut h);
    assert_eq!(mark(&mut h).unwrap().len(), 3);
    h.key(Key::Z, Modifiers::COMMAND);
    assert!(mark(&mut h).is_none());
    draw(&mut h);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.app.presenting());
    h.key(Key::PageDown, Modifiers::NONE);
    assert!(mark(&mut h).is_none());
    h.size = vec2(1200., 675.);
    h.key(Key::PageUp, Modifiers::NONE);
    let points = mark(&mut h).unwrap();
    assert!((points[0].x - 150.).abs() < 0.2);
    h.key(Key::E, Modifiers::NONE);
    assert!(mark(&mut h).is_none());
    h.key(Key::Escape, Modifiers::NONE);
    assert!(!h.app.presenting());
    assert!(!h.tab().dirty());
}
