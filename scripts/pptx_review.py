#!/usr/bin/env python3
"""Make an offline visual review from the outputs of check_pptx.py --libreoffice."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import subprocess
import tempfile

from check_pptx import EMPTY, FILES, OUTPUT, require
from pptx_visual import compare

# Page numbers are physical positions in the input decks, including hidden pages.
FEATURES = [
    ("poi-themes", 9, "母版渐变与标题", "看深色背景的渐变方向、标题的颜色与全大写样式。标题文字来自版式和本页的共同设置。"),
    ("dw-ch4", 4, "组合图里的中文坐标轴", "检查纵轴“含糖率”、横轴“密度”和分区细线。源文件同时用了斜线和稀疏点阵，LibreOffice 把点阵也画成了斜线。"),
    ("leadershipsummit", 12, "多套母版与长标题", "这份文稿共用了 9 套母版。看标题第二行与正文的距离。右下角页码紧邻引文，保留源文件的位置。"),
    ("HowWeRefactor", 9, "引文、署名和页脚", "两位作者的署名应落在各自的灰色框内，下面两条参考文献都应可见。实际放映中参考文献在单击后才出现。"),
    ("GeomLec1", 3, "斜切页脚与渐变", "核对斜切的页脚、内容区的色彩与插图边缘。不同字体的笔画和换行仍可能有差别。"),
    ("poi-keyframes", 15, "演示稿中的旧式控件", "这里只展示原稿自带的静态预览。应用不会运行嵌入代码或激活旧式控件。"),
    ("poi-themes", 3, "版式的径向渐变", "检查浅色中心、边缘暗部和标题对比度。这个渐变来自页面使用的版式。"),
    ("GeomLec1", 7, "公式里的推出符号", "注意第二段的 x=y ⇒ x+z=y+z。旧版 Symbol 字形已映射到 Unicode，当前版本的 PDF 可提取这个符号。"),
    ("GeomLec1", 8, "项目符号与两端对齐", "看项目符号、首行和续行的缩进。演示文字使用本机的替代字体，行长会与参考应用略有不同。"),
    ("dw-ai-video", 7, "中文课件的文字层", "逐页核对了这份课件 14 页的 869 个汉字。这里对比原稿，修改标题、讲者备注和动画的验证另用副本完成。"),
]

def load(name):
    return json.loads((OUTPUT / f"{name}.json").read_bytes())


def render(task):
    source, prefix, labels, destination = task
    with tempfile.TemporaryDirectory(dir=destination) as folder:
        subprocess.run(["pdftoppm", "-scale-to", "1200", "-png", source, Path(folder, "page")],
                       check=True, timeout=180)
        images = sorted(Path(folder).glob("page-*.png"), key=lambda p: int(p.stem.split("-")[1]))
        require(len(images) == len(labels), f"{source.name} 渲染张数有误")
        for path, label in zip(images, labels):
            if label is not None:
                path.replace(destination / f"{prefix}{label}.png")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, action="append", default=[],
                        help="同一批原稿的早期 PDF 目录，可重复传入。缺少基线时只对照当前版和 LibreOffice。")
    options = parser.parse_args()
    db = load("probe")
    require(set(db) == set(FILES), "请先运行当前版本的 check_pptx.py --libreoffice")
    usable = {n: d for n, d in sorted(db.items()) if n != EMPTY}
    result = load("summary")
    visual = load("visual")
    require(visual["summary"] == result["libreoffice"]["visual"], "请先完成本次验证")
    scores = {(x["file"], x["page"]): x["cell_mae"] for x in visual["pages"]}
    before = {}
    for folder in options.before:
        require(folder.is_dir(), f"没有基线目录 {folder}")
        group = {n: d for n, d in usable.items() if (folder / Path(n).with_suffix(".pdf")).is_file()}
        if not group:
            continue
        for entry in compare(group, folder, OUTPUT / "reference")["pages"]:
            before[entry["file"], entry["page"]] = (folder, entry["cell_mae"])
    target = OUTPUT / "review"
    images = target / "images"
    images.mkdir(parents=True, exist_ok=True)
    entries, tasks = [], []
    for name, deck in usable.items():
        full, visible = [], []
        pdf = Path(name).with_suffix(".pdf")
        for page, info in enumerate(deck["pages"], 1):
            if info["hidden"]:
                full.append(None)
                continue
            label = len(entries) + 1
            full.append(label)
            visible.append(label)
            base, old = before.get((name, page), (None, None))
            entries.append(dict(id=label, file=name, page=page, count=len(deck["pages"]),
                                before=old, score=scores[name, page], effect=info["transition"],
                                steps=max(0, len(info["clicks"]) - 1)))
        if visible:
            tasks.extend([(OUTPUT / "pdf" / pdf, "q", full, images),
                          (OUTPUT / "reference" / pdf, "r", visible, images)])
            if base:
                tasks.append((base / pdf, "b", full, images))
    require(len(entries) == len(scores), "可见页和对照数据不一致")
    for order, (key, page, title, note) in enumerate(FEATURES):
        row, = [d for d in entries if key in d["file"] and d["page"] == page]
        row.update(order=order, title=title, note=note)
    with ThreadPoolExecutor(max_workers=3) as pool:
        list(pool.map(render, tasks))
    template = Path(__file__).with_suffix(".html").read_text()
    payload = json.dumps(dict(entries=entries, report=result), ensure_ascii=False).replace("<", "\\u003c")
    (target / "index.html").write_text(template.replace("/*REPORT_DATA*/null", payload))
    print(f"已输出 {len(entries)} 页，含 {len(before)} 份页面基线。{target / 'index.html'}")


if __name__ == "__main__":
    main()
