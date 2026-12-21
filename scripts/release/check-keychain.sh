#!/bin/bash
# Exercise discovery, private key access and cleanup on a fresh hosted Mac.
# Never use a release secret or sign a release artifact in this test.
set -euo pipefail
set +x
umask 077
cd "$(dirname "$0")/../.."
[[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted ]]
[[ -z ${MACOS_P12_BASE64:-} && -z ${MACOS_P12_PASSWORD:-} ]]
source scripts/release/keychain.sh
stage=$(mktemp -d "${RUNNER_TEMP:?}/qb-check.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
trap 'exit 1' INT TERM
/usr/bin/security list-keychains -d user > "$stage/before"
printf 'int main(void) { return 0; }\n' | /usr/bin/clang -x c - -o "$stage/check"
cat > "$stage/test.cfg" <<'EOF'
[req]
distinguished_name=dn
x509_extensions=ext
prompt=no
[dn]
CN=Local Qingban ephemeral test
[ext]
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=critical,codeSigning
EOF
(
  testpw=$(/usr/bin/openssl rand -hex 32)
  export testpw
  /usr/bin/openssl req -newkey rsa:2048 -keyout "$stage/key.pem" -passout env:testpw \
    -x509 -sha256 -days 1 -out "$stage/cert.pem" -config "$stage/test.cfg" >/dev/null 2>&1
  /usr/bin/openssl pkcs12 -export -in "$stage/cert.pem" -inkey "$stage/key.pem" \
    -passin env:testpw -passout env:testpw -out "$stage/test.p12"
  MACOS_P12_BASE64=$(/usr/bin/base64 -i "$stage/test.p12")
  MACOS_P12_PASSWORD=$testpw
  unset testpw
  rm "$stage/key.pem" "$stage/test.p12"
  install_signing_keychain
  # The self-signed identity is intentionally untrusted. Do not add it to
  # the trust store. Real releases always require a valid Developer ID.
  identity=$(/usr/bin/security find-identity -p codesigning "$sign_chain" | \
    awk '/"Local Qingban ephemeral test"/ {print $2; exit}')
  [[ $identity =~ ^[0-9A-F]{40}$ ]]
  /usr/bin/security find-identity -p codesigning | grep -F "$identity" >/dev/null
  sign_with_keychain "$identity" --timestamp=none --options runtime "$stage/check"
  /usr/bin/codesign --verify --strict "$stage/check"
  /usr/bin/codesign -d --extract-certificates="$stage/signer" "$stage/check"
  /usr/bin/openssl x509 -in "$stage/cert.pem" -outform der -out "$stage/test.der"
  cmp "$stage/test.der" "$stage/signer0"
)
/usr/bin/security list-keychains -d user > "$stage/after"
cmp "$stage/before" "$stage/after"
echo 'Verified temporary identity, signature, signing certificate and keychain cleanup.'
