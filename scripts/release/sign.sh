#!/bin/bash
# This script runs only in the tag-protected environment on a fresh hosted Mac.
# Never import the certificate into the user's login keychain.
set -Eeuo pipefail
trap 'echo "::error::Signing failed at ${BASH_SOURCE[0]##*/} line $LINENO" >&2' ERR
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
source scripts/release/keychain.sh
install_signing_keychain
signing_step 'Resolve the valid Developer ID Application for the expected team'
identity=$(/usr/bin/security find-identity -v -p codesigning "$sign_chain" | \
  awk -v team="($MACOS_TEAM_ID)" '/"Developer ID Application: / && index($0,team) {print $2}')
if [[ ! $identity =~ ^[0-9A-F]{40}$ ]]; then
  echo "Expected one valid Developer ID Application identity for the release team." >&2
  exit 1
fi
signing_step 'Verify identity visibility in the default search list'
/usr/bin/security find-identity -v -p codesigning | grep -F "$identity" >/dev/null
sign() {
  signing_step "Timestamp and sign ${!#}"
  sign_with_keychain "$identity" --timestamp "$@"
}
if [[ $1 == app ]]; then
  app='dist/轻办 GPUI.app'
  for lib in "$app"/Contents/Frameworks/*.dylib; do
    [[ -L $lib ]] || sign --options runtime "$lib"
  done
  sign --options runtime "$app"
  signing_step 'Verify signature'
  /usr/bin/codesign --verify --strict --deep "$app"
else
  sign --identifier local.qingban.gpui.dmg "$image"
  signing_step 'Verify signature'
  /usr/bin/codesign --verify --strict "$image"
fi
