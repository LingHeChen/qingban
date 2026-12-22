# 轻办 Luau 输入与算子

先核对当前服务的工具定义。可用 `analysis_help` 查询语法，不需要工作簿授权。以下代码作为 `run_analysis.script` 传入。

## 输入边界

- **选区**默认首行是数据，列名为原列字母。确认第一行确为表头后才设 `header=1`。表头行号相对于输入从 1 开始。按单块 ID 读取，如 `qb.read('s1')`。选区内不要指定其他工作表。
- **多选区**只有起止行一致且业务上逐行对应时，才用 `qb.read('selection')` 横向合并。中间未选列不会加入。起止行不同或各自独立排序时，按 ID 分别读取，核实同名业务键后关联，或分别汇总。仅行数相同不足以证明对应关系。
- **可见行**按选区视图顺序分析。`projected=true` 时不要从地址推算原始行号，`source_rows` 可能截断。核对用户要求的是筛选结果还是全部原始行。
- **整本**用 `qb.read('data')`，默认活动表和首行表头。指定工作表时使用实际名称或从 1 开始的序号。整表可能包括隐藏行、筛掉的行和未保存修改。传入 `selections` 限定后不能再读 `data`。一次查询只用一个工作簿授权，跨文件可分别汇总并比较，不声称已逐行关联。

需要少数原值时用 `read_selection`，传 `grant_id`、单个 `selection`、`offset=0` 和 `limit=5`。检查 `rows[].row`、`formula_cells` 和 `missing_formula_values`。若要验证键唯一性，改用全量分组查询。

## 查询写法

| 目的 | 写法 | 注意事项 |
| --- | --- | --- |
| 只读指定列 | `qb.read('data',{sheet='明细',columns={'单号','金额'},types={['单号']='text',['金额']='decimal:2'}})` | 表名和类型须与输入一致 |
| 比较 | `t:filter(col('金额'):gt(0))` | 支持 eq、ne、lt、le、gt、ge。连续 filter 表示同时满足 |
| 比较两列 | `t:filter(col('D'):different(col('E')))` | 含单侧为空，不含两侧都空 |
| 找文本 | `t:filter(col('地区'):starts_with('华'))` | 子串用 contains。空值用 is_null 或 not_null |
| 保留输出列 | `t:select('单号','金额')` | 输入裁剪优先用 columns |
| 按键取首行 | `t:distinct('单号')` | 会丢弃同键其余行，不能代替分笔汇总 |
| 加计算列 | `t:calculate('差额','应收','-','实收')` | 新列名不可重复。两项都是列名，支持 +、-、*、/ |
| 全表统计 | `t:agg({n=count(),valid=count('金额'),total=sum('金额')})` | 前两项分别是行数和非空金额数。另有 avg、min、max |
| 分组排名 | `t:group_by('商户'):agg({s=sum('金额')}):sort('s','desc'):limit(10)` | 先分组，后排序。升序用 asc |
| 纵向追加 | `a:union_all(b)` | 先核对列名、顺序、类型和单位。保留重复行 |
| 同名键关联 | `a:join(b,{'单号'},'left')` | inner 只留匹配行。先验证右表键唯一，空键不匹配 |

返回单个计划时用 `return t:agg({n=count()})`，读取 `reports.result`。返回多个计划时用 `return {summary=t:agg({n=count()}),sample=t:limit(3)}`，读取对应名称。只在需要明细时加 sample。报表名不代表执行次序。
