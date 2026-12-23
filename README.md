# 轻办

[下载轻办](https://fuyaten.online/#work/qingban) · [GitHub Releases 和 SHA-256](https://github.com/LingHeChen/qingban/releases/latest) · [Luau 脚本迁移与实测](docs/Luau.md)

独立的轻办桌面版。工作区使用 Luau 0.748 和 mlua 0.12.3，窗口、文本输入、控件、文档画布与媒体画面使用 GPUI。文档读写、排版数据、历史记录、打印和本机分析继续使用轻办的 Rust 引擎。日常编辑可以离线使用，应用没有内置模型、聊天入口或 API 密钥配置。

## 在 Mac 上安装

使用 Apple 芯片和 macOS 13 或更高版本的 Mac 可下载 `Qingban-版本号-macOS-arm64.dmg`。打开映像，将「轻办」拖到「应用程序」文件夹，再推出映像。应用内含 Luau 和文档引擎，无需另装脚本运行时。新旧应用的显示名称相同。需要保留旧版时，请先给旧的「轻办.app」改名或在复制时选择保留两者。设置和最近文件列表仍各自保存。

## 在 Windows 上安装

Windows 10 / 11 x64 有两种下载方式，均未签名，系统可能显示「未知发布者」。请核对下载来源和同名的 `.sha256` 文件。

- 安装版 `Qingban-版本号-windows-x64-setup.exe` 只为当前用户安装，不修改文件的默认打开方式。可从开始菜单启动「轻办」，在系统设置中卸载。
- 免安装版 `Qingban-版本号-windows-x64.zip` 需要先完整解压，再打开 `Qingban.exe`。请保留同一目录中的 PDFium 和媒体 DLL。

两种方式使用相同的可执行文件，设置保存在 `%LOCALAPPDATA%\QingbanGPUI`。如果同时保留原版，请按安装路径区分。

## 检查更新

从 0.6.4 起，首页显示当前版本和「检查更新」。也可以从「关于轻办与快捷键」进入，Mac 还可使用「轻办」菜单。**正在使用 0.6.3 或更早 GPUI 版的用户，请先从[个人站](https://fuyaten.online/#work/qingban)下载并安装一次新版。**

- 启动时默认在后台查询个人站的公开版本信息。不会发送文档、文件名或本机路径。可以在更新面板关闭「启动时检查更新」，手动检查仍然可用。
- 更新面板会显示版本说明、下载大小和所选路线。可以稍后提醒或跳过本版，手动检查时仍能查看跳过的版本。
- 从 0.6.9 起，轻办按总下载量比较直达增量、多段增量和完整包。每段都验证签名和文件，途中不会运行中间版本。无法使用增量包时，在应用内尝试一次完整更新。
- 点「下载并重启安装」后，轻办会在校验通过后自动安装。若有未保存的文档、正在处理文件或选择了后台下载，完成后再点「重启安装」。主动取消下载不会触发完整包下载。
- 网络或校验出错时可以重新检查。安装失败后可从面板前往个人站手动下载。0.6.4 至 0.6.6 客户端只能使用直达增量包。

## 旧版 Office 兼容模式

macOS 和 Windows 均可用「打开」或拖放导入 Office 97–2003 二进制文档。轻办在本机将内容转换到内存中的新版文档，保留原文件名和路径。转换无需联网或安装其他办公软件，打开时不会在原件旁边写文件。

窗口标题和状态栏会显示「兼容模式」。点击状态栏标记、按保存快捷键，或在关闭时选择保存，都可以另存为新版文件。原目录已有同名新版文件时，轻办会建议带编号的文件名。取消保存后可以继续编辑，另存成功后标签切换到新文件。旧格式只作为输入。

| 打开 | 另存为 | 常用内容 |
| --- | --- | --- |
| DOC | DOCX | 正文、段落和字符样式、表格列宽与行高、常用合并单元格、分页、页眉页脚和常见图片。可识别的浮动图片转为行内图片 |
| XLS | XLSX | BIFF8 多工作表、数值和日期、常用公式和共享公式、合并区域、样式、常用打印设置及可识别的工作表图表和图表工作表。可继续筛选和分析 |
| PPT | PPTX | 幻灯片顺序、页面尺寸、文本框、基础图形、常见图片、原生表格、背景和演讲备注 |

导入上限为 256 MiB。暂不支持加密文件、早期二进制版本，以及改后缀的网页和 RTF。宏、外部链接和嵌入程序不会导入或执行。复杂表格、页眉页脚、图表、母版、动画及特殊对象可能简化或缺失。遇到无法还原的公式，轻办会尽量保留上次保存的计算结果，分别提示仅有缓存和没有缓存的数量。**对账或打印前请核对关键数据和版式，并保留原件。**

## 从源码试用

[运行检查](https://github.com/LingHeChen/qingban/actions/workflows/ci.yml) · [发布流程](docs/发布.md) · [MITNC-1.0](LICENSE)

Apple 芯片的 Mac 上安装 Rust 1.97、Xcode 和 Metal 工具链后，在仓库根目录运行以下命令。它会用独立的设置目录打开内置的工作簿和空白文档。修改 `ui/workspace.luau` 中的「首页」文字并保存即可观察热更新。

```bash
QINGBAN_GPUI_PROFILE="$PWD/var/try-luau" cargo run --locked --release --features dev-ui -- --example xlsx --new docx
```

[演讲练习](examples/演讲练习.pptx) · [放映练习](examples/放映练习.pptx) · [数据整理](examples/数据整理样例.xlsx)

试用演示文稿和数据整理时也可以直接打开仓库样本。内嵌视频播放需要 [媒体后端](#打包)。

```bash
QINGBAN_GPUI_PROFILE="$PWD/var/try-samples" cargo run --locked --release --features dev-ui -- \
  "$PWD/examples/放映练习.pptx" "$PWD/examples/数据整理样例.xlsx"
```

- 首页可新建六种文件、打开本地文件、拖放、搜索最近记录、加星、打开示例副本或将图片合为 PDF。移除记录不会删除文件。
- 在示例表格里把 B2 从 45 改为 50，D2 应显示 1200。按 ⌘G 输入 `B1:D3` 定位，⌘C 复制，再定位到 A6 并按 ⌘V 粘贴。用 ⇧⌘S 另存副本。
- ⌘F 查找，⌘P 打印预览，⌘E 导出 PDF，⌘Z 撤销，⇧⌘Z 重做，⌘0 回到首页，⌘1 至 ⌘9 切换标签。⌘, 显示快捷键。关闭有修改的标签会提示保存。

### 常用工作

| 文件 | 可用操作 | 使用时注意 |
| --- | --- | --- |
| DOCX | 正文、选区样式、段落与大纲、插图、规则表格、行内图表和 SmartArt、查找替换。可显示分节、页眉页脚、合并单元格、脚注与部分公式 | 复杂对象只读，替代字体、浮动布局和修订可能与 Word 有差异。参见 [Word 排版验证](docs/DOCX验证.md) |
| XLSX | 单元格与公式栏、常用公式、矩形复制粘贴、工作表、列宽与格式、筛选排序、填充、对账、结果导出、大表分页、从选区创建图表或 SmartArt | 部分公式沿用文件缓存，复杂图表、共享公式及跨行合并有局限 |
| CSV | 保留前导零、分隔符、引号、字段内换行，按可见行筛选、对账与编辑 | 按文本保存，等号开头的字段不作为公式执行 |
| PPTX | 主题与多母版、版式、组合图形、原生表格、图表与 SmartArt 编辑、动画与切换、独立演讲者窗口、音视频 | 复杂时间轴会保留原稿，部分高级效果、图表和字体近似显示。参见 [PPTX 操作和验证](docs/PPTX验证.md) |
| PDF | 阅读、检索、缩放、旋转、合并、插入、排序、提取页面、文字批注 | 不改写原有正文，无 OCR。重新组页可能丢失文档级信息 |
| Markdown | 预览、编辑、分栏、目录跳转、插入链接与表格、复制代码、PDF 导出 | 仅加载允许的本地图片，预览和打印使用简化排版 |

图表和 SmartArt 从「插入」菜单进入。三种编辑器的操作、读写验证和已知差异见 [图形兼容性](docs/图形兼容性.md)。

建议重要文档先另存副本核对。支持系统打印预览和 PDF 导出，未用实体打印机出纸。GPUI 版使用独立的更新渠道，只接受匹配当前系统、版本并通过签名校验的 GPUI 增量包和完整更新包。macOS 使用独立标识 `local.qingban.gpui`，设置和最近记录默认写入 `~/Library/Application Support/QingbanGPUI`，可通过 `QINGBAN_GPUI_PROFILE` 单独指定目录。没有修改原项目、安装目录或外部客户端配置。

## PPTX 放映

先打开 [演讲练习](examples/演讲练习.pptx)。在第二页按右方向键逐步显示“45 分钟”，继续翻页看色块平滑移动。放映时按 `P` 打开演讲者窗口，拖动左侧当前页可指示观众屏，`H` 在讲者窗口里隐藏备注和预览。单屏演练时请只共享观众窗口。

点绿色播放按钮左侧的检查器，可以切换「切换」「动画」「对象」「备注」。拖动空白处框选，按住 Shift 追加选择。用「排列」对齐和分布，在「对象」面板精确调整角度、位置、尺寸和宽高比。相邻两页的对象可以用相同的唯一 `!!名称` 指定平滑切换的对应关系。

点击绿色播放按钮或按 `F5` 从当前页进入全屏。按钮右侧的下拉菜单可以选择从头放映、从此页放映或在窗口中放映。`Shift + F5` 直接在窗口中放映。退出时恢复之前的窗口状态。

**播放时默认隐藏媒体控制条**。在视频上移动鼠标、移到屏幕底部、暂停、翻页都不会自动弹出控制条。需要操作时按 `C`，再按一次收起，闲置 1.8 秒也会自动隐藏。拖动期间持续显示。需要全程用鼠标时，可以在放映菜单里勾选「移至底部显示媒体控制条」，将指针移到窗口底边中央唤出。这个偏好只在当前标签生效。

| 放映中的操作 | 效果 |
| --- | --- |
| 单击媒体、`K` | 播放或暂停。未启动媒体时 `K` 播放本页第一个媒体 |
| `C`、`J`、`L`、`M` | 切换当前媒体的控制条、后退 5 秒、前进 5 秒、静音或恢复原音量 |
| 单击空白处、空格或回车 | 先完成进行中的切换或动画，再按步骤播放动画、触发页面媒体、翻页 |
| → / ↓、← / ↑ | 前进、后退一步。单击指定对象可以触发它的动画或内部页面链接 |
| Page Up / Page Down、Home / End | 略过动画直接翻页或跳至首末页，按顺序翻页时跳过隐藏页 |
| 输入页码后回车、退格 | 跳页、修正页码。在演讲者窗口预选目的页时，观众看不到输入和预览 |
| `P`、讲者窗口中的 `H` | 打开或关闭讲者窗口、隐藏或显示讲者内容 |
| `B`、`Esc` | 切换黑屏、退出放映。恢复画面只继续黑屏前正在播放的媒体 |

多媒体同时播放时，点击控制条左侧的序号切换控制对象，同页最多 4 个。暂停时拖动进度条会定位视频画面。放映控制条里的静音、音量和循环只作用于当前播放。编辑时选中媒体可设置触发方式和循环，这些设置随文件保存。双击可在编辑区预览。

## 表格边框

在 XLSX 中选中单元格或多个区域，点击工具栏「边框」或右键选择「边框」。可先挑选线型和颜色，再点「全部边框」「外边框」「内部边框」或指定方向。选「无边框」清除框线，保留内容和填充。多选区分别描边，筛选后按可见行操作。一次最多处理 10 万格。

自定义边框会保存到 XLSX。打印和导出 PDF 时，即使关闭「打印网格线」，自定义边框仍会保留。CSV 只保存数据，不提供边框设置。

## XLSX 与 CSV 数据整理

选中连续区域，在「数据」菜单或表格右键菜单选择工具。只选一个单元格时默认检查所在列，分列时也可取消「整列」。应用前可核对数据范围、首行是否为表头、影响数量和样例。预览在后台运行，取消不会更改原表。

- **数据分列** 支持中英文逗号、顿号、分号、制表符、空格、竖线、换行及自定义多字符分隔符。可识别双引号，合并连续分隔符，去除首尾空格。建议选择「追加到末列，保留原文」。从原列开始时，覆盖右侧已有值或公式需要额外勾选确认。新字段按文本写入，保留前导零和以等号开头的文字。
- **数据去重** 可以按单列或多列组合判断，保留第一条或最后一条。空白键跳过，首尾空格、大小写按选项处理。会删除重复记录所在的**整行，包括未选中的列**。筛选或排序后按当前可见行的顺序判断，未出现在筛选结果中的记录保留。分列和去重应用后回到原表，可一次撤销。
- **重复项高亮** 可比较单元格或按指定列比较记录，包含第一次出现的项目。「下一个重复项」按视图顺序循环定位。修改和撤销后会重新检查，排序时标记跟随原始记录。高亮仅在当前工作表中显示，不覆盖原有底色，不写入文件。可用「清除重复高亮」移除。

去重会调整支持的单元格引用、跨表公式、汇总区域和结果缓存。如果其他公式直接引用了待删行，或工作簿含不能安全更新的图表、透视表、结构化表、间接引用、共享或数组公式等，操作会停止并说明原因。分列也会阻止覆盖合并区域和多格公式结果。重要文件先另存副本。

每次最多检查 200 万个比较单元格或生成 200 万个分列字段，分列原文或参与比较的不同键累计上限为 96 MiB。达到限制时可缩小选区。分段去重仅比较各段内部，跨段相同记录需在同一选区中处理。

试用文件与应用分开放置。新目录下可用下面的命令生成样例，生成视频时需要带 libx264 的 ffmpeg。

```bash
python3 -B scripts/check_clean.py --generate var/试用样例
cargo run --locked --release -p qingban-engine --example slide_controls -- var/试用样例/放映练习.pptx
cargo run --locked --release -p qingban-engine --example slide_rehearsal -- var/试用样例/演讲练习.pptx
```

## 本机 MCP

本机 MCP 默认关闭。需要表格分析时，打开右上角 **MCP → 启用本机 MCP → 复制安装提示词**，粘贴到支持配置 MCP 的可信 Agent 中。可先点「预览提示词」核对地址和程序路径。复制本身不会联网、修改客户端配置或授予表格权限。

提示词让 Agent 配置两项服务。远程 `qingban_skills` 通过 Streamable HTTP 按需读取 Skiva 上的公开技能 `qingban-analysis`，本机 `qingban_gpui` 通过 stdio 连接轻办。验证时以 `list_workbooks` 返回的 `connected` 为准，即使还没打开表格也能判断连接状态。

仅需本机服务时可直接复制 Codex 或通用 JSON 配置。命令指向当前可执行文件，参数为 `["--mcp"]`。搬动应用后应重新复制配置。客户端和桌面实例需使用同一配置目录。

1. 打开「报名对账明细.csv」示例，按 ⌘G 输入 `D2:D8,E2:E8,G2:G5`。也可按住 ⌘ 追加选区。
2. 外部客户端调用 `list_workbooks` 核对颜色与坐标，通过 `request_access` 申请蓝色和橙色两个选区。桌面确认后，凭本连接返回的 `grant_id` 进行 `inspect_workbook`、`read_selection` 或 `run_analysis`。
3. 在 `run_analysis` 中传入 `selections = ["蓝色","橙色"]`，使用下面的查询比对应收和实收。预期 3 笔差异，合计 170。使用 `analysis_help` 查看更多算子，使用 `release_access` 结束普通授权。

```luau
local region: string = "selection"
return qb.read(region)
  :calculate("差额", "D", "-", "E")
  :filter(col("差额"):ne(0))
  :agg({n=count(), gap=sum("差额")})
```

启用后，本机客户端可看到已打开表格和演示文稿的文件名、完整路径、活动工作表、选区和页码。读取表格内容需授权。普通选区授权会随选区变化失效。面板中的「完全控制」仅对当前连接开放所有已打开及随后打开表格的只读分析，含未保存、隐藏及筛掉的行，直到手动关闭或断开。建议按需授权选区。公式分析使用文件缓存，缓存可能过期或缺失。计算在本机运行，外部客户端如何处理返回值和预览图取决于该客户端。

### 用分析结果制图

例如，在轻办中打开明细表和《月报.pptx》，告诉 Agent「按地区汇总销售额，画柱状图，插入《月报.pptx》第 3 页，再放到原工作簿的新表中」。每次插入都会在目标窗口预览并请求确认，包括完全控制模式。确认后可撤销，文件由用户手动保存。

1. 用 `run_analysis` 按需聚合，例如 `return qb.read('data',{sheet='明细'}):group_by('地区'):agg({total=sum('销售额')}):sort('total','desc')`。保留 `grant_id` 和对应报告的 `result_id`。
2. 调用 `create_chart`，传入这两个 ID 和 `category="地区"`、`series=["total"]`、`kind="column"`。工具按报告的完整内容和顺序制图，返回 `chart_id` 和 PNG 预览（渲染可用时）。只需看图，到这里即可。
3. 用 `list_chart_targets` 按名称和路径核对轻办里已打开的目标，向 `insert_chart` 传入 `chart_id` 和 `target_id`。PPTX 必须指定已有页码 `slide`，从 1 开始，可用 `rect=[0.1,0.2,0.8,0.7]` 指定相对位置和大小。图表内嵌独立数据，之后可编辑。
4. XLSX 默认在新建的「图表数据」工作表中放置数据和关联图表。也可传 `sheet` 和 `anchor`，把图表放在现有工作表的指定位置。修改新表的单元格会更新图表，修改原始明细需重新分析。CSV 只能作为分析来源。写入来源工作簿会改变授权快照，多目标时先写其他文件。

同一连接下，结果和图表各保留最多 10 分钟，授权撤销后失效。单张图表上限为 16,384 行、32,768 个单元格和 512 KiB。超限时先分组汇总，具体类型和参数见 `analysis_help`。

## 从源码运行

仓库包含编译需要的文档引擎、Luau 组件运行时、原生桥接代码、模板和测试。只需克隆这一份仓库。macOS 请安装 Rust 1.97、Xcode 和 Metal 工具链。Windows x64 需要 Rust MSVC 工具链、Visual Studio C++ 构建工具和 Windows SDK。尚未提供 Linux 文档后端。

| 目录 | 作用 |
| --- | --- |
| `engine/` | 文档读写、打印、数据整理、批处理分析及媒体后端，基于轻办 0.5.0 的引擎 |
| `ui/native-ui.luau`、`ui/runtime/` | Luau 组件、响应式状态、事务、快照与生命周期 |
| `ui/workspace.luau` | 首页、标签、通用命令栏、状态栏、菜单与常用对话框 |
| `src/app`、`src/controls`、`src/editor` | GPUI 视图、输入、绘制、格式编辑器和权限面板 |

```bash
git clone https://github.com/LingHeChen/qingban.git
cd qingban
cargo run --locked --release -- --example xlsx --new md
cargo run --locked --release --features dev-ui -- --example docx
# 可选批处理客户端，单独构建，不进入应用包
cargo run --locked --release -p qingban-engine --features analysis --bin qingban-data \
  -- run engine/examples/analysis/reconcile.luau --input orders=engine/assets/example.csv
```

开发模式约每 100 ms 检查本地 `ui/workspace.luau`。新脚本在后台编译，随后在独立的 Luau 状态中试渲染，通过后切换。编辑中的正文、撤销栈和工作簿继续由 Rust 持有。默认发布版内置脚本，关闭文件监听。标签栏、命令栏和状态栏按变更独立缓存，文档区域用 GPUI 直接绘制。文档内容、MCP 请求和授权句柄不会作为 Luau 界面代码执行。

## 打包

### Windows

[Windows 流程](.github/workflows/windows.yml) 可手动运行。在 `package` 选项打开时，流程会产出安装版、免安装版及对应 SHA-256 文件，并在临时 Windows 环境验证。发布标签触发的流程会等待两个平台都通过验证。

Ubuntu 构建机使用 `scripts/build_ffmpeg_windows.sh` 从固定版本源码构建 Windows x64 动态库，依赖 `gcc-mingw-w64-x86-64-win32`。在 Windows 上将 `var/windows-media` 中的 6 个 DLL 复制到程序和测试程序旁。运行 `python scripts/release/pdfium.py target/debug/deps target/debug` 放置已校验的 PDFium，再用 `cargo run --locked --features media-ffmpeg` 启动。完整的打包参数和安装验证见[发布文档](docs/发布.md)。

### macOS

```bash
# 无需外部 FFmpeg 的基础包，仍有 MCP
scripts/bundle.sh
scripts/archive.sh

# 包含 PPTX 媒体播放
scripts/prepare_ffmpeg.sh
scripts/bundle.sh --media
scripts/archive.sh
```

默认使用 `compact`，用 `QB_BUILD_PROFILE=release` 可切换到普通优化构建。第一次构建需要 Cargo 依赖，缓存齐全后可给 `bundle.sh` 追加 `--offline`。本机运行 `bundle.sh` 会使用临时签名。GitHub 发布工作流单独执行 Developer ID 签名和 Apple 公证。

本地打包复用 `dist/macos.noindex/轻办.app`，ZIP 和 DMG 仍放在 `dist/`。只做验证时运行 `scripts/verify.sh`，它会在退出时清理本次测试的应用副本。手动解包或测试其他版本时，请使用[临时测试目录](docs/发布.md#本机打包与验证)。

`scripts/prepare_ffmpeg.sh` 下载并校验指定的 FFmpeg 9.1 源码，在 `var/ffmpeg-compact/install` 构建精简动态库。也可显式设置 `QB_FFMPEG_DIR` 和 `QB_FFMPEG_SOURCE`。从本地 FFmpeg 9.1 源码重建精简库时，第二个参数必须是尚不存在的输出目录。

```bash
scripts/build_ffmpeg_minimal.sh /path/to/ffmpeg-9.1 "$PWD/var/ffmpeg-compact"
scripts/bundle.sh --media
scripts/archive.sh
```

媒体版动态链接 FFmpeg，保留源码校验值、许可证和对应的构建脚本。`QB_FFMPEG_ARCHIVE` 可指向已有的同版源码 tar.xz。默认打包脚本从源码目录生成。本地生成的 macOS 小 ZIP 只放运行所需的应用，完整 ZIP 在应用旁附带源码和校验文件。两份 ZIP 的应用内容相同。**对外转交媒体版请使用含源码的完整包**。在 `dist/sizes.json` 中可查询实际字节数。

[Lua 5.4 基线的验证记录](docs/验证.md) 包括独立复算、原生窗口操作、包体对比和已知限制。


## 许可

本仓库自有代码和示例使用 [MIT + NO CLAUDE（MITNC-1.0）](LICENSE)。这是带特定主体排除条款的源码可用许可，允许其他使用者按条款商用。完整条款以 LICENSE 为准。[上游模板](https://github.com/the-shop/mitnc/tree/c60939f0d38bcd3368c16680de33d2cf96adb87a)。

GPUI、mlua、Luau、FFmpeg、字体和其他第三方作品继续遵循各自的原始许可。见 [notices](notices)、[字体许可](engine/assets/windows/NotoSansSC-OFL.txt) 和应用的 `Contents/Resources/Notices`。测试清单指向外部项目的样本，样本版权归各权利人所有。
