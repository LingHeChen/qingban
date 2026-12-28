//! Discoverable PDF tools open their normal editor or picker. A search result
//! never silently accepts a draft, modifies the PDF or writes to disk.
use super::*;
use crate::editor::palette::{Entry, entry};

pub(in crate::editor) const ITEMS: &[Entry] = &[
    entry(
        "PDF 转图片",
        "导出图片 转长图 合成长图 PNG JPG JPEG 灰度",
        "页面 › PDF 转图片",
        |tab, ctx| open(tab, ctx, PageAction::ExportImages),
    ),
    entry(
        "拆分 PDF",
        "分割 分页 拆成多个文件",
        "页面 › 拆分 PDF",
        |tab, ctx| open(tab, ctx, PageAction::Split),
    ),
    entry(
        "提取页面",
        "另存指定页 选择页码 导出范围",
        "页面 › 提取页面",
        |tab, ctx| open(tab, ctx, PageAction::Extract),
    ),
    entry(
        "合并 PDF",
        "拼接 插入 PDF 多个文件",
        "页面 › 合并 PDF",
        |tab, ctx| open(tab, ctx, PageAction::Merge),
    ),
    entry(
        "编辑 PDF 原文",
        "修改文字 排版 段落 改字 文本",
        "工具栏 › 编辑 PDF",
        |tab, ctx| open(tab, ctx, PageAction::Edit),
    ),
    entry(
        "替换图片",
        "换图 更换照片 替换原图",
        "编辑 PDF › 选中图片",
        replace_picture,
    ),
    entry(
        "批注列表",
        "便签 回复 批注管理 查看备注",
        "工具栏 › 批注列表",
        |tab, ctx| open(tab, ctx, PageAction::Reviews),
    ),
    entry(
        "页面裁边",
        "裁切页面 剪裁 裁剪 PDF 去白边",
        "页面 › 页面裁边",
        |tab, ctx| open(tab, ctx, PageAction::Trim),
    ),
    entry(
        "手写签名",
        "签字 签名档 手写签字",
        "工具栏 › 手写签名",
        |tab, ctx| open(tab, ctx, PageAction::Sign),
    ),
    entry(
        "PDF 水印",
        "文字水印 删除水印 添加水印",
        "页面 › 水印",
        |tab, ctx| open(tab, ctx, PageAction::Watermark),
    ),
];

fn check(d: &Pdf, v: &mut View, which: PageAction) -> Result<()> {
    ensure!(v.index < d.pages.len(), "请先打开 PDF 页面");
    ensure!(
        v.pdf.images.is_none()
            && v.pdf.extract.is_none()
            && v.pdf.split.is_none()
            && !v.pdf.pages.deleting,
        "请先关闭当前 PDF 窗口"
    );
    ensure!(!v.pdf.has_pending(), "请先完成或取消当前 PDF 编辑");
    v.pdf.check_placement()?;
    if !matches!(which, PageAction::ExportImages | PageAction::Reviews) {
        ensure!(d.editable(), "此 PDF 限制编辑");
    }
    if matches!(which, PageAction::Split) {
        ensure!(d.pages.len() > 1, "至少需要两页才能拆分");
        ensure!(
            !d.has_form_hint() && d.pages.iter().all(|p| p.copyable()),
            "此 PDF 受保护或含交互表单，无法安全拆分"
        );
    }
    Ok(())
}

fn open(tab: &mut Tab, ctx: &CanvasContext, which: PageAction) -> Command {
    let Body::Pdf(d) = &mut tab.body else {
        return Command::None;
    };
    let v = &mut tab.view;
    let mut command = Command::None;
    if let Err(e) = check(d, v, which) {
        v.message(e.to_string());
    } else {
        page_action(ctx, d, v, &mut command, which);
    }
    ctx.request_repaint();
    command
}

fn replace_picture(tab: &mut Tab, ctx: &CanvasContext) -> Command {
    let Body::Pdf(d) = &tab.body else {
        return Command::None;
    };
    let v = &mut tab.view;
    if let Err(e) = check(d, v, PageAction::Edit) {
        v.message(e.to_string());
    } else if v
        .pdf
        .editor
        .draft
        .as_ref()
        .is_some_and(|draft| Tool::from_content(&draft.item.content) == Tool::Image)
    {
        content::replace_image(v);
    } else {
        v.pdf.enter(Tool::Select);
        v.message("先点击页面中的图片，再点「替换图片」选择新图");
    }
    ctx.request_repaint();
    Command::None
}
