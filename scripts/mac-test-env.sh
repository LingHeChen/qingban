#!/bin/bash
# Source inside a test script or a subshell. Keep ZIPs and reports in dist,
# but never leave a runnable test bundle there after the command finishes.
mac_test_workspace() {
  local base
  base="$(pwd -P)/dist/macos.noindex"
  mkdir -p "$base" || return 1
  [[ ! -L "$base" ]] || return 1
  mac_test_dir=$(mktemp -d "$base/verify.XXXXXXXX") || return 1
  readonly mac_test_dir
  trap cleanup_mac_test_workspace EXIT
  # Archive checks extract to their own folder while still reading the
  # original bundle selected by the caller.
  if [[ ${1:-} != --archive ]]; then
    export QB_MAC_TEST_DIR="$mac_test_dir"
  fi
}

cleanup_mac_test_workspace() {
  local registry=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
  [[ ${mac_test_dir:-} == */dist/macos.noindex/verify.???????? && ! -L $mac_test_dir ]] || return 1
  if [[ -x "$registry" ]]; then
    find -x "$mac_test_dir" -type d -name '轻办.app' -prune -exec "$registry" -u {} \; >/dev/null 2>&1 || true
  fi
  rm -rf "$mac_test_dir"
}
