#!/usr/bin/env bash
# Run from any directory. Keep the client lock independent from the patched app.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib/preflight.sh
kit=0
watch=0
for arg in "$@"; do
  case "$arg" in
    --kit) kit=1 ;;
    --watch) watch=1 ;;
    *) echo "Usage: ./scripts/demo.sh [--kit] [--watch]" >&2; exit 2 ;;
  esac
done

export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_PROFILE_DEV_STRIP="${CARGO_PROFILE_DEV_STRIP:-none}"
export CARGO_PROFILE_RELEASE_STRIP="${CARGO_PROFILE_RELEASE_STRIP:-none}"
config=$("$PYTHON" scripts/prepare-gpui.py)
# Keep the two launch paths predictable even with a shared CARGO_TARGET_DIR.
unset CARGO_TARGET_DIR
cargo build --locked --bin gpui-pilot --target-dir target >&2
set -- --locked --manifest-path examples/demo-app/Cargo.toml --config "$config" --target-dir examples/demo-app/target
if (( kit )); then
  set -- "$@" --features kit
fi
cargo build "$@" >&2
if (( watch )); then
  exec examples/demo-app/smoke.sh --watch
fi
exec examples/demo-app/smoke.sh
