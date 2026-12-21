#!/bin/bash
# Produce the shared x64 Windows libraries on an Ubuntu host with MinGW-w64.
# Use the exact same upstream archive, license and codecs as the macOS bundle.
set -euo pipefail
cd "$(dirname "$0")/.."
out="$PWD/var/windows-media"
mkdir -p var
work=$(mktemp -d "$PWD/var/win-ffmpeg.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
test ! -e "$out" || { echo "Output already exists: $out" >&2; exit 1; }
stage="$work/runtime"
mkdir -p "$stage/FFmpeg" "$work/build"
version=$(sed -n 's/^version=//p' scripts/prepare_ffmpeg.sh)
sha=$(sed -n 's/^sha=//p' scripts/prepare_ffmpeg.sh)
[[ $sha =~ ^[a-f0-9]{64}$ && $version =~ ^[0-9]+\.[0-9]+$ ]]
archive="$stage/FFmpeg/FFmpeg-source.tar.xz"
if [[ -f var/ffmpeg/ffmpeg-$version.tar.xz ]]; then
  cp "var/ffmpeg/ffmpeg-$version.tar.xz" "$archive"
else
  curl -fLsS --proto '=https' --proto-redir '=https' --max-time 300 --retry 4 \
    "https://ffmpeg.org/releases/ffmpeg-$version.tar.xz" -o "$archive"
fi
echo "$sha  FFmpeg-source.tar.xz" > "$archive.sha256"
(cd "$stage/FFmpeg" && sha256sum --check FFmpeg-source.tar.xz.sha256)
tar -xf "$archive" -C "$work"
source_dir="$work/ffmpeg-$version"
test "$(cat "$source_dir/RELEASE")" = "$version"
cp "$source_dir"/{LICENSE.md,COPYING.LGPLv2.1} scripts/build_ffmpeg_windows.sh "$stage/FFmpeg/"
prefix=x86_64-w64-mingw32-
args=(
  --prefix=/qingban --enable-cross-compile --arch=x86_64 --target-os=mingw32
  --cross-prefix="$prefix" --disable-autodetect --disable-everything
  --disable-programs --disable-doc --disable-debug --enable-small --optflags=-Os
  --disable-static --enable-shared --disable-gpl --disable-nonfree --disable-version3
  --disable-network --disable-avdevice --disable-avfilter --disable-x86asm
  --enable-avcodec --enable-avformat --enable-avutil --enable-swscale --enable-swresample
  --disable-pthreads --enable-w32threads --extra-ldflags=-static-libgcc
  --enable-decoder=h264,aac,mp3float,pcm_u8,pcm_s16le,pcm_s24le,pcm_s32le,pcm_f32le,pcm_f64le,pcm_s16be,pcm_s24be,pcm_s32be
  --enable-parser=h264,aac,mpegaudio --enable-demuxer=mov,mp3,wav,aac --enable-protocol=file
)
(
  cd "$work/build"
  "$source_dir/configure" "${args[@]}"
  make -j"$(nproc)" V=0
  make DESTDIR="$work/sysroot" install
) > "$work/build.log" 2>&1 || { tail -60 "$work/build.log"; exit 1; }
sys="$work/sysroot/qingban"
cp "$sys"/bin/*.dll "$stage/"
# Keep the ABI narrow. No codec headers or C runtime cross into Rust.
cat > "$work/exports.def" <<'EOF'
LIBRARY QingbanMedia
EXPORTS
  qb_media_open
  qb_media_close
  qb_media_next
  qb_media_still
  qb_media_video_end
  qb_media_audio
  qb_media_pause
  qb_media_seek
  qb_media_volume
  qb_media_error
EOF
"${prefix}gcc" -std=c11 -Os -shared -static-libgcc -Iengine/native -I"$sys/include" -L"$sys/lib" \
    engine/src/media/preview.c "$work/exports.def" -o "$stage/QingbanMedia.dll" \
    -lavformat -lavcodec -lavutil -lswscale -lswresample -lwinmm
"${prefix}strip" --strip-unneeded "$stage"/*.dll
for file in "$stage"/*.dll; do
  echo "$(basename "$file")"
  "${prefix}objdump" -p "$file" | awk '/DLL Name:/ {print $3}' | while read -r dep; do
    case "${dep,,}" in
      api-ms-win-*.dll|kernel32.dll|msvcrt.dll|ucrtbase.dll|advapi32.dll|ws2_32.dll|bcrypt.dll|ole32.dll|user32.dll|shell32.dll|secur32.dll|winmm.dll|ntdll.dll) ;;
      *) [[ -f "$stage/$dep" ]] || { echo "Missing dependency $dep"; exit 1; } ;;
    esac
  done
done
(cd "$stage" && sha256sum ./*.dll > DLLs.sha256)
mv "$stage" "$out"
