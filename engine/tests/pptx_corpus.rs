//! Public, SHA-256 pinned fixtures prepared by scripts/check_pptx.py.
//! Keep authored copies separate from the immutable source directory.
use anyhow::{Context, Result, ensure};
use qingban_engine::office::{Package, slides::*};
use std::{env, fs, path::PathBuf, sync::Arc};

#[test]
#[ignore = "run with scripts/check_pptx.py"]
fn pptx_authoring_corpus() -> Result<()> {
    use BuildKind::*;
    use BuildStart::*;
    let source = PathBuf::from(env::var_os("QINGBAN_PPTX_FIXTURES").context("缺少样本目录")?)
        .canonicalize()?;
    let out = PathBuf::from(env::var_os("QINGBAN_PPTX_REPORTS").context("缺少输出目录")?)
        .join("authored");
    fs::create_dir_all(&out)?;
    ensure!(!out.canonicalize()?.starts_with(&source), "请另设输出目录");
    for (key, number) in [
        ("HowWeRefactor", 3),
        ("SampleShow", 1),
        ("MorphTransition", 2),
        ("leadershipsummit", 6),
        ("airplane-transition", 1),
        ("subtitle-animation", 1),
        ("poi-keyframes", 9),
        ("dw-ai-video", 7),
        ("dw-ch4", 4),
    ] {
        let path = fs::read_dir(&source)?
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .is_some_and(|s| s.to_string_lossy().contains(key))
                    && p.extension().is_some_and(|s| s == "pptx")
            })
            .context("缺少演示样本")?;
        println!("验证 {key} 第 {number} 页");
        let bytes = fs::read(&path)?;
        let mut d = Deck::read(Package::new(bytes.clone())?)?;
        let index = number - 1;
        let s = &mut d.slides[index];
        let clicks = s.scene.animation.clicks();
        let notes = s.notes().to_string();
        let layout = s.scene.layout.clone();
        let mut changed = false;
        match key {
            "dw-ai-video" => {
                s.shapes[0].text.push_str("与示例");
                s.shapes[0].sync_text();
                *s.notes_mut().context("课件备注只读")? = "先交代背景，再逐步展示正文。".into();
                s.add_timed_build(0, Fade, 400, With, 0)?;
                s.add_timed_build(1, Wipe, 600, Click, 100)?;
                changed = true;
            }
            "dw-ch4" => {
                let group = s.shapes[0].design.group.as_ref().unwrap();
                let patterns = group
                    .objects
                    .iter()
                    .filter_map(|o| o.design.paint.as_ref()?.pattern)
                    .collect::<Vec<_>>();
                assert_eq!(patterns.len(), 5);
                assert_ne!(patterns[0], patterns[1]);
                assert_eq!(patterns[0], patterns[4]);
                s.add_build(0, Fade, 700)?;
            }
            "HowWeRefactor" | "subtitle-animation" => {
                ensure!(!s.can_start_automatically(), "原稿主序列未受保护");
                s.add_build(0, Spin, 650)?;
                s.add_timed_build(0, FadeOut, 400, After, 350)?;
                assert_eq!(s.scene.animation.clicks(), clicks + 1);
            }
            "SampleShow" => {
                *s.notes_mut().context("备注只读")? = "旧备注已更新。\n先看标题，再讲结论。".into();
                s.add_timed_build(0, Fade, 500, With, 200)?;
                s.add_timed_build(1, Fly, 500, After, 250)?;
                s.add_timed_build(0, Spin, 1000, Click, 0)?;
                s.add_timed_build(1, FadeOut, 300, With, 250)?;
                assert_eq!(s.scene.animation.clicks(), 1);
                changed = true;
            }
            "MorphTransition" => {
                let duplicates = s.duplicate_objects(&[0], [94., -85.])?;
                let j = duplicates[0];
                let object = &mut s.shapes[j];
                Arc::make_mut(&mut object.design).rotation = 32.5;
                object.text = "旋转文本".into();
                object.sync_text();
                s.transition_mut().duration = 1.25;
                s.add_build(j, Zoom, 800)?;
                *s.notes_mut().context("备注只读")? = "新增的讲者备注。\n单击展示旋转文本。".into();
                changed = true;
            }
            "leadershipsummit" => {
                let mut page = d.blank_after(index)?;
                assert_eq!(page.scene.layout, layout);
                page.shapes
                    .push(Shape::textbox(92., 66., 420., 54., "新增页沿用当前母版"));
                page.transition_mut().set_kind(TransitionKind::Wipe);
                page.add_build(0, Wipe, 600)?;
                d.slides.insert(number, page);
                d.refresh_numbers(number..d.slides.len());
            }
            _ => {
                let t = s.transition_mut();
                t.after = Some(6.25);
                t.duration = 1.75;
                t.on_click = false;
            }
        }
        let mut serialized = d.bytes()?;
        for round in 0..2 {
            let check = Deck::read(Package::new(serialized.clone())?)?;
            let edited = &check.slides[index];
            let refpage = &d.slides[index];
            assert_eq!(edited.scene.layout, layout);
            assert_eq!(edited.notes(), refpage.notes());
            assert_eq!(changed, notes != edited.notes());
            assert_eq!(check.slides.len(), d.slides.len());
            assert_eq!(
                edited.scene.animation.clicks(),
                refpage.scene.animation.clicks()
            );
            assert_eq!(edited.builds(), refpage.builds());
            assert_eq!(edited.scene.transition, refpage.scene.transition);
            for (p, q) in check.slides.iter().zip(&d.slides) {
                assert_eq!(p.scene.master, q.scene.master);
                assert_eq!(p.shapes.len(), q.shapes.len());
                assert_eq!(p.scene.underlay.len(), q.scene.underlay.len());
                for (a, b) in p.shapes.iter().zip(&q.shapes) {
                    assert_eq!(a.text, b.text);
                    assert!((a.design.rotation - b.design.rotation).abs() < 0.001);
                }
            }
            for (a, b) in edited
                .scene
                .animation
                .steps
                .iter()
                .zip(&refpage.scene.animation.steps)
            {
                assert_eq!(a.effects.len(), b.effects.len());
                for (e, f) in a.effects.iter().zip(&b.effects) {
                    assert_eq!((e.target, e.phase), (f.target, f.phase));
                    assert!((e.delay - f.delay).abs() < 0.001 && (e.end() - f.end()).abs() < 0.001);
                }
            }
            assert_eq!(check.bytes()?, serialized);
            d = check;
            if round == 0 {
                let slide = &mut d.slides[index];
                if let Some(b) = slide.builds().last().copied() {
                    slide.revise_build(slide.builds().len() - 1, b.kind, b.millis + 100)?;
                } else {
                    slide.transition_mut().after = Some(7.25);
                }
                serialized = d.bytes()?;
            }
        }
        let dest = out.join(path.file_name().unwrap());
        ensure!(!dest.is_symlink(), "不能写入符号链接");
        fs::write(&dest, serialized)?;
        assert_eq!(bytes, fs::read(&path)?);
    }
    Ok(())
}
