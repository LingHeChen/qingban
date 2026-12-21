#!/usr/bin/env python3
"""Make synthetic workbooks for desktop QA and verify files saved in the app."""
from argparse import ArgumentParser
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
from xml.sax.saxutils import escape
from check_exports import ASSETS, ROOT, document, rows, text
import csv

DATA = [
    ["订单号", "城市", "商品信息", "备注", "单价", "合计"],
    ["001", "上海", '0001，"茶，春"', "保留", 100, 200],
    ["001", "上海", "0002,杯", "重复 A", 200, 400],
    ["001", "苏州", "0003、纸", "不同城市", 40, 80],
    ["002", "杭州", "0004，壶", "首条", 80, 160],
    ["002", "杭州", "0005,笔", "重复 B", 60, 120],
    ["", "", "0006,=2+2", "空编号", 10, 20],
]
FIELDS = [
    ["0001", "茶，春"], ["0002", "杯"], ["0003", "纸"],
    ["0004", "壶"], ["0005", "笔"], ["0006", "=2+2"]
]


def generate(folder):
    folder.mkdir(parents=True, exist_ok=True)
    csv_file, excel_file = (folder / ("数据整理样例." + ext) for ext in ("csv", "xlsx"))
    if csv_file.exists() or excel_file.exists():
        raise FileExistsError("样例文件已存在")
    with csv_file.open("x", newline="", encoding="utf-8-sig") as f:
        csv.writer(f).writerows(DATA)
    pieces = []
    for row, cells in enumerate(DATA, 1):
        pieces.append(f'<row r="{row}">')
        for col, val in zip("ABCDEF", cells):
            attr = f'r="{col}{row}"'
            if isinstance(val, str):
                pieces.append(f'<c {attr} t="inlineStr"><is><t>{escape(val)}</t></is></c>')
            else:
                expr = f"<f>E{row}*2</f>" if col == "F" else ""
                pieces.append(f'<c {attr}>{expr}<v>{val}</v></c>')
        pieces.append('</row>')
    total = sum(r[5] for r in DATA[1:])
    pieces.append(f'<row r="8"><c r="F8"><f>SUM(F2:F7)</f><v>{total}</v></c></row>')
    with ZipFile(ASSETS / "blank.xlsx") as src, ZipFile(excel_file, "x", ZIP_DEFLATED) as out:
        for name in src.namelist():
            raw = src.read(name)
            if name == "xl/worksheets/sheet1.xml":
                raw = raw.replace(b"A1:A1", b"A1:F8").replace(b"</sheetData>", "".join(pieces).encode() + b"</sheetData>")
            out.writestr(name, raw)
    print(excel_file, csv_file, sep="\n")


def check(folder):
    # Split C into G:H and deduplicate using A+B, keeping the first row.
    root = document(folder / "分列去重回归.xlsx", "xl/worksheets/sheet1.xml")
    cells = {c.get("r"): c for c in root.findall(".//{*}c")}
    assert set(cells) == {c + "1" for c in "ABCDEF"} | {f"{c}{n}" for c in "ABCDEFGH" for n in range(2, 6)} | {"F6"}
    assert [text(cells[c + "1"]) for c in "ABCDEF"] == DATA[0]
    for n, original in enumerate([1, 3, 4, 6], 2):
        row = DATA[original]
        assert [text(cells[f"{c}{n}"]) for c in "ABCDE"] == list(map(str, row[:5]))
        assert [text(cells[f"{c}{n}"]) for c in "GH"] == FIELDS[original - 1]
        assert all(cells[f"{c}{n}"].find("{*}f") is None for c in "GH")
        formula = cells[f"F{n}"]
        assert formula.findtext("{*}f") == f"E{n}*2"
        assert int(formula.findtext("{*}v")) == row[5]
    assert cells["F6"].findtext("{*}f") == "SUM(F2:F5)"
    assert cells["F6"].findtext("{*}v") == "460"
    print("XLSX · 复合列去重、引号分列、前导零、文本公式、合计公式及结果缓存")
    # Keep the last row per order in CSV. Empty IDs are preserved.
    path = folder / "末条去重回归.csv"
    assert path.read_bytes().startswith(b"\xef\xbb\xbf")
    assert rows(path) == [list(map(str, DATA[i])) for i in [0, 3, 5, 6]]
    print("CSV · 保留末条、空编号、字段内逗号、编码和完整行")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("请勿关闭 Python 断言")
    parser = ArgumentParser()
    parser.add_argument("--generate", action="store_true")
    parser.add_argument("folder", nargs="?", type=Path, default=ROOT / "var" / "native-qa")
    args = parser.parse_args()
    (generate if args.generate else check)(args.folder)
