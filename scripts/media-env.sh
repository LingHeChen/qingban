#!/bin/bash
# Source this file from the project root. Use a unique local Qingban installation
# when available. Never guess between different versions of the libraries.
qingban_media_env() {
  local base path
  local -a sources
  if [[ -z ${QB_FFMPEG_DIR:-} ]]; then
    QB_FFMPEG_DIR=var/ffmpeg-compact/install
  fi
  if [[ ! -d $QB_FFMPEG_DIR ]]; then
    echo "请先运行 scripts/prepare_ffmpeg.sh 或设置 QB_FFMPEG_DIR" >&2
    return 1
  fi
  path=$(cd "$QB_FFMPEG_DIR" && pwd -P) || return 1
  export QB_FFMPEG_DIR="$path"
  base=$(dirname "$path")
  if [[ -z ${QB_FFMPEG_SOURCE:-} && -f "$base/source.txt" ]]; then
    path=$(sed -n 's/^FFmpeg source: //p' "$base/source.txt")
    if [[ -f "$path/RELEASE" ]]; then QB_FFMPEG_SOURCE="$path"; fi
  fi
  if [[ -z ${QB_FFMPEG_SOURCE:-} ]]; then
    sources=("$base"/ffmpeg-*/RELEASE)
    if [[ ${#sources[@]} != 1 || ! -f ${sources[0]} ]]; then
      echo "请将 QB_FFMPEG_SOURCE 指向配套的 FFmpeg 源码目录" >&2
      return 1
    fi
    QB_FFMPEG_SOURCE=$(dirname "${sources[0]}")
  fi
  QB_FFMPEG_SOURCE=$(cd "$QB_FFMPEG_SOURCE" && pwd -P) || return 1
  export QB_FFMPEG_SOURCE
  if [[ -z ${QB_FFMPEG_ARCHIVE:-} && -f "$base/archive.txt" ]]; then
    export QB_FFMPEG_ARCHIVE="$(cat "$base/archive.txt")"
  fi
  if [[ -z ${QB_MEDIA_FIXTURES:-} && -d "$(dirname "$QB_FFMPEG_SOURCE")/fixtures" ]]; then
    QB_MEDIA_FIXTURES="$(dirname "$QB_FFMPEG_SOURCE")/fixtures"
  fi
  export QB_MEDIA_FIXTURES="${QB_MEDIA_FIXTURES:-$base/fixtures}"
  if [[ -z ${QB_FFMPEG_BUILDER:-} && -f "$base/build_ffmpeg_minimal.sh" ]]; then
    QB_FFMPEG_BUILDER="$base/build_ffmpeg_minimal.sh"
  fi
  export QB_FFMPEG_BUILDER="${QB_FFMPEG_BUILDER:-scripts/build_ffmpeg_minimal.sh}"
  for path in "$QB_FFMPEG_DIR/lib/libavcodec.dylib" "$QB_FFMPEG_SOURCE/LICENSE.md" \
      "$QB_FFMPEG_SOURCE/COPYING.LGPLv2.1" "$QB_FFMPEG_BUILDER"; do
    if [[ ! -f $path ]]; then
      echo "媒体构建缺少 $path" >&2
      return 1
    fi
  done
}
qingban_media_env
