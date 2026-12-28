use super::*;
use qingban::printing::{PageChoice, page_numbers};

pub(super) struct Dialog {
    range: String,
    focus: bool,
}

impl Dialog {
    pub(super) fn new(range: String) -> Self {
        Self { range, focus: true }
    }
}

pub(super) fn dialog(ctx: &CanvasContext, d: &Pdf, v: &mut View, cmd: &mut Command) {
    let Some(form) = v.pdf.extract.as_mut() else {
        return;
    };
    let mut close = false;
    let modal = Modal::new(Id::new("pdf-extract-pages"))
        .frame(Frame::new().corner_radius(10).inner_margin(20).fill(WHITE));
    let dialog = modal.show(ctx, |u| {
        u.set_width(352.);
        u.label(Caption::new("提取页面").font(heavy(16.)));
        u.add_space(7.);
        u.label(
            Caption::new(format!(
                "共 {} 页，输入页码或范围，如 1, 3-5",
                d.pages.len()
            ))
            .color(SUB)
            .size(13.),
        );
        u.add_space(5.);
        let id = u.id().with("page-range");
        if std::mem::take(&mut form.focus) {
            edit::focus(u, id, 0, form.range.len());
        }
        let out = TextField::singleline(&mut form.range)
            .id(id)
            .font(font(14.))
            .char_limit(4096)
            .hint_text("1, 3-5")
            .desired_width(336.)
            .min_size(vec2(352., 33.))
            .margin(Margin::symmetric(8, 4))
            .vertical_align(Align::Center)
            .show(u);
        menus::text(&out, &form.range);
        let pages = page_numbers(PageChoice::Custom, v.index, d.pages.len(), &form.range);
        match &pages {
            Ok(ids) => u.label(
                Caption::new(format!("将按原页序提取 {} 页，自动去重", ids.len()))
                    .size(13.)
                    .color(GREEN),
            ),
            Err(e) => u.label(Caption::new(e.to_string()).size(13.).color(rgb(0xb6382c))),
        };
        u.add_space(6.);
        let notice =
            "新文件保留所选页面及批注。文档级书签、附件和标签可能不随页复制，原件保持不变。";
        u.label(Caption::new(notice).size(13.).color(SUB));
        u.add_space(12.);
        u.horizontal(|u| {
            u.add_enabled_ui(pages.is_ok(), |u| {
                let submit = action(u, None, "另存为 PDF…", true)
                    || u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                if submit && let Ok(ids) = pages {
                    *cmd = Command::ExtractPages(ids);
                    close = true;
                }
            });
            if action(u, None, "取消", false) {
                close = true;
            }
        });
    });
    if close || dialog.should_close() {
        v.pdf.extract = None;
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }
}

pub(in crate::editor) fn save(app: &mut App, pages: Vec<usize>) -> Result<()> {
    let Some(index) = app.current else {
        return Ok(());
    };
    let tab = &mut app.tabs[index];
    tab.finish_pdf_input()?;
    let Body::Pdf(doc) = &tab.body else {
        return Ok(());
    };
    ensure!(
        doc.editable()
            && pages
                .iter()
                .all(|&i| doc.pages.get(i).is_some_and(|p| p.copyable())),
        "此 PDF 限制提取页面"
    );
    let id = tab.id;
    let revision = tab.states[tab.at].revision;
    let name = match pages.as_slice() {
        [] => anyhow::bail!("请选择要提取的页码"),
        [page] => format!("第 {} 页.pdf", page + 1),
        _ => format!(
            "{}-提取 {} 页.pdf",
            Path::new(&tab.name)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy(),
            pages.len()
        ),
    };
    app.destination(name, "pdf", move |app, _, path| {
        app.check_target(&path, None)?;
        ensure!(!app.io.pending(&path), "目标文件正在打开");
        let tab = app
            .tabs
            .get(index)
            .filter(|t| t.id == id && t.states[t.at].revision == revision)
            .context("文件已变化，请重新提取")?;
        let Body::Pdf(doc) = &tab.body else {
            anyhow::bail!("文件已关闭，请重新提取")
        };
        let source = doc.extract_source(&pages)?;
        app.io.export_file(index, path, Kind::Pdf, move |target| {
            Ok((source.stage_pdf(target)?, Default::default()))
        })
    });
    Ok(())
}
