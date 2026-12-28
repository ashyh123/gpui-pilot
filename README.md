# GPUI Pilot

[![CI](https://github.com/ashyh123/gpui-pilot/actions/workflows/ci.yml/badge.svg)](https://github.com/ashyh123/gpui-pilot/actions/workflows/ci.yml)

**Your agent saw "Archive". The UI moved. GPUI Pilot refused to click "Delete all".**

Verify what an agent clicked in a native GPUI app actually changed — safely, offline.

[中文指南](docs/zh-CN.md) · [IDE / MCP setup](docs/ide-mcp.md) · [Agent Skill](skills/gpui-pilot/SKILL.md) · [Embed in an app](docs/embedding.md) · [CLI, Rust and MCP reference](docs/reference.md) · [Roadmap](ROADMAP.md) · [Contribute](CONTRIBUTING.md)

![Act 1: naive coordinate click hits Delete all; Act 2: GPUI Pilot refuses the stale ref, re-observes, and verifies Archived: 3](docs/race-demo.gif)

Run `./scripts/demo-race.sh` on macOS to see Act 1 (naive coordinate click hits Delete all) vs Act 2 (GPUI Pilot refuses the stale ref, re-observes, and verifies `Archived: 3`) live.

## Why GPUI Pilot is different

- **Guard token** — actions bind to the exact frame observed; identity, layout, focus, or state change → refused (`stale_ref`).
- **Single write, then verify** — an action is sent once and never replayed when its outcome is ambiguous (`outcome: unknown`). An inline `expect` checks the intended change right after the action, and `--batch` fails unless an assertion follows the last input.
- **Causal timeline** — separate `--follow` connection distinguishes `platform` / `pilot` / `gpui`, logs rejected actions (`REJECTED (stale_ref)`), marks gaps explicitly (`dropped_before` / `data.truncated`), and exports offline `timeline.html`.

Bring your own CLI, Rust test harness, or MCP client. Pilot runs locally with no bundled model, API key, or hosted account.

## Quickstart

1. Prerequisites: an unlocked Mac, Command Line Tools, Git, and curl.
2. Install **Python 3.11+**: `brew install python@3.12` (`python3` may still print system 3.9 afterward — that is normal; the scripts automatically find `python3.12` or `python3.11`, or you can set `PYTHON=/path/to/python3.12`).
3. Install **rustup** if not yet installed: `brew install rustup`, then `export PATH="$(brew --prefix rustup)/bin:$PATH"` — or use the official installer at <https://rustup.rs>.
4. Install the tested toolchain: `rustup toolchain install 1.100.0 --profile minimal`.
5. Verify with `rustc --version`.

Then clone and run the race demo:

```sh
git clone https://github.com/ashyh123/gpui-pilot.git
cd gpui-pilot
./scripts/demo-race.sh
```

The first run downloads dependencies and verifies the GPUI 0.3.0 archive. The GPUI patch ([`patches/gpui-0.3.0.patch`](patches/gpui-0.3.0.patch)) is applied to a copy inside `target/`; your Cargo registry sources and other checkouts are never modified (Cargo still downloads dependencies into its normal cache as usual).

> Act 1 posts a real macOS mouse click and moves your pointer. **Depending on your setup, macOS may require** Accessibility permission for your terminal (System Settings › Privacy & Security › Accessibility); if Act 1 fails with a permission error, grant it or run `--act2-only`. Pilot's own actions go through GPUI and need no extra permission.

| Command | What it runs |
| --- | --- |
| `./scripts/demo-race.sh` | Act 1 (naive coordinate click hits **Delete all** → `Tasks: 0`) vs Act 2 (Pilot rejects the stale ref, re-observes, and verifies `Archived: 3`). Accepts `--act1-only` or `--act2-only`. |
| `./scripts/demo.sh` | Run 8 checks in a background window and export an offline `timeline.html`. |
| `./scripts/demo.sh --watch` | Interact with the visible demo yourself while streaming JSONL events. Press Ctrl-C to exit. |
| `./scripts/demo.sh --kit` | Run the same 8 checks with a GPUI Kit 1.0 button and application root. |
| `./scripts/demo.sh --kit --watch` | Interact with the GPUI Kit 1.0 demo while recording. |

Open the printed `timeline.html` path to filter events and inspect diffs. In the printed `Artifacts:` directory, `./scripts/demo-race.sh` produces PNG screenshots, `report.md`, `steps.json`, and `timeline.*` (with `report.md` linking captured PNGs), while `./scripts/demo.sh` produces PNG screenshots and `timeline.*` (no `report.md` or `steps.json`).

![Pilot records a click on inc-btn, changes to dec-btn and count-label, then focus moving to new-task-input](docs/timeline.png)

In this GPUI Kit run, event 2 clicked **Increment**. Event 3 reported changes to the count and the decrement button. The test independently checked that the count reached 1 and the button became enabled. The timeline shows order, while assertions check the result.

## CLI and auto-discovery

Install only the standalone CLI (no Zed checkout or GPUI build step required):

```sh
cargo install --path . --locked
gpui-pilot --version
```

The default build includes the Unix socket client, JSONL shell, MCP server, and Rust locators. To inspect an app, [enable the macOS host](docs/embedding.md) with the optional `gpui` feature and start your **debug** build with `GPUI_PILOT=1` (zero-config private per-user discovery):

```sh
# In your app checkout: point Cargo at the locally patched GPUI 0.3.0
PILOT_CONFIG=$(python3 /path/to/gpui-pilot/scripts/prepare-gpui.py)
GPUI_PILOT=1 cargo run --features pilot --config "$PILOT_CONFIG"
```

When a single instance is running, CLI and MCP clients connect automatically with no socket path to copy:

```sh
gpui-pilot ps
gpui-pilot doctor
gpui-pilot snapshot
gpui-pilot click --role Button --name Increment
gpui-pilot wait-for --id count-label --name 'Count: 1'
gpui-pilot --mcp
```

When multiple GPUI apps run at once, select one with `--app <name>` or `--pid <pid>` (see [IDE / MCP setup](docs/ide-mcp.md)). `GPUI_PILOT_SOCKET` remains available as an optional explicit override.

## Compatibility

- **GPUI 0.3.0** — crates.io release, patched locally inside `target/`.
- **gpui-fast 0.1.23** — use the `gpui-fast` feature instead of `gpui`, with `scripts/prepare-gpui.py --target gpui-fast`.
- **GPUI Kit 1.0** — standard GPUI backend (`./scripts/demo.sh --kit`).
- **gpui-component 1.0** — verified with [`examples/component-check/`](examples/component-check/) (details in [`docs/release-issues.md`](docs/release-issues.md)).

The CLI talks to the app over Unix sockets on macOS and Linux, and named pipes on Windows. It only sees GPUI windows, not the rest of the desktop. Controls need stable IDs and accessibility metadata to show up reliably; custom drawing and native system menus may need separate checks.

## Status

- **macOS first.** The Windows host passed the cross-platform check on Windows Server 2022 (v0.2.0). The Linux host has not had a full run yet and has no screenshots. The quickstart scripts are for macOS.
- **Development builds only** — `PilotServer::start_from_env` is a no-op outside debug builds.
- **Requires a small GPUI patch** — 7 hook groups across 7 files, documented in [`docs/patch-inventory.md`](docs/patch-inventory.md).
- **Upstream PR in progress** — the first narrow helper (`Window::dispatch_text_input`) is submitted as [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841) (details in [`patches/upstream/README.md`](patches/upstream/README.md)).
- **Real-world case** — Settings accessibility fixes caught and verified with Pilot in `markverse-app/markverse` were merged in [markverse-app/markverse#96](https://github.com/markverse-app/markverse/pull/96).

## Privacy and security

Enable the Pilot server only in a development build with test data. Any same-user process with access to the socket can control the app. Timelines omit text values and ordinary printable keys, while IDs, shortcuts, host state, screenshots, and action logs may contain sensitive information. Review artifacts before sharing.

## License

Choose the [MIT License](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE). The patched copy of [upstream GPUI](https://github.com/zed-industries/gpui) retains its Apache 2.0 license.
