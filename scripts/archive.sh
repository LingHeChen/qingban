#!/bin/bash
# Verify actual extracted bundles in a path containing a space and Chinese
# characters. The complete media distribution also ships the matching source.
set -euo pipefail
cd "$(dirname "$0")/.."
app="轻办.app"
exe=Contents/MacOS/Qingban
src=$(python3 -B scripts/release/package.py app-path)
arch=$(uname -m)
archive="轻办-macOS-$arch.zip"
complete="轻办-macOS-$arch-含FFmpeg源码.zip"
test "$(plutil -extract CFBundleIdentifier raw "$src/Contents/Info.plist")" = local.qingban.gpui
codesign --verify --deep --strict "$src"
lipo "$src/$exe" -verify_arch "$arch"
source scripts/mac-test-env.sh
mac_test_workspace --archive
temp="$mac_test_dir"
python3 -B scripts/package_size.py --app "$temp/$archive"
dest="$temp/解压 测试"
ditto -x -k "$temp/$archive" "$dest"
copy="$dest/$app"
codesign --verify --deep --strict "$copy"
cmp "$src/$exe" "$copy/$exe"
if [[ -d "$src/Contents/Frameworks" ]]; then
  notice="$copy/Contents/Resources/FFmpeg"
  for name in COPYING.LGPLv2.1 LICENSE.md build_ffmpeg_minimal.sh README.txt; do
    test -s "$notice/$name"
  done
  cmp dist/FFmpeg-source.tar.xz.sha256 "$notice/FFmpeg-source.tar.xz.sha256"
  (cd dist && shasum -a 256 -c FFmpeg-source.tar.xz.sha256)
  for lib in avcodec avformat avutil swscale swresample; do
    path="$copy/Contents/Frameworks/lib$lib.dylib"
    test -L "$path" && test -f "$path" || exit 1
  done
  otool -l "$copy/$exe" | awk '/cmd LC_RPATH/{c=1;next} c&&/path /{print $2;c=0}' \
      | grep -Fx '@executable_path/../Frameworks'
  python3 -B scripts/package_size.py --complete "$temp/$complete"
  all="$temp/完整版本"
  ditto -x -k "$temp/$complete" "$all"
  codesign --verify --deep --strict "$all/$app"
  cmp "$src/$exe" "$all/$app/$exe"
  (cd "$all" && shasum -a 256 -c FFmpeg-source.tar.xz.sha256)
  (cd "$temp" && shasum -a 256 "$complete" > "$complete.sha256")
  mv "$temp/$complete" "$temp/$complete.sha256" dist/
  (cd dist && shasum -a 256 -c "$complete.sha256")
fi
python3 -B scripts/check_mcp.py offline --binary "$copy/$exe"
(cd "$temp" && shasum -a 256 "$archive" > "$archive.sha256")
mv "$temp/$archive" "$temp/$archive.sha256" dist/
(cd dist && shasum -a 256 -c "$archive.sha256")
du -sh "dist/$archive" "$src"
python3 -B scripts/package_size.py
