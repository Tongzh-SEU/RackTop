import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'

export type AppLocale = 'zh-CN' | 'en'

export const LOCALE_STORAGE_KEY = 'racktop:locale'

export function normalizeLocale(raw?: string | null): AppLocale {
  if (!raw) return 'zh-CN'
  const lower = raw.trim().toLowerCase()
  return lower === 'en' || lower.startsWith('en-') ? 'en' : 'zh-CN'
}

export function loadInitialLocale(preferred?: string | null): AppLocale {
  if (preferred) return normalizeLocale(preferred)
  if (typeof window !== 'undefined') {
    try {
      const saved = window.localStorage.getItem(LOCALE_STORAGE_KEY)
      if (saved) return normalizeLocale(saved)
    } catch {
      // Ignore storage failures in restricted contexts.
    }
  }
  return 'zh-CN'
}

// Curated exact-match dictionary covering core navigation, views, settings, dialogs, and all 6 new features.
const EXACT_ZH_TO_EN: Record<string, string> = {
  // Brand & Primary Navigation
  '算力监控': 'Compute Monitor',
  '关于 RackTop': 'About RackTop',
  '总览': 'Overview',
  '算力总览': 'Fleet Overview',
  'RackTop 总览': 'RackTop Overview',
  '空闲算力': 'Idle Compute',
  '寻找空闲算力': 'Find Idle Compute',
  '我的进程': 'My Processes',
  '当前用户任务': 'Current User Jobs',
  '我的项目': 'My Projects',
  '跨服务器文件同步': 'Cross-Server Asset Sync',
  'AI 与调度': 'AI & Orchestration',
  'AI 与调度中心': 'AI & Orchestration Hub',
  'MCP · 显卡分配 · 实验自动化 · AI 调度 · 离线中继 · Agent 协同': 'MCP · GPU Allocation · Auto Experiments · AI Dispatch · Offline Relay · Agent Hub',
  '资源发现': 'Resource Discovery',
  '所有服务器': 'All Servers',
  '服务器': 'Servers',
  '搜索': 'Search',
  '搜索服务器': 'Search servers',
  '清除搜索': 'Clear search',
  '没有匹配的服务器': 'No matching servers',
  '暂时离线 · 可重新连接': 'Temporarily offline · Reconnectable',
  '等待首次采样': 'Waiting for first sample',
  '有你的任务': 'Has your running jobs',
  '添加服务器': 'Add Server',
  '导入 / 导出配置': 'Import / Export Config',
  '日志': 'Activity Log',
  '设置': 'Settings',
  '刷新全部': 'Refresh All',
  '刷新': 'Refresh',
  '预约与通知': 'Reservations & Alerts',
  '采集已暂停': 'Sampling Paused',
  '刚刚': 'Just now',
  '尚未记录': 'Not recorded yet',
  '正在检查更新': 'Checking for updates',

  // Common Buttons & Dialogs
  '取消': 'Cancel',
  '保存': 'Save',
  '保存设置': 'Save Settings',
  '保存中…': 'Saving…',
  '完成': 'Done',
  '关闭': 'Close',
  '删除': 'Delete',
  '编辑': 'Edit',
  '确认': 'Confirm',
  '重试': 'Retry',
  '启动': 'Launch',
  '停止': 'Stop',
  '暂停': 'Pause',
  '恢复': 'Resume',
  '同步': 'Sync',
  '复制': 'Copy',
  '已复制到剪贴板': 'Copied to clipboard',
  '设置已保存': 'Settings saved',
  '在线': 'Online',
  '离线': 'Offline',
  '连接中': 'Connecting',
  '未知': 'Unknown',
  '全部': 'All',
  '全部状态': 'All Statuses',
  '全部项目': 'All Projects',
  '全部服务器': 'All Servers',
  '未关联': 'Unassigned',
  '终端': 'Terminal',
  '远程终端': 'Remote Terminal',
  '概览': 'Overview',
  '显卡': 'GPUs',
  '进程': 'Processes',
  '历史': 'History',
  '连接': 'Connection',
  '存储': 'Storage',

  // Settings Sheet
  '偏好设置': 'Preferences',
  '外观、采样与历史': 'Appearance, Sampling & History',
  '通用': 'General',
  '界面语言': 'Interface Language',
  '切换应用显示的简体中文或英文界面': 'Switch the desktop app interface between Simplified Chinese and English.',
  '简体中文': '简体中文 (Chinese)',
  'English': 'English',
  '显示新手引导': 'Show Onboarding Guide',
  '在算力总览顶部显示五步清单，引导完成服务器接入、添加数据集或模型、项目关联、启动配置和首次任务。': 'Show the 5-step getting-started checklist at the top of Fleet Overview.',
  '显示添加服务器引导': 'Show Add-Server Guide',
  '新增服务器时先显示 SSH 安全连接说明，包括认证方式、Host Key 核验和远端历史设置。': 'Show SSH security tips, authentication options, and host key verification when adding a server.',
  '外观': 'Appearance',
  '主题': 'Theme',
  '跟随系统': 'System',
  '浅色': 'Light',
  '深色': 'Dark',
  '界面缩放': 'Interface Zoom',
  '设置界面缩放': 'Set interface zoom',
  '每行最多卡片数': 'Max Cards Per Row',
  '默认 3 片，空间不足时自动减少': 'Default 3 cards; reduces automatically on narrow windows.',
  '菜单栏状态': 'Menu Bar Status',
  '扩展模式固定显示待处理预约和异常进程数量': 'Expanded mode pins pending reservations and process alerts.',
  '紧凑': 'Compact',
  '扩展': 'Expanded',
  '我的任务标记色': 'My Job Accent Color',
  '用于显存光标、你的任务标签与侧栏提示': 'Used for VRAM indicators, your process badges, and sidebar dots.',
  '减少非必要动效': 'Reduce Non-Essential Motion',
  '也会自动尊重系统“减少动态效果”设置': 'Also respects your OS Reduce Motion preference automatically.',
  '采样': 'Sampling',
  '后台最低采样间隔': 'Min Background Sampling Interval',
  '进程刷新': 'Process Refresh',
  '实时趋势窗口': 'Real-Time Trend Window',
  '保存历史数据': 'Save History Data',
  '使用本地 SQLite，固定保留最近 90 天': 'Stored in local SQLite with 90-day retention.',
  '空闲与告警': 'Idle & Alerts',
  '启用空闲与告警通知': 'Enable Idle & Alert Notifications',
  '关闭后仍会采集和显示状态，但不发送系统通知': 'Still collects and displays telemetry without sending OS notifications.',
  '空闲 GPU 阈值': 'Idle GPU Threshold',
  '空闲通知持续时间': 'Idle Notification Duration',
  '显存释放阈值': 'VRAM Release Threshold',
  '系统 MEM 告警': 'System Memory Alert',
  '系统 MEM 告警阈值': 'System memory alert threshold',
  '温度告警': 'Temperature Alert',

  // Activity Log
  '当前运行周期 · 退出 App 后清空': 'Current Session · Cleared on Quit',
  '发送数据': 'Sent',
  '接收数据': 'Received',
  '本次逻辑写入': 'Logical Writes',
  '本地历史占用': 'Local History Size',
  '失败': 'Failed',

  // Orchestration View Tabs
  '显卡分配': 'GPU Allocations',
  '实验自动化': 'Auto Experiments',
  'AI 接入管理': 'AI Providers',
  'Agent 协同': 'Agent Hub',
  'Agent / MCP': 'Agent / MCP',
  '离线中继': 'Offline Relay',

  // Feature 2: GPU Allocations
  '项目级显卡分配（精确到服务器与显卡号）': 'Project-Level GPU Allocations (Exact Server & GPU Index)',
  '动态增删改查每个项目在具体服务器上的具体 GPU 编号，自动冲突校验，支持 MCP Agent 与 AI 自动调度。': 'Dynamically allocate, edit, pause, or release specific GPUs per project with automatic conflict validation and full MCP/AI agent support.',
  '新增分配': 'Add Allocation',
  '新增项目显卡分配': 'Add Project GPU Allocation',
  '编辑项目显卡分配': 'Edit Project GPU Allocation',
  '目标项目': 'Target Project',
  '目标服务器': 'Target Server',
  '显卡号（GPU Index）': 'GPU Index',
  '分配模式': 'Allocation Mode',
  '独占（exclusive）': 'Exclusive',
  '共享（shared）': 'Shared',
  '状态': 'Status',
  '生效中（active）': 'Active',
  '已暂停（paused）': 'Paused',
  '已释放（released）': 'Released',
  '优先级': 'Priority',
  '备注': 'Note',
  '若存在其他项目冲突，强制重新分配给当前项目': 'Force reassign if another project holds this GPU',
  '保存分配': 'Save Allocation',
  '独占': 'Exclusive',
  '共享': 'Shared',
  '生效中': 'Active',
  '已暂停': 'Paused',
  '已释放': 'Released',
  '管理显卡分配': 'Manage GPUs',
  '选用项目已分配显卡': 'Use Project GPUs',
  '暂无项目显卡分配': 'No project GPU allocations yet',
  '点击右上角“新增分配”或让 AI Agent 通过 MCP 工具自动为项目分配具体服务器的具体显卡号。': 'Click "Add Allocation" above or let an AI Agent allocate exact server GPUs via MCP tools.',

  // Feature 3: Automated Experiments
  '自动实验加载与脚本调度引擎': 'Automated Experiment Script Loader & Scheduler',
  '自动扫描本地或远端目录中的实验清单（racktop-experiments.json）与脚本，按依赖与项目显卡分配无缝排队执行，异常时自动唤起 AI。': 'Scan local or remote directories for manifests (racktop-experiments.json) and scripts, queue jobs respecting dependencies and GPU allocations, and auto-escalate failures to AI.',
  '立即扫描并调度': 'Scan & Dispatch Now',
  '添加扫描源': 'Add Scan Source',
  '手动加实验': 'Add Experiment',
  '启用自动调度器': 'Enable Auto-Scheduler',
  '最大并发': 'Max Concurrency',
  '失败自动唤起 AI': 'Auto-Wake AI on Failure',
  '新增实验脚本扫描源': 'Add Experiment Scan Source',
  '来源名称': 'Source Name',
  '所属项目': 'Project',
  '来源类型': 'Source Type',
  '远端 SSH 目录': 'Remote SSH Directory',
  '本地目录（沙箱/本机）': 'Local Directory (Sandbox/Host)',
  '目录或清单路径': 'Directory or Manifest Path',
  '匹配规则': 'File Pattern',
  '保存扫描源': 'Save Scan Source',
  '手动添加实验任务': 'Add Experiment Job Manually',
  '实验名称': 'Experiment Name',
  '关联项目': 'Project',
  '执行环境': 'Execution Target',
  '远端 SSH 服务器': 'Remote SSH Server',
  '本地隔离沙箱': 'Local Isolated Sandbox',
  '需要 GPU 数': 'Required GPUs',
  '工作目录': 'Working Directory',
  '执行命令': 'Command',
  '加入队列': 'Enqueue',
  '扫描': 'Scan',
  '排队中': 'Queued',
  '运行中': 'Running',
  '已完成': 'Completed',
  '已取消': 'Cancelled',
  '待 AI 处理': 'Needs AI',
  '本地目录': 'Local Dir',
  '远端 SSH': 'Remote SSH',
  '本地沙箱': 'Local Sandbox',
  '待分配': 'Pending',
  '实验日志': 'Experiment Log',

  // Feature 4: AI Provider Management
  'AI 接入管理与自然语言任务调度': 'AI Provider Access & Natural-Language Orchestration',
  '接入 OpenAI 兼容 / DeepSeek / Anthropic / Gemini / 本地模型 API，直接用自然语言调度集群、分配显卡或诊断实验。': 'Connect OpenAI-compatible, DeepSeek, Anthropic, Gemini, or local LLM APIs to orchestrate servers, allocate GPUs, and diagnose experiments.',
  '添加 AI 提供方': 'Add AI Provider',
  '配置 AI API 接入': 'Configure AI API Provider',
  '本地 Ollama / vLLM': 'Local Ollama / vLLM',
  '名称': 'Name',
  '协议类型': 'Protocol',
  'OpenAI 兼容（DeepSeek / Qwen / vLLM / Ollama）': 'OpenAI-Compatible (DeepSeek / Qwen / vLLM / Ollama)',
  'API Key（安全存储，不回显）': 'API Key (stored securely, never echoed)',
  '或读取环境变量名': 'Or Environment Variable',
  '设为默认 AI': 'Set as Default Provider',
  '允许 AI 直接调用 RackTop 写工具': 'Allow AI to Execute Mutating RackTop Tools',
  '保存接入': 'Save Provider',
  '默认': 'Default',
  '可自动执行工具': 'Auto-Execute Tools',
  '仅规划建议': 'Plan Only',
  '测试连接': 'Test Connection',
  'AI 集群管理调度台': 'AI Cluster Orchestration Console',
  '自动执行（可调用工具）': 'Execute (Tool Calling Enabled)',
  '仅分析规划（只读）': 'Plan Only (Read-Only)',
  '派发给 AI': 'Dispatch to AI',
  '统计当前空闲显卡，并将最优空闲卡分配给需要算力的项目': 'Summarize idle GPUs and allocate optimal GPUs to projects',
  '扫描所有实验脚本源并按依赖顺序安排运行': 'Scan all experiment sources and schedule runs by dependency',
  '检查失败或待 AI 处理的实验日志并给出修复方案': 'Inspect failed or needs-AI experiment logs and suggest fixes',

  // Feature 6: Multi-Account Codex & Antigravity Agent Hub
  'AI Agent 管理：Codex & Antigravity 多账号额度汇总与互相对话': 'AI Agent Hub: Multi-Account Codex & Antigravity Quota & Cross-Dialogue',
  '统一汇聚多账号 Codex 与 Antigravity 的剩余额度（支持本地会话日志解析、官方 Usage API 轮询与实时计费），并支持总 Agent 自动/手动分派子 Agent 或两家直接互相对话。': 'Aggregate remaining quota across multiple Codex and Antigravity accounts (local session logs, Usage APIs, and live metering), and orchestrate Master → Sub-Agent delegation or direct Codex ⇄ Antigravity dialogue.',
  '刷新全部额度': 'Refresh All Quotas',
  '添加 Agent 账号': 'Add Agent Account',
  '平均剩余额度': 'Avg Remaining',
  '累计 Token': 'Total Tokens',
  '估算费用': 'Est. Cost',
  '配置 Codex / Antigravity 账号或 API': 'Configure Codex / Antigravity Account or API',
  'Codex 本地 CLI 订阅': 'Codex Local CLI Profile',
  'Codex API / 团队额度': 'Codex API / Team Quota',
  'Antigravity OAuth 账号': 'Antigravity OAuth Account',
  'Antigravity API Key': 'Antigravity API Key',
  '账号名称': 'Account Name',
  'Agent 厂商': 'Agent Vendor',
  '接入形态': 'Auth Mode',
  '多账号 OAuth 配置': 'Multi-Account OAuth Profile',
  '本地 CLI 订阅会话': 'Local CLI Session',
  '对话协议': 'Chat Protocol',
  'OpenAI 兼容': 'OpenAI-Compatible',
  '默认模型': 'Default Model',
  '额度采集来源': 'Quota Source',
  '本地会话/额度导出目录（如 ~/.codex/sessions）': 'Local Session / Quota Directory (e.g. ~/.codex/sessions)',
  'Usage / Quota API 轮询': 'Usage / Quota API Polling',
  '仅按 RackTop 调用实时计费': 'RackTop Live Metering Only',
  '会话/额度目录路径': 'Session / Quota Directory Path',
  'API Key / Token（安全隔离存储）': 'API Key / Token (Isolated Secure Store)',
  '或环境变量名': 'Or Environment Variable',
  '能力标签（逗号分隔）': 'Capability Tags (comma-separated)',
  '优先级（越高越优先）': 'Priority (higher wins)',
  '月预算上限 USD（0 为不限）': 'Monthly Budget Cap USD (0 = unlimited)',
  '保存账号': 'Save Account',
  '总 Agent 调度与 Codex ⇄ Antigravity 互相对话台': 'Master Agent Orchestrator & Codex ⇄ Antigravity Dialogue Studio',
  '总 Agent 拆解并派发子 Agent': 'Master Agent → Delegate Sub-Agents',
  'Codex ⇄ Antigravity 多轮直接互相对话': 'Codex ⇄ Antigravity Multi-Round Peer Dialogue',
  '按剩余额度自动选择账号': 'Auto-Route by Remaining Quota',
  '手动指定具体账号': 'Manual Account Selection',
  '试算 Codex 路由': 'Preview Codex Route',
  '试算 Antigravity 路由': 'Preview Antigravity Route',
  '总 Agent 账号（留空自动选最高额度）': 'Master Agent Account (blank = auto highest quota)',
  '自动路由（剩余额度最优）': 'Auto-Route (Highest Remaining Quota)',
  'Codex 子 Agent / 对话账号': 'Codex Sub-Agent / Dialogue Account',
  '自动选 Codex 最优额度账号': 'Auto-Pick Best Codex Quota Account',
  'Antigravity 子 Agent / 对话账号': 'Antigravity Sub-Agent / Dialogue Account',
  '自动选 Antigravity 最优额度账号': 'Auto-Pick Best Antigravity Quota Account',
  '互相对话轮数': 'Dialogue Rounds',
  '派发子 Agent': 'Delegate Sub-Agents',
  '开始互相对话': 'Start Cross-Dialogue',
  '总 Agent 派发': 'Master Delegation',
  'Codex ⇄ Antigravity 互相对话': 'Codex ⇄ Antigravity Dialogue',
  '自动额度路由': 'Auto Quota Routing',
  '手动指定账号': 'Manual Pinning',
  '让 Antigravity 规划 4090 与 A100 两阶段微调排期，由 Codex 自动生成 racktop-experiments.json 和训练脚本': 'Have Antigravity plan 4090/A100 phases and Codex generate racktop-experiments.json & scripts',
  '让 Antigravity 与 Codex 互相评审显存 OOM 排查方案，收敛为可直接运行的配置': 'Have Antigravity and Codex peer-review an OOM mitigation plan into a runnable config',

  // Feature 1: MCP / Agent Interface
  'AI Agent 与 MCP 标准工具接口': 'AI Agent & Standard MCP Tool Interface',
  '未运行': 'Stopped',
  '监听地址（仅限本机）': 'Bind Host (Localhost Only)',
  '端口': 'Port',
  '启用本地 HTTP / MCP 服务': 'Enable Local HTTP / MCP Server',
  '要求 Bearer Token 鉴权': 'Require Bearer Token Authentication',
  '允许外部 Agent 调用写操作工具': 'Allow External Agents to Call Write Tools',
  '轮换 Token': 'Rotate Token',
  '应用并重启服务': 'Apply & Restart Server',
  'MCP 客户端配置（Claude Desktop / Cursor / Codex / Antigravity）': 'MCP Client Config (Claude Desktop / Cursor / Codex / Antigravity)',
  '复制配置': 'Copy Config',
  'MCP / Agent 工具调试台': 'MCP / Agent Tool Playground',
  '试运行': 'Run Tool',
  'JSON 参数': 'JSON Arguments',
  '只读': 'Read-Only',
  '写操作': 'Mutating',

  // Feature 5: Offline Telemetry Relay
  '无 SSH 离线遥测中继（为未来移动端同步奠基）': 'SSH-Free Offline Telemetry Relay (Mobile-Ready)',
  '当 SSH 端口不可达或身处外网时，由 GPU 服务器定时将精简 JSON 状态推送至私有 GitHub 仓库、Secret Gist 或 HTTPS 端点；RackTop 与未来手机端可零 SSH 拉取并在 SSH 断连时自动回退。': 'When SSH is unreachable or on mobile networks, GPU servers periodically push ~1 KB JSON telemetry to a private GitHub repo, Secret Gist, or HTTPS endpoint with automatic SSH fallback.',
  '新增中继通道': 'Add Relay Channel',
  '配置离线遥测中继通道': 'Configure Offline Telemetry Relay Channel',
  '通道名称': 'Channel Name',
  '中继模式': 'Relay Provider',
  '私有 GitHub 仓库（ETag 零配额轮询）': 'Private GitHub Repo (ETag Zero-Quota Polling)',
  '私有 GitHub Gist（零 Git 历史膨胀）': 'Secret GitHub Gist (Zero Git Bloat)',
  '自建 HTTPS / Cloudflare Worker 端点': 'Custom HTTPS / Cloudflare Worker Endpoint',
  '同步周期（秒）': 'Sync Interval (sec)',
  '过期判定（秒）': 'Stale Threshold (sec)',
  '访问 Token（Fine-Grained PAT）': 'Access Token (Fine-Grained PAT)',
  '当直接 SSH 连接失败时自动回退从本中继拉取快照': 'Automatically fall back to this relay when direct SSH fails',
  '保存中继通道': 'Save Relay Channel',
  'GitHub 私有仓库': 'Private GitHub Repo',
  'GitHub Gist': 'GitHub Gist',
  'HTTPS 中继': 'HTTPS Relay',
  'SSH 断连自动回退': 'Auto SSH Fallback',
  '立即同步': 'Sync Now',
  '尚未配置离线遥测中继': 'No offline telemetry relay configured',
  '配置一个私有 GitHub 仓库、Secret Gist 或 HTTPS 端点，即使无法直连 SSH（或使用未来移动端）也能实时掌握每张显卡状态。': 'Configure a private GitHub repo, Secret Gist, or HTTPS endpoint to track every GPU without direct SSH.',
  '服务端上报脚本（无 Python 依赖）': 'Server Push Agent Script (Zero Python Deps)',
  '复制脚本': 'Copy Script',
}

// Ordered regex replacements for dynamic interpolated strings (counts, timestamps, percentages, etc.).
const PATTERN_ZH_TO_EN: Array<[RegExp, string | ((...args: string[]) => string)]> = [
  [/^(\d+)\s*\/\s*(\d+)\s*台在线$/, '$1 / $2 online'],
  [/^正在刷新全部\s*·\s*(\d+)\/(\d+)\s*台$/, 'Refreshing all · $1/$2'],
  [/^(\d+)\s*秒采样$/, '$1s interval'],
  [/^(\d+)\s*秒$/, '$1s'],
  [/^(\d+)\s*分钟$/, '$1 min'],
  [/^(\d+)\s*小时$/, '$1 hr'],
  [/^(\d+)\s*片$/, '$1 cards'],
  [/^(\d+)\s*秒前$/, '$1s ago'],
  [/^(\d+)\s*分钟前$/, '$1m ago'],
  [/^(\d+)\s*小时前$/, '$1h ago'],
  [/^(\d+)\s*天前$/, '$1d ago'],
  [/^周期\s*(\d+)s$/, 'Every $1s'],
  [/^最高剩余\s*([\d.]+)%$/, 'Max $1% left'],
  [/^剩余\s*([\d.]+)%$/, '$1% left'],
  [/^(\d+)\/(\d+)\s*账号启用$/, '$1/$2 active'],
  [/^多账号额度池（(\d+)）$/, 'Multi-Account Quota Pool ($1)'],
  [/^跨 Agent 协同与互相对话记录（(\d+)）$/, 'Cross-Agent Collaboration & Dialogue History ($1)'],
  [/^脚本扫描源（(\d+)）$/, 'Script Scan Sources ($1)'],
  [/^实验队列与运行记录（(\d+)）$/, 'Experiment Queue & Runs ($1)'],
  [/^最近 AI 调度记录（(\d+)）$/, 'Recent AI Dispatch History ($1)'],
  [/^运行中\s*·\s*(.+)$/, 'Running · $1'],
  [/^目标：(.+)$/, 'Goal: $1'],
  [/^依赖：(.+)$/, 'Depends on: $1'],
  [/^优先级\s*(-?\d+)$/, 'Priority $1'],
  [/^分配者：(.+)$/, 'Assigned by: $1'],
  [/^备注：(.+)$/, 'Note: $1'],
  [/^AI 诊断：(.*)$/, 'AI Diagnosis: $1'],
  [/^最终汇总：(.*)$/, 'Final Summary: $1'],
  [/^额度路由试算：(.*)$/, 'Quota Route Preview: $1'],
  [/^推荐主用账号：(.*)$/, 'Recommended Account: $1'],
  [/^暂无可用账号$/, 'No available account'],
  [/^生成\s+(.+)\s+上报脚本$/, 'Push Script ($1)'],
  [/^共\s*(\d+)\s*台服务器$/, '$1 servers'],
  [/^已导入\s*(\d+)\s*台服务器配置$/, 'Imported $1 server configs'],
  [/^已导入\s*(\d+)\s*台服务器$/, 'Imported $1 servers'],
  [/^需\s*(\d+)\s*卡$/, '$1 GPU(s)'],
  [/^5h 已用\s*([\d.]+)%\s*·\s*7d 已用\s*([\d.]+)%\s*·\s*Token\s*([^\s（]+)（缓存\s*([^）]+)）·\s*估算\s*\$([\d.]+)\s*·\s*来源：(.+)$/, '5h used $1% · 7d used $2% · Tokens $3 (cached $4) · Est. $$5 · Source: $6'],
  [/^账号启用$/, 'active'],
  [/^最高剩余$/, 'Max left'],
  [/^多账号额度池（$/, 'Multi-Account Quota Pool ('],
  [/^5h 已用$/, '5h used'],
  [/^%\s*·\s*7d 已用$/, '% · 7d used'],
  [/^（缓存$/, ' (cached'],
  [/^）· 估算 \$$/, ') · Est. $'],
  [/^·\s*来源：$/, '· Source:'],
]

export function translateZhToEn(input: string): string {
  if (!input) return input
  const trimmed = input.trim()
  if (!trimmed) return input
  // Preserve leading/trailing whitespace if present.
  const lead = input.match(/^\s*/)?.[0] ?? ''
  const trail = input.match(/\s*$/)?.[0] ?? ''

  const exact = EXACT_ZH_TO_EN[trimmed]
  if (exact !== undefined) return `${lead}${exact}${trail}`

  for (const [pattern, replacement] of PATTERN_ZH_TO_EN) {
    if (pattern.test(trimmed)) {
      const replaced = typeof replacement === 'function'
        ? trimmed.replace(pattern, replacement)
        : trimmed.replace(pattern, replacement)
      return `${lead}${replaced}${trail}`
    }
  }

  // Fallback inline phrase replacement for composite Chinese status sentences.
  if (/[\u4e00-\u9fff]/.test(trimmed)) {
    let out = trimmed
    const inlinePairs: Array<[string, string]> = [
      ['显存', 'VRAM'],
      ['利用率', 'Util'],
      ['温度', 'Temp'],
      ['功耗', 'Power'],
      ['空闲', 'Idle'],
      ['繁忙', 'Busy'],
      ['离线', 'Offline'],
      ['在线', 'Online'],
      ['服务器', 'Server'],
      ['项目', 'Project'],
      ['数据集', 'Dataset'],
      ['模型', 'Model'],
      ['实验', 'Experiment'],
      ['任务', 'Job'],
      ['进程', 'Process'],
      ['分配', 'Allocation'],
      ['显卡', 'GPU'],
      ['刷新', 'Refresh'],
      ['同步', 'Sync'],
      ['启动', 'Launch'],
      ['停止', 'Stop'],
      ['删除', 'Delete'],
      ['编辑', 'Edit'],
      ['保存', 'Save'],
      ['取消', 'Cancel'],
      ['关闭', 'Close'],
      ['设置', 'Settings'],
      ['日志', 'Log'],
      ['终端', 'Terminal'],
      ['重试', 'Retry'],
      ['错误', 'Error'],
      ['剩余', 'Remaining'],
      ['账号', 'Account'],
      ['额度', 'Quota'],
      ['映射', 'Mapped'],
      ['台服务器', ' servers'],
      ['上次同步：', 'Last sync: '],
      ['上次扫描：', 'Last scan: '],
      ['规则：', 'Pattern: '],
      ['密钥：', 'Key: '],
      ['已保存', 'Saved'],
      ['未配置', 'Not configured'],
      ['尚未记录', 'Never'],
    ]
    for (const [zh, en] of inlinePairs) {
      if (out.includes(zh)) out = out.split(zh).join(en)
    }
    if (out !== trimmed) return `${lead}${out}${trail}`
  }

  return input
}

export interface I18nContextValue {
  locale: AppLocale
  setLocale: (next: AppLocale) => void
  toggleLocale: () => void
  t: (zhText: string, enOverride?: string) => string
}

const I18nContext = createContext<I18nContextValue>({
  locale: 'zh-CN',
  setLocale: () => {},
  toggleLocale: () => {},
  t: (zhText) => zhText,
})

const originalTextNodes = new WeakMap<Text, string>()
const originalAttrMap = new WeakMap<Element, Record<string, string>>()
const TRANSLATED_ATTRS = ['placeholder', 'title', 'aria-label'] as const

function applyLocaleToSubtree(root: ParentNode, locale: AppLocale) {
  if (typeof document === 'undefined' || typeof NodeFilter === 'undefined') return
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT)
  let current = walker.nextNode()
  while (current) {
    const textNode = current as Text
    const parentTag = textNode.parentElement?.tagName
    if (parentTag !== 'CODE' && parentTag !== 'PRE' && parentTag !== 'SCRIPT' && parentTag !== 'STYLE') {
      const value = textNode.nodeValue ?? ''
      if (locale === 'en') {
        if (/[\u4e00-\u9fff]/.test(value)) {
          if (!originalTextNodes.has(textNode) || originalTextNodes.get(textNode) !== value) {
            originalTextNodes.set(textNode, value)
          }
          const translated = translateZhToEn(value)
          if (translated !== value) textNode.nodeValue = translated
        }
      } else {
        const original = originalTextNodes.get(textNode)
        if (original !== undefined && value !== original) {
          textNode.nodeValue = original
        }
      }
    }
    current = walker.nextNode()
  }

  const elements = root.querySelectorAll('*')
  elements.forEach((el) => {
    if (el.tagName === 'CODE' || el.tagName === 'PRE') return
    for (const attr of TRANSLATED_ATTRS) {
      const val = el.getAttribute(attr)
      if (!val) continue
      if (locale === 'en') {
        if (/[\u4e00-\u9fff]/.test(val)) {
          const map = originalAttrMap.get(el) ?? {}
          map[attr] = val
          originalAttrMap.set(el, map)
          const translated = translateZhToEn(val)
          if (translated !== val) el.setAttribute(attr, translated)
        }
      } else {
        const map = originalAttrMap.get(el)
        if (map && map[attr] !== undefined && val !== map[attr]) {
          el.setAttribute(attr, map[attr])
        }
      }
    }
  })
}

export function LanguageProvider({
  initialLocale,
  children,
}: {
  initialLocale?: AppLocale
  children: ReactNode
}) {
  const [locale, setLocaleState] = useState<AppLocale>(() => initialLocale ?? loadInitialLocale())

  useEffect(() => {
    if (initialLocale && initialLocale !== locale) {
      setLocaleState(initialLocale)
    }
  }, [initialLocale])

  const setLocale = useCallback((next: AppLocale) => {
    setLocaleState(next)
    if (typeof window !== 'undefined') {
      try {
        window.localStorage.setItem(LOCALE_STORAGE_KEY, next)
      } catch {
        // Ignore storage failures.
      }
    }
    if (typeof document !== 'undefined') {
      document.documentElement.lang = next
      document.documentElement.dataset.locale = next
    }
  }, [])

  const toggleLocale = useCallback(() => {
    setLocale(locale === 'zh-CN' ? 'en' : 'zh-CN')
  }, [locale, setLocale])

  const t = useCallback((zhText: string, enOverride?: string) => {
    if (locale === 'zh-CN') return zhText
    return enOverride ?? translateZhToEn(zhText)
  }, [locale])

  useEffect(() => {
    if (typeof document === 'undefined') return
    document.documentElement.lang = locale
    document.documentElement.dataset.locale = locale
    const target = document.body
    if (!target) return

    applyLocaleToSubtree(target, locale)

    if (locale !== 'en' || typeof MutationObserver === 'undefined') return
    let scheduled = false
    const observer = new MutationObserver(() => {
      if (scheduled) return
      scheduled = true
      Promise.resolve().then(() => {
        scheduled = false
        applyLocaleToSubtree(target, 'en')
      })
    })
    observer.observe(target, { childList: true, subtree: true, characterData: true })
    return () => observer.disconnect()
  }, [locale])

  const value = useMemo(() => ({ locale, setLocale, toggleLocale, t }), [locale, setLocale, toggleLocale, t])

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>
}

export function useI18n() {
  return useContext(I18nContext)
}
