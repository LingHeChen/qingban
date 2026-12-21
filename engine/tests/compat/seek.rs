use qingban::media::{Frame, Player};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn still(p: &mut Player, at: f64) -> Frame {
    let start = Instant::now();
    let mut image = None;
    loop {
        if let Some(f) = p.poll() {
            image = Some(f);
        }
        let s = p.status();
        assert!(s.error.is_none(), "{:?}", s.error);
        if !s.loading && !s.playing && !s.seeking && (s.position - at).abs() < 0.04 {
            let frame = image.expect("暂停位置必须有画面");
            assert!(
                frame.pts <= at + 0.005 && frame.pts >= at - 0.05,
                "目标 {at}，实际时间码 {}",
                frame.pts
            );
            return frame;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "寻址超时");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "requires QB_MEDIA_FIXTURES and a working macOS audio device"]
fn pausing_then_seeking_away_and_back_returns_the_same_pixels() {
    let root = PathBuf::from(std::env::var_os("QB_MEDIA_FIXTURES").unwrap());
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::copy(root.join("h264-aac.mp4"), file.path()).unwrap();
    let mut p = Player::open_file(file).unwrap();
    p.set_volume(0.);
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut latest = None;
    for target in [0.106, 0.189, 0.245, 0.333, 0.396] {
        p.set_playing(true);
        let mut paused = false;
        loop {
            if let Some(f) = p.poll() {
                latest = Some(f);
            }
            let s = p.status();
            assert!(
                s.error.is_none() && Instant::now() < deadline,
                "{:?}",
                s.error
            );
            if paused && !s.playing && !s.seeking {
                break;
            }
            if !paused && s.playing && s.position >= target {
                p.set_playing(false);
                paused = true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let at = p.status().position;
        let before = latest.take().expect("缺少暂停画面");
        assert!(
            before.pts <= at && at - before.pts < 0.042,
            "暂停 {at}，实际帧 {}",
            before.pts
        );
        p.seek(at + 0.5);
        let after = still(&mut p, at + 0.5);
        assert!((after.pts - before.pts - 0.5).abs() < 0.0001);
        p.seek(at);
        let back = still(&mut p, at);
        assert_eq!(before.pts, back.pts);
        assert!(before.rgba == back.rgba, "同一时刻应返回相同的画面");
        latest = Some(back);
    }
}

#[test]
#[ignore = "requires QB_MEDIA_FIXTURES"]
fn quick_pause_and_latest_seek_win_including_last_frame() {
    let root = PathBuf::from(std::env::var_os("QB_MEDIA_FIXTURES").unwrap());
    for name in ["h264-aac.mp4", "h264-aac.mov"] {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().to_owned();
        std::fs::copy(root.join(name), &path).unwrap();
        let mut p = Player::open_file(file).unwrap();
        p.set_volume(0.);
        p.set_playing(false);
        let initial = still(&mut p, 0.);
        let duration = p.status().duration;
        assert!(duration > 0.8);
        for step in (0..100).rev() {
            p.seek(step as f64 * 0.01);
        }
        p.seek(0.74);
        let middle = still(&mut p, 0.74);
        assert_ne!(initial.rgba, middle.rgba);
        p.seek(duration + 1.);
        let last = still(&mut p, duration);
        assert!(last.pts > middle.pts);
        p.seek(-1.);
        assert_eq!(initial.rgba, still(&mut p, 0.).rgba);
        p.set_playing(true);
        p.seek(0.625);
        p.set_playing(false);
        still(&mut p, 0.625);
        p.seek(0.45);
        drop(p);
        let start = Instant::now();
        while path.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "中断后未清理临时文件"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn bundled_presentation_decodes_and_seeks_all_embedded_clips() -> anyhow::Result<()> {
    use qingban::office::{Package, slides::Deck};
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/放映练习.pptx");
    let deck = Deck::read(Package::new(std::fs::read(source)?)?)?;
    let clips: Vec<_> = deck
        .slides
        .iter()
        .flat_map(|page| &page.shapes)
        .filter_map(|shape| shape.media.clone())
        .collect();
    assert_eq!(clips.len(), 3);
    for clip in clips {
        let mut player = Player::open(deck.clone(), clip)?;
        player.set_playing(false);
        player.seek(1.0);
        let first = still(&mut player, 1.0);
        assert_eq!(first.size, [768, 432]);
        assert_eq!(first.rgba.len(), 768 * 432 * 4);
        player.seek(8.0);
        let second = still(&mut player, 8.0);
        assert!(first.rgba != second.rgba);
        player.seek(1.0);
        assert!(still(&mut player, 1.0).rgba == first.rgba);
    }
    Ok(())
}
