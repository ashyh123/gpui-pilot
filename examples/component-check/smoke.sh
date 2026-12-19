#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

if [[ "$(uname -s)" != Darwin ]]; then
  echo "error: component-check smoke test requires macOS" >&2
  exit 1
fi

if [[ -z "${RUSTUP_TOOLCHAIN:-}" ]] && command -v rustup >/dev/null && rustup which --toolchain 1.100.0 rustc >/dev/null 2>&1; then
  export RUSTUP_TOOLCHAIN=1.100.0
fi
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_PROFILE_DEV_STRIP="${CARGO_PROFILE_DEV_STRIP:-none}"
export CARGO_PROFILE_RELEASE_STRIP="${CARGO_PROFILE_RELEASE_STRIP:-none}"
unset CARGO_TARGET_DIR

CONFIG="$(python3 "$REPO_ROOT/scripts/prepare-gpui.py")"
PILOT_BIN="${PILOT_BIN:-$REPO_ROOT/target/debug/gpui-pilot}"
APP_BIN="${APP_BIN:-$SCRIPT_DIR/target/debug/gpui-pilot-component-check}"

if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  cargo build --locked --manifest-path "$REPO_ROOT/Cargo.toml" --bin gpui-pilot --target-dir "$REPO_ROOT/target" >&2
  cargo build --manifest-path "$SCRIPT_DIR/Cargo.toml" --config "$CONFIG" --target-dir "$SCRIPT_DIR/target" >&2
fi

if [[ ! -x "$PILOT_BIN" ]]; then
  echo "error: PILOT_BIN not executable: $PILOT_BIN" >&2
  exit 1
fi
if [[ ! -x "$APP_BIN" ]]; then
  echo "error: APP_BIN not executable: $APP_BIN" >&2
  exit 1
fi

umask 077
mkdir -p "$REPO_ROOT/target/pilot-runs"
OUT_DIR="$(mktemp -d "$REPO_ROOT/target/pilot-runs/component-check.XXXXXX")"
TMP_DIR="$(mktemp -d /tmp/gpui-pilot-component.XXXXXX)"
SOCK="$TMP_DIR/app.sock"
APP_PID=""

cleanup() {
  if [[ -n "$APP_PID" ]]; then
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

pilot() {
  "$PILOT_BIN" --socket "$SOCK" --method pilot --out "$OUT_DIR" "$@"
}

echo "Pilot results: $OUT_DIR" >&2
"$APP_BIN" --background --socket "$SOCK" >"$TMP_DIR/app.log" 2>&1 &
APP_PID=$!

for _ in $(seq 1 100); do
  if [[ -S "$SOCK" ]]; then
    break
  fi
  if ! kill -0 "$APP_PID" 2>/dev/null; then
    echo "error: component-check exited before creating socket" >&2
    cat "$TMP_DIR/app.log" >&2 || true
    exit 1
  fi
  sleep 0.1
done
if [[ ! -S "$SOCK" ]]; then
  echo "error: timed out waiting for socket $SOCK" >&2
  cat "$TMP_DIR/app.log" >&2 || true
  exit 1
fi

echo "[component-check] 1/5 snapshot (initial)"
SNAP_INIT="$(pilot snapshot)"
echo "$SNAP_INIT"
if ! grep -q "#open-dialog-btn" <<<"$SNAP_INIT"; then
  echo "error: initial snapshot missing #open-dialog-btn" >&2
  exit 1
fi

echo "[component-check] 2/5 click Open Dialog"
pilot click --id open-dialog-btn
pilot wait-for --role Dialog --state visible
SNAP_DIALOG="$(pilot snapshot)"
echo "$SNAP_DIALOG"

echo "[component-check] 3/5 type into Input"
pilot click --role TextInput --name Note
pilot type "hello gpui-component"

echo "[component-check] 4/5 verify typed value and wait-for"
SNAP_AFTER_TYPE="$(pilot snapshot --json)"
python3 - "$SNAP_AFTER_TYPE" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
matches = [n for n in data.get("nodes", []) if n.get("role") == "TextInput"]
assert len(matches) == 1, f"expected 1 TextInput, got {matches}"
assert matches[0].get("value") == "hello gpui-component", f"unexpected TextInput value: {matches[0]}"
print(f"  verified: TextInput id={matches[0].get('id')!r} value={matches[0].get('value')!r}")
PY
# Note: `wait-for --contains` currently checks `name` only (src/protocol.rs:325-336),
# so confirm wait-for against the dialog TextInput node here and against the submitted label in step 5.
pilot wait-for --role TextInput --name Note --state visible

echo "[component-check] 5/5 close Dialog (Confirm)"
pilot click --id dialog-confirm
pilot wait-for --role Dialog --state hidden
pilot wait-for --contains "Submitted: hello gpui-component" --state visible
SNAP_AFTER_CLOSE="$(pilot snapshot)"
echo "$SNAP_AFTER_CLOSE"

echo "[component-check] app.log:"
cat "$TMP_DIR/app.log" >&2 || true
echo "[component-check] PASS"
