# GPUI Pilot roadmap

[中文计划书](docs/roadmap.zh-CN.md) · [Native Shell & Bug Catcher Design (zh-CN)](docs/native-shell-roadmap.zh-CN.md) · [Quickstart](README.md) · [Embed Pilot](docs/embedding.md) · [Release Issues](docs/release-issues.md) · [Technical Notes (zh-CN)](docs/archive/future-directions.zh-CN.md)

**Permanent North Star.** GPUI Pilot is the **Playwright MCP / Chrome DevTools MCP for the GPUI ecosystem**: a Coding Agent / IDE runtime plugin as the **product entry**, backed by an **ultra-thin native GPUI base**.

**Adoption criteria** are tracked with three independent signals (none substitutes for the others): (1) an external maintainer or Agent catches or verifies a real UI fix offline, (2) a second person reproduces it from a clean launch, and (3) **the developer or Agent reuses Pilot on subsequent UI edits**.

## Scope and thin-base boundary

Keep the Rust library, CLI, MCP server, and local trace viewer open under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). The thin base is expanding from macOS to cross-platform GPUI development and test builds (macOS, Linux, and Windows, with multi-OS verification run on Devin cloud environments), staying local and offline with no bundled model or hosted account.

Keep the native base strictly limited to five atomic primitives: **Observe**, **Act**, **Capture**, **Wait/Verify**, and **Guard**. Higher-level workflows (exploratory checks, focus/a11y/narrow-viewport reviews, and test drafting) belong in the Coding Agent + Skill layer rather than bloating the base. Native Shell adapters and automated bug-capture rules live in a separate same-repo workspace layer (`gpui-pilot-shell`) built on the core base rather than bloating `gpui-pilot` or duplicating framework-native test runners such as `nsh-testing`.

## Starting point

At [817c7b0](https://github.com/ashyh123/gpui-pilot/commit/817c7b07f1e98b303763c75c6046cebb4e29643a) and [5fd58ef](https://github.com/ashyh123/gpui-pilot/commit/5fd58ef), the standalone GPUI 0.3.0 and GPUI Kit 1.0.0 demos each passed [eight checks](examples/demo-app/smoke.sh) on macOS. The CLI builds independently, while the native host still uses a [GPUI patch](patches/gpui-0.3.0.patch). Local trials on `vicanso/zedis` (`7a22557`), `markverse-app/markverse`, and the plain GPUI `0.3.0` app `berkayakin/kuana-editor` (`220ad247`, 2x clean launches, no `gpui-kit` / `gpui-component`) surfaced real findings and hardening items tracked in [docs/release-issues.md](docs/release-issues.md), and two external fixes have been merged—the Settings accessibility fix in [markverse-app/markverse#96](https://github.com/markverse-app/markverse/pull/96) and the onboarding clipping / macOS shortcut-hint fixes in [Y-ASLant/ElegantClipboard#215](https://github.com/Y-ASLant/ElegantClipboard/pull/215) (`2026-12-22`, Windows/Ubuntu/macOS CI green)—meeting adoption criterion (1); independent external reproduction and repeat IDE/Agent use remain open.

## 1. Make the thin base trustworthy

- [x] Reduce server startup to a few lines (`PilotServer::start_from_env(cx)`), keeping the Pilot socket closed in release builds (`#[cfg(not(debug_assertions))]` returns `Ok(None)` in [docs/embedding.md](docs/embedding.md)).
- [x] Fix `gpui-pilot doctor` protocol mismatch (drop unknown `"settled"` field rejected by `Operation`, honor `--window`, report observation failures explicitly instead of empty warnings) and enforce strict `Operation` deserialization across all integration-test mocks.
- [x] Unify `--batch`, `steps.json`, and `report.md` failure reporting (persist batch-level failure reasons, target window, `window_closed`, and post-timeout screenshot timing), and ensure an `expect` bound to a pinned window cannot silently pass on another window after close.
- [x] Close high-impact Agent input and safety gaps: support non-password `MultilineTextInput` and `SearchInput` across `engine`, `client`, and `is_interactive_control`; disable blind `enter` auto-confirm on `Warning`/`Critical` prompts; keep `PasswordInput` blocked until full artifact and screenshot redaction is verified.
- [x] Measure the two-layer observer effect (`engine::inspect` forced redraw/cache bypass and `--follow` persistent cache bypass) with a minimal missing-`cx.notify()` app before designing hook changes ([docs/observer-effect-study.md](docs/observer-effect-study.md)).

## 2. Deliver the Playwright MCP / IDE plugin entry

- [x] Upgrade [src/mcp.rs](src/mcp.rs) so `ui_screenshot` returns native MCP `image` content blocks and `ui_snapshot` offers an agent-focused compact view that retains `value`, `hit`, `clickable`, `toggled`, `focused`, `disabled`, and `expanded`, benchmarked against full JSON for miss rate and turn count.
- [x] Upgrade ambiguous-locator failures (`Expected one visible target, found N`) with candidate details and `within` disambiguation hints so Agents self-correct in one turn.
- [x] Remove manual `GPUI_PILOT_SOCKET` copy-paste via private local instance discovery and seamless reconnect across rebuild/restart (`LazySession`).
- [x] Ship plug-and-play IDE / Coding Agent `.mcp.json` templates ([docs/ide-mcp.md](docs/ide-mcp.md)) and a concise official Agent Skill ([skills/gpui-pilot/SKILL.md](skills/gpui-pilot/SKILL.md)) covering setup, build-restart-verify loop, thin-primitive focus/a11y/narrow-viewport review, and known-failure anti-false-positive checks.
- [ ] Run unaided setup and real Coding Agent loop trials across external apps (including at least one plain GPUI app without GPUI Kit—completed 2x clean-launch plain GPUI `0.3.0` trial on `berkayakin/kuana-editor` (`220ad247`) recorded in [docs/release-issues.md](docs/release-issues.md); controlled 4-way verification of the `zedis` modal focus case is complete in [docs/zedis-focus-verification.md](docs/zedis-focus-verification.md); 2 agent trials passed ([#1](docs/field-trial-1-devin-macos.md) found F1–F5, [#2](docs/field-trial-2-devin-macos.md) verified fixes); human stranger trial pending), tracking setup time, build wait, retries, and repeat use on subsequent UI edits.

## 3. Keep thinning the GPUI patch

- [x] Map every patch hook to tests, disabled-path overhead, and candidate upstream GPUI APIs ([docs/patch-inventory.md](docs/patch-inventory.md)).
- [x] Extend `scripts/prepare-gpui.py --check` to verify the resolved Cargo graph (`cargo tree`) alongside manifests, and document practical `git apply --3way` steps for `gpui-pre`, forks, and vendored GPUI ([docs/embedding.md](docs/embedding.md#patching-gpui-pre-forks-or-vendored-gpui)).
- [ ] Submit the narrowest zero-overhead upstream GPUI PR first (`Window::dispatch_text_input`, submitted as [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841); kit in [patches/upstream/README.md](patches/upstream/README.md)), then local-only A11y frame inspection; remove each hook once a supported GPUI release provides equivalent behavior.

## 4. Cross-platform GPUI base & Devin multi-OS verification

See [docs/native-shell-roadmap.zh-CN.md](docs/native-shell-roadmap.zh-CN.md) for the detailed architecture blueprint.

- [x] **4.1 Cross-platform transport & discovery**: abstract `src/transport/` (Unix domain sockets + peercred on macOS/Linux; Windows Named Pipe + same-user ACL on Windows) and extend [src/discovery.rs](src/discovery.rs) and `LazySession` across OSes. *(Verified on macOS `96/96` and Devin Windows Server 2022 `x86_64-pc-windows-msvc` `95/95`, 0 warnings.)*
- [x] **4.2 Platform backend decoupling & capability negotiation**: remove hardcoded `#[cfg(all(target_os = "macos", feature = "gpui"))]` gates in [src/lib.rs](src/lib.rs) and [src/server.rs](src/server.rs), wire `gpui_platform_{macos,linux,windows}` per target OS in [Cargo.toml](Cargo.toml), and add handshake capability flags (such as `capture: bool`) so observation and guarded actions still run when offscreen capture is unavailable on a target.
- [x] **4.3 Multi-subscriber timeline & extensible wire protocol (RT-05)**: lift the single-subscriber-per-window limit in [src/timeline.rs](src/timeline.rs) and relax unknown-field handling in [src/client/wire.rs](src/client/wire.rs) so `--follow`, MCP clients, and in-app bug collectors can subscribe concurrently.
- [x] **4.4 Devin cloud multi-OS verification**: provide a unified headless/CLI cross-platform verification runner and self-contained artifact layout (`steps.json`, `report.md`, `timeline.html`, PNGs, failure summary) to run `demo-app` and a minimal Native Shell sample across macOS, Linux, and Windows on Devin cloud environments. *(`scripts/verify-cross-platform.py --mode all` passed **18/18** on macOS (`RUSTUP_TOOLCHAIN=1.100.0`) and **18/18** on Devin Windows Server 2022 (`20c6d6a`, LF-clean checkout; hidden `--background` window verified at 9 nodes, `doctor` warning-free, `620x580` screenshot byte-identical to foreground initial state SHA-256 `e513ce1b…`). `.gitattributes` (`*.patch text eol=lf`) is now landed for Windows `core.autocrlf=true` checkouts; Linux cloud pass not yet run.)*

## 5. Native Shell adapter & automated bug-capture plugin

- [x] **5.1 Workspace-layered plugin boundary (`gpui-pilot-shell`)**: keep Native Shell semantics and bug-capture detectors in a separate same-repo layered crate/module built on `gpui-pilot`'s stable traits and event stream, focusing on Guard tokens, causal timelines, and automatic bug capture instead of duplicating framework-native test runners (`nsh-testing`, `kittest`). *(Delivered as `crates/gpui-pilot-shell` with `default-members = ["."]`.)*
- [x] **5.2 Native Shell host extensions**: extend `UiReviewHost` ([src/host.rs](src/host.rs)) and [src/prompt.rs](src/prompt.rs) with window roles (`primary` / `panel` / `modal`), custom titlebar/overlay metadata, and explicit non-GPUI region declarations (embedded WebViews, terminal canvases, OS native menus/dialogs) to prevent false positives. *(Added `WindowRole`, `ShellRegion`, `RegionBounds`, `WindowInfo.window_role`, and `UiReviewHost::shell_regions` wired into `observe_surface`.)*
- [x] **5.3 Passive in-app "black-box" bug collector (`pilot-bug-capture`)**: opt-in debug/test feature with zero disabled hot-path overhead; ring buffer of the last N redacted events, Rust `panic` hook + shell error channel, and initial 4 high-signal deterministic detectors: (1) panic/unhandled error correlation, (2) focus trap / modal escape, (3) occluded or zero-bounds interactive controls (narrow viewport / DPI), and (4) dead clicks (with allowlists and RT-03 observer-effect discipline).
- [x] **5.4 Redacted Bug Bundle export & active AI review skill**: automatically emit self-contained redacted bundles (`summary.json`, `timeline.html`, final PNG, editable minimal `--batch` JSONL repro draft; never persisting password or plaintext inputs) and ship a Native Shell MCP/Skill audit suite runnable locally or on Devin. *(Delivered in `crates/gpui-pilot-shell/src/bundle.rs` and [skills/gpui-pilot-shell/SKILL.md](skills/gpui-pilot-shell/SKILL.md).)*

## Deferred until real usage demands it

| Deferred item | Why deferred now | Concrete gate to reconsider |
| --- | --- | --- |
| Autonomous UI crawler / `ddmin` shrinker | Agent + Skill over thin primitives covers exploration without false-positive crawler maintenance | Agent + Skill proves insufficient and target hosts support deterministic state reset |
| Heavy Time-Travel Web Trace Viewer / multi-language test codegen | `steps.json`, editable JSONL drafts, and lightweight `timeline.html` have not yet failed real reproduction | Concrete reproduction cases show existing summaries and JSONL cannot explain failures |
| Universal AST/CST patcher (`cargo-pilot`) | Syntax-anchor matches do not guarantee draw-lifecycle semantic equivalence | Two or more active external projects hit the same recurring patch conflict, backed by equivalence tests |
| `PasswordInput` automation & capability-scoped auth | Plaintext inputs can leak into `steps.json`, reports, and screenshots | Full secret redaction across `steps.json`, reports, MCP outputs, and screenshots is verified |
| Lock-screen macOS renderer patches, NDP, DST, visual-to-Rust | Core macOS IDE/Agent repeat use is not yet proven | Active GPUI IDE/Agent users are concretely blocked, or a second backend maintainer commits |

## Field report

Copy this outline into a local note. Share only a redacted summary with the project owner's permission.

- App and revision, macOS, Rust, GPUI, Kit if used, and Pilot revision
- Setup steps, active setup time, build time, changed files, and blockers
- Goal, initial state, manual or Agent steps, Pilot steps, and retries
- Expected and observed results, assertion, relevant event numbers, and whether reused on a subsequent UI edit
- Reproduction count, classification, independent confirmation, and optional issue or test link

Update the roadmap checkboxes with evidence as trials finish, keeping both language versions in sync. Leave raw traces, parameters, and screenshots local by default.

Historical proposals and early technical notes are archived under `docs/archive/`: [2026-12-18 Product Plan (zh-CN)](docs/archive/product-plan-2026-12-18.zh-CN.md) · [Technical Notes (zh-CN)](docs/archive/future-directions.zh-CN.md).
