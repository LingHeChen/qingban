use super::*;
use crate::editor::palette::{Entry, entry};

pub(in crate::editor) const ITEMS: &[Entry] = &[
    entry(
        "邮件合并",
        "批量 生成文档 套打 发函 数据源 插入合并域 名单 邀请函 mail merge CSV XLSX",
        "工具栏 › 邮件合并",
        |tab, ctx| {
            if let Body::Word(d) = &tab.body {
                mail_merge::open(ctx, d, &mut tab.view);
            }
            Command::None
        },
    ),
    entry(
        "文档大纲",
        "导航 标题 章节 跳转 outline",
        "工具栏 › 文档大纲",
        |tab, _| {
            tab.view.sidebar = true;
            Command::None
        },
    ),
    entry(
        "页面设置",
        "纸张 大小 版式 方向 横向 纵向 页边距 标尺 分页符 A4 page setup",
        "页面 › 版式",
        |tab, ctx| page_tab(tab, ctx, 0),
    ),
    entry(
        "页眉",
        "抬头 顶端 header",
        "页面 › 页眉",
        |tab, ctx| page_tab(tab, ctx, 1),
    ),
    entry(
        "页脚与页码",
        "插入页码 总页数 底部 编号 footer page number",
        "页面 › 页脚",
        |tab, ctx| page_tab(tab, ctx, 2),
    ),
    entry(
        "自动目录",
        "插入目录 生成目录 更新目录 刷新目录 标题级别 toc",
        "页面 › 自动目录",
        |tab, ctx| page_tab(tab, ctx, 3),
    ),
    entry(
        "批注",
        "评论 添加批注 查看批注 审阅 comment",
        "审阅 › 批注",
        |tab, _| review_panel(tab, review::Mode::Comment),
    ),
    entry(
        "修订记录",
        "接受修订 拒绝修订 查看变更 留痕 track changes",
        "审阅 › 修订记录",
        |tab, _| review_panel(tab, review::Mode::Revision),
    ),
    entry(
        "书签",
        "定位 跳转 bookmark",
        "审阅 › 书签",
        |tab, _| review_panel(tab, review::Mode::Bookmark),
    ),
    entry(
        "超链接",
        "插入链接 编辑网址 网页 地址 hyperlink",
        "审阅 › 超链接",
        |tab, _| review_panel(tab, review::Mode::Link),
    ),
];

fn page_tab(tab: &mut Tab, ctx: &CanvasContext, index: usize) -> Command {
    if tab.view.word_tracking {
        tab.view.message("请先结束文字修订");
    } else {
        page::request(ctx, index);
    }
    Command::None
}

fn review_panel(tab: &mut Tab, mode: review::Mode) -> Command {
    if let Body::Word(doc) = &tab.body {
        let v = &mut tab.view;
        if mode != review::Mode::Revision && doc.lines[v.index].is_toc() {
            v.message("请先将光标移出自动目录");
        } else {
            mode.open(doc, v, selection::selected(v));
        }
    }
    Command::None
}
