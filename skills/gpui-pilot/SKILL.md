---
name: gpui-pilot
description: Inspect, drive, and verify native macOS GPUI desktop apps through the GPUI Pilot MCP server or CLI. Use when running vibe-coding edit-build-verify loops, checking UI layout/focus/accessibility issues, or validating real interactions against a development build.
---

# GPUI Pilot

GPUI Pilot is the Playwright MCP / Chrome DevTools MCP for the GPUI ecosystem: an IDE / Coding Agent plugin backed by an ultra-thin native GPUI base limited to five primitives (**Observe**, **Act**, **Capture**, **Wait/Verify**, **Guard**).

Keep higher-level workflows in the Agent layer instead of adding crawlers or heuristics to the host. Prefer MCP tools (`ui_*`) when connected, and fall back to the `gpui-pilot` CLI for discovery (`ps`) and ID health checks (`doctor`).

For IDE setup templates, see [docs/ide-mcp.md](../../docs/ide-mcp.md). For host embedding, see [docs/embedding.md](../../docs/embedding.md). For full CLI/MCP schemas, see [docs/reference.md](../../docs/reference.md).

## Step 1: Zero-Socket Setup and Discovery

1. **Launch a development build with Pilot enabled.** The app must include `--features pilot` and call `PilotServer::start_from_env(cx)` (see [docs/embedding.md](../../docs/embedding.md)). Release builds (`#[cfg(not(debug_assertions))]`) return `Ok(None)` and keep the socket closed.
   ```sh
   GPUI_PILOT=1 cargo run --features pilot --config "$PILOT_CONFIG"
   ```
   `GPUI_PILOT=1` (or `GPUI_PILOT_SOCKET=auto`) creates a private same-user Unix socket automatically. Use `GPUI_PILOT_SOCKET=/abs/path/to/app.sock` only when you need a fixed path.

2. **Check live instances without copying sockets:**
   ```sh
   gpui-pilot ps
   ```
   If multiple instances are running, note the target `pid`, `app`, or `socket`.

3. **Configure `.mcp.json` with auto-discovery:**
   ```json
   {
     "mcpServers": {
       "gpui-pilot": {
         "command": "gpui-pilot",
         "args": ["--mcp"]
       }
     }
   }
   ```
   When multiple apps run at once, pass `"--app", "<name>"`, `"--pid", "<pid>"`, or `"--socket", "<path>"` in `args`.

## Step 2: Vibe-Coding Live Verification Loop

Run this loop on every UI change:

1. **Observe compactly first.** Call `ui_snapshot` with `{ "format": "compact" }`.
   - Compact output keeps `ref`, `Role#id`, `name`, `value`, `hit`, `clickable`, `toggled`, `focused`, `disabled`, and `expanded` with far fewer tokens than full JSON.
   - To wait for an asynchronous update after an action, pass `{ "since": <rev>, "format": "compact" }` and reuse the new `rev`.
2. **Capture native visual evidence.** Call `ui_screenshot` when layout, clipping, contrast, or custom drawing matters. It returns both a text summary (including `screenshot_path`) and a native MCP `image` content block (`image/png`) directly in your context.
3. **Act with an inline `expect` postcondition.** Call `ui_click`, `ui_type`, or `ui_press` (plus `ui_hover`, `ui_drag`, `ui_scroll`, `ui_resize`) with `expect` whenever you know the expected result:
   ```json
   {
     "target": { "id": "save-btn", "role": "Button" },
     "expect": { "target": { "id": "toast", "contains": "Saved" }, "timeout": 3 }
   }
   ```
   - Input is dispatched **once**; only observations are retried. Never blindly re-send an ambiguous action.
   - On `Expected one visible target, found N`, read the listed candidates, parent container, and `within` / `name` / `ref` hints to disambiguate in the next turn. On `found 0`, inspect the closest candidates (disabled, occluded, or typo).
   - Non-password `TextInput`, `MultilineTextInput`, and `SearchInput` are supported. `PasswordInput` is intentionally blocked. `Warning` / `Critical` prompts block blind `enter` auto-confirm.
4. **Edit, rebuild, restart, and re-verify.** After modifying Rust code and restarting the app, keep using the same MCP connection—`LazySession` automatically re-discovers the new PID/socket on the next tool call. Always take a fresh `ui_snapshot(format="compact")` first because snapshot refs from the previous process are invalid.

## Step 3: Quality Walkthrough with Thin Primitives

Use the existing primitives to catch real UI regressions before finishing a change:

1. **ID stability and duplicates:** Run `gpui-pilot doctor` (add `--app`, `--pid`, or `--socket` if needed). Fix duplicate interactive IDs and unstable IDs (missing, digits-only, or `.rs:<line>` source-location IDs).
2. **Modal/dialog focus restoration:** Record the focused trigger before opening a dialog, close the dialog (`ui_press` `escape` or click Cancel/Close), and verify focus returns to the expected control using `ui_snapshot(format="compact")` or `expect: { "focus": "<expected-id>" }`.
3. **Narrow-viewport clipping and overlap:** Resize to a tight window with `ui_resize({ "width": 420, "height": 320 })`, call `ui_screenshot` and `ui_snapshot(format="compact")`, and inspect for truncated labels, overlapping controls, or unreachable buttons. Resize back to the original dimensions when done.
4. **Occluded interactive controls:** Scan the compact snapshot for controls marked `clickable` with `hit=false` (or run `gpui-pilot find --hit=false`). Inspect why pointer hit-testing is blocked (overlay, clipping, z-order, or zero-size bounds).

## Step 4: Anti-False-Positive Discipline

- **Verify a known failure fails first.** Before trusting a passing check, run one assertion that must fail (for example, an impossible `name`, `count`, or `focus`) and confirm it returns `isError: true` (or a non-zero CLI exit code).
- **Never treat `dispatched` as `verified`.** `dispatched` only means GPUI accepted the input event and a frame settled. Confirm the real outcome via `expect` / `ui_expect` / `ui_wait_for` (`verified` / `waited`), inspect `diff`, and check `ui_screenshot` for visual changes.
- **Check `window` and `window_closed` in multi-window flows.** Call `ui_windows` and `ui_select_window` explicitly when more than one window is open. After closing a window, inspect `window_closed` and `selected_window`. If a pinned window closes before an inline `expect` finishes, Pilot rejects verification instead of passing on another window; if `selection_required: true` is returned, call `ui_select_window` (`<id>` or `null`) before taking fresh refs.
