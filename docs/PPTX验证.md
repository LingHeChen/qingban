# 轻办 GPUI 的 PPTX 放映与验证

适用于独立的 mlua + GPUI 版本。新版读写、动画和界面代码都在这个项目内，继续复用原轻办的 Office 包和媒体接口。验证在 Apple M4 的 macOS 上进行，应用采用本地签名。公开样本只用作测试，未打包进应用。

## 用四页演示稿试放

打开 [演讲练习.pptx](../examples/演讲练习.pptx)，按 `Shift + F5` 在窗口放映，或按 `F5` 从当前页全屏放映。按 `P` 打开独立的讲者窗口。单屏演练时只共享观众窗口，避免共享整个桌面。

1. 第一页问“四场短会，怎么排？”。按右方向键进入第二页，等擦除结束。
2. 单击一次，按编排揭晓最长空档为 45 分钟。按左方向键退回一步，再按右方向键重看。
3. 进入第三页，观察四个橙色会议块移动到同一侧。单击显示连续的 180 分钟。相邻页面使用同一组 `!!名称` 匹配对象。
4. 继续到末页，观察纸飞机切换。按 `B` 黑屏讨论，再按一次恢复。在讲者窗口输入 `2` 可先看目的页，按回车跳转，或按 `Esc` 取消预选。没有预选时 `Esc` 结束放映。

[放映练习.pptx](../examples/放映练习.pptx) 另有三种视频触发方式。媒体控制条默认隐藏，`K` 播放或暂停，`J` / `L` 前后跳 5 秒，`M` 静音。`C` 暂时显示控制条，闲置 1.8 秒自动收起。可在播放菜单单独启用鼠标移到底边唤出。详见 [放映操作](../README.md#pptx-放映)。

## 编辑与放映

绿色播放按钮左侧可以打开检查器，也可从缩略图右键菜单进入。

| 位置 | 可用操作 |
| --- | --- |
| 切换 | 设置进入本页的效果、方向或变体、持续时间、单击和定时换页。可以预览，或从顺序放映中隐藏本页。共 21 种效果，另有“无切换”。 |
| 动画 | 选中一个对象，添加出现、淡入、向右擦除、自下飞入、放大进入、旋转一圈、淡出或消失。可设置单击、与上一动画同时、上一动画之后、延迟和时长。可预览、改动顺序和移除新增效果。 |
| 对象 | 通过顺序列表选择被遮住的对象。可插入矩形、圆角矩形、圆形、三角形、菱形、六边形或箭头。可改名称和填充、调位置和尺寸、锁定宽高比、输入角度或转动 90°。 |
| 备注 | 编辑并保存每页讲稿。多文本框等复杂备注保留为只读。演讲者视图可以调字号、滚动查看备注、暂停或重置计时。 |
| 画布 | 从空白处拖动框选完整落入选框的对象，按住 `Shift` 追加。`Tab` 与 `Shift + Tab` 切换选择。方向键微调 1 磅，配合 `Shift` 移动 10 磅。`⌘D` 复制。双击文本进入编辑。 |
| 位置与层级 | 拖动边角缩放，按住 `Shift` 拖角保持比例，旋转时按住 `Shift` 按 15° 步进。`Option` 暂停吸附。“排列”可对齐和分布。`⌘↑` / `⌘↓` 改变一层，配合 `Shift` 置于顶层或底层。 |
| 放映 | 单击、空格或方向键按步骤播放，动画进行中先完成当前步骤。`Page Up` / `Page Down` 直接翻页，跳过隐藏页。数字加回车定点跳页。支持单击触发对象动画及稿内链接。 |
| 讲者窗口 | `P` 打开或关闭。左侧拖动指示观众屏，右侧切换下一步或下一页。`H` 隐藏或恢复备注和预览。切到另一块显示器时自动隐藏讲者内容。讲者预览取步骤结束时的静态画面，不另播音视频。 |

编辑平滑切换时，给前后两页的同一对象取一个唯一且完全相同的 `!!名称`。先检查有无重名。进入目标页时，等待单击的对象会保持隐藏。原稿中的复杂时间轴可按步预览，只在能保留原有结构的页面追加效果。轻办可识别的新增效果在重开后仍可编辑。

## 验证范围

[输入清单及 SHA-256](../scripts/pptx-fixtures.json) 锁定了每个来源的提交和文件名。38 份有页面的演示文稿共 232 页，另有一份无页模板，预期拒绝并提示。来源包括 22 份 [LibreOffice 兼容性样本](https://github.com/LibreOffice/core/tree/4ba7e6ef395da23c770b2725eeae67b44665afc6/sd/qa/unit/data/pptx)、12 份 [Apache POI 演示文稿](https://github.com/apache/poi/tree/3f76a68f134886bee216bdbefddcde3c72891ec2/test-data/slideshow)、2 份 [python-pptx 样本](https://github.com/scanny/python-pptx/tree/278b47b1dedd5b46ee84c286e77cdfb0bf4594be/features/steps/test_files)，以及 Datawhale 的 [AI 视频课件](https://github.com/datawhalechina/llm-universe/blob/a1d24dd38f70521e0537a4aac1e91709d3795b1b/notebook/C7%20%E9%AB%98%E7%BA%A7%20RAG%20%E6%8A%80%E5%B7%A7/2.%20%E6%95%B0%E6%8D%AE%E5%A4%84%E7%90%86/data/AI%E8%A7%86%E9%A2%91.pptx) 和 [《南瓜书》图示](https://github.com/datawhalechina/pumpkin-book/blob/7592ac1b42d4251e72895018839eef8d034d3c53/docs/chapter4/resources/4_11.pptx) 等 3 份中文文件。

| 文件或场景 | 实际核对内容 |
| --- | --- |
| 大学会议稿 `leadershipsummit` | 16 页、9 套母版。核对版式、擦除、表格及图表，新增页沿用原版式。第 12 页标题与正文已经分开。右下角页码与引文仍有局部重叠，这里保留源坐标。 |
| 技术演讲 `HowWeRefactor` | 28 页，含多层组合、运动路径和 6 页定时换页。第 3 页逐击检查 4 组动画及回退，第 9 页核对引文制表位与页脚，第 10 页核对复合通道。 |
| `GeomLec1` | 第 7 页公式中的 `⇒` 在放映、PDF 和复制出的文本中均可见，原始 Symbol 字符不变。第 8、13 页在 GPUI 窗口检查两端对齐和悬挂缩进。 |
| `Performance_Up`、`poi-keyframes` | 逐段进入、旋转和缩放关键帧、内部跳转及隐藏页。实际放映观察初始、中间和完成状态，回退时重新隐藏尚未出现的对象。 |
| `MorphTransition`、`subtitle-animation` | 核对跨页移动、延时淡入、调整切换持续时间、追加动画及再次打开。纸飞机和旋转切入另用保留原稿扩展节点的副本检查。 |
| `SampleShow` | 打开独立讲者窗口，查看当前页和下一页、讲者备注、计时、字号、预选跳页、黑屏及隐藏内容。导出观众 PDF 后确认备注未混入正文。 |
| `dw-ai-video` | 14 页，按页对照 XML 与 PDF 中的 869 个汉字及顺序，先做 NFKC 标准化。第 7 页改中文标题、备注并添加两段动画，再经 LibreOffice 复开、转 PDF 和重新保存。 |
| `dw-ch4`、`dw-roc` | 检查嵌套组合、图案填充、坐标轴与细线。第 4 页的“含糖率”纵向、“密度”横向，添加组合动画后 5 处图案 XML 保持原样。 |

实际桌面编辑另用文件副本验证拖动与复制、修改中文、对象层级、旋转、等比改宽、撤销重做、演讲者备注、预览效果及保存。精确尺寸用例的宽度改为 180 磅，解包确认高度随比例调整到 167.077 磅。对旋转对象单独输入中文，保存后核对 32.5° 角度、对象名中的 `&` 与颜色。

## 如何解读结果

[回归统计](PPTX回归.json) 分开记录文件、主时间轴、绘制和第三方打开的结果。[逐页色差](PPTX视觉对照.json) 给出每张可见页的数值。本机视觉复核（运行脚本后打开 `var/pptx/reports/review/index.html`） 可以切换并排、滑动或单页查看，选择修复前的中间版或 LibreOffice 作为对照。该页面及图像位于本机测试目录，和应用分开。

- 38 份演示稿打开后原样写回，逐字节一致。在副本中把 864 个未隐藏、未锁定的顶层对象分别向右移动 3.25 磅、向上移动 1.75 磅，重开核对位置、文字、动画、备注和切换。所有原稿在运行前后都重新校验文件摘要。
- 实际解析 37 页备注、19 个稿内链接、173 项主时间轴效果、77 个单击组和 64 次带动画的页面切换。64 次包含开场切换。静态切页单独计算。两处旧式控件只显示静态预览。
- 使用独立的 LibreOffice 配置将全部移动副本转为 PDF，共 230 个可见页。轻办另外验证两张隐藏页。9 份专门编辑过的文稿共 99 页，各完成两次保存和重开。LibreOffice 再把这些文稿各转成 PDF 和 PPTX，核对页数、中文标题、讲者备注和动画数量等。独立解包还检查了母版和媒体的原始字节、动画引用、编号及保留的扩展节点。
- GPUI 的无窗口绘制测试包含内置模板，共取样 947 帧。另在桌面窗口抽查上表中的典型页面。抽帧检查绘制指令、边界、透明度和蒙版，不能用作帧率或逐像素还原率。

### 静态页面比较

只比较未移动对象的原稿。分别以本机轻办和 LibreOffice 导出 PDF，用 Poppler 将对应页统一渲染到 240 × 144 像素，按 12 × 12 像素分块，计算各块 RGB 平均值的平均绝对差，范围为 0 至 255。数字越小，整体色块越接近。它适合发现大面积背景丢失或颜色错误，无法单独证明文字、动画和对象位置都正确。

| 固定样本 | 可见页 | 修复前均值 | 当前均值 | 修复前最大值 | 当前最大值 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 首批 35 份有页文稿 | 211 | 5.102 | 2.505 | 132.214 | 12.283 |
| 追加 3 份中文文件 | 19 | 17.372 | 5.822 | 107.688 | 19.812 |

表中两组基线都取自本轮开发途中保存的 PDF。首批样本的基线早于背景、母版和排版修复，中文文件的基线早于图案和坐标轴修复。两次均使用同一批当前参考图复算。当前 230 个可见页合计均值 2.779，中位数 1.951。母版渐变样本 `poi-themes` 第 9 页由 132.214 降至 1.263，`HowWeRefactor` 第 9 页由 5.945 降至 3.025。各页受字体、换行和参考渲染器差异影响，个别页面的数值仍会上升。

## 本地复现

在项目根目录运行。首次需准备 Rust 依赖、LibreOffice 和 Poppler 的 `pdfinfo`、`pdftotext`、`pdffonts`、`pdftoppm`。测试脚本使用 Python 标准库和独立的临时 LibreOffice 用户目录。首次获取公开样本需要联网。后续验证默认使用本地文件。运行应用无需安装这些测试工具。

```bash
# 首次获取样本，校验摘要并完整比对
python3 -B scripts/check_pptx.py --fetch --libreoffice

# 已有样本时可省略下载参数
python3 -B scripts/check_pptx.py --libreoffice

# 生成本机对照页，默认比较当前版本与 LibreOffice
python3 -B scripts/pptx_review.py

# 本机另有此前保存的两组原稿 PDF 时，可以纳入历史对照
python3 -B scripts/pptx_review.py --before var/pptx/pre/pdf-before --before var/pptx/pre/zh-pdf

# 生成可编辑的练习文稿，输出文件需尚不存在
cargo run --release --locked -p qingban-engine --example slide_rehearsal -- var/演讲练习.pptx

# 准备好媒体和其余桌面验证样本后运行整个项目的检查与打包
scripts/verify.sh --offline --media --large --exports --pptx
```

输出位于 `var/pptx/reports`。`pdf` 为轻办导出原稿，`reference` 为独立引擎的原稿输出，`moved` 与 `authored` 分别放批量移动和指定编辑的副本。`review/index.html` 与相邻的 `images` 目录需要放在一起。样本和这些大文件不进应用归档。

## 兼容性边界

- 复杂母版可以继承、显示和保留。编辑器以当前页面对象为主，暂时没有完整的母版设计视图。分组对象按整体编辑。部分图表、SmartArt、WMF、艺术字和图案使用近似绘制。替代字体会影响换行、字距和项目符号。纵向旋转文本已覆盖图中坐标轴，东亚多列竖排和部分双向排版仍有限制。
- 平滑切换支持对应对象的位置、尺寸、旋转及外观过渡。逐字变形、三维效果、纸飞机折叠和特殊时间轴的细节可能不同。复杂动画分支保留在文件里，部分只读。LibreOffice 重新保存本轮样本时将部分平滑切换降为淡化，还会丢掉纸飞机扩展。轻办另对这两种原始 XML 分支做了保存检查。
- 本机实测使用单台 Mac 的独立窗口。未连接双屏投影设备，未在 Microsoft PowerPoint 中逐页复核。Windows 仅做了交叉编译检查，Windows PDF 后端仍缺少若干旋转、裁切等图形能力。正式演讲前建议在目标机器上试放涉及特殊字体、视频或复杂时间轴的几页。
- 实现参考了 Microsoft 的 [PresentationML 结构](https://learn.microsoft.com/en-us/office/open-xml/presentation/working-with-presentations)、[页面版式](https://learn.microsoft.com/en-us/office/open-xml/presentation/working-with-slide-layouts)、[图案类型](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.presetpatternvalues?view=openxml-3.0.1) 和 [文字方向](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.textverticalvalues?view=openxml-3.0.1)。旧版数学符号按 [Adobe Symbol 字符映射](https://www.unicode.org/Public/MAPPINGS/VENDORS/ADOBE/symbol.txt) 转为可显示的 Unicode，编辑时仍保留原字符及样式。
