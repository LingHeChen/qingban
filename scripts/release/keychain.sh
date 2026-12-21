#!/bin/bash
# Sourced only on an ephemeral hosted Mac. Keep the existing search list in
# order, with this job's keychain first, then restore it even on errors.
signing_step() {
  printf '[sign] %s\n' "$1"
}

clear_signing_keychain() {
  if [[ ${search_changed:-0} == 1 ]]; then
    /usr/bin/security list-keychains -d user -s ${saved_chains[@]+"${saved_chains[@]}"} || true
  fi
  /usr/bin/security delete-keychain "$sign_chain" 2>/dev/null || true
  rm -rf "$sign_dir"
}

install_signing_keychain() {
  set +x
  [[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted ]]
  : "${MACOS_P12_BASE64:?Missing certificate}" "${MACOS_P12_PASSWORD:?Missing passphrase}" "${RUNNER_TEMP:?}"
  local p12="$MACOS_P12_BASE64" password="$MACOS_P12_PASSWORD" key_pass path
  unset MACOS_P12_BASE64 MACOS_P12_PASSWORD
  umask 077
  sign_dir=$(mktemp -d "$RUNNER_TEMP/qb-sign.XXXXXXXX")
  sign_dir=$(cd "$sign_dir" && pwd -P)
  sign_chain="$sign_dir/release.keychain-db"
  trap clear_signing_keychain EXIT
  trap 'exit 1' INT TERM
  signing_step 'Prepare temporary keychain'
  /usr/bin/security list-keychains -d user > "$sign_dir/search-list"
  saved_chains=()
  while read -r path; do
    path=${path#\"}
    path=${path%\"}
    if [[ -n $path ]]; then saved_chains+=("$path"); fi
  done < "$sign_dir/search-list"
  key_pass=$(/usr/bin/openssl rand -hex 32)
  /usr/bin/security create-keychain -p "$key_pass" "$sign_chain"
  /usr/bin/security set-keychain-settings -lut 900 "$sign_chain"
  /usr/bin/security unlock-keychain -p "$key_pass" "$sign_chain"
  signing_step 'Register keychain in the signing search list'
  search_changed=1
  /usr/bin/security list-keychains -d user -s "$sign_chain" ${saved_chains[@]+"${saved_chains[@]}"}
  /usr/bin/security list-keychains -d user | grep -F "$sign_chain" >/dev/null
  signing_step 'Import PKCS#12 identity for codesign'
  printf '%s' "$p12" | /usr/bin/base64 -D > "$sign_dir/app.p12"
  unset p12
  /usr/bin/security import "$sign_dir/app.p12" -f pkcs12 -k "$sign_chain" -P "$password" -T /usr/bin/codesign >/dev/null
  unset password
  rm "$sign_dir/app.p12"
  signing_step 'Set signing key access'
  /usr/bin/security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$key_pass" "$sign_chain" >/dev/null
  /usr/bin/security unlock-keychain -p "$key_pass" "$sign_chain"
  unset key_pass
}

sign_with_keychain() {
  local fingerprint=$1
  shift
  [[ $fingerprint =~ ^[0-9A-F]{40}$ ]]
  # Use the same discovery path as find-identity. Restrict selection to the
  # exact fingerprint from this job, never a display name or a default key.
  /usr/bin/codesign --force --sign "$fingerprint" "$@"
}
