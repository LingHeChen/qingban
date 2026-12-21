//! Real-media tests are opt-in, so ordinary cargo test does not require a sound device.
#[cfg(all(feature = "media-ffmpeg", target_os = "macos"))]
mod native {
    use anyhow::{Result, ensure};
    use qingban::media::Player;
    use std::{
        io::Write,
        time::{Duration, Instant},
    };
    fn player(name: &str) -> Result<(Player, std::path::PathBuf)> {
        let dir = std::env::var_os("QB_MEDIA_FIXTURES")
            .ok_or_else(|| anyhow::anyhow!("设置 QB_MEDIA_FIXTURES"))?;
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(&std::fs::read(std::path::Path::new(&dir).join(name))?)?;
        let path = file.path().to_owned();
        Ok((Player::open_file(file)?, path))
    }
    fn wait(p: &mut Player, predicate: impl Fn(&qingban::media::Status) -> bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            p.poll();
            ensure!(p.status().error.is_none(), "{:?}", p.status().error);
            if predicate(p.status()) {
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "播放器等待超时");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn cleaned(path: &std::path::Path) {
        let end = Instant::now() + Duration::from_secs(3);
        while path.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!path.exists(), "临时媒体未清理");
    }
    #[test]
    #[ignore = "requires QB_MEDIA_FIXTURES and a working macOS audio device"]
    fn real_media_decode_pause_seek_resume_and_cleanup() -> Result<()> {
        for name in [
            "h264-aac.mp4",
            "h264-aac.mov",
            "audio.mp3",
            "audio.m4a",
            "audio.aac",
            "pcm-s16.wav",
            "pcm-s24.wav",
            "pcm-f32.wav",
        ] {
            let (mut p, path) = player(name)?;
            p.set_volume(0.);
            wait(&mut p, |s| !s.loading && s.position > 0.12)?;
            p.set_playing(false);
            wait(&mut p, |s| !s.playing)?;
            let paused = p.status().position;
            std::thread::sleep(Duration::from_millis(100));
            p.poll();
            ensure!(
                (p.status().position - paused).abs() < 0.04,
                "暂停时间仍在前进"
            );
            p.seek(0.4);
            wait(&mut p, |s| (s.position - 0.4).abs() < 0.04)?;
            p.set_playing(true);
            wait(&mut p, |s| s.ended)?;
            p.set_playing(true);
            wait(&mut p, |s| !s.ended && s.playing)?;
            drop(p);
            cleaned(&path);
            println!("PASS {name}");
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires QB_MEDIA_FIXTURES and a working macOS audio device"]
    fn looping_video_and_audio_pause_seek_disable_and_cleanup() -> Result<()> {
        for name in ["h264-aac.mp4", "audio.mp3", "pcm-s16.wav"] {
            let (mut p, path) = player(name)?;
            p.set_volume(0.);
            p.set_looping(true);
            wait(&mut p, |s| s.completed_loops >= 2 && s.position > 0.1)?;
            ensure!(p.status().playing && !p.status().ended, "循环应保持播放");
            p.set_playing(false);
            wait(&mut p, |s| !s.playing)?;
            let paused = p.status().position;
            let loops = p.status().completed_loops;
            std::thread::sleep(Duration::from_millis(200));
            p.poll();
            ensure!(
                (p.status().position - paused).abs() < 0.04,
                "暂停后仍在前进"
            );
            ensure!(p.status().completed_loops == loops, "暂停后不能再次循环");
            p.seek(0.4);
            wait(&mut p, |s| (s.position - 0.4).abs() < 0.04)?;
            ensure!(!p.status().playing, "定位不能自动恢复暂停");
            p.set_looping(false);
            p.set_playing(true);
            wait(&mut p, |s| s.ended)?;
            ensure!(p.status().completed_loops == loops, "关闭循环后应正常结束");
            p.set_looping(true);
            p.set_playing(true);
            wait(&mut p, |s| s.completed_loops > loops)?;
            drop(p);
            cleaned(&path);
            println!("LOOP PASS {name}");
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires QB_MEDIA_FIXTURES"]
    fn corrupt_and_unsupported_fail_without_blocking() -> Result<()> {
        for name in ["corrupt.mp4", "unsupported-mpeg4.mp4"] {
            let (mut p, path) = player(name)?;
            let end = Instant::now() + Duration::from_secs(8);
            while p.status().error.is_none() && Instant::now() < end {
                p.poll();
                std::thread::sleep(Duration::from_millis(10));
            }
            ensure!(p.status().error.is_some(), "不支持或损坏媒体应明确报错");
            drop(p);
            cleaned(&path);
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires QB_MEDIA_FIXTURES"]
    fn video_frames_are_bounded_and_nonempty() -> Result<()> {
        let (mut p, path) = player("h264-aac.mp4")?;
        p.set_volume(0.);
        let end = Instant::now() + Duration::from_secs(5);
        let mut frames = 0;
        while !p.status().ended && Instant::now() < end {
            if let Some(frame) = p.poll() {
                assert_eq!(frame.rgba.len(), frame.size[0] * frame.size[1] * 4);
                assert!(frame.rgba.iter().any(|&n| n != 0));
                frames += 1;
            }
            ensure!(p.status().error.is_none(), "{:?}", p.status().error);
            std::thread::sleep(Duration::from_millis(10));
        }
        ensure!(frames > 5, "未产生足够视频帧");
        drop(p);
        cleaned(&path);
        Ok(())
    }
}
