# GPUI Pilot 开源计划书

[English roadmap](../ROADMAP.md) · [Native Shell 与自动捕 Bug 架构设计](native-shell-roadmap.zh-CN.md) · [中文入门](zh-CN.md) · [接入指南](embedding.md) · [发布问题追踪](release-issues.md) · [技术储备与设计备忘](archive/future-directions.zh-CN.md)

**永久目标。** GPUI Pilot 是 **GPUI 生态里的 Playwright MCP / Chrome DevTools MCP**：以面向 Coding Agent / IDE 的自动化运行插件作为**产品入口**，以**极薄的原生 GPUI 底座**提供支撑。

**采用验收标准**拆分为三项相互独立的信号（任何一项都不能替代另外两项）：（1）外部维护者或 Agent 离线发现或证明修好了一个真实界面问题；（2）第二位贡献者能从干净启动独立复现；（3）**开发者或 Agent 在后续界面改动中再次使用 Pilot**。

## 范围与极薄底座边界

Rust 库、CLI、MCP 服务和本地时间线查看器继续采用 [MIT](../LICENSE-MIT) 或 [Apache-2.0](../LICENSE-APACHE) 双许可证。极薄原生底座正从 macOS 扩展至跨端 GPUI 开发与测试构建（macOS / Linux / Windows，多端回归交由 Devin 云端环境验证），继续保持本地离线可用，不捆绑模型或云端账号。

原生底座严格收敛在五个原子原语：**Observe（观测）**、**Act（交互）**、**Capture（截图）**、**Wait/Verify（等待与断言）**、**Guard（护栏）**。更高层的工作流（探索性巡检、焦点/无障碍/窄窗走查、测试草稿沉淀）全部交给 Coding Agent + Skill 层，不把爬虫或重型前端塞进底座。Native Shell 适配与自动捕 Bug 规则放在同仓独立的分层 crate/模块（`gpui-pilot-shell`）中，构建在核心底座之上，不膨胀 `gpui-pilot` 核心，也不重复造 `nsh-testing` 等框架自带的 test runner。

## 已有验证

在 [817c7b0](https://github.com/ashyh123/gpui-pilot/commit/817c7b07f1e98b303763c75c6046cebb4e29643a) 与 [5fd58ef](https://github.com/ashyh123/gpui-pilot/commit/5fd58ef) 上，原生 GPUI 0.3.0 和 GPUI Kit 1.0.0 两个示例在 macOS 上均通过了 [8 项检查](../examples/demo-app/smoke.sh)。CLI 已能独立构建，应用端仍需 [GPUI 补丁](../patches/gpui-0.3.0.patch)。本地已完成 `vicanso/zedis`（`7a22557`）、`markverse-app/markverse` 与纯 GPUI `0.3.0` 应用 `berkayakin/kuana-editor`（`220ad247`，2 次 clean-launch，无 `gpui-kit` / `gpui-component`）的试用并记录在[发布问题追踪](release-issues.md)，其中两项外部修复已合并——`markverse-app/markverse` 的设置页无障碍修复（[markverse-app/markverse#96](https://github.com/markverse-app/markverse/pull/96)）与 `Y-ASLant/ElegantClipboard` 的引导页裁切及 macOS 快捷键提示修复（[Y-ASLant/ElegantClipboard#215](https://github.com/Y-ASLant/ElegantClipboard/pull/215)，`2026-12-22`，Windows/Ubuntu/macOS CI 全绿）——达成采用验收标准（1）；外部独立复现与后续改动中的持续复用仍有待验证。

## 第一阶段　先让极薄底座完全可信

- [x] 把启动服务所需的 Rust 代码缩减到几行（`PilotServer::start_from_env(cx)`），并在正式构建中保持套接字关闭（`#[cfg(not(debug_assertions))]` 返回 `Ok(None)`，见[接入指南](embedding.md)）。
- [x] 修复 `gpui-pilot doctor` 协议不匹配（移除被 `Operation` 拒绝的 `"settled"` 字段、支持 `--window`、观测失败时显式报错而非返回空告警），并让全部集成测试 mock 强制走严格的 `Operation` 反序列化。
- [x] 统一 `--batch`、`steps.json` 与 `report.md` 的失败报告（落盘批次级失败原因、目标窗口、`window_closed` 与超时补拍截图时机），并确保绑定在固定窗口上的 `expect` 在该窗口关闭后不会静默在另一窗口上判通过。
- [x] 补齐高频 Agent 输入与安全缺口：在 `engine`、`client` 与 `is_interactive_control` 三处同步放行非密码类 `MultilineTextInput` 和 `SearchInput`；禁止 `Warning`/`Critical` 弹窗按 `enter` 盲目确认；在完成全链路导出物与截图脱敏验证前继续拦截 `PasswordInput`。
- [x] 先用故意漏调 `cx.notify()` 的最小示例实测两重观测者效应（`engine::inspect` 强制重绘/禁缓存，以及 `--follow` 持续禁缓存），再决定钩子改造方案（[观测者效应实测报告](observer-effect-study.md)）。

## 第二阶段　打穿 Playwright MCP / IDE 插件入口

- [x] 升级 [src/mcp.rs](../src/mcp.rs)，使 `ui_screenshot` 直接返回 MCP 原生 `image` 内容块，并为 `ui_snapshot` 增加面向 Agent 的紧凑视图（必须保留 `value`、`hit`、`clickable`、`toggled`、`focused`、`disabled`、`expanded`），以全量 JSON 为基线对比漏控率与交互轮次。
- [x] 升级定位歧义报错（`Expected one visible target, found N`），列出候选控件详情与 `within` 消歧建议，让 Agent 单轮自纠错。
- [x] 通过本地私有实例自动发现与重编译/重启无感续连（`LazySession`），消灭手工复制 `GPUI_PILOT_SOCKET`。
- [x] 交付开箱即用的 IDE / Coding Agent `.mcp.json` 模板（[docs/ide-mcp.md](ide-mcp.md)）与精悍的官方 Agent Skill（[skills/gpui-pilot/SKILL.md](../skills/gpui-pilot/SKILL.md)），覆盖自动接入、编译重启验证闭环、基于极薄原语的焦点/无障碍/窄窗走查及已知失败防误报校验。
- [ ] 在外部应用上完成首次盲测与真实 Coding Agent 闭环试用（至少包含 1 个不使用 GPUI Kit 的原生 GPUI 应用——已完成纯 GPUI `0.3.0` 应用 `berkayakin/kuana-editor`（`220ad247`）的 2 次 clean-launch 试用，见[发布问题追踪](release-issues.md)；`zedis` 弹窗焦点四象限对照已完成，见 [zedis 焦点验证报告](zedis-focus-verification.md)；2 次 Agent 实测通过（[#1](field-trial-1-devin-macos.md) 发现 F1–F5，[#2](field-trial-2-devin-macos.md) 验证修复）；外部真人盲测待完成），记录动手时间、构建等待、重试次数及后续界面改动中的再次使用情况。

## 第三阶段　持续减薄 GPUI 补丁与接入摩擦

- [x] 为每处补丁列出对应测试、关闭路径开销和可替代的公开 API（见 [GPUI 补丁清单](patch-inventory.md)）。
- [x] 扩展 `scripts/prepare-gpui.py --check`，在清单检查之外核对 Cargo 实际依赖解析结果（`cargo tree`），并补充针对 `gpui-pre`、fork 与 vendored GPUI 的 `git apply --3way` 实用指南（见 [接入指南](embedding.md#patching-gpui-pre-forks-or-vendored-gpui)）。
- [ ] 优先向 GPUI 上游提交最窄且零热路径开销的 PR（`Window::dispatch_text_input`，已提交 [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841)，PR 包见 [patches/upstream/README.md](../patches/upstream/README.md)），随后推进本地 A11y 帧读取；一旦受支持的 GPUI 版本提供等价能力即移除对应补丁。

## 第四阶段　GPUI 跨端底座与 Devin 多端验证

详细架构蓝图见 [Native Shell 与自动捕 Bug 架构设计](native-shell-roadmap.zh-CN.md)。

- [x] **4.1 跨端传输与实例发现**：抽象 `src/transport/`（macOS/Linux 使用 Unix Domain Socket + peercred 鉴权；Windows 使用 Named Pipe + 同用户 ACL），同步跨端化 [src/discovery.rs](../src/discovery.rs) 与 `LazySession`。*（已在 macOS `96/96` 与 Devin Windows Server 2022 `x86_64-pc-windows-msvc` `95/95` 双端实机全绿通过，0 告警。）*
- [x] **4.2 平台后端解耦与能力协商**：移除 [src/lib.rs](../src/lib.rs) 与 [src/server.rs](../src/server.rs) 中硬编码的 `#[cfg(all(target_os = "macos", feature = "gpui"))]` 门控，在 [Cargo.toml](../Cargo.toml) 中按目标平台接入 `gpui_platform_{macos,linux,windows}`；握手协议增加能力声明（如 `capture: bool`），当某端离屏截图暂不可用时，仍可完整运行树观测与带护栏交互。
- [x] **4.3 多订阅时间线与可扩展协议（RT-05）**：解除 [src/timeline.rs](../src/timeline.rs) 每窗单订阅限制，并放宽 [src/client/wire.rs](../src/client/wire.rs) 对未知字段的硬断连策略，使 `--follow`、MCP 客户端与内嵌 Bug 捕捉插件可同时订阅事件流。
- [x] **4.4 Devin 云端多端验证**：提供统一的跨端无头/CLI 验证入口与自包含产物目录结构（`steps.json`、`report.md`、`timeline.html`、截图及失败摘要），在 Devin 云端环境跑通 `demo-app` 与 Native Shell 最小壳层样例的 macOS / Linux / Windows 三端回归。*（`scripts/verify-cross-platform.py --mode all` 已在 macOS `RUSTUP_TOOLCHAIN=1.100.0` 下 **18/18** 通过，并在 Devin Windows Server 2022（`20c6d6a`，LF 干净检出）下 **18/18** 通过：后台隐藏窗口恢复 9 个节点、`doctor` 零告警、`620x580` 初始截图与前台逐字节一致（SHA-256 `e513ce1b…`）。`.gitattributes`（`*.patch text eol=lf`）已落地以兼容 Windows `core.autocrlf=true` 检出；Linux 云端回归尚未执行。）*

## 第五阶段　Native Shell 适配与自动 Bug 捕捉插件

- [x] **5.1 同仓分层插件边界（`gpui-pilot-shell`）**：将 Native Shell 语义适配与 Bug 捕捉检测器放在同仓独立分层 crate/模块中，基于 `gpui-pilot` 的稳定 trait 与事件流构建；聚焦 Guard 护栏、因果时间线与自动捕 Bug，不重复造 `nsh-testing`、`kittest` 等框架自带的 test runner。*（已落地 `crates/gpui-pilot-shell`，根 `Cargo.toml` 保留 `default-members = ["."]`。）*
- [x] **5.2 Native Shell 宿主协议扩展**：扩展 `UiReviewHost`（[src/host.rs](../src/host.rs)）与 [src/prompt.rs](../src/prompt.rs)，支持上报窗口角色（`primary` / `panel` / `modal`）、自定义标题栏/浮层元信息，以及非 GPUI 区域显式声明（内嵌 WebView、终端画布、OS 原生菜单/弹窗），避免自动化与检测误报。*（已新增 `WindowRole`、`ShellRegion`、`RegionBounds`、`WindowInfo.window_role` 及 `UiReviewHost::shell_regions` 并接入 `observe_surface`。）*
- [x] **5.3 被动式“黑匣子”内嵌插件（`pilot-bug-capture`）**：作为可选的 debug/测试构建 feature 接入，关闭时热路径零开销；内置最近 N 步脱敏事件环形缓冲区、Rust `panic` hook 与壳层错误通道，首批落地 4 类高信噪比确定性检测器：（1）崩溃/未捕获异常关联、（2）焦点黑洞/弹窗逃逸、（3）可交互控件被遮挡或零尺寸（窄窗/DPI）、（4）死点击（Dead Click，带白名单并严格遵守 RT-03 观测者效应约束）。
- [x] **5.4 脱敏 Bug Bundle 导出与主动 AI 巡检 Skill**：触发异常时自动导出自包含脱敏产物（`summary.json`、`timeline.html`、最后一帧 PNG、可编辑的最小复现 `--batch` JSONL 草稿，严禁落盘密码与明文输入），并交付可在本地与 Devin 运行的 Native Shell MCP/Skill 巡检套件。*（已落地 `crates/gpui-pilot-shell/src/bundle.rs` 与 [skills/gpui-pilot-shell/SKILL.md](../skills/gpui-pilot-shell/SKILL.md)。）*

## 暂缓项与重启门控

| 暂缓投入项 | 当前暂缓理由 | 硬性重启条件 |
| --- | --- | --- |
| 自主 UI 爬虫 / `ddmin` 复现缩减 | Agent + Skill 调用极薄原语即可完成探索，且避免底座承担爬虫误报维护债 | Agent + Skill 已被证实不足，且宿主支持确定性状态重置 |
| 重型时光机 Web 查看器 / 多语言代码生成 | 尚未证实 `steps.json`、可编辑 JSONL 草稿与轻量 `timeline.html` 解释不清问题 | 出现具体外部复验案例表明现有摘要和 JSONL 无法定位原因，或用户明确需要生成 Rust 测试 |
| 通用 AST/CST 补丁器（`cargo-pilot`） | 语法锚点命中不等于绘制生命周期语义等价 | 至少 2 个活跃外部项目卡在同一处补丁适配，且具备行为等价验证测试 |
| `PasswordInput` 自动化与分级鉴权 | 明文输入可能落入 `steps.json`、报告或截图 | 先验证敏感内容绝不进入任何导出物、MCP 输出与截图 |
| macOS 锁屏离屏补丁、NDP、DST、视觉回写 Rust | macOS 核心 IDE/Agent 高频复用尚未跑通 | 活跃 GPUI IDE/Agent 用户明确受阻，或出现第二个后端维护者共同推进 |

## 试用记录

可以把下面的提纲复制到本地笔记。对外分享前应取得项目所有者同意，并对摘要进行脱敏。

- 应用及提交版本、macOS、Rust、GPUI、可选的 Kit 版本和 Pilot 提交版本
- 接入步骤、手工配置时间、构建时间、改动文件和阻塞点
- 任务目标、初始状态、人工或 Agent 步骤、Pilot 步骤及重试次数
- 预期和实际结果、断言、对应事件序号，以及后续界面改动是否再次使用
- 复现次数、问题分类、独立确认结果、可选的问题或测试链接

每次完成试用后根据证据勾选进度，保持中英文计划书同步。原始轨迹、参数与截图默认留在本地。

历史提案与早期技术储备归档于 `docs/archive/`：[2026-12-18 产品计划提案](archive/product-plan-2026-12-18.zh-CN.md) · [技术储备与设计备忘](archive/future-directions.zh-CN.md)。
