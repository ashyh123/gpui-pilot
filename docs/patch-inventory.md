# GPUI 0.3.0 Patch Hook Inventory

Inventory of all modifications in [`patches/gpui-0.3.0.patch`](../patches/gpui-0.3.0.patch), their call sites in `gpui-pilot`, test coverage, disabled-path overhead, and candidate upstream GPUI API shapes.

---

## 1. Summary Table

Total: **7 hook groups** across **7 files** (449 patch lines in [`patches/gpui-0.3.0.patch`](../patches/gpui-0.3.0.patch)).

| # | Hook Group | Patched File(s) | Key Symbols Added / Modified | Primary Purpose |
|---|---|---|---|---|
| 1 | Background / offscreen review mode | `src/app.rs`, `src/window.rs` | `App::background_ui_review`, `App::begin_background_ui_review`, `App::activate`, `Window::background_ui_review`, `Window::new` (`focus`/`show`), `Window::activate_window` | Suppress OS window focus/show/activation so review windows stay offscreen while GPUI focus & dispatch still run |
| 2 | Local-only a11y inspection & cache bypass | `src/window.rs`, `src/window/a11y.rs`, `src/view.rs` | `Window::set_ui_review`, `Window::draw` (`review_controls`/`review_pointer_hitboxes` clear, `should_send_a11y_update`), `A11y::inspecting`, `A11y::sync_active_flag`, `A11y::platform_active`, `request_layout_view`, `paint_view` | Build the AccessKit `TreeUpdate` locally without activating the OS AX adapter or reading stale cached view layout/paint |
| 3 | Frame & focus snapshot access | `src/window.rs`, `src/window/a11y/debug.rs`, `src/window/a11y.rs` | `Window::ui_review_frame`, `A11yDebug::review_frame`, `A11y::debug` (`pub(crate)`) | Expose last completed `TreeUpdate`, actual GPUI focused `NodeId`, and monotonic frame number |
| 4 | Painted control geometry collection | `src/window.rs`, `src/elements/div.rs` | `ReviewControl`, `Window::review_controls`, `Window::ui_review_control`, `Interactivity::paint` | Record clipped logical bounds, leaf element ID string, hitbox ID, and pointer-handling flag per painted `div` |
| 5 | Z-order & occlusion hit testing | `src/window.rs`, `src/elements/div.rs` | `Window::review_pointer_hitboxes`, `Window::ui_review_hit`, `Window::ui_review_handles_pointer`, `Interactivity::paint` | Test whether a logical point hits a control's hitbox without being occluded by another pointer-handling hitbox, or whether it / an enclosing hitbox handles pointer events |
| 6 | Focused text input commit | `src/window.rs` | `Window::ui_review_input` | Commit text through the platform window's `InputHandler` (`take_input_handler` / `dispatch_input` / `set_input_handler`) |
| 7 | Event & draw listener | `src/window.rs` | `UiReviewListener`, `Window::review_listener`, `Window::set_ui_review_listener`, `Window::new` (`on_input` wrapper), `Window::draw` (post-draw hook) | Subscribe to platform inputs (pre-dispatch) and completed draws (post-draw) for live timeline recording |

---

## 2. Detailed Hook Entries

### 2.1 `begin_background_ui_review` & `activate` / `activate_window` / offscreen window creation

- **Exact patch file & symbols**:
  - `src/app.rs`: `App::background_ui_review: bool` (initialized `false`), `pub fn App::begin_background_ui_review(&mut self)`, `App::activate(&self, ignoring_other_apps: bool)` (skips `self.platform.activate(...)` when `self.background_ui_review` is `true`).
  - `src/window.rs`: `Window::background_ui_review: bool` (copied from `cx.background_ui_review`), `Window::new` (`focus: focus && !cx.background_ui_review`, `show: show && !cx.background_ui_review` in `WindowParams`), `Window::activate_window(&self)` (skips `self.platform_window.activate()` when `self.background_ui_review` is `true`).
- **Call sites in `gpui-pilot`**:
  - [`src/server.rs`](../src/server.rs#L463-L465): `PilotServerBuilder::start` calls `cx.begin_background_ui_review()` when `self.background_mode` is `true`.
  - [`examples/demo-app/src/main.rs`](../examples/demo-app/src/main.rs#L697-L699): calls `cx.begin_background_ui_review()` when `--background` is passed.
  - Note in [`src/prompt.rs`](../src/prompt.rs#L4): documents that under `background_ui_review`, `NSAlert` is invisible to GPUI/AccessKit, motivating `install_prompt_builder`.
- **Test / smoke-check coverage**:
  - [`examples/demo-app/smoke.sh`](../examples/demo-app/smoke.sh#L46): launches `gpui-pilot-demo --background` and runs all 8 smoke steps (including multi-window `open-inspector-btn` + `cmd-w` close in step 6 and `gpui-pilot-prompt` in step 5) without stealing focus or showing windows onscreen.
  - `tests/` (`cli_integration.rs`, `locator_and_server.rs`, `mcp_and_client.rs`, `wire_faults.rs`) use mock Unix socket servers and do not invoke GPUI directly.
- **Behavior & overhead when disabled**:
  - `background_ui_review` defaults to `false`. Overhead is one boolean field on `App` and `Window` and one branch check in `App::activate`, `Window::new`, and `Window::activate_window`.
- **Public GPUI 0.3.0 API status & gap**:
  - `WindowOptions` supports `focus: false` and `show: false` per-window, but there is no app-wide setting to suppress `App::activate`, `Window::activate_window`, or transient/popup window `focus`/`show` flags opened by app code or dependencies.
- **Candidate upstream proposal shape**:
  - `App::set_headless_activation(&mut self, suppress: bool)` or `WindowPresentationMode::Offscreen` on `App` / `Application` (scoped to `App` and inherited by `WindowParams` / `activate` / `activate_window`), orthogonal to `test-support`.

---

### 2.2 `set_ui_review` + `a11y.inspecting` + `platform_active` + view cache bypass

- **Exact patch file & symbols**:
  - `src/window.rs`: `pub fn Window::set_ui_review(&mut self, enabled: bool)` (keeps `inspecting` true if `self.review_listener.is_some()`; clears `review_controls` and `review_pointer_hitboxes` and calls `self.refresh()` on toggle); `Window::draw` clears `review_controls` and `review_pointer_hitboxes` when `self.a11y.is_active()`, and gates `should_send_a11y_update` on `&& self.a11y.platform_active()`.
  - `src/window/a11y.rs`: `A11y::inspecting: bool` (default `false`), `A11y::sync_active_flag` (`self.inspecting || self.platform_active()`), `pub(crate) fn A11y::platform_active(&self) -> bool`, `A11y::debug` made `pub(crate)`.
  - `src/view.rs`: `request_layout_view` and `paint_view` set `caching_disabled = window.is_inspector_picking(cx) || window.a11y.inspecting`.
- **Call sites in `gpui-pilot`**:
  - [`src/engine.rs`](../src/engine.rs#L23-L33): `inspect` calls `window.set_ui_review(true)`, `window.draw(cx).clear(cx)`, runs the closure, and calls `window.set_ui_review(false)` (used by `observe_surface` and `handle_request` for `act`).
  - Indirectly toggled via `Window::set_ui_review_listener` in [`src/timeline.rs`](../src/timeline.rs#L234).
- **Test / smoke-check coverage**:
  - [`examples/demo-app/smoke.sh`](../examples/demo-app/smoke.sh#L87-L176): every `snapshot`, `click`, `type`, `press`, `hover`, `wait-for`, and `screenshot` goes through `engine::inspect` / `set_ui_review`.
- **Behavior & overhead when disabled**:
  - `a11y.inspecting` is `false`. `platform_active()` matches upstream `is_enabled() && active_flag.load(SeqCst)`. `review_controls` and `review_pointer_hitboxes` remain empty (cleared only when `a11y.is_active()`). View caching behaves identically to upstream (`is_inspector_picking(cx)`).
- **Public GPUI 0.3.0 API status & gap**:
  - Public GPUI only exposes `Window::is_a11y_active(&self)` and `Window::debug_a11y_tree_json(&self)`, which require the OS accessibility adapter (`active_flag`) to be active. There is no public way to populate the AccessKit tree for a single draw without triggering platform AX updates, nor to bypass view layout/paint caching during a11y inspection.
- **Candidate upstream proposal shape**:
  - `Window::with_a11y_snapshot(&mut self, cx: &mut App, f: impl FnOnce(&mut Window, &mut App) -> R) -> R` (or `Window::set_local_a11y_inspection(&mut self, enabled: bool)`) that enables local `A11y` tree construction without `platform_active()` and disables view caching during that pass.

---

### 2.3 `ui_review_frame` + `A11yDebug::review_frame`

- **Exact patch file & symbols**:
  - `src/window/a11y/debug.rs`: `pub(crate) fn A11yDebug::review_frame(&self) -> Option<(&TreeUpdate, Option<NodeId>, u64)>` returning `(last_tree_update.as_ref()?, last_gpui_focus, frame_number)`.
  - `src/window.rs`: `pub fn Window::ui_review_frame(&self) -> Option<(&accesskit::TreeUpdate, Option<accesskit::NodeId>, u64)>` returning `self.a11y.inspecting.then(|| self.a11y.debug.review_frame()).flatten()`.
- **Call sites in `gpui-pilot`**:
  - [`src/engine.rs`](../src/engine.rs#L160): `act` reads `(tree, focus, frame)` to match the guard token and dispatch actions.
  - [`src/engine.rs`](../src/engine.rs#L324): `observe_surface` reads `(tree, focused, frame)` to serialize controls and frame number.
  - [`src/timeline.rs`](../src/timeline.rs#L391): `read_frame` reads `(tree, focused, _)` for timeline state diffs.
  - [`src/timeline.rs`](../src/timeline.rs#L626): `target` reads `(tree, focus, _)` to resolve keyboard/pointer targets for platform events.
- **Test / smoke-check coverage**:
  - [`examples/demo-app/smoke.sh`](../examples/demo-app/smoke.sh#L90-L197): exercised by every `snapshot`, `wait-for`, action dispatch, and `timeline` diff assertion.
- **Behavior & overhead when disabled**:
  - When `a11y.inspecting` is `false`, `ui_review_frame()` returns `None` immediately after a single boolean check. Zero allocation or tree cloning.
- **Public GPUI 0.3.0 API status & gap**:
  - GPUI 0.3.0 only exposes `Window::debug_a11y_tree_json(&self) -> Option<String>`, which serializes to JSON string and omits the monotonic `frame_number` and direct typed `&accesskit::TreeUpdate` / `Option<accesskit::NodeId>` focus access.
- **Candidate upstream proposal shape**:
  - `pub fn Window::a11y_frame(&self) -> Option<(&accesskit::TreeUpdate, Option<accesskit::NodeId>, u64)>` (or a small `A11yFrameSnapshot` struct) when local inspection or a11y is active.

---

### 2.4 `ui_review_control` + `ReviewControl` collection in `div.rs`

- **Exact patch file & symbols**:
  - `src/window.rs`: `pub struct ReviewControl { pub id: String, pub bounds: Bounds<Pixels>, pub hitbox: Option<HitboxId>, pub handles_pointer: bool }`, `Window::review_controls: FxHashMap<accesskit::NodeId, ReviewControl>`, `pub fn Window::ui_review_control(&self, id: accesskit::NodeId) -> Option<&ReviewControl>`, `pub fn Window::ui_review_unpainted(&self, id: accesskit::NodeId) -> bool` (a real element in `a11y.node_bounds` without a `ReviewControl`; always `false` for synthetic nodes).
  - `src/elements/div.rs`: inside `Interactivity::paint` (`window.with_element_opacity`), when `window.a11y.inspecting && window.element_opacity() > 0.0`, if `global_id` maps to a `node_id` present in `window.a11y.node_bounds`, inserts a `ReviewControl` with clipped `bounds.intersect(&window.content_mask().bounds)`, leaf `id` (`global_id.last().map(ToString::to_string).unwrap_or_default()`), `hitbox.map(|hit| hit.id)`, and `handles_pointer`.
- **Call sites in `gpui-pilot`**:
  - [`src/engine.rs`](../src/engine.rs#L66): `control` looks up `window.ui_review_control(id)` to get clipped bounds and leaf `id` string.
  - [`src/engine.rs`](../src/engine.rs#L85): `control` skips nodes for which `window.ui_review_unpainted(id)` is true, so only synthetic nodes use the AccessKit-bounds fallback.
  - [`src/timeline.rs`](../src/timeline.rs#L631): `target` looks up `w.ui_review_control(*key)` for pointer target resolution (filtering by `bounds.contains(&pos)` and sorting by `!c.handles_pointer` and area).
  - [`src/timeline.rs`](../src/timeline.rs#L642): `target` looks up `w.ui_review_control(focus?)` for keyboard target `id`.
- **Test / smoke-check coverage**:
  - [`examples/demo-app/smoke.sh`](../examples/demo-app/smoke.sh#L90-L132): verifies `#inc-btn`, `#dec-btn`, `#new-task-input`, `#open-inspector-btn`, hover-revealed `#delete-task-1`, and `#gpui-pilot-prompt` visibility/bounds.
- **Behavior & overhead when disabled**:
  - Guarded by `if window.a11y.inspecting && window.element_opacity() > 0.0` in `div.rs`. When disabled, `inspecting` is `false`, so no `FxHashMap` lookups, string allocations, or insertions occur; `review_controls` stays an empty map.
- **Public GPUI 0.3.0 API status & gap**:
  - GPUI's `a11y.node_bounds` is `pub(crate)` and unclipped (`content_mask` is not intersected during `div` paint), `ElementId` leaf strings are not stored on AccessKit nodes, and `HitboxId` / pointer-listener presence are private to `Interactivity`.
- **Candidate upstream proposal shape**:
  - Populate clipped bounds + optional element ID metadata on a11y/inspection state during `Interactivity::paint` behind a single opt-in flag, or expose a `Window::a11y_control_geometry(NodeId)` query.

---

### 2.5 `ui_review_hit` + `ui_review_handles_pointer` + `review_pointer_hitboxes`

- **Exact patch file & symbols**:
  - `src/window.rs`: `Window::review_pointer_hitboxes: FxHashSet<HitboxId>`, `pub fn Window::ui_review_hit(&self, id: accesskit::NodeId, position: Point<Pixels>) -> bool` (runs `self.rendered_frame.hit_test(position)` over `hit.ids.iter().take(hit.hover_hitbox_count)`, returning `true` if `control.hitbox` is reached before any hitbox in `self.review_pointer_hitboxes`, else `false`), and `pub fn Window::ui_review_handles_pointer(&self, id: accesskit::NodeId, position: Point<Pixels>) -> bool` (returns `true` if `control.handles_pointer` is `true` or an enclosing hitbox after `control.hitbox` in `hit.ids.iter().take(hit.hover_hitbox_count)` is in `self.review_pointer_hitboxes`).
  - `src/elements/div.rs`: inside `Interactivity::paint` (when `window.a11y.inspecting && window.element_opacity() > 0.0`), computes `handles_pointer = !self.click_listeners.is_empty() || !self.mouse_down_listeners.is_empty() || self.drag_listener.is_some()`, and inserts `hit.id` into `window.review_pointer_hitboxes`.
  - Synthetic nodes (`src/element.rs`, `src/window/a11y.rs`, `Window::review_synthetic`): they have no hitbox, so `Drawable::prepaint` records how many hitboxes existed once their owner was prepainted, plus its content mask. `ui_review_hit` then rejects points outside that mask or under a later hitbox that blocks or handles the pointer.
- **Call sites in `gpui-pilot`**:
  - [`src/engine.rs`](../src/engine.rs#L54): `sample_hit_point` probes a 2D grid across control bounds using `window.ui_review_hit(id, *p)` to find an unoccluded click/hover point; `control` checks `window.ui_review_handles_pointer(id, p)` to detect `mouse_down`-only / enclosing-trigger buttons.
  - [`src/timeline.rs`](../src/timeline.rs#L632): `target` checks `w.ui_review_hit(*key, pos)` to identify the topmost unoccluded control under a platform pointer event.
- **Test / smoke-check coverage**:
  - [`examples/demo-app/smoke.sh`](../examples/demo-app/smoke.sh#L101-L132): `click`, `hover`, and modal prompt overlay (`#gpui-pilot-prompt` occluding underlying controls) exercise `ui_review_hit`.
  - `engine::tests::synthetic_controls_are_hit_only_where_nothing_blocks_them` draws real windows for the synthetic case (needs the `gpui` or `gpui-fast` feature).
- **Behavior & overhead when disabled**:
  - Guarded by `window.a11y.inspecting` in `div.rs`; `review_pointer_hitboxes` stays empty and `ui_review_hit` / `ui_review_handles_pointer` are never called.
- **Public GPUI 0.3.0 API status & gap**:
  - `Window::rendered_frame` and `HitTest` / `hover_hitbox_count` are internal to `gpui::window`, and there is no public API to map an `accesskit::NodeId` to its `HitboxId` or test pointer-occlusion in z-order.
- **Candidate upstream proposal shape**:
  - Depends on `ReviewControl` / `HitboxId` association (Hook 4); could be a method `Window::hit_test_a11y_node(&self, id: NodeId, pos: Point<Pixels>) -> bool` using `rendered_frame.hit_test(pos)`.

---

### 2.6 `ui_review_input`

- **Exact patch file & symbols**:
  - `src/window.rs`: `pub fn Window::ui_review_input(&mut self, text: &str, cx: &mut App) -> bool` (returns `false` if `!self.a11y.inspecting`; otherwise takes `self.platform_window.take_input_handler()`, calls `handler.dispatch_input(text, self, cx)`, restores `self.platform_window.set_input_handler(handler)`, and returns `true`).
- **Call sites in `gpui-pilot`**:
  - [`src/engine.rs`](../src/engine.rs#L194): `act` handles `Operation::Type { text }` by calling `w.ui_review_input(&text, cx)`.
- **Test / smoke-check coverage**:
  - [`examples/demo-app/smoke.sh`](../examples/demo-app/smoke.sh#L117-L120): `pilot click --id new-task-input && pilot type "Ship gpui-pilot" && pilot press enter`.
- **Behavior & overhead when disabled**:
  - Zero overhead when unused; returns `false` immediately if `!self.a11y.inspecting`.
- **Public GPUI 0.3.0 API status & gap**:
  - `Window::platform_window` is private, and `Window::dispatch_keystroke` only dispatches key events rather than IME/text-input commits (`InputHandler::dispatch_input`). Public callers cannot programmatically commit arbitrary UTF-8 text into the active `EntityInputHandler`.
- **Candidate upstream proposal shape**:
  - `pub fn Window::dispatch_text_input(&mut self, text: &str, cx: &mut App) -> bool` (without needing to gate on `a11y.inspecting`, usable by any test or automation harness).

---

### 2.7 `set_ui_review_listener` + input/draw hooks

- **Exact patch file & symbols**:
  - `src/window.rs`:
    - `pub type UiReviewListener = fn(&Window, Option<&PlatformInput>, &mut App);`
    - `Window::review_listener: Option<UiReviewListener>` (initialized `None`)
    - `pub fn Window::set_ui_review_listener(&mut self, listener: Option<UiReviewListener>)` (stores listener and calls `self.set_ui_review(listener.is_some())`)
    - `Window::new` (`on_input` closure): if `window.review_listener` is `Some(listener)`, calls `listener(window, Some(&event), cx)` before `window.dispatch_event(event, cx)`.
    - `Window::draw`: if `self.review_listener` is `Some(listener)`, calls `listener(self, None, cx)` after `draw_duration` recording and before `arena_scope.exit`.
- **Call sites in `gpui-pilot`**:
  - [`src/timeline.rs`](../src/timeline.rs#L234): `listener` enables/disables `on_event` on primary and overlay windows.
  - [`src/timeline.rs`](../src/timeline.rs#L247-L262): `on_event` records platform inputs (`Some(input)`) and schedules post-draw observation (`None` or non-move/scroll inputs).
- **Test / smoke-check coverage**:
  - [`examples/demo-app/smoke.sh`](../examples/demo-app/smoke.sh#L78-L85,L178-L197): `--follow` attaches the timeline listener, asserts `timeline.jsonl` initial `start` event, sequential `seq`, `pilot` inputs, `diff.changed` (`count-label`), `diff.added` (`delete-task-1`), and `timeline.html` / `timeline.md` outputs.
- **Behavior & overhead when disabled**:
  - `review_listener` is `None`. Overhead is a single `Option<fn(...)>` pointer check (`if let Some(listener)`) per platform input event and per `Window::draw`.
- **Public GPUI 0.3.0 API status & gap**:
  - GPUI has `Window::observe_window_activation` / `on_focus_in` etc., and `App::observe_keystrokes`, but no per-window hook that receives both raw `PlatformInput` before dispatch and post-draw completion notifications.
- **Candidate upstream proposal shape**:
  - Two small standard observer hooks (or a single `WindowObserver` trait / callback registration): `Window::on_platform_input` and `Window::on_after_draw`, decoupled from `a11y.inspecting`.

---

## 3. Recommended First Small Upstream GPUI Proposal

**Recommendation**: **Hook 6 (`Window::dispatch_text_input`, currently `ui_review_input`)** or **Hook 2+3 (`Window::with_a11y_snapshot` / `a11y_frame`, currently `set_ui_review` + `ui_review_frame`)**.

If optimizing for **narrowest scope, highest integration payoff, and minimal disabled overhead**:

1. **First PR (narrowest & self-contained): `Window::dispatch_text_input(&mut self, text: &str, cx: &mut App) -> bool`** (Hook 6)
   - **Scope**: ~5 lines in `src/window.rs`, no new fields on `App` or `Window`, no changes to `div.rs`, `view.rs`, or `a11y.rs`.
   - **Disabled overhead**: Literally zero (no fields, no runtime branches on hot paths).
   - **Payoff**: Removes the need to expose `platform_window` or fake keystrokes for Unicode/IME text entry in GPUI tests and external automation tools.
   - **Upstream PR kit**: [`patches/upstream/README.md`](../patches/upstream/README.md) · [`0001-window-dispatch-text-input.patch`](../patches/upstream/0001-window-dispatch-text-input.patch)

2. **Second PR (highest automation payoff): Local-only `A11y` inspection + `a11y_frame` (Hooks 2 + 3)**
   - **Scope**: `src/window.rs`, `src/window/a11y.rs`, `src/window/a11y/debug.rs`, and 2 lines in `src/view.rs`.
   - **Disabled overhead**: One `bool` (`inspecting`) on `A11y`; zero change to normal rendering or platform AX behavior.
   - **Payoff**: Eliminates the need for `gpui-pilot` (and any headless test runner) to activate macOS VoiceOver/AX just to inspect the live UI tree and focus state.
