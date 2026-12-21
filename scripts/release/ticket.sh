#!/bin/bash
# The submission can originate here or from a Mac running relay.py.
# Either way, Gatekeeper and stapler validate the exact artifact on this runner.
set -euo pipefail
set +x
cd "$(dirname "$0")/../.."
case "${1:-}" in
  app) submit=dist/signed-app.zip; target='dist/轻办 GPUI.app' ;;
  dmg) submit="dist/$(python3 scripts/release/package.py filename)"; target=$submit ;;
  *) echo "usage: $0 app|dmg" >&2; exit 2 ;;
esac
case "${NOTARY_MODE:-}" in
  hosted)
    : "${APPLE_ID:?Missing APPLE_ID}" "${APPLE_APP_PASSWORD:?Missing APPLE_APP_PASSWORD}" "${MACOS_TEAM_ID:?}"
    xcrun notarytool submit "$submit" --apple-id "$APPLE_ID" --team-id "$MACOS_TEAM_ID" \
      --password "$APPLE_APP_PASSWORD" --wait --timeout 35m --no-progress --output-format json |
      python3 -c 'import sys, json
r=json.load(sys.stdin)
print("Notary submission", r["id"], r["status"])
if r["status"] != "Accepted": sys.exit(1)'
    unset APPLE_ID APPLE_APP_PASSWORD
    attempts=10
    ;;
  relay)
    echo "Waiting for Apple to issue the $1 ticket. Use scripts/release/relay.py for run $GITHUB_RUN_ID."
    attempts=140
    ;;
  *) echo "Select hosted or relay notarization in MACOS_NOTARY_MODE." >&2; exit 1 ;;
esac
for ((n=1; n<=attempts; n++)); do
  if xcrun stapler staple "$target" >"$RUNNER_TEMP/staple-$1.log" 2>&1; then
    xcrun stapler validate "$target"
    exit 0
  fi
  if ((n % 8 == 0)); then echo "Waiting on Apple's $1 ticket ($n/$attempts)"; fi
  sleep 15
done
cat "$RUNNER_TEMP/staple-$1.log" >&2
echo "No valid Apple ticket for $target. Publication stopped." >&2
exit 1
