//! Word desktop reference files are pinned by scripts/check_docx.py.
//! Never access the network or use someone's documents as test fixtures.
use anyhow::{Context, Result, ensure};
use qingban_engine::{
    Body,
    native::Pdf,
    printing::{Plan, Settings, SheetView, Source},
};
use serde::Deserialize;
use std::{env, fs, path::PathBuf, sync::atomic::AtomicBool};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Facts {
    name: String,
    page_count: usize,
    sections: Vec<Section>,
    paragraphs: Vec<Paragraph>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Section {
    page_width_pt: f32,
    page_height_pt: f32,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Paragraph {
    in_table: bool,
    text: String,
    page: usize,
    end_page: usize,
    length: usize,
    line_starts: Vec<usize>,
}

// The corpus uses ASCII for its ordinary prose. Word's character offsets
// therefore also index UTF-8 bytes, and the final paragraph mark has length
// one. Inline objects, table rows and tracked deletions use other offsets.
fn compare_wrapping(
    w: &qingban_engine::office::word::Word,
    pdf: &Pdf,
    facts: &Facts,
) -> Result<(usize, usize)> {
    let pages: Vec<Vec<_>> = pdf
        .pages
        .iter()
        .map(|p| p.text().lines().map(str::trim).collect())
        .collect();
    let mut consumed = vec![0; pages.len()];
    let mut totals = (0, 0);
    let paragraphs = w
        .lines
        .iter()
        .filter(|p| p.cell.is_none() || !p.text.is_empty());
    let refs = facts
        .paragraphs
        .iter()
        .filter(|p| !p.in_table || !p.text.is_empty());
    for (p, sample) in paragraphs.zip(refs) {
        if sample.in_table
            || sample.line_starts.len() < 2
            || sample.page != sample.end_page
            || !p.drawings.is_empty()
            || !p.text.is_ascii()
            || p.text.len() + 1 != sample.length
        {
            continue;
        }
        ensure!(
            p.text.starts_with(&sample.text),
            "{} 正文顺序不符",
            facts.name
        );
        let mut starts = sample.line_starts.clone();
        starts.push(p.text.len());
        let expected: Vec<_> = starts
            .windows(2)
            .map(|pair| p.text[pair[0]..pair[1]].trim())
            .collect();
        let page = sample.page - 1;
        let lines = &pages[page][consumed[page]..];
        let offset = lines
            .windows(expected.len())
            .position(|actual| {
                let first = if p.list.is_some() {
                    actual[0].ends_with(expected[0])
                } else {
                    actual[0] == expected[0]
                };
                first && actual[1..] == expected[1..]
            })
            .with_context(|| {
                format!(
                    "{} 第 {} 页换行不符，预期行首 {:?}",
                    facts.name, sample.page, sample.line_starts
                )
            })?;
        consumed[page] += offset + expected.len();
        totals.0 += 1;
        totals.1 += expected.len();
    }
    Ok(totals)
}

#[test]
#[ignore = "run with scripts/check_docx.py"]
fn word_desktop_corpus() -> Result<()> {
    let dir = |name| -> Result<PathBuf> {
        Ok(PathBuf::from(env::var_os(name).context("缺少 Word 测试路径")?).canonicalize()?)
    };
    let source = dir("QINGBAN_DOCX_FIXTURES")?;
    let out = dir("QINGBAN_DOCX_REPORTS")?;
    ensure!(!out.starts_with(&source), "请另设输出目录");
    let stop = AtomicBool::new(false);
    let mut totals = [0; 5];
    let manifest: std::collections::BTreeMap<String, String> =
        serde_json::from_str(include_str!("../../scripts/docx-fixtures.json"))?;
    for name in manifest.keys().filter_map(|s| s.strip_suffix(".docx")) {
        let path = source.join(format!("{name}.docx"));
        let facts: Facts = serde_json::from_slice(&fs::read(path.with_extension("facts.json"))?)?;
        ensure!(facts.name == name);
        let doc = Body::open(&path)?;
        let Body::Word(ref w) = doc else {
            anyhow::bail!("{name} 未以 DOCX 打开")
        };
        let plan = Plan::create(
            Source::capture(&doc, None, SheetView::default())?,
            Settings::for_body(&doc),
            name.into(),
            &stop,
        )?;
        let bytes = plan.render(&(0..plan.pages()).collect::<Vec<_>>(), &stop, |_| {})?;
        let pdf = Pdf::read(&bytes)?;
        fs::write(out.join(format!("{name}.pdf")), &bytes)?;
        ensure!(
            plan.pages() == facts.page_count && pdf.pages.len() == facts.page_count,
            "{name} 预期 {} 页，排版 {} 页，PDF {} 页",
            facts.page_count,
            plan.pages(),
            pdf.pages.len()
        );
        // The only multi-section fixture has one section per page.
        ensure!(facts.sections.len() == 1 || facts.sections.len() == facts.page_count);
        for (index, page) in pdf.pages.iter().enumerate() {
            let section = &facts.sections[if facts.sections.len() == 1 { 0 } else { index }];
            let num = index + 1;
            for [w, h] in [plan.page_size(index), page.size()] {
                ensure!(
                    (w - section.page_width_pt).abs() < 0.6
                        && (h - section.page_height_pt).abs() < 0.6,
                    "{name} 第 {num} 页尺寸不符 {w} × {h}"
                );
            }
            let file = format!("{name}-p{num}.png");
            let (width, height) = image::image_dimensions(source.join(&file))?;
            let ([w, h], rgba) = page.render(width as usize)?;
            ensure!(
                w as u32 == width && h as u32 == height,
                "{name} 第 {num} 页图像尺寸不符"
            );
            image::save_buffer(
                out.join(file),
                &rgba,
                width,
                height,
                image::ColorType::Rgba8,
            )?;
        }
        // Word's Paragraphs collection also contains end-of-cell/row markers.
        // Skip empty in-table records on both sides, but keep body blank lines.
        let actual: Vec<_> = w
            .lines
            .iter()
            .enumerate()
            .filter(|(_, p)| p.cell.is_none() || !p.text.is_empty())
            .map(|(i, _)| plan.start_page(i) + 1)
            .collect();
        let expected: Vec<_> = facts
            .paragraphs
            .iter()
            .filter(|p| !p.in_table || !p.text.is_empty())
            .map(|p| p.page)
            .collect();
        ensure!(
            actual == expected,
            "{name} 段落起始页 {actual:?}，Word 为 {expected:?}"
        );
        ensure!(
            doc.bytes()? == fs::read(&path)?,
            "{name} 只读预览改变了原文件"
        );
        println!("{name}  {} 页，{} 段", plan.pages(), actual.len());
        totals[0] += 1;
        totals[1] += plan.pages();
        totals[2] += actual.len();
        let (paragraphs, lines) = compare_wrapping(w, &pdf, &facts)?;
        totals[3] += paragraphs;
        totals[4] += lines;
    }
    assert_eq!(totals, [13, 19, 117, 22, 185]);
    println!(
        "已核对 {} 个可比段落的起始页和 {} 段正文的 {} 行换行位置",
        totals[2], totals[3], totals[4]
    );
    Ok(())
}
