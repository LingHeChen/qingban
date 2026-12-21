#!/bin/bash
# Base checks for PRs. The release also exercises the media backend.
set -eo pipefail
cd "$(dirname "$0")/.."
engine=analysis,mcp
app=dev-ui
if [[ ${1:-} == --media ]]; then
  source scripts/media-env.sh
  engine+=,media-ffmpeg
  app+=,media-ffmpeg
fi
cargo fmt --all -- --check
python3 scripts/check_dependencies.py
cargo clippy --locked -p qingban-engine --all-targets --features "$engine" --no-deps -- -D warnings
cargo test --locked -p qingban-engine --features "$engine"
cargo clippy --locked --all-targets --features "$app" --no-deps -- -D warnings
cargo test --locked --no-default-features
cargo test --locked --features "$app"
