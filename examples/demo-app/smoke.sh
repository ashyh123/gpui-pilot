#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
source "$REPO_ROOT/scripts/lib/preflight.sh"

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

umask 077
mkdir -p "$REPO_ROOT/target/pilot-runs"
OUT_DIR=$(mktemp -d "$REPO_ROOT/target/pilot-runs/demo.XXXXXX")
TMP_DIR=$(mktemp -d /tmp/gpui-pilot.XXXXXX)
SOCK="$TMP_DIR/demo.sock"
DEMO_PID=""
FOLLOW_PID=""
cleanup() {
  local rc=$?
  for pid in "$FOLLOW_PID" "$DEMO_PID"; do
    if [[ -n "$pid" ]]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  if [[ "$rc" -ne 0 && -s "$TMP_DIR/demo.log" ]]; then
    cp "$TMP_DIR/demo.log" "$OUT_DIR/demo.log" 2>/dev/null || true
    echo "--- demo.log ---" >&2
    cat "$TMP_DIR/demo.log" >&2 || true
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

pilot() {
  "$PILOT_BIN" --socket "$SOCK" --method pilot --out "$OUT_DIR" "$@"
}

echo "Pilot results: $OUT_DIR" >&2
if [[ "${1:-}" == --watch ]]; then
  "$DEMO_BIN" --socket "$SOCK" >"$TMP_DIR/demo.log" 2>&1 &
else
  "$DEMO_BIN" --background --socket "$SOCK" >"$TMP_DIR/demo.log" 2>&1 &
fi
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

if [[ "${1:-}" == --watch ]]; then
  echo "Interact with the demo window. Press Ctrl-C to stop." >&2
  echo "To connect from a second terminal in the repository root, run" >&2
  echo "export GPUI_PILOT_SOCKET=$SOCK" >&2
  echo "./target/debug/gpui-pilot snapshot" >&2
  "$PILOT_BIN" --socket "$SOCK" --method pilot --out "$OUT_DIR" --follow &
  FOLLOW_PID=$!
  wait "$FOLLOW_PID"
  exit
fi

"$PILOT_BIN" --socket "$SOCK" --method pilot --out "$OUT_DIR" --follow >/dev/null &
FOLLOW_PID=$!
for _ in $(seq 1 100); do
  [[ -s "$OUT_DIR/timeline.jsonl" ]] && break
  kill -0 "$FOLLOW_PID"
  sleep 0.05
done
[[ -s "$OUT_DIR/timeline.jsonl" ]] || { echo "No initial timeline event" >&2; exit 1; }

echo "[smoke] 1/8 doctor"
pilot doctor

echo "[smoke] 2/8 snapshot"
SNAP="$(pilot snapshot)"
echo "$SNAP"
for id in inc-btn dec-btn new-task-input open-inspector-btn; do
  if ! grep -q "#${id}" <<<"$SNAP"; then
    echo "error: snapshot missing #${id}" >&2
    exit 1
  fi
done

echo "[smoke] 3/8 counter increment"
pilot click --role Button --name Increment
SNAP_AFTER_INC="$(pilot snapshot --json)"
"$PYTHON" - "$SNAP_AFTER_INC" <<'PY'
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

echo "[smoke] 4/8 text input + enter"
pilot click --id new-task-input
pilot type "Ship gpui-pilot"
pilot press enter
pilot wait-for --contains "Ship gpui-pilot" --state visible

echo "[smoke] 5/8 hover-reveal delete + confirmation prompt"
pilot hover --id inc-btn
pilot wait-for --id delete-task-1 --state hidden
# An unpainted control must be absent altogether, not listed without its ID.
pilot wait-for --role Button --name "Delete Audit accessibility" --state hidden
pilot hover --id task-card-1
pilot wait-for --id delete-task-1 --state visible
pilot click --id delete-task-1
pilot wait-for --id gpui-pilot-prompt --state visible
pilot click --role Button --name "Delete"
pilot wait-for --id gpui-pilot-prompt --state hidden
pilot wait-for --contains "Audit accessibility" --state hidden

echo "[smoke] 6/8 multi-window + cmd-w close"
pilot click --id open-inspector-btn
sleep 0.2
WINS_JSON="$(pilot windows --json)"
INSPECTOR_ID="$("$PYTHON" - "$WINS_JSON" <<'PY'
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
"$PYTHON" - "$WINS_AFTER" <<'PY'
import json, sys
data = json.loads(sys.argv[1])
wins = data if isinstance(data, list) else data.get("windows", [])
assert len(wins) == 1, f"expected 1 window after cmd-w, got {len(wins)}: {wins}"
print("  verified: inspector closed cleanly (1 window remaining)")
PY

echo "[smoke] 7/8 screenshot"
SHOT_JSON="$(pilot screenshot --json)"
"$PYTHON" - "$SHOT_JSON" "$OUT_DIR" <<'PY'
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

echo "[smoke] 8/8 timeline"
kill -0 "$FOLLOW_PID"
"$PYTHON" - "$OUT_DIR" <<'PYTEST'
from pathlib import Path
import json, sys

folder = Path(sys.argv[1])
raw = (folder / "timeline.jsonl").read_text()
events = [json.loads(line) for line in raw.splitlines()]
assert events[0]["kind"] == "start"
assert [e["seq"] for e in events] == list(range(1, len(events) + 1))
assert not any(e.get("dropped_before") or e["data"].get("truncated") for e in events)
assert "Ship gpui-pilot" not in raw
inputs = [e["data"] for e in events if e["source"] == "pilot"]
assert sum(e["action"] == "click" and e["target"] == "inc-btn" for e in inputs) == 1
assert any("count-label" in e["data"].get("diff", {}).get("changed", []) for e in events)
assert any("delete-task-1" in e["data"].get("diff", {}).get("added", []) for e in events)
assert all((folder / ("timeline." + ext)).stat().st_size for ext in ("html", "md"))
print(f"  verified: {len(events)} events, {len(inputs)} primary-window inputs")
PYTEST
echo "[smoke] PASS"
echo "Timeline: $OUT_DIR/timeline.html"
if [[ -f "$OUT_DIR/report.md" ]]; then
  echo "Report:   $OUT_DIR/report.md"
fi
echo "Artifacts: $OUT_DIR/"
