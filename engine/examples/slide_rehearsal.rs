//! Reproducible slide-editor acceptance file. Every object, build, note and
//! transition goes through the public editor model and the real PPTX writer.
use BasicShape::*;
use BuildKind::{Fade, Fly, Wipe, Zoom};
use BuildStart::{After, With};
use anyhow::{Result, ensure};
use qingban_engine::{
    Body, Kind,
    office::{Package, slides::*},
};
use std::{fs::OpenOptions, io::Write, path::Path, sync::Arc};

const INK: u32 = 0x102f31;
const TEAL: u32 = 0x00715c;
const MINT: u32 = 0xbaf2c5;
const PAPER: u32 = 0xf7f6ee;
const MUTED: u32 = 0x526663;
const MARIGOLD: u32 = 0xffb05e;

fn add(page: &mut Slide, name: &str, mut obj: Shape) -> usize {
    Arc::make_mut(&mut obj.design).name = name.to_owned();
    page.shapes.push(obj);
    page.shapes.len() - 1
}
fn text(
    page: &mut Slide,
    name: &str,
    [x, y, w]: [f32; 3],
    size: f32,
    color: u32,
    label: &str,
) -> usize {
    let mut obj = Shape::textbox(x, y, w, size * 1.48, label);
    obj.style.color = color;
    obj.style.size = size;
    obj.style.bold = size >= 30. || size <= 14.;
    add(page, name, obj)
}
fn rect(page: &mut Slide, name: &str, box_: [f32; 4], color: u32) -> usize {
    add(page, name, Shape::solid(Rectangle, box_, color))
}
fn dot(page: &mut Slide, name: &str, [cx, cy]: [f32; 2], diam: f32, color: u32) -> usize {
    let r = diam / 2.;
    add(
        page,
        name,
        Shape::solid(Ellipse, [cx - r, cy - r, diam, diam], color),
    )
}
fn sheet(n: u8, notes: &str) -> Slide {
    let dark = n == 1 || n == 4;
    let mut page = Slide::blank();
    page.background = if dark { INK } else { PAPER };
    let color = if dark { MINT } else { TEAL };
    *page.notes_mut().unwrap() = notes.into();
    dot(
        &mut page,
        "!!标记",
        [65., 52.],
        10.,
        if dark { MARIGOLD } else { TEAL },
    );
    text(
        &mut page,
        "!!抬头",
        [83., 42., 330.],
        14.,
        color,
        "日程实验     /     09:00 — 13:00",
    );
    text(
        &mut page,
        "页码",
        [844., 42., 93.],
        14.,
        color,
        &format!("0{n}  /  04"),
    );
    page
}
fn dial(p: &mut Slide, hour: f32) {
    let center = [703., 279.];
    let point = |a: f32, r: f32| {
        let (s, c) = (a * std::f32::consts::TAU / 12.).sin_cos();
        [center[0] + s * r, center[1] - c * r]
    };
    dot(p, "表盘", center, 360., MINT);
    dot(p, "表盘内侧", center, 351., INK);
    for i in 0..12 {
        let [x, y] = point(i as f32, 154.);
        let (w, h) = if i % 3 == 0 { (5., 22.) } else { (3., 12.) };
        let id = rect(
            p,
            &format!("刻度 {i}"),
            [x - w / 2., y - h / 2., w, h],
            MINT,
        );
        Arc::make_mut(&mut p.shapes[id].design).rotation = i as f32 * 30.;
    }
    for (name, t, r, w, color) in [
        ("分针", 0., 124., 7., PAPER),
        ("时针", hour, 88., 12., MARIGOLD),
    ] {
        let [x, y] = point(t, r / 2.);
        let j = rect(p, name, [x - w / 2., y - r / 2., w, r], color);
        Arc::make_mut(&mut p.shapes[j].design).rotation = t * 30.;
    }
    dot(p, "轴心", center, 24., MARIGOLD);
}
fn opening() -> Result<Slide> {
    let mut p = sheet(
        1,
        "先请大家想一想，上午有四场短会，能留出多长的连续时间？\n\n按 → 进入下一页。按 P 可关闭或打开讲者窗口。",
    );
    text(
        &mut p,
        "标题一",
        [58., 149., 452.],
        62.,
        PAPER,
        "四场短会，",
    );
    text(&mut p, "标题二", [58., 229., 460.], 62., MINT, "怎么排？");
    let lead = text(
        &mut p,
        "说明",
        [63., 359., 435.],
        21.,
        PAPER,
        "每场 15 分钟，一共 1 小时。",
    );
    dial(&mut p, 9.);
    p.add_timed_build(lead, Fade, 600, With, 180)?;
    Ok(p)
}
fn schedule(consecutive: bool) -> Result<Slide> {
    let mut p = if consecutive {
        sheet(
            3,
            "看四段橙色会议移动到最前面，所有绿色空档就连在一起了。\n\n单击一次揭晓答案。再按 → 进入讨论。",
        )
    } else {
        sheet(
            2,
            "先不要揭晓答案。橙色是会议，浅绿是空档，每格 15 分钟。\n\n单击一次，最长的一段会变为深绿。再按 →，看四场会议集中到开头。",
        )
    };
    let t = p.transition_mut();
    t.set_kind(if consecutive {
        TransitionKind::Morph
    } else {
        TransitionKind::Wipe
    });
    t.duration = if consecutive { 1.4 } else { 0.65 };
    if !consecutive {
        t.direction = Direction::Right;
    }
    text(
        &mut p,
        "标题",
        [58., 96., 862.],
        41.,
        INK,
        if consecutive {
            "把四场会排在一起"
        } else {
            "每小时开一场会"
        },
    );
    text(
        &mut p,
        "!!问题",
        [61., 164., 736.],
        19.,
        MUTED,
        "最长的一段空闲时间有多久？",
    );
    dot(&mut p, "!!会议图例", [743., 178.], 14., MARIGOLD);
    text(&mut p, "!!会议说明", [759., 166., 70.], 16., MUTED, "会议");
    dot(&mut p, "!!空闲图例", [830., 178.], 14., 0xcde6d9);
    text(&mut p, "!!空闲说明", [846., 166., 68.], 16., MUTED, "空闲");
    let x = |i: usize| 60. + 52.5 * i as f32;
    for i in 0..16 {
        rect(
            &mut p,
            &format!("!!空闲{i}"),
            [x(i), 264., 49., 68.],
            0xcde6d9,
        );
    }
    for i in 0..5 {
        text(
            &mut p,
            &format!("!!整点{i}"),
            [x(i * 4) - if i == 4 { 44. } else { 0. }, 230., 68.],
            14.,
            MUTED,
            &format!("{:02}:00", 9 + i),
        );
    }
    for i in 0..4 {
        let k = if consecutive { i } else { 4 * i + 2 };
        rect(
            &mut p,
            &format!("!!会议{i}"),
            [x(k), 264., 49., 68.],
            MARIGOLD,
        );
    }
    let (first, count, result, reason) = if consecutive {
        (4, 12, "180 分钟", "从 10:00 到 13:00，整整三小时。")
    } else {
        (3, 3, "45 分钟", "例如 09:45 到 10:30 这段时间。")
    };
    let marker = rect(
        &mut p,
        if consecutive {
            "合并后的时段"
        } else {
            "单个时段"
        },
        [x(first), 264., 52.5 * count as f32 - 3.5, 68.],
        TEAL,
    );
    let answer = text(&mut p, "答案", [58., 377., 306.], 47., TEAL, result);
    let detail = text(&mut p, "说明", [361., 402., 538.], 19., INK, reason);
    p.add_build(marker, Wipe, 600)?;
    p.add_timed_build(answer, Fly, 480, With, 120)?;
    p.add_timed_build(detail, Fade, 400, After, 60)?;
    Ok(p)
}
fn closing() -> Result<Slide> {
    let mut p = sheet(
        4,
        "停一停，把问题留给听众。\n\n可以按 B 黑屏讨论，再按 B 恢复。试着在讲者窗口输入 2 预览第 2 页，按回车再跳转。Esc 结束放映。",
    );
    p.transition_mut().set_kind(TransitionKind::Airplane);
    text(
        &mut p,
        "收尾一",
        [59., 164., 453.],
        43.,
        PAPER,
        "多出来的整段时间，",
    );
    let q = text(
        &mut p,
        "收尾二",
        [59., 229., 461.],
        43.,
        MINT,
        "你想留给什么？",
    );
    dial(&mut p, 1.);
    p.add_timed_build(q, Zoom, 520, With, 180)?;
    Ok(p)
}
fn main() -> Result<()> {
    let file = std::env::args_os()
        .nth(1)
        .unwrap_or_else(|| "演讲练习.pptx".into());
    let path = Path::new(&file);
    ensure!(
        path.extension().is_some_and(|e| e == "pptx") && !path.exists(),
        "请指定新的 .pptx 文件"
    );
    let Body::Slides(mut d) = Body::read(Kind::Slides, Kind::Slides.template().to_vec())? else {
        unreachable!()
    };
    ensure!((d.width, d.height) == (960., 540.), "内置模板尺寸已变化");
    d.slides = vec![opening()?, schedule(false)?, schedule(true)?, closing()?];
    let data = d.bytes()?;
    let loaded = Deck::read(Package::new(data.clone())?)?;
    ensure!(loaded.slides.len() == 4, "演讲稿缺页");
    for (a, b) in d.slides.iter().zip(&loaded.slides) {
        ensure!(
            a.notes() == b.notes()
                && a.builds() == b.builds()
                && a.shapes.len() == b.shapes.len()
                && a.scene.transition.kind == b.scene.transition.kind,
            "演讲内容写入不完整"
        );
        for (x, y) in a.shapes.iter().zip(&b.shapes) {
            ensure!(
                x.design.name == y.design.name
                    && x.text == y.text
                    && x.fill == y.fill
                    && x.design.rotation == y.design.rotation,
                "对象写入不匹配 {}",
                x.design.name
            );
        }
    }
    if let Some(p) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p)?;
    }
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?
        .write_all(&data)?;
    println!("{}", path.display());
    Ok(())
}
