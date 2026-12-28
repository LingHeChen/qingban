#!/usr/bin/env python3
"""Create a DMG or verify the exact product that will be released."""
import argparse
from contextlib import contextmanager
import hashlib
import os
from pathlib import Path
import plistlib
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
DIST = ROOT / "dist"
APP = "轻办.app"
APP_ID = "local.qingban.gpui"
SOURCE = "FFmpeg-source.tar.xz"
WINDOW_SIZE = (560, 306)
LOCATIONS = {APP: (134, 156), "Applications": (426, 156)}
TEAM = os.environ.get("MACOS_TEAM_ID", "GB42NVZ3UA")


def check(ok, detail):
    if not ok:
        raise SystemExit(detail)


def bundle_path():
    # Hosted release jobs exchange dist/轻办.app. Local builds share one
    # unindexed destination, or a private directory for a single test run.
    base = DIST / "macos.noindex"
    slot = os.environ.get("QB_MAC_TEST_DIR")
    if slot:
        work = Path(slot)
        check(work.parent == base and re.fullmatch(r"verify\.[a-zA-Z0-9]{8}", work.name)
              and work.is_dir() and not work.is_symlink() and not base.is_symlink(), "无效的 macOS 验证目录")
        return work / APP
    if os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted":
        return DIST / APP
    return base / APP


def unregister_test_app(app):
    # Even an unindexed bundle can be registered by Launch Services when run.
    # Never follow an Applications shortcut or unregister an installed app.
    tool = Path("/System/Library/Frameworks/CoreServices.framework/Frameworks/"
                "LaunchServices.framework/Support/lsregister")
    if (tool.is_file() and app.name == APP and app.is_dir() and not app.is_symlink()
            and any(p.name.endswith(".noindex") for p in app.resolve().parents)):
        subprocess.run([tool, "-u", app], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def output(*command):
    return subprocess.check_output(command, stderr=subprocess.STDOUT, text=True).strip()


def run(*command):
    subprocess.run(command, check=True)


def version():
    found = re.search(r'^version = "(\d+\.\d+\.\d+)"$', (ROOT / "Cargo.toml").read_text(), re.M)
    check(found, "需要 x.y.z 格式的版本号")
    return found[1]


def filename():
    return f"Qingban-{version()}-macOS-arm64.dmg"


def signature(path, ident=None, runtime=True):
    check(re.fullmatch(r"[A-Z0-9]{10}", TEAM), "无效的 Apple 团队编号")
    req = ('anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
           f' and certificate leaf[subject.OU] = "{TEAM}"')
    if ident:
        req += f' and identifier "{ident}"'
    run("codesign", "--verify", "--strict", "--all-architectures", "-R=" + req, path)
    info = output("codesign", "-dvvv", path)
    check("Authority=Developer ID Application:" in info and "\nTimestamp=" in info,
          f"Developer ID 或安全时间戳缺失 {path}")
    if runtime:
        check("(runtime)" in info, f"未启用 Hardened Runtime {path}")


def source_hash():
    pin = re.search(r"^sha=([a-f0-9]{64})$", (ROOT / "scripts/prepare_ffmpeg.sh").read_text(), re.M)
    check(pin, "没有固定 FFmpeg 源码 SHA-256")
    return pin[1]


def checksum(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def check_source(folder):
    for name in (SOURCE, SOURCE + ".sha256"):
        path = folder / name
        check(path.is_file() and not path.is_symlink(), f"缺少独立的发布文件 {name}")
    check(checksum(folder / SOURCE) == source_hash(), "FFmpeg 源码与构建版本不同")
    check((folder / (SOURCE + ".sha256")).read_text().strip() == f"{source_hash()}  {SOURCE}",
          "FFmpeg 校验文件与源码不一致")


def media_notice():
    return f"""轻办的媒体播放使用动态链接的 FFmpeg（LGPLv2.1+）。
正式版配套源码与 DMG 在同一版本的 GitHub Release 分开提供，完整 ZIP 也附带源码。
https://github.com/LingHeChen/qingban/releases/download/v{version()}/{SOURCE}
此目录保留许可证、源码校验值和构建脚本。请用 {SOURCE}.sha256 核对下载文件。
解压源码后，可在 Apple Silicon 上以源码目录和新的输出目录为参数运行 build_ffmpeg_minimal.sh。
应用从 Contents/Frameworks 加载动态库。替换兼容动态库后，请重新签名本地应用副本。
"""


def verify_shape(app):
    check(app.name == APP and not app.is_symlink(), "应用目录异常")
    content = app / "Contents"
    info = plistlib.loads((content / "Info.plist").read_bytes())
    check(info["CFBundleDisplayName"] == info["CFBundleName"] == "轻办", "应用名称不匹配")
    check(info["CFBundleIdentifier"] == APP_ID and info["CFBundleExecutable"] == "Qingban",
          "应用标识或主程序错误")
    check(info["CFBundleShortVersionString"] == info["CFBundleVersion"] == version(), "版本不匹配")
    check(info["LSMinimumSystemVersion"] == "13.0", "最低系统版本与安装界面不同")
    exe = content / "MacOS" / "Qingban"
    frameworks = content / "Frameworks"
    for entry in app.rglob("*"):
        check(not entry.name.lower().endswith(".tar.xz"), f"应用内不应嵌入源码归档 {entry}")
        if entry.is_symlink():
            check(entry.parent == frameworks and entry.resolve(strict=True).parent == frameworks.resolve()
                  and not os.path.isabs(os.readlink(entry)), f"不可重定位的符号链接 {entry}")
    libs = sorted(p for p in frameworks.glob("*.dylib") if not p.is_symlink())
    expected = {"libavcodec", "libavformat", "libavutil", "libswresample", "libswscale"}
    check(len(libs) == 5 and {p.name.split(".")[0] for p in libs} == expected, "缺少媒体动态库")
    for path in [exe, *libs]:
        check(output("lipo", "-archs", path) == "arm64", f"架构不匹配 {path}")
        for line in output("otool", "-L", path).splitlines()[1:]:
            dep = line.strip().split(" (compatibility")[0]
            if dep.startswith("@rpath/"):
                check((frameworks / dep[7:]).is_file(), f"未找到动态库 {dep}")
            else:
                check(dep.startswith(("/System/Library/", "/usr/lib/")), f"外部依赖 {dep}")
        commands = output("otool", "-l", path)
        for rpath in re.findall(r"cmd LC_RPATH\s+cmdsize \d+\s+path (.*?) \(offset", commands):
            check(rpath in {"@executable_path/../Frameworks", "@loader_path"}, f"外部路径 {rpath}")
        for minimum in re.findall(r"^\s+minos ([\d.]+)", commands, re.M):
            check(tuple(map(int, minimum.split(".")))[:2] <= (13, 0), f"需要更高系统版本 {minimum}")
    resources = content / "Resources"
    check((resources / "Notices/Qingban-LICENSE.txt").read_bytes() == (ROOT / "LICENSE").read_bytes(),
          "应用许可证不匹配")
    media = resources / "FFmpeg"
    check((media / (SOURCE + ".sha256")).read_text().strip() == f"{source_hash()}  {SOURCE}",
          "应用嵌入的 FFmpeg 版本不匹配")
    check((media / "README.txt").read_text() == media_notice(), "应用内的 FFmpeg 源码链接不匹配")
    for name in ("COPYING.LGPLv2.1", "LICENSE.md"):
        check((media / name).is_file() and (media / name).stat().st_size > 0, f"缺少 FFmpeg 许可 {name}")
    check((media / "build_ffmpeg_minimal.sh").read_bytes() ==
          (ROOT / "scripts/build_ffmpeg_minimal.sh").read_bytes(), "FFmpeg 构建脚本不匹配")
    return libs


def verify_app(app, stapled=False):
    libs = verify_shape(app)
    signature(app, APP_ID)
    for path in libs:
        signature(path)
    run("codesign", "--verify", "--deep", "--strict", "--all-architectures", app)
    if stapled:
        run("xcrun", "stapler", "validate", app)
        run("spctl", "--assess", "--type", "execute", "-vv", app)


def make_dmg():
    app, image = bundle_path(), DIST / filename()
    verify_app(app, stapled=True)
    check_source(DIST)
    build_image(app, image)


def build_image(app, image):
    import dmgbuild

    check(not image.exists(), "同名 DMG 已存在，请先移走旧文件")
    with tempfile.TemporaryDirectory(dir=image.parent, suffix=".noindex") as tmp:
        work = Path(tmp)
        run("swift", ROOT / "scripts/release/background.swift", work, "13", *map(str, WINDOW_SIZE))
        dmgbuild.build_dmg(str(work / image.name), f"轻办 {version()}", settings={
            "format": "UDZO", "filesystem": "HFS+",
            "files": [str(app)],
            "symlinks": {"Applications": "/Applications"},
            "icon": str(app / "Contents/Resources/Qingban.icns"),
            "background": str(work / "Install.png"),
            "window_rect": ((188, 148), WINDOW_SIZE),
            "icon_size": 92, "text_size": 13, "icon_locations": LOCATIONS,
        })
        (work / image.name).rename(image)


@contextmanager
def mounted_image(image):
    with tempfile.TemporaryDirectory(suffix=".noindex") as tmp:
        mount = Path(tmp) / "volume"
        mount.mkdir()
        run("diskutil", "image", "attach", "--readOnly", "--nobrowse", "--mountPoint", mount, image)
        try:
            check(os.path.ismount(mount) and os.statvfs(mount).f_flag & os.ST_RDONLY, "不是只读挂载")
            yield mount
        finally:
            try:
                unregister_test_app(mount / APP)
            finally:
                run("diskutil", "eject", mount)


def verify_layout(mount, final=False):
    visible = {p.name for p in mount.iterdir() if not p.name.startswith(".")}
    check(visible == set(LOCATIONS), "DMG 只能显示轻办和应用程序文件夹")
    check(os.readlink(mount / "Applications") == "/Applications", "安装目标错误")
    check(not any(p.name.lower().endswith(".tar.xz") for p in mount.rglob("*")),
          "源码归档应作为单独的发布文件，不能放入 DMG")
    if final:
        from ds_store import DSStore
        with DSStore.open(str(mount / ".DS_Store"), "r") as store:
            check(store["."]["icvp"]["backgroundType"] == 2, "缺少安装背景")
            for entry, pos in LOCATIONS.items():
                check(store[entry]["Iloc"] == pos, f"图标位置异常 {entry}")


def verify_dmg(image, final=False):
    signature(image, APP_ID + ".dmg", runtime=False)
    run("hdiutil", "verify", image)
    if final:
        run("xcrun", "stapler", "validate", image)
        run("spctl", "--assess", "--type", "open", "--context", "context:primary-signature", "-vv", image)
    with mounted_image(image) as mount:
        verify_layout(mount, final)
        verify_app(mount / APP, stapled=True)
        if final:
            run("diff", "-qr", bundle_path(), mount / APP)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["version", "filename", "app-path", "media-notice",
                                          "preflight", "verify-app", "dmg", "verify-dmg"])
    args = parser.parse_args()
    if args.action == "version":
        print(version())
    elif args.action == "filename":
        print(filename())
    elif args.action == "app-path":
        print(bundle_path())
    elif args.action == "media-notice":
        print(media_notice(), end="")
    elif args.action == "preflight":
        check_source(DIST)
        verify_shape(bundle_path())
    elif args.action == "verify-app":
        verify_app(bundle_path(), stapled=True)
    elif args.action == "dmg":
        make_dmg()
    elif args.action == "verify-dmg":
        image = DIST / filename()
        check_source(DIST)
        verify_dmg(image, final=True)
        digest = checksum(image)
        (DIST / (image.name + ".sha256")).write_text(f"{digest}  {image.name}\n")
        print(f"{digest}  {image.name}")
