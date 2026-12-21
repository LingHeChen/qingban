# 轻办的 Luau 运行时

从 v0.6.0 起，工作区、MCP 查询和命令行查询统一使用 Luau 0.748。Rust 管理文件、授权、撤销记录和表格计算，GPUI 负责原生窗口和文档交互。对照版本是 [Lua 5.4 基线](https://github.com/LingHeChen/qingban/tree/d5b41c60500c618a0e1d34a60158ec7f929a1349)。

## 用一个改动试用

在装有 Rust 1.97、Xcode 和 Metal 工具链的 Mac 上运行这组命令。

```bash
git clone https://github.com/LingHeChen/qingban.git
cd qingban
QINGBAN_GPUI_PROFILE="$PWD/var/try-luau" cargo run --locked --release --features dev-ui -- --example xlsx --new docx
```

在新建的文字文档里输入一行字，先不保存。将 [workspace.luau](../ui/workspace.luau) 里顶部「首页」按钮的 `text("首页",13,green,600)` 改成以下表达式，保存源码。切换两个标签，按钮会随文件类型变化。

```luau
text(if m.ext == "docx" then "文档" else "首页",13,green,600)
```

试着在这行引入语法错误，工作区会保留上一次成功渲染的版本。修好后再次保存，检查文档中的文字和 ⌘Z、⇧⌘Z。只有 `dev-ui` 构建会监听该入口。组件框架文件会在下一次 Cargo 构建时更新。

要比较旧版，可以在另一目录运行 `git worktree add --detach ../qingban-lua54 d5b41c6`，使用独立的 `QINGBAN_GPUI_PROFILE`。两边都不需要安装系统 Lua。

## 从旧脚本迁移

1. 将开发入口保存为 `ui/workspace.luau`，使用 `require("./native-ui")` 或 `require("./ui")`。两个入口共享同一份状态与事件索引。组件运行时的内部模块位于 `ui/runtime/`。
2. 将分析脚本保存为 UTF-8 文本，参照 [对账示例](../engine/examples/analysis/reconcile.luau)。MCP 的 `run_analysis` 仍接收 `script` 字符串，命令行仍用 `--input` 绑定数据。原来的工作簿无需转换。
3. 将依赖 Lua 5.4 整数语义的代码改成显式校验。路由的整数参数要求数值有限、没有小数且在精确范围内。使用字符串传递长编号，避免数值字面量舍入。旧版字节码不能在新运行时加载。

## 脚本边界

- 仓库中的 Luau 文件统一启用 `--!strict`。原生控件、样式、事件、泛型状态和模型字段可由 [Luau 分析器](https://github.com/luau-lang/luau/releases/tag/0.748) 检查。检查和发布流水线都运行同版本分析器。异构状态和控件属性仍需在运行时校验。热更新会编译并试渲染，运行中的应用不会额外启动静态分析器。
- 内置脚本在 Cargo 构建时编译。开发模式约每 100 毫秒检查一次入口文件，在后台读取和编译 UTF-8 文本，在新虚拟机中试渲染后切换。输入法组词、弹窗和放映期间暂缓切换。脚本内部的临时状态随虚拟机重建，Rust 持有的文档和编辑历史保留。
- 工作区只能引用内置模块。MCP 和命令行每次用独立的 Luau 状态构造查询计划，保留表别名与既有授权检查。查询无法读取本地路径、加载外部模块或替换界面脚本。宿主不接受外部字节码。参考 [Luau 的沙箱说明](https://luau.org/sandbox/)。
- 工作区虚拟机限 64 MiB，每次事务最多 50 万个检查点。查询虚拟机限 16 MiB，每个查询最多 15 万个检查点。检查点按函数调用和循环回边计数，不等于毫秒或源代码行数。MCP 查询源码上限 64 KiB，命令行查询和开发入口各 1 MiB。
- 常用 `qb.read`、`filter`、`group_by`、`agg`、`sort` 等写法不变。Luau 与 Lua 5.4 [存在语法和运行时差异](https://luau.org/compatibility/)。需要精确匹配的编号应始终用字符串，列类型设为 `text`。例如 `col("订单号"):eq("9007199254740993")`。超出 ±(2⁵³−1) 的数值筛选参数会被拒绝，避免误匹配。金额合计由 Rust 按指定精度执行。

## 验证与性能

Apple M4、32 GB、macOS 27.0.1、Rust 1.97.0，`release` 优化，无 JIT。运行 [同一份测试](../src/editor/tests/runtime_bench.rs)，每项预热后采集 31 组批次，计算单次耗时中位数。两个版本交替运行 10 轮，表中为各轮中位数的中位数。比较包含预编译、快照缓存和脚本实现变化，结果仅适用于本工作区。

| 场景 | Lua 5.4 | Luau | 耗时变化 |
| --- | ---: | ---: | ---: |
| 首次工作区快照 | 0.962 ms | 0.457 ms | −52.5% |
| 源码热更新，全流程计算 | 0.996 ms | 1.377 ms | +38.3% |
| 模型完全相同 | 79.0 ns | 80.0 ns | +1.3% |
| 状态栏缩放值变化 | 83.9 µs | 70.8 µs | −15.6% |
| 工具栏查找状态切换 | 130.4 µs | 103.6 µs | −20.6% |
| 打开菜单并分发命令 | 107.7 µs | 80.6 µs | −25.1% |
| 生成一个查询计划 | 61.8 µs | 70.2 µs | +13.7% |

首次快照包括虚拟机创建、内置组件加载和示例表格的工作区快照。热更新耗时包含源码编译和新虚拟机校验，不含文件监听间隔。菜单事件包含打开菜单和触发「另存为」的命令分发。查询计划不含文件读取、Rust 计算及传输。这些数值不能代表应用启动时间或屏幕帧率。

实际运行 GPUI 开发窗口，同时打开示例 XLSX 和空白 DOCX。连续修改 12 次工作区，写入到快照被接受的中位时间约 59 ms，包含轮询和线程调度。主线程上校验并切换的中位时间约 1.33 ms。语法错误、无限循环、首次渲染异常均未替换旧界面，恢复有效源码后均可继续更新。自动化测试另覆盖中文编辑历史、状态栏局部刷新、嵌套挂载失败回滚、卸载清理和旧事件移除。[沙箱回归测试](../ui/runtime.spec.luau) 验证批量写入、依赖传播、路由回滚、历史恢复和精确整数边界。

### 订单验证

分别生成 5 万和 30 万行 XLSX，桌面测试驱动与实际 `--mcp` 子进程通信。每组运行总额、日汇总、有效门店前十、全部门店前十、唯一订单汇总和重复总额查询。12 份报表的完整结果均与独立 Python 复算一致，两次重复查询都命中两列缓存、零列缺失。还检查了表格右键菜单、末行跳转、查找、撤销和重复打开。

| 行数 | 收到打开命令到首张表生成绘制指令 | 跳至末行 | 首次总额查询 | 重复总额查询 |
| ---: | ---: | ---: | ---: | ---: |
| 50,000 | 24.0 ms | 69.0 ms | 18.6 ms | 19.7 ms |
| 300,000 | 25.4 ms | 361.6 ms | 102.2 ms | 24.8 ms |

每组工作簿测一次，使用带媒体后端的开发构建。这部分用于验证数据和事件行为，不用于推算语言切换带来的加速比。另用 [对账脚本](../engine/examples/analysis/reconcile.luau) 跑内置 CSV，得到 3 笔差异，合计 170.00。

### 本地复现

```bash
scripts/ci.sh
# 可选，使用 Luau 0.748 分析器
luau-analyze --mode=strict ui/*.luau ui/runtime/*.luau engine/src/analysis/*.luau engine/examples/analysis/*.luau
python3 -B scripts/benchmark_runtime.py --repeat 10 --report var/luau-bench.json
cargo run --release --locked -p qingban-engine --features analysis --bin qingban-data -- \
  run engine/examples/analysis/reconcile.luau --input orders=engine/assets/example.csv
```

无需生成应用包即可验证 MCP 和工作簿。下面的命令使用基础构建。有配套 FFmpeg 时，先执行 `source scripts/media-env.sh`，再将两处 `dev-ui` 改为 `dev-ui,media-ffmpeg`。

```bash
cargo build --release --locked --features dev-ui
binary="$PWD/target/release/qingban-gpui"
runner=$(cargo test --release --locked --features dev-ui --no-run --message-format=json-render-diagnostics |
  python3 -c 'import json,sys; print(next(x["executable"] for x in map(json.loads,sys.stdin) if x.get("executable") and x["target"]["name"]=="qingban-gpui"))')
python3 -B scripts/check_mcp.py offline --binary "$binary"
QINGBAN_MCP_BINARY="$binary" "$runner" mcp_real_child_process --ignored
for rows in 50000 300000; do
  python3 -B scripts/check_large.py --rows "$rows" --runner "$runner" --binary "$binary"
done
```
