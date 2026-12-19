# GPUI Pilot reference

[Install and run the demo](../README.md) · [Embed the server](embedding.md)

## Follow a GPUI window

With the development host running, use a dedicated local connection and a fresh output directory.

```sh
gpui-pilot --socket "$GPUI_PILOT_SOCKET" --follow --out ./review-01
```

Add `--window <id>` to pin a specific window permitted by the host. Subscribe once per window. The command streams one event per line to stdout, writes `timeline.jsonl`, `timeline.md`, and a filterable offline `timeline.html` with private permissions, and stops when the window closes or the process exits. Refresh the HTML view to see new rows.

- `platform` identifies GPUI platform input (synthetic OS input also takes this path). `pilot` identifies guarded automation. `gpui` reports initial controls, structural changes, focus, and closure. The last preceding input number in `after_input` only expresses ordering; verify results separately.
- The built-in stream omits ordinary printable keys, labels, text values, and screenshots. Host-supplied IDs, state, and command chords can still be sensitive. Use non-sensitive stable control IDs, and only opt in safe state fields through `UiReviewHost::timeline_state`. Existing action journals and explicit screenshots can contain sensitive data.
- Rapid scroll events on the same `(surface, target, unit)` are throttled (100 ms) and coalesced in-place (summing `dx`/`dy` and incrementing `data.coalesced`) while preserving monotonic `t_us`. Oversized events preserve non-null `layer`, `focus`, `focused`, and `state` metadata alongside `data.truncated: true` while redacting sensitive payloads.
- Rust callers can use `client::follow::TimelineReader` with a dedicated connected client after `hello`. Each `read()` waits for an event or a 1-second heartbeat; no idle snapshot polling is needed. A per-stream queue holds up to 128 events. Once a closed stream has been drained, starting a new `timeline` on the same connection cleans up the finished stream automatically. Check `dropped_before` and `data.truncated`, and obtain a new snapshot on a separate connection when coverage is incomplete.
- Hosts using a custom socket should route the `timeline` operation to `timeline::request` with a unique `u64` connection ID, then call `timeline::disconnect` on EOF. Keep these hooks in development builds. See the [host build instructions](embedding.md).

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

## Typed `Locator` Rust API

```rust
use gpui_pilot::{
    client::{Session, SocketClient},
    Expectation, Locator, WaitState,
};
use std::path::Path;
use std::time::Duration;

let client = SocketClient::connect(Path::new("/absolute/path/to/private-dir/app.sock"), "pilot")?;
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

Use `gpui-pilot <subcommand> --help` for the available selectors and flags.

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

The following examples use the JSONL shell or the MCP adapter.

```sh
# Interactive JSONL shell
gpui-pilot --socket "$GPUI_PILOT_SOCKET" --out target/ui-review

# Batch JSONL shell (fail-fast, requires assertion after last input)
gpui-pilot --socket "$GPUI_PILOT_SOCKET" --batch --out target/ui-review

# Legacy MCP flag
gpui-pilot --socket "$GPUI_PILOT_SOCKET" --mcp --out target/ui-review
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
        "--socket", "/absolute/path/to/private-dir/app.sock",
        "--out", "target/ui-review"
      ]
    }
  }
}
```
