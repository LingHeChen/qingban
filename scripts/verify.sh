#!/bin/bash
# The default verification never touches the user's desktop profile.
set -eo pipefail
cd "$(dirname "$0")/.."
mkdir -p var
bundle=()
bench=()
features=(--features dev-ui)
engine=mcp
run_large=false
exports=false
pptx=false
for option in "$@"; do
  case "$option" in
    --offline) export CARGO_NET_OFFLINE=true; bench+=(--offline) ;;
    --media)
      source scripts/media-env.sh
      features=(--features dev-ui,media-ffmpeg)
      engine=mcp,media-ffmpeg
      bundle+=(--media)
      bench+=(--media)
      ;;
    --large) run_large=true ;;
    --exports) exports=true ;;
    --pptx) pptx=true ;;
    *) echo "用法  scripts/verify.sh [--offline] [--media] [--large] [--exports] [--pptx]" >&2; exit 2 ;;
  esac
done
# The integration tests use their own per-process temporary directory.
unset QINGBAN_GPUI_PROFILE QINGBAN_GPUI_TRACE QINGBAN_TEST_XLSX QINGBAN_BENCH_PLAN QINGBAN_TEST_NEW_FILE
cargo fmt --all -- --check
rustfmt --edition 2024 --check engine/src/extension/*.rs engine/src/media.rs engine/src/slides/mod.rs engine/src/slides/print.rs
python3 -B scripts/check_dependencies.py
cargo clippy -p qingban-engine --release --locked --features "$engine,analysis" --all-targets --no-deps -- -D warnings
cargo test -p qingban-engine --release --locked --features "$engine,analysis"
cargo check --locked --all-targets
cargo clippy --release --locked "${features[@]}" --all-targets --no-deps -- -D warnings
cargo test --release --locked --no-default-features
cargo test --release --locked "${features[@]}"
source scripts/release-env.sh
source scripts/mac-test-env.sh
mac_test_workspace
scripts/bundle.sh "${bundle[@]}"
python3 -B scripts/check_mcp.py offline
profile=${QB_BUILD_PROFILE:-compact}
shipping=()
if ((${#bundle[@]})); then shipping+=(--features media-ffmpeg); fi
cargo test --profile "$profile" --locked "${shipping[@]}"
if "$run_large"; then
  python3 -B scripts/check_large.py "${bench[@]}" --profile "$profile" --engine --report var/metrics.json
fi
if "$exports"; then
  python3 -B scripts/check_exports.py "${QB_EXPORT_TEST_DIR:-var/native-qa}"
  python3 -B scripts/check_clean.py "${QB_EXPORT_TEST_DIR:-var/native-qa}"
fi
if "$pptx"; then
  python3 -B scripts/check_pptx.py --libreoffice
fi
scripts/archive.sh
echo "验证完成"
