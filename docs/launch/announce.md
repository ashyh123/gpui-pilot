# GPUI Pilot v0.1.0 Launch Drafts

> Drafts only — do not post until the `v0.1.0` tag, GitHub Release, and raw GIF URL are published.
> Grounded in `main` @ `7f157ad`, [`docs/release-notes/v0.1.0.md`](../release-notes/v0.1.0.md), [`docs/patch-inventory.md`](../patch-inventory.md), and [`patches/upstream/README.md`](../../patches/upstream/README.md).

## Canonical assets

- **One-liner:** *Your agent saw "Archive". The UI moved. GPUI Pilot refused to click "Delete all".*
- **GIF:** `https://raw.githubusercontent.com/ashyh123/gpui-pilot/v0.1.0/docs/race-demo.gif`
- **Release:** `https://github.com/ashyh123/gpui-pilot/releases/tag/v0.1.0`
- **Repo:** `https://github.com/ashyh123/gpui-pilot`
- **Upstream PR:** [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841)

---

## 1. Suggested posting order

1. **Zed Discord (`#gpui`)** — get early signal from GPUI app authors and maintainers; collect patch and integration friction points.
2. **GitHub Discussions (`GPUI Kit` / `gpui-component`)** — reach developers building with higher-level GPUI component libraries and ask where integration gets stuck.
3. **Iterate on feedback** — fix real setup/compatibility snags and update docs from the first two rounds before going broader.
4. **`r/rust` / This Week in Rust** — post the Rust-focused technical writeup once initial feedback is folded in.
5. **Show HN (later)** — hold until external app case studies exist beyond our own demos.

---

## 2. Zed Discord (`#gpui`)

> Your agent saw "Archive". The UI moved. GPUI Pilot refused to click "Delete all".
>
> I put together **GPUI Pilot v0.1.0** — a small local CLI / Rust / MCP tool for testing and inspecting native GPUI apps offline, without blind coordinate clicking.
>
> Demo GIF: https://raw.githubusercontent.com/ashyh123/gpui-pilot/v0.1.0/docs/race-demo.gif
>
> Three ideas behind it:
> - **Guard token (`stale_ref`):** actions bind to the exact frame observed; if the window, focus, layout, or control changes, Pilot refuses the action instead of clicking the wrong button.
> - **Inline `expect` (single-write / never replayed):** actions run once and are never replayed on ambiguous failures (`outcome: unknown`), with postcondition checks right after the action (`--batch` requires a final check).
> - **Causal timeline:** a separate `--follow` stream separates `platform` / `pilot` / `gpui`, logs `REJECTED (stale_ref)`, marks gaps explicitly (`dropped_before` / `data.truncated`), and exports offline `timeline.html`.
>
> Honest status: **macOS dev builds only** right now; tested with **GPUI 0.3.0**, **GPUI Kit 1.0**, and **gpui-component 1.0**. Not on crates.io yet (source release). It currently uses a small local patch applied inside `target/` (7 hook groups across 6 files, 150 lines added / 10 removed) — the first narrow helper (`Window::dispatch_text_input`, +14 lines) is submitted as https://github.com/zed-industries/gpui/pull/841 and I'd love to collaborate on upstreaming the rest.
>
> Release: https://github.com/ashyh123/gpui-pilot/releases/tag/v0.1.0
> Repo: https://github.com/ashyh123/gpui-pilot
>
> If you try it on your app: **where do you get stuck integrating it?**

---

## 3. GitHub Discussions (`GPUI Kit` / `gpui-component`)

**Title:** GPUI Pilot v0.1.0 — frame-guarded UI inspection & verification for GPUI apps (macOS dev builds)

```markdown
**Your agent saw "Archive". The UI moved. GPUI Pilot refused to click "Delete all".**

![Act 1: naive coordinate click hits Delete all; Act 2: GPUI Pilot refuses the stale ref, re-observes, and verifies Archived: 3](https://raw.githubusercontent.com/ashyh123/gpui-pilot/v0.1.0/docs/race-demo.gif)

I just cut a source release of **GPUI Pilot v0.1.0**, a local/offline CLI, Rust harness, and MCP server for driving and verifying native GPUI apps from coding agents or tests.

### Why it exists

- **Guard token (`stale_ref`)** — actions bind to the exact frame observed; window, focus, layout, or control changes are rejected with `stale_ref` instead of clicking whatever moved into that slot.
- **Inline `expect` (single-write / never replayed)** — actions dispatch once and are never replayed when outcomes are ambiguous (`outcome: unknown`); inline `expect` verifies the intended change immediately after the action, and `--batch` fails unless an assertion follows the last input.
- **Causal timeline** — a separate `--follow` stream distinguishes `platform`, `pilot`, and `gpui` events, records rejected actions (`REJECTED (stale_ref)`), marks gaps explicitly (`dropped_before` / `data.truncated`), and exports offline `timeline.html`, `timeline.md`, and `timeline.jsonl`.

### Compatibility & current limits

- **macOS development builds only** (`PilotServer::start_from_env` is a no-op outside debug builds; no Windows host or general desktop capture).
- **GPUI 0.3.0** — crates.io release, patched locally inside `target/`.
- **GPUI Kit 1.0** — verified with `./scripts/demo.sh --kit`.
- **gpui-component 1.0** — checked with `examples/component-check/`.
- **Safety defaults** — `PasswordInput` text entry is blocked until secret redaction is enabled, and blind `enter` is disabled on `Warning` / `Critical` prompts.
- **Source release only** — not published to crates.io yet.

### Patch & upstream status

The optional `gpui` host feature currently applies a small local patch inside `target/` via `scripts/prepare-gpui.py` (**7 hook groups across 6 files**, 150 lines added / 10 removed; 345 diff lines total — documented in `docs/patch-inventory.md`). Your Cargo registry sources and other checkouts are not modified.

The first narrow, zero-overhead upstream helper (`Window::dispatch_text_input`, +14 lines in `src/window.rs`) is submitted at https://github.com/zed-industries/gpui/pull/841. If you're interested in upstreaming local-only accessibility frame inspection or clean hook APIs so apps don't need a patch at all, I'd welcome feedback and collaboration.

### Try it

- Release: https://github.com/ashyh123/gpui-pilot/releases/tag/v0.1.0
- Repo: https://github.com/ashyh123/gpui-pilot
- Run `./scripts/demo-race.sh` to see the Act 1 vs Act 2 race comparison, or `./scripts/demo.sh` for the 8-check smoke demo + offline `timeline.html`.

### Feedback

**Where do you get stuck integrating it?** Especially interested in GPUI version/fork friction, `gpui-component` / GPUI Kit widget quirks, and any false-positive `stale_ref` rejections.
```

---

## 4. `r/rust`

*(Post after folding in feedback from Zed Discord and GitHub Discussions.)*

**Title:** GPUI Pilot v0.1.0: frame-bound UI actions and offline causal timelines for native GPUI apps (macOS dev builds)

```markdown
Your agent saw "Archive". The UI moved. GPUI Pilot refused to click "Delete all".

Demo: https://raw.githubusercontent.com/ashyh123/gpui-pilot/v0.1.0/docs/race-demo.gif

When automating a native GUI, stale references are the scary failure mode: you read the screen, a list reflows or a row disappears, and the next click lands on a destructive button. **GPUI Pilot v0.1.0** is an open-source (MIT OR Apache-2.0) Rust CLI, test harness, and MCP server that runs locally against a GPUI app's own development build over a private Unix socket (`GPUI_PILOT=1`).

Three core mechanisms:

- **Guard token (`stale_ref`):** every action binds to the exact frame observed (`ActionGuard`). If the window, focus, layout, or control identity changed before dispatch, the host rejects the action with `stale_ref` instead of clicking blindly.
- **Inline `expect` (single-write / never replayed):** Pilot retries observations, never writes. If a transport failure makes an action ambiguous, it reports `outcome: unknown` instead of replaying input. Actions accept an inline `expect` postcondition, and `--batch` requires an assertion after the last input.
- **Causal timeline:** a separate `--follow` connection records `platform`, `pilot`, and `gpui` events, logs rejected actions (`REJECTED (stale_ref)`) with a `Rejected only` filter, explicitly marks dropped/truncated records (`dropped_before` / `data.truncated`), and writes offline `timeline.html`, `timeline.md`, and `timeline.jsonl`.

Also included: zero-config per-user discovery (`gpui-pilot ps`), auto-reconnect across rebuilds (`LazySession`), compact `ui_snapshot`, and native `image/png` `ui_screenshot` content blocks over MCP (`gpui-pilot --mcp`). No bundled model, API key, or hosted account.

**Compatibility & honest tradeoffs:**

- **macOS development builds only** — `PilotServer::start_from_env` is a no-op outside `#[cfg(debug_assertions)]`. No Windows host or general desktop capture.
- Tested with **GPUI 0.3.0**, **GPUI Kit 1.0**, and **gpui-component 1.0**.
- Not on crates.io yet (source release).
- **Local GPUI patch required today:** the optional `gpui` host feature applies a patch to a copy of GPUI 0.3.0 inside `target/` via `scripts/prepare-gpui.py` (7 hook groups across 6 files: 150 lines added, 10 removed; 345 diff lines). Every hook and its disabled-path overhead is listed in `docs/patch-inventory.md`.
- **Upstreaming:** the first small helper (`Window::dispatch_text_input`, +14 lines) is submitted as https://github.com/zed-industries/gpui/pull/841, and I'd love to collaborate with GPUI folks on upstream hooks for local-only accessibility frame inspection.
- `PasswordInput` text entry is blocked until secret redaction is in place, and blind `enter` is disabled on `Warning` / `Critical` prompts.

Try it:

- Release: https://github.com/ashyh123/gpui-pilot/releases/tag/v0.1.0
- Repo: https://github.com/ashyh123/gpui-pilot
- Race demo: `./scripts/demo-race.sh` (Act 1 naive click hits `Delete all` -> `Tasks: 0`; Act 2 rejects `stale_ref`, re-observes, verifies `Archived: 3`).

If you build with GPUI on macOS: **where do you get stuck integrating it?**
```

---

## 5. Short social / X post

*(Attach `race-demo.gif` directly or let the GIF URL preview.)*

```text
Your agent saw "Archive". The UI moved. GPUI Pilot refused to click "Delete all".

v0.1.0 (macOS dev · GPUI 0.3.0 / Kit 1.0 / gpui-component 1.0)
• stale_ref guard token
• inline expect, no replay
• causal timeline.html

Where do you get stuck?
https://github.com/ashyh123/gpui-pilot/releases/tag/v0.1.0
```
