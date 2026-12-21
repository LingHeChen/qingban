"""Compare the two PDF renderers at a common resolution, without editing inputs.

A tile score exposes missing backgrounds, wrong colors and lost pictures.
It is not a percentage, a text recognizer or a test of the live animation.
"""
from pathlib import Path
import re
import statistics
import subprocess

WIDTH, HEIGHT, TILE = 240, 144, 12
HEADER = re.compile(rb"P6\s+(\d+)\s+(\d+)\s+255\s")


def raster(path):
    raw = subprocess.check_output(
        ["pdftoppm", "-scale-to-x", str(WIDTH), "-scale-to-y", str(HEIGHT), path],
        timeout=120)
    pos = 0
    while pos < len(raw):
        header = HEADER.match(raw, pos)
        if not header or tuple(map(int, header.groups())) != (WIDTH, HEIGHT):
            raise ValueError(f"PDF 栅格尺寸或格式异常 {path.name}")
        pos = header.end()
        end = pos + WIDTH * HEIGHT * 3
        if end > len(raw):
            raise ValueError(f"PDF 栅格不完整 {path.name}")
        yield raw[pos:end]
        pos = end


def tiles(image):
    # Sum each channel in each square. Divide just once, after differencing.
    stride = WIDTH * 3
    for y in range(0, HEIGHT, TILE):
        for x in range(0, stride, TILE * 3):
            start = y * stride + x
            for c in range(3):
                yield sum(sum(image[i+c:i+TILE*3:3])
                          for i in range(start, start + stride * TILE, stride))


def compare(db, exported, reference):
    results = []
    for name, deck in db.items():
        pages = deck.get("pages")
        if not pages:
            continue
        pdf = Path(name).with_suffix(".pdf")
        actual = list(raster(exported / pdf))
        expected = iter(raster(reference / pdf))
        if len(actual) != len(pages):
            raise ValueError(f"轻办 PDF 页数错误 {name}")
        for page, (info, image) in enumerate(zip(pages, actual), 1):
            if info["hidden"]:
                continue  # LibreOffice's ordinary PDF export omits hidden slides.
            other = next(expected, None)
            if other is None:
                raise ValueError(f"对照页缺失 {name} 第 {page} 页")
            score = sum(abs(a-b) for a, b in zip(tiles(image), tiles(other))) / len(image)
            results.append(dict(file=name, page=page, cell_mae=round(score, 6)))
        if next(expected, None) is not None:
            raise ValueError(f"对照页过多 {name}")
    results.sort(key=lambda d: -d["cell_mae"])
    scores = [p["cell_mae"] for p in results]
    summary = dict(visible_pages=len(results), raster=[WIDTH, HEIGHT], tile=TILE,
                   mean_cell_mae=round(statistics.mean(scores), 6),
                   median_cell_mae=round(statistics.median(scores), 6),
                   max_cell_mae=max(scores))
    return dict(summary=summary, pages=results)


def check_artwork(result):
    # The source uses sparse dots and hatch lines. LibreOffice uses diagonal
    # lines for both. Watch for the old solid black foreground regression.
    hatch = [p["cell_mae"] for p in result["pages"] if p["file"] == "dw-ch4.pptx"]
    if len(hatch) != 4 or max(hatch) > 26:
        raise ValueError(f"中文组合图案渲染异常 {hatch}")
    # Broad thresholds tolerate font substitution. Keep structural and
    # searchable-text assertions separate in check_pptx.py.
    for key, pages in (("poi-themes", (8, 9)), ("GeomLec1", (2, 3)),
                       ("poi-keyframes", (15, 26))):
        for page in pages:
            row = next(p for p in result["pages"] if key in p["file"] and p["page"] == page)
            if row["cell_mae"] > 18:
                raise ValueError(f"检查母版背景、蒙版或静态预览 {row}")
