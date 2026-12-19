# `zedis` Modal Focus Return — Controlled Verification

[Roadmap](../ROADMAP.md) · [中文计划书](roadmap.zh-CN.md) · [Release Issues](release-issues.md)

This controlled 4-way check investigates the earlier `docs/release-issues.md` observation on `vicanso/zedis` (`7a22557`) where closing `Dialog#dialog-0` via `Escape` or `Button#dialog-form-cancel` reported `focused: []`.

## Verdict

**Not a `Dialog` focus-loss bug, and not caused by Pilot mutating focus.** Three facts combine to make `focused: []` look like lost focus:

1. **`zedis` empty-state root container omits `.role(...)`**: `ZedisServers::new` focuses `servers-empty-page` on cold start (`src/views/servers.rs:383-384`), and `render_empty` (`src/views/servers/quick_connect.rs:204-206`) tracks focus without `.role(...)` (unlike the non-empty list view, which sets `.role(Role::Region)`). GPUI 0.3.0 emits AccessKit nodes only when `a11y_role()` is `Some(role)`, so `servers-empty-page` is absent from `snapshot` and `timeline`.
2. **`gpui-component` `Button` intentionally does not steal focus on mouse down**: `gpui-component-1.0.0/src/button/button.rs:946-949` calls `window.prevent_default()` on mouse press.
3. **Pilot's observation blind spot (primary cause of the misread)**: [`src/engine.rs`](../src/engine.rs) maps `focused` solely through AccessKit nodes (`focus == Some(id)`). It cannot distinguish "no window focus" from "focus rests on a non-AccessKit `FocusHandle`".

## 4-Way Runtime Matrix (`zedis-pilot-trial/target/debug/zedis` + `gpui-pilot`)

| Case | Focus before opening `Dialog#dialog-0` | Focus while open | Close trigger | Focus after close (50ms / 500ms) | First `Tab` after close |
| --- | --- | --- | --- | --- | --- |
| **A**: Cold start + mouse click `servers-empty-add` | `[]` (cold `Tab` lands on `input-state`) | `TextInput` | `Escape` | `[]` / `[]` | `input-state` (matches cold start) |
| **B**: Focus `servers-quick-connect-btn` + mouse click `servers-empty-add` | `servers-quick-connect-btn` | `TextInput` | `Button#dialog-form-cancel` | `servers-quick-connect-btn` / `servers-quick-connect-btn` | `servers-empty-add` |
| **C**: Focus `input-state` + mouse click `servers-empty-add` | `input-state` | `TextInput` | `Escape` / `dialog-form-cancel` | `input-state` (both) | `servers-quick-connect-btn` |
| **D3**: Keyboard `Tab` to `servers-empty-add` + `Enter`/`Space` | `servers-empty-add` | `TextInput` | `Escape` / `dialog-form-cancel` | `servers-empty-add` (both) | — |

## 4-Question Summary

- **Q1 — What happens normally?** `gpui-component` `root.rs:544` records `previous_focused_handle` when opening the dialog and restores it synchronously via `window.focus(&handle, cx)` on `Escape` and `dialog-form-cancel` (`root.rs:621-624`). On cold start, focus returns to `servers-empty-page`, which lacks `.role(...)` so Pilot reports `focused: []`.
- **Q2 — Did Pilot alter focus behavior?** **No.** Read-only `--follow` (`seq=1` reports `focus: "control", focused: null`) matches `snapshot` (`focused: []`). Pressing `Tab` after `Escape` lands on the exact same control (`input-state`) as pressing `Tab` directly from cold start.
- **Q3 — Attribution:** Primarily a **Pilot observation gap** (conflating "no focus" with "non-AccessKit `FocusHandle`") plus a minor **`zedis` a11y inconsistency** (`servers-empty-page` missing `.role(Role::Region)`). **Not** a `gpui-kit` `Dialog` bug — do **not** file this upstream as a focus-loss defect.
- **Q4 — Reproduction:** Launch `zedis-pilot-trial/target/debug/zedis` with an isolated `ZEDIS_CONFIG_DIR` and `GPUI_PILOT_SOCKET`, inspect baseline with `--follow` and `snapshot`, then run Cases A–D3 via `gpui-pilot`.

## Follow-Up Implication for Pilot

- Avoid reporting `focused: []` as a confirmed app defect without a follow-up `Tab` check or non-AccessKit focus signal.
- Future thin-base improvement (if warranted): distinguish `focus_state: "none" | "a11y_node" | "non_a11y_handle"` in observation output.
