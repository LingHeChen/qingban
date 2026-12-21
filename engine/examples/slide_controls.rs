//! A deterministic, silent 24 fps acceptance fixture. Each frame carries its
//! own timestamp, so a reviewer can check seeking independently of the player.
use anyhow::{Context, Result, ensure};
use image::{ImageFormat, Rgb, RgbImage};
use qingban_engine::{
    Body, Kind, Picture,
    office::{
        Package,
        slides::{Deck, MediaStart, Shape, Slide},
    },
};
use std::{
    fs::OpenOptions,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const FPS: usize = 24;
const SECONDS: usize = 12;
const N: usize = FPS * SECONDS;
const MINT: Rgb<u8> = Rgb([105, 238, 200]);
const IVORY: Rgb<u8> = Rgb([243, 252, 247]);

fn bar(im: &mut RgbImage, x: u32, y: u32, w: u32, h: u32, color: Rgb<u8>) {
    for i in x..x + w {
        for j in y..y + h {
            im.put_pixel(i, j, color);
        }
    }
}

fn clock_face(frame: usize, ticks: &[(f32, f32)]) -> RgbImage {
    let mut img = RgbImage::from_pixel(768, 432, Rgb([13, 38, 43]));
    for (i, &(dx, dy)) in ticks.iter().enumerate() {
        let long = (i % FPS) == 0;
        let lit = i <= frame;
        let tone = match (lit, long) {
            (true, true) => IVORY,
            (true, false) => MINT,
            (false, true) => Rgb([110, 150, 150]),
            _ => Rgb([44, 77, 80]),
        };
        let head = i == frame;
        let d = if head {
            8
        } else if long {
            3
        } else {
            2
        };
        let length = if head {
            31
        } else if long {
            21
        } else {
            10
        };
        for r in 184 - length..184 {
            let x = 384. + dx * r as f32;
            let y = 216. + dy * r as f32;
            bar(
                &mut img,
                x.round() as u32 - d / 2,
                y.round() as u32 - d / 2,
                d,
                d,
                if head { Rgb([255, 169, 90]) } else { tone },
            );
        }
    }
    // Seconds and milliseconds in a machine-readable seven-segment display.
    let ms = (frame * 1000 + FPS / 2) / FPS;
    let segments = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];
    let rects = [
        (4, 0, 28, 6),
        (30, 4, 6, 28),
        (30, 36, 6, 28),
        (4, 62, 28, 6),
        (0, 36, 6, 28),
        (0, 4, 6, 28),
        (4, 31, 28, 6),
    ];
    for (i, x) in [263, 311, 373, 421, 469].into_iter().enumerate() {
        let bits = segments[ms / [10000, 1000, 100, 10, 1][i] % 10];
        for (j, (a, b, w, h)) in rects.into_iter().enumerate() {
            if bits & (1 << j) != 0 {
                bar(
                    &mut img,
                    x + a,
                    182 + b,
                    w,
                    h,
                    if i < 2 { IVORY } else { MINT },
                );
            }
        }
    }
    bar(&mut img, 356, 242, 8, 8, IVORY);
    img
}

fn video(path: &Path) -> Result<Picture> {
    let ticks: Vec<_> = (0..N)
        .map(|i| {
            let angle = std::f32::consts::TAU * i as f32 / N as f32;
            (angle.sin(), -angle.cos())
        })
        .collect();
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-n",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            "768x432",
            "-framerate",
            "24",
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-preset",
            "fast",
            "-g",
            "48",
            "-crf",
            "19",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .context("生成测试媒体需要可编码 H.264 的 ffmpeg")?;
    let mut frames = child.stdin.take().unwrap();
    for i in 0..N {
        frames.write_all(clock_face(i, &ticks).as_raw())?;
    }
    drop(frames);
    ensure!(child.wait()?.success(), "生成视频失败");
    let mut data = Cursor::new(Vec::new());
    clock_face(0, &ticks).write_to(&mut data, ImageFormat::Png)?;
    Picture::from_bytes(data.into_inner())
}

fn main() -> Result<()> {
    let dest = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .context("请指定新的 .pptx 文件路径")?,
    );
    ensure!(
        dest.extension().is_some_and(|s| s == "pptx") && !dest.exists(),
        "请使用尚不存在的 .pptx 文件"
    );
    let temp = tempfile::tempdir()?;
    let mp4 = temp.path().join("时钟.mp4");
    let poster = video(&mp4)?;
    let Body::Slides(mut deck) = Body::read(Kind::Slides, Kind::Slides.template().to_vec())? else {
        unreachable!()
    };
    deck.slides.clear();
    let modes = [
        (
            MediaStart::Automatic,
            "自动播放",
            "视频会循环播放。",
            "按 C 显示或收起控制条。",
        ),
        (
            MediaStart::OnClick,
            "点击视频",
            "单击右侧的画面开始播放。",
            "按 K 暂停，再按一次继续。",
        ),
        (
            MediaStart::OnPageClick,
            "点击空白处",
            "单击页面空白处开始播放。",
            "按 B 黑屏，再按一次恢复。",
        ),
    ];
    for (i, (trigger, title, first, second)) in modes.iter().enumerate() {
        let mut slide = Slide::blank();
        slide.background = 0xf1f5f2;
        let mut caption = |x, y, w, size, bold, color, text: &str| {
            let mut shape = Shape::textbox(x, y, w, size * 1.6, text);
            shape.style.size = size;
            shape.style.color = color;
            shape.style.bold = bold;
            slide.shapes.push(shape);
        };
        caption(
            40.,
            38.,
            450.,
            15.,
            true,
            0x00755d,
            &format!("轻办     /     放映练习      0{}   ·   03", i + 1),
        );
        caption(40., 171., 310., 35., true, 0x122f2c, title);
        caption(40., 247., 310., 17., false, 0x324f50, first);
        caption(40., 282., 310., 17., false, 0x324f50, second);
        caption(
            40.,
            449.,
            540.,
            14.,
            false,
            0x00755d,
            "J  后退 5 秒      /      L  前进 5 秒      /      方向键翻页      /      Esc  退出",
        );
        caption(
            650.,
            449.,
            280.,
            14.,
            false,
            0x4d6665,
            "视频内时间码以秒为单位，精确到毫秒",
        );
        deck.slides.push(slide);
        let id = deck.insert_media(i, &mp4)?;
        let obj = &mut deck.slides[i].shapes[id];
        (obj.x, obj.y, obj.w, obj.h) = (360., 112.5, 560., 315.);
        obj.image = Some(poster.clone());
        let media = obj.media.as_mut().unwrap();
        media.playback.start = *trigger;
        media.playback.looping = i == 0;
    }
    let bytes = deck.bytes()?;
    let actual = Deck::read(Package::new(bytes.clone())?)?;
    ensure!(actual.slides.len() == modes.len(), "页数不符");
    for (i, page) in actual.slides.iter().enumerate() {
        let media = page
            .shapes
            .iter()
            .find_map(|obj| obj.media.as_ref())
            .context("缺少视频")?;
        ensure!(
            media.playback.start == modes[i].0 && media.playback.looping == (i == 0),
            "播放设置不符"
        );
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)?
        .write_all(&bytes)?;
    println!("{}", dest.display());
    Ok(())
}
