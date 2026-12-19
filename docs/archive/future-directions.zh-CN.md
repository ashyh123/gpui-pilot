# GPUI Pilot 技术储备、源码红队与远期备忘

[中文计划书](../roadmap.zh-CN.md) · [English Roadmap](../../ROADMAP.md) · [GPUI 补丁清单](../patch-inventory.md) · [发布问题追踪](../release-issues.md)

> **文档定位（非承诺储备池）**：本项目的永久北极星已锚定为 **「1 做产品入口（GPUI 版 Playwright MCP / Chrome DevTools MCP）+ 2 做极薄底座」**。所有当前排期、验收条件与暂缓重启门控均以 [中文计划书](../roadmap.zh-CN.md) 和 [English Roadmap](../../ROADMAP.md) 为唯一准绳；本文仅沉淀经源码核验的**底层技术储备、红队隐患清单（RT-01..RT-09）与条件触发的远期构想**。

---

## 一、架构边界：为什么坚持「重入口 + 极薄底座」

| 层级 | 职责边界 | 该放在这里的能力 | 明确移出底座的能力 |
| --- | --- | --- | --- |
| **1. 产品入口层**<br>（IDE / Coding Agent / Skill） | 面向开发者与 Agent 的工作流入口 | 原生 MCP（含 `image` 截图与高信噪比快照）、定位歧义消歧提示、私有实例自动发现与重启续连、官方 `.mcp.json` 与 Agent Skill | 把探索性检查、焦点/A11y/窄窗走查、测试草稿编排保留在 Agent + Skill 层 |
| **2. 极薄底座层**<br>（GPUI 进程内桥接） | 仅提供可靠、安全、持续减薄的原子能力 | 五大原子原语：**Observe**、**Act**、**Capture**、**Wait/Verify**、**Guard**，外加轻量 `timeline.jsonl` 辅助记录 | 不在底座硬编码状态机爬虫、`ddmin` 缩减器、重型时光机前端、Storybook 矩阵或跨框架抽象 |

---

## 二、经源码核验的技术纠偏与底层实现储备

### 2.1 破解生态碎片化（BUG-06）的现实边界
- **Tier-0 零补丁的能力边界（已核实 `gpui 0.3.0` 源码）**：`Window::render_to_image` 与 `painted_quads` 受 `#[cfg(any(test, feature = "test-support"))]` 门控，`rendered_scene` 受 `#[cfg(feature = "bench-support")]` 门控——开启它们同样会改变依赖指纹并触发双倍编译税；且无补丁时既无法在不唤醒 macOS VoiceOver 的情况下读取 A11y 树，也没有 `ui_review_hit`、`ui_review_input` 与 `background_ui_review`。
- **务实推进顺序**：短期不写通用 AST/CST 补丁器；优先补齐 `scripts/prepare-gpui.py --check` 的 `cargo tree` 实际解析核对与 `gpui-pre`/fork/vendored `git apply --3way` 文档，同时向上游提交 ~5 行零热路径开销的 `Window::dispatch_text_input` PR。
- **远期储备（满足门控后再启用）**：若 ≥2 个独立外部项目卡在同一补丁冲突且具备行为等价测试，可引入 `cargo_metadata` + `ra_ap_syntax` 语义插桩器，或用 macOS `AXUIElement` + `ScreenCaptureKit` + `CGEventPostToPid` 做无重编译只读外挂。

### 2.2 深层探针、复杂交互与无头渲染储备（条件触发）
- **`TextLayout` / `Scene` / `TabStopMap` 探针**：可在 `TextLayout::paint_lines` 采集截断信号、在 `Scene` 扫描同层重叠、用 `Frame.tab_stops` 与 `a11y.focus_ids` 差集定位 Tab 死停；但几何异常（正常省略号、滚动裁切、浮层遮挡）必须先与“已知问题/已修复”对照标定，不能直接判为应用缺陷。
- **MCP 紧凑快照的信息保真约束**：[`src/bin/gpui_pilot.rs#L1020-L1045`](../../src/bin/gpui_pilot.rs#L1020-L1045) 现有的 `format_node_line()` 丢弃了 `value`、`toggled`、`clickable`、`hit` 和 `bounds`，**不可直接原样搬进 MCP**；MCP 紧凑视图必须保留关键状态字段，并以全量 JSON 为基线实测漏控率与交互轮次。
- **动效控制与静止判定**：`cx.set_reduce_motion(true)` 只能作为**可选测试开关**，默认必须保留应用原有行为；`WaitIdle` 可利用 `invalidator.is_dirty() || !next_frame_callbacks.is_empty() || scene.animation_frame_interval().is_some()`，但仍需配合显式 `expect`。
- **macOS 锁屏与跨平台无头渲染**：`MetalRenderer::render_scene_to_image` 属于 `PlatformRenderer` trait 方法而非 `Window` 公开 API，用于真实 macOS 窗口无锁屏截图仍需改 `gpui` / `gpui_platform_macos` 补丁；跨平台 CI（Linux `wgpu`/`llvmpipe` + Windows `WARP`）在活跃用户明确受阻后再立项。
- **测试沉淀路径**：短期不从单窗脱敏的 `timeline.jsonl` 直接反推多语言测试；若需要沉淀回归用例，应从含完整参数的 `steps.json` 生成带前置条件和占位符的可编辑 `--batch` JSONL 草稿，经开发者确认预期后再运行。

---

## 三、红队源码审查清单（RT-01..RT-09，全部已对照源码核实）

| 编号 | 隐患与影响 | 代码实锤 | 处理策略与落点 |
| --- | --- | --- | --- |
| **RT-01** | `Type` 与交互识别遗漏 `MultilineTextInput` / `SearchInput`；`PasswordInput` 暂不得直接放行 | [`src/engine.rs#L186-L198`](../../src/engine.rs#L186-L198)、[`src/client.rs#L416-L418`](../../src/client.rs#L416-L418)、[`src/bin/gpui_pilot.rs#L1154-L1176`](../../src/bin/gpui_pilot.rs#L1154-L1176) 三处均未包含 `MultilineTextInput`；而 [`src/client.rs#L797-L810`](../../src/client.rs#L797-L810) 与 `report.md` 会落盘明文参数 | **Phase 1 必修**：三处同步放行非密码类 `MultilineTextInput` / `SearchInput`；`PasswordInput` 继续拦截直至全链路脱敏就绪 |
| **RT-02** | `Warning`/`Critical` 弹窗盲按 `enter` 确认 + 同 UID 无分级鉴权 | [`src/server.rs#L475`](../../src/server.rs#L475) 默认 `install_prompt: true`（普通开发模式也生效），[`src/prompt.rs#L149-L152`](../../src/prompt.rs#L149-L152) 在 `Critical` 弹窗按 `enter` 无条件触发 `PromptResponse(0)` | **Phase 1 必修**：禁止 `Warning`/`Critical` 弹窗按 `enter` 默认确认；分级权限握手纳入脱敏门控后置项 |
| **RT-03** | 两重观测者效应可能掩盖漏调 `cx.notify()` 的脏缓存 Bug | 效应 A：[`src/engine.rs#L23-L33`](../../src/engine.rs#L23-L33) 每次观测强制 `draw()` 并切换 `set_ui_review`；效应 B：`--follow` 持续开启 `a11y.inspecting` 全局禁用 View 缓存（因 `reuse_paint` 跳过 `div.rs`） | **Phase 1 先实测**：用故意漏调 `cx.notify()` 的最小示例对比无 Pilot / 仅 `--follow` / `snapshot` 三条路径，再设计解耦方案 |
| **RT-04** | `settle()` 25ms 启发式与 `guard_context` 过脆 | [`src/client.rs#L248-L282`](../../src/client.rs#L248-L282) 遇异步网络易假稳定、遇光标/动效易 3s 超时；[`src/engine.rs#L118-L124`](../../src/engine.rs#L118-L124) 全量哈希易致 `stale_ref` | 保留显式 `expect` 兜底，后续结合实测引入 `async_channel` 唤醒与可选 `reduce_motion` |
| **RT-05** | 单订阅限制与 `wire.rs` 僵硬白名单自断扩展 | [`src/timeline.rs#L518-L524`](../../src/timeline.rs#L518-L524) 限制每窗单订阅；[`src/client/wire.rs#L221-L240`](../../src/client/wire.rs#L221-L240) 遇未知字段直接断连 | 协议演进时引入能力协商与扩展字段透传，避免破坏性断连 |
| **RT-06** | `--features pilot` 改变依赖指纹引发“双倍编译税” | `Cargo.toml` 拉入 `test-support` / `runtime_shaders`，与常规 `cargo run` 不共享缓存 | 通过 `cargo tree` 明确隔离并持续减少补丁与 feature 耦合 |
| **RT-07** | `gpui-pilot doctor` 在真实宿主上 100% 静默失效，且全量测试 mock 绕过协议校验 | [`src/bin/gpui_pilot.rs#L857-L860`](../../src/bin/gpui_pilot.rs#L857-L860) 发送 `"settled": false` 被 [`src/protocol.rs#L60-L67`](../../src/protocol.rs#L60-L67) `deny_unknown_fields` 拒绝并吞错；`tests/` 下零处 mock 走 `Operation` 反序列化；`run_doctor` 忽略 `--window` | **Phase 1 最高优必修**：删去 `"settled": false`、支持 `--window`、显式上报观测失败，并强制所有 mock 走真实 `Operation` 解码 |
| **RT-08** | `--batch` 失败报告无法自证退出原因，且 `report.md` 缺窗口上下文 | [`src/bin/gpui_pilot.rs#L757-L790`](../../src/bin/gpui_pilot.rs#L757-L790) 缺少最后断言/JSON 错/IO 错未写入 `Session`；[`src/client.rs#L899-L927`](../../src/client.rs#L899-L927) 省略 `window`、`window_closed` 与失败补拍截图时机 | **Phase 1 必修**：统一写入批次级失败原因、目标窗口与截图时机 |
| **RT-09** | 固定窗口关闭后带 `expect` 可能静默在另一窗口判通过 | [`src/client.rs#L484-L524`](../../src/client.rs#L484-L524) 为支撑 `cmd-w` 关子窗用例保留了回退到主窗的逻辑，但带 `expect` 时未区分预期切窗与意外切窗 | **Phase 1 必修**：保持无 `expect` 的 `cmd-w` 回退兼容；带 `expect` 且未显式允许切窗时不得静默在另一窗口通过 |

---

## 四、远期非承诺技术构想（Moonshots）

以下构想依托 GPUI 独特架构红利，仅在核心 Playwright MCP 入口实现高频复用的前提下，按外部需求单独评审立项：

1. **GPUI 确定性仿真测试（DST）**：基于 GPUI 单前景执行器与上游 `TestPlatform` / `TestDispatcher` 注入可控 RNG 调度种子，以 `Scene` 几何/文本 Blake3 哈希做帧断言，用 `64-bit Seed` 重演 UI 竞态。
2. **双向视觉-源码回写（`fix-a11y`）**：利用 GPUI 链式 Builder 与源码 `file:line:col` 溯源，在检测到缺失/重复 `.id()` 或 `aria_label` 时生成局部 Rust AST 补丁。
3. **「功能 + 布局 + 掉帧归因」一体化性能剖析**：扩展 `Window::draw` 采集 `layout`/`prepaint`/`paint` 耗时与掉帧尖峰，并与交互因果链对齐。
4. **人机同屏协作驾驶舱（Co-Pilot Overlay & Handoff）**：在原生窗口顶层渲染事件穿透提示框指导人类处理高危或需人工接管的步骤，完成后交回 Agent 续跑。
5. **跨框架原生桌面标准协议（NDP）**：利用 `protocol`/`locator`/`client`/`mcp`/`compositor` 零 `gpui` 依赖的现状，远期抽离 `pilot-core` + `PilotDriver` trait 供其他原生 GUI 框架接入。

> **执行提醒**：当前唯一需要按序落地的路线见 [中文计划书](../roadmap.zh-CN.md)（第一阶段立信排雷 → 第二阶段打穿 Playwright MCP / IDE 入口 → 第三阶段减薄补丁）。对外部仓库（如 `zedis` 弹窗焦点案例）提报缺陷前，须先完成「关 Pilot 手工 / 仅观察 / 自动操作 / 确认预期」四象限对照，避免将观测盲区误判为应用缺陷。
