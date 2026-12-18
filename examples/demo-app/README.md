# Pilot demo

From the repository root, run `./scripts/demo.sh` on macOS with Rust 1.100.0 or later. Add `--kit` to swap in GPUI Kit's button and root. Add `--watch` to drive the window yourself and stream the timeline to stdout. Ctrl-C ends a live run.

The [smoke test](smoke.sh) uses a temporary private socket and keeps screenshots and the timeline in a fresh `target/pilot-runs/` directory. It verifies the same count, text input, hover, prompt, second window and timeline behavior with both backends.

To keep a window running for your own CLI or MCP client, use the [build setup](../../docs/embedding.md). This example has its own workspace and lockfile.

```sh
config=$(python3 scripts/prepare-gpui.py)
export GPUI_PILOT_SOCKET="$(mktemp -d /tmp/pilot.XXXXXX)/app.sock"
echo "$GPUI_PILOT_SOCKET"
cargo run --manifest-path examples/demo-app/Cargo.toml --locked --config "$config"
```

Set the printed socket path as `GPUI_PILOT_SOCKET` in another terminal, then run `gpui-pilot doctor`. The demo always enables the local server. In a real app, gate it behind a development feature.
