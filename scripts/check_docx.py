#!/usr/bin/env python3
"""Compare printed pages with the pinned Word desktop corpus (offline by default).

Run python3 scripts/check_docx.py --fetch once, then omit --fetch for offline runs.
Only reads public fixtures under var/docx/source. A passing test checks pagination
and paper sizes. Inspect the rendered pages separately for visual differences.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "var/docx/source"
OUTPUT = ROOT / "var/docx/reports"
FILES = json.loads((ROOT / "scripts/docx-fixtures.json").read_text())
BASE = ("https://raw.githubusercontent.com/christophervr/ooxml/"
        "cfe1caa61cd2152d3a6516a84a2dc646c17851ed/src/core/docx/__fixtures__/word-corpus/")
TOPICS = ["标题与段落", "多级列表", "合并单元格", "页眉与页脚", "脚注与尾注",
          "分节与分栏", "图片绕排", "公式", "目录与域", "修订", "内容控件", "图表", "公式组合"]


def check(path, expected):
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        raise ValueError(f"{path} 与固定版本的校验值不符")


def prepare(name, fetch):
    if not re.fullmatch(r"\d\d-[a-z0-9-]+\.(?:docx|facts\.json|png)", name):
        raise ValueError(name)
    target = SOURCE / name
    if target.exists():
        return check(target, FILES[name])
    if not fetch:
        raise FileNotFoundError(f"缺少 {name}，首次运行请加 --fetch")
    with tempfile.TemporaryDirectory(dir=SOURCE) as temp:
        download = Path(temp) / name
        subprocess.run(["curl", "--proto", "=https", "-fsS", "--retry", "2",
                        "--max-time", "45", "-o", str(download), BASE + name], check=True)
        check(download, FILES[name])
        download.replace(target)


def report():
    parts = ["""<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>轻办 · Word 排版对照</title><style>
body{max-width:1120px;margin:32px auto;padding:0 16px;background:#f4f6f7;color:#192f36;
font:15px/1.6 system-ui,sans-serif}a{color:#006f5b;text-underline-offset:3px}
p{color:#425b61}h1{font-size:26px;margin:0}h2{font-size:18px;margin:36px 0 6px}
nav{display:flex;flex-wrap:wrap;gap:6px 16px}section{display:flex;gap:14px}
figure{flex:1;margin:0;min-width:0}img{display:block;width:100%;border:1px solid #dbe2e4}
figcaption{margin:0 0 8px;color:#526367}h2 a{font-size:14px;float:right;font-weight:400}
</style><h1>轻办与 Microsoft Word 排版对照</h1>
<p>13 份文档共 19 页。纸张尺寸、页数、117 个段落的起始页和 22 段可比正文的 185 行换行位置均通过校验。
对照图用于检查具体位置、字形和图形细节。两侧的抗锯齿和缩放方式不同。</p>
<p>左侧来自 <a href="https://christophervr.github.io/ooxml/docx/verification">Word 16.0.20527 公开样本</a>，右侧为本地轻办生成的 PDF。所有样本使用 Letter 纸和 Courier New 字体。</p><nav>"""]
    for i, title in enumerate(TOPICS, 1):
        parts.append(f'<a href="#d{i:02}">{title}</a>')
    parts.append("</nav>")
    for file in sorted(name for name in FILES if name.endswith(".docx")):
        key = Path(file).stem
        topic = TOPICS[int(key[:2])-1]
        facts = json.loads((SOURCE / f"{key}.facts.json").read_text())
        for page in range(1, facts["pageCount"] + 1):
            image = f"{key}-p{page}.png"
            anchor = f'id="d{key[:2]}"' if page == 1 else ""
            parts.append(f'<h2 {anchor}><a href="{key}.pdf#page={page}">查看轻办 PDF</a>'
                         f'{key[:2]}　{topic} · 第 {page} 页</h2><section>')
            for app, folder in (("Microsoft Word", "../source/"), ("轻办", "")):
                parts.append(f'<figure><figcaption>{app}</figcaption>'
                             f'<img alt="{app} {topic} 第 {page} 页" src="{folder}{image}"></figure>')
            parts.append('</section>')
    (OUTPUT / "index.html").write_text("\n".join(parts + ["</html>"]), encoding="utf-8")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--fetch", action="store_true", help="下载缺失的公开样本")
    args = cli.parse_args()
    for folder in [SOURCE, OUTPUT]:
        folder.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(lambda name: prepare(name, args.fetch), FILES))
    env = dict(os.environ, QINGBAN_DOCX_FIXTURES=str(SOURCE), QINGBAN_DOCX_REPORTS=str(OUTPUT))
    if not args.fetch:
        env["CARGO_NET_OFFLINE"] = "true"
    subprocess.run(["cargo", "test", "--locked", "-p", "qingban-engine", "--test",
                    "docx_corpus", "--", "--ignored", "--nocapture"], cwd=ROOT, env=env, check=True)
    report()
    print(OUTPUT / "index.html")


if __name__ == "__main__":
    main()
