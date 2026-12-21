#!/bin/bash
# Based on the Qingban 0.5.0 macOS build. Build a known local FFmpeg source tree; no downloads, global install or GPL dependencies.
set -euo pipefail
SOURCE="${1:?Usage: bash scripts/build_ffmpeg_minimal.sh /path/to/ffmpeg-source /path/to/new-output}"
OUT="${2:?Specify a new output directory}"
[[ "$(uname -s)" == Darwin && "$(uname -m)" == arm64 ]] || { echo 'macOS arm64 only'; exit 1; }
[[ -f "$SOURCE/configure" && ! -e "$OUT" ]] || { echo 'Source missing or output already exists'; exit 1; }
SOURCE="$(cd "$SOURCE" && pwd -P)"
SCRIPT="$(cd "$(dirname "$0")" && pwd -P)/$(basename "$0")"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
mkdir "$OUT/build"
cd "$OUT/build"
export MACOSX_DEPLOYMENT_TARGET=13.0
args=(
  --prefix=/qingban --arch=aarch64 --target-os=darwin --cc=clang
  '--install-name-dir=@rpath' --disable-autodetect --disable-everything
  --disable-programs --disable-doc --disable-debug --enable-small --optflags=-Oz --enable-lto=thin
  --disable-static --enable-shared --enable-pic --disable-gpl --disable-nonfree --disable-version3
  --disable-network --disable-avdevice --disable-avfilter --disable-audiotoolbox --disable-videotoolbox
  --enable-avcodec --enable-avformat --enable-avutil --enable-swscale --enable-swresample --enable-pthreads
  --enable-decoder=h264,aac,mp3float,pcm_u8,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le,pcm_f64le,pcm_s16be,pcm_s24be,pcm_s32be
  --enable-parser=h264,aac,mpegaudio --enable-demuxer=mov,mp3,wav,aac --enable-protocol=file
  '--extra-cflags=-mmacosx-version-min=13.0' '--extra-ldflags=-mmacosx-version-min=13.0 -Wl,-dead_strip'
)
printf '%q ' "$SOURCE/configure" "${args[@]}" > "$OUT/configure-command.txt"
printf '\n' >> "$OUT/configure-command.txt"
"$SOURCE/configure" "${args[@]}" > "$OUT/configure.log" 2>&1
make -j6 > "$OUT/build.log" 2>&1
# Keep the user name and source directory out of ffmpeg_configuration().
# DESTDIR is local to the build, nothing gets installed in /qingban.
make DESTDIR="$OUT/stage" install > "$OUT/install.log" 2>&1
mv "$OUT/stage/qingban" "$OUT/install"
find "$OUT/install/lib" -type f -name '*.dylib' -exec strip -S -x {} \;
find "$OUT/install/lib" -type f -name '*.dylib' -exec codesign --force --sign - --timestamp=none {} \;
cp "$SOURCE/COPYING.LGPLv2.1" "$SOURCE/LICENSE.md" "$OUT/"
cp "$SCRIPT" "$OUT/build_ffmpeg_minimal.sh"
printf 'FFmpeg source: %s\n' "$SOURCE" > "$OUT/source.txt"
echo "QB_FFMPEG_DIR=$OUT/install"
