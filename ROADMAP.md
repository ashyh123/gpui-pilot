# GPUI Pilot roadmap

[中文计划书](docs/roadmap.zh-CN.md) · [Quickstart](README.md) · [Embed Pilot](docs/embedding.md) · [Release Issues](docs/release-issues.md)

Pilot helps GPUI developers turn a surprising interaction into a repeatable test. A developer can perform the task by hand, inspect what changed, then use Rust, the CLI or an external agent to repeat it and check the result.

**Our first adoption milestone** is an independent maintainer using Pilot in their own app to discover a previously unknown UI bug, reproduce it and share enough evidence for someone else to confirm it.

## Scope

Keep the Rust library, CLI, MCP server and local timeline viewer open under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). Focus on macOS GPUI development builds first. A contributor should be able to reproduce a report without a hosted account or a model. Prioritize issues that block a real workflow or make a test result unreliable.

## Starting point

At [817c7b0](https://github.com/ashyh123/gpui-pilot/commit/817c7b07f1e98b303763c75c6046cebb4e29643a), the standalone GPUI 0.3.0 and GPUI Kit 1.0.0 demos each passed [eight checks](examples/demo-app/smoke.sh) on macOS. The CLI builds independently. The native host still needs a [GPUI patch](patches/gpui-0.3.0.patch). A local minimal-diff trial on `vicanso/zedis` (`7a22557`) integrated Pilot with +8 lines across 2 source files (`Cargo.toml` and `src/root.rs`) and surfaced the hardening backlog tracked in [docs/release-issues.md](docs/release-issues.md). These are local results; independent maintainer adoption and second-person reproduction remain open.

## 1. Make the first test easy

**Next change.** Take a small existing GPUI app outside this repository and publish the smallest working integration diff. Start with the [current embedding instructions](docs/embedding.md). Record each manual step before simplifying the API.

- [x] Reduce server startup to a few lines of Rust (`PilotServer::start_from_env(cx)`). Show where the handle lives, how to opt in and how to disable the listener in a release build (`#[cfg(not(debug_assertions))]` returns `Ok(None)` in [docs/embedding.md](docs/embedding.md)).
- [x] Give actionable diagnostics for a missing socket (`gpui-pilot doctor` / `--follow`), an unused Cargo patch (`scripts/prepare-gpui.py --check`) and a control without a stable ID (`doctor` / `snapshot` / `find`).
- [ ] Ask a developer unfamiliar with Pilot to follow the guide unaided. Record setup time separately from downloads and compilation, files changed, retries and the first point of confusion.

**Done when** that developer can inspect a control, perform one action, verify the resulting state and locate the change in the timeline. The integrated app must leave the Pilot socket closed in an ordinary release build.

## 2. Test three independent applications

Choose three separately maintained GPUI applications with different real workflows. Exclude Sedna, the bundled demos and copies of the same app. Aim to include both plain GPUI and GPUI Kit. The following are candidate tasks. Participating maintainers choose the actual goals.

| Application | Task | Observable result |
| --- | --- | --- |
| Editor | Cancel a search and resume typing | Focus returns to the document and the text appears once |
| List or task manager | Delete one of two identically named items, then undo | The correct item returns and the other stays unchanged |
| Multi-window tool | Open an inspector, change a setting and close it | The original window regains focus and shows the change |

For each app, record a manual attempt with [the live stream](docs/reference.md#follow-a-gpui-window). Repeat from the same starting state via Pilot. Check the result independently with an assertion or visible app state. A nearby event alone cannot establish causality. If events are missing, take a new snapshot before deciding what to do.

- [ ] Collect three [field reports](#field-report), including blocked attempts. Track successful integrations separately.
- [ ] Complete at least one verified workflow in each app. Classify failures as application defects, Pilot limitations, setup problems or unresolved findings.
- [ ] Have a second person reproduce the first newly discovered application defect. Preserve a failing regression test where possible and run it again after the fix.

If the same setup problem blocks two projects, fix it and retry before expanding the trial. If all three workflows succeed without finding a bug, report that result and keep the first adoption milestone open.

## 3. Reduce the GPUI patch

- [x] Map each hook to a test and a public API alternative, starting with frame inspection, hit testing and input observation. Include text entry and background operation in the inventory. See [docs/patch-inventory.md](docs/patch-inventory.md).
- [ ] Use the most common integration obstacle to select one small upstream proposal. Include a minimal app, a failing test and the expected behavior with observation disabled.
- [ ] Remove a hook once a supported GPUI release provides equivalent behavior. Run both demo suites and the affected external workflow before updating the compatibility guide.

**Progress measure.** Record the number of hooks still required and the work needed for each GPUI upgrade. If an upstream change is unavailable, keep the versioned patch and document the limitation.

## Field report

Copy this outline into a local note. Share only a redacted summary with the project owner's permission.

- App and revision, macOS, Rust, GPUI, Kit if used, and Pilot revision
- Setup steps, active setup time, build time, changed files and blockers
- Goal, initial state, manual steps, Pilot steps and retries
- Expected and observed results, assertion, relevant event numbers and any gaps
- Reproduction count, classification, independent confirmation and optional issue or test link

Update the roadmap checkboxes with evidence as trials finish. Keep both language versions in sync. Use development builds with test data. Leave raw traces and screenshots local by default. Pilot stays usable offline after setup, with any model running outside the application.
