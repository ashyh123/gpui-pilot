# GPUI Observer-Effect Measurement Study

[Roadmap](../ROADMAP.md) · [中文计划书](roadmap.zh-CN.md) · [GPUI Patch Inventory](patch-inventory.md)

This study empirically measures the two-layer observer effect introduced by [`patches/gpui-0.3.0.patch`](../patches/gpui-0.3.0.patch) and [`src/engine.rs`](../src/engine.rs#L23-L33) against a real macOS GPUI 0.3.0 application that intentionally omits `cx.notify()` on a cached view.

---

## 1. Experimental Setup

- **Environment**: macOS, Rust `1.100.0`, `CARGO_PROFILE_DEV_STRIP=none`, patched `gpui 0.3.0` (`target/pilot-sdk/gpui-0.3.0-22bfd087c45a57c9/pilot.toml`).
- **Throwaway App Structure** (kept outside the git repository):
  - `RootView` renders two sibling child views:
    - `CachedBadge` (`.id("cached-badge")`, wrapped with `Entity::cached(StyleRefinement::default().w(px(320.)).h(px(44.)))` to enable GPUI `ViewElement` layout/paint caching). It reads a shared `Arc<AtomicUsize>` counter and increments `badge_render` every time `CachedBadge::render` executes.
    - `SiblingTrigger` (`.id("sibling-trigger")`).
  - **Silent Mutation**: A timer increments the shared counter (`0 -> 1`) and calls `cx.notify()` **only** on `SiblingTrigger`, intentionally **omitting** `cx.notify()` on `CachedBadge`. Under normal GPUI caching, `CachedBadge` should hit `reuse_paint` and stay at `val=0`.

---

## 2. Quantitative Results

| Group | Mode | Pre-trigger `badge_render` / `last_val` | Post-trigger natural redraw `badge_render` / `last_val` | Post-Pilot `badge_render` / `last_val` | `review_frame` | Observed `#cached-badge` |
| --- | --- | --- | --- | --- | --- | --- |
| **Control** (no Pilot, `inspecting=false`) | Window | `2` / `0` | **`2` / `0`** (`trigger=3`, `badge` hits `reuse_paint`) | — | `None` | UI stays stale at `badge:val=0` |
| **Group A** (`--follow`, `inspecting=true` continuously) | Window | `3` / `0` (attach triggers `refresh` -> `review_frame=Some(1)`) | **`4` / `1`** (natural redraw forces `CachedBadge::render`) | — | `Some(1) -> Some(2)` | `timeline.jsonl` seq=2 reports `cached-badge` updated to `badge:val=1` |
| **Group B** (no `--follow`, `snapshot` after mutation) | Window | `2` / `0` | **`2` / `0`** (`trigger=3` still hits cache) | **`8` / `1`** (`snapshot` settle loop runs `engine::inspect` + `refresh()`) | `None -> Some(1) -> Some(2) -> None` | `Label#cached-badge "badge:val=1"` |
| **Group B-bg** (no `--follow`, `--background`) | Offscreen | `1` / `0` | `1` / `0` (no DisplayLink redraw) | **`4` / `1`** (`snapshot` forces `window.draw`) | `None -> Some(1) -> Some(2)` | `Label#cached-badge "badge:val=1"` |

---

## 3. Root Mechanism in the GPUI Patch

1. **Layer 1 — Persistent cache bypass (`--follow`)**: [`src/timeline.rs`](../src/timeline.rs#L234) installs `set_ui_review_listener(Some(...))`, keeping `a11y.inspecting = true`. In `view.rs` (`request_layout_view` and `paint_view`), `let caching_disabled = window.is_inspector_picking(cx) || window.a11y.inspecting;` skips `cached_style` and `reuse_paint`, so sibling natural redraws silently re-render un-notified views and mask missing `cx.notify()` bugs.
2. **Layer 2 — Forced draw and extra `refresh()` (`engine::inspect`)**: [`src/engine.rs`](../src/engine.rs#L28-L31) toggles `set_ui_review(true) -> window.draw(cx).clear(cx) -> set_ui_review(false)`. Every `a11y.inspecting` flip calls `self.refresh()` in `window.rs`, both bypassing cache on the inspection pass and scheduling an extra follow-up redraw.

---

## 4. Recommended Fix Direction (Phase 2/3)

1. **Preserve view caching during inspection**: Remove `|| window.a11y.inspecting` from `view.rs` (`caching_disabled`), and cache the slice of `review_controls` / `review_pointer_hitboxes` / `a11y` nodes recorded during `div.rs` alongside `ViewElementState`'s `paint_range` so `reuse_paint` replays inspection metadata without re-running `render()`.
2. **Stop extra `refresh()` on exit**: Do not call `self.refresh()` when `set_ui_review(false)` disables inspection, eliminating unnecessary post-`snapshot` redraw frames.
