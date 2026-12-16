# gpui-pilot Demo App

A standalone macOS GPUI application demonstrating every `gpui-pilot` feature:

- **Built-in server** (`PilotServerBuilder` with `SimpleHost`, background mode, and accessible prompt builder)
- **Accessible controls** (`#inc-btn`, `#dec-btn` disabled when count is `0`, `#reset-btn`, `#count-label`)
- **Text input** (`#new-task-input` implementing `EntityInputHandler`, `Enter` to add, `Backspace`, `Escape` to clear/blur)
- **Hover-reveal + confirmation prompt** (`.group(...)` task cards revealing delete buttons on hover, opening `#gpui-pilot-prompt` via `window.prompt(...)`)
- **Multi-window** (`#open-inspector-btn` opens `#inspector-window` with `#close-inspector-btn` and `cmd-w` close handling)

## Building

This package defines its own `[workspace]` table so the root crate's `cargo test --no-default-features` stays isolated.

```bash
cd examples/demo-app
cargo build
```

To build against a local patched `vendor/zed/crates/gpui` checkout:

```bash
cargo build --config 'patch."https://github.com/zed-industries/zed".gpui.path="/path/to/vendor/zed/crates/gpui"'
```

## Running

```bash
./target/debug/gpui-pilot-demo --socket /tmp/demo.sock
# Or in background mode (no activation / focus stealing):
./target/debug/gpui-pilot-demo --background --socket /tmp/demo.sock
```

Environment variables `GPUI_PILOT_SOCKET` and `GPUI_PILOT_BACKGROUND=1` are also supported.

## Smoke Test

Run the end-to-end verification script (pass `PILOT_BIN` and `DEMO_BIN` if built elsewhere):

```bash
PILOT_BIN=/path/to/gpui-pilot \
DEMO_BIN=/path/to/gpui-pilot-demo \
./smoke.sh
```
