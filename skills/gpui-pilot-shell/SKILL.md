---
name: gpui-pilot-shell
description: Audit GPUI Native Shell apps (narrow viewports, DPI, multi-window focus, shell_regions, a11y), triage gpui-pilot-shell bug bundles, and run cross-platform verification across macOS, Linux, and Windows.
---

# GPUI Pilot Native Shell

Use this skill alongside [gpui-pilot](../gpui-pilot/SKILL.md) to audit GPUI-based Native Shell applications, triage passive `bug-bundle-*` captures, convert confirmed bugs into repeatable `--batch` regression checks, and run cross-platform verification across macOS, Linux, and Windows.

For the underlying architecture and roadmap, see [docs/native-shell-roadmap.zh-CN.md](../../docs/native-shell-roadmap.zh-CN.md). For CLI/MCP schemas, see [docs/reference.md](../../docs/reference.md).

## 1. Thin-Base Boundary & Layering

Keep dependencies strictly one-way (`gpui-pilot-shell` -> `gpui-pilot`):

- **`gpui-pilot` (core, ultra-thin base):** Exposes only five primitives (**Observe**, **Act**, **Capture**, **Wait/Verify**, **Guard**), cross-platform IPC (`src/transport/`), capability negotiation (e.g. `capture: bool`), and multi-subscriber timeline streaming. Contains **no** Native Shell heuristics, business rules, or ignore lists.
- **`gpui-pilot-shell` (plugin / adapter layer):** Holds Native Shell window-role metadata (`window_role`: `primary` / `panel` / `modal`), non-GPUI region declarations (`shell_regions`), optional A11y bridging, passive bug capture (`pilot-bug-capture`: `BugCollector`, `BugDetector`, `BundleWriter`), and this active audit skill.
- **Why complement `nsh-testing` / `kittest` instead of duplicating them:** Framework runners already cover headless `press / type / wait_for` and static AccessKit snapshot tests. `gpui-pilot` focuses on three gaps:
  1. **Agent runtime guardrails:** frame-bound guard tokens (`stale_ref`), single-dispatch non-replay writes, and one-turn selector disambiguation.
  2. **Causal timeline & offline attribution:** separating `platform`, `pilot`, and `gpui` events with explicit drop/truncation markers (`dropped_before`, `data.truncated`).
  3. **Passive redacted Bug Bundles:** zero-overhead when disabled (`pilot-bug-capture` off in release), exporting self-contained diagnostics on panic or high-confidence invariant violations.

## 2. Active Native Shell Audit Checklist

Connect via the `gpui-pilot` MCP server (`ui_*`) first; use the `gpui-pilot` CLI for `ps`, `doctor`, `find`, and `--batch` replay. Take a fresh `ui_snapshot({ "format": "compact" })` after every restart or window switch.

### A. Narrow-Viewport & Multi-DPI Clipping / Occlusion
- Record the initial window size, then resize to a tight viewport with `ui_resize({ "width": 420, "height": 320 })`.
- Run `ui_snapshot({ "format": "compact" })` and `ui_screenshot` to check truncated labels, overlapping chrome, clipped action buttons, and zero-size bounds.
- Run `gpui-pilot find --hit=false` (or scan compact output for `clickable` with `hit=false`) to find occluded controls. Exclude declared `shell_regions`, scroll-container viewport clips, and mid-transition animations.
- Repeat across available display scale factors (DPI) and check logical-vs-device pixel alignment on custom titlebars and popovers. Restore the original window size when done.

### B. Multi-Window Lifecycle & Close-Focus Return
- List all windows explicitly with `ui_windows` and inspect `window_role` / `kind`, `focused`, and `active`.
- Switch targets deliberately via `ui_select_window` before issuing refs against a `panel` or `modal`.
- Record the trigger control before opening a modal/panel, close it (`ui_press` `escape` or click Cancel/Close), and verify:
  - `window_closed` and `selected_window` reflect the real window stack;
  - if `selection_required: true` is returned after an external close or reconnect, call `ui_select_window` (`<id>` or `null`) before taking fresh refs;
  - focus returns to the expected control (or intentional fallback), never an unintended background window.

### C. Keyboard Tab Traversal, Shortcut Conflicts & 4-Quadrant Modal Focus
- Step through controls with `ui_press("tab")` / `ui_press("shift-tab")` to verify logical focus order, visible focus indication, and absence of focus traps outside modals.
- Test shell-level shortcuts (e.g. close panel, command palette, copy/save) for collisions between custom chrome, embedded inputs, and global bindings.
- **Anti-false-positive discipline for modal focus** (see [docs/zedis-focus-verification.md](../../docs/zedis-focus-verification.md)):
  - Never report `focused: []` as a confirmed focus-loss bug on its own—GPUI emits AccessKit nodes only when `.role(...)` is set, so focus on a non-AccessKit `FocusHandle` appears empty.
  - Run the **4-quadrant check** before filing a defect:
    1. **Manual baseline (Pilot off):** confirm expected behavior without automation attached.
    2. **Observe-only (`--follow` / `snapshot`):** confirm Pilot does not alter focus when idle.
    3. **Automated interaction matrix:** compare (a) cold start + mouse click, (b) pre-focused other control + mouse click, (c) pre-focused input + mouse click, and (d) keyboard `Tab` + `Enter`/`Space`, then press `Tab` after close to verify the real post-close focus handle.
    4. **Expected contract:** check whether the host intentionally omits `.role(...)`, uses `prevent_default()` on button mouse-down, or exempts a non-modal toast/popover.
- Always run one assertion that **must fail** first (`isError: true` / non-zero exit), and never treat `dispatched` as `verified` without `expect` / `ui_expect` / `ui_wait_for` plus `ui_screenshot` when layout matters.

### D. Accessibility Completeness & `shell_regions` Boundaries
- Run `gpui-pilot doctor` and fix duplicate interactive IDs or unstable IDs (missing, digits-only, or `.rs:<line>` source-location IDs).
- Audit interactive elements for stable `.id()`, appropriate `role`, and non-empty `aria_label` / accessible name.
- Verify every non-GPUI surface—embedded WebView, external terminal canvas, OS native menu bar, and native file dialog—is declared in `shell_regions` so audits and passive detectors do not flag them as dead clicks or missing-semantics controls.

### E. `nsh` GPUI Backend Pre-Check
- Before auditing or adapting an `nsh` (`longbridge/nsh`) GPUI backend, check how it renders: `nsh` draws low-level primitives (quads/shadows/glyphs) via `DrawCx` instead of standard GPUI `div().id().role()`.
- Confirm whether its GPUI backend syncs node semantics, IDs, and layout bounds to the AccessKit tree.
- If AccessKit is **not** synced, add a thin bridge in `gpui-pilot-shell` (or adapt `nsh_testing::agent`'s semantic tree) rather than adding `nsh`-specific logic to `gpui-pilot` core.

## 3. Passive Bug Bundle Triage

### Auto-Wiring Setup

With `gpui-pilot-shell = { path = "...", features = ["gpui"] }`, enable server + passive bundle capture in one call (store the returned handle for the session):

```rust
let _pilot = gpui_pilot_shell::attach_from_env(
    gpui_pilot_shell::ShellHostConfig::default(),
    Some("target/pilot-bugs".into()),
    cx,
)?;
```

`attach_from_env` starts `PilotServerBuilder::from_env()`, installs the redacted panic hook, feeds `observe` frames, decoded PNGs, action inputs, and errors into `BugCollector`, and exports redacted Bug Bundles on detected findings. It returns `Ok(None)` when `GPUI_PILOT` / `GPUI_PILOT_SOCKET` is unset.

For a custom `UiReviewHost`, construct `ShellBugMonitor::new(config, out_root).with_panic_hook()` and pass `monitor.rpc_observer()` to `PilotServerBuilder::with_observer(...)`. See [docs/embedding.md](../../docs/embedding.md) for the full snippet and release-build notes.

### Bundle Contents & Triage

When `pilot-bug-capture` triggers on a panic or high-confidence detector (`crash/panic`, `focus black hole / modal escape`, `occluded / zero-size control`, or `dead click`), it writes a self-contained directory:

```text
bug-bundle-<timestamp>-<kind>/
  summary.json       # Rule ID, platform/OS/DPI, window_role, error/panic summary, evidence seq
  timeline.html      # Offline filterable causal timeline (last N redacted events before trigger)
  final.png          # Final frame screenshot (present when capabilities.capture == true)
  repro-draft.jsonl  # Editable minimal --batch reproduction draft
```

Triage workflow:
1. Open `summary.json` first: check the detector rule ID, `window_role`, OS/DPI metadata, `capture` status, and evidence event sequence numbers.
2. Open `timeline.html` offline and trace `input -> draw -> a11y diff -> host state` leading up to the evidence seq. Check for `dropped_before` or `data.truncated: true` markers before trusting completeness.
3. Inspect `final.png` (when present) for clipping, overlays, or stale rendering. Keep [docs/observer-effect-study.md](../../docs/observer-effect-study.md) in mind: **never** leave view caching permanently disabled to make dead-click detection easier, because that masks missing `cx.notify()` bugs.
4. Rule out false positives (`shell_regions`, non-AccessKit `FocusHandle`, animated transitions, or intentional no-op buttons like copy-to-clipboard).
5. **Review `repro-draft.jsonl` before replaying**—it is a draft. Replace any ephemeral refs with semantic selectors (`id`, `role`, `within`) and add explicit assertions before promoting it to a regression test.

**Redaction rules:**
- Never record `PasswordInput` values, plaintext user text input, ordinary printable key values, private filesystem paths, or URLs in `summary.json`, `timeline.html`, or `repro-draft.jsonl`.
- Screenshots and host-supplied control IDs may still expose sensitive UI content. Store bundles only in local or controlled test artifact directories, and review every file before sharing externally or attaching to an issue.

## 4. Turning Confirmed Bugs into `--batch` Regressions

Convert each confirmed bug (or cleaned `repro-draft.jsonl`) into a standalone JSONL script and run it with `gpui-pilot --batch`. Batch mode stops on the first failure and requires a passing assertion after the last input.

Example (narrow-viewport reachability + modal close focus return):

```jsonl
{"op":"snapshot"}
{"op":"resize","width":420,"height":320}
{"op":"click","target":{"id":"open-settings-btn","role":"Button"},"expect":{"target":{"id":"settings-dialog","role":"Dialog"},"count":1,"timeout":3}}
{"op":"press","key":"escape","expect":{"target":{"id":"open-settings-btn","focused":true},"count":1,"timeout":3}}
```

Run against a live socket (Unix socket on macOS/Linux, Named Pipe on Windows):

```sh
gpui-pilot --socket "$GPUI_PILOT_SOCKET" --method pilot --batch --out target/pilot-runs/repro-01 < repro.jsonl
```

Key schema rules:
- Use semantic selectors (`id`, `role`, `name`, `within`, `focused`, `hit`, `disabled`) in `expect`, never snapshot refs.
- Valid `expect` keys are `state`, `layer`, `focus` (focus-kind string from `UiReviewHost::focus_kind`), `target`, and `count` (requires `target`), plus optional `timeout` in `(0, 60]`. To assert focus on a specific control, use `"target": { "id": "<control-id>", "focused": true }`.
- Inspect `report.md` and `steps.json` in `--out`; confirm a known-bad `expect` fails with a non-zero exit code before keeping the regression test.

## 5. Cross-Platform Verification

Use [scripts/verify-cross-platform.py](../../scripts/verify-cross-platform.py) locally and in Devin cloud runs to keep macOS, Linux, and Windows verification uniform via CLI exit codes and self-contained artifacts.

```sh
python3 scripts/verify-cross-platform.py --mode all --out target/pilot-runs/verify-$(uname -s)
```

- Pass `--mode core` (unit/CLI/integration checks only), `--mode demo` (live demo app checks only), or `--mode all` (both). Add `--keep-demo-log` to retain `demo.log` on passing runs.
- Always pass a fresh `--out <artifact-dir>`. Outputs include `summary.json`, `report.md`, `timeline.jsonl`, `timeline.html`, and PNG screenshots when capture is supported.

Platform expectations:
- **macOS (Metal):** Unix domain socket transport; `capture_skipped: false`; screenshot PNG verification required.
- **Linux (X11 / Wayland):** Unix domain socket transport; GPUI 0.3.0 Linux reports `capabilities.capture == false`, so `summary.json` records `"capture_skipped": true` and observation/guard/timeline checks still run without fabricating a pass.
- **Windows Server 2022 (Win32 / D3D11):** Named Pipe transport (`\\.\pipe\gpui-pilot-verify-...`); `capture_skipped: false`; screenshot PNG verification required. Trigger cloud Windows verification via Devin (`https://app.devin.ai`) against the pushed branch on a Windows host, and archive the `--out` directory as the run artifact.
