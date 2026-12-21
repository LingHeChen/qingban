#!/usr/bin/env python3
"""Check the files actually saved in the manual desktop run described in docs/验证.md."""
from argparse import ArgumentParser
import csv
from pathlib import Path
import runpy
import subprocess
import unicodedata
from xml.etree import ElementTree as ET
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "engine" / "assets"


def document(path, part):
    with ZipFile(path) as arc:
        assert arc.testzip() is None, f"{path.name} 压缩包损坏"
        assert len(arc.namelist()) == len(set(arc.namelist()))
        return ET.fromstring(arc.read(part))


def text(doc):
    return "".join(doc.itertext())


def rows(path):
    with path.open(encoding="utf-8-sig", newline="") as f:
        return list(csv.reader(f))


def run(*args):
    return subprocess.check_output(args, text=True, encoding="utf-8", timeout=30)


def make_orders(path):
    if path.exists():
        raise FileExistsError(f"测试文件已存在 {path}")
    data = runpy.run_path(str(ROOT / "scripts" / "bench_analysis.py"))
    path.parent.mkdir(parents=True, exist_ok=True)
    groups = {case: {} for case in data["CASES"]}
    data["write_xlsx"](path, data["rows"](50000, groups), 50000, False)
    print(path)


def check_orders(path, final_status):
    # Recompute each expected cell, independent of the application and the generator.
    with ZipFile(path) as arc:
        assert arc.testzip() is None
        with arc.open("xl/worksheets/sheet1.xml") as sheet:
            count = 0
            for _, row in ET.iterparse(sheet, events=("end",)):
                if not row.tag.endswith("}row"):
                    continue
                count += 1
                assert int(row.get("r")) == count
                cells = row.findall("{*}c")
                assert [c.get("r") for c in cells] == [f"{c}{count}" for c in "ABCDE"]
                if count == 1:
                    expected = ["order_id", "store_id", "status", "amount_cents", "day"]
                else:
                    i = count - 2
                    status = "ok" if i % 5 == 0 else "pending"
                    if count == 50001:
                        status = final_status
                    expected = [str(i + 1), str(i * 8831 % 19997), status,
                                str((i * 127 + 3) % 90997), str(i % 31 + 1)]
                assert [text(c) for c in cells] == expected, f"订单第 {count} 行不符"
                row.clear()
            assert count == 50001
    print(f"XLSX · 5 万条订单逐格复算，仅 C50001 改为{final_status}")


def check(folder):
    orig = document(ASSETS / "example.docx", "word/document.xml")
    edited = document(folder / "山野手记-中文替换回归.docx", "word/document.xml")
    assert "山野手记" in text(edited) == text(orig).replace("山野来信", "山野手记")
    assert len(edited.findall(".//{*}tbl")) == len(orig.findall(".//{*}tbl")) == 1
    assert text(document(folder / "取消关闭回归.docx", "word/document.xml")) == "初稿已继续输入"
    assert text(document(folder / "文档拼音替换.docx", "word/document.xml")) == "前你好后"
    print("DOCX · 中文替换、拼音预编辑后上屏、表格保留、取消关闭后继续输入")

    grid = document(folder / "九格复制回归.xlsx", "xl/worksheets/sheet1.xml")
    cells = {c.get("r"): text(c) for c in grid.findall(".//{*}c")}
    expected = [["单价（元）", "数量", "预算（元）"], ["45", "24", "1080"], ["32", "24", "768"]]
    assert [[cells[f"{col}{r}"] for col in "ABC"] for r in range(6, 9)] == expected
    for row, total in [(2, "1080"), (3, "768")]:
        cell = grid.find(f".//{{*}}c[@r='D{row}']")
        assert cell.findtext("{*}f") == f"B{row}*C{row}" and cell.findtext("{*}v") == total
    print("XLSX · 3 × 3 剪贴板矩形、源公式及缓存")
    check_orders(folder / "拼音上屏回归.xlsx", "你好")
    check_orders(folder / "五万订单回归.xlsx", "已核对")

    slide = "ppt/slides/slide2.xml"
    old = text(document(ASSETS / "example.pptx", slide))
    new = text(document(folder / "演示回归.pptx", slide))
    assert "从溪谷向山顶出发" in new == old.replace("从溪谷走向山脊", "从溪谷向山顶出发")
    with ZipFile(folder / "插图回归.pptx") as arc:
        assert arc.testzip() is None
        image = (ASSETS / "windows" / "Qingban.png").read_bytes()
        assert any(arc.read(p) == image for p in arc.namelist() if p.startswith("ppt/media/"))
        assert any(b"/image" in arc.read(p) for p in arc.namelist()
                   if p.startswith("ppt/slides/_rels/") and p.endswith(".rels"))
    print("PPTX · 第二页文字与插图字节、页面关联")

    md = (ASSETS / "example.md").read_bytes()
    assert (folder / "标记回归.md").read_bytes() == md.replace(
        "行前笔记".encode(), "行前笔记 · 春日修订".encode(), 1)
    expected = rows(ASSETS / "example.csv")
    expected[1][2] = "山野手记,春日团"
    assert rows(folder / "核对回归.csv") == expected and expected[1][0] == "000001"
    print("Markdown / CSV · 未编辑字节、带逗号字段、前导零与其他行")

    printed = run("pdftotext", folder / "轻办打印回归.pdf", "-")
    printed = unicodedata.normalize("NFKC", printed)
    assert "山野手记" in printed and "山野来信" not in printed
    merged = folder / "图片合并回归.pdf"
    info = run("pdfinfo", merged).splitlines()
    assert any(line.startswith("Pages:") and line.split()[-1] == "1" for line in info)
    assert any(line.startswith("Page size:") and "A4" in line for line in info)
    assert any(line.split()[2:5] == ["image", "128", "128"]
               for line in run("pdfimages", "-list", merged).splitlines())
    print("PDF · 未保存修改的打印导出与单页 A4 图片")

    for name, rotations in [("旋转第二页.pdf", [0, 90, 0]), ("撤销旋转.pdf", [0, 0, 0])]:
        info = run("pdfinfo", "-f", "1", "-l", "3", folder / name).splitlines()
        assert any(line.startswith("Pages:") and line.split()[-1] == "3" for line in info)
        assert [int(line.split()[-1]) for line in info if " rot:" in line] == rotations
    print("PDF · 仅第二页旋转、另存、撤销后逐页核对")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("请勿关闭 Python 断言")
    parser = ArgumentParser()
    parser.add_argument("--generate-orders", type=Path, help="生成用于桌面回归的五万行工作簿")
    parser.add_argument("folder", nargs="?", type=Path, default=ROOT / "var" / "native-qa")
    args = parser.parse_args()
    if args.generate_orders:
        make_orders(args.generate_orders)
    else:
        check(args.folder)
