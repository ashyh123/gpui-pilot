# IDE and Coding Agent MCP Setup

[Quickstart](../README.md) · [中文入门](zh-CN.md) · [Agent Skill](../skills/gpui-pilot/SKILL.md) · [Embed Pilot](embedding.md) · [Reference](reference.md)

Connect **Claude Code**, **Codex**, **Antigravity**, or **Cursor** to a running GPUI development build without copying `GPUI_PILOT_SOCKET` paths.

## 1. Install the CLI and start your app

Install `gpui-pilot` once (no Zed checkout or GPUI build required):

```sh
cargo install --path . --locked
```

In your GPUI app (already wired with `PilotServer::start_from_env(cx)` per [embedding.md](embedding.md)), start a **debug** build with `GPUI_PILOT=1`:

```sh
GPUI_PILOT=1 cargo run --features pilot --config "$PILOT_CONFIG"
```

`GPUI_PILOT=1` (or `GPUI_PILOT_SOCKET=auto`) allocates a private same-user Unix socket automatically and registers the live instance. Release builds keep the socket closed (`Ok(None)` under `#[cfg(not(debug_assertions))]`).

List live registered instances from any terminal:

```sh
gpui-pilot ps
gpui-pilot ps --json
```

When only one instance is running, CLI commands like `gpui-pilot doctor` and `gpui-pilot snapshot` connect automatically with no `--socket` flag.

## 2. MCP configurations

All examples below use `gpui-pilot --mcp` (equivalent to `gpui-pilot mcp`). By default, omitting `--socket` enables automatic discovery and reconnects across app rebuilds and restarts.

### Claude Code

Save as `.mcp.json` in your project root:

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

Or pin an output directory for screenshots and reports:

```json
{
  "mcpServers": {
    "gpui-pilot": {
      "command": "gpui-pilot",
      "args": ["--mcp", "--out", "target/ui-review"]
    }
  }
}
```

### Codex

Add to `~/.codex/config.toml` (or your project `.codex/config.toml`):

```toml
[mcp_servers.gpui-pilot]
command = "gpui-pilot"
args = ["--mcp"]
```

To target a specific app when multiple GPUI apps run at once:

```toml
[mcp_servers.gpui-pilot]
command = "gpui-pilot"
args = ["--mcp", "--app", "my-gpui-app"]
```

### Antigravity

Add `gpui-pilot` under `mcpServers` in your Antigravity MCP config (`mcp_config.json`):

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

### Cursor

Save as `.cursor/mcp.json` (project) or `~/.cursor/mcp.json` (global):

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

### Disambiguating multiple instances

If `gpui-pilot ps` shows more than one running instance, replace `args` with one of the following:

```json
"args": ["--mcp", "--app", "my-gpui-app"]
```

```json
"args": ["--mcp", "--pid", "12345"]
```

```json
"args": ["--mcp", "--socket", "/absolute/path/to/private-dir/app.sock"]
```

## 3. Auto-reconnect workflow

1. Start the app with `GPUI_PILOT=1` and verify it appears in `gpui-pilot ps`.
2. Let your Agent call the 16 `ui_*` tools lazily:
   - `ui_snapshot({ "format": "compact" })` returns a compact tree preserving `value`, `hit`, `clickable`, `toggled`, `focused`, `disabled`, and `expanded`.
   - `ui_screenshot` returns a native MCP `image` content block (`image/png`) alongside the saved `screenshot_path` and current tree.
   - `ui_click`, `ui_type`, `ui_press`, `ui_hover`, `ui_drag`, `ui_scroll`, and `ui_resize` accept an inline `expect` postcondition.
3. Edit Rust code, rebuild, and restart the app with `GPUI_PILOT=1`.
4. Keep the MCP server running. On the next tool call, `LazySession` detects the closed connection, re-runs local discovery (or reconnects to the fixed `--socket`), preserves the output directory and trace state, and connects to the new PID/socket. Take a fresh `ui_snapshot` before reusing refs.

For the full Agent workflow (including thin-primitive quality checks and anti-false-positive rules), load or reference the official Agent Skill at [skills/gpui-pilot/SKILL.md](../skills/gpui-pilot/SKILL.md).

## 4. Troubleshooting

- **0 instances found (`gpui-pilot ps` is empty)**
  - Confirm the app was compiled in **debug** mode with `--features pilot --config "$PILOT_CONFIG"`.
  - Confirm `GPUI_PILOT=1` (or `GPUI_PILOT_SOCKET=auto` / an explicit `GPUI_PILOT_SOCKET`) is set in the app's environment.
  - Confirm the `PilotServerHandle` returned by `PilotServer::start_from_env(cx)` is stored for the lifetime of the app/view and not immediately dropped.
  - If you override `GPUI_PILOT_REGISTRY_DIR`, export the exact same directory in both the app and the MCP/CLI environment.
- **Multiple instances found**
  - Run `gpui-pilot ps` to inspect each candidate's `pid`, `app`, and `socket`.
  - Add `--app <name>`, `--pid <pid>`, or `--socket <path>` to your MCP `args` (or CLI command).
- **Reconnect after rebuild/restart**
  - In auto-discovery mode (`["--mcp"]`), a new PID and auto socket path are picked up automatically on the next tool call. If you pinned `--pid <old-pid>`, remove `--pid` or switch to `--app <name>`.
  - Snapshot `ref` strings from before the restart are invalid; run `ui_snapshot({ "format": "compact" })` again.
  - In multi-window apps, if a previously pinned window disappeared across a restart, `ui_windows` reports `selection_required: true`. Call `ui_select_window` with a new window id or `null` before issuing actions.
- **Only same-user local sockets**
  - Pilot binds `0600` Unix sockets in a `0700` same-user directory. Enable it only in development builds with test data.
