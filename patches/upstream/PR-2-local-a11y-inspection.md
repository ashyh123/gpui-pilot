# Upstream GPUI PR Kit #2: Local A11y Frame Inspection

> **Status:** Ready to submit (independent of [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841); applies cleanly standalone or stacked after #841). Not yet opened upstream. Note: Zed requires signing the [Zed CLA](https://zed.dev/cla) before merge.

Patch: [`0002-local-a11y-frame-inspection.patch`](./0002-local-a11y-frame-inspection.patch)

- **Target crate**: `gpui 0.3.0` (crates.io layout: `src/view.rs` blob `8173b28`, `src/window.rs` blob `1e993e6`, `src/window/a11y.rs` blob `882e661`, `src/window/a11y/debug.rs` blob `e184c3f`).
- **Upstream monorepo paths**: In `zed-industries/gpui`, the same files live at:
  - `crates/gpui/src/view.rs`
  - `crates/gpui/src/window.rs`
  - `crates/gpui/src/window/a11y.rs`
  - `crates/gpui/src/window/a11y/debug.rs`
  Apply with `git apply --directory=crates/gpui 0002-local-a11y-frame-inspection.patch` (or adjust the `a/`/`b/` prefixes when opening the PR).
- **Replaces in `gpui-pilot`**: Hooks 2 + 3 (`Window::set_ui_review`, `A11y::inspecting`, `A11y::platform_active`, `A11y::sync_active_flag`, `view.rs` cache bypass, `Window::ui_review_frame`, and `A11yDebug::review_frame`) in [`../gpui-0.3.0.patch`](../gpui-0.3.0.patch), decoupled from Hooks 4, 5, 6, and 7 (`review_controls`, `review_pointer_hitboxes`, `review_listener`, and `ui_review_input`).

---

## Verification (`git apply --check`)

Verified against an unmodified `gpui-0.3.0.crate` tarball unpacked from the local Cargo cache:

### Standalone

```sh
git apply --check --stat patches/upstream/0002-local-a11y-frame-inspection.patch
```

Result: exits `0` (`4 files changed, 47 insertions(+), 5 deletions(-)`):

```text
 src/view.rs              |  4 ++--
 src/window.rs            | 29 ++++++++++++++++++++++++++++-
 src/window/a11y.rs       | 11 +++++++++--
 src/window/a11y/debug.rs |  8 ++++++++
 4 files changed, 47 insertions(+), 5 deletions(-)
```

### Stacked with PR #1 (`0001-window-dispatch-text-input.patch`)

```sh
git apply --check --stat \
  patches/upstream/0001-window-dispatch-text-input.patch \
  patches/upstream/0002-local-a11y-frame-inspection.patch
```

Result: exits `0` with zero context or line conflicts. Applying both in sequence yields:

```text
 src/view.rs              |  4 ++--
 src/window.rs            | 43 ++++++++++++++++++++++++++++++++++++++++++-
 src/window/a11y.rs       | 11 +++++++++--
 src/window/a11y/debug.rs |  8 ++++++++
 4 files changed, 61 insertions(+), 5 deletions(-)
```

(`0001` inserts at `src/window.rs:6585`; `0002` edits `src/window.rs:4560` and `src/window.rs:8042`.)

### Monorepo Directory Prefix

```sh
git apply --check --directory=crates/gpui patches/upstream/0002-local-a11y-frame-inspection.patch
```

Result: exits `0`.

---

## Copy-Paste Upstream PR Description

### Title

```text
gpui: Add local accessibility frame inspection without platform AX activation
```

### Summary

Adds two minimal public methods on `Window` alongside `is_a11y_active` and `debug_a11y_tree_json`, backed by a single `inspecting: bool` flag on `A11y`:

```rust
/// Enable or disable local accessibility tree inspection for this window.
///
/// While enabled, each draw builds the AccessKit [`accesskit::TreeUpdate`]
/// and retains it for [`Window::a11y_frame`] without sending updates to the
/// platform accessibility adapter. View layout and paint caching are also
/// bypassed so the captured tree reflects the live element hierarchy.
pub fn set_local_a11y_inspection(&mut self, enabled: bool) {
    if self.a11y.inspecting != enabled {
        self.a11y.inspecting = enabled;
        self.refresh();
    }
}

/// Returns the last captured accessibility [`accesskit::TreeUpdate`], the
/// focused GPUI [`accesskit::NodeId`] (if any), and the monotonic frame
/// counter while local accessibility inspection is enabled.
pub fn a11y_frame(
    &self,
) -> Option<(&accesskit::TreeUpdate, Option<accesskit::NodeId>, u64)> {
    self.a11y
        .inspecting
        .then(|| self.a11y.debug.a11y_frame())
        .flatten()
}
```

Supporting internal changes:

- `A11y` (`src/window/a11y.rs`): adds `pub(crate) inspecting: bool` (default `false`), makes `debug` `pub(crate)`, extracts `platform_active(&self) -> bool`, and updates `sync_active_flag` to `self.inspecting || self.platform_active()`.
- `A11yDebug` (`src/window/a11y/debug.rs`): adds `pub(crate) fn a11y_frame(&self) -> Option<(&TreeUpdate, Option<NodeId>, u64)>` returning `(self.last_tree_update.as_ref()?, self.last_gpui_focus, self.frame_number)`.
- `Window::draw_roots` (`src/window.rs`): gates `should_send_a11y_update` on `&& self.a11y.platform_active()` so enabling local inspection builds and retains the `TreeUpdate` without pushing updates to the OS accessibility adapter (while preserving normal delivery when the OS adapter is active).
- `request_layout_view` and `paint_view` (`src/view.rs`): sets `caching_disabled = window.is_inspector_picking(cx) || window.a11y.inspecting` so inspected frames do not reuse stale cached view layout/paint.

### Motivation

Today, GPUI only builds an AccessKit `TreeUpdate` when the OS accessibility adapter sets `active_flag` (for example, macOS VoiceOver). Its only public inspection method, `Window::debug_a11y_tree_json`, returns a formatted JSON `String` with ephemeral node IDs and omits direct typed access to `&accesskit::TreeUpdate`, the focused `accesskit::NodeId`, and the monotonic `frame_number`.

External UI verification harnesses, accessibility linters, and headless integration tests need to:
1. Build and read the live AccessKit tree and focus state without enabling OS assistive technology (which alters platform behavior and triggers global AX IPC).
2. Read typed `&accesskit::TreeUpdate`, focused `Option<accesskit::NodeId>`, and monotonic frame number without cloning or JSON round-tripping.
3. Bypass view layout/paint caching during inspection so newly enabled inspection reflects the live element hierarchy rather than cached view output.

### Design Notes for Reviewers

- **`force_disabled` interaction**: `sync_active_flag` sets `self.inspecting || self.platform_active()`. When `Application::new_inaccessible()` is used, `platform_active()` remains `false`, so no platform AccessKit APIs (`a11y_init` / `a11y_tree_update`) are ever called, while local in-process inspection can still run. Existing behavior when `inspecting == false` is unchanged (including `accessibility_enabled_is_independent_of_activation`).
- **`a11y_frame` gating**: `Window::a11y_frame` returns `None` immediately when `self.a11y.inspecting` is `false`, avoiding exposing stale frames from an earlier inspection session. If maintainers prefer parity with `debug_a11y_tree_json` (which also reads frames captured while only platform AX is active), the gate can be dropped to `self.a11y.debug.a11y_frame()`.
- **Optional scoped helper**: This patch intentionally omits a closure helper (`with_local_a11y_inspection`) to keep the diff minimal; callers with persistent subscriptions need the `set_local_a11y_inspection(bool)` toggle directly.

### Disabled-Path Overhead Proof

- **New struct fields**: One `bool` (`inspecting: bool`, default `false`) on `A11y` (per-window). Zero changes to `App`, `Window`, or element state structs.
- **Hot-path branches when disabled**:
  - `A11y::sync_active_flag`: one `bool` check (`false`) before the existing `platform_active()` check.
  - `Window::draw_roots`: `should_send_a11y_update` is only evaluated when `a11y_active_start_of_frame && a11y_active_end_of_frame` is already `true`; zero added work when platform a11y is inactive.
  - `src/view.rs` (`request_layout_view`, `paint_view`): one `bool` OR with the existing `window.is_inspector_picking(cx)`.
  - `Window::a11y_frame`: returns `None` immediately when `inspecting` is `false`; zero cloning or allocation.
- **Touched files**: 4 files (`src/view.rs`, `src/window.rs`, `src/window/a11y.rs`, `src/window/a11y/debug.rs`), `47 insertions(+), 5 deletions(-)` (131 diff lines).
- **Behavioral change to existing callers**: None. When `set_local_a11y_inspection(true)` has not been called, `inspecting` stays `false`, rendering/caching behavior is identical, and OS accessibility adapter updates behave identically.

### Minimal Test Example

```rust
#[gpui::test]
fn local_a11y_inspection_captures_frame_without_platform_adapter(cx: &mut TestAppContext) {
    struct TestView {
        focus_handle: FocusHandle,
    }

    impl Render for TestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .id("save-btn")
                    .role(accesskit::Role::Button)
                    .track_focus(&self.focus_handle),
            )
        }
    }

    let window = cx.add_window(|_, cx| TestView {
        focus_handle: cx.focus_handle(),
    });
    let view = window.root(cx).unwrap();
    let window = AnyWindowHandle::from(window);

    // Disabled by default: a11y_frame returns None.
    let initial = cx
        .update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            assert!(!window.is_a11y_active());
            window.a11y_frame().is_some()
        })
        .unwrap();
    assert!(!initial);

    // Enabled: draws capture TreeUpdate, focused NodeId, and incrementing frame counter.
    let (node_count, has_focus, frame_1, frame_2) = cx
        .update_window(window, |_, window, cx| {
            let focus_handle = view.read(cx).focus_handle.clone();
            window.focus(&focus_handle, cx);
            window.set_local_a11y_inspection(true);
            window.draw(cx).clear(cx);
            let (tree, focus, frame_1) = window.a11y_frame().expect("captured first frame");
            let node_count = tree.nodes.len();
            let has_focus = focus.is_some();

            window.draw(cx).clear(cx);
            let (_, _, frame_2) = window.a11y_frame().expect("captured second frame");

            window.set_local_a11y_inspection(false);
            assert!(window.a11y_frame().is_none());
            (node_count, has_focus, frame_1, frame_2)
        })
        .unwrap();
    assert!(node_count > 1);
    assert!(has_focus);
    assert!(frame_2 > frame_1);
}
```

---

## Checklist: Removing Hooks 2 + 3 in `gpui-pilot` After Upstream Merge

- [ ] Bump the minimum supported `gpui` version / patch target to the release containing `Window::set_local_a11y_inspection` and `Window::a11y_frame`.
- [ ] Replace `window.set_ui_review(true)` / `window.set_ui_review(false)` in [`../../src/engine.rs`](../../src/engine.rs#L44-L47) with `window.set_local_a11y_inspection(...)` (keep `review_controls` / `review_pointer_hitboxes` clearing tied to Hook 4/5 if those remain patched).
- [ ] Replace `w.ui_review_frame()` / `window.ui_review_frame()` in:
  - [`../../src/engine.rs`](../../src/engine.rs#L183)
  - [`../../src/engine.rs`](../../src/engine.rs#L344)
  - [`../../src/timeline.rs`](../../src/timeline.rs#L391)
  - [`../../src/timeline.rs`](../../src/timeline.rs#L626)
  with `a11y_frame()`.
- [ ] Update Hook 7 (`set_ui_review_listener` in [`../../src/timeline.rs`](../../src/timeline.rs#L234)) to call `self.set_local_a11y_inspection(listener.is_some())` (or pair with upstreamed listener hooks).
- [ ] Remove the Hook 2 + 3 hunks from [`../gpui-0.3.0.patch`](../gpui-0.3.0.patch) (`src/view.rs`, `src/window/a11y.rs`, `src/window/a11y/debug.rs`, and the `should_send_a11y_update` / `set_ui_review` / `ui_review_frame` hunks in `src/window.rs`), leaving only still-unmerged Hooks (1, 4, 5, 7, and 6 until #841 lands).
- [ ] Re-run `python3 scripts/prepare-gpui.py --check examples/demo-app` and `examples/demo-app/smoke.sh`.
- [ ] Run `cargo test` across `gpui-pilot`.
- [ ] Update [`../../docs/patch-inventory.md`](../../docs/patch-inventory.md) to mark Hooks 2 and 3 as upstreamed / removed.
