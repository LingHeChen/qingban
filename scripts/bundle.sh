#!/bin/bash
# Produce a relocatable local app without touching the installed Qingban.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $(uname -s) != Darwin ]]; then
  echo "此打包脚本仅适用于 macOS" >&2
  exit 1
fi
notice_options=()
if [[ ${1:-} == --media ]]; then
  notice_options+=(--media)
  source scripts/media-env.sh
  shift
  set -- --features media-ffmpeg "$@"
fi

profile=${QB_BUILD_PROFILE:-compact}
case "$profile" in
  release|compact) ;;
  *) echo "QB_BUILD_PROFILE 仅支持 release 和 compact" >&2; exit 1 ;;
esac
source scripts/release-env.sh
cargo build --profile "$profile" --locked "$@"
output="$PWD/dist/轻办 GPUI.app"
mkdir -p "$PWD/dist"
stage=$(mktemp -d "$PWD/dist/.bundle.XXXXXX")
trap 'rm -rf "$stage"' EXIT
bundle="$stage/轻办 GPUI.app"
exe="$bundle/Contents/MacOS/QingbanGPUI"
res="$bundle/Contents/Resources"
mkdir -p "$bundle/Contents/MacOS" "$res"
cp assets/Qingban.icns "$res/"
cp -R notices "$res/Notices"
cp LICENSE "$res/Notices/Qingban-LICENSE.txt"
python3 scripts/third_party.py "$res/Notices/Rust.txt" ${notice_options[@]+"${notice_options[@]}"}
install -m 755 "${CARGO_TARGET_DIR:-target}/$profile/qingban-gpui" "$exe"
python3 - "$bundle" <<'PY'
from pathlib import Path
import plistlib, re, sys

attrs = plistlib.loads(Path("assets/Info.plist").read_bytes())
version = re.search(r'^version = "([^"]+)"',Path("Cargo.toml").read_text(),re.M).group(1)
attrs.update(CFBundleName="轻办 GPUI", CFBundleDisplayName="轻办 GPUI",
             CFBundleExecutable="QingbanGPUI", CFBundleIdentifier="local.qingban.gpui",
             CFBundleShortVersionString=version, CFBundleVersion=version,
             CFBundleIconFile="Qingban.icns", NSHighResolutionCapable=True)
for item in attrs["CFBundleDocumentTypes"]:
    item["LSHandlerRank"]="Alternate"
Path(sys.argv[1],"Contents/Info.plist").write_bytes(plistlib.dumps(attrs))
PY
plutil -lint "$bundle/Contents/Info.plist"
if otool -L "$exe" | grep -q '@rpath/libavcodec'; then
  : "${QB_FFMPEG_DIR:?请指定与当前架构匹配的轻办最小化 FFmpeg 安装目录}"
  : "${QB_FFMPEG_SOURCE:?请指定该 FFmpeg 版本对应的源码目录}"
  lib_dir=$(cd "$QB_FFMPEG_DIR/lib" && pwd -P)
  source_dir=$(cd "$QB_FFMPEG_SOURCE" && pwd -P)
  frameworks="$bundle/Contents/Frameworks"
  mkdir -p "$frameworks" "$res/FFmpeg"
  cp "$source_dir"/{COPYING.LGPLv2.1,LICENSE.md} "$res/FFmpeg/"
  cp "$QB_FFMPEG_BUILDER" "$res/FFmpeg/build_ffmpeg_minimal.sh"
  # Keep the matching source next to the archive. It is included in the
  # complete distribution, but need not live in every installed app.
  source_file=FFmpeg-source.tar.xz
  if [[ -n ${QB_FFMPEG_ARCHIVE:-} ]]; then
    cp "$QB_FFMPEG_ARCHIVE" "$stage/$source_file"
  else
    COPYFILE_DISABLE=1 tar -cJf "$stage/$source_file" -C "$(dirname "$source_dir")" "$(basename "$source_dir")"
  fi
  python3 - "$source_dir" "$stage/$source_file" <<'PY'
from pathlib import Path
import sys, tarfile
source, archive = map(Path, sys.argv[1:])
with tarfile.open(archive, "r:xz") as tar:
    top = next(p.name.split("/")[0] for p in tar if p.name.endswith("/RELEASE"))
    for name in ("RELEASE", "configure", "COPYING.LGPLv2.1", "LICENSE.md"):
        if tar.extractfile(top+"/"+name).read() != (source/name).read_bytes():
            raise SystemExit(f"FFmpeg 源码与安装版本不一致，检查 {name}")
PY
  (cd "$stage" && shasum -a 256 "$source_file" > "$source_file.sha256")
  cp "$stage/$source_file.sha256" "$res/FFmpeg/"
  cat > "$res/FFmpeg/README.txt" <<'EOF'
轻办 GPUI 的媒体播放使用动态链接的 FFmpeg。配套源码为随发布提供的 FFmpeg-source.tar.xz。
DMG 中的「许可与源码」文件夹或完整 ZIP 中附有源码和校验文件。此目录保留许可证、源码校验值和构建脚本。
解压源码后，可在 Apple Silicon 上以源码目录和新的输出目录为参数运行 build_ffmpeg_minimal.sh。
应用从 Contents/Frameworks 加载动态库。替换兼容动态库后，请重新签名本地应用副本。
EOF
  # Preserve versioned install names and symlinks. Sign only the bundle copies.
  for name in avcodec avformat avutil swresample swscale; do
    cp -P "$lib_dir/lib$name".*.dylib "$lib_dir/lib$name.dylib" "$frameworks/"
  done
  install_name_tool -delete_rpath "$lib_dir" "$exe"
  for file in "$frameworks"/*.dylib; do
    [[ -L $file ]] || codesign --force --sign - --timestamp=none "$file"
  done
  python3 - "$exe" "$frameworks" <<'PY'
from pathlib import Path
from subprocess import check_output
import sys
exe, libs = map(Path,sys.argv[1:])
for binary in [exe, *(p for p in libs.glob("*.dylib") if not p.is_symlink())]:
    for line in check_output(["otool","-L",binary],text=True).splitlines()[1:]:
        link=line.strip().split(" (compatibility")[0]
        if link.startswith("@rpath/"):
            assert (libs/link[7:]).is_file(),link
        elif not link.startswith(("/usr/lib/","/System/Library/")):
            raise SystemExit(f"应用外依赖 {link}")
PY
fi
codesign --force --sign - --timestamp=none "$bundle"
codesign --verify --deep --strict "$bundle"
if [[ -f "$stage/FFmpeg-source.tar.xz" ]]; then
  mv "$stage/FFmpeg-source.tar.xz" "$stage/FFmpeg-source.tar.xz.sha256" dist/
fi
if [[ -e $output ]]; then
  # Do not replace an unrelated app/directory at the destination.
  [[ $(plutil -extract CFBundleIdentifier raw "$output/Contents/Info.plist") == local.qingban.gpui ]]
  mv "$output" "$stage/previous.app"
fi
if ! mv "$bundle" "$output"; then
  [[ ! -e "$stage/previous.app" ]] || mv "$stage/previous.app" "$output"
  exit 1
fi
echo "$output"
