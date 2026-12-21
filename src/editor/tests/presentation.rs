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
fn scene(mut items: Vec<Slide>) -> Harness {
    let mut h = Harness::new();
    h.run(Command::New(Kind::Slides));
    let t = &mut h.app.tabs[h.app.current.unwrap()];
    let Body::Slides(deck) = &mut t.body else {
        unreachable!()
    };
    deck.slides = std::mem::take(&mut items);
    deck.width = 800.;
    deck.height = 450.;
    h.size = vec2(800., 450.);
    h.idle();
    h.key(Key::F5, Modifiers::SHIFT);
    assert!(h.app.presenting());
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
    h.ctx
        .run(
            FrameInput {
                events,
                time: Some(time),
                screen_rect: Some(Rect::from_min_size(Location::ZERO, h.size)),
                ..Default::default()
            },
            |ctx| h.app.draw(ctx),
        )
        .shapes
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
    let mut h = scene(vec![page, Slide::blank()]);
    let before = colors(&paint(&mut h, 0.3), 0xcc5733);
    assert_eq!(before.len(), 1);
    h.click(60., 70.);
    assert_eq!(h.tab().view.index, 0);
    assert_eq!(colors(&paint(&mut h, 5.), 0xcc5733).len(), 2);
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
        h.press(before.left_center() - vec2(17., 0.), PointerButton::Primary);
        assert!(h.painted("切换", Rect::EVERYTHING).is_some(), "{width}");
        assert!(!h.app.presenting());
        h.press(before.left_center() + vec2(15., 0.), PointerButton::Primary);
        assert!(h.app.presenting(), "{width}");
    }
}
