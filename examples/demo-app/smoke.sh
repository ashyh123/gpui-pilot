#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

PILOT_BIN="${PILOT_BIN:-$REPO_ROOT/target/debug/gpui-pilot}"
DEMO_BIN="${DEMO_BIN:-$SCRIPT_DIR/target/debug/gpui-pilot-demo}"

if [[ ! -x "$PILOT_BIN" ]]; then
  echo "error: PILOT_BIN not executable: $PILOT_BIN" >&2
  exit 1
fi
if [[ ! -x "$DEMO_BIN" ]]; then
  echo "error: DEMO_BIN not executable: $DEMO_BIN" >&2
  exit 1
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/gpui-pilot-demo-smoke.XXXXXX")"
SOCK="$TMP_DIR/demo.sock"
OUT_DIR="$TMP_DIR/out"
mkdir -p "$OUT_DIR"

DEMO_PID=""
cleanup() {
  if [[ -n "$DEMO_PID" ]] && kill -0 "$DEMO_PID" 2>/dev/null; then
    kill "$DEMO_PID" 2>/dev/null || true
    wait "$DEMO_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

pilot() {
  "$PILOT_BIN" --socket "$SOCK" --method pilot --out "$OUT_DIR" "$@"
}

echo "[smoke] Starting demo-app in background..."
"$DEMO_BIN" --background --socket "$SOCK" >"$TMP_DIR/demo.log" 2>&1 &
DEMO_PID=$!

for _ in $(seq 1 100); do
  if [[ -S "$SOCK" ]]; then
    break
  fi
  if ! kill -0 "$DEMO_PID" 2>/dev/null; then
    echo "error: demo-app exited before creating socket" >&2
    cat "$TMP_DIR/demo.log" >&2 || true
    exit 1
  fi
  sleep 0.1
done
if [[ ! -S "$SOCK" ]]; then
  echo "error: timed out waiting for socket $SOCK" >&2
  cat "$TMP_DIR/demo.log" >&2 || true
  exit 1
fi

echo "[smoke] 1/7 doctor"
pilot doctor

echo "[smoke] 2/7 snapshot"
SNAP="$(pilot snapshot)"
echo "$SNAP"
for id in inc-btn dec-btn new-task-input open-inspector-btn; do
  if ! grep -q "#${id}" <<<"$SNAP"; then
    echo "error: snapshot missing #${id}" >&2
    exit 1
  fi
done

echo "[smoke] 3/7 counter increment"
pilot click --id inc-btn
SNAP_AFTER_INC="$(pilot snapshot --json)"
python3 - "$SNAP_AFTER_INC" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
nodes = data.get("nodes", [])
by_id = {n.get("id"): n for n in nodes}
dec = by_id.get("dec-btn")
assert dec is not None, "dec-btn missing"
assert not dec.get("disabled", False), f"dec-btn should be enabled after increment: {dec}"
lbl = by_id.get("count-label")
assert lbl is not None and "1" in (lbl.get("name", "") + lbl.get("value", "")), f"count-label not updated: {lbl}"
print("  verified: count=1, dec-btn enabled")
PY

echo "[smoke] 4/7 text input + enter"
pilot click --id new-task-input
pilot type "Ship gpui-pilot"
pilot press enter
pilot wait-for --contains "Ship gpui-pilot" --state visible

echo "[smoke] 5/7 hover-reveal delete + confirmation prompt"
pilot hover --id task-card-1
pilot wait-for --id delete-task-1 --state visible
pilot click --id delete-task-1
pilot wait-for --id gpui-pilot-prompt --state visible
pilot click --role Button --name "Delete"
pilot wait-for --id gpui-pilot-prompt --state hidden
pilot wait-for --contains "Audit accessibility" --state hidden

echo "[smoke] 6/7 multi-window + cmd-w close"
pilot click --id open-inspector-btn
sleep 0.2
WINS_JSON="$(pilot windows --json)"
INSPECTOR_ID="$(python3 - "$WINS_JSON" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
wins = data if isinstance(data, list) else data.get("windows", [])
assert len(wins) == 2, f"expected 2 windows, got {len(wins)}: {wins}"
secondary = [w for w in wins if w.get("kind") != "primary"]
target = secondary[0] if secondary else wins[-1]
print(target["window"])
PY
)"
echo "  inspector window id: $INSPECTOR_ID"
pilot --window "$INSPECTOR_ID" wait-for --id inspector-window --state visible
pilot --window "$INSPECTOR_ID" press cmd-w
sleep 0.2
WINS_AFTER="$(pilot windows --json)"
python3 - "$WINS_AFTER" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
wins = data if isinstance(data, list) else data.get("windows", [])
assert len(wins) == 1, f"expected 1 window after cmd-w, got {len(wins)}: {wins}"
print("  verified: inspector closed cleanly (1 window remaining)")
PY

echo "[smoke] 7/7 screenshot"
SHOT_JSON="$(pilot screenshot --json)"
python3 - "$SHOT_JSON" "$OUT_DIR" <<'PY'
import json, os, sys
data = json.loads(sys.argv[1])
out_dir = sys.argv[2]
raw = data.get("path") or data.get("screenshot") or data.get("file")
assert raw, f"screenshot field missing: {data}"
path = raw if os.path.isabs(raw) else os.path.join(out_dir, raw)
assert os.path.isfile(path), f"screenshot file missing: {path} (data={data})"
size = os.path.getsize(path)
assert size > 0, f"screenshot file empty: {path}"
with open(path, "rb") as f:
    sig = f.read(8)
assert sig == b"\x89PNG\r\n\x1a\n", f"invalid PNG signature in {path}: {sig!r}"
print(f"  verified: {path} ({size} bytes)")
PY

echo "[smoke] PASS"
