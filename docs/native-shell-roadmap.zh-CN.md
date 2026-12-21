# Native Shell 适配与自动 Bug 捕捉插件架构设计

[中文计划书](roadmap.zh-CN.md) · [English Roadmap](../ROADMAP.md) · [GPUI 补丁清单](patch-inventory.md) · [接入指南](embedding.md) · [观测者效应报告](observer-effect-study.md)

本文档沉淀 `gpui-pilot` 第四阶段（GPUI 跨端底座 + Devin 云端多端验证）与第五阶段（Native Shell 适配 + 自动 Bug 捕捉插件）的工程蓝图。当前状态为**设计草案与实施路线**；文中使用反引号标注的路径（如 `src/transport/`、`gpui-pilot-shell`）为后续阶段计划新增的模块。

---

## 一、定位与生态差异化

在 Rust 跨平台 UI 生态中，基础的“无头运行 + 模拟点击/输入 + 断言/截图”已经有多种实现：

| 项目 / 工具 | 底层机制 | 核心侧重 | 与 `gpui-pilot` 的边界 |
| --- | --- | --- | --- |
| `nsh-testing`（`longbridge/nsh`） | 引擎内建 `Headless` + 多端驱动 + WebSocket `agent` | 框架自带的 `.test.tsx` / Rust E2E 与远程控制 | 不重复造 `press / type / wait_for` 基础 runner |
| `kittest` / `egui_kittest`（Rerun） | AccessKit 语义树 Harness | `cargo test` 里的无头断言与像素阈值对比 | 偏静态测试库，不含 Agent 运行时护栏 |
| Slint Testing（官方 / 社区 harness） | Testing Backend | Python `pytest` 或 Rust 脚本化回归 | 传统脚本回归，缺少因果时间线与防误点 |
| `gpui-devtools` | `gpui/inspector` | 面向人类开发者的可视化调试面板 | 不做 Agent 自动化驱动，也不做后台自动捕 Bug |
| `gpui-agent` | GPUI + AccessKit + NDJSON/HTTP | 基础树读取、动作触发与 Goal Runner | 缺少 Guard 令牌防竞态、单次写入语义与因果时间线 |

因此，后续路线图明确**不与框架自带的 test runner 撞车**，而是聚焦 `gpui-pilot` 独有的三项核心能力：

1. **Agent 运行时安全护栏**：`Guard token` 绑定观测帧防止界面漂移误点（`stale_ref`）、单次写入不重放（`outcome: unknown`）、定位歧义单轮自纠错。
2. **因果时间线与离线归因**：区分 `platform` / `pilot` / `gpui` 来源，记录被拒绝动作与断档（`dropped_before` / `data.truncated`），导出离线 `timeline.html`。
3. **自动 Bug 捕捉插件**：在开发/测试运行时挂载轻量黑匣子与确定性不变量检测器，发现异常自动打包脱敏 **Bug Bundle** 与最小可复现 `--batch` JSONL 草稿。

---

## 二、同仓分层架构

为了避免 Native Shell 的业务规则与防误报调优污染极薄底座，同时避免前期跨仓发版联调成本，采用**同仓分层（底座 + 插件）**：

```mermaid
flowchart TD
    subgraph Core["gpui-pilot (跨端极薄底座)"]
        Prim["五大原语: Observe / Act / Capture / Wait-Verify / Guard"]
        Trans["src/transport/\nUnix Socket (macOS/Linux) | Named Pipe (Windows)"]
        Back["平台后端与能力协商\ngpui_platform_{macos,linux,windows} + capture: bool"]
        TL["多订阅 timeline 与可扩展 wire 协议 (RT-05)"]
        Host["UiReviewHost 扩展点\nwindow_role + shell_regions"]
    end

    subgraph Plugin["gpui-pilot-shell (Native Shell 适配与自动捕 Bug 层)"]
        Adapt["Shell Host 适配\n窗口角色 / 非 GPUI 边界 / 可选 A11y 桥接"]
        Col["BugCollector (pilot-bug-capture)\n脱敏环形缓冲 + panic hook + 错误通道"]
        Det["BugDetector Trait\nPanic / 焦点逃逸 / 遮挡零尺寸 / 死点击"]
        Bun["BundleWriter\nsummary.json + timeline.html + PNG + batch JSONL"]
        Skill["主动巡检 MCP + Skill 预设\n窄窗 / DPI / 多窗 / Tab / 弹窗四象限"]
    end

    subgraph Apps["目标宿主"]
        GPUIApp["标准 GPUI / GPUI Kit 应用"]
        ShellApp["基于 GPUI 的 Native Shell"]
    end

    subgraph Verify["Devin 云端多端测试"]
        Matrix["macOS / Linux / Windows\n统一 CLI 入口 + 自包含产物归档"]
    end

    Core --> GPUIApp
    Core --> Plugin
    Plugin --> ShellApp
    Core --> Verify
    Plugin --> Verify
```

依赖方向保持严格单向：`gpui-pilot-shell` 依赖 `gpui-pilot` 暴露的稳定 trait 与多订阅事件流；`gpui-pilot` 核心不包含任何 Native Shell 专属业务逻辑、检测规则或白名单。

---

## 三、第四阶段：跨端底座改造明细

当前核心引擎 [src/engine.rs](../src/engine.rs)、[src/host.rs](../src/host.rs)、[src/timeline.rs](../src/timeline.rs) 以及 [docs/patch-inventory.md](patch-inventory.md) 中的 7 组补丁全部位于平台无关的 `gpui` 核心层，不直接调用 AppKit 或 Metal。跨端改造聚焦以下具体模块：

| 模块 | 当前现状 | 改造要点 |
| --- | --- | --- |
| [Cargo.toml](../Cargo.toml) | 仅在 `target_os = "macos"` 下引入 `gpui` 与 `gpui_platform_macos` | 按目标平台条件引入 `gpui_platform_macos`、`gpui_platform_linux`、`gpui_platform_windows`，保持默认 CLI 零 GUI 依赖 |
| [src/lib.rs](../src/lib.rs) | 多处 `#[cfg(all(target_os = "macos", feature = "gpui"))]` 硬编码 | 抽离平台导出 gate，统一为支持桌面后端的平台条件 + `feature = "gpui"` |
| `src/transport/` | [src/server.rs](../src/server.rs) 仅支持 `#[cfg(unix)]` Unix Domain Socket（已含 Linux `SO_PEERCRED` 分支） | 抽象 `TransportEndpoint` 与 `PeerAuth`：macOS/Linux 实现 `unix.rs`（`0o600` + peercred 同用户校验）；Windows 实现 `windows.rs`（Named Pipe + 同用户安全描述符/DACL） |
| [src/discovery.rs](../src/discovery.rs) | 基于 Unix `euid` 与 `PermissionsExt` 管理私有注册表目录 | 抽取跨端私有目录归属与存活探测接口，同步覆盖 `LazySession` 自动发现与重编译重连 |
| [src/engine.rs](../src/engine.rs) | 直接调用 `window.render_to_image()` 假设离屏截图必可用 | 握手协议增加能力声明（如 `capture: bool`）；某端离屏渲染暂不可用时，仍支持完整的树观测、Guard 交互与断言，截图请求返回明确能力不支持错误 |
| [src/timeline.rs](../src/timeline.rs) | 限制每窗单订阅（[RT-05](archive/future-directions.zh-CN.md)） | 支持多消费者扇出订阅（`--follow`、MCP 客户端、内嵌 `BugCollector` 并行挂载），保持独立游标与显式丢弃计数 |
| [src/client/wire.rs](../src/client/wire.rs) | 遇到未知字段直接断连 | 握手协商协议版本与可选能力，支持扩展字段安全忽略/透传，避免插件演进引发破坏性断连 |

### 跨端差异与验证关注点

- **Linux（X11 / Wayland + Vulkan / `llvmpipe`）**：验证 Wayland 下 `background_ui_review` 的无焦点/离屏行为、窗口坐标语义与 `InputHandler` 文本提交；无物理 GPU 节点需确认软件 Vulkan（Mesa lavapipe）可用性或走 `capture: false` 降级路径。
- **Windows（Win32 + DirectX / WARP）**：验证 Named Pipe 同用户隔离与并发断线清理、DPI 缩放下逻辑像素与设备像素换算一致性、以及 `InputHandler` 在中文/Unicode IME 路径下的提交表现。
- **macOS（Metal）**：保持现有 [scripts/demo.sh](../scripts/demo.sh) 与 [scripts/demo-race.sh](../scripts/demo-race.sh) 行为零回退。

---

## 四、第五阶段：Native Shell 适配与自动 Bug 捕捉插件设计

### 4.1 Native Shell 宿主协议扩展

在 [src/host.rs](../src/host.rs) 与 [src/prompt.rs](../src/prompt.rs) 中保留最小必需扩展：

- **窗口角色（`window_role`）**：区分 `primary`（主工作区）、`panel`（浮动/停靠面板）、`modal`（模态弹窗/对话框），供焦点流转检测与多窗断言使用。
- **自定义标题栏与浮层元信息**：描述非标准窗口chrome、托盘弹层与overlay遮罩层级。
- **非 GPUI 区域声明（`shell_regions`）**：显式标注内嵌 WebView、外部终端画布、OS 原生菜单栏或系统文件对话框所在的矩形/窗口边界，避免自动化点击和自动捕 Bug 检测将其误判为“死点击”或“无语义控件”。

> **对接 `nsh`（`longbridge/nsh`）GPUI 后端的前置核查**：`nsh` 的 GPUI 后端通过 `DrawCx` 以底层原语（quads/shadows/glyphs）自绘，而非直接拼装标准 GPUI `div().id().role()`。在为 `nsh` 做适配前，必须先核实其 GPUI backend 是否将节点语义、ID 与布局 bounds 同步到 AccessKit 树；若未同步，则在 `gpui-pilot-shell` 中提供薄桥接层（或对接 `nsh_testing::agent` 的语义树）喂给 Pilot 的观测与检测器，而不强改 `gpui-pilot` 核心。

### 4.2 被动式“黑匣子”内嵌插件（`pilot-bug-capture`）

以可选 Cargo feature（`pilot-bug-capture`）交付，默认仅在 `debug_assertions` 或显式测试构建中开启，**关闭状态下热路径零开销**。

核心接口分层：
- **`BugCollector`**：订阅 `gpui-pilot` 的多订阅事件流，维护固定容量环形缓冲区（保留最近 N 步脱敏 `input -> draw -> a11y diff -> host state`），并挂载 Rust `panic` hook 与壳层错误通道。
- **`BugDetector` trait**：接收事件帧、窗口快照与宿主元信息，输出结构化 `Finding`（包含规则 ID、严重级别、触发窗口、证据事件序号与最小复现提示）。
- **`BundleWriter`**：在触发 panic 或高置信度告警时异步落盘自包含脱敏目录。

首批落地 **4 类高信噪比确定性检测器**（宁可漏报，不制造噪音）：

| 检测器 | 精确触发条件 | 防误报与观测者效应约束 |
| --- | --- | --- |
| **1. 崩溃/未捕获异常关联** | 触发 Rust `panic` hook 或宿主上报未捕获错误 | 绑定此前 N 步操作与最后一帧快照；写盘过程禁止二次 panic 或死锁 |
| **2. 焦点黑洞 / 弹窗逃逸** | `window_role == "modal"` 打开后 N 帧焦点仍留在底层窗口；或关闭 modal / 子窗后焦点落为 `None` 且无新弹窗接管 | 允许宿主通过忽略列表豁免纯通知类非模态浮层；须做“关 Pilot 手工 / 仅观察 / 自动操作 / 确认预期”四象限标定 |
| **3. 控件不可达 / 遮挡 / 零尺寸** | 带交互语义且非 `disabled`、非隐藏的控件在连续帧内 `ui_review_hit` 采样全部被遮挡，或被 `content_mask` 裁切至 0 尺寸 | 排除 `shell_regions`、已知滚动容器外裁切与正在动画过渡的节点；覆盖窄窗与跨端 DPI 缩放回归 |
| **4. 死点击（Dead Click）** | 用户/Agent 点击 `handles_pointer == true && !disabled` 且不在 `shell_regions` 内的控件后，连续 N 帧内 A11y 树、焦点、窗口列表与 `HostSurface::state` 均无变化 | 支持显式忽略列表（如复制按钮、纯埋点或外部跳转）；严禁为检测而持续强制禁用 View 缓存掩盖漏调 `cx.notify()` 问题（见 [观测者效应报告](observer-effect-study.md)） |

### 4.3 标准化脱敏 Bug Bundle 结构

每次触发导出至独立时间戳目录：

```text
bug-bundle-<timestamp>-<kind>/
  summary.json       # 规则 ID、平台/OS/DPI、窗口角色、错误/panic 摘要与证据 seq
  timeline.html      # 离线可筛选的因果时间线（仅含触发前 N 步脱敏事件）
  final.png          # 最后一帧截图（当 capture == true 时生成）
  repro-draft.jsonl  # 可编辑的最小 --batch 复现草稿（供开发者确认后回放）
```

**脱敏红线**：沿用现有隐私约束——严禁将 `PasswordInput`、用户明文文本输入、普通可打印按键值、私密路径或 URL 写入 `summary.json`、`timeline.html` 或 `repro-draft.jsonl`；截图与 ID 可能包含界面内容，仅落盘本地/受控测试目录，分享前由使用者复核。

### 4.4 主动式 Native Shell AI 巡检套件（MCP + Skill）

在 [skills/gpui-pilot/SKILL.md](../skills/gpui-pilot/SKILL.md) 基础上，为 Native Shell 增加专项巡检清单与预设，可在本地 IDE 或 Devin 云端直接执行：

- 窄窗与多档 DPI 缩放下的裁切/遮挡走查；
- 多窗口开关与关闭后焦点归位验证；
- 键盘 Tab 顺序、快捷键冲突与弹窗焦点四象限对照；
- 交互控件稳定 `.id()` / `role` / `aria_label` 缺失审查；
- 发现真实问题后直接沉淀为带 `expect` 断言的 `--batch` 回归脚本。

---

## 五、Devin 云端多端测试约定

不针对特定云平台耦合专有 SDK，统一以**无头/CLI 入口 + 退出码 + 自包含产物目录**交付给 Devin 在 macOS / Linux / Windows 云端环境执行：

- **矩阵覆盖**：
  - `demo-app`（标准 GPUI 0.3.0 / GPUI Kit 1.0 基线）；
  - Native Shell 最小壳层样例（覆盖多窗、自定义标题栏、弹窗焦点、窄窗裁切、IME/文本输入与 1 处受控注入缺陷的捕 Bug 验收）。
- **运行约束**：
  - 每次运行指定全新的 `--out <artifact-dir>`，默认关闭弹窗自动盲确认；
  - 当节点无离屏截图能力时通过 `capture: false` 降级并在 `summary.json` 显式标记 `capture_skipped`，不得静默伪造通过；
  - 统一输出：`steps.json`、`report.md`、`timeline.html`、截图（若可用）、`summary.json`（含平台、OS、后端、Rust/GPUI 版本与失败原因）。
- **回归触发流程**：验证 Windows（例如 `src/transport/windows.rs` 中的 Named Pipe）或其他跨端回归时，通过 **Sedna** 打开 Devin 网页端（`https://app.devin.ai`），选择 **Windows 宿主机**（或对应目标 OS 机器），针对已推送的功能分支执行回归测试。
- **验收标准**：
  - 三端均从干净构建独立启动通过基线用例；
  - 受控注入的 4 类问题（panic、焦点逃逸、遮挡/零尺寸、死点击）能稳定产出脱敏 Bug Bundle 且不触发误报；
  - 正式 release 构建继续保持 `PilotServer::start_from_env` 为 no-op 且 `pilot-bug-capture` 默认关闭、零热路径开销。
