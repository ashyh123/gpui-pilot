# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Fixed
- **Covered synthetic controls reported as hittable (0.2.2 regression)**: AccessKit nodes without an element of their own (custom-drawn controls, `nsh` apps) always reported `hit: true` at their center, so a click could land on a dialog in front of them. They now respect occlusion and clipping, and use an uncovered point when partly covered. Changes both GPUI patches; rerun `scripts/prepare-gpui.py`.
- **Unpainted controls reported as clickable (0.2.2 regression)**: real elements that are laid out but not visibly painted (such as a hover-revealed button at zero opacity) no longer fall through to the synthetic-node path, where they were listed with an empty `id` and `hit: true`. Adds `Window::ui_review_unpainted` to both GPUI patches; synthetic AccessKit nodes are unaffected.
- **Abandoned requests no longer run later**: a queued action is dropped when its client disconnects, times out, or the server stops. Timeout errors now say whether the request had started.
- **`stop()` no longer freezes the app**: stopping from the GPUI thread with a request in flight used to block for up to 30 seconds.
- **Split requests**: a request arriving in pieces more than 50 ms apart is reassembled instead of failing as invalid JSON. Requests over 1 MiB are rejected.
- **`gpui-pilot-shell` dead-click detection** works when no window is selected.
- **`gpui-pilot-shell` zero-bounds detection** now receives collapsed controls, reported as `ext.zero_sized_controls` in observations.
- **`gpui_pilot_shell::attach_from_env`** returns `Ok(None)` in release builds, as documented for `PilotServer::start_from_env`.

## [0.2.2] - 2026-12-24

Patch release adding synthetic AccessKit subtree support (`a11y_synthetic_children`) for `longbridge/nsh` and custom GPUI elements without activating OS assistive technologies, plus the merged `0xfe-project/eta#1772` upstream fix verified live with GPUI Pilot.

### Added
- **Synthetic AccessKit subtree support ([PR #34](https://github.com/ashyh123/gpui-pilot/pull/34))**: added `A11y::should_build()` in both `patches/gpui-0.3.0.patch` and `patches/gpui-fast-0.1.23.patch` (switching `Window::is_a11y_active`, the `pushed_a11y_node` gate, and `gpui-fast`'s `src/fast/a11y.rs` and `src/fast/layers/lists.rs` gates to `should_build()` while keeping `is_active()` faithful to OS assistive technology state).
- **Synthetic node bounds scaling & hit-point fallback ([PR #34](https://github.com/ashyh123/gpui-pilot/pull/34))**: added pure helper `scale_accesskit_bounds` and unit test `scale_accesskit_bounds_scales_and_clamps_to_viewport` in `src/protocol.rs`; updated `src/engine.rs` so synthetic nodes fall back to `author_id` (`testID`) and center hit-point `(x + w * 0.5, y + h * 0.5)` while preserving painted-node, `root`, `PasswordInput`, `clickable`, and `hit` behavior — unlocking full TSX AccessKit trees and live clicks on `longbridge/nsh` apps without modifying `nsh` source.

### Field Trials & Upstream
- **[0xfe-project/eta#1772](https://github.com/0xfe-project/eta/pull/1772) (**Merged**)**: `Fixes #1705` narrow-window workspace skeleton overflow (`fix(client): constrain workspace skeleton blocks within narrow chat pane`), reproduced and verified live with GPUI Pilot on `nsh-gpui-host`.
- **Live `nsh v0.10.0` verification**: expanded `snapshot` from `1` root `Window` node to full TSX controls (`ProgressIndicator "loadingEta"`, `Button#probe-btn "Count 0"`) and verified live click state transitions (`Count 0` → `Count 1`).

## [0.2.1] - 2026-12-24

Patch release adding first-class `gpui-fast 0.1.23` support, `prepare-gpui.py --check` fixes, CI/SonarCloud hardening, and live verification on `longbridge/nsh`.

### Added
- **`gpui-fast 0.1.23` support (PR #33)**: added `patches/gpui-fast-0.1.23.patch` (392 lines, LF-only, 8 files, ORing `window.a11y.inspecting` into all 5 `gpui-fast` `is_inspector_picking` gates), mutually exclusive `features = ["gpui-fast"]` in `gpui-pilot` and `gpui-pilot-shell` (reusing `gpui_pilot::__gpui` with zero duplication), and `scripts/prepare-gpui.py --target gpui-fast` with pinned SHA-256 verification.

### Fixed
- **`scripts/prepare-gpui.py --check` diagnostics**: detects `gpui-kit` enabling `gpui-fast` under default `--target gpui` instead of falsely reporting compatibility, and points `gpui.workspace = true` diagnostics at the workspace root `Cargo.toml`.
- **SonarCloud & CI hygiene**: `_resolve_target` and `__main__` return constant target specs/literals (0 vulnerabilities, 0 hotspots, 0.0% duplicated lines on PR #33); restored patched `gpui 0.3.0` entries (without registry `source`/`checksum`) in `examples/demo-app/Cargo.lock` and `examples/component-check/Cargo.lock` so `host-build`'s `--locked --config "$config"` passes.

### Field Trials
- Verified live end-to-end on **`longbridge/nsh/examples/embed-gpui`** (★5,485, `8a9abe3`): one-line `gpui_pilot_shell::attach_from_env(...)` with `features = ["gpui-fast"]` ran in `GPUI_PILOT_BACKGROUND=1` with 0 timeouts, exposed 28→30 live nodes across GPUI Kit + dual embedded NSH TSX panes, and auto-exported 4 `shell.occluded_or_zero_bounds` Bug Bundles on narrow `480×600` resize.
- Surveyed `gitbutlerapp/gitbutler` (★22,132, Zed git rev `28d0a3547` / `gpui 0.2.2`; `0002-local-a11y-frame-inspection.patch` applies cleanly) and `0xfe-project/eta` (★619, pure TS/TSX `nsh 0.10.0` app).

## [0.2.0] - 2026-12-23

Minor release adding cross-platform transport (macOS/Linux/Windows), the layered `gpui-pilot-shell` bug-capture plugin with one-line auto-wiring, real-world P0 fixes, and two merged external app fixes.

### Added
- **Cross-platform transport & discovery (Phase 4.1)**: abstracted `src/transport/` with Unix domain sockets + peercred on macOS/Linux and Windows Named Pipes + same-user `OICI` DACL (`TokenUser`/`TokenOwner`) on Windows; joined connection threads on `stop()` so pipes rebind cleanly.
- **Platform backend decoupling & capability negotiation (Phase 4.2)**: target-OS `gpui_platform_{macos,linux,windows}` dependencies, `supports_capture()`, and `capabilities` in the `hello` handshake.
- **Multi-subscriber timeline & extensible wire protocol (Phase 4.3)**: concurrent timeline fan-out and forward-compatible optional `ext`, `window_role`, and `shell_regions` fields preserving strict security rejections.
- **Cross-platform verification runner (Phase 4.4)**: `scripts/verify-cross-platform.py` with self-contained artifacts (`summary.json`, `report.md`, `timeline.html`, PNGs); verified **18/18** on macOS and **18/18** on Devin Windows Server 2022 (`20c6d6a`, LF-clean checkout); added `.gitattributes` (`*.patch text eol=lf`, `*.sh text eol=lf`).
- **Native Shell plugin `gpui-pilot-shell` (Phase 5 + PR #32)**: workspace crate `crates/gpui-pilot-shell` with `WindowRole` / `ShellRegion` host extensions, redaction, `BugCollector` + `install_panic_hook`, 4 deterministic detectors, redacted Bug Bundle export (`summary.json`, `timeline.html`, `repro-draft.jsonl`, `final.png`), `skills/gpui-pilot-shell/SKILL.md`, zero-overhead `RpcObserver` hook, `ShellBugMonitor`, and one-line `attach_from_env(...)` (`features = ["gpui"]`).

### Fixed
- **Windows `--background` hidden-window geometry**: `patches/gpui-0.3.0.patch` initializes non-positive hidden `content_size` on Windows via `platform_window.resize(requested)`, keeping `IsWindowVisible == false` while fixing empty UI tree (`nodes: []`) and `1x1` D3D11 screenshots (initial `620x580` screenshot matches foreground byte-for-byte).
- **Event-driven server wakeup (`WakeQueue`)**: replaced `10ms` background timer polling in `PilotServerBuilder::start` with `WakeQueue`, eliminating macOS App Nap 3–8s reply timeouts in plain-GPUI `--background` apps (`carlosxfelipe/files` dropped to `0.165s–0.265s`, 0 timeouts).
- **`type_into` autofocus**: automatically clicks unfocused non-password, enabled, hit-testable text inputs before typing, while keeping `PasswordInput` blocked without clicking.
- **`doctor` diagnostics & CLI hygiene**: warns explicitly on both empty (`0` nodes) and root-only (`1` `Window` node) UI trees, flushes stdout after `snapshot` before stderr hints, and clarifies `` `gpui-pilot` with `features = ["gpui"]` `` in connection hints.
- **POSIX `/tmp` handling**: `scripts/prepare-gpui.py` accepts POSIX `/tmp` (`/private/tmp` on macOS) while retaining symlink/`..`/allowlist protections; `scripts/verify-cross-platform.py` uses private `0700` `mkdtemp` socket dirs and validates `--out` against argument injection and path traversal (0 SonarCloud vulnerabilities).

### Field Trials & Upstream
- Verified against `Y-ASLant/ElegantClipboard`, `udvlp/UmlCraft`, and `carlosxfelipe/files` (all compiled cleanly on first try; full notes in [`docs/release-issues.md`](docs/release-issues.md)).
- External PRs verified with Pilot: [Y-ASLant/ElegantClipboard#215](https://github.com/Y-ASLant/ElegantClipboard/pull/215) (**Merged**), [udvlp/UmlCraft#128](https://github.com/udvlp/UmlCraft/pull/128) (open), [markverse-app/markverse#96](https://github.com/markverse-app/markverse/pull/96) (**Merged**).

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
