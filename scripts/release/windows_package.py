"""Build the Windows x64 ZIP and per-user NSIS setup from one identical tree."""
import argparse
from hashlib import sha256
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile

import package as pkg
import pdfium

ROOT = pkg.ROOT
MEDIA = ROOT / "var/windows-media"
DLLS = {"QingbanMedia.dll", "avcodec-63.dll", "avformat-63.dll", "avutil-61.dll",
        "swresample-7.dll", "swscale-10.dll"}
SOURCES = {"COPYING.LGPLv2.1", "LICENSE.md", "build_ffmpeg_windows.sh", pkg.SOURCE, pkg.SOURCE + ".sha256"}
NOTICES = {"Rust.txt", "PDFium.txt", "NotoSansSC-OFL.txt", "Luau-MIT.txt",
           "mlua-MIT.txt", "GPUI-APACHE.txt"}
FILES = {"Qingban.exe", "pdfium.dll", "README.txt", "LICENSE.txt", *DLLS,
         *("FFmpeg/" + n for n in SOURCES), *("Notices/" + n for n in NOTICES)}


def names():
    prefix = f"Qingban-{pkg.version()}-windows-x64"
    return prefix + ".zip", prefix + "-setup.exe"


def text_file(path, content):
    path.write_bytes(content.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8-sig"))


def payload(base):
    return {p.relative_to(base).as_posix() for p in base.rglob("*") if p.is_file()}


def stage_files(stage, binary):
    sys.path.insert(0, str(ROOT / "scripts"))
    from third_party import collect

    data, licenses = pdfium.pdfium(ROOT / "target", offline=False)
    pdfium.pe_check(binary.read_bytes(), False)
    shutil.copyfile(binary, stage / "Qingban.exe")
    (stage / "pdfium.dll").write_bytes(data)
    pkg.check(licenses, "PDFium license files missing")
    pkg.check({p.name for p in MEDIA.glob("*.dll")} == DLLS, "Unexpected set of playback DLLs")
    pkg.check_source(MEDIA / "FFmpeg")
    for name in DLLS:
        pdfium.pe_check((MEDIA / name).read_bytes(), True)
        shutil.copyfile(MEDIA / name, stage / name)
    shutil.copytree(MEDIA / "FFmpeg", stage / "FFmpeg")
    pkg.check((stage / "FFmpeg/build_ffmpeg_windows.sh").read_bytes() ==
              (ROOT / "scripts/build_ffmpeg_windows.sh").read_bytes(), "Wrong FFmpeg build script")
    shutil.copyfile(ROOT / "LICENSE", stage / "LICENSE.txt")
    notices = stage / "Notices"
    notices.mkdir()
    for name in ("GPUI-APACHE.txt", "mlua-MIT.txt", "Luau-MIT.txt"):
        shutil.copyfile(ROOT / "notices" / name, notices / name)
    shutil.copyfile(ROOT / "engine/assets/windows/NotoSansSC-OFL.txt", notices / "NotoSansSC-OFL.txt")
    text_file(notices / "Rust.txt", collect(media=True))
    text_file(notices / "PDFium.txt", "\n\n".join(name + "\n" + note for name, note in licenses))
    text_file(stage / "README.txt", f"""轻办 {pkg.version()}   ·   Windows 10 / 11 x64

免安装版请完整解压后打开 Qingban.exe。请保留同一文件夹里的 DLL、许可与源码。
安装版只安装到当前用户的目录。可从开始菜单打开「轻办」，在系统设置里卸载。
两个版本均未进行 Windows 代码签名。下载后可用随附的 SHA-256 校验文件核对来源。

打开 DOCX、XLSX、PPTX、PDF、Markdown 或 CSV 即可开始。复杂文档建议先另存副本。
放映时按 C 显示或隐藏视频控制条，按 K 暂停或继续，按 P 打开演讲者窗口。
MCP 默认关闭。右上角可启用本机服务，读取表格内容需要授权。轻办不内置 AI。
设置和最近记录保存在 %LOCALAPPDATA%\\QingbanGPUI。在首页点「检查更新」查看新版本。
请先保存文档，再按提示下载并重启安装。增量更新不可用时会尝试完整更新包。安装失败时可前往个人站。
https://fuyaten.online/#work/qingban

轻办的许可见 LICENSE.txt，第三方声明见 Notices。PDF 渲染使用 PDFium。
媒体由可替换的 FFmpeg 动态库解码。FFmpeg 采用 LGPL 2.1 或更高版本许可。
FFmpeg 文件夹包含未修改的配套源码、校验文件、许可和构建脚本。
可在同版本仓库中用 MinGW-w64 重新编译并替换这些动态库。
https://github.com/LingHeChen/qingban/tree/v{pkg.version()}
""")
    pkg.check(payload(stage) == FILES, "Unexpected application files")


def installer(stage, output, compiler):
    # Generate the uninstall list from the same closed file set as the ZIP.
    # Never recurse into an end user's installation directory on removal.
    pkg.check(payload(stage) == FILES, "Unexpected installer inputs")
    install, remove = [], []
    for directory in ("", "Notices", "FFmpeg"):
        suffix = "\\" + directory if directory else ""
        install.append(f'SetOutPath "$INSTDIR{suffix}"')
        for name in sorted(FILES):
            if os.path.dirname(name) != directory:
                continue
            install.append(f'File "{stage / name}"')
            leaf = Path(name).name
            remove.append(f'Delete "$INSTDIR{suffix}\\{leaf}"')
        if suffix:
            remove.append(f'RMDir "$INSTDIR{suffix}"')
    files = stage.parent / "files.nsh"
    delete = stage.parent / "delete.nsh"
    text_file(files, "\n".join(install) + "\n")
    text_file(delete, "\n".join(remove) + "\n")
    size = sum((stage / name).stat().st_size for name in FILES)
    opts = dict(FILES_NSH=files, DELETE_NSH=delete, VERSION=pkg.version(),
                ICON=ROOT / "assets/windows/Qingban.ico", OUTPUT=output, SIZE_KB=(size+1023)//1024)
    flag = "/" if os.name == "nt" else "-"
    subprocess.run([str(compiler), flag + "INPUTCHARSET", "UTF8", flag + "V3",
                    *(f"{flag}D{k}={v}" for k, v in opts.items()),
                    str(ROOT / "scripts/release/windows.nsi")], check=True)
    pkg.check(output.is_file(), "Installer missing")


def verify(folder):
    zip_name, setup_name = names()
    setup = folder / setup_name
    with setup.open("rb") as exe:
        pkg.check(exe.read(2) == b"MZ" and setup.stat().st_size > 1_000_000, "Invalid setup")
    with ZipFile(folder / zip_name) as archive:
        expected = {"Qingban/" + name for name in FILES}
        pkg.check(len(archive.namelist()) == len(expected) and set(archive.namelist()) == expected,
                  "Unrecognized ZIP contents")
        pkg.check(all(0 < item.file_size < 125_000_000 and not item.is_dir() and
                      (item.external_attr >> 28) != 10 for item in archive.infolist()), "Invalid ZIP member")
        pkg.check(archive.testzip() is None, "ZIP CRC check failed")
        exe = archive.read("Qingban/Qingban.exe")
        pdfium.pe_check(exe, False)
        for name in DLLS | {"pdfium.dll"}:
            pdfium.pe_check(archive.read("Qingban/" + name), True)
        for name, digest in [("pdfium.dll", pdfium.DLL_SHA256), ("FFmpeg/" + pkg.SOURCE, pkg.source_hash())]:
            pkg.check(sha256(archive.read("Qingban/" + name)).hexdigest() == digest, name)
        pkg.check(archive.read("Qingban/LICENSE.txt") == (ROOT / "LICENSE").read_bytes(), "License mismatch")
        pkg.check("轻办".encode("utf-16-le") in exe and pkg.version().encode("utf-16-le") in exe,
                  "Missing application version resource")
        pkg.check(b"PerMonitorV2" in exe and b"longPathAware" in exe, "Application manifest missing")
        pkg.check(b"luau0-src" in archive.read("Qingban/Notices/Rust.txt"), "Missing Luau notice")
    for name in names():
        digest = pkg.checksum(folder / name)
        pkg.check((folder / (name + ".sha256")).read_bytes() == f"{digest}  {name}\n".encode("ascii"),
                  f"Checksum mismatch {name}")
        print(f"{name}  {digest}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--verify", type=Path, help="Validate an already built pair without executing it")
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--makensis", type=Path)
    args = parser.parse_args()
    os.chdir(ROOT)
    if args.verify:
        return verify(args.verify)
    pkg.check(args.binary and args.makensis, "Provide --binary and --makensis")
    pkg.DIST.mkdir(exist_ok=True)
    files = names()
    with tempfile.TemporaryDirectory(dir=pkg.DIST) as work:
        root = Path(work)
        stage = root / "Qingban"
        stage.mkdir()
        stage_files(stage, args.binary)
        with ZipFile(root / files[0], "w", compression=ZIP_DEFLATED, compresslevel=9) as archive:
            for name in sorted(FILES):
                archive.write(stage / name, "Qingban/" + name)
        installer(stage, root / files[1], args.makensis.resolve(strict=True))
        for name in files:
            (root / (name + ".sha256")).write_bytes(f"{pkg.checksum(root / name)}  {name}\n".encode("ascii"))
        verify(root)
        for name in files:
            for suffix in ("", ".sha256"):
                (root / (name + suffix)).replace(pkg.DIST / (name + suffix))


if __name__ == "__main__":
    main()
