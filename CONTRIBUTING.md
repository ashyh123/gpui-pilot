# Contributing to GPUI Pilot

A useful first contribution is a small GPUI example that shows where a locator, focus change or timeline event differs from the visible UI. Include your OS, Rust version, GPUI version, optional Kit backend, steps, expected state and observed state. Preserve the first failing trace. Redact names, input, screenshots and project paths before sharing.

If you are trying Pilot in an existing application, use the [field report outline](ROADMAP.md#field-report) to record the workflow and any setup blockers.

## Local checks

The default crate contains the CLI and protocol. From a clean checkout on Unix, run

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

For changes to the host, run both examples on an unlocked Mac with Rust 1.100.0 or newer. If Rust 1.100.0 on macOS emits a `rust-objcopy` `libLLVM.dylib` warning during build or test stripping, set `CARGO_PROFILE_DEV_STRIP=none` (or `CARGO_PROFILE_RELEASE_STRIP=none` for release builds).

```sh
./scripts/demo.sh
./scripts/demo.sh --kit
```

To test the optional Rust host directly, use a disposable checkout, since a Cargo patch replaces the registry entry in the root lockfile. Keep the committed root lockfile on registry dependencies. The example lockfile is intentionally resolved with the local GPUI patch.

```sh
config=$(python3 scripts/prepare-gpui.py)
cargo test --features gpui --config "$config"
cargo clippy --features gpui --config "$config" --all-targets -- -D warnings
```

## Changes to GPUI

Keep host-only edits in `patches/gpui-0.3.0.patch`. Generate against the unpacked, unmodified GPUI crate. The helper verifies the archive and builds a separate tree per patch digest. For a version change, update the registry checksum, the crate pins, both lockfiles and the compatibility instructions together.

The files `gpui-ui-review.patch` and `gpui-ui-timeline.patch` belong to the older Zed-based integration. See the [migration note](docs/embedding.md).

## Submitting

Keep changes focused. Include the checks you ran and disclose any that need a display or platform you did not test. For issues involving access to another user's data, use [private vulnerability reporting](https://github.com/ashyh123/gpui-pilot/security) if enabled. Keep sensitive reports and raw logs out of public issues.
