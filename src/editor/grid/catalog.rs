use super::*;
use crate::editor::palette::{Entry, entry};

// Tools may open a draft or copy a selection. They never apply a query,
// replace a selection, or write any cells from the command search.
fn show(tab: &mut Tab, f: impl FnOnce(&mut View, &mut Book)) -> Command {
    let v = &mut tab.view;
    if let Body::Sheet(book) = &mut tab.body {
        if book.sheets[v.index].chart_sheet() {
            v.message("请先切换到数据工作表");
        } else if v.grid.filter.busy() || v.grid.preparing() || v.grid.editing_cell() {
            v.message("请先完成当前编辑或筛选");
        } else {
            f(v, book);
        }
    }
    Command::None
}
fn clean_tool(tab: &mut Tab, tool: clean::Tool) -> Command {
    show(tab, |v, b| clean::open(v, &b.sheets[v.index], tool))
}

pub(in crate::editor) const ITEMS: &[Entry] = &[
    entry(
        "跨表对账",
        "多列匹配 差异对比 账单核对 容差 比较",
        "数据 › 跨表对账",
        |t, _| show(t, |v, b| reconcile::open(v, b)),
    ),
    entry(
        "透视汇总",
        "数据透视表 分组统计 交叉分析 pivot",
        "数据 › 透视汇总",
        |t, _| {
            show(t, |v, b| {
                if let Err(e) = pivot::open(v, &b.sheets[v.index]) {
                    v.message(e.to_string());
                }
            })
        },
    ),
    entry(
        "填充空白",
        "空值补齐 向上填充 向下填充 填空 补零",
        "数据 › 填充空白",
        |t, _| clean_tool(t, clean::Tool::Fill),
    ),
    entry(
        "数据去重",
        "删除重复项 删除重复行 唯一值",
        "数据 › 数据去重",
        |t, _| clean_tool(t, clean::Tool::Dedup),
    ),
    entry(
        "重复项高亮",
        "标记重复 查重 重复值",
        "数据 › 重复项高亮",
        |t, _| clean_tool(t, clean::Tool::Highlight),
    ),
    entry(
        "数据分列",
        "拆分文本 分隔符 逗号",
        "数据 › 数据分列",
        |t, _| clean_tool(t, clean::Tool::Split),
    ),
    entry(
        "两列对账",
        "对比两列 比较差异",
        "数据 › 两列对账",
        |t, _| {
            show(t, |v, b| {
                filter::for_column(v, &b.sheets[v.index], v.grid.at.1, true)
            })
        },
    ),
    entry(
        "条件筛选",
        "多条件 过滤 filter",
        "工具栏 › 筛选",
        |t, _| {
            show(t, |v, b| {
                filter::for_column(v, &b.sheets[v.index], v.grid.at.1, false)
            })
        },
    ),
    entry(
        "多列排序",
        "升序 降序 排序优先级",
        "数据 › 多列排序",
        |t, _| {
            show(t, |v, b| {
                filter::sort_options(v, &b.sheets[v.index], v.grid.at.1)
            })
        },
    ),
    entry(
        "按值筛选",
        "勾选 筛选列表",
        "列标题 › 筛选",
        |t, ctx| show(t, |v, b| filter::pick_values(v, b, v.grid.at.1, ctx)),
    ),
    entry(
        "复制为图片",
        "选区截图 复制图片 表格转图片 PNG",
        "右键 › 复制为图片",
        |t, ctx| show(t, |v, b| snapshot::start(v, b, ctx)),
    ),
    entry(
        "选择性粘贴",
        "只粘贴值 仅粘贴值 转置",
        "右键 › 粘贴选项",
        |t, ctx| show(t, |v, _| paste_special(ctx, v)),
    ),
];

pub(in crate::editor) const XLSX: &[Entry] = &[
    entry(
        "合并工作表",
        "合并表格 多表合并 合并汇总 纵向追加 拼表",
        "数据 › 合并工作表",
        |t, _| show(t, |v, b| combine::open(v, b)),
    ),
    entry(
        "插入函数",
        "公式向导 试算 求和 SUM 查找 VLOOKUP XLOOKUP fx",
        "公式栏 › fx",
        |t, ctx| {
            show(t, |v, b| {
                functions::picker::open(ctx, v, &b.sheets[v.index]);
                if v.grid.functions.is_none() {
                    v.message("请选中一个已加载、可编辑的单元格");
                }
            })
        },
    ),
    entry(
        "数据验证与下拉列表",
        "有效性 下拉框 输入限制",
        "数据 › 数据验证",
        |t, _| show(t, |v, b| validation::open(v, &mut b.sheets[v.index])),
    ),
    entry(
        "导出 CSV",
        "表格转CSV 另存为CSV",
        "数据 › 导出 CSV",
        |_, _| Command::ExportCsv,
    ),
];
