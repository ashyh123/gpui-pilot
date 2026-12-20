# Upstream GPUI PR Kit #1: `Window::dispatch_text_input`

> **Status:** Submitted upstream as [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841) (`5d05559`). Note: Zed requires signing the [Zed CLA](https://zed.dev/cla) before merge.

Patch: [`0001-window-dispatch-text-input.patch`](./0001-window-dispatch-text-input.patch)

- **Target crate**: `gpui 0.3.0` (crates.io layout: `src/window.rs`, blob `1e993e6`).
- **Upstream monorepo path**: In `zed-industries/gpui`, the same file lives at `crates/gpui/src/window.rs`. Apply with `git apply --directory=crates/gpui 0001-window-dispatch-text-input.patch` (or adjust the `a/`/`b/` prefix to `crates/gpui/src/window.rs` when opening the PR).
- **Replaces in `gpui-pilot`**: Hook 6 (`Window::ui_review_input`) in [`../gpui-0.3.0.patch`](../gpui-0.3.0.patch), decoupled from `a11y.inspecting`.

---

## Verification (`git apply --check`)

Verified against an unmodified `gpui-0.3.0.crate` tarball from the Cargo cache:

```sh
git apply --check patches/upstream/0001-window-dispatch-text-input.patch
```

Result: exits `0` (`src/window.rs | 14 ++++++++++++++`, `1 file changed, 14 insertions(+)`).

---

## Copy-Paste Upstream PR Description

### Title

```text
gpui: Add Window::dispatch_text_input for IME/UTF-8 text commits
```

### Summary

Adds a small public helper on `Window` right next to `Window::dispatch_keystroke`:

```rust
/// Commit UTF-8 text through the active [`InputHandler`], matching the path
/// used for IME and platform text-input commits.
///
/// Returns `true` if an input handler was installed and received the text,
/// or `false` if no input handler is currently active.
pub fn dispatch_text_input(&mut self, text: &str, cx: &mut App) -> bool {
    let Some(mut input_handler) = self.platform_window.take_input_handler() else {
        return false;
    };
    input_handler.dispatch_input(text, self, cx);
    self.platform_window.set_input_handler(input_handler);
    true
}
```

### Motivation

`Window::platform_window` is private, so external callers (integration tests, UI automation harnesses, and accessibility/review tools) have no public way to commit text through the active `InputHandler` the way platform IME and text-input events do.

Today, the only public alternative is `Window::dispatch_keystroke`, which:
- operates one keystroke at a time instead of committing an arbitrary UTF-8 string (e.g. CJK, emoji, or composed IME phrases), and
- routes through keybindings and `KeyDownEvent` propagation before reaching `InputHandler::dispatch_input`.

This helper reuses the exact `take_input_handler` -> `dispatch_input` -> `set_input_handler` sequence already used in `Window::dispatch_keystroke` and `Window::replay_pending_input`.

### Disabled-Path Overhead Proof

- **New struct fields**: `0` (no changes to `App`, `Window`, `A11y`, or any element state).
- **New runtime branches on hot paths**: `0` (no changes to layout, paint, `draw`, `dispatch_event`, or `div.rs`).
- **Touched files**: `src/window.rs` only (`+14` lines, single additive `pub fn` method; in Zed monorepo: `crates/gpui/src/window.rs`).
- **Behavioral change to existing callers**: None. Code is only executed when a caller explicitly invokes `window.dispatch_text_input(text, cx)`.

### Minimal Test Example

```rust
#[gpui::test]
fn dispatch_text_input_commits_utf8_to_active_input_handler(cx: &mut TestAppContext) {
    struct TestInput {
        focus_handle: FocusHandle,
        text: String,
    }

    impl Render for TestInput {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let focus_handle = self.focus_handle.clone();
            let view = cx.entity().clone();
            div().size_full().track_focus(&self.focus_handle).child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, view),
                            cx,
                        );
                    },
                )
                .size_full(),
            )
        }
    }

    impl EntityInputHandler for TestInput {
        fn text_for_range(
            &mut self,
            _range: std::ops::Range<usize>,
            _adjusted_range: &mut Option<std::ops::Range<usize>>,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> Option<String> {
            Some(self.text.clone())
        }

        fn selected_text_range(
            &mut self,
            _ignore_disabled_input: bool,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> Option<UTF16Selection> {
            None
        }

        fn marked_text_range(
            &self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> Option<std::ops::Range<usize>> {
            None
        }

        fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

        fn replace_text_in_range(
            &mut self,
            _range: Option<std::ops::Range<usize>>,
            text: &str,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) {
            self.text.push_str(text);
        }

        fn replace_and_mark_text_in_range(
            &mut self,
            _range: Option<std::ops::Range<usize>>,
            _new_text: &str,
            _new_selected_range: Option<std::ops::Range<usize>>,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) {}

        fn bounds_for_range(
            &mut self,
            _range_utf16: std::ops::Range<usize>,
            _element_bounds: Bounds<Pixels>,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> Option<Bounds<Pixels>> {
            None
        }

        fn character_index_for_point(
            &mut self,
            _point: crate::Point<Pixels>,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> Option<usize> {
            None
        }
    }

    let window = cx.add_window(|_, cx| TestInput {
        focus_handle: cx.focus_handle(),
        text: String::new(),
    });
    let view = window.root(cx).unwrap();
    let window = AnyWindowHandle::from(window);

    // No focus / no active input handler -> returns false.
    let handled = cx
        .update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            window.dispatch_text_input("你好", cx)
        })
        .unwrap();
    assert!(!handled);

    // With focused input handler -> commits UTF-8 text and returns true.
    let handled = cx
        .update_window(window, |_, window, cx| {
            let focus_handle = view.read(cx).focus_handle.clone();
            window.focus(&focus_handle, cx);
            window.draw(cx).clear(cx);
            window.dispatch_text_input("hello 你好 👋", cx)
        })
        .unwrap();
    assert!(handled);
    assert_eq!(view.read_with(cx, |v, _| v.text.as_str()), "hello 你好 👋");
}
```

---

## Checklist: Removing Hook 6 in `gpui-pilot` After Upstream Merge

- [ ] Bump the minimum supported `gpui` version / patch target to the release containing `Window::dispatch_text_input`.
- [ ] Replace `w.ui_review_input(&text, cx)` in [`../../src/engine.rs`](../../src/engine.rs#L202) with `w.dispatch_text_input(&text, cx)`.
- [ ] Remove the `ui_review_input` hunk from [`../gpui-0.3.0.patch`](../gpui-0.3.0.patch) (and legacy `patches/gpui-ui-review.patch` if still maintained).
- [ ] Re-run `python3 scripts/prepare-gpui.py --check examples/demo-app` and `examples/demo-app/smoke.sh` (verifies `click --id new-task-input`, `type`, and `press enter`).
- [ ] Run `cargo test` across `gpui-pilot`.
- [ ] Update [`../../docs/patch-inventory.md`](../../docs/patch-inventory.md) to mark Hook 6 as upstreamed / removed.

---

## Next Candidate: Upstream PR #2

See [`PR-2-local-a11y-inspection.md`](./PR-2-local-a11y-inspection.md) and [`0002-local-a11y-frame-inspection.patch`](./0002-local-a11y-frame-inspection.patch) for the complete kit (Hooks 2 + 3 in [`../../docs/patch-inventory.md`](../../docs/patch-inventory.md)):

- **Scope**: `src/view.rs`, `src/window.rs`, `src/window/a11y.rs`, and `src/window/a11y/debug.rs` (`47 insertions(+), 5 deletions(-)`).
- **Goal**: Let callers build and read the latest AccessKit `TreeUpdate`, actual GPUI focused `NodeId`, and monotonic frame number locally without activating the OS assistive-technology adapter (e.g. macOS VoiceOver/AX) and without reading stale cached view layout/paint.
- **Disabled-path overhead**: One `bool` (`inspecting`) on `A11y`, defaulting to `false`; no change to normal rendering or platform AX behavior when inactive.
