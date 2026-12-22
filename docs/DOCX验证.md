# 轻办与 Microsoft Word 排版验证

## 复现

在项目根目录运行。常规测试使用合成的表单，含中文与西文混排、纵横合并、分页、重复表头、插图、脚注和可编辑的空单元格。测试不读取下载目录或最近打开的文档。

```sh
cargo test --locked -p qingban-engine --features analysis,mcp --test compat word_
cargo test --locked --features dev-ui --bin qingban-gpui word_
```

桌面 Word 对照测试需要系统可用的 Courier New、Python 3、Rust、对应平台的 PDF 阅读后端。仅首次下载公开样本需要 curl 和网络。

```sh
python3 scripts/check_docx.py --fetch
python3 scripts/check_docx.py
```

样本来自 [ChristopherVR/ooxml 固定版本](https://github.com/christophervr/ooxml/tree/cfe1caa61cd2152d3a6516a84a2dc646c17851ed/src/core/docx/__fixtures__/word-corpus/)。[采集说明](https://christophervr.github.io/ooxml/docx/verification)记录了通过 Windows 桌面 Word 16.0.20527 生成 DOCX、提取段落偏移和导出页面参考图的方法。共 13 份 DOCX、13 份布局记录和 19 张参考图。脚本将文件保存在 `var/docx/source`，按 `scripts/docx-fixtures.json` 校验 SHA-256。校验出错时不会覆盖已有文件。离线复测需要已经缓存对应的 Cargo 依赖。

打开 `var/docx/reports/index.html`。左侧为 Word 参考图，右侧为轻办打印引擎输出的 PDF 栅格图。页面右上方可打开原尺寸 PDF。应用包不包括样本、参考图或对照报告。

## 对照范围

| 项目 | 判定方法 |
| --- | --- |
| 页数与纸张 | 校验 13 份布局方案和它们实际生成的 PDF，共 19 页。每边尺寸误差小于 0.6 磅，包括横竖版切换。 |
| 段落起始页 | 对比 117 个段落。双方均排除表格内空记录，避免 Word 的单元格和行结束标记被当作正文。 |
| 自动换行 | 逐行核对 22 段共 185 行正文。根据 Word 记录的字符偏移切分原文，与实际 PDF 中按顺序提取的各行比较。去掉行首尾空白，允许列表首行带编号。 |
| 无编辑保存 | 生成预览后重新取得 DOCX 字节，与读取前逐字节比较。 |
| 人工检查 | 对比标题、制表位和页码，检查表格边界、图片绕排、公式、图表、页眉和脚注位置。 |

换行测试限于同页多行 ASCII 正文，要求 Word 记录长度与可见文本加段落标记相同。表格单元格、脚注标记、公式、图表、修订中被删除的文字等需要分别核对。公开样本主要使用 Letter 纸和 Courier New，参考图约为 50 DPI。抗锯齿、字体替换和图形细节都可能产生差异。

## 中文表单检查

- 用原件的副本打开 DOC 和 DOCX。对照 Word 在相同纸张与字体环境下生成的 PDF，记录应用版本、页数、页眉图片和表格首末边框坐标。
- 在不同缩放比例下查看空白填报区。多段文字共用一条单元格外框。日期区间不应因列宽丢失而换行，合并行的占位段落不应获取键盘焦点。
- 在空白栏和合并单元格输入中文，撤销后再次填写，另存并重开。核对字体、行距、图片、页码和分页。确认旧格式原件未变化。
- 缺少 Word 时可用同字体的 LibreOffice 输出辅助定位，但应在记录中标明参考软件。不要将个人原件或含个人内容的预览加入样本库。

## 实现依据和边界

- [Microsoft 对字体槽的说明](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.runfonts?view=openxml-3.0.1)说明同一文字片段可以按字符使用不同字体。轻办解析常见主题字体和样式继承。实际字形取决于系统可用字体。Windows 导出仅对支持嵌入和子集化的字体嵌入所需字形。
- 旧 DOC 的表格和页眉解析分别参考 [MS-DOC 表格定义](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/de06ec41-a0ac-4046-9096-cdfaa0091ad9)与 [Plcfhdd](https://learn.microsoft.com/en-sg/openspecs/office_file_formats/ms-doc/8f336b7e-66cb-4346-9fd4-88ede9a4a9db)。
- DOCX 表格参考 [网格跨度](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.gridspan?view=openxml-3.0.1)、[跨页断行](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.cantsplit?view=openxml-3.0.1)及[重复表头](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.tableheader?view=openxml-3.0.1)。高于整页的表格行按可放下的文字行分段。
- 中文正文和单元格分别计算行高。表格内仅在 `adjustLineHeightInTable` 开启时应用分节行网格，同时尊重段落的 `snapToGrid`。空白填报区有多段时，逐段向上取整可能多出一整页。参见 [Microsoft 对表格行高的说明](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.adjustlineheightintable?view=openxml-3.0.1)和 [LibreOffice 对 DOCX 表格内中文网格的修复](https://github.com/LibreOffice/core/commit/47efe906bece13d2c4f0525c7889f19bbfb236c3)。
- 段尾分页和网格设置另参考 [Word 段尾分页标记](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.splitpagebreakandparagraphmark?view=openxml-3.0.1)和 [WPS 文档网格说明](https://www.wps.cn/learning/question/detail/id/3526)。
- 两端对齐时采用[公开样本的实测近似值](https://christophervr.github.io/ooxml/docx/verification)，允许词间空格最多收窄约 14.5%。该值并非所有字体或 Word 版本都适用。
- 部分公式和图表通过只读图形显示。图表仅读取文档内缓存，不打开链接工作簿。轮廓绕排、连续分节、长脚注、复杂域和数学排版仍需单独核对。
