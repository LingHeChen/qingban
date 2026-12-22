# 兼容模式测试样例

所有样例仅含合成数据，测试在本地直接读取二进制文件。

- example.doc 和 example.xls 来自轻办自带的同名 DOCX、XLSX 示例，用 LibreOffice 导出为 Office 97–2003 格式。表格含两张工作表及 25 个公式。
- mixed.doc 的原稿由 python-docx 生成，包含中英文、格式混排、行内图片和两行两列的表格。
- mixed.ppt 的原稿由 python-pptx 生成，两页分别有独立演讲备注，首页含一张自行绘制的 PNG。它与 mixed.doc 一样，使用 LibreOffice 导出二进制测试文件。
- mixed.xls 使用 xlwt 生成，包含冻结窗格、合并区域、日期、跨表公式和需要跨记录读取的长文本。

为缩小文件并清除生成环境信息，仅将正文、工作簿、演示、图片和必要索引流复制到新的复合文件中。运行测试不依赖上述生成工具。
