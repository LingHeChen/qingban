#!/bin/bash
# This script runs only in the tag-protected environment on a fresh hosted Mac.
# Never import the certificate into the user's login keychain.
set -euo pipefail
set +x
umask 077
cd "$(dirname "$0")/../.."
[[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted ]]
: "${MACOS_P12_BASE64:?Missing MACOS_P12_BASE64}" "${MACOS_P12_PASSWORD:?Missing MACOS_P12_PASSWORD}"
: "${MACOS_TEAM_ID:?Missing MACOS_TEAM_ID}" "${RUNNER_TEMP:?}"
[[ $MACOS_TEAM_ID =~ ^[A-Z0-9]{10}$ ]]
case "${1:-}" in
  app) python3 scripts/release/package.py preflight ;;
  dmg) image="dist/$(python3 scripts/release/package.py filename)"; [[ -f $image && ! -L $image ]] ;;
  *) echo "usage: $0 app|dmg" >&2; exit 2 ;;
esac
stage=$(mktemp -d "$RUNNER_TEMP/qb-sign.XXXXXXXX")
chain="$stage/release.keychain-db"
cleanup() {
  security delete-keychain "$chain" 2>/dev/null || true
  rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
pass=$(openssl rand -hex 32)
printf '%s' "$MACOS_P12_BASE64" | /usr/bin/base64 -D > "$stage/app.p12"
unset MACOS_P12_BASE64
security create-keychain -p "$pass" "$chain"
security set-keychain-settings -lut 900 "$chain"
security unlock-keychain -p "$pass" "$chain"
security import "$stage/app.p12" -k "$chain" -P "$MACOS_P12_PASSWORD" -T /usr/bin/codesign >/dev/null
unset MACOS_P12_PASSWORD
rm "$stage/app.p12"
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pass" "$chain" >/dev/null
unset pass
identity=$(security find-identity -v -p codesigning "$chain" | \
  awk -v team="($MACOS_TEAM_ID)" '/"Developer ID Application: / && index($0,team) {print $2}')
if [[ ! $identity =~ ^[0-9A-F]{40}$ ]]; then
  echo "Expected one valid Developer ID Application identity for the release team." >&2
  exit 1
fi
sign() {
  codesign --force --timestamp --keychain "$chain" --sign "$identity" "$@"
}
if [[ $1 == app ]]; then
  app='dist/轻办 GPUI.app'
  for lib in "$app"/Contents/Frameworks/*.dylib; do
    [[ -L $lib ]] || sign --options runtime "$lib"
  done
  sign --options runtime "$app"
  codesign --verify --strict --deep "$app"
else
  sign --identifier local.qingban.gpui.dmg "$image"
  codesign --verify --strict "$image"
fi
