<div align="right">
  🌐 Language:
  <kbd><strong>✔简体中文</strong></kbd>
  <a href="./README_EN.md"><kbd>English</kbd></a>
  ·
  <a href="https://tongzh-seu.github.io/RackTop/"><kbd>✨ 产品主页 / Website</kbd></a>
</div>

<p align="center">
  <img src="docs/assets/readme/racktop-icon.png" alt="RackTop macOS Logo" width="300" />
</p>

<h2 align="center">多台服务器，一个训练工作台</h2>

<p align="center">
  📊 查看算力、🔄 同步项目、🚀 启动任务，📈 并持续掌握运行状态。
</p>

<p align="center">
RackTop 是面向个人研究者和小型团队的 GPU 服务器桌面工作台，将分散在多台 Linux 服务器的算力状态、远程终端、项目资料和训练任务集中管理。
启动前快速找到合适的 GPU，运行中持续掌握资源与进程状态，切换服务器时让项目、数据集和模型保持就绪。
</p>

<p align="center">
  <a href="https://github.com/Tongzh-SEU/RackTop/releases/latest"><img src="https://img.shields.io/github/v/release/Tongzh-SEU/RackTop?style=flat-square&logo=github&label=release" alt="Release"></a>
  <a href="https://github.com/Tongzh-SEU/RackTop/stargazers"><img src="https://img.shields.io/github/stars/Tongzh-SEU/RackTop?style=flat-square&logo=github&label=stars" alt="GitHub Stars"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-1687b8?style=flat-square" alt="Platform">
  <a href="https://github.com/Tongzh-SEU/RackTop/releases"><img src="https://img.shields.io/github/downloads/Tongzh-SEU/RackTop/total?style=flat-square&logo=github&label=downloads" alt="Downloads"></a>
  <a href="https://github.com/Tongzh-SEU/RackTop/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-green?style=flat-square" alt="GPL-3.0 License"></a>
</p>



<p align="center">
  <img src="docs/assets/readme/fleet-overview.png" alt="全局算力总览" width="33%">
  <img src="docs/assets/readme/history-heatmap.png" alt="资源历史热力图" width="33%">
  <img src="docs/assets/readme/idle-compute.png" alt="空闲算力筛选" width="33%">
</p>


## 下载

当前稳定版：**v1.26.3**

| 平台 | 安装包 | 下载 |
| --- | --- | --- |
| macOS Apple Silicon | `RackTop_1.26.3_macos-arm64-unsigned.dmg` | [下载 macOS 版本](https://github.com/Tongzh-SEU/RackTop/releases/download/v1.26.3/RackTop_1.26.3_macos-arm64-unsigned.dmg) |
| Windows x64 | `RackTop_1.26.3_x64-setup.exe` | [下载 Windows 版本](https://github.com/Tongzh-SEU/RackTop/releases/download/v1.26.3/RackTop_1.26.3_x64-setup.exe) |
| Linux Ubuntu/Debian x64 | `RackTop_1.26.3_amd64.deb` | [下载 Linux 版本](https://github.com/Tongzh-SEU/RackTop/releases/download/v1.26.3/RackTop_1.26.3_amd64.deb) |

更多版本见 [GitHub Releases](https://github.com/Tongzh-SEU/RackTop/releases)。

Linux 提供 DEB 安装包；需要便携版本时，可在上方 Releases 页面下载 AppImage。

macOS版本若首次打开时提示应用来源受限，请前往“系统设置 → 隐私与安全性”，确认允许打开该应用。
Windows版本若提示“智能应用控制已阻止可能不安全的应用”，请在“设置”中搜索“智能应用控制”，并将其关闭。

## 作者的话

<p align="center">
<a href="https://www.star-history.com/?repos=tongzh-seu%2Fracktop&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=tongzh-seu/racktop&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=tongzh-seu/racktop&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=tongzh-seu/racktop&type=date&legend=top-left" width="50%"/>
 </picture>
</a>
</p>


实验室服务器越来越多以后，项目之间的同步、任务运行和服务器状态查看会变得越来越麻烦。把这些事情交给 Agent 做，往往又会浪费不少 token 和时间，所以我决定开发 RackTop，把这些重复的操作收进一个真正可操作的工具里。

当然，开发这个 App 的过程本身也花了很多 token，笑死。至少现在，下一次启动任务时不用再从头解释一遍服务器、项目和命令了。

## 主要功能

- **多服务器算力总览**：集中查看 GPU、CPU、系统内存、温度、利用率和进程状态，并按服务器与 GPU 快速定位资源。
- **空闲算力发现**：按显存、利用率、占用状态和持续空闲时间筛选可用 GPU，直接打开远程终端或进入启动任务流程。
- **远程终端**：通过 SSH 打开服务器终端，适合临时检查环境、查看文件和处理启动前问题。
- **项目资料管理**：按项目管理工作目录，并关联数据集和模型；支持跨服务器检查状态、同步副本和补齐缺失资料。
- **启动配置与任务管理**：保存项目级启动配置，在不同服务器和 GPU 上切换工作目录、GPU 卡号、Shell 命令、超参数和日志路径，再统一启动和监测任务。
- **运行状态与历史**：查看 RackTop 任务和外部进程、日志、资源监测、历史热力图，以及离线、高温、空闲和进程退出通知。
- **安全连接**：支持 SSH Agent、密钥、密码、`~/.ssh/config`、ProxyJump 和 Host Key 指纹核验，不自动接受未知主机。
- **中英文双语界面**：软件内置简体中文与 English 实时一键切换（顶部快捷切换 + 设置 → 通用持久化），同步维护双语文档与 [Apple 风格 GitHub Pages 产品主页](https://tongzh-seu.github.io/RackTop/)。

## AI 调度、显卡分配与多 Agent 协同（开发版新特性）

RackTop 正从「GPU 监控工作台」升级为 **面向服务器与 AI Agent 的统一调度中枢**，在左侧 **「AI 与调度」** 工作区及标准 MCP/HTTP 接口中提供以下六大能力：

1. **AI / MCP 标准工具接口（`racktop-mcp` + 本地认证 HTTP `/mcp`）**
   - 内置 38 个统一 MCP 工具、7 类只读资源（`racktop://cluster/overview`、`racktop://allocations`、`racktop://agents` 等）与 Prompt 模板。
   - 同时提供独立 stdio MCP 二进制 `racktop-mcp` 与仅限本机监听（`127.0.0.1`）的 Bearer Token 认证 REST + `/mcp` 端点，Claude Desktop、Cursor、Codex、Antigravity 等 Agent 均可直接接入操控集群。
   - 配套演示动画：[`docs/demos/01_mcp_agent_api.mp4`](docs/demos/01_mcp_agent_api.mp4)
2. **项目级精确显卡分配（精确到服务器与 GPU 卡号）**
   - 将具体服务器的指定显卡编号（`serverId + gpuIndex`）动态分配给具体项目，支持独占（`exclusive`）/ 共享（`shared`）、暂停/恢复、强制重分配、冲突检测与实时显存/利用率聚合，并全面开放给 MCP Agent 动态增删改查。
   - 配套演示动画：[`docs/demos/02_project_gpu_allocation.mp4`](docs/demos/02_project_gpu_allocation.mp4)
3. **自动实验加载与无缝脚本调度（异常自动唤起 AI）**
   - 定时扫描本地或远端 SSH 目录中的 `racktop-experiments.json` 清单及带 `# @racktop` 注释头的 `.sh` / `.py` 实验脚本，自动去重入队，严格按依赖链（`dependsOn`）和项目分配的显卡自动注入 `CUDA_VISIBLE_DEVICES` / `ASCEND_RT_VISIBLE_DEVICES` 无缝执行；重试仍失败时自动唤起已配置的 AI 读取日志诊断并处理。
   - 配套演示动画：[`docs/demos/03_auto_experiment_runner.mp4`](docs/demos/03_auto_experiment_runner.mp4)
4. **AI API 接入管理与自然语言集群调度**
   - 支持接入 OpenAI 兼容（DeepSeek / Qwen / vLLM / Ollama）、Anthropic Claude、Google Gemini API（密钥隔离存储或环境变量注入），通过自然语言直接驱动多轮工具调用，支持 `execute`（自动执行）与 `plan_only`（只读规划）双模式与完整调用审计。
   - 配套演示动画：[`docs/demos/04_ai_provider_dispatch.mp4`](docs/demos/04_ai_provider_dispatch.mp4)
5. **无 SSH 离线遥测中继（为移动端同步奠基）**
   - 当无法直连 SSH 或身处外网时，GPU 服务器端运行零依赖 POSIX 上报脚本（内置变化去重与精简 ~1 KB JSON 协议），每 60 秒将状态推送至 **私有 GitHub 仓库（ETag 零配额轮询）**、**Secret GitHub Gist（零 Git 历史膨胀）** 或 **自建 HTTPS / Cloudflare Worker 端点**；桌面端在 SSH 断连时自动回退至中继快照，未来手机端也可直接拉取同一精简协议。
   - 配套演示动画：[`docs/demos/05_offline_telemetry_relay.mp4`](docs/demos/05_offline_telemetry_relay.mp4)
6. **AI Agent 协同中心：Codex & Antigravity 多账号额度汇总与互相对话**
   - 支持同时管理多个 **Codex** 与 **Antigravity** 账号及 API Key（支持本地 CLI 会话目录解析、Usage / Quota API 轮询与实时 Token/费用计费），一屏汇总 5h/7d 窗口剩余额度与各模型配额。
   - 支持 **总 Agent 拆解并按剩余额度自动/手动派发子 Agent（`master_delegate`）** 以及 **Codex ⇄ Antigravity 多轮直接互相对话（`peer_dialogue`）**，真正实现「服务器管理 + AI Agent 调度」一体化。
   - 配套演示动画：[`docs/demos/06_multi_agent_hub.mp4`](docs/demos/06_multi_agent_hub.mp4)

### MCP 快速接入示例

```json
{
  "mcpServers": {
    "racktop": {
      "command": "racktop-mcp",
      "args": ["--data-dir", "~/Library/Application Support/com.racktop.desktop"]
    }
  }
}
```


## 安全与数据

- Host Key 未确认时不会自动接受；指纹变化会阻止连接。
- 密码不会写入命令行、日志或 SQLite，只保存在会话内存或系统钥匙串。
- RackTop 不会自动执行 `sudo` 或未经确认修改远程服务器。
- 服务器、项目、数据集、模型、启动配置和历史数据保存在本机应用数据目录；卸载应用通常不会自动删除这些数据，如需彻底清理请先在应用设置中导出或删除，再按操作系统清理应用数据目录。

## 开发者说明

RackTop 使用 Tauri 2、React、TypeScript、Rust 和 SQLite 构建。开发环境需要 Node.js 20+、Rust stable 和系统 OpenSSH。

```bash
npm install
npm run dev
npm run tauri dev
```

运行前端构建和 Rust 测试：

```bash
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

本地打包：

```bash
npm run tauri build
```

macOS 的应用和 DMG 会输出到 `src-tauri/target/release/bundle/`。GitHub Actions 会分别构建 macOS 和 Windows 安装包。

## 产品说明书

### 1. 添加服务器

第一次使用时，从“添加服务器”开始。填写 SSH 地址、端口和登录用户，按需要选择 SSH Agent、密钥或密码，并完成 Host Key 核验。RackTop 会通过 SSH 读取服务器资源，不需要在服务器安装额外服务。

![添加 SSH 服务器](docs/assets/readme/add-server.png)

### 2. 查看服务器与 GPU 状态

总览页按服务器展示 GPU 数量、GPU 显存、系统内存和在线状态。进入服务器后，可以查看每张 GPU 的利用率、显存、温度、当前进程和 CPU 状态；点击卡片可以继续查看细节。

![服务器概览](docs/assets/readme/overview.png)

![全局算力总览](docs/assets/readme/fleet-overview.png)

### 3. 使用远程终端

需要临时检查环境时，打开对应服务器的远程终端。终端复用已配置的 SSH 连接，适合执行检查命令、确认目录、验证 Python 环境或排查任务启动问题。

![远程终端](docs/assets/readme/terminal.png)

### 4. 发现空闲算力

在“空闲算力”中按 GPU 使用情况、可用显存和是否有进程占用筛选资源。点击启动按钮会进入启动任务，点击终端按钮只打开远程终端，不会改变任务配置。

![空闲算力筛选](docs/assets/readme/idle-compute.png)

### 5. 查看资源历史

资源历史以热力图展示近期 GPU 使用情况，时间坐标固定在左侧并随窗口自适应。它适合快速判断一台服务器什么时候繁忙、哪些 GPU 长时间空闲，以及任务运行是否出现异常波动。

![资源历史热力图](docs/assets/readme/history-heatmap.png)

### 6. 管理项目、数据集和模型

项目是长期管理的核心。为项目关联数据集和模型后，RackTop 会检查它们在目标服务器上的路径和副本状态；需要在另一台服务器运行时，可以从同步弹窗查看缺失项并执行同步或补齐。一个数据集或模型可以被多个项目关联。

![项目、数据集和模型同步](docs/assets/readme/sync-dialog.png)

### 7. 创建启动任务

启动配置按项目保存。同一套超参数可以针对不同服务器切换工作目录、GPU 卡号和运行命令；粘贴已有命令时，RackTop 会识别其中的 `cd`、`CUDA_VISIBLE_DEVICES` 和项目日志路径，并在启动前生成预览。未提供项目日志路径时，RackTop 使用自己的受管日志路径，便于在任务页统一查看日志。

![启动任务](docs/assets/readme/launch-task.png)

启动后可以在“我的进程”中查看任务状态、日志和资源占用，并安全结束任务或外部进程。
