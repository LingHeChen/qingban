//! Read-only marked copies. Re-render one pair at a time, with the same
//! bounds and tint as the viewer. No annotation ever touches the originals.
use super::*;
use crate::{Style, native::Writer};
use image::{
    ColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};

const GREEN: u32 = 0x007B69;
const RED: u32 = 0xBA413B;
const INK: u32 = 0x172F34;
const SUB: u32 = 0x50666B;
const RULE: u32 = 0xD6E0E0;
const COLORS: [u32; 2] = [RED, GREEN];
const SIZE: [f32; 2] = [1160., 888.];

fn text(out: &mut Writer, s: &str, rect: [f32; 3], size: f32, bold: bool, color: u32) {
    let [x, y, w] = rect;
    let st = Style {
        size,
        bold,
        color,
        ..Default::default()
    };
    let mut line = s
        .chars()
        .take(300)
        .collect::<String>()
        .replace(['\n', '\r', '\t'], " ");
    if out.advance(&line, st) > w {
        let mut n = 0;
        for (i, c) in line.char_indices() {
            if out.advance(&line[..i + c.len_utf8()], st) > w - size * 1.2 {
                break;
            }
            n = i + c.len_utf8();
        }
        line.truncate(n);
        line.push('…');
    }
    out.line(&line, [x, y, w, size * 1.8], st);
}

fn header(out: &mut Writer, title: &str, no: usize, total: usize) {
    out.page(SIZE[0], SIZE[1]);
    out.geom(0, [0., 0., SIZE[0], SIZE[1]], 0xffffff);
    out.geom(0, [32., 29., 4., 23.], GREEN);
    text(out, title, [49., 25., 800.], 21., true, INK);
    text(
        out,
        &format!("轻办    /    文档比对       {no:02}    /    {total:02}"),
        [936., 33., 201.],
        12.,
        true,
        SUB,
    );
    out.geom(0, [32., 70., 1096., 0.7], RULE);
}
fn border(out: &mut Writer, [x, y, w, h]: [f32; 4], weight: f32, color: u32) {
    for r in [
        [x, y, w, weight],
        [x, y + h - weight, w, weight],
        [x, y, weight, h],
        [x + w - weight, y, weight, h],
    ] {
        out.geom(0, r, color);
    }
}
fn picture(out: &mut Writer, frame: &Frame, side: usize, budget: &mut usize) -> Result<()> {
    let summary = &frame.summary;
    let slot = 32. + side as f32 * 558.;
    let [cw, ch] = summary.canvas;
    let scale = (530. / cw).min(722. / ch);
    let (x, y) = (
        slot + (538. - cw * scale) / 2.,
        119. + (722. - ch * scale) / 2.,
    );
    let (Some([w, h]), Some(raw)) = (summary.sizes[side], &frame.images[side]) else {
        text(
            out,
            if side == 0 {
                "原稿无此页"
            } else {
                "修订稿无此页"
            },
            [slot + 224., 456., 204.],
            16.,
            false,
            SUB,
        );
        return Ok(());
    };
    let marked = frame.marked(side);
    let image = marked.as_ref().unwrap_or(raw);
    let mut bytes = vec![];
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Sub).write_image(
        &image.rgba,
        image.size[0] as u32,
        image.size[1] as u32,
        ColorType::Rgba8.into(),
    )?;
    *budget = budget
        .checked_sub(bytes.len())
        .context("页面图像超过 160 MiB，请分段导出或使用文字报告")?;
    let rect = [x, y, w * scale, h * scale];
    out.picture(&bytes, rect);
    let whole = summary.pair.pages.contains(&None) || summary.resized() || summary.pair.moved;
    border(
        out,
        rect,
        if whole { 1.5 } else { 0.7 },
        if whole { COLORS[side] } else { RULE },
    );
    for r in summary.regions.iter().filter(|r| r.visible[side]) {
        let [rx, ry, rw, rh] = r.rect;
        if rx >= w || ry >= h {
            continue;
        }
        let left = (rx * scale - 2.).max(0.);
        let top = (ry * scale - 2.).max(0.);
        let right = ((rx + rw) * scale + 2.).min(w * scale);
        let bottom = ((ry + rh) * scale + 2.).min(h * scale);
        border(
            out,
            [x + left, y + top, right - left, bottom - top],
            0.85,
            COLORS[side],
        );
    }
    Ok(())
}

pub fn export_pdf(
    books: &[Book; 2],
    pages: &[Summary],
    structure: &structure::Report,
    names: [&str; 2],
    text_count: Option<usize>,
    stop: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Result<Vec<u8>> {
    ensure!(
        books.iter().all(Book::printable),
        "文档限制打印，不能导出页面副本"
    );
    let changed = pages.iter().filter(|s| s.changed()).collect::<Vec<_>>();
    let rows: Vec<_> = structure
        .rows
        .iter()
        .filter(|v| v.delta.changed())
        .collect();
    const PER_SHEET: usize = 11;
    let first = rows.len().div_ceil(PER_SHEET).max(1);
    let total = first + changed.len();
    ensure!(total <= 500, "报告超过 500 页，请分段导出或使用文字报告");
    check(stop)?;
    let mut out = Writer::new()?;
    for page in 0..first {
        check(stop)?;
        header(&mut out, "文件结构与差异摘要", page + 1, total);
        for s in 0..2 {
            let x = 32. + s as f32 * 558.;
            text(
                &mut out,
                ["原稿", "修订稿"][s],
                [x, 87., 60.],
                14.,
                true,
                COLORS[s],
            );
            text(&mut out, names[s], [x + 62., 87., 470.], 14., true, INK);
        }
        let count = text_count.map_or_else(
            || "未完成文字提取".to_owned(),
            |v| format!("文字差异 {v} 处"),
        );
        let summary = format!(
            "原稿 {} 页     /     修订稿 {} 页          页面变化 {} 组          结构变化 {} 处          {count}",
            books[0].pages(),
            books[1].pages(),
            changed.len(),
            rows.len()
        );
        out.geom(0, [32., 126., 1096., 45.], 0xEAF5F2);
        text(&mut out, &summary, [47., 138., 1067.], 15., true, INK);
        for (x, label) in [(32., "结构项"), (198., "原稿"), (676., "修订稿")] {
            text(&mut out, label, [x, 192., 160.], 13., true, SUB);
        }
        if rows.is_empty() {
            text(
                &mut out,
                "未检出可比结构项的变化",
                [32., 244., 880.],
                16.,
                true,
                INK,
            );
            if !changed.is_empty() {
                text(
                    &mut out,
                    "页面外观有变化，详见后附的双页标注。",
                    [32., 282., 880.],
                    14.,
                    false,
                    SUB,
                );
            }
        }
        for (i, row) in rows
            .iter()
            .skip(page * PER_SHEET)
            .take(PER_SHEET)
            .enumerate()
        {
            let y = 220. + i as f32 * 54.;
            out.geom(0, [32., y, 1096., 0.6], RULE);
            text(&mut out, row.name, [32., y + 6., 156.], 13., true, INK);
            let status = format!(
                "{}{}",
                row.delta.label(),
                if row.inferred { " · 推断" } else { "" }
            );
            text(&mut out, &status, [32., y + 28., 156.], 11., false, SUB);
            for (s, e) in row.sides.iter().enumerate() {
                let x = 198. + s as f32 * 478.;
                if let Some(v) = e {
                    text(&mut out, &v.location(), [x, y + 5., 450.], 11., false, SUB);
                    text(&mut out, &v.detail, [x, y + 24., 450.], 13., false, INK);
                } else {
                    text(&mut out, "—", [x, y + 15., 450.], 13., false, SUB);
                }
            }
        }
        let note = if structure.notes.is_empty() {
            "页面按轻办排版渲染。推断项由版面识别得出，完整文字差异请查看 TXT 报告。".to_owned()
        } else {
            structure.notes.join("  ")
        };
        text(&mut out, &note, [32., 845., 1096.], 12., false, SUB);
        progress(page + 1, total);
    }
    let mut budget = 160 * 1024 * 1024;
    for (i, s) in changed.iter().enumerate() {
        check(stop)?;
        let frame = Frame::render(books, s.pair, stop)?;
        let n = first + i + 1;
        header(
            &mut out,
            &format!("{}    /    {}", s.pair.label(), s.description()),
            n,
            total,
        );
        for side in 0..2 {
            check(stop)?;
            let page =
                s.pair.pages[side].map_or_else(|| "—".into(), |v| format!("第 {} 页", v + 1));
            let name = format!(
                "{}     {page}     ·     {}",
                ["原稿", "修订稿"][side],
                names[side]
            );
            text(
                &mut out,
                &name,
                [32. + 558. * side as f32, 84., 530.],
                13.,
                true,
                COLORS[side],
            );
            picture(&mut out, &frame, side, &mut budget)?;
        }
        text(
            &mut out,
            "红色标注原稿，绿色标注修订稿。框线标出需要核对的区域。",
            [32., 854., 1096.],
            11.5,
            false,
            SUB,
        );
        progress(n, total);
    }
    check(stop)?;
    let bytes = out.finish()?;
    ensure!(
        Pdf::read(&bytes)?.pages.len() == total,
        "对照 PDF 校验失败，未写入文件"
    );
    Ok(bytes)
}
