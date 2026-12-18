# Pre-release Bug 与加固清单

记录 Phase 1 实施、PR #1、外部仓库调研及 `vicanso/zedis`（`7a22557`）本地实测中发现的 6 项具体问题与改进方向。

---

## 问题总览

| 编号 | 级别 | 类别 | 摘要 | 修复方向 |
| --- | --- | --- | --- | --- |
| **BUG-01** | `Medium` | 接入体验 | 开启 `unused_dependencies` lint 时，`--release --features pilot` 触发告警 | 在 [接入指南](embedding.md) 说明正式构建不传 `--features pilot` 或调整示例写法 |
| **BUG-02** | `Medium` | 选择器与诊断 | 重复交互 ID 与 `src/...:line:col` 源码位置 ID 尚无诊断告警 | 在 `doctor` / `snapshot` 中补充重复交互 ID 与源码位置 ID 告警 |
| **BUG-03** | `Low` | CLI 易用性 | `wait-for --state` 非法枚举与 `--batch` 首行缺失 `snapshot` 提示不足 | 在报错中列出合法 `--state` 枚举值与 `--batch` 首行示例 |
| **BUG-04** | `Low` | `prepare-gpui.py --check` | 未识别已有 `[patch.crates-io] gpui` 与重命名包 `gpui-pre` 冲突 | 在 `check_app()` 中补充两类冲突的明确诊断 |
| **BUG-05** | `Low` | macOS 开发体验 | Rust `1.100.0` 下 `rust-objcopy` SIGABRT 与 `CARGO_TARGET_DIR` 覆盖警告 | 在 [贡献指南](../CONTRIBUTING.md) / [接入指南](embedding.md) 补充环境变量说明并加固 `scripts/demo.sh` |
| **BUG-06** | `Tracking` | 生态兼容性 | 头部 GPUI 应用多使用 `gpui-pre`、自定义 fork 或 vendored `gpui` | 补充 vendored GPUI 打补丁说明，优先向上游推进最小钩子 |

---

## 详细记录

### BUG-01（`Medium` | 接入体验）

- **现象**：开启 `unused_dependencies` lint 的外部应用（如 `vicanso/zedis`）按 [接入指南](embedding.md) 使用 `#[cfg(debug_assertions)]` 门控 `_pilot` 时，若在 `--release --features pilot` 下编译，会产生 `unused_dependencies` 告警（尽管 `PilotServer::start_from_env` 在 release 下已空转）。
- **修复方向**：在 [接入指南](embedding.md) 中明确说明正式构建不应传入 `--features pilot`，或提供兼容 `unused_dependencies` 的条件编译示例写法。

### BUG-02（`Medium` | 选择器与诊断）

- **现象**：交互控件重复 ID（如 `gpui-kit` 多个 `TextInput` / `PasswordInput` 共用 `#input-state`）与源码位置 ID（如 `Label#src/views/sidebar.rs:495:29`）目前尚未被 `find_unstable_id_controls` / `doctor` / `snapshot` 提示（当前仅捕获了缺失或纯数字如 `Tab#0..5` 的 ID）。
- **修复方向**：在 `doctor` / `snapshot` 中补充重复交互 ID 与 `src/...:line:col` 风格 ID 的诊断告警。

### BUG-03（`Low` | CLI 易用性）

- **现象**：`wait-for --state` 传入不支持的状态（如 `gone`）时报错可发现性不足；`--batch` 触发 `"Observe before acting"` 时缺少直接提示在首行添加 `{"op":"snapshot"}`。
- **修复方向**：在相关错误输出中直接列出合法 `--state` 枚举值与 `--batch` 首行 `{"op":"snapshot"}` 示例。

### BUG-04（`Low` | `prepare-gpui.py --check`）

- **现象**：`scripts/prepare-gpui.py --check` 尚未识别两种在头部 GPUI 仓库中实际存在的依赖冲突：
  1. 目标仓库已声明 `[patch.crates-io] gpui = ...`（如 `s1dashu/quiet-md`）；
  2. 目标仓库使用重命名包名 `gpui = { package = "gpui-pre", ... }`（如 `AprilNEA/OpenLogi`、`athasdev/athas`）。
- **修复方向**：在 `check_app()` 中补充这两种情况的检测与明确诊断提示。

### BUG-05（`Low` | macOS 开发体验）

- **现象**：在 Rust `1.100.0` 下若未设置 `CARGO_PROFILE_*_STRIP=none`，构建 `gpui` build script 会触发 `rust-objcopy` `libLLVM.dylib` SIGABRT 警告；覆盖 `CARGO_TARGET_DIR` 时 `scripts/demo.sh` 会出现 Cargo `ignoring the configured target directory` 警告。
- **修复方向**：在 [贡献指南](../CONTRIBUTING.md) 与 [接入指南](embedding.md) 补充环境变量说明，并加固 `scripts/demo.sh`。

### BUG-06（`Tracking` | 生态兼容性）

- **现象**：多数高星标 GPUI 应用使用 `gpui-pre` 快照、自定义 fork 或 vendored `gpui`，而非未打补丁的 crates.io `gpui 0.3.0`。
- **修复方向**：补充针对 vendored GPUI 源码树直接打补丁的说明，并优先向上游推进 [补丁清单](patch-inventory.md) 中改动最小的钩子（`Window::dispatch_text_input` 与本地 `A11y` 巡检）。

---

## 实测依据：`vicanso/zedis`（`7a22557`）本地试用脱敏摘要

- **改动范围**：仅修改 2 个源文件（`Cargo.toml` + `src/root.rs`），共 `+8` 行。
- **构建耗时**：冷构建 `1m 42s`。
- **运行与验证**：后台模式完成 5 步 `--batch` 交互，生成 `344,694` 字节 PNG 截图；`timeline.jsonl` 记录 `41` 条事件（`0` 丢帧、`0` 截断、`0` 明文泄露）。
- **暴露问题**：实测过程中复现/确认了 BUG-01（`unused_dependencies` 告警）与 BUG-02（`gpui-kit` 重复 `#input-state` 及源码位置 ID）。
