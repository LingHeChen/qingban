#!/bin/bash
# Source from the project root before invoking Cargo for compact artifacts.
# Use encoded flags so a checkout under a path containing spaces works too.
qingban_release_env() {
  local root registry prefix
  if [[ ${QB_BUILD_PROFILE:-compact} != compact ]]; then return; fi
  if [[ $(uname -s) == Darwin && $PATH != "$PWD/scripts/metal:"* ]]; then
    export PATH="$PWD/scripts/metal:$PATH"
  fi
  if [[ -n ${CARGO_ENCODED_RUSTFLAGS:-} || -n ${RUSTFLAGS:-} || -z ${HOME:-} ]]; then return; fi
  CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build"
  # rustc tries the last matching rule first. Shorten common registry paths.
  for root in "${CARGO_HOME:-$HOME/.cargo}/registry/src/"*; do
    [[ -d $root ]] || continue
    registry=$(cd "$root" && pwd -P)
    CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"--remap-path-prefix=$registry=/cargo"
    # rustc's remapping doesn't cover Luau's C++ __FILE__ strings. The
    # vendored builder splits LUAU_CXXFLAGS on whitespace, even inside quotes.
    if [[ $(uname -s) == Darwin ]]; then
      prefix=$registry
      while [[ $prefix == *[[:space:]]* ]]; do prefix=${prefix%/*}; done
      if [[ -n $prefix ]]; then
        export LUAU_CXXFLAGS="${LUAU_CXXFLAGS:+$LUAU_CXXFLAGS }-ffile-prefix-map=$prefix=/cargo"
      fi
    fi
  done
  export CARGO_ENCODED_RUSTFLAGS QB_DEFAULT_REMAP=1
}
qingban_release_env
