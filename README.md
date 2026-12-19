# GPUI Pilot

[![CI](https://github.com/ashyh123/gpui-pilot/actions/workflows/ci.yml/badge.svg)](https://github.com/ashyh123/gpui-pilot/actions/workflows/ci.yml)

**See what changed after a click in a native GPUI app.** Drive a development build from Rust, the command line or an MCP client. Follow real window input and UI changes on a separate connection.

[中文指南](docs/zh-CN.md) · [IDE / MCP setup](docs/ide-mcp.md) · [Agent Skill](skills/gpui-pilot/SKILL.md) · [Embed in an app](docs/embedding.md) · [CLI, Rust and MCP reference](docs/reference.md) · [Roadmap](ROADMAP.md) · [Contribute](CONTRIBUTING.md)

![Pilot records a click on inc-btn, changes to dec-btn and count-label, then focus moving to new-task-input](docs/timeline.png)

In this GPUI Kit run, event 2 clicked **Increment**. Event 3 reported changes to the count and the decrement button. The test independently checked that the count reached 1 and the button became enabled. The timeline shows order, while the assertion checks the result.

## Try it on macOS

Use an unlocked Mac with Command Line Tools, Git, Python 3, curl, and Rust 1.100.0 or newer. With rustup you can install the tested toolchain alongside your current version using `rustup toolchain install 1.100.0 --profile minimal`.

```sh
git clone https://github.com/ashyh123/gpui-pilot.git
cd gpui-pilot
./scripts/demo.sh
```

The first run downloads dependencies, verifies the GPUI archive and applies a [small patch](patches/gpui-0.3.0.patch) inside `target/`. It leaves your registry and other checkouts untouched. The demo runs eight checks in a background window. Open the printed `timeline.html` path to filter events, expand diffs and inspect the adjacent PNG.

| Command | What you can try |
| --- | --- |
| `./scripts/demo.sh --watch` | Use the visible demo yourself. Watch JSONL events arrive in the terminal. Press Ctrl-C to exit. |
| `./scripts/demo.sh --kit` | Run the same checks with a GPUI Kit button and application root. |
| `./scripts/demo.sh --kit --watch` | Interact with the Kit version while recording. |

To try a second client during `--watch`, open another terminal in the repository root and copy the printed `export GPUI_PILOT_SOCKET=…` line. Then run the commands below. The first terminal shows the click followed by the UI changes.

```sh
./target/debug/gpui-pilot snapshot
./target/debug/gpui-pilot click --role Button --name Increment
```

## Install only the CLI

```sh
cargo install --path . --locked
gpui-pilot --version
```

The default build includes the Unix socket client, JSONL shell, MCP server and Rust locators. It has no Zed checkout or GPUI build step. Your target application must explicitly start a Pilot server. [Enable the macOS host](docs/embedding.md) with the optional `gpui` feature.

```sh
export GPUI_PILOT_SOCKET=/absolute/path/to/private-dir/app.sock
gpui-pilot doctor
gpui-pilot snapshot
gpui-pilot click --role Button --name Increment
gpui-pilot wait-for --id count-label --name 'Count: 1'
```

## How it works

- Inspect painted controls by ID, role, accessible name, focus, bounds and state. Read a composited screenshot when geometry alone is insufficient.
- Send input through GPUI. Pilot rejects stale references and never replays an ambiguous write. Use an inline `expect` in a [batch](docs/embedding.md#verify-one-action) to check the effect.
- Follow a window with `--follow --out ./run-01`. The live stream distinguishes platform input, Pilot actions and GPUI updates. Read the JSONL directly or refresh the offline HTML viewer. A slow reader receives an explicit gap marker.
- Bring your own client. Pilot runs locally, with no bundled model, API key or hosted account.

## Compatibility and privacy

The native host targets **macOS, GPUI 0.3.0 and the standard GPUI backend of GPUI Kit 1.0.0**. The CLI works with Unix sockets. There is no Windows host or general desktop capture. A control needs an ID and accessibility metadata to show up reliably. Custom drawing and native system menus may need separate checks.

Enable the server only in a development build with test data. A same-user process with access to the socket can control the app. Timelines omit text values and ordinary printable keys. IDs, shortcuts, host state, screenshots and action logs may contain sensitive information. Review artifacts before sharing.

## License

Choose the [MIT License](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE). The patched copy of [upstream GPUI](https://github.com/zed-industries/gpui) retains its Apache 2.0 license.
