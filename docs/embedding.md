# Embed Pilot in a macOS application

Pilot targets GPUI 0.3.0, including the standard backend of GPUI Kit 1.0.0. The CLI builds without a GUI. The application uses a patched copy of the upstream crate to expose the painted AccessKit tree, pointer hit testing and window events. For screenshots it enables the upstream macOS test renderer.

## 1. Prepare the dependency

Clone this repository next to your app. Run the helper once from your application directory.

```sh
# Requires Python 3.11+
PILOT_CONFIG=$(python3 ../gpui-pilot/scripts/prepare-gpui.py)
```

The helper prints the absolute path of a Cargo configuration file. It downloads only the GPUI crate, checks the pinned SHA-256 and applies the patch in a versioned cache. Use `--archive /path/to/gpui-0.3.0.crate` for a local archive or `--cache /path/to/cache` to keep the patched source outside `target/`. Cargo still resolves the app's other dependencies normally.

For apps targeting `gpui-fast 0.1.23` (for example `gpui-kit` with `features = ["gpui-fast"]`, such as `longbridge/nsh/examples/embed-gpui`), pass `--target gpui-fast` to `prepare-gpui.py` and enable `features = ["gpui-fast"]` instead of `features = ["gpui"]` on `gpui-pilot` or `gpui-pilot-shell` (the two features are mutually exclusive):

```sh
PILOT_CONFIG=$(python3 ../gpui-pilot/scripts/prepare-gpui.py --target gpui-fast)
```

The previous Zed-based host is available at [9b7a767](https://github.com/ashyh123/gpui-pilot/tree/9b7a767). Use the instructions and patch files from the same revision. The new host uses the standalone GPUI API.

## 2. Opt in to a development build

Add the following entries to your app's existing Cargo sections. Adjust the relative path for a workspace member.

```toml
[features]
pilot = ["dep:gpui-pilot"]

[target.'cfg(target_os = "macos")'.dependencies]
gpui-pilot = { path = "../gpui-pilot", optional = true, features = ["gpui"] }
```

Add a field to the root view or app state that lives for the whole session. The returned handle owns the listener. Dropping a temporary handle stops it immediately.

```rust
#[cfg(all(target_os = "macos", feature = "pilot"))]
_pilot: Option<gpui_pilot::PilotServerHandle>,
```

Inside its initializer, where `cx` is a GPUI app or view context, start the server from the environment:

```rust
#[cfg(all(target_os = "macos", feature = "pilot"))]
_pilot: gpui_pilot::PilotServer::start_from_env(cx).expect("start GPUI Pilot"),
```

`PilotServer::start_from_env(cx)` reads `GPUI_PILOT`, `GPUI_PILOT_SOCKET`, `GPUI_PILOT_METHOD`, and `GPUI_PILOT_BACKGROUND`. Setting `GPUI_PILOT=1` (with `GPUI_PILOT_SOCKET` unset or empty) enables zero-config auto-discovery—allocating a private same-user Unix socket and registering the live instance for CLI and MCP clients (equivalent to `GPUI_PILOT_SOCKET=auto`). It returns `Ok(None)` when neither `GPUI_PILOT=1` nor `GPUI_PILOT_SOCKET` is set, and already returns `Ok(None)` under `#[cfg(not(debug_assertions))]` without binding any socket—so `cargo build --release --features pilot` compiles with zero `unused_dependencies` warnings while leaving the socket closed. Ordinary release builds should still omit `--features pilot` and `--config "$PILOT_CONFIG"` (`cargo build --release`).

Start one server per application. For multiple windows, keep the handle in shared app state. The example [demo app](../examples/demo-app/src/main.rs) keeps one handle on its primary view and opens an inspector as a second window. It explicitly retains GPUI 0.3's asynchronous window creation task using `detach_and_log_err`.

Give interactive controls stable IDs and accessible names. A minimal button might start with `div().id("inc-btn").role(Role::Button).aria_label("Increment")` before its click handler. Use a custom [UiReviewHost](../src/host.rs) to restrict available windows, describe overlays or include non-sensitive state in the timeline. SimpleHost exposes the app's open windows and has no knowledge of per-app private modes.

### Optional: auto-wired bug capture (`gpui-pilot-shell`)

For Native Shell apps that want passive, redacted Bug Bundles alongside the Pilot server, depend on `gpui-pilot-shell` with the `gpui` feature (or `gpui-fast` for `gpui-fast 0.1.23` apps) enabled instead of wiring `BugCollector` manually:

```toml
[features]
pilot = ["dep:gpui-pilot-shell"]

[dependencies]
gpui-pilot-shell = { path = "../gpui-pilot/crates/gpui-pilot-shell", optional = true, features = ["gpui"] }
```

In your app initializer (holding the returned `Option<(PilotServerHandle, ShellBugMonitor)>` for the session so the server stays open):

```rust
let _pilot = gpui_pilot_shell::attach_from_env(
    gpui_pilot_shell::ShellHostConfig::default(),
    Some("target/pilot-bugs".into()),
    cx,
)?;
```

`attach_from_env` calls `PilotServerBuilder::from_env()`, installs the redacted panic hook (when `out_root` is `Some`), attaches an RPC observer that feeds `observe` frames, decoded PNG screenshots, action inputs, and RPC errors into `BugCollector`, and exports redacted Bug Bundles whenever detectors emit findings. Like `PilotServer::start_from_env`, it returns `Ok(None)` when neither `GPUI_PILOT` nor `GPUI_PILOT_SOCKET` is set.

If your app supplies a custom [`UiReviewHost`](../src/host.rs), build the server explicitly with `PilotServerBuilder` and `ShellBugMonitor`:

```rust
let _pilot = gpui_pilot::PilotServerBuilder::from_env()
    .map(|builder| {
        let monitor = gpui_pilot_shell::ShellBugMonitor::new(
            gpui_pilot_shell::ShellHostConfig::default(),
            Some("target/pilot-bugs".into()),
        )
        .with_panic_hook();
        let handle = builder
            .with_observer(monitor.rpc_observer())
            .start(my_host, cx)?;
        Ok::<_, gpui_pilot::protocol::PilotError>((handle, monitor))
    })
    .transpose()?;
```

Omit `--features pilot` and `--config "$PILOT_CONFIG"` from production release builds.

## 3. Launch and inspect

Zero-config auto-discovery (recommended):

```sh
GPUI_PILOT=1 cargo run --features pilot --config "$PILOT_CONFIG"
```

When a single app is running with `GPUI_PILOT=1`, `gpui-pilot ps`, `gpui-pilot doctor`, `gpui-pilot snapshot`, and MCP clients discover it automatically without copying a socket path.

Or pass an explicit socket path with `GPUI_PILOT_SOCKET`:

```sh
export GPUI_PILOT_SOCKET="$(mktemp -d /tmp/pilot.XXXXXX)/app.sock"
echo "$GPUI_PILOT_SOCKET"
cargo run --features pilot --config "$PILOT_CONFIG"
```

Use Rust 1.100.0 or newer. When the app already pins a different GPUI version, align versions first. The command-line patch affects dependency resolution and can change your app's Cargo.lock. Use a development worktree. Release builds should omit both `--features pilot` and the `--config "$PILOT_CONFIG"` Cargo patch.

### Troubleshooting

- **Unused Cargo patch**: Run `python3 ../gpui-pilot/scripts/prepare-gpui.py --check . --config "$PILOT_CONFIG" --features pilot` (requires Python 3.11+; invokes `cargo tree` to verify the patched path is active and flags duplicate versions, `git+` sources, or unpatched crates.io `gpui v0.3.0`). Pass `--no-cargo-tree` to run only static `Cargo.toml`/`Cargo.lock` checks.
- **Missing or unstable control IDs**: Add `.id("...")` (alongside `.role(...)` / `.aria_label(...)`) on interactive elements so `snapshot` and `click` targets stay stable across renders.
- **macOS Rust 1.100.0 `rust-objcopy` / `libLLVM.dylib` warning**: Set `CARGO_PROFILE_DEV_STRIP=none` (or `CARGO_PROFILE_RELEASE_STRIP=none` for release builds) if Cargo emits a `rust-objcopy` `libLLVM.dylib` warning during build or test stripping.
- **`E0499` double mutable borrow of `cx` in `Application::run`**: Bind `let pilot = PilotServer::start_from_env(cx)...;` to a local variable before passing it into `cx.set_global(...)` rather than calling it inline.

In another terminal, run `gpui-pilot doctor` and `gpui-pilot snapshot` (when using `GPUI_PILOT_SOCKET` instead of `GPUI_PILOT=1`, export the printed path first). Use `gpui-pilot --follow --out ./run-01` on its own connection. A separate CLI or MCP client can drive the same app while the subscription is active.

## Patching gpui-pre, forks, or vendored GPUI

`prepare-gpui.py` patches only crates.io `gpui 0.3.0` via `[patch.crates-io]`. If your app depends on `gpui-pre`, a custom Git fork, or a vendored `gpui` directory, apply the patch directly inside that GPUI crate tree:

```sh
git apply --check ../gpui-pilot/patches/gpui-0.3.0.patch
git apply --3way ../gpui-pilot/patches/gpui-0.3.0.patch
```

Adjust the relative path to `patches/gpui-0.3.0.patch` from inside your GPUI crate directory. If `--3way` reports conflicts against a drifted snapshot or fork, resolve them while preserving the hooks listed in [patch-inventory.md](patch-inventory.md).

After patching, verify the resolved dependency graph from your app directory:

```sh
# Requires Python 3.11+
python3 ../gpui-pilot/scripts/prepare-gpui.py --check . --config "$PILOT_CONFIG" --features pilot
```

If you patched a vendored or forked crate directly instead of using `pilot.toml`, verify with `cargo tree --features pilot -i gpui --prefix none --depth 0` that only your single patched `gpui` crate appears (no unpatched crates.io copy or duplicate versions).

Keep Pilot strictly out of production artifacts: formal release builds must omit both `--features pilot` and `--config "$PILOT_CONFIG"` (`cargo build --release`).

## Verify one action

With a fresh demo at count zero, this batch verifies the new value. A failed check exits nonzero. The original click is never retried.

```sh
gpui-pilot --batch --out ./counter-check <<'JSONL'
{"op":"snapshot"}
{"op":"click","target":{"role":"Button","name":"Increment"},"expect":{"target":{"id":"count-label","name":"Count: 1"}}}
JSONL
```

Use a fresh output directory. A timeline reports the preceding input for context. Asynchronous work may also trigger updates, so check application state before concluding that an action succeeded.
