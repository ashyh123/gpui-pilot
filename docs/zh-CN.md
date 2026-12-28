# GPUI Pilot 中文入门

[English](../README.md) · [开源计划书](roadmap.zh-CN.md) · [IDE / MCP 接入](ide-mcp.md) · [Agent Skill](../skills/gpui-pilot/SKILL.md) · [接入指南](embedding.md) · [参考文档](reference.md) · [贡献指南](../CONTRIBUTING.md)

**你的 Agent 看到了“Archive”，界面却移动了。GPUI Pilot 拒绝误点“Delete all”。**

离线验证 Agent 在原生 GPUI 应用里的点击是否真正带来了预期变化——安全、可追溯。

![第一幕：裸坐标点击误触 Delete all；第二幕：GPUI Pilot 拒绝过期 ref、重新观测并验证 Archived: 3](race-demo.gif)

在 macOS 上运行 `./scripts/demo-race.sh`，即可现场查看第一幕（裸坐标点击误触 Delete all）与第二幕（GPUI Pilot 拒绝过期 ref、重新观测并验证 `Archived: 3`）的对比。

## 为什么与众不同

- **守卫令牌（Guard token）** — 操作绑定到观测时的那一帧；标识、布局、焦点或状态只要变化就直接拒绝（`stale_ref`）。
- **只写一次，随后验证** — 每个操作只发送一次，结果不明确时绝不重放（`outcome: unknown`）。内联 `expect` 在操作完成后立刻检查预期变化；`--batch` 模式下最后一次输入之后必须跟一条断言，否则判为失败。
- **因果时间线** — 独立的 `--follow` 连接区分 `platform` / `pilot` / `gpui`，记录被拒绝的操作（`REJECTED (stale_ref)`），显式标注缺口（`dropped_before` / `data.truncated`），并导出离线 `timeline.html`。

可搭配任意 CLI、Rust 测试代码或 MCP 客户端使用，完全离线运行，无需内置模型、API Key 或托管账号。

## 快速开始

1. 前置条件：已解锁的 Mac、命令行开发工具（Command Line Tools）、Git 与 curl。
2. 安装 **Python 3.11+**：`brew install python@3.12`（安装后运行 `python3` 仍可能打印系统自带的 3.9——这是正常的；脚本会自动查找 `python3.12` 或 `python3.11`，也可以显式设置 `PYTHON=/path/to/python3.12`）。
3. 如尚未安装 **rustup**：运行 `brew install rustup`，然后执行 `export PATH="$(brew --prefix rustup)/bin:$PATH"`——或使用官方安装器 <https://rustup.rs>。
4. 安装已测试的 Rust 工具链：`rustup toolchain install 1.100.0 --profile minimal`。
5. 执行 `rustc --version` 验证。

完成后克隆仓库并运行竞态对比演示：

```sh
git clone https://github.com/ashyh123/gpui-pilot.git
cd gpui-pilot
./scripts/demo-race.sh
```

第一次运行会下载依赖并校验 GPUI 0.3.0 源码压缩包。GPUI 补丁（[`patches/gpui-0.3.0.patch`](../patches/gpui-0.3.0.patch)）只应用于 `target/` 下的副本；你的 Cargo registry 源码与其他仓库不会被修改（Cargo 仍会照常将依赖下载到默认缓存目录）。

> 第一幕会发出一次真实的 macOS 鼠标点击并移动鼠标指针。**视你的环境配置而定，macOS 可能会要求**给终端授予辅助功能权限（系统设置 › 隐私与安全性 › 辅助功能）；如果第一幕报权限错误，请先授权或改用 `--act2-only`。Pilot 自己的操作经由 GPUI 派发，不需要额外权限。

| 命令 | 说明 |
| --- | --- |
| `./scripts/demo-race.sh` | 第一幕（裸坐标点击误触 **Delete all** → `Tasks: 0`）对比第二幕（Pilot 拒绝过期 ref、重新观测并验证 `Archived: 3`）。支持 `--act1-only`、`--act2-only`。 |
| `./scripts/demo.sh` | 在后台窗口运行 8 项检查并导出离线 `timeline.html`。 |
| `./scripts/demo.sh --watch` | 自己操作可见窗口，实时观察终端 JSONL 事件。按 Ctrl-C 退出。 |
| `./scripts/demo.sh --kit` | 使用 GPUI Kit 1.0 按钮和应用根视图运行同样的 8 项检查。 |
| `./scripts/demo.sh --kit --watch` | 操作 GPUI Kit 1.0 示例并同步录制。 |

打开终端打印的 `timeline.html`，即可按来源筛选事件并展开状态差异。在终端打印的 `Artifacts:` 输出目录中，`./scripts/demo-race.sh` 会生成 PNG 截图、`report.md`、`steps.json` 与 `timeline.*`（`report.md` 会链接已捕获的 PNG 截图），而 `./scripts/demo.sh` 只生成 PNG 截图与 `timeline.*`（不包含 `report.md` 或 `steps.json`）。

![真实 GPUI Kit 示例中的控件状态变化](timeline.png)

在这段 GPUI Kit 运行记录中，事件 2 点击了 **Increment**，事件 3 报告了计数和减号按钮的变化。时间线负责记录顺序，断言负责校验结果。

| 来源 | 含义 |
| --- | --- |
| `platform` | GPUI 收到的平台输入，包括系统合成事件 |
| `pilot` | 经校验的自动化操作（含被拒绝的 `REJECTED (stale_ref)` 记录） |
| `gpui` | 首帧、控件变化、焦点变化或窗口关闭 |

## CLI 与零配置自动发现

只需安装独立 CLI（无需 Zed 源码或编译 GPUI）：

```sh
cargo install --path . --locked
gpui-pilot --version
```

应用端需显式开启可选的 `gpui` 功能（详见[接入指南](embedding.md)），并在**调试构建**中设置 `GPUI_PILOT=1` 启动零配置本地自动发现：

```sh
# 在你的应用目录中：让 Cargo 使用本地打过补丁的 GPUI 0.3.0
PILOT_CONFIG=$(python3 /path/to/gpui-pilot/scripts/prepare-gpui.py)
GPUI_PILOT=1 cargo run --features pilot --config "$PILOT_CONFIG"
```

当只有一个实例在运行时，CLI 与 MCP 客户端会自动连接，无需复制 socket 路径：

```sh
gpui-pilot ps
gpui-pilot doctor
gpui-pilot snapshot
gpui-pilot click --role Button --name Increment
gpui-pilot wait-for --id count-label --name 'Count: 1'
gpui-pilot --mcp
```

同时运行多个应用时，可用 `--app <name>` 或 `--pid <pid>` 指定目标（详见 [IDE / MCP 接入](ide-mcp.md)）。`GPUI_PILOT_SOCKET` 仅作为可选的显式覆盖保留。

## 兼容性

- **GPUI 0.3.0** — crates.io 发布版本，在 `target/` 内应用补丁。
- **gpui-fast 0.1.23** — 用 `gpui-fast` feature 代替 `gpui`，并运行 `scripts/prepare-gpui.py --target gpui-fast`。
- **GPUI Kit 1.0** — 标准 GPUI 后端（可通过 `./scripts/demo.sh --kit` 验证）。
- **gpui-component 1.0** — 已通过 [`examples/component-check/`](../examples/component-check/) 验证（详见 [`docs/release-issues.md`](release-issues.md)）。

CLI 在 macOS 和 Linux 上通过 Unix socket 连接应用，在 Windows 上使用命名管道。它只能看到 GPUI 窗口，看不到桌面上的其他内容。控件需要稳定的 ID 和无障碍元数据才能被可靠识别；自绘区域和系统原生菜单可能需要单独检查。

## 当前状态

- **以 macOS 为主。** Windows 宿主已在 Windows Server 2022 上通过跨平台检查（v0.2.0）；Linux 宿主尚未完整跑过，也不支持截图。快速上手脚本仅适用于 macOS。
- **仅限开发构建** — `PilotServer::start_from_env` 在 release 构建下为空操作。
- **需要一处小规模 GPUI 补丁** — 共 7 个文件、7 组钩子，详见 [`docs/patch-inventory.md`](patch-inventory.md)。
- **上游 PR 推进中** — 首个最小辅助方法（`Window::dispatch_text_input`）已提交为 [zed-industries/gpui#841](https://github.com/zed-industries/gpui/pull/841)（详情见 [`patches/upstream/README.md`](../patches/upstream/README.md)）。
- **真实案例** — 使用 Pilot 在 `markverse-app/markverse` 中发现并验证的设置页无障碍修复已合并至 [markverse-app/markverse#96](https://github.com/markverse-app/markverse/pull/96)。

## 隐私与许可证

仅在开发构建和测试数据中启用 Pilot 服务。任何有权访问 socket 的同用户进程都可以控制该应用。时间线会省略普通输入文本和可打印按键，但 ID、快捷键、自定义状态、截图和操作日志仍可能包含敏感信息，分享前请先检查产物。

欢迎按[贡献指南](../CONTRIBUTING.md)提交可复现的最小示例。项目采用 [MIT](../LICENSE-MIT) 或 [Apache-2.0](../LICENSE-APACHE) 双许可证。补丁后的 [上游 GPUI](https://github.com/zed-industries/gpui) 副本保留其 Apache 2.0 许可证。
