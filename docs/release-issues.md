# Pre-release Bug 与加固清单

记录 Phase 1 实施、PR #1、外部仓库调研及 `vicanso/zedis`（`7a22557`）本地实测中发现的 6 项具体问题与改进方向。

---

## 问题总览

| 编号 | 级别 | 类别 | 摘要 | 修复方向 |
| --- | --- | --- | --- | --- |
| **BUG-01** | `Medium` | 接入体验 | **Fixed** | 开启 `unused_dependencies` lint 时，`--release --features pilot` 触发告警 | 已更新 [接入指南](embedding.md) 门控写法并说明 release 空转语义 |
| **BUG-02** | `Medium` | 选择器与诊断 | **Fixed** | 重复交互 ID（如 `#input-state`）与源码位置 ID 尚无诊断告警 | 已在 `doctor` / `snapshot` 补充重复交互 ID 与 `.rs:line:col` 告警 |
| **BUG-03** | `Low` | CLI 易用性 | **Fixed** | `wait-for --state` 非法枚举与 `--batch` 首行缺失 `snapshot` 提示不足 | 已在 `WaitState::from_str` 与 `Session::action` 补充明确修复提示 |
| **BUG-04** | `Low` | `prepare-gpui.py --check` | **Fixed** | 未识别已有 `[patch.crates-io] gpui` 与重命名包 `gpui-pre` 冲突 | 已在 `check_app()` 补充冲突诊断并支持 `gpui-kit 1.0.0` 传递依赖 |
| **BUG-05** | `Low` | macOS 开发体验 | **Fixed** | Rust `1.100.0` 下 `rust-objcopy` SIGABRT 与 `CARGO_TARGET_DIR` 覆盖警告 | 已在 [贡献指南](../CONTRIBUTING.md) / [接入指南](embedding.md) 与 `scripts/demo.sh` 修复 |
| **BUG-06** | `Tracking` | 生态兼容性 | **Tracking** | 头部 GPUI 应用多使用 `gpui-pre`、自定义 fork 或 vendored `gpui` | 已补充 [`git apply --3way` 补丁指南](embedding.md#patching-gpui-pre-forks-or-vendored-gpui)，优先向上游推进最小钩子 |
| **BUG-07** | `Medium` | Pilot 识别限制 | **Fixed** | 仅绑定 `.dropdown_menu(...)` / `mouse_down` 的按钮被标为 `[disabled]` | 新增 `Window::ui_review_handles_pointer` 并在 `src/engine.rs` 结合指针监听与 AccessKit 语义判定 `clickable` / `disabled` |
| **BUG-08** | `Low` | 文档准确性 | **Fixed (v0.1.1)** | README 称 PNG、`report.md`、`steps.json` 都在同一 `Artifacts:` 目录，但 `./scripts/demo.sh` 只产出 PNG 与 `timeline.*` | 已在 `README.md` 与 `docs/zh-CN.md` 按 `./scripts/demo-race.sh` 与 `./scripts/demo.sh` 区分产物说明 |
| **BUG-09** | `Low` | 报告措辞 | **Fixed (v0.1.1)** | 拒绝后已恢复的会话结论为 `PASSED (… refused and recovered)`，但截图说明仍写 `captured after failure` | 已在 `src/client.rs` 对 `stale_ref` 拒绝改用 `captured after refused action (stale_ref)` 措辞，并在 `tests/cli_integration.rs` 补充回归测试 |
| **BUG-10** | `Medium` | 纯 GPUI 输入 | **Fixed (v0.1.2)** | 无选择器 `type <text>` 在焦点落在非无障碍 GPUI `FocusHandle`（`focus_state: "non_a11y_handle"`）时报错 `Expected one visible target, found 0`，而 `press <char>` 可直接输入 | 已返回可操作的 `non_a11y_handle` 诊断错误，指引调用方补充 `.role(Role::TextInput)` / `.aria_label(...)` 或改用 `press <key>` |
| **BUG-11** | `Low` | CLI 体验与诊断 | **Partially Fixed (v0.1.2)** | `kuana-editor` 实测发现 6 项 CLI 体验与诊断摩擦（`windows` 空标题、`screenshot` 覆写、`resize` 未钳制最小尺寸、`doctor`/`ps` 方法名不一致、workspace lint 告警、残留 socket 文件） | 已修复第 1、2、4 项（`windows` 标题回填、截图自动递增命名、`doctor` 对齐发现实例的 `method`）；第 3、5、6 项因 GPUI API / 外部工作区边界继续跟踪 |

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
- **修复方向**：已补充 [Patching gpui-pre, forks, or vendored GPUI](embedding.md#patching-gpui-pre-forks-or-vendored-gpui)（含 `git apply --check` / `git apply --3way` 与 `prepare-gpui.py --check --config --features` 校验流程），并优先向上游推进 [补丁清单](patch-inventory.md) 中改动最小的钩子（`Window::dispatch_text_input` 与本地 `A11y` 巡检）。

---

### BUG-07（`Medium` | Pilot 识别限制 — Fixed）

- **现象**：在 `vicanso/zedis` 中，通过 `gpui-kit` `.dropdown_menu(...)`（底层使用 `mouse_down` 触发弹层而无 `.on_click(...)`）构建的 `Button#settings` 在 `snapshot` 中被误报为 `[disabled]`（`clickable: false, disabled: true`），而 `cmd-,` 可正常打开 `"设置"` 窗口。
- **修复**：在 `patches/gpui-0.3.0.patch`（`src/window.rs`）新增 `Window::ui_review_handles_pointer` 检查控件自身或其外层触发器 hitbox 是否处理指针事件；并在 `src/engine.rs`（`control`）将 `clickable` 判定扩展为 `(n.supports_action(Action::Click) || handles_pointer) && !n.is_disabled()`，同时将 `Button`/`MenuItem` 的 `disabled` 判定改为 `n.is_disabled() || (... && !clickable)`。

---

### BUG-08（`Low` | 文档准确性 — Fixed，v0.1.1）

- **来源**：2026-12-19 对 PR #23（`7f157ad`）的复核，本地实际运行两个 demo。
- **现象**：README 与 `docs/zh-CN.md` 写明「PNG 截图、`report.md`、`steps.json` 与 `timeline.*` 均位于终端打印的同一 `Artifacts:` 目录」。`./scripts/demo-race.sh` 符合该描述（`002.png`、`report.md`、`steps.json`、`timeline.*`），但 `./scripts/demo.sh`（`examples/demo-app/smoke.sh`）逐条调用独立 CLI 命令，输出目录只有 `001.png` 与 `timeline.*`，没有 `report.md` / `steps.json`。脚本本身处理正确（文件不存在时不打印 `Report:` 行），只是文档描述过宽。
- **修复**：在 `README.md` 与 `docs/zh-CN.md` 中明确区分 `./scripts/demo-race.sh`（产出 PNG 截图、`report.md`、`steps.json` 与 `timeline.*`，且 `report.md` 链接已捕获 PNG）与 `./scripts/demo.sh`（仅产出 PNG 截图与 `timeline.*`，不含 `report.md` 或 `steps.json`）。

### BUG-09（`Low` | 报告措辞 — Fixed，v0.1.1）

- **来源**：同上，`./scripts/demo-race.sh` 生成的 `report.md`。
- **现象**：F3（PR #18）之后，拒绝后已恢复的会话结论为 `Result: PASSED (1 stale action(s) refused and recovered)`，但同一份报告里的截图说明仍是 `![Step 2 (captured after failure on window …)](002.png)`，读者会以为有一步失败了。
- **修复**：在 `src/client.rs` 生成 `post_error` 截图说明时区分 `is_refused_stale(s)` 拒绝与真实失败，前者输出 `Step {step} (captured after refused action (stale_ref) on window {win})`，后者保留 `captured after failure on window {win}`；并在 `tests/cli_integration.rs` 中补充回归断言。

### BUG-10（`Medium` | 纯 GPUI 输入 — Fixed，v0.1.2）

- **来源**：`berkayakin/kuana-editor`（`220ad247`，纯 GPUI `0.3.0`，无 `gpui-kit` / `gpui-component`）2 次独立 clean-launch 实测。
- **现象**：当输入框视觉上已聚焦（如 Go to File 弹层 `cmd-p` 与编辑器查找栏 `cmd-f`），但应用缺少 AccessKit 标注导致 `snapshot` 仅返回 `Window#window`（`focus_state: "non_a11y_handle"`）时，无选择器 `type <text>` 报错 `Expected one visible target, found 0`；而逐字符 `press <char>` 可直接输入。
- **修复**：在 `src/client.rs` 无选择器 `type` 分支中保留 `PasswordInput` 拦截逻辑，并在 `focus_state == "non_a11y_handle"` 时返回可操作的诊断错误，指引调用方为控件补充 `.role(Role::TextInput)` / `.aria_label(...)` 或改用 `press <key>` 直接发送按键。

### BUG-11（`Low` | CLI 体验与诊断 — Partially Fixed，v0.1.2）

- **来源**：同上，`berkayakin/kuana-editor` 实测过程中记录的 6 项摩擦点（第 1、2、4 项已在 v0.1.2 修复；第 3、5、6 项因 GPUI API / 外部工作区边界继续跟踪）：
  1. **Fixed (v0.1.2)**：`windows` 对所有窗口返回 `"title": ""`，尽管 `snapshot` 已暴露真实窗口标题（如 `"README.md — kuana-trial-project"`、`"Settings"`）。现已在 `src/engine.rs` 处理 `Operation::ListWindows {}` 时对空标题通过 `window.window_title()` 回填。
  2. **Fixed (v0.1.2)**：独立命令 `gpui-pilot --out <dir> screenshot` 每次均覆写 `001.png`（缺少自动递增编号或 `--file` 参数）。现已在 `src/client.rs` 按输出目录中已存在文件自动递增编号。
  3. **Tracking**：`resize` 未按窗口的 `window_min_size` 钳制（可将 `720x480` 的 Settings 窗口缩至 `480x360`）。受 GPUI API 边界限制，暂继续跟踪。
  4. **Fixed (v0.1.2)**：`doctor` 报告 `method: dev_verify_ui`，而 `ps` 显示 `METHOD pilot`（见 [`src/bin/gpui_pilot.rs:18`](../src/bin/gpui_pilot.rs#L18) 与 [`src/server.rs:311`](../src/server.rs#L311)）。现已在 `src/bin/gpui_pilot.rs` 增加 `method_explicit` 标记，通过发现解析实例且未显式指定 `--method` / `GPUI_PILOT_METHOD` 时自动采用实例注册的 `method`。
  5. **Tracking**：嵌入包含 `[workspace.lints]` 的工作区时，在 Rust `1.100.0` 下触发 `cargo::missing_lints_inheritance` 告警。属外部工作区边界，暂继续跟踪。
  6. **Tracking**：被强制结束（kill）的进程会遗留陈旧 socket 文件（如 `kuana-<pid>.sock`），不过 `ps` 会干净忽略它。属进程强杀与外部工作区边界，暂继续跟踪。

---

## 外部 GPUI 应用找 Bug 实测汇总（脱敏摘要）

### 1. `vicanso/zedis`（`7a22557`，Redis 桌面客户端，`gpui 0.3.0` + `gpui-kit 1.0.0`）

- **改动范围**：`Cargo.toml` + `src/root.rs` 共 `+8` 行；冷构建 `1m 42s`；2 次独立 clean-launch 复现。
- **发现的问题**：
  1. **已更正 — 弹窗关闭并非丢焦点（原误判）**：复测表明通过 `Escape` 或 `Button#dialog-form-cancel` 关闭 `Dialog#dialog-0` 时，`gpui-component` 正确将焦点恢复到了冷启动时的 `servers-empty-page`（见 [zedis 四象限焦点验证](zedis-focus-verification.md)）。此前 `focused: []` 的主要原因是 Pilot 无法区分“无焦点”与“焦点落在缺少 `.role(Role::Region)` 的容器上”。
  2. **无障碍缺失 — 表单错误弹窗无可读文本**：空 `host` 提交时视觉上渲染 `• host: Required`，但 `Alert#dialog-form-alert` 的 `name` 为空且 `value` 为 `null`。
  3. **Pilot 识别限制（BUG-07）**：`Button#settings` 因仅绑定 `.dropdown_menu(...)` 被误标为 `[disabled]`。
  4. **无障碍与焦点**：侧边栏折叠后 ID 从 `sidebar-collapse-toggle` 切换为 `sidebar-rail-toggle` 且缺少 `[collapsed]` 状态；`Dialog#dialog-0` 内 `Tab` 轮转在 `Button#close` 后存在 1 个未暴露的焦点死停；多个输入框共用 `#input-state`、`Tab#0..5` 缺少稳定 ID。

### 2. `markverse-app/markverse`（`gpui-kit = "=1.0.0"`，Markdown 编辑器）

- **改动范围**：按 `docs/embedding.md` 接入 `PilotServer::start_from_env(cx)`；冷构建 `5m 53s`；2 次独立 clean-launch 复现（时间线 26 / 24 条 JSONL 事件）；`cmd-f` → `escape` 恢复焦点至 `MultilineTextInput#writer` 与单字符输入、`cmd-z` 撤销均正常。
- **发现的问题**：
  1. **重复交互 ID**：`cmd-f` 展开替换栏（`#toggle-replace`）后，查找与替换两个 `TextInput` 共用 `id: "input-state"`，导致 `type --id input-state` 失败（`Expected one visible target, found 2`）。
  2. **窄窗口裁切与重叠（`420x320`）**：`Tab#activate-1` 被截断为 `"写作…"` 并与 `Button#new-tab` 紧贴、`Button#close-1` 消失，底部状态文本挤占 `#footer-shortcuts-btn`。
  3. **设置面板无障碍缺口（`#appearance`）**：6 个分段标签共用 `Tab#0`/`Tab#1` 重复 ID（已触发 `snapshot` 警告），`settings-tab-0..6` 与 `ui-lang-select` 的无障碍名称为空。对应修复已合并至 [markverse-app/markverse#96](https://github.com/markverse-app/markverse/pull/96)。

### 3. `berkayakin/kuana-editor`（`220ad247`，纯 GPUI `0.3.0`，无 `gpui-kit` / `gpui-component`）

- **测试环境**：macOS `27.3`（`26C62`），Rust `1.100.0`，Python `3.11`；应用提交 `220ad247faca46aa7840a9f36b216d8670b8c0a7`（无 `gpui-kit`、无 `gpui-component`）。
- **改动范围与构建**：`Cargo.toml` `+4` 行、`src/main.rs` `+7` 行（`Cargo.lock` `+16/-2`）；接入前后 `prepare-gpui.py --check` 均通过；冷构建约 `6m03s`（`CARGO_PROFILE_DEV_STRIP=none`，依赖 `opt-level=3`，`kuana` 零告警）。
- **2 次独立 clean-launch 结论**（`GPUI_PILOT=1`，隔离 `XDG_CONFIG_HOME`）：
  - **2/2 PASS**：`ps`、`doctor`、`windows`、`snapshot`、`screenshot`，以及键盘/多窗口流程（onboarding → trust modal → Go to File `cmd-p` → Find bar `cmd-f` → Settings 多窗口 `cmd-,`）。
  - **2/2 FAIL**：未标注应用上的语义命令（`find --role Button` 返回 `No matching nodes.`；无选择器 `type` 在输入框视觉上已聚焦时仍报错 `Expected one visible target, found 0`，见 BUG-10）。
- **发现的问题（真实 UI / 无障碍）**：
  1. **零 AccessKit 标注**：`src/*.rs` 中 `0/255` 个文件使用 `.role()` 或 `.aria_label()`（尽管 75 个文件使用 `.id(`、69 个文件使用 `focus_handle`/`tab_index`）；`snapshot` 始终仅返回 `Window#window`（`focus_state: "non_a11y_handle"`）。
  2. **编辑器 Find bar 在合法窄尺寸下折叠与溢出**（`window_min_size` 为 `480x320`，`src/workspace/windows.rs:35`）：在 `640x480` 下，`Search` 输入框折叠为放大镜图标并隐藏 `"hello"`；在 `500x360` 下（2/2 复现），`W`、`.*`、`×` 按钮向右溢出并裁切出右侧边缘。
  3. **活动栏 / 状态栏在 `640x480` 下碰撞**：左下角图标与状态栏 `× 0` 错误计数重叠。
  4. **Settings 主题卡片在合法最小尺寸 `720x480` 下溢出**（`src/preferences/window.rs:48`）：4 列 Dark 主题网格未重排，模拟代码预览条裁切出卡片右边缘，`"Gruvbox Dark"` 截断为 `"Gruvbox D..."`，且 `"Follow system light or dark mode"` 开关换行至描述下方。

---

## `gpui-component 1.0.0` 独立兼容性验证（2026-12-19）

使用独立工作区示例 [`examples/component-check/`](../examples/component-check/) 验证直接依赖 `gpui-component = "=1.0.0"`（`default-features = false, features = ["gpui-pre"]`）与 `gpui = "=0.3.0"`、`gpui_platform = "=0.3.0"`、`patches/gpui-0.3.0.patch`（未修改）的兼容性。

- **验证环境**：macOS，`rustc 1.100.0`（`smoke.sh`），`cargo 1.102.0`
- **示例组件**：`gpui_component::Root` + `Button`（`#open-dialog-btn`）+ `Dialog`（`#dialog-0`，含显式 `DialogFooter` 的 `#dialog-cancel` / `#dialog-confirm`）+ `Input`（`InputState`）
- **验证命令**：
  - `python3 scripts/prepare-gpui.py --check examples/component-check --config "$(python3 scripts/prepare-gpui.py)"`
  - `examples/component-check/smoke.sh`

| 步骤 | 命令 / 检查 | 结果 | 说明 |
| --- | --- | --- | --- |
| 依赖与补丁检查 | `prepare-gpui.py --check examples/component-check --config "$CONFIG"` | **PASS** | 输出 `ok: .../examples/component-check is compatible with gpui 0.3.0 [patch.crates-io]` |
| 构建 | `cargo build --manifest-path examples/component-check/Cargo.toml --config "$CONFIG"` | **PASS** | `gpui v0.3.0`（patched）、`gpui-component v1.0.0`、`gpui-base v1.0.0`、`gpui-kit-assets v1.0.0` 编译通过；无补丁改动 |
| 1/5 `snapshot`（初始） | `pilot snapshot` | **PASS** | 识别 `Window#window`、`Region#component-check-root`、`Label#submitted-label "Submitted: (none)"`、`Button#open-dialog-btn "Open Dialog"` |
| 2/5 `click`（打开弹窗） | `pilot click --id open-dialog-btn` + `wait-for --role Dialog --state visible` | **PASS** | 弹出 `Dialog#dialog-0 "Edit Note"`，含 `TextInput#input-state "Note" [focused]`、`Button#dialog-cancel`、`Button#dialog-confirm`、`Button#close` |
| 3/5 `type`（输入文本） | `pilot click --role TextInput --name Note` + `pilot type "hello gpui-component"` | **PASS** | 输入成功，节点 `value` 更新为 `"hello gpui-component"` |
| 4/5 `wait-for`（校验输入） | `snapshot --json` + `wait-for --role TextInput --name Note --state visible` + `wait-for --contains "hello gpui-component" --state visible` | **PASS** | `--contains` 现已同时匹配 `name` 与 `value`（见下方发现 2，已修复）；`snapshot --json` 确认 `value == "hello gpui-component"` |
| 5/5 关闭 `Dialog` | `pilot click --id dialog-confirm` + `wait-for --role Dialog --state hidden` + `wait-for --contains "Submitted: hello gpui-component" --state visible` | **PASS** | 弹窗关闭，`Label#submitted-label` 更新为 `"Submitted: hello gpui-component"`；`app.log` 无报错 |

### 实测发现与注意事项

1. **`Input` 自定义 ID 未覆盖 AccessKit 节点 ID（与 BUG-02 一致）**：同时设置 `Input::new(&state).id("note-input").accessibility_id("note-input").aria_label("Note")` 后，`snapshot` 仍暴露 `TextInput#input-state "Note"`。
2. **`gpui-pilot` `--contains` 文档与实现不一致（Fixed）**：此前 `src/bin/gpui_pilot.rs:261` 标注 `--contains <text>` 为 `Match substring in name or value`，但 `src/protocol.rs` 的 `find()` 仅匹配 `name` 字段，导致 `gpui-component` `TextInput`（`name: "Note"`、`value: "hello gpui-component"`）上执行 `wait-for --contains "hello gpui-component" --state visible` 超时。现已修复为同时匹配 `name` 或 `value` 字符串字段（空值/非字符串仍返回 `false`）。
3. **纯 `Dialog` 需显式组合页脚与关闭按钮**：`gpui-component 1.0.0` 中普通 `Dialog` 不会根据 `button_props` 自动渲染按钮，需使用 `DialogFooter::new()` 显式放入 `#dialog-cancel` / `#dialog-confirm`（右上角 `Button#close "Close"` 默认渲染）；弹窗打开后 `TextInput#input-state` 自动处于 `[focused]` 状态。
4. **无额外资源依赖报错**：未显式调用 `.with_assets(...)` 时，`gpui_platform::application()` + `gpui_component::init(cx)` 启动及弹窗开关全程 `app.log` 仅输出 socket 行，无报错或告警。

---

## Field trial #1（Devin，macOS VM）

2026-12-19 在 Devin 云端 macOS VM（macOS 26.6.2，arm64，Apple M4 Pro 虚拟化，具备 GUI 会话）上基于 `4d5ab5e` 执行的 README 快速开始无协助 Agent 实测（原始记录见 [field-trial-1-devin-macos.md](field-trial-1-devin-macos.md)）。本次为 Agent 实测，**不替代外部真人盲测**。

- **实测结论**：修正 Python 3.11+ 与 Rust `1.100.0` 环境问题后，无需修改仓库代码，`./scripts/demo-race.sh --act2-only`、`./scripts/demo.sh`（8 项检查）及完整 `./scripts/demo-race.sh` 均通过；该 VM 下未触发辅助功能（Accessibility）权限弹窗。
- **耗时参考**：`clone` 0.80 s、`rustup toolchain install 1.100.0 --profile minimal` 3.81 s、首次 `--act2-only`（含依赖下载与编译）80.0 s（CLI 6.28 s，demo 应用 24.61 s）、缓存后 `demo.sh` 4.45 s、完整 `demo-race.sh` 5.56 s。

| 编号 | 状态 | 问题摘要 | 修复 PR | 合并提交 |
| --- | --- | --- | --- | --- |
| **F1** | **Fixed** | `tomllib` 要求 Python >= 3.11（macOS 系统自带 Python 3.9.6 触发 `ModuleNotFoundError`）；文档与预检需明确版本要求 | [PR #19](https://github.com/ashyh123/gpui-pilot/pull/19) | `71663b6` |
| **F2** | **Fixed** | Homebrew 安装的 `rustup` 未将 `rustc`/`cargo` 加入 `PATH`；需纯 bash 版本检查并定位 Rust `1.100.0` 工具链 | [PR #19](https://github.com/ashyh123/gpui-pilot/pull/19) | `71663b6` |
| **F3** | **Fixed** | `report.md` 将已预期并成功重试恢复的 `stale_ref` 拒绝标为 `Result: FAILED`，与最终通过结论矛盾 | [PR #18](https://github.com/ashyh123/gpui-pilot/pull/18) | `d29661f` |
| **F4** | **Fixed** | `timeline.html` / `timeline.md` 未定义 `+`、`−`、`~` 及 `after #N` 图例 | [PR #17](https://github.com/ashyh123/gpui-pilot/pull/17) | `a03ee73` |
| **F5** | **Fixed** | README 中辅助功能权限提示过于绝对，且 `scripts/naive_click.py` 缺少待授权终端/应用名提示；改为条件式说明并补充终端名称 | [PR #16](https://github.com/ashyh123/gpui-pilot/pull/16) | `fb9cef4` |

---

## Field trial #2（Devin SWE-2.1，macOS VM，复测）

2026-12-19 在 Devin 云端 macOS VM（macOS 26.6.2，arm64，Apple M4 Pro 虚拟化，具备 GUI 会话）上基于 `dc4888a`（PRs #16–#22 合并后）执行的无协助 Agent 复测（原始记录见 [field-trial-2-devin-macos.md](field-trial-2-devin-macos.md)）。本次为 Agent 复测，**不替代外部真人盲测**。

- **F1–F5 复测结果**：在 `dc4888a` 上 **F1–F5 全部验证 PASS**——按 README 提示完成环境准备后，无需任何未文档化的绕过，`./scripts/demo-race.sh --act2-only`（53.82 s，含首次构建）、`./scripts/demo.sh`（6.14 s）和完整 `./scripts/demo-race.sh`（5.70 s）均退出 0 并输出 PASS；`report.md` 正确输出 `Result: PASSED (1 stale action(s) refused and recovered)`；`timeline.html` 与 `timeline.md` 均包含图例及 `REJECTED (stale_ref)` 记录。
- **权限恢复路径未复测**：本 VM 上第一幕未触发辅助功能（Accessibility）权限错误（直接命中 `delete-all-btn -> Tasks: 0`），因此未复测权限授权与恢复路径。
- **环境前提说明（Caveat）**：该 VM 已预装 Homebrew `rustup` 与 `python@3.12`（尽管 `rustc`/`cargo` 不在初始 `PATH` 中），因此**在完全干净的 Mac 上从零安装 `rustup` 的流程尚未验证**。

本轮（`docs/v0.1.0-polish`）针对复测反馈的 4 项文案与输出打磨：

1. **rustup 安装步骤与前提拆解**：在 `README.md` 与 `docs/zh-CN.md` 中将长句前置条件拆为编号步骤，补齐 `brew install rustup` + `PATH` 导出或 <https://rustup.rs> 官方安装入口，并显式列出 `rustup toolchain install 1.100.0 --profile minimal` 与 `rustc --version`。
2. **Python 自动探测说明**：明确安装 `brew install python@3.12` 后 `python3` 仍可能打印系统 3.9（属正常现象），脚本会自动查找 `python3.12` / `python3.11`，也支持 `PYTHON=/path/to/python3.12`。
3. **Cargo registry 措辞修正**：准确说明补丁只应用于 `target/` 下的副本，Cargo registry 源码与其他仓库不会被修改（Cargo 仍照常下载依赖到默认缓存目录）。
4. **PNG / `report.md` / `Artifacts:` 说明与路径打印**：不再表述为在 `timeline.html` 内查看 PNG，改为明确 PNG、`report.md`、`steps.json` 与 `timeline.*` 均位于同一输出目录（`report.md` 链接已捕获 PNG），并在 `scripts/demo-race.sh` 与 `examples/demo-app/smoke.sh` 末尾打印 `Report:`（若存在）与 `Artifacts:` 目录路径。

---

## 外部开源应用实测与上游 PR（2026-12-21）

在 `feat/pilot-phase4-transport`（基于 `e0fb1df`）上，对 3 个活跃的官方 `gpui 0.3.0` / `gpui-kit 1.0` 开源桌面应用完成隔离实机验证（均一次编译通过，接入仅需 `Cargo.toml` +2 行与入口文件 +10–16 行）：

| 应用 | Commit / 技术栈 | 主要发现 | 后续动作 |
| --- | --- | --- | --- |
| `Y-ASLant/ElegantClipboard` | `efd0613` · `gpui-kit 1.0.0` + `0.13` bridge | 引导页 Step 2/4 垂直文字裁切；macOS 提示硬编码 `Ctrl+Alt+Z` / `Ctrl + wheel` | **Merged**（`2026-12-22`，Windows/Ubuntu/macOS CI 全绿）：[Y-ASLant/ElegantClipboard#215](https://github.com/Y-ASLant/ElegantClipboard/pull/215)（184 passed, 0 failed） |
| `udvlp/UmlCraft` | `f249ff6` · `gpui-kit 1.0` | `Button#find` / `zoom-reset` 视觉 `⌘` 与 A11y `Ctrl` 不一致；Properties 文本框与 split ribbon 下拉菜单缺无障碍标签 | 已提交修复 PR：[udvlp/UmlCraft#128](https://github.com/udvlp/UmlCraft/pull/128)（100 passed, 0 failed） |
| `carlosxfelipe/files` | `34bdf6a` · 纯 `gpui 0.3.0`（无 `gpui-kit`） | 83 处 `.id()` 但 0 个 AccessKit 节点；`420×600` 顶栏重叠裁切；触发 macOS 后台 `10ms` 轮询间歇超时 | 已据此修复 `gpui-pilot` 本身（见下），暂未对外提 PR |

### 同期在 `gpui-pilot` 落地的 P0 修复（`72dd27e`）

1. **事件驱动 `WakeQueue` 替代 `10ms` 后台轮询**（`src/server.rs`）：消除 macOS App Nap 导致的 3–8s 回复超时；在 `files` 实机 `GPUI_PILOT_BACKGROUND=1` 复测中 5 条连续命令耗时均降至 **0.165s–0.265s**，0 超时。
2. **`type_into` 自动聚焦未聚焦输入框**（`src/client.rs`）：唯一匹配且非密码/未禁用/可命中的可输入控件先自动点击聚焦再输入（保留 `PasswordInput` 拦截）。
3. **POSIX 下放行 `/tmp` 路径**（`scripts/prepare-gpui.py`）：解决 macOS `tempfile.gettempdir()` 为 `/var/folders/.../T` 时 `--check` / `--cache` 拒绝 `/private/tmp` 的问题。
4. **`doctor` 仅根节点告警、`snapshot` stdout 刷新与提示修正**（`src/bin/gpui_pilot.rs`）：`node_count == 1` 且仅 `Window` 根节点时显式告警；`snapshot` 后立即 flush stdout 避免与 stderr `hint:` 交错；连接提示补充 `` `gpui-pilot` with `features = ["gpui"]` ``。

---

## 高星 `nsh` / GPUI 生态实测（2026-12-23，PR #33 / `v0.2.1`）

在 `v0.2.0` 发布后，针对高星 `nsh` 与 GPUI 桌面应用进行兼容性与实机端到端验证：

| 应用 | Commit / 技术栈 | 发现与验证结果 |
| --- | --- | --- |
| `longbridge/nsh`（★5,485） | `8a9abe3` · `examples/embed-gpui` · `gpui-kit 1.0.0` (`features = ["gpui-fast"]`, `gpui-fast 0.1.23`) | 据此新增 `gpui-fast 0.1.23` 支持（[PR #33](https://github.com/ashyh123/gpui-pilot/pull/33)）。一行 `gpui_pilot_shell::attach_from_env(...)` 接入成功，在 `GPUI_PILOT_BACKGROUND=1` 下 0 超时，暴露 **28→30** 个实时节点（GPUI Kit 宿主 + 双嵌入 NSH TSX 面板）；缩窄至 `480×600` 时复现 `Buy`/`Sell` 重叠与 `AAPL` 挤压，并自动导出 **4 个 `shell.occluded_or_zero_bounds` Bug Bundle**。 |
| `gitbutlerapp/gitbutler`（★22,132） | `fdb1728` · Zed git rev `28d0a3547`（`gpui 0.2.2`） | `0002-local-a11y-frame-inspection.patch` 可**无冲突直接应用**；`0.3.0` 主补丁有 3 处小 hunk 漂移。 |
| `0xfe-project/eta`（★619） | `f51c428` · 纯 TS/TSX `nsh 0.10.0`（无 `Cargo.toml`） | 验证纯 TSX `nsh` 应用需经由 `longbridge/nsh` 宿主（`nsh-gpui-host`）接入，无需改写应用本身。 |

---

## 合成 AccessKit 子树与 `nsh v0.10.0` / `eta#1772` 实测（2026-12-24，PR #34 / `v0.2.2`）

- **`gpui-pilot` [PR #34](https://github.com/ashyh123/gpui-pilot/pull/34)（Merged，`c7e3516`）**：在 `patches/gpui-0.3.0.patch` 与 `patches/gpui-fast-0.1.23.patch` 中新增 `A11y::should_build()`（覆盖 `Window::is_a11y_active`、`pushed_a11y_node` 及 `gpui-fast` 的 `src/fast/a11y.rs` / `src/fast/layers/lists.rs` 门控），并在 `src/protocol.rs` 新增 `scale_accesskit_bounds` 纯函数及单元测试、在 `src/engine.rs` 对合成节点回退 `author_id`（`testID`）与中心命中点，无需修改 `nsh` 源码即可在本地检视完整 TSX AccessKit 树。
- **`longbridge/nsh` `v0.10.0` 实机复测**：`snapshot` 从仅 `1` 个 `Window` 根节点扩展为完整 TSX 控件（含 `ProgressIndicator "loadingEta"`、`Button#probe-btn "Count 0"`），并完成实时点击状态变更（`Count 0` → `Count 1`）。
- **[0xfe-project/eta#1772](https://github.com/0xfe-project/eta/pull/1772)（Merged，`Fixes #1705`）**：使用 GPUI Pilot 在 `nsh-gpui-host` 上复现并实机验证窄窗口工作区骨架屏溢出修复（`fix(client): constrain workspace skeleton blocks within narrow chat pane`）。
