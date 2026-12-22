#!/usr/bin/env python3
"""Local DrawingML corpus. Use --fetch once to download the pinned sources.

Never writes inside a source package. --render also checks PDF output and
recounts frame references in the saved OOXML using a separate XML reader.
"""
import argparse
import concurrent.futures
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from xml.etree import ElementTree as ET
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "var/graphic-qa.noindex"
CASES = json.loads((ROOT / "scripts/drawing-fixtures.json").read_text(encoding="utf-8"))
FORMATS = ("pptx", "docx", "xlsx", "ppt", "xls")
PART = re.compile(r"(ppt/slides/slide\d+|word/document|xl/drawings/drawing\d+)\.xml")
RAW = re.compile(r"https://raw\.githubusercontent\.com/(LibreOffice/core|apache/poi|scanny/python-pptx)/[a-f0-9]{40}/")
TAGS = {"tbl": 0, "chart": 1, "relIds": 2}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def fixture(name, fetch):
    spec = CASES[name]
    path = WORK / "real" / name
    require(path.name == name and path.suffix[1:] in FORMATS and RAW.match(spec["url"]), name)
    if fetch and not path.exists():
        with tempfile.TemporaryDirectory(dir=WORK) as tmp:
            saved = Path(tmp, "source")
            subprocess.run(["curl", "--proto", "=https", "-fsS", "--retry", "2",
                            "--connect-timeout", "8", "--max-time", "60",
                            "--max-filesize", "33554432", "-o", str(saved), spec["url"]],
                           check=True, timeout=190)
            data = saved.read_bytes()
            require(hashlib.sha256(data).hexdigest() == spec["sha256"], "下载内容校验失败")
            with path.open("xb") as dest:
                dest.write(data)
    require(path.is_file(), "缺少样本，首次运行请加 --fetch")
    require(hashlib.sha256(path.read_bytes()).hexdigest() == spec["sha256"], "源文件校验失败")
    return path


def objects(path):
    """Count native graphic frames. Handle deep tables and AlternateContent
    iteratively. In Word, a VML fallback can repeat the very same graph.
    """
    totals = [0, 0, 0]
    with ZipFile(path) as package:
        for part in package.namelist():
            if not PART.fullmatch(part):
                continue
            stack = [("root", totals)]
            source = io.BytesIO(package.read(part))
            for event, element in ET.iterparse(source, events=("start", "end")):
                tag = element.tag.rsplit("}", 1)[-1]
                if event == "start":
                    stack.append((tag, [0, 0, 0]))
                    continue
                _, counts = stack.pop()
                if tag in TAGS and (tag != "tbl" or part.startswith("ppt/")):
                    counts[TAGS[tag]] += 1
                parent, result = stack[-1]
                if parent != "AlternateContent" or not any(result):
                    for i, value in enumerate(counts):
                        result[i] += value
                element.clear()
    return totals


def check(name, exe, args):
    try:
        path = fixture(name, args.fetch)
        legacy = path.suffix in (".ppt", ".xls")
        expected = CASES[name]["expected"] if legacy else objects(path)
        env = os.environ.copy()
        env.pop("QINGBAN_DRAWING_REPORTS", None)
        env.pop("QINGBAN_STRUCTURAL_EDITS", None)
        if args.structural:
            env["QINGBAN_STRUCTURAL_EDITS"] = "1"
        reports = WORK / "reports"
        if args.render and any(expected):
            env["QINGBAN_DRAWING_REPORTS"] = str(reports)
        proc = subprocess.run([exe, path], env=env, timeout=45, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        require(proc.returncode == 0, proc.stderr[-450:] or f"exit {proc.returncode}")
        values = json.loads(proc.stdout)
        require(values["counts"] == expected, f"XML {expected}，读取 {values['counts']}")
        require(values["converted"] == legacy, "兼容转换路径错误")
        if legacy:
            if path.suffix == ".ppt":
                require(values["cells"] == CASES[name]["cells"], "表格行列数错误")
            else:
                require(values["values"] == CASES[name]["values"], "图表数值个数不一致")
                require(values["empty"] == 0, "图表没有可用数据")
        require(values["unchanged"] and values["stable"], "原稿或重开检查失败")
        require(values["edits"] == values["verified"] == sum(expected), "编辑或重开校验失败")
        if args.structural:
            require(values["restructured"] == sum(expected), "结构改写未完成")
        if args.render and any(expected):
            require(values["pdf"], "导出 PDF 失败")
            saved = reports / "edited" / (name + path.suffix + "x" if legacy else name)
            require(objects(saved) == expected, "保存后原生图形数量变化")
        return dict(file=name, **values)
    except Exception as error:
        return {"file": name, "error": str(error)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetch", action="store_true", help="下载缺失的公开样本并核对 SHA-256")
    parser.add_argument("--render", action="store_true", help="导出 PDF 并检查改写后的文件")
    parser.add_argument("--structural", action="store_true", help="第二轮改写行列、图表数值和 SmartArt 节点后逐项核对")
    parser.add_argument("--jobs", type=int, default=3, choices=range(1, 9))
    parser.add_argument("--filter", default="", help="仅检查文件名包含该字符串的样本")
    args = parser.parse_args()
    names = sorted(n for n in CASES if args.filter.lower() in n.lower())
    if not names:
        parser.error("没有匹配的样本")
    (WORK / "real").mkdir(exist_ok=True, parents=True)
    cmd = ["cargo", "build", "--locked", "-p", "qingban-engine", "--example", "drawing_probe"]
    if not args.fetch:
        cmd.append("--offline")
    subprocess.run(cmd, cwd=ROOT, check=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    exe = ROOT / target / "debug/examples" / ("drawing_probe.exe" if os.name == "nt" else "drawing_probe")
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda name: check(name, exe, args), names))
    failed = [row for row in results if "error" in row]
    for row in failed:
        print(row["file"], row["error"], file=sys.stderr)
    for ext in FORMATS:
        rows = [row for row in results if row["file"].endswith("." + ext) and "error" not in row]
        if rows:
            t, c, d = (sum(row["counts"][i] for row in rows) for i in range(3))
            print(f"{ext.upper():4}  {len(rows):3} 份   表格 {t:3}   图表 {c:3}   SmartArt {d:3}"
                  f"   重开验证 {sum(row['verified'] for row in rows):3}"
                  f"   PDF {sum(row['pdf'] for row in rows):3}")
    out = WORK / ("selected.json" if args.filter else "drawing-results.json")
    out.write_text(json.dumps(results, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"{len(results)-len(failed)} / {len(results)} 通过，报告 {out.relative_to(ROOT)}")
    return int(bool(failed))


if __name__ == "__main__":
    sys.exit(main())
