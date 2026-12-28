use super::*;
use crate::editor::palette::{Entry, entry};

fn with_deck(tab: &mut Tab, open: impl FnOnce(&mut View, &Deck)) -> Command {
    if let Body::Slides(deck) = &tab.body {
        open(&mut tab.view, deck);
    } else {
        tab.view.message("请先打开演示文稿");
    }
    Command::None
}

fn graphic_editor(view: &mut View, d: &Deck) {
    let shapes = &d.slides[view.index].shapes;
    let available = |s: &Object| !s.design.hidden && !s.design.locked && s.graphic().is_some();
    let chosen = match view.selection {
        Some(index) if !view.objects.multiple() && shapes.get(index).is_some_and(available) => {
            Some(index)
        }
        None => {
            let mut objects = shapes.iter().enumerate().filter(|(_, s)| available(s));
            objects
                .next()
                .filter(|_| objects.next().is_none())
                .map(|(index, _)| index)
        }
        _ => None,
    };
    if let Some(index) = chosen {
        open_graphic(view, index);
        view.graphic.focus();
    } else {
        view.message("请先选中一个可编辑的图表、表格或 SmartArt");
    }
}

pub(in crate::editor) const ITEMS: &[Entry] = &[
    entry(
        "幻灯片浏览",
        "缩略图 幻灯片排序 多选 拖动 隐藏 sorter",
        "视图 › 浏览",
        |tab, _| {
            with_deck(tab, |v, _| {
                if !v.objects.sorter.active() {
                    sorter::toggle(v);
                }
                v.objects.pages.reveal = true;
            })
        },
    ),
    entry(
        "新增节或重命名节",
        "分节 章节 分组 整理 section",
        "浏览 › 管理节",
        |tab, _| with_deck(tab, |v, d| sorter::name_at_page(d, v)),
    ),
    entry(
        "从此页放映",
        "全屏 演示 播放 F5 slideshow",
        "放映 › 从此页放映",
        |tab, ctx| with_deck(tab, |v, _| v.start_presentation(ctx, false)),
    ),
    entry(
        "自定义放映",
        "放映顺序 方案 选页 custom show",
        "放映 › 自定义放映",
        |tab, _| with_deck(tab, custom::open),
    ),
    entry(
        "演讲者备注",
        "演讲稿 讲稿 备注 notes",
        "右键 › 演讲者备注",
        |tab, _| {
            with_deck(tab, |v, _| {
                objects::select(v, None);
                v.inspector.open_notes();
            })
        },
    ),
    entry(
        "切换和动画",
        "幻灯片切换 过渡 效果 animation transition",
        "放映 › 切换、动画和备注",
        |tab, _| with_deck(tab, |v, _| v.inspector.open_effects()),
    ),
    entry(
        "幻灯片版式",
        "母版 模板 布局 layout",
        "设计 › 版式",
        |tab, _| with_deck(tab, layout::open),
    ),
    entry(
        "设置背景",
        "幻灯片背景 颜色 图片填充 background",
        "设计 › 背景",
        |tab, _| with_deck(tab, background::open),
    ),
    entry(
        "页脚与页码",
        "幻灯片编号 日期 时间 footer",
        "插入 › 页脚与页码",
        |tab, _| with_deck(tab, footers::open),
    ),
    entry(
        "编辑图表、表格或 SmartArt",
        "图表数据 数据源 关系图 chart table",
        "双击图表或表格",
        |tab, _| with_deck(tab, graphic_editor),
    ),
];
