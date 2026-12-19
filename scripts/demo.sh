#!/usr/bin/env bash
# Run from any directory. Keep the client lock independent from the patched app.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != Darwin ]]; then
  echo "The demo needs a macOS desktop. The standalone Unix client builds with cargo build --locked." >&2
  exit 1
fi
kit=0
watch=0
for arg in "$@"; do
  case "$arg" in
    --kit) kit=1 ;;
    --watch) watch=1 ;;
    *) echo "Usage: ./scripts/demo.sh [--kit] [--watch]" >&2; exit 2 ;;
  esac
done

if [[ -z "${RUSTUP_TOOLCHAIN:-}" ]] && command -v rustup >/dev/null && rustup which --toolchain 1.100.0 rustc >/dev/null 2>&1; then
  export RUSTUP_TOOLCHAIN=1.100.0
fi
if ! rustc --version | python3 -c 'import sys; sys.exit(tuple(map(int,sys.stdin.read().split()[1].split(".")[:2])) < (1,100))'; then
  echo "Use Rust 1.100.0 or newer for GPUI. Try rustup toolchain install 1.100.0 --profile minimal" >&2
  exit 1
fi
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_PROFILE_DEV_STRIP="${CARGO_PROFILE_DEV_STRIP:-none}"
export CARGO_PROFILE_RELEASE_STRIP="${CARGO_PROFILE_RELEASE_STRIP:-none}"
config=$(python3 scripts/prepare-gpui.py)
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
