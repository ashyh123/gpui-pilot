# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.2] - 2026-12-20

Patch release improving plain GPUI (non-Kit) UX and diagnostics based on the `berkayakin/kuana-editor` field trial, plus Upstream GPUI PR Kit #2.

### Fixed
- **BUG-10**: Selectorless `type` when `focus_state` is `non_a11y_handle` (and no focused AccessKit text input exists) now returns an actionable error pointing callers to `.role(Role::TextInput)` / `.aria_label(...)` or `press <key>`, while preserving `PasswordInput` blocking.
- **BUG-11.1**: `Operation::ListWindows` backfills empty `WindowInfo::title` values from `window.window_title()` without modifying `UiReviewHost`.
- **BUG-11.2**: Screenshot output filenames auto-increment past existing `NNN.png` files so repeated standalone `gpui-pilot screenshot --out <dir>` calls no longer overwrite `001.png`.
- **BUG-11.4**: Auto-discovery adopts `InstanceRecord::method` when neither `--method` nor `GPUI_PILOT_METHOD` is explicitly set, aligning `doctor` with `ps` (`pilot`).

### Upstream
- Added Upstream GPUI PR Kit #2 ([`patches/upstream/0002-local-a11y-frame-inspection.patch`](patches/upstream/0002-local-a11y-frame-inspection.patch) and [`patches/upstream/PR-2-local-a11y-inspection.md`](patches/upstream/PR-2-local-a11y-inspection.md)) covering Hooks 2 + 3 (local-only A11y frame inspection without OS AX activation), verified cleanly against `gpui-0.3.0.crate` both standalone and stacked after [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841).

### Docs
- Recorded the 2x clean-launch plain GPUI `0.3.0` trial on `berkayakin/kuana-editor` (`220ad247`, no `gpui-kit` / `gpui-component`) in [`ROADMAP.md`](ROADMAP.md), [`docs/roadmap.zh-CN.md`](docs/roadmap.zh-CN.md), and [`docs/release-issues.md`](docs/release-issues.md).
- Added an `E0499` borrowing note in [`docs/embedding.md`](docs/embedding.md) for binding `PilotServer::start_from_env(cx)` before `cx.set_global(...)`.

## [0.1.1] - 2026-12-20

Patch release fixing artifact documentation and `report.md` caption wording, and recording the first merged external fix verified with Pilot.

### Fixed
- **BUG-08**: Clarified in [`README.md`](README.md) and [`docs/zh-CN.md`](docs/zh-CN.md) that `./scripts/demo-race.sh` writes PNG screenshots, `report.md`, `steps.json`, and `timeline.*` to the printed `Artifacts:` directory (with `report.md` linking captured PNGs), while `./scripts/demo.sh` writes PNG screenshots and `timeline.*` (no `report.md` or `steps.json`).
- **BUG-09**: `report.md` screenshot captions for `post_error` captures after a `stale_ref` refused action now read `captured after refused action (stale_ref) on window <id>` instead of `captured after failure on window <id>`, keeping the failure wording for real failures.

### Docs
- Recorded the merged `markverse-app/markverse` Settings accessibility fix verified with Pilot ([markverse-app/markverse#96](https://github.com/markverse-app/markverse/pull/96)) in [`README.md`](README.md), [`docs/zh-CN.md`](docs/zh-CN.md), [`ROADMAP.md`](ROADMAP.md), [`docs/roadmap.zh-CN.md`](docs/roadmap.zh-CN.md), and [`docs/release-issues.md`](docs/release-issues.md).
- Updated BUG-08 and BUG-09 status to `Fixed (v0.1.1)` in [`docs/release-issues.md`](docs/release-issues.md).

## [0.1.0] - 2026-12-19

Initial release of `gpui-pilot` (source release; not published to crates.io).

### Added

#### Core & Safety
- Frame-bound guard tokens (`ActionGuard`) that bind actions to the exact observed frame and reject changed windows, focus, layout, or control identity with `stale_ref`.
- Single-write, no-replay action execution: observations are retried, never input dispatch; ambiguous transport outcomes surface as `outcome: unknown` instead of replaying clicks or keystrokes.
- Inline `expect` postconditions on actions, with `--batch` mode requiring a final assertion and stopping on first failure.
- `PasswordInput` text entry is blocked until secret redaction is available, and password values are omitted from snapshots.
- Blind `enter` auto-confirm is disabled on `Warning` and `Critical` prompts.
- `focus_state` (`none` / `a11y_node` / `non_a11y_handle`) distinguishes missing focus from focus held by a non-accessibility `FocusHandle`.
- macOS zombie-window filtering in `SimpleHost::live_windows` so closed windows are excluded from the live window stack.

#### CLI, Rust & MCP
- Zero-socket private per-user instance discovery via `GPUI_PILOT=1` (or `GPUI_PILOT_SOCKET=auto`), `gpui-pilot ps` / `ps --json`, and automatic reconnection across app restarts (`LazySession`).
- Multimodal MCP server (`gpui-pilot --mcp`): `ui_screenshot` returns a native MCP `image/png` content block alongside the text summary, and `ui_snapshot` supports compact output (`format: "compact"`).
- Actionable locator disambiguation and zero-match hints across CLI and protocol errors.
- Official Agent Skill at [`skills/gpui-pilot/SKILL.md`](skills/gpui-pilot/SKILL.md) and IDE MCP configuration guide at [`docs/ide-mcp.md`](docs/ide-mcp.md).

#### Causal Timeline
- Separate `--follow` event stream distinguishing `platform`, `pilot`, and `gpui` sources.
- Rejected action logging (`REJECTED (stale_ref)`) with a `Rejected only` filter in `timeline.html`.
- Explicit gap and truncation markers (`dropped_before` and `data.truncated`).
- Offline timeline exports: `timeline.html`, `timeline.md`, and `timeline.jsonl`.

#### Compatibility, Demos & CI
- Verified on macOS with **GPUI 0.3.0**, **GPUI Kit 1.0**, and **gpui-component 1.0**.
- Interactive demos and checks: [`examples/demo-app`](examples/demo-app), [`examples/component-check`](examples/component-check), [`scripts/demo.sh`](scripts/demo.sh), and [`scripts/demo-race.sh`](scripts/demo-race.sh) (captured in [`docs/race-demo.gif`](docs/race-demo.gif)).
- Compatibility checker [`scripts/prepare-gpui.py`](scripts/prepare-gpui.py) (`--check`) that validates Cargo dependency graphs and patch conflicts before building.
- GitHub Actions workflow ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) covering `client`, `python`, `host-build`, and required `host-smoke` jobs.

#### Upstream
- Submitted first minimal upstream hook PR: [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841) (`Window::dispatch_text_input`; patch kit in [`patches/upstream/README.md`](patches/upstream/README.md)).

### Fixed
- `--contains` selector now matches substrings in either accessibility `name` or `value`, matching its CLI documentation and enabling `wait-for --contains` on controls such as `gpui-component` `TextInput`.

### Known Limitations
- Native host support is **macOS development builds only** (`PilotServer::start_from_env` is a no-op outside debug builds).
- The optional `gpui` host feature requires a local GPUI 0.3.0 patch applied inside `target/` by `scripts/prepare-gpui.py` (7 hook groups across 6 files; see [`docs/patch-inventory.md`](docs/patch-inventory.md)).
- `PasswordInput` text entry is blocked.
