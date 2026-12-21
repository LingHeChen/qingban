#!/usr/bin/env python3
"""Optional PPTX compatibility corpus. The default command is offline.

Only --fetch downloads missing public test files. Originals are verified by
SHA-256 and never used as save destinations. The report contains no notes.
"""
import argparse
import collections
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import posixpath
import re
import shutil
import subprocess
import tempfile
import unicodedata
import xml.etree.ElementTree as ET
from zipfile import ZipFile
from pptx_visual import compare, check_artwork

ROOT = Path(__file__).resolve().parents[1]
WORK = ROOT / "var/pptx"
FILES = json.loads((ROOT / "scripts/pptx-fixtures.json").read_text())
SOURCES = WORK / "real"
OUTPUT = WORK / "reports"
SLIDES = "ppt/presentation.xml"
EMPTY = "py-prs-slide-masters.pptx"


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def fixture(name, fetch):
    item = FILES[name]
    path = SOURCES / name
    require(Path(name).name == name and path.suffix == ".pptx", name)
    if not path.exists() and fetch:
        require(re.match(r"https://raw\.githubusercontent\.com/(LibreOffice/core|apache/poi|scanny/python-pptx|datawhalechina/(?:llm-universe|pumpkin-book))/[a-f0-9]{40}/", item["url"]), name)
        with tempfile.NamedTemporaryFile(dir=SOURCES) as download:
            subprocess.run(["curl", "--proto", "=https", "-fsS", "--retry", "2",
                            "--max-time", "90", "--max-filesize", "33554432",
                            "-o", download.name, item["url"]], check=True)
            data = Path(download.name).read_bytes()
            require(hashlib.sha256(data).hexdigest() == item["sha256"], f"下载校验失败 {name}")
            with path.open("xb") as f:
                f.write(data)
    require(path.is_file(), f"缺少 {name}，首次请加 --fetch")
    require(hashlib.sha256(path.read_bytes()).hexdigest() == item["sha256"], f"源文件校验失败 {name}")
    return path


def relationships(z, part):
    folder, file = posixpath.split(part)
    rel = f"{folder}/_rels/{file}.rels"
    if rel not in z.namelist():
        return {}
    return {
        n.get("Id"): (n.get("Type").rsplit("/", 1)[-1],
                      posixpath.normpath(posixpath.join(folder, n.get("Target"))).lstrip("/"))
        for n in ET.fromstring(z.read(rel))
        if n.get("TargetMode") != "External"
    }


def linked(z, part, role):
    if not part:
        return None
    return next((path for kind, path in relationships(z, part).values() if kind == role), None)


def slides(z):
    refs = relationships(z, SLIDES)
    result = []
    for sn in ET.fromstring(z.read(SLIDES)).findall("./{*}sldIdLst/{*}sldId"):
        rid = next(v for k, v in sn.attrib.items() if k.endswith("}id"))
        result.append(refs[rid][1])
    return result


def pages_in_pdf(path):
    with path.open("rb") as f:
        require(f.read(5) == b"%PDF-", f"缺少 PDF 文件头 {path}")
    data = subprocess.check_output(["pdfinfo", path], text=True,
                                   env={**os.environ, "LC_ALL": "C"})
    return int(re.search(r"^Pages:\s+(\d+)", data, re.M)[1])


def check_page(z, saved, part, p, totals, effects, changes, fallbacks):
    info = f"{Path(z.filename).name} {part}"
    layout = linked(z, part, "slideLayout")
    master = linked(z, layout, "slideMaster")
    theme = linked(z, master, "theme")
    require((layout, master, theme) == (p["layout"], p["master"], p["theme"]),
            f"{info} 版式、母版或主题引用错误")
    page = ET.fromstring(z.read(part))
    new_page = ET.fromstring(saved.read(part))
    hidden = page.get("show", "1").lower() in {"0", "off", "false"}
    require(hidden == p["hidden"], f"{info} 隐藏状态不符")
    # Only the drawing tree can change in this test. Include AlternateContent,
    # transitions, visibility, timing/build lists, creation IDs and extension data.
    for tree in (page, new_page):
        content = tree.find("./{*}cSld")
        content.remove(content.find("./{*}spTree"))
    require(ET.tostring(page) == ET.tostring(new_page), f"{info} 画布外出现修改")
    source = ET.fromstring(z.read(part))
    refs = relationships(z, part)
    for nv in source.findall(".//{*}cNvPr"):
        link = nv.find("./{*}hlinkClick")
        if link is None or link.get("action") != "ppaction://hlinksldjump":
            continue
        rid = next(v for k, v in link.attrib.items() if k.endswith("}id"))
        target = refs[rid]
        require(target[0] == "slide" and target[1] in slides(z), f"{info} 原文件跳转目标异常")
        require(any(s["id"] == int(nv.get("id")) and s["jump"] == target[1] for s in p["shapes"]),
                f"{info} 内部幻灯片链接未还原")
        totals["links"] += 1
    ids = {int(x.get("id")) for x in source.findall(".//{*}cNvPr") if x.get("id")}
    supported = {"entr": "Enter", "exit": "Exit", "emph": "Emphasis", "path": "Motion"}
    expected = collections.Counter()
    for t in source.findall(".//{*}cTn"):
        phase = supported.get(t.get("presetClass"))
        if phase:
            sp = t.find(".//{*}spTgt")
            require(sp is not None, f"{info} 预设没有对象")
            expected[(int(sp.get("spid")), phase)] += 1
    resolved = collections.Counter()
    for group in p["clicks"]:
        for e in group:
            require(e["id"] in ids and e["end"] >= e["start"] >= 0,
                    f"{info} 时间或动画对象错误")
            resolved[(e["id"], e["phase"])] += 1
            effects[e["kind"]] += 1
    require(expected == resolved, f"{info} 动画顺序组目标或类别有遗漏 {expected} != {resolved}")
    if p["notes"]:
        require(linked(z, part, "notesSlide") in z.namelist(), f"{info} 备注引用错误")
    totals.update(pages=1, notes=int(p["notes"]), hidden=int(hidden),
                  click_groups=max(0, len(p["clicks"]) - 1),
                  static_control_previews=len(p["posters"]),
                  underlay_objects=len(p["underlay"]), effects=sum(resolved.values()))
    changes[p["transition"]] += 1
    if p["fallback"]:
        fallbacks[p["fallback"]] += 1


def cases(db):
    def pages(fragment):
        found = [s["pages"] for name, s in db.items() if fragment in name]
        require(len(found) == 1, fragment)
        return found[0]

    require([len(p["underlay"]) for p in pages("master-bg-color")] == [1, 0],
            "关闭母版图形仍有残留")
    require([(s["fill"], s["text_color"]) for s in pages("clrmap-override")[0]["shapes"][:2]]
            == [(0, 0xffffff), (0xffffff, 0)], "版式颜色映射未生效")
    require(all(v > 0 for v in pages("crop-position")[0]["shapes"][0]["crop"]), "图片裁切丢失")
    multi = pages("leadershipsummit")
    for key, n, lower in (("leadershipsummit", 6, 45), ("leadershipsummit", 7, 24),
                          ("leadershipsummit", 11, 100), ("GeomLec1", 9, 8),
                          ("GeomLec1", 10, 26), ("lo-table-list", 1, 4)):
        page = pages(key)[n - 1]
        require(not page["unsupported"] and
                any((s["group"] or 0) >= lower for s in page["shapes"]), f"{key} 第 {n} 页预览丢失")
    require(len({p["master"] for p in multi}) == 9 and
            all(p["transition"] == "Wipe" for p in multi), "多母版或擦除切换损坏")
    require(all(p["transition"] == "Morph" and p["duration"] == 2
                for p in pages("MorphTransition")[1:]), "未选用平滑切换主分支")
    require(pages("MorphTransition")[1]["shapes"][0]["text_color"] == 0xffffff,
            "母版默认文字色覆盖了形状的亮色字体引用")
    require(pages("poi-keyframes")[8]["transition"] == "Newsflash", "旋转切入丢失")
    require([len(p["underlay"]) for p in pages("poi-themes")[5:7]] == [5, 0],
            "页面关闭继承图形时未抑制版式装饰")
    for index, expected in [(15, [309., 156.625, 289.125, 266.5]),
                            (26, [292.25, 145.125, 339.75, 300.75])]:
        page = pages("poi-keyframes")[index-1]
        require(len(page["posters"]) == 1 and page["unsupported"] == ["旧式控件（仅支持静态预览）"],
                f"旧式控件未降级为静态预览 第 {index} 页")
        item = page["posters"][0]
        require(item["picture"] and item["visible"] and not item["editable"]
                and item["rect"] == expected, f"静态预览定位或权限错误 第 {index} 页")
    require(sum(len(p["posters"]) for d in db.values() for p in d.get("pages", ())) == 2,
            "出现额外的控件预览")
    airplane = pages("airplane-transition")[0]
    require(airplane["transition"] == "Airplane" and airplane["duration"] == 1.25
            and not airplane["fallback"], "未选用纸飞机切换主分支")
    require([e["start"] for e in pages("subtitle-animation")[0]["clicks"][0]] == [1, 2],
            "延时动画丢失")
    talk = pages("HowWeRefactor")
    require([len(g) for g in talk[2]["clicks"]] == [0, 2, 2, 2, 2], "演讲稿第 3 页点击分组错误")
    require(sum(e["kind"] == "Keyframes" for g in talk[9]["clicks"] for e in g) == 2,
            "演讲稿第 10 页旋转和缩放通道丢失")
    for number in (4, 6):
        composed = [e for g in pages("Performance_Up")[number-1]["clicks"] for e in g
                    if e["kind"] == "Keyframes"]
        require(len(composed) == 1 and composed[0]["end"] == 1, f"组合动画通道丢失 第 {number} 页")
    require(sum(p["after"] == 1 and not p["on_click"] for p in talk) == 6, "自动换页错误")
    text = subprocess.check_output(["pdftotext", OUTPUT / "pdf/poi-SampleShow.pdf", "-"], text=True)
    require("Title of the first slide" in text and "I am the notes" not in text,
            "演讲者备注泄露或 PDF 文本不可搜索")
    def pdf_page(fragment, page, *args):
        name, = [n for n in db if fragment in n]
        return subprocess.check_output(["pdftotext", "-f", str(page), "-l", str(page),
                                        *args, (OUTPUT / "pdf" / name).with_suffix(".pdf"), "-"])

    require(b"UAD" in pdf_page("poi-keyframes", 28), "描边艺术字丢失")
    require(b"SECTION HEADER" in pdf_page("poi-themes", 9), "母版大写标题未还原")
    formula = pdf_page("GeomLec1", 7, "-raw").decode("utf-8")
    require("x=y⇒x+z=y+z" in "".join(formula.split()), "Symbol 数学符号缺失或被替换")
    quote = ET.fromstring(pdf_page("HowWeRefactor", 9, "-bbox")).findall(".//{*}word")
    at = {w.text: float(w.get("yMax")) for w in quote}
    require(168 < at.get("Fowler", 0) < 252 and 264 < at.get("Shore", 0) < 324
            and 380 < at.get("[2007]", 0) < 483,
            "制表位或缩进改变导致署名离开引文背景、末行被裁切")
    require([w.text for w in quote if w.text == "9"] == ["9"] and at["9"] > 500,
            "版式中的未定位页码侵入正文或页脚丢失")
    check_chinese_course(OUTPUT / "pdf/dw-ai-video.pdf")
    require([s["group"] for s in pages("dw-ch4")[3]["shapes"]] == [28],
            "图案、坐标轴和刻度标签必须仍在原组合中")
    labels = ET.fromstring(pdf_page("dw-ch4", 4, "-bbox")).findall(".//{*}word")
    axes = {unicodedata.normalize("NFKC", w.text or ""):
            (float(w.get("xMax")) - float(w.get("xMin")),
             float(w.get("yMax")) - float(w.get("yMin"))) for w in labels}
    require("含糖率" in axes and axes["含糖率"][1] > axes["含糖率"][0]
            and "密度" in axes and axes["密度"][0] > axes["密度"][1],
            "组合图内的坐标轴标题缺失或横纵方向错误")
    words = ET.fromstring(pdf_page("leadershipsummit", 12, "-bbox")).findall(".//{*}word")
    def word(name, edge):
        return min(float(w.get(edge)) for w in words if w.text == name)
    require(word("Success", "yMax") < word("Institutions", "yMin")
            and abs(word("(Proven)", "xMin") - word("Success", "xMin")) < 2,
            "未绑定版式的多行标题错位或与正文重叠")


def check_chinese_course(pdf):
    # CoreText sometimes maps an ideograph to its Kangxi radical alias on
    # extraction. Normalize those aliases, then compare every slide in order.
    def han(text):
        return re.findall("[一-鿿]", unicodedata.normalize("NFKC", text))

    check_embedded_chinese(pdf)
    stream = subprocess.check_output(["pdftotext", "-raw", pdf, "-"], text=True).split("\f")
    with ZipFile(SOURCES / "dw-ai-video.pptx") as z:
        parts = slides(z)
        require(len(parts) == 14 and len(stream) == len(parts) + 1, "中文课件页数不符")
        total = 0
        for i, part in enumerate(parts):
            source = han("".join(n.text or "" for n in ET.fromstring(z.read(part)).findall(".//{*}t")))
            require(han(stream[i]) == source, f"中文课件第 {i+1} 页缺字或文字顺序改变")
            total += len(source)
        require(total == 869, "中文课件内容不符")


def check(db):
    totals, effects, changes, fallbacks = (collections.Counter() for _ in range(4))
    require(db.keys() == FILES.keys(), "文件清单不一致")
    for name, d in db.items():
        with ZipFile(SOURCES / name) as z:
            parts = slides(z)
            if name == EMPTY:
                require(not parts and "没有幻灯片目录" in d.get("error", ""), "空模板处理不符")
                totals["empty_templates"] += 1
                continue
            require("error" not in d, f"{name} {d.get('error')}")
            require(len(parts) == len(d["pages"]) > 0, f"{name} 页面数不一致")
            with ZipFile(OUTPUT / "moved" / name) as saved:
                require(sorted(z.namelist()) == sorted(saved.namelist()), f"{name} 部件增删")
                for key in set(z.namelist()) - set(parts):
                    require(z.read(key) == saved.read(key), f"{name} 意外改写 {key}")
                for part, page in zip(parts, d["pages"]):
                    check_page(z, saved, part, page, totals, effects, changes, fallbacks)
            pdf = (OUTPUT / "pdf" / name).with_suffix(".pdf")
            require(pages_in_pdf(pdf) == len(parts), f"{name} 打印页数错误")
            totals.update(decks=1, moved=d["moved"])
    cases(db)
    return dict(counts=totals, effects=effects, transitions=changes, fallbacks=fallbacks)


CASES = {
    "HowWeRefactor": (3, 2),
    "SampleShow": (1, 4),
    "MorphTransition": (2, 1),
    "leadershipsummit": (6, 0),
    "airplane-transition": (1, 0),
    "subtitle-animation": (1, 2),
    "poi-keyframes": (9, 0),
    "dw-ai-video": (7, 2),
    "dw-ch4": (4, 1),
}


def authored_files():
    return {key: OUTPUT / "authored" / next(n for n in FILES if key in n)
            for key in CASES}


def presets(page):
    return [n for n in page.findall(".//{*}cTn") if n.get("presetClass")]


def verify_authored(path, key, *, other=False):
    number, additions = CASES[key]
    with ZipFile(SOURCES / path.name) as z, ZipFile(path) as saved:
        parts = slides(saved)
        src = slides(z)
        require(len(parts) == len(src) + int(key == "leadershipsummit"), f"编辑后页数异常 {key}")
        part = parts[number - 1]
        before = ET.fromstring(z.read(src[number - 1]))
        after = ET.fromstring(saved.read(part))
        a, b = presets(before), presets(after)
        require(len(b) == len(a) + additions, f"新增动画丢失 {key}")
        if key == "SampleShow":
            require([p.get("nodeType") for p in b] ==
                    ["withEffect", "afterEffect", "clickEffect", "withEffect"], "动画编排顺序错误")
        if key == "dw-ai-video":
            require("原理与示例" in "".join(after.itertext()), "编辑中文课件后标题不符")
            note = linked(saved, part, "notesSlide")
            require(note and "先交代背景" in "".join(ET.fromstring(saved.read(note)).itertext()),
                    "中文课件的讲者备注未保留")
        if key == "dw-ch4" and not other:
            def patterns(tree):
                return [ET.tostring(n) for n in tree.findall(".//{*}pattFill")]

            require(len(patterns(after)) == 5 and patterns(before) == patterns(after),
                    "加入动画后组合内的图案发生改变")
        if key == "leadershipsummit":
            new = parts[number]
            require("新增页沿用当前母版" in "".join(ET.fromstring(saved.read(new)).itertext()), "未保存新页面")
            require(len(presets(ET.fromstring(saved.read(new)))) == 1, "新页的擦除丢失")
        if key in {"SampleShow", "MorphTransition"}:
            note = linked(saved, part, "notesSlide")
            require(note and linked(saved, note, "slide") == part, f"备注回链错误 {key}")
            text = "".join(ET.fromstring(saved.read(note)).itertext())
            require(("先看标题" if key == "SampleShow" else "单击展示旋转文本") in text,
                    f"中文备注丢失 {key}")
        if other:
            # External editors may normalize timing IDs, paths and namespaces
            # or save just the fallback of a transition.
            return len(parts)
        require(all(ET.tostring(x) == ET.tostring(y) for x, y in zip(a, b)),
                f"原动画分支发生改变 {key}")
        ids = [n.get("id") for n in after.findall(".//{*}cTn")]
        require(len(set(ids)) == len(ids), f"重复时间轴编号 {key}")
        objs = {n.get("id") for n in after.findall(".//{*}cNvPr")}
        require(all(n.get("spid") in objs for n in after.findall(".//{*}spTgt")),
                f"动画引用失效 {key}")
        if key == "leadershipsummit":
            require(linked(saved, new, "slideLayout") == linked(z, src[number - 1], "slideLayout"),
                    "新增页的版式与前一页不一致")
        for prefix in ("ppt/slideMasters/", "ppt/slideLayouts/", "ppt/theme/", "ppt/media/"):
            require(all(saved.read(k) == z.read(k) for k in z.namelist() if k.startswith(prefix)),
                    f"误写继承资源 {key} {prefix}")
        if key == "MorphTransition":
            require(any(n.get("rot") == "1950000" for n in after.findall(".//{*}xfrm")),
                    "复制对象旋转角度错误")
            require(after.find(".//{*}morph") is not None, "平滑切换主分支丢失")
        if key in {"poi-keyframes", "airplane-transition"}:
            tag = "newsflash" if key == "poi-keyframes" else "prstTrans"
            require(ET.tostring(before.find(f".//{{*}}{tag}")) ==
                    ET.tostring(after.find(f".//{{*}}{tag}")), f"修改时长后原有特效丢失 {key}")
            require(all(t.get("advTm") == "7250" and t.get("advClick") == "0"
                        for t in after.findall(".//{*}transition")), f"换页参数失效 {key}")
        return len(parts)


def verify_authoring():
    paths = authored_files()
    return dict(decks=len(paths),
                pages=sum(verify_authored(p, k) for k, p in paths.items()),
                saves_per_file=2)


def office_profile(profile):
    # On macOS the headless VCL backend may see only the bundled Latin fonts.
    # Use system fonts in the temporary test profile, never in the app bundle.
    fonts = profile / "user/fonts"
    fonts.mkdir(parents=True)
    for name in ("STHeiti Light.ttc", "STHeiti Medium.ttc", "Hiragino Sans GB.ttc"):
        system = Path("/System/Library/Fonts", name)
        if system.is_file():
            (fonts / name).symlink_to(system)
    return list(fonts.iterdir())


def check_embedded_chinese(pdf):
    # pdftotext can return Chinese via ToUnicode even for blank glyphs.
    fonts = subprocess.check_output(["pdffonts", pdf], text=True)
    families = r"(?i)Heiti|HiraginoSansGB|PingFang|Songti|NotoSansCJK|NotoSerifCJK|SourceHan|YaHei"
    require(any(re.search(families, row) and re.search(r"\byes\s+(?:yes|no)\s+(?:yes|no)\s+\d+", row)
                for row in fonts.splitlines()), f"缺少嵌入的中文字体 {pdf.name}")


def cross_open_edits(soffice, profile, test_font):
    paths = authored_files()
    total = 0
    for kind in ("pdf", "pptx"):
        dest = profile.parent / ("edited-" + kind)
        dest.mkdir()
        subprocess.run([soffice, "-env:UserInstallation=" + profile.as_uri(), "--headless",
                        "--convert-to", kind, "--outdir", dest, *paths.values()],
                       stdout=subprocess.DEVNULL, check=True, timeout=300)
        for key, path in paths.items():
            copy = (dest / path.name).with_suffix("." + kind)
            if kind == "pptx":
                verify_authored(copy, key, other=True)
                continue
            with ZipFile(path) as z:
                require(pages_in_pdf(copy) == len(slides(z)), f"编辑后 PDF 页数错误 {key}")
            # Reading order can interleave a rotated string with neighboring
            # lines. PDF stream order keeps the glyphs in their source runs.
            text = "".join(subprocess.check_output(["pdftotext", "-raw", copy, "-"], text=True).split())
            require(all(s not in text for s in ("先看标题", "单击展示旋转文本", "先交代背景")), "备注泄露")
            if key == "dw-ai-video":
                require("原理与示例" in unicodedata.normalize("NFKC", text), "中文标题未显示")
            if key == "MorphTransition":
                require("旋转文本" in text, "新对象文字不可见")
                if test_font:
                    check_embedded_chinese(copy)
            total += pages_in_pdf(copy)
    return dict(decks=len(paths), pdf_pages=total, resaved=len(paths), cjk_font_checked=test_font)


def cross_open(db):
    soffice = shutil.which("soffice") or "/Applications/LibreOffice.app/Contents/MacOS/soffice"
    require(Path(soffice).is_file(), "未找到 LibreOffice")
    files = [OUTPUT / "moved" / name for name in db if name != EMPTY]
    pages = 0
    with tempfile.TemporaryDirectory(dir=WORK) as work:
        dest = Path(work, "pdf")
        dest.mkdir()
        profile = Path(work, "profile")
        test_font = bool(office_profile(profile))
        # Never attach to an open office session, or re-use a previous run's output.
        args = [soffice, "-env:UserInstallation=" + profile.as_uri(),
                "--headless", "--convert-to", "pdf", "--outdir", dest, *files]
        subprocess.run(args, stdout=subprocess.DEVNULL, check=True, timeout=300)
        for path in files:
            count = pages_in_pdf((dest / path.name).with_suffix(".pdf"))
            visible = sum(not p["hidden"] for p in db[path.name]["pages"])
            require(count == visible, f"LibreOffice 复开页数不符 {path.name} {count} != {visible}")
            pages += count
        edits = cross_open_edits(soffice, profile, test_font)
        # Compare the original decks only. The previous conversion
        # intentionally displaced editable objects to exercise the writer.
        reference = Path(work, "original")
        reference.mkdir()
        subprocess.run([soffice, "-env:UserInstallation=" + profile.as_uri(),
                        "--headless", "--convert-to", "pdf", "--outdir", reference,
                        *(SOURCES / p.name for p in files)],
                       stdout=subprocess.DEVNULL, check=True, timeout=300)
        visual = compare(db, OUTPUT / "pdf", reference)
        require(visual["summary"]["visible_pages"] == pages, "未对照全部可见页")
        (OUTPUT / "visual.json").write_text(json.dumps(visual, indent=2) + "\n")
        shutil.copytree(reference, OUTPUT / "reference", dirs_exist_ok=True)
        check_artwork(visual)
    return dict(decks=len(files), visible_pages=pages, edits=edits, visual=visual["summary"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetch", action="store_true", help="下载缺少的公开样本并校验 SHA-256")
    parser.add_argument("--libreoffice", action="store_true", help="用独立的 LibreOffice 配置复开编辑副本并逐页对照原稿")
    args = parser.parse_args()
    require(shutil.which("pdfinfo") and shutil.which("pdftotext"), "请安装 Poppler 命令行工具")
    if args.libreoffice:
        require(shutil.which("pdffonts") and shutil.which("pdftoppm"), "请安装 Poppler 的 pdffonts 和 pdftoppm")
    SOURCES.mkdir(exist_ok=True, parents=True)
    OUTPUT.mkdir(exist_ok=True, parents=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        paths = list(pool.map(lambda name: fixture(name, args.fetch), sorted(FILES)))
    flags = ["--release", "--locked", "--offline"]
    env = {**os.environ, "QINGBAN_PPTX_REPORTS": str(OUTPUT), "QINGBAN_PPTX_FIXTURES": str(SOURCES)}
    with (OUTPUT / "probe.json").open("wb") as stream:
        subprocess.run(["cargo", "run", *flags, "-p", "qingban-engine", "--features", "analysis,mcp",
                        "--example", "slide_probe", "--", *paths], check=True, env=env, cwd=ROOT, stdout=stream)
    db = json.loads((OUTPUT / "probe.json").read_bytes())
    result = check(db)
    subprocess.run(["cargo", "test", *flags, "-p", "qingban-engine", "--features", "analysis,mcp",
                    "--test", "pptx_corpus", "--", "--ignored"], cwd=ROOT, check=True, env=env)
    result["authored"] = verify_authoring()
    frames = subprocess.check_output(
        ["cargo", "test", *flags, "pptx_frame_corpus", "--", "--nocapture"],
        cwd=ROOT, text=True, env=env, stderr=subprocess.STDOUT)
    (OUTPUT / "frames.log").write_text(frames)
    data = re.search(r"PPTX_FRAMES (.*)", frames)
    require(data and "1 passed" in frames, f"未完成渲染验证\n{frames[-1000:]}")
    result["render"] = {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", data[1])}
    for name in ("pages", "click_groups"):
        require(result["render"][name] == result["counts"][name], f"抽帧数量错误 {name}")
    if args.libreoffice:
        result["libreoffice"] = cross_open(db)
    for path in paths:
        fixture(path.name, False)
    text = json.dumps(result, ensure_ascii=False, indent=2)
    (OUTPUT / "summary.json").write_text(text + "\n")
    print(text)


if __name__ == "__main__":
    main()
