#!/bin/bash
# The release uses a checksum-pinned unmodified upstream tarball. Reuse a
# verified copy for offline builds. Never run configure on unchecked contents.
set -euo pipefail
cd "$(dirname "$0")/.."
version=9.1
sha=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
base="$PWD/var/ffmpeg"
archive="$base/ffmpeg-$version.tar.xz"
out="$PWD/var/ffmpeg-compact"
mkdir -p "$base"
work=$(mktemp -d "$base/.build.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
if [[ ! -f $archive ]]; then
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --retry 4 --max-time 300 "https://ffmpeg.org/releases/ffmpeg-$version.tar.xz" -o "$work/source.tar.xz"
  echo "$sha  $work/source.tar.xz" | shasum -a 256 -c -
  mv "$work/source.tar.xz" "$archive"
fi
echo "$sha  $archive" | shasum -a 256 -c -
builder=scripts/build_ffmpeg_minimal.sh
stamp=$(shasum -a 256 "$builder" | awk '{print $1}')
if [[ -e $out ]]; then
  if [[ -f $out/verified && $(cat "$out/verified") == "$sha $stamp" && -f $out/install/lib/libavcodec.dylib && -f $base/ffmpeg-$version/RELEASE ]]; then
    echo "已构建并校验 FFmpeg $version"
    exit 0
  fi
  echo "已有其他构建 $out，请将原目录移走再运行。" >&2
  exit 1
fi
tar -xf "$archive" -C "$work"
src="$work/ffmpeg-$version"
[[ $(cat "$src/RELEASE") == "$version" ]]
if ! bash "$builder" "$src" "$work/output"; then
  tail -n 40 "$work/output/"*.log || true
  exit 1
fi
if [[ -e "$base/ffmpeg-$version" ]]; then
  mv "$base/ffmpeg-$version" "$work/prior"
fi
mv "$src" "$base/"
printf 'FFmpeg source: %s\n' "$base/ffmpeg-$version" > "$work/output/source.txt"
printf '%s\n' "$archive" > "$work/output/archive.txt"
printf '%s %s\n' "$sha" "$stamp" > "$work/output/verified"
mv "$work/output" "$out"
