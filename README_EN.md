<div align="right">
  🌐 Language:
  <a href="./README.md"><kbd>简体中文</kbd></a>
  <kbd><strong>✔ English</strong></kbd>
  ·
  <a href="https://tongzh-seu.github.io/RackTop/?lang=en"><kbd>✨ Product Website</kbd></a>
</div>

<p align="center">
  <img src="docs/assets/readme/racktop-icon.png" alt="RackTop macOS Logo" width="300" />
</p>

<h2 align="center">Multiple Servers, One Training Workspace</h2>

<p align="center">
  📊 Monitor compute resources, 🔄 sync projects, 🚀 launch jobs, and 📈 stay on top of every run.
</p>

<p align="center">
RackTop is a desktop workspace for individual researchers and small teams managing GPU servers. It brings compute status, remote terminals, project assets, and training jobs from multiple Linux servers into one place.
Find the right GPU before launching a job, monitor resources and processes while it runs, and keep projects, datasets, and models ready when switching between servers.
</p>

<p align="center">
  <a href="https://github.com/Tongzh-SEU/RackTop/releases/latest"><img src="https://img.shields.io/github/v/release/Tongzh-SEU/RackTop?style=flat-square&logo=github&label=release" alt="Release"></a>
  <a href="https://github.com/Tongzh-SEU/RackTop/stargazers"><img src="https://img.shields.io/github/stars/Tongzh-SEU/RackTop?style=flat-square&logo=github&label=stars" alt="GitHub Stars"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-1687b8?style=flat-square" alt="Platform">
  <a href="https://github.com/Tongzh-SEU/RackTop/releases"><img src="https://img.shields.io/github/downloads/Tongzh-SEU/RackTop/total?style=flat-square&logo=github&label=downloads" alt="Downloads"></a>
  <a href="https://github.com/Tongzh-SEU/RackTop/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-green?style=flat-square" alt="GPL-3.0 License"></a>
</p>

<p align="center">
  <img src="docs/assets/readme/fleet-overview.png" alt="Fleet-wide compute overview" width="33%">
  <img src="docs/assets/readme/history-heatmap.png" alt="Resource history heatmap" width="33%">
  <img src="docs/assets/readme/idle-compute.png" alt="Idle compute filtering" width="33%">
</p>

## Download

Current stable release: **v1.26.3**

| Platform | Installer | Download |
| --- | --- | --- |
| macOS Apple Silicon | `RackTop_1.26.3_macos-arm64-unsigned.dmg` | [Download for macOS](https://github.com/Tongzh-SEU/RackTop/releases/download/v1.26.3/RackTop_1.26.3_macos-arm64-unsigned.dmg) |
| Windows x64 | `RackTop_1.26.3_x64-setup.exe` | [Download for Windows](https://github.com/Tongzh-SEU/RackTop/releases/download/v1.26.3/RackTop_1.26.3_x64-setup.exe) |
| Linux Ubuntu/Debian x64 | `RackTop_1.26.3_amd64.deb` | [Download for Linux](https://github.com/Tongzh-SEU/RackTop/releases/download/v1.26.3/RackTop_1.26.3_amd64.deb) |

See [GitHub Releases](https://github.com/Tongzh-SEU/RackTop/releases) for additional versions.

A DEB installer is available for Linux. A portable AppImage is also available on the Releases page above.

If macOS blocks the app the first time you open it, go to **System Settings → Privacy & Security** and allow the app to open.

If Windows reports that "Smart App Control has blocked an app that may be unsafe," search for **Smart App Control** in Settings and turn it off.

## A Note from the Author
<p align="center">
<a href="https://www.star-history.com/?repos=tongzh-seu%2Fracktop&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=tongzh-seu/racktop&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=tongzh-seu/racktop&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=tongzh-seu/racktop&type=date&legend=top-left" width="50%"/>
 </picture>
</a>
</p>
As the number of lab servers grows, keeping projects in sync, launching jobs, and checking server status becomes increasingly cumbersome. Asking AI to handle these tasks often consumes a surprising amount of time and tokens, so I built RackTop to bring these repetitive operations into a tool you can actually use directly.

Of course, building the app itself also consumed plenty of tokens. At least now, the next time I launch a job, I will not have to explain the servers, projects, and commands all over again.

## Key Features

- **Multi-server compute overview**: View GPU, CPU, system memory, temperature, utilization, and process status in one place, then quickly locate resources by server or GPU.
- **Idle compute discovery**: Filter available GPUs by VRAM, utilization, occupancy, and idle duration, then open a remote terminal or proceed directly to job launch.
- **Remote terminals**: Open server terminals over SSH for quick environment checks, file inspection, and pre-launch troubleshooting.
- **Project asset management**: Organize working directories by project and associate them with datasets and models. Check their status across servers, synchronize copies, and restore missing assets.
- **Launch profiles and job management**: Save project-level launch profiles and switch working directories, GPU IDs, shell commands, hyperparameters, and log paths across servers and GPUs before launching and monitoring jobs from one place.
- **Runtime status and history**: Inspect RackTop jobs and external processes, logs, resource monitoring, history heatmaps, and notifications for offline servers, high temperatures, idle resources, and process exits.
- **Secure connections**: Supports SSH Agent, keys, passwords, `~/.ssh/config`, ProxyJump, and host key fingerprint verification. Unknown hosts are never accepted automatically.
- **Full Chinese & English bilingual UI**: Switch instantaneously between Simplified Chinese and English from the top bar or **Settings → General**, paired with bilingual docs and an [Apple-inspired GitHub Pages product website](https://tongzh-seu.github.io/RackTop/?lang=en).

## AI Orchestration, Exact GPU Allocation & Multi-Agent Hub (Dev Features)

RackTop now unifies **GPU server management** and **AI agent orchestration** inside the **AI & Orchestration** workspace and standard MCP/HTTP APIs:

1. **Standard AI & MCP Interface (`racktop-mcp` + Authenticated Localhost HTTP `/mcp`)**
   - Exposes 38 unified MCP tools, 7 read-only resources (`racktop://cluster/overview`, `racktop://allocations`, `racktop://agents`, etc.), and prompt templates.
   - Ships both a standalone stdio MCP server (`racktop-mcp`) and a localhost-only (`127.0.0.1`) Bearer-authenticated HTTP REST + `/mcp` server so Claude Desktop, Cursor, Codex, and Antigravity can manage RackTop directly.
   - Promo video: [`docs/demos/01_mcp_agent_api.mp4`](docs/demos/01_mcp_agent_api.mp4)
2. **Project-Level Pinpoint GPU Allocation (`serverId + gpuIndex`)**
   - Dynamically create, inspect, edit, pause/resume, force-reassign, and release exact GPU indices per project with `exclusive`/`shared` conflict detection, live VRAM/utilization telemetry, and full MCP/Agent CRUD.
   - Promo video: [`docs/demos/02_project_gpu_allocation.mp4`](docs/demos/02_project_gpu_allocation.mp4)
3. **Automated Experiment Script Loader & Runner (with AI Wake-Up)**
   - Continuously scans local or remote SSH directories for `racktop-experiments.json` manifests and `# @racktop`-annotated `.sh`/`.py` scripts, deduplicates and queues runs respecting `dependsOn` and project GPU allocations (`CUDA_VISIBLE_DEVICES` / `ASCEND_RT_VISIBLE_DEVICES`), retries automatically, and wakes AI to inspect logs and recover when failures persist.
   - Promo video: [`docs/demos/03_auto_experiment_runner.mp4`](docs/demos/03_auto_experiment_runner.mp4)
4. **AI Provider Access & Natural-Language Task Dispatch**
   - Manage OpenAI-compatible (DeepSeek, Qwen, vLLM, Ollama), Anthropic Claude, and Google Gemini APIs with isolated credential storage or environment variables, and dispatch natural-language cluster management tasks in `execute` or read-only `plan_only` mode with full tool-call audit trails.
   - Promo video: [`docs/demos/04_ai_provider_dispatch.mp4`](docs/demos/04_ai_provider_dispatch.mp4)
5. **SSH-Free Offline Telemetry Relay (Mobile-Ready)**
   - When direct SSH is blocked or you are off-network, a zero-dependency POSIX push agent on each GPU server periodically syncs compact ~1 KB JSON telemetry (with change-threshold deduplication) to a **Private GitHub Repo (zero-quota ETag polling)**, **Secret GitHub Gist (zero git history bloat)**, or **Custom HTTPS / Cloudflare Worker endpoint**. RackTop automatically falls back to relay snapshots when SSH fails, laying the foundation for a future mobile client.
   - Promo video: [`docs/demos/05_offline_telemetry_relay.mp4`](docs/demos/05_offline_telemetry_relay.mp4)
6. **AI Agent Hub: Multi-Account Codex & Antigravity Quota Aggregation & Cross-Dialogue**
   - Manage multiple **Codex** and **Antigravity** accounts and API keys (`api_key`, `oauth_profile`, `local_cli`), aggregate remaining 5h/7d rate windows, per-model quotas, tokens, and estimated USD cost from local session directories, Usage APIs, or live metering.
   - Orchestrate **Master Agent → Sub-Agent delegation (`master_delegate`)** using automatic remaining-quota routing or manual account pinning, or run **multi-round direct Codex ⇄ Antigravity peer dialogue (`peer_dialogue`)**.
   - Promo video: [`docs/demos/06_multi_agent_hub.mp4`](docs/demos/06_multi_agent_hub.mp4)

### Quick MCP Setup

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

## Security and Data

- RackTop never accepts an unverified host key automatically, and a changed fingerprint blocks the connection.
- Passwords are never written to command lines, logs, or SQLite. They remain in session memory or the system keychain.
- RackTop never runs `sudo` or modifies remote servers without confirmation.
- Server, project, dataset, model, launch profile, and history data is stored in the local application data directory. Uninstalling the app usually does not remove this data automatically. To remove everything, first export or delete data from the app settings, then clear the application data directory according to your operating system.

## Developer Guide

RackTop is built with Tauri 2, React, TypeScript, Rust, and SQLite. Development requires Node.js 20+, the stable Rust toolchain, and the system OpenSSH client.

```bash
npm install
npm run dev
npm run tauri dev
```

Run the frontend build and Rust tests:

```bash
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

Build a local package:

```bash
npm run tauri build
```

On macOS, the application bundle and DMG are written to `src-tauri/target/release/bundle/`. GitHub Actions builds the macOS and Windows installers separately.

## Product Guide

### 1. Add a Server

Start by selecting **Add Server**. Enter the SSH address, port, and login user; choose SSH Agent, key, or password authentication as needed; and verify the host key. RackTop reads server resources over SSH, so no additional service needs to be installed on the server.

![Add an SSH server](docs/assets/readme/add-server.png)

### 2. View Server and GPU Status

The overview displays the GPU count, GPU memory, system memory, and online status for each server. Open a server to inspect utilization, memory, temperature, active processes, and CPU status for every GPU, then select a card for more details.

![Server overview](docs/assets/readme/overview.png)

![Fleet-wide compute overview](docs/assets/readme/fleet-overview.png)

### 3. Use the Remote Terminal

When you need to inspect an environment, open the remote terminal for the relevant server. It reuses the configured SSH connection and is suitable for running checks, confirming directories, validating Python environments, and troubleshooting launch issues.

![Remote terminal](docs/assets/readme/terminal.png)

### 4. Find Idle Compute Resources

In **Idle Compute**, filter resources by GPU utilization, available VRAM, process occupancy, and idle duration. Select the launch button to begin creating a job, or select the terminal button to open a remote terminal without changing the job configuration.

![Idle compute filtering](docs/assets/readme/idle-compute.png)

### 5. View Resource History

Resource History presents recent GPU usage as a heatmap, with the time axis fixed on the left and the layout adapting to the window size. Use it to see when a server is busy, identify GPUs that have remained idle, and spot unusual changes during a run.

![Resource history heatmap](docs/assets/readme/history-heatmap.png)

### 6. Manage Projects, Datasets, and Models

Projects are the core unit of long-term organization. After associating datasets and models with a project, RackTop checks their paths and replica status on the target server. When moving a job to another server, use the synchronization dialog to identify missing assets and synchronize or restore them. A dataset or model can be associated with multiple projects.

![Synchronize projects, datasets, and models](docs/assets/readme/sync-dialog.png)

### 7. Create and Launch a Job

Launch profiles are saved per project. The same hyperparameter configuration can use different working directories, GPU IDs, and commands on different servers. When you paste an existing command, RackTop recognizes `cd`, `CUDA_VISIBLE_DEVICES`, and project log paths, then generates a preview before launch. If no project log path is provided, RackTop uses its own managed log path so logs remain available from the Jobs view.

![Launch a job](docs/assets/readme/launch-task.png)

After launch, open **My Processes** to view job status, logs, and resource usage, or to safely stop a RackTop job or external process.
