# gpui-pilot

Standalone UI inspection, guarded input dispatch, premultiplied overlay compositing, Unix-socket RPC server, CLI, and MCP server for [GPUI](https://github.com/zed-industries/zed) desktop applications.

Licensed under `MIT OR Apache-2.0`.

## Why gpui-pilot

Testing and automating native GPUI apps usually forces a choice between fragile pixel coordinates or bespoke per-app test harnesses. `gpui-pilot` gives any GPUI app a single, safe automation layer:

- **Semantic tree + snapshot refs** — inspect live roles, IDs, accessible names, bounds, focus, and state without OCR.
- **Guarded dispatch & wire hardening** — every action carries an opaque `(surface, token)` guard so stale clicks against a changed layout fail fast instead of hitting the wrong control. Single-write action dispatch never retries an ambiguous write, and `SocketClient` enforces strict reply-envelope/schema validation with bounded timeouts.
- **Inline `expect` & `snapshot(since)`** — attach `expect` postconditions directly to action commands/MCP tools (retrying observations only and reporting `outcome`: `not_sent`, `unknown`, `rejected`, `dispatched`, `verified`), or pass `since` to `snapshot` / `ui_snapshot` to wait for semantic UI changes.
- **Overlay-aware screenshots** — composite primary windows and floating overlays (menus, popovers, prompts) with premultiplied alpha.
- **Zero-boilerplate embedding** — `PilotServer::start_default` binds a private `0600` Unix socket with same-UID peer verification (`getpeereid` on macOS/BSD, `SO_PEERCRED` on Linux).
- **Scriptable CLI & MCP** — drive apps from shell commands, strongly-typed Rust tests, interactive JSONL, or any MCP-compatible agent.

## Follow a GPUI window

With an opted-in development host running, use a dedicated local connection and a fresh output directory:

```sh
gpui-pilot --socket "$GPUI_PILOT_SOCKET" --follow --out ./review-01
```

Add `--window <id>` to pin a specific non-private window. Subscribe once per window. The command streams one event per line to stdout, writes `timeline.jsonl`, `timeline.md`, and a filterable offline `timeline.html` with private permissions, and stops when the window closes or the process exits. Refresh the HTML view to see new rows.

- `platform` identifies GPUI platform input (synthetic OS input also takes this path). `pilot` identifies guarded automation. `gpui` reports initial controls, structural changes, focus, and closure. The last preceding input number in `after_input` only expresses ordering; verify results separately.
- The stream omits typed characters, labels, raw text, URLs, and screenshots. Use non-sensitive stable control IDs, and only opt in safe state fields through `UiReviewHost::timeline_state`. Existing action journals and explicit screenshots can contain sensitive data.
- Rapid `ScrollWheel` events on the same `(surface, target, unit)` are throttled (100 ms) and coalesced in-place (summing `dx`/`dy` and incrementing `data.coalesced`) without dropping events or breaking `t_us` monotonicity. Oversized events preserve non-null `layer`, `focus`, `focused`, and `state` metadata alongside `data.truncated: true` while redacting sensitive payloads.
- Rust callers can use `client::follow::TimelineReader` with a dedicated connected client after `hello`. Each `read()` waits for an event or a 1-second heartbeat; no idle snapshot polling is needed. A per-stream queue holds up to 128 events. Once a closed stream has been drained, starting a new `timeline` on the same connection cleans up the finished stream automatically. Check `dropped_before` and `data.truncated`, and obtain a new snapshot on a separate connection when coverage is incomplete.
- Hosts using a custom socket should route the `timeline` operation to `timeline::request` with a unique `u64` connection ID, then call `timeline::disconnect` on EOF. Keep these hooks in development builds. Apply `patches/gpui-ui-review.patch` first, then `patches/gpui-ui-timeline.patch`.

## Architecture

```
┌──────────────────────────────────────────────┐
│  GPUI App                                    │
│  ┌─────────────┐   ┌──────────────────────┐  │
│  │ SimpleHost  │◄──┤ PilotServer (engine) │  │
│  │ or custom   │   │ + compositor         │  │
│  │ UiReviewHost│   │ + prompt builder     │  │
│  └─────────────┘   └──────────┬───────────┘  │
│                               │ Unix socket  │
└───────────────────────────────┼──────────────┘
                                │ (0600, same-UID)
┌───────────────────────────────▼──────────────┐
│  gpui-pilot Client / CLI / MCP               │
│  SocketClient · Session · LazySession        │
│  Locator / WaitState / Expectation           │
│  CLI subcommands · JSONL shell · stdio MCP   │
└──────────────────────────────────────────────┘
```

| Module | Purpose |
| --- | --- |
| `protocol` | Wire operations (`deny_unknown_fields`), guard tokens, snapshot refs, semantic selectors (`find`, `within`, `contains`, `disabled`), `diff`, and `matches`. |
| `compositor` | Premultiplied RGBA layer compositing with offset and clipping, plus base64 PNG encoding. |
| `locator` | Strongly-typed `Locator`, `WaitState`, and `Expectation` builders. |
| `server` | Cross-platform `UnixRpcServer` (`--no-default-features` safe) and macOS GPUI `PilotServer` / `PilotServerBuilder`. |
| `host` | `UiReviewHost` trait (`primary_layer()`, `guard_context()`), `HostSurface`, `OverlaySurface`, and zero-boilerplate `SimpleHost`. |
| `prompt` | Accessible GPUI modal prompt builder (`install_prompt_builder`) replacing native `NSAlert` sheets during offscreen/automated runs. |
| `engine` | Scene inspection, 2D fallback hit-testing, guarded pointer/keyboard/text/scroll/drag/resize dispatch, and background PNG encoding. |
| `client` | Hardened `SocketClient` (`wire`), `observe` (`Expectation`, `snapshot(since)`), stateful `Session` (writes `report.md`, `steps.json`, PNGs), typed locator methods, and reconnecting `LazySession`. |
| `mcp` | Stdio MCP JSON-RPC 2.0 server framing with 16 `ui_*` tools (including inline `expect` and `ui_snapshot` `since`). |
| `bin/gpui_pilot.rs` | Standalone CLI, interactive/`--batch` JSONL shell, and lazy stdio MCP server. |

## 3-Line GPUI Integration

```rust
use gpui_pilot::PilotServer;

// Inside your GPUI app startup closure once a window exists:
let _pilot = PilotServer::start_default("/tmp/my-app-pilot.sock", cx)
    .expect("start gpui-pilot server");
```

Keep the returned `PilotServerHandle` alive for as long as you want automation enabled; dropping it stops the accept loop and removes the socket file. For custom window enumeration, overlay layers, primary layer naming (`primary_layer()`), or stable guard identity fields (`guard_context()`), implement `UiReviewHost` and use `PilotServer::start(...)` or `PilotServerBuilder`.

## Typed `Locator` Rust API

```rust
use gpui_pilot::{
    client::{Session, SocketClient},
    Expectation, Locator, WaitState,
};
use std::path::Path;
use std::time::Duration;

let client = SocketClient::connect(Path::new("/tmp/my-app-pilot.sock"), "pilot")?;
let mut session = Session::new(client, "target/gpui-pilot".into())?;

let save_btn = Locator::id("save")
    .with_role("Button")
    .within(Locator::id("toolbar"));

session.snapshot()?;
session.type_into(&Locator::id("name-input"), "Draft v1")?;
session.click_locator(&save_btn)?;
session.wait_for_locator(&Locator::id("toast"), WaitState::Visible, Duration::from_secs(5))?;

session.expect_condition(
    &Expectation::new()
        .layer("primary")
        .state_eq("saved", true)
        .target(save_btn)
        .count(1)
        .timeout(Duration::from_secs(3)),
)?;
```

All legacy `Value`-based `Session::execute` / `Session::request` methods remain fully supported.

## CLI Cheat Sheet

Environment fallbacks: `GPUI_PILOT_SOCKET`, `GPUI_PILOT_METHOD` (default: `dev_verify_ui`), `GPUI_PILOT_OUT` (default: `target/gpui-pilot`). `UnixRpcServer` accepts both `pilot` and `dev_verify_ui`.

Every subcommand supports `--socket <path>`, `--method <name>`, `--out <dir>`, `--window <id>`, `--json`, and `<subcommand> --help`.

| Command | Description |
| --- | --- |
| `gpui-pilot doctor` | Verify socket connectivity, `hello` handshake, and window count. |
| `gpui-pilot windows` | List open inspectable windows as an aligned table (or `--json`). |
| `gpui-pilot snapshot` | Print the settled indented accessibility tree (`[ref] Role#id "name" [state]`). |
| `gpui-pilot screenshot` | Capture a composited PNG into `--out` and print the saved path. |
| `gpui-pilot find [SELECTOR]` | Find matching nodes (`--ref`, `--id`, `--role`, `--name`, `--contains`, `--within-id`, `--within-role`, `--selected`, `--focused`, `--disabled`, `--hit`). |
| `gpui-pilot click [SELECTOR]` | Click a target (`--right`, `--double`). |
| `gpui-pilot hover [SELECTOR]` | Hover over a target. |
| `gpui-pilot drag [SELECTOR] --dx N --dy N` | Drag from a target by logical pixel delta. |
| `gpui-pilot scroll [SELECTOR] --dx N --dy N` | Scroll at a target by logical pixel delta. |
| `gpui-pilot type [SELECTOR] <text>` | Type text into the focused input or a selected target. |
| `gpui-pilot press [SELECTOR] <key>` | Send a keystroke (e.g. `enter`, `escape`, `cmd-w`). |
| `gpui-pilot resize <width> <height>` | Resize the active window (`320x240..4096x3072`). |
| `gpui-pilot wait-for [SELECTOR]` | Poll until `--state visible\|hidden\|focused\|enabled\|disabled\|hit` (default timeout `5s`). |
| `gpui-pilot mcp` | Run as a lazy stdio MCP JSON-RPC 2.0 server. |
| `gpui-pilot shell [--batch]` | Interactive newline-delimited JSON shell (default when no subcommand is given); `--batch` stops on the first failure and requires a successful assertion after the last input. |

Backward-compatible invocations continue to work:

```sh
# Interactive JSONL shell
gpui-pilot --socket /tmp/app.sock --out target/ui-review

# Batch JSONL shell (fail-fast, requires assertion after last input)
gpui-pilot --socket /tmp/app.sock --batch --out target/ui-review

# Legacy MCP flag
gpui-pilot --socket /tmp/app.sock --mcp --out target/ui-review
```

### Multi-Window & Pinned Window Behavior

Closing a pinned window via an action reports `window_closed` and clears `selected_window` back to the primary window. If a pinned window closes externally or disappears across a reconnect, `windows` / `ui_windows` reports `selection_required: true` and `observe` / actions require an explicit `select_window` (`<id>` or `null`) before issuing fresh refs.

## MCP Server Configuration

`gpui-pilot mcp` exposes 16 tools (`ui_windows`, `ui_select_window`, `ui_snapshot`, `ui_screenshot`, `ui_find`, `ui_click`, `ui_hover`, `ui_drag`, `ui_scroll`, `ui_type`, `ui_press`, `ui_resize`, `ui_diff`, `ui_expect`, `ui_wait_for`, `ui_note`). It connects lazily on the first tool call and reconnects cleanly after host restarts.

```json
{
  "mcpServers": {
    "gpui-pilot": {
      "command": "gpui-pilot",
      "args": [
        "mcp",
        "--socket", "/tmp/my-app-pilot.sock",
        "--out", "target/ui-review"
      ]
    }
  }
}
```

## Demo App

If `examples/demo-app` is present in your checkout, run it against a patched GPUI checkout to try `PilotServer::start_default` end-to-end:

```sh
cargo run --manifest-path examples/demo-app/Cargo.toml
# In another terminal:
gpui-pilot --socket /tmp/gpui-pilot-demo.sock doctor
gpui-pilot --socket /tmp/gpui-pilot-demo.sock snapshot
```

## Patching GPUI

The optional `gpui` feature requires a pinned Zed/GPUI checkout (`ef075910c99ce2c8fd07da4174e7c3bb71513f35`) with `patches/gpui-ui-review.patch` and `patches/gpui-ui-timeline.patch` applied in order, which exposes:

- `Window::set_ui_review`
- `Window::ui_review_frame`
- `Window::ui_review_control`
- `Window::ui_review_hit`
- `Window::ui_review_input`
- macOS `Window::render_to_image`

To apply both patches against a local Zed checkout:

```sh
git -C /path/to/zed apply /path/to/gpui-pilot/patches/gpui-ui-review.patch
git -C /path/to/zed apply /path/to/gpui-pilot/patches/gpui-ui-timeline.patch
```

Then point Cargo at the patched crate via `.cargo/config.toml`:

```toml
[patch."https://github.com/zed-industries/zed"]
gpui = { path = "/path/to/zed/crates/gpui" }
```

## Development & Tests

```sh
# Cross-platform standalone suite (no GPUI dependency required)
cargo fmt --check
cargo clippy --no-default-features --all-targets -- -D warnings
cargo test --no-default-features
```
