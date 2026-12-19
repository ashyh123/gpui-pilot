# GPUI Pilot 中文入门

[开源计划书](roadmap.zh-CN.md) · [IDE / MCP 接入](ide-mcp.md) · [Agent Skill](../skills/gpui-pilot/SKILL.md) · [接入指南](embedding.md) · [贡献指南](../CONTRIBUTING.md)

Pilot 让开发者和外部 AI 查看、操作、验证原生 GPUI 界面。它从应用的开发构建读取控件和焦点，通过 GPUI 分发输入，把操作前后的变化写进本地交互时间线。可以完全离线使用已构建的工具，无需配置模型。

## 先跑一次

在已解锁的 Mac 上准备好命令行开发工具、Git、Python 3、curl 和 Rust 1.100.0 或更新版本。使用 rustup 时，可以单独安装测试过的工具链。

```sh
rustup toolchain install 1.100.0 --profile minimal
git clone https://github.com/ashyh123/gpui-pilot.git
cd gpui-pilot
./scripts/demo.sh
```

第一次构建会下载 Rust 依赖，校验 GPUI 0.3.0 源码压缩包，并在 `target/` 下准备独立补丁副本。示例会在后台验证连接、控件树、计数器、文本输入、悬停和确认弹窗、跨窗口操作、截图与时间线。成功后打开终端打印的 `timeline.html`。

![真实 GPUI Kit 示例中的控件状态变化](timeline.png)

## 自己操作，看看 Pilot 读到了什么

```sh
./scripts/demo.sh --kit --watch
```

点击 Increment，输入一项待办，再悬停任务并尝试删除。观察终端的 JSONL，按 Ctrl-C 结束。加上 `--kit` 会使用 GPUI Kit 1.0.0 的实际按钮和应用根视图。省略它即可切回原生 GPUI。录制期间刷新 HTML 可以查看新增记录。

想让另一个客户端同时操作这个窗口，可以在仓库根目录打开第二个终端，复制并执行第一个终端打印的 `export GPUI_PILOT_SOCKET=…` 命令，再运行下面两行。回到第一个终端就能看到点击和界面变化。

```sh
./target/debug/gpui-pilot snapshot
./target/debug/gpui-pilot click --role Button --name Increment
```

| 来源 | 含义 |
| --- | --- |
| `platform` | GPUI 收到的平台输入，包括系统合成事件 |
| `pilot` | 经校验的自动化操作 |
| `gpui` | 首帧、控件变化、焦点变化或窗口关闭 |

`after_input` 给出最近一次输入的序号。网络响应和动画也会引起变化，请用 `expect` 验证目标。出现 `dropped_before` 或 `data.truncated` 时，重新取快照，不要重复发送动作。

## 接入自己的应用

在本仓库运行 `cargo install --path . --locked` 即可安装 CLI。它不需要编译 GPUI。应用端需要显式开启 `gpui` 功能，并用 `scripts/prepare-gpui.py` 输出的 Cargo 配置构建。详见[接入步骤和可运行断言](embedding.md)及 [Rust、CLI 和 MCP 参考](reference.md)。

当前原生宿主支持 macOS 的 GPUI 0.3.0 和 GPUI Kit 1.0.0 标准后端。仅在开发构建和测试数据中启用。默认宿主可以操作应用内多个窗口。时间线省略普通输入正文，但标识、快捷键、自定义状态、独立截图和步骤日志仍可能包含敏感信息。分享前请检查文件。

欢迎用[贡献指南](../CONTRIBUTING.md)中的步骤提交一个能复现问题的最小示例。项目采用 [MIT](../LICENSE-MIT) 或 [Apache-2.0](../LICENSE-APACHE) 双许可证。
