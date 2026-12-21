#!/usr/bin/env python3
"""Record byte lengths, not disk blocks or lengths of dereferenced dylib links."""
from pathlib import Path
import json
import os
import platform
import stat
import sys
import zipfile

dist = Path(__file__).resolve().parents[1] / "dist"
app = dist / "轻办 GPUI.app"
contents = app / "Contents"
base = f"轻办-GPUI-macOS-{platform.machine()}"


def regular(path):
    return sum(p.stat().st_size for p in path.rglob("*") if p.is_file() and not p.is_symlink())


def pack(path, source=False):
    # Set the ZIP UTF-8 filename flag explicitly through ZipInfo. Some tools
    # put UTF-8 names into legacy-codepage entries, breaking Chinese app names
    # for readers other than Archive Utility. Never follow dylib symlinks.
    entries = [app, *sorted(app.rglob("*"))]
    if source:
        entries.extend([dist / "FFmpeg-source.tar.xz", dist / "FFmpeg-source.tar.xz.sha256"])
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for p in entries:
            name = p.relative_to(dist).as_posix()
            if p.is_symlink():
                info = zipfile.ZipInfo(name)
                info.create_system = 3
                info.external_attr = (stat.S_IFLNK | 0o777) << 16
                z.writestr(info, os.readlink(p))
            elif p.name.endswith(".tar.xz"):
                z.write(p, name, compress_type=zipfile.ZIP_STORED)
            else:
                z.write(p, name)


def archive(name, source):
    path = dist / f"{name}.zip"
    with zipfile.ZipFile(path) as z:
        if z.testzip() is not None:
            sys.exit("归档校验失败")
        if ("FFmpeg-source.tar.xz" in z.namelist()) != source:
            sys.exit(f"{name} 源码布局不正确")
        if any(entry.startswith("轻办 GPUI.app/") and entry.endswith(".tar.xz")
               for entry in z.namelist()):
            sys.exit("请勿把源码再次放入应用")
        size = z.getinfo("轻办 GPUI.app/Contents/MacOS/QingbanGPUI").file_size
        if size != (contents / "MacOS/QingbanGPUI").stat().st_size:
            sys.exit(f"{name} 未包含本次构建的可执行文件")
    return path.stat().st_size


def measure():
    sizes = {
        "executable": (contents / "MacOS/QingbanGPUI").stat().st_size,
        "bundle": regular(app),
        "zip": archive(base, False),
    }
    if (contents / "Frameworks").is_dir():
        sizes["media_libraries"] = regular(contents / "Frameworks")
        sizes["ffmpeg_source"] = (dist / "FFmpeg-source.tar.xz").stat().st_size
        sizes["complete_zip"] = archive(base + "-含FFmpeg源码", True)
    report = json.dumps(sizes, ensure_ascii=False, indent=2) + "\n"
    (dist / "sizes.json").write_text(report)
    print(report.strip())


if __name__ == "__main__":
    if len(sys.argv) == 1:
        measure()
    elif len(sys.argv) == 3 and sys.argv[1] in ("--app", "--complete"):
        pack(Path(sys.argv[2]), sys.argv[1] == "--complete")
    else:
        sys.exit("用法  package_size.py [--app 输出路径 | --complete 输出路径]")
