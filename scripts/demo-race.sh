#!/usr/bin/env bash
# Reproduce the UI-shift race condition:
#   Act 1: naive coordinate clicker clicks stale screen coords -> hits Delete all.
#   Act 2: GPUI Pilot rejects the stale ref, re-observes, clicks Archive, verifies Archived: 3.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "$(uname -s)" != Darwin ]]; then
  echo "The race demo needs a macOS desktop." >&2
  exit 1
fi

run_act1=1
run_act2=1
mode=""
for arg in "$@"; do
  case "$arg" in
    --act1-only)
      [[ -z "$mode" || "$mode" == act1 ]] || { echo "Usage: ./scripts/demo-race.sh [--act1-only | --act2-only]" >&2; exit 2; }
      mode="act1"
      run_act1=1
      run_act2=0
      ;;
    --act2-only)
      [[ -z "$mode" || "$mode" == act2 ]] || { echo "Usage: ./scripts/demo-race.sh [--act1-only | --act2-only]" >&2; exit 2; }
      mode="act2"
      run_act1=0
      run_act2=1
      ;;
    *)
      echo "Usage: ./scripts/demo-race.sh [--act1-only | --act2-only]" >&2
      exit 2
      ;;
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
cargo build --locked --manifest-path examples/demo-app/Cargo.toml --config "$config" --target-dir examples/demo-app/target >&2

PILOT_BIN="$PWD/target/debug/gpui-pilot"
DEMO_BIN="$PWD/examples/demo-app/target/debug/gpui-pilot-demo"

RED=$'\033[31m'
GREEN=$'\033[32m'
BOLD=$'\033[1m'
RESET=$'\033[0m'

umask 077
mkdir -p "$PWD/target/pilot-runs"
OUT_DIR=$(mktemp -d "$PWD/target/pilot-runs/race.XXXXXX")
TMP_DIR=$(mktemp -d /tmp/gpui-pilot-race.XXXXXX)
SOCK="$TMP_DIR/race.sock"
APP_LOG="$TMP_DIR/demo-race.log"
FOLLOW_LOG="$TMP_DIR/follow.jsonl"
DEMO_PID=""
FOLLOW_PID=""

cleanup() {
  for pid in "$FOLLOW_PID" "$DEMO_PID"; do
    if [[ -n "$pid" ]]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

pilot() {
  "$PILOT_BIN" --socket "$SOCK" --method pilot --out "$OUT_DIR" "$@"
}

echo "Race demo output: $OUT_DIR" >&2
# Launch visibly (NO --background) so Act 1 can click real screen coordinates.
"$DEMO_BIN" --scenario race --socket "$SOCK" >"$APP_LOG" 2>&1 &
DEMO_PID=$!

for _ in $(seq 1 100); do
  if [[ -S "$SOCK" ]] && grep -q '^RACE_WINDOW_ORIGIN:' "$APP_LOG" 2>/dev/null; then
    break
  fi
  if ! kill -0 "$DEMO_PID" 2>/dev/null; then
    echo "error: demo-app exited before creating socket" >&2
    cat "$APP_LOG" >&2 || true
    exit 1
  fi
  sleep 0.1
done
if [[ ! -S "$SOCK" ]]; then
  echo "error: timed out waiting for socket $SOCK" >&2
  cat "$APP_LOG" >&2 || true
  exit 1
fi
if ! grep -q '^RACE_WINDOW_ORIGIN:' "$APP_LOG" 2>/dev/null; then
  echo "error: timed out waiting for RACE_WINDOW_ORIGIN in $APP_LOG" >&2
  cat "$APP_LOG" >&2 || true
  exit 1
fi

"$PILOT_BIN" --socket "$SOCK" --method pilot --out "$OUT_DIR" --follow >"$FOLLOW_LOG" 2>&1 &
FOLLOW_PID=$!
for _ in $(seq 1 100); do
  [[ -s "$OUT_DIR/timeline.jsonl" ]] && break
  kill -0 "$FOLLOW_PID"
  sleep 0.05
done
[[ -s "$OUT_DIR/timeline.jsonl" ]] || { echo "error: no initial timeline event" >&2; exit 1; }

wait_for_origin() {
  python3 - "$APP_LOG" <<'PY'
import sys
origin = None
with open(sys.argv[1], "r", encoding="utf-8", errors="replace") as f:
    for line in f:
        if line.startswith("RACE_WINDOW_ORIGIN:"):
            raw = line.split(":", 1)[1].strip()
            parts = raw.split(",")
            origin = (float(parts[0]), float(parts[1]))
if origin is None:
    raise SystemExit("RACE_WINDOW_ORIGIN not found")
print(f"{origin[0]},{origin[1]}")
PY
}

assert_reset_state() {
  local snap
  snap="$(pilot snapshot --json)"
  python3 - "$snap" <<'PY'
import json, sys
nodes = json.loads(sys.argv[1]).get("nodes", [])
by_id = {n.get("id"): n for n in nodes}
assert "sync-banner" not in by_id, f"sync-banner should be hidden: {by_id.get('sync-banner')}"
status = by_id.get("status-label", {})
text = (status.get("name", "") + " " + status.get("value", "")).strip()
assert "Tasks: 12" in text and "Archived: 0" in text, f"unexpected status after reset: {status}"
print(f"  state: {text}")
PY
}

if (( run_act1 )); then
  echo "${BOLD}[race] Act 1: naive coordinate clicker${RESET}"
  assert_reset_state
  pilot click --id sync-btn >/dev/null
  SNAP_BEFORE="$(pilot snapshot --json)"
  ORIGIN="$(wait_for_origin)"
  COORDS="$(python3 - "$SNAP_BEFORE" "$ORIGIN" <<'PY'
import json, sys
nodes = json.loads(sys.argv[1]).get("nodes", [])
by_id = {n.get("id"): n for n in nodes}
assert "sync-banner" not in by_id, "sync-banner appeared before snapshot"
arch = by_id.get("archive-btn")
assert arch is not None, "archive-btn missing"
bx, by, bw, bh = arch["bounds"]
wx, wy = map(float, sys.argv[2].split(","))
cx = bx + bw / 2.0
cy = by + bh / 2.0
sx = wx + cx
sy = wy + cy
print(f"{sx:.2f} {sy:.2f} {cx:.2f} {cy:.2f}")
PY
)"
  read -r SCREEN_X SCREEN_Y LOCAL_CX LOCAL_CY <<<"$COORDS"
  echo "  saw archive-btn center local=($LOCAL_CX, $LOCAL_CY) origin=($ORIGIN) -> screen=($SCREEN_X, $SCREEN_Y)"
  echo "  sleeping 1.5s (simulated agent thinking time while Sync completes)..."
  sleep 1.5

  if ! python3 scripts/naive_click.py "$SCREEN_X" "$SCREEN_Y"; then
    echo "${RED}Act 1 FAILED: naive_click.py could not post mouse event (see message above).${RESET}" >&2
    exit 1
  fi

  sleep 0.2
  SNAP_AFTER="$(pilot snapshot --json)"
  python3 - "$SNAP_AFTER" "$LOCAL_CX" "$LOCAL_CY" <<'PY'
import json, sys
nodes = json.loads(sys.argv[1]).get("nodes", [])
by_id = {n.get("id"): n for n in nodes}
assert "sync-banner" in by_id, "sync-banner did not appear after 1.5s"
delete_btn = by_id.get("delete-all-btn")
assert delete_btn is not None, "delete-all-btn missing"
dx, dy, dw, dh = delete_btn["bounds"]
dcx, dcy = dx + dw / 2.0, dy + dh / 2.0
orig_cx, orig_cy = float(sys.argv[2]), float(sys.argv[3])
assert abs(dcx - orig_cx) < 0.5 and abs(dcy - orig_cy) < 0.5, (
    f"geometry mismatch: delete-all-btn center ({dcx:.2f},{dcy:.2f}) != "
    f"previous archive-btn center ({orig_cx:.2f},{orig_cy:.2f})"
)
status = by_id.get("status-label", {})
text = (status.get("name", "") + " " + status.get("value", "")).strip()
assert "Tasks: 0" in text, f"expected naive click to hit delete-all-btn (Tasks: 0), got: {status}"
print(f"  verified shift: delete-all-btn center=({dcx:.2f}, {dcy:.2f}) matches stale archive-btn center")
print(f"  status: {text}")
PY
  echo "${RED}Act 1: naive clicker hit delete-all-btn -> Tasks: 0 (DATA LOST)${RESET}"
  # Optional pause so screen recordings can show each result (default: none).
  sleep "${RACE_HOLD:-0}"
fi

if (( run_act1 && run_act2 )); then
  echo "${BOLD}[race] Resetting between Act 1 and Act 2${RESET}"
  pilot click --id reset-btn >/dev/null
  pilot wait-for --id sync-banner --state hidden --timeout 5 >/dev/null
  assert_reset_state
fi

if (( run_act2 )); then
  echo "${BOLD}[race] Act 2: GPUI Pilot guarded action${RESET}"
  assert_reset_state
  pilot click --id sync-btn >/dev/null

  python3 -u - "$PILOT_BIN" "$SOCK" "$OUT_DIR" "$RED" "$GREEN" "$RESET" <<'PY'
import json, os, subprocess, sys, time

hold = float(os.environ.get("RACE_HOLD", "0") or 0)

pilot_bin, sock, out_dir, red, green, reset = sys.argv[1:7]

proc = subprocess.Popen(
    [pilot_bin, "--socket", sock, "--method", "pilot", "--out", out_dir, "shell"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
    text=True,
    bufsize=1,
)

def send(obj):
    assert proc.stdin is not None and proc.stdout is not None
    proc.stdin.write(json.dumps(obj) + "\n")
    proc.stdin.flush()
    line = proc.stdout.readline()
    if not line:
        stderr = proc.stderr.read() if proc.stderr else ""
        raise RuntimeError(f"shell exited unexpectedly (stderr={stderr})")
    return json.loads(line)

try:
    snap1 = send({"op": "snapshot"})
    assert snap1.get("ok") is True, f"snapshot failed: {snap1}"
    nodes1 = {n.get("id"): n for n in snap1.get("nodes", [])}
    assert "sync-banner" not in nodes1, "sync-banner appeared before snapshot"
    arch1 = nodes1.get("archive-btn")
    assert arch1 is not None, "archive-btn missing in initial snapshot"
    stale_ref = arch1["ref"]
    bx, by, bw, bh = arch1["bounds"]
    orig_center = (bx + bw / 2.0, by + bh / 2.0)
    print(f"  captured stale ref={stale_ref} center=({orig_center[0]:.2f}, {orig_center[1]:.2f})")
    print("  sleeping 1.5s (simulated agent thinking time while Sync completes)...")
    time.sleep(1.5)

    rejected = send({"op": "click", "target": stale_ref})
    assert rejected.get("ok") is False, f"expected stale ref click to be rejected: {rejected}"
    assert rejected.get("code") == "stale_ref", f"expected code=stale_ref, got: {rejected}"
    msg = rejected.get("error", "")
    print(f"{red}REJECTED: Window, focus or control changed. Observe again.{reset} (code={rejected.get('code')}, msg={msg})")
    time.sleep(hold / 2)

    snap2 = send({"op": "snapshot"})
    assert snap2.get("ok") is True, f"re-observe failed: {snap2}"
    nodes2 = {n.get("id"): n for n in snap2.get("nodes", [])}
    assert "sync-banner" in nodes2, "sync-banner missing after 1.5s"
    del2 = nodes2.get("delete-all-btn")
    assert del2 is not None, "delete-all-btn missing after re-observe"
    dx, dy, dw, dh = del2["bounds"]
    del_center = (dx + dw / 2.0, dy + dh / 2.0)
    assert abs(del_center[0] - orig_center[0]) < 0.5 and abs(del_center[1] - orig_center[1]) < 0.5, (
        f"geometry mismatch: delete-all-btn center {del_center} != previous archive-btn center {orig_center}"
    )
    print(f"  verified shift: delete-all-btn center=({del_center[0]:.2f}, {del_center[1]:.2f}) matches stale archive-btn center")

    clicked = send({
        "op": "click",
        "target": {"id": "archive-btn"},
        "expect": {"target": {"id": "status-label", "contains": "Archived: 3"}},
    })
    assert clicked.get("ok") is True, f"fresh click failed: {clicked}"
    assert clicked.get("verified") is not None, f"inline expect did not verify: {clicked}"
    print(f"{green}✓ Act 2: GPUI Pilot re-observed, clicked archive-btn, verified Archived: 3{reset}")
finally:
    if proc.stdin:
        try:
            proc.stdin.write(json.dumps({"op": "quit"}) + "\n")
            proc.stdin.flush()
            proc.stdin.close()
        except BrokenPipeError:
            pass
    proc.wait(timeout=5)
PY
  sleep "${RACE_HOLD:-0}"

  echo "${BOLD}[race] Verifying timeline rejected entry${RESET}"
  kill -0 "$FOLLOW_PID"
  python3 - "$OUT_DIR" <<'PY'
import json, pathlib, sys, time

out = pathlib.Path(sys.argv[1])
jsonl = out / "timeline.jsonl"
md = out / "timeline.md"
html = out / "timeline.html"

found = None
deadline = time.time() + 2.0
while time.time() < deadline:
    events = [json.loads(line) for line in jsonl.read_text().splitlines() if line.strip()]
    for ev in events:
        data = ev.get("data", {})
        if (
            ev.get("source") == "pilot"
            and data.get("rejected") is True
            and data.get("reason") == "stale_ref"
            and data.get("target") == "archive-btn"
        ):
            found = ev
            break
    if found is not None:
        break
    time.sleep(0.05)

assert found is not None, f"no rejected stale_ref pilot event for archive-btn in {jsonl}"
md_text = md.read_text()
html_text = html.read_text()
assert "REJECTED (stale_ref)" in md_text, f"timeline.md missing REJECTED (stale_ref)"
assert 'class="pilot rejected"' in html_text, f"timeline.html missing rejected CSS class"
assert "REJECTED (stale_ref)" in html_text, f"timeline.html missing REJECTED (stale_ref)"
for line in md_text.splitlines():
    if "REJECTED (stale_ref)" in line:
        print(f"  timeline.md: {line}")
PY
fi

echo "${GREEN}[race] PASS${RESET}"
echo "Timeline: $OUT_DIR/timeline.html"
