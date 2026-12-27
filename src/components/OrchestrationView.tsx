import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  AlertCircle,
  Bot,
  Check,
  CheckCircle2,
  Copy,
  Cpu,
  FolderSearch,
  KeyRound,
  LoaderCircle,
  Pause,
  Pencil,
  Play,
  Plug,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ScrollText,
  Send,
  Shield,
  Sparkles,
  Square,
  Trash2,
  Wrench,
  X,
} from 'lucide-react'
import { api } from '../services/api'
import type {
  AgentApiConfig,
  AgentApiStatus,
  AgentToolDefinition,
  AiProviderConfig,
  AiProviderDraft,
  AiProviderProtocol,
  AiProviderTestResult,
  AiTaskRecord,
  ExperimentJob,
  ExperimentJobDraft,
  ExperimentRunnerConfig,
  ExperimentScanSource,
  ExperimentScanSourceDraft,
  GpuAllocationMode,
  Project,
  ProjectGpuAllocation,
  ProjectGpuAllocationDraft,
  Server,
  Snapshot,
} from '../types/models'

export type OrchestrationTab = 'allocations' | 'experiments' | 'ai' | 'mcp'

interface OrchestrationViewProps {
  servers: Server[]
  snapshots: Record<string, Snapshot>
  projects: Project[]
  allocations: ProjectGpuAllocation[]
  initialTab?: OrchestrationTab
  focusProjectId?: string | null
  onAllocationsChange: (allocations: ProjectGpuAllocation[]) => void
  onNotice: (message: string) => void
}

const AI_PRESETS: Array<{ label: string; protocol: AiProviderProtocol; baseUrl: string; model: string; envVar: string }> = [
  { label: 'DeepSeek', protocol: 'openai_compatible', baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-chat', envVar: 'DEEPSEEK_API_KEY' },
  { label: 'OpenAI', protocol: 'openai_compatible', baseUrl: 'https://api.openai.com/v1', model: 'gpt-4o-mini', envVar: 'OPENAI_API_KEY' },
  { label: 'Anthropic Claude', protocol: 'anthropic', baseUrl: 'https://api.anthropic.com/v1', model: 'claude-sonnet-4-20250514', envVar: 'ANTHROPIC_API_KEY' },
  { label: 'Google Gemini', protocol: 'gemini', baseUrl: 'https://generativelanguage.googleapis.com/v1beta', model: 'gemini-2.5-flash', envVar: 'GEMINI_API_KEY' },
  { label: '本地 Ollama / vLLM', protocol: 'openai_compatible', baseUrl: 'http://127.0.0.1:11434/v1', model: 'qwen2.5:14b', envVar: '' },
]


function formatTime(timestamp?: number | null) {
  if (!timestamp) return '尚未记录'
  return new Date(timestamp * 1_000).toLocaleString('zh-CN', {
    month: 'numeric',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  })
}

function experimentStatusLabel(status: ExperimentJob['status']) {
  const map: Record<ExperimentJob['status'], string> = {
    queued: '排队中',
    running: '运行中',
    completed: '已完成',
    failed: '失败',
    paused: '已暂停',
    cancelled: '已取消',
    needs_ai: '待 AI 处理',
  }
  return map[status] ?? status
}

export function OrchestrationView({
  servers,
  snapshots,
  projects,
  allocations,
  initialTab = 'allocations',
  focusProjectId = null,
  onAllocationsChange,
  onNotice,
}: OrchestrationViewProps) {
  const [tab, setTab] = useState<OrchestrationTab>(initialTab)
  const [loading, setLoading] = useState(true)

  // Feature 2: Project GPU Allocation state
  const [allocFilterProject, setAllocFilterProject] = useState<string>(focusProjectId ?? 'all')
  const [allocFilterServer, setAllocFilterServer] = useState<string>('all')
  const [allocFormOpen, setAllocFormOpen] = useState(false)
  const [allocDraft, setAllocDraft] = useState<ProjectGpuAllocationDraft>({
    projectId: '',
    serverId: '',
    gpuIndex: 0,
    mode: 'exclusive',
    status: 'active',
    priority: 100,
    note: '',
    forceReassign: false,
  })
  const [allocError, setAllocError] = useState<string | null>(null)
  const [savingAlloc, setSavingAlloc] = useState(false)

  // Feature 3: Experiments state
  const [runnerConfig, setRunnerConfig] = useState<ExperimentRunnerConfig>({
    enabled: false,
    pollIntervalSeconds: 8,
    scanIntervalSeconds: 15,
    maxConcurrentRuns: 2,
    autoEscalateToAi: true,
    defaultAiProviderId: null,
  })
  const [scanSources, setScanSources] = useState<ExperimentScanSource[]>([])
  const [experimentJobs, setExperimentJobs] = useState<ExperimentJob[]>([])
  const [expStatusFilter, setExpStatusFilter] = useState<string>('all')
  const [sourceFormOpen, setSourceFormOpen] = useState(false)
  const [sourceDraft, setSourceDraft] = useState<ExperimentScanSourceDraft>({
    name: '',
    projectId: null,
    sourceType: 'remote_ssh',
    serverId: null,
    path: '',
    pattern: 'racktop-experiments.json,exp_*.sh,run_*.sh,experiment_*.sh',
    executionTarget: 'ssh',
    defaultGpuCount: 1,
    useProjectAllocations: true,
    aiOnFailure: true,
    enabled: true,
  })
  const [jobFormOpen, setJobFormOpen] = useState(false)
  const [jobDraft, setJobDraft] = useState<ExperimentJobDraft>({
    name: '',
    projectId: null,
    workingDirectory: '~/projects',
    command: 'sh exp_01.sh',
    executionTarget: 'ssh',
    serverId: null,
    gpuIndices: [],
    gpuCount: 1,
    useProjectAllocations: true,
    priority: 100,
    dependsOn: [],
    maxRetries: 1,
    aiOnFailure: true,
  })
  const [tickBusy, setTickBusy] = useState(false)
  const [scanningSourceId, setScanningSourceId] = useState<string | null>(null)
  const [logDialogJob, setLogDialogJob] = useState<ExperimentJob | null>(null)
  const [logDialogContent, setLogDialogContent] = useState<string>('')

  // Feature 4: AI Provider & Task Dispatch state
  const [aiProviders, setAiProviders] = useState<AiProviderConfig[]>([])
  const [aiTasks, setAiTasks] = useState<AiTaskRecord[]>([])
  const [providerFormOpen, setProviderFormOpen] = useState(false)
  const [providerDraft, setProviderDraft] = useState<AiProviderDraft>({
    name: '',
    protocol: 'openai_compatible',
    baseUrl: 'https://api.deepseek.com/v1',
    model: 'deepseek-chat',
    apiKey: '',
    apiKeyEnvVar: 'DEEPSEEK_API_KEY',
    temperature: 0.2,
    maxTokens: 2048,
    timeoutSeconds: 60,
    isDefault: true,
    enabled: true,
    allowToolExecution: true,
  })
  const [testingProviderId, setTestingProviderId] = useState<string | null>(null)
  const [providerTestResults, setProviderTestResults] = useState<Record<string, AiProviderTestResult>>({})
  const [dispatchPrompt, setDispatchPrompt] = useState('')
  const [dispatchProviderId, setDispatchProviderId] = useState<string>('')
  const [dispatchMode, setDispatchMode] = useState<'execute' | 'plan_only'>('execute')
  const [dispatching, setDispatching] = useState(false)

  // Feature 1: Agent API & MCP state
  const [apiStatus, setApiStatus] = useState<AgentApiStatus | null>(null)
  const [apiConfig, setApiConfig] = useState<AgentApiConfig>({
    enabled: true,
    bindHost: '127.0.0.1',
    port: 17820,
    requireAuth: true,
    allowWriteTools: true,
    authToken: '',
  })
  const [showApiToken, setShowApiToken] = useState(false)
  const [tools, setTools] = useState<AgentToolDefinition[]>([])
  const [selectedToolName, setSelectedToolName] = useState<string>('racktop_get_cluster_overview')
  const [toolArgsText, setToolArgsText] = useState<string>('{}')
  const [toolCallOutput, setToolCallOutput] = useState<string>('')
  const [runningTool, setRunningTool] = useState(false)
  const [copiedKey, setCopiedKey] = useState<string | null>(null)


  const projectItems = useMemo(() => projects.filter((item) => item.kind === 'project'), [projects])

  useEffect(() => {
    setTab(initialTab)
  }, [initialTab])

  useEffect(() => {
    if (focusProjectId) {
      setAllocFilterProject(focusProjectId)
      setTab('allocations')
    }
  }, [focusProjectId])

  const loadAll = useCallback(async () => {
    setLoading(true)
    try {
      const [allocs, runner, sources, jobs, providers, tasks, status, cfg, toolList] = await Promise.all([
        api.listProjectGpuAllocations(),
        api.getExperimentRunnerConfig(),
        api.listExperimentScanSources(),
        api.listExperimentJobs(),
        api.listAiProviders(),
        api.listAiTasks(30),
        api.getAgentApiStatus(),
        api.getAgentApiConfig(),
        api.listAgentTools(),
      ])
      onAllocationsChange(allocs)
      setRunnerConfig(runner)
      setScanSources(sources)
      setExperimentJobs(jobs)
      setAiProviders(providers)
      setAiTasks(tasks)
      setApiStatus(status)
      setApiConfig(cfg)
      setTools(toolList)
      if (!dispatchProviderId && providers.length > 0) {
        setDispatchProviderId(providers.find((p) => p.isDefault)?.id ?? providers[0].id)
      }
    } catch (reason) {
      onNotice(`加载调度数据失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setLoading(false)
    }
  }, [dispatchProviderId, onAllocationsChange, onNotice])

  useEffect(() => {
    void loadAll()
  }, [loadAll])

  function copyText(key: string, value: string) {
    if (typeof navigator !== 'undefined' && navigator.clipboard) {
      void navigator.clipboard.writeText(value)
    }
    setCopiedKey(key)
    onNotice('已复制到剪贴板')
    window.setTimeout(() => setCopiedKey((current) => (current === key ? null : current)), 1800)
  }

  // --- Feature 2 handlers ---
  const filteredAllocations = useMemo(() => allocations.filter((item) =>
    (allocFilterProject === 'all' || item.projectId === allocFilterProject)
    && (allocFilterServer === 'all' || item.serverId === allocFilterServer)
  ), [allocations, allocFilterProject, allocFilterServer])

  function openNewAllocation(presetProjectId?: string) {
    const projectId = presetProjectId ?? (allocFilterProject !== 'all' ? allocFilterProject : projectItems[0]?.id ?? '')
    const serverId = allocFilterServer !== 'all' ? allocFilterServer : servers[0]?.id ?? ''
    setAllocDraft({
      projectId,
      serverId,
      gpuIndex: 0,
      mode: 'exclusive',
      status: 'active',
      priority: 100,
      assignedBy: 'user',
      note: '',
      forceReassign: false,
    })
    setAllocError(null)
    setAllocFormOpen(true)
  }

  function openEditAllocation(item: ProjectGpuAllocation) {
    setAllocDraft({
      id: item.id,
      projectId: item.projectId,
      serverId: item.serverId,
      gpuIndex: item.gpuIndex,
      gpuUuid: item.gpuUuid ?? null,
      gpuName: item.gpuName ?? null,
      mode: item.mode,
      status: item.status,
      priority: item.priority,
      assignedBy: item.assignedBy,
      note: item.note ?? '',
      forceReassign: false,
    })
    setAllocError(null)
    setAllocFormOpen(true)
  }

  async function saveAllocation() {
    if (!allocDraft.projectId || !allocDraft.serverId) {
      setAllocError('请选择目标项目和服务器。')
      return
    }
    setSavingAlloc(true)
    setAllocError(null)
    try {
      await api.saveProjectGpuAllocation(allocDraft)
      onAllocationsChange(await api.listProjectGpuAllocations())
      setAllocFormOpen(false)
      onNotice(allocDraft.id ? '已更新项目显卡分配' : '已添加项目显卡分配')
    } catch (reason) {
      setAllocError(String(reason).replace(/^Error:\s*/, ''))
    } finally {
      setSavingAlloc(false)
    }
  }

  async function toggleAllocationStatus(item: ProjectGpuAllocation) {
    try {
      await api.saveProjectGpuAllocation({
        id: item.id,
        projectId: item.projectId,
        serverId: item.serverId,
        gpuIndex: item.gpuIndex,
        mode: item.mode,
        status: item.status === 'active' ? 'paused' : 'active',
        priority: item.priority,
        assignedBy: item.assignedBy,
        note: item.note ?? null,
      })
      onAllocationsChange(await api.listProjectGpuAllocations())
      onNotice(item.status === 'active' ? '已暂停显卡分配' : '已恢复显卡分配')
    } catch (reason) {
      onNotice(`更新分配状态失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function removeAllocation(id: string) {
    try {
      await api.deleteProjectGpuAllocation(id)
      onAllocationsChange(await api.listProjectGpuAllocations())
      onNotice('已释放显卡分配')
    } catch (reason) {
      onNotice(`释放失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  // --- Feature 3 handlers ---
  const visibleJobs = useMemo(() => experimentJobs.filter((job) =>
    expStatusFilter === 'all' || job.status === expStatusFilter
  ), [experimentJobs, expStatusFilter])

  async function updateRunner(patch: Partial<ExperimentRunnerConfig>) {
    const next = { ...runnerConfig, ...patch }
    try {
      const saved = await api.saveExperimentRunnerConfig(next)
      setRunnerConfig(saved)
      onNotice(saved.enabled ? '自动实验调度器已启用' : '自动实验调度器已暂停')
    } catch (reason) {
      onNotice(`保存调度器设置失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function triggerTick() {
    setTickBusy(true)
    try {
      const report = await api.tickExperimentRunner(true)
      setExperimentJobs(await api.listExperimentJobs())
      setScanSources(await api.listExperimentScanSources())
      setAiTasks(await api.listAiTasks(30))
      onNotice(`调度完成：扫描 ${report.scannedSources} 个源，新发现 ${report.newlyDiscovered}，启动 ${report.startedJobs.length}，完成 ${report.completedJobs.length}，唤起 AI ${report.aiEscalatedJobs.length}`)
    } catch (reason) {
      onNotice(`执行调度失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setTickBusy(false)
    }
  }

  async function saveScanSource() {
    try {
      await api.saveExperimentScanSource(sourceDraft)
      setScanSources(await api.listExperimentScanSources())
      setSourceFormOpen(false)
      onNotice('已保存实验脚本扫描源')
    } catch (reason) {
      onNotice(`保存扫描源失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function scanOneSource(sourceId: string) {
    setScanningSourceId(sourceId)
    try {
      const result = await api.scanExperimentSource(sourceId)
      setExperimentJobs(await api.listExperimentJobs())
      setScanSources(await api.listExperimentScanSources())
      onNotice(`扫描完成：发现 ${result.discoveredCount} 个实验，新入队 ${result.createdCount} 个`)
    } catch (reason) {
      onNotice(`扫描失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setScanningSourceId(null)
    }
  }

  async function saveExperimentJob() {
    try {
      await api.saveExperimentJob(jobDraft)
      setExperimentJobs(await api.listExperimentJobs())
      setJobFormOpen(false)
      onNotice('已加入实验队列')
    } catch (reason) {
      onNotice(`保存实验失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function controlJob(job: ExperimentJob, action: 'start_now' | 'pause' | 'resume' | 'retry' | 'cancel') {
    try {
      await api.controlExperimentJob(job.id, action)
      setExperimentJobs(await api.listExperimentJobs())
      onNotice(`已对“${job.name}”执行操作：${action}`)
    } catch (reason) {
      onNotice(`操作失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function inspectJobLog(job: ExperimentJob) {
    setLogDialogJob(job)
    setLogDialogContent('正在读取实验日志…')
    try {
      setLogDialogContent(await api.readExperimentLog(job.id, 300))
    } catch (reason) {
      setLogDialogContent(`读取日志失败：${String(reason)}`)
    }
  }

  async function escalateJobToAi(job: ExperimentJob) {
    setTab('ai')
    setDispatchPrompt(`请诊断实验“${job.name}”（ID: ${job.id}，状态: ${job.status}，退出码: ${job.exitCode ?? '未知'}）的问题，查看日志与项目显卡分配并给出修复与重跑方案。`)
  }

  // --- Feature 4 handlers ---
  async function saveProvider() {
    try {
      await api.saveAiProvider(providerDraft)
      const list = await api.listAiProviders()
      setAiProviders(list)
      if (!dispatchProviderId && list.length > 0) setDispatchProviderId(list[0].id)
      setProviderFormOpen(false)
      onNotice('已保存 AI 接入配置')
    } catch (reason) {
      onNotice(`保存 AI 配置失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function testProvider(providerId: string) {
    setTestingProviderId(providerId)
    try {
      const result = await api.testAiProvider(providerId)
      setProviderTestResults((current) => ({ ...current, [providerId]: result }))
      onNotice(result.ok ? `连接成功（${result.latencyMs}ms）` : `连接失败：${result.error}`)
    } catch (reason) {
      onNotice(`连接测试失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setTestingProviderId(null)
    }
  }

  async function runAiDispatch() {
    if (!dispatchPrompt.trim()) return
    setDispatching(true)
    try {
      const task = await api.dispatchAiTask({
        providerId: dispatchProviderId || null,
        prompt: dispatchPrompt.trim(),
        trigger: 'user',
        executionMode: dispatchMode,
      })
      setAiTasks(await api.listAiTasks(30))
      onAllocationsChange(await api.listProjectGpuAllocations())
      setExperimentJobs(await api.listExperimentJobs())
      setDispatchPrompt('')
      onNotice(task.status === 'completed' ? `AI 任务已完成（执行 ${task.toolCalls.length} 次工具调用）` : `AI 任务失败：${task.error}`)
    } catch (reason) {
      onNotice(`调度 AI 失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setDispatching(false)
    }
  }

  // --- Feature 1 handlers ---
  async function saveAgentApi() {
    try {
      const status = await api.saveAgentApiConfig(apiConfig)
      setApiStatus(status)
      setApiConfig(await api.getAgentApiConfig())
      onNotice(status.running ? `Agent API 已运行在 ${status.url}` : 'Agent API 已停止')
    } catch (reason) {
      onNotice(`保存 Agent API 配置失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function rotateToken() {
    try {
      const status = await api.rotateAgentApiToken()
      setApiStatus(status)
      setApiConfig(await api.getAgentApiConfig())
      onNotice('已重置 Agent API Bearer Token')
    } catch (reason) {
      onNotice(`重置 Token 失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function runToolTest() {
    setRunningTool(true)
    try {
      const parsed = toolArgsText.trim() ? JSON.parse(toolArgsText) as Record<string, unknown> : {}
      const output = await api.invokeAgentTool(selectedToolName, parsed, apiConfig.allowWriteTools)
      setToolCallOutput(JSON.stringify(output, null, 2))
      onAllocationsChange(await api.listProjectGpuAllocations())
      setExperimentJobs(await api.listExperimentJobs())
    } catch (reason) {
      setToolCallOutput(`错误：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setRunningTool(false)
    }
  }


  const selectedServerGpus = useMemo(() => {
    const snap = allocDraft.serverId ? snapshots[allocDraft.serverId] : undefined
    return snap?.gpus ?? []
  }, [allocDraft.serverId, snapshots])

  const mcpClientConfigJson = useMemo(() => JSON.stringify({
    mcpServers: {
      racktop: {
        command: apiStatus?.mcpStdioCommand.split(' ')[0] ?? 'racktop-mcp',
        args: ['--data-dir', apiStatus?.dataDir ?? '~/.local/share/com.racktop.desktop'],
      },
      'racktop-http': {
        url: apiStatus?.mcpHttpUrl ?? `http://${apiConfig.bindHost}:${apiConfig.port}/mcp`,
        headers: {
          Authorization: `Bearer ${apiStatus?.authToken || apiConfig.authToken || '<TOKEN>'}`,
        },
      },
    },
  }, null, 2), [apiConfig.authToken, apiConfig.bindHost, apiConfig.port, apiStatus])

  return (
    <div className="detail-page orchestration-page">
      <div className="orchestration-toolbar">
        <div className="orchestration-tabs" role="tablist" aria-label="AI 与调度工作区">
          <button className={tab === 'allocations' ? 'is-active' : ''} role="tab" aria-selected={tab === 'allocations'} onClick={() => setTab('allocations')}>
            <Cpu size={14} />显卡分配 <span>{allocations.filter((a) => a.status === 'active').length}</span>
          </button>
          <button className={tab === 'experiments' ? 'is-active' : ''} role="tab" aria-selected={tab === 'experiments'} onClick={() => setTab('experiments')}>
            <FolderSearch size={14} />实验自动化 <span>{experimentJobs.filter((j) => j.status === 'running' || j.status === 'queued' || j.status === 'needs_ai').length}</span>
          </button>
          <button className={tab === 'ai' ? 'is-active' : ''} role="tab" aria-selected={tab === 'ai'} onClick={() => setTab('ai')}>
            <Sparkles size={14} />AI 接入管理 <span>{aiProviders.filter((p) => p.enabled).length}</span>
          </button>
          <button className={tab === 'mcp' ? 'is-active' : ''} role="tab" aria-selected={tab === 'mcp'} onClick={() => setTab('mcp')}>
            <Plug size={14} />Agent / MCP <span>{tools.length}</span>
          </button>
        </div>
        <button className="button button--secondary button--small" onClick={() => void loadAll()} disabled={loading}>
          <RefreshCw size={13} className={loading ? 'spin' : ''} />刷新
        </button>
      </div>

      {/* =====================================================================
          TAB 1: PROJECT GPU ALLOCATIONS (Feature 2)
          ===================================================================== */}
      {tab === 'allocations' && (
        <section className="orch-section" aria-label="项目级显卡分配">
          <header className="orch-section__header">
            <div>
              <h2>项目级显卡分配（精确到服务器与显卡号）</h2>
              <p>动态增删改查每个项目在具体服务器上的具体 GPU 编号，自动冲突校验，支持 MCP Agent 与 AI 自动调度。</p>
            </div>
            <div className="orch-section__actions">
              <select aria-label="按项目筛选" value={allocFilterProject} onChange={(e) => setAllocFilterProject(e.target.value)}>
                <option value="all">全部项目</option>
                {projectItems.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
              </select>
              <select aria-label="按服务器筛选" value={allocFilterServer} onChange={(e) => setAllocFilterServer(e.target.value)}>
                <option value="all">全部服务器</option>
                {servers.map((server) => <option key={server.id} value={server.id}>{server.name}</option>)}
              </select>
              <button className="button button--primary button--small" onClick={() => openNewAllocation()} disabled={projectItems.length === 0 || servers.length === 0}>
                <Plus size={14} />新增分配
              </button>
            </div>
          </header>

          {allocFormOpen && (
            <div className="panel orch-form-card">
              <header>
                <strong>{allocDraft.id ? '编辑显卡分配' : '新增项目显卡分配'}</strong>
                <button className="icon-button" aria-label="关闭表单" onClick={() => setAllocFormOpen(false)}><X size={15} /></button>
              </header>
              <div className="orch-form-grid">
                <label>目标项目
                  <select value={allocDraft.projectId} onChange={(e) => setAllocDraft((cur) => ({ ...cur, projectId: e.target.value }))}>
                    <option value="">请选择项目</option>
                    {projectItems.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
                  </select>
                </label>
                <label>目标服务器
                  <select value={allocDraft.serverId} onChange={(e) => setAllocDraft((cur) => ({ ...cur, serverId: e.target.value, gpuIndex: 0 }))}>
                    <option value="">请选择服务器</option>
                    {servers.map((server) => <option key={server.id} value={server.id}>{server.name} ({server.host})</option>)}
                  </select>
                </label>
                <label>显卡编号（GPU Index）
                  {selectedServerGpus.length > 0 ? (
                    <select value={allocDraft.gpuIndex} onChange={(e) => setAllocDraft((cur) => ({ ...cur, gpuIndex: Number(e.target.value) }))}>
                      {selectedServerGpus.map((gpu) => (
                        <option key={gpu.uuid} value={gpu.index}>
                          GPU {gpu.index} · {gpu.name.replace('NVIDIA ', '')}（可用 {((gpu.memoryTotalMb - gpu.memoryUsedMb) / 1024).toFixed(1)} GB）
                        </option>
                      ))}
                    </select>
                  ) : (
                    <input type="number" min={0} max={15} value={allocDraft.gpuIndex} onChange={(e) => setAllocDraft((cur) => ({ ...cur, gpuIndex: Math.max(0, Number(e.target.value) || 0) }))} />
                  )}
                </label>
                <label>分配模式
                  <select value={allocDraft.mode} onChange={(e) => setAllocDraft((cur) => ({ ...cur, mode: e.target.value as GpuAllocationMode }))}>
                    <option value="exclusive">独占（Exclusive）</option>
                    <option value="shared">共享（Shared）</option>
                  </select>
                </label>
                <label>优先级
                  <input type="number" value={allocDraft.priority ?? 100} onChange={(e) => setAllocDraft((cur) => ({ ...cur, priority: Number(e.target.value) || 100 }))} />
                </label>
                <label>备注
                  <input placeholder="例如：主训练卡 / 消融评估专用" value={allocDraft.note ?? ''} onChange={(e) => setAllocDraft((cur) => ({ ...cur, note: e.target.value }))} />
                </label>
              </div>
              <label className="orch-checkbox">
                <input type="checkbox" checked={Boolean(allocDraft.forceReassign)} onChange={(e) => setAllocDraft((cur) => ({ ...cur, forceReassign: e.target.checked }))} />
                若该显卡已被其他项目独占，强行重新分配给当前项目
              </label>
              {allocError && <p className="form-error" role="alert">{allocError}</p>}
              <div className="orch-form-footer">
                <button className="button button--secondary button--small" onClick={() => setAllocFormOpen(false)}>取消</button>
                <button className="button button--primary button--small" onClick={() => void saveAllocation()} disabled={savingAlloc}>
                  <Save size={13} />{savingAlloc ? '保存中…' : '保存分配'}
                </button>
              </div>
            </div>
          )}

          <div className="orch-card-list">
            {filteredAllocations.map((alloc) => {
              const project = projects.find((item) => item.id === alloc.projectId)
              const server = servers.find((item) => item.id === alloc.serverId)
              const liveGpu = snapshots[alloc.serverId]?.gpus.find((gpu) => gpu.index === alloc.gpuIndex)
              return (
                <article className={`panel orch-row-card is-${alloc.status}`} key={alloc.id}>
                  <div className="orch-row-card__main">
                    <div className="orch-badges">
                      <strong>{project?.name ?? alloc.projectId}</strong>
                      <span className="orch-pill orch-pill--blue">{server?.name ?? alloc.serverId} · GPU {alloc.gpuIndex}</span>
                      <span className={`orch-pill ${alloc.mode === 'exclusive' ? 'orch-pill--purple' : 'orch-pill--neutral'}`}>
                        {alloc.mode === 'exclusive' ? '独占' : '共享'}
                      </span>
                      <span className={`orch-pill ${alloc.status === 'active' ? 'orch-pill--green' : 'orch-pill--orange'}`}>
                        {alloc.status === 'active' ? '生效中' : alloc.status === 'paused' ? '已暂停' : '已释放'}
                      </span>
                      <span className="orch-pill orch-pill--neutral">来源：{alloc.assignedBy}</span>
                    </div>
                    <p className="orch-meta">
                      {liveGpu
                        ? `${liveGpu.name} · UTL ${liveGpu.utilization.toFixed(0)}% · 显存 ${(liveGpu.memoryUsedMb / 1024).toFixed(1)} / ${(liveGpu.memoryTotalMb / 1024).toFixed(1)} GB · ${liveGpu.temperatureCelsius.toFixed(0)}°C`
                        : alloc.gpuName || '等待服务器实时快照'}
                      {alloc.note ? ` · ${alloc.note}` : ''}
                    </p>
                  </div>
                  <div className="orch-row-card__actions">
                    <button className="icon-button" title={alloc.status === 'active' ? '暂停分配' : '恢复分配'} onClick={() => void toggleAllocationStatus(alloc)}>
                      {alloc.status === 'active' ? <Pause size={14} /> : <Play size={14} />}
                    </button>
                    <button className="icon-button" title="编辑分配" onClick={() => openEditAllocation(alloc)}><Pencil size={14} /></button>
                    <button className="icon-button is-danger" title="释放分配" onClick={() => void removeAllocation(alloc.id)}><Trash2 size={14} /></button>
                  </div>
                </article>
              )
            })}
            {filteredAllocations.length === 0 && (
              <div className="inline-empty">
                <Cpu size={24} />
                <strong>暂无项目显卡分配</strong>
                <p>点击“新增分配”或让 AI Agent 通过 MCP 工具 <code>racktop_create_gpu_allocation</code> 为项目指定具体服务器的显卡号。</p>
              </div>
            )}
          </div>
        </section>
      )}

      {/* =====================================================================
          TAB 2: AUTOMATED EXPERIMENT LOADER & RUNNER (Feature 3)
          ===================================================================== */}
      {tab === 'experiments' && (
        <section className="orch-section" aria-label="自动实验脚本扫描与无缝运行">
          <header className="orch-section__header">
            <div>
              <h2>自动实验加载与脚本调度引擎</h2>
              <p>持续扫描目录与实验清单，按依赖、优先级与项目显卡分配无缝接力运行；异常失败时自动重试或唤起 AI 诊断。</p>
            </div>
            <div className="orch-section__actions">
              <button
                className={`button button--small ${runnerConfig.enabled ? 'button--primary' : 'button--secondary'}`}
                onClick={() => void updateRunner({ enabled: !runnerConfig.enabled })}
              >
                {runnerConfig.enabled ? <><Pause size={13} />自动调度运行中</> : <><Play size={13} />开启自动调度</>}
              </button>
              <button className="button button--secondary button--small" onClick={() => void triggerTick()} disabled={tickBusy}>
                {tickBusy ? <LoaderCircle size={13} className="spin" /> : <RefreshCw size={13} />}立即扫描并调度
              </button>
              <button className="button button--secondary button--small" onClick={() => setSourceFormOpen(true)}><FolderSearch size={13} />添加扫描源</button>
              <button className="button button--primary button--small" onClick={() => setJobFormOpen(true)}><Plus size={13} />新增实验</button>
            </div>
          </header>

          <div className="panel orch-runner-bar">
            <label>最大并发实验
              <input
                type="number"
                min={1}
                max={32}
                value={runnerConfig.maxConcurrentRuns}
                onChange={(e) => setRunnerConfig((c) => ({ ...c, maxConcurrentRuns: Math.max(1, Number(e.target.value) || 1) }))}
                onBlur={() => void updateRunner({ maxConcurrentRuns: runnerConfig.maxConcurrentRuns })}
              />
            </label>
            <label>扫描周期（秒）
              <input
                type="number"
                min={5}
                max={300}
                value={runnerConfig.scanIntervalSeconds}
                onChange={(e) => setRunnerConfig((c) => ({ ...c, scanIntervalSeconds: Math.max(5, Number(e.target.value) || 15) }))}
                onBlur={() => void updateRunner({ scanIntervalSeconds: runnerConfig.scanIntervalSeconds })}
              />
            </label>
            <label className="orch-checkbox">
              <input
                type="checkbox"
                checked={runnerConfig.autoEscalateToAi}
                onChange={(e) => void updateRunner({ autoEscalateToAi: e.target.checked })}
              />
              失败达到重试上限时自动唤起 AI 诊断
            </label>
          </div>

          {sourceFormOpen && (
            <div className="panel orch-form-card">
              <header>
                <strong>添加实验脚本扫描源</strong>
                <button className="icon-button" onClick={() => setSourceFormOpen(false)}><X size={15} /></button>
              </header>
              <div className="orch-form-grid">
                <label>名称<input placeholder="例如：实验脚本目录" value={sourceDraft.name} onChange={(e) => setSourceDraft((c) => ({ ...c, name: e.target.value }))} /></label>
                <label>关联项目
                  <select value={sourceDraft.projectId ?? ''} onChange={(e) => setSourceDraft((c) => ({ ...c, projectId: e.target.value || null }))}>
                    <option value="">不限定项目</option>
                    {projectItems.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
                  </select>
                </label>
                <label>扫描位置类型
                  <select value={sourceDraft.sourceType} onChange={(e) => setSourceDraft((c) => ({ ...c, sourceType: e.target.value as 'local_dir' | 'remote_ssh', executionTarget: e.target.value === 'local_dir' ? 'local_sandbox' : 'ssh' }))}>
                    <option value="remote_ssh">远端 SSH 服务器目录</option>
                    <option value="local_dir">本机目录 / 沙箱目录</option>
                  </select>
                </label>
                {sourceDraft.sourceType === 'remote_ssh' && (
                  <label>所在服务器
                    <select value={sourceDraft.serverId ?? ''} onChange={(e) => setSourceDraft((c) => ({ ...c, serverId: e.target.value || null }))}>
                      <option value="">请选择服务器</option>
                      {servers.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
                    </select>
                  </label>
                )}
                <label>目录或清单路径<input placeholder="~/projects/demo/experiments" value={sourceDraft.path} onChange={(e) => setSourceDraft((c) => ({ ...c, path: e.target.value }))} /></label>
                <label>匹配规则<input value={sourceDraft.pattern} onChange={(e) => setSourceDraft((c) => ({ ...c, pattern: e.target.value }))} /></label>
              </div>
              <div className="orch-form-footer">
                <button className="button button--secondary button--small" onClick={() => setSourceFormOpen(false)}>取消</button>
                <button className="button button--primary button--small" onClick={() => void saveScanSource()}><Save size={13} />保存扫描源</button>
              </div>
            </div>
          )}

          {jobFormOpen && (
            <div className="panel orch-form-card">
              <header>
                <strong>手动添加实验任务</strong>
                <button className="icon-button" onClick={() => setJobFormOpen(false)}><X size={15} /></button>
              </header>
              <div className="orch-form-grid">
                <label>实验名称<input placeholder="例如：Ablation LR=1e-4" value={jobDraft.name} onChange={(e) => setJobDraft((c) => ({ ...c, name: e.target.value }))} /></label>
                <label>关联项目
                  <select value={jobDraft.projectId ?? ''} onChange={(e) => setJobDraft((c) => ({ ...c, projectId: e.target.value || null }))}>
                    <option value="">未关联</option>
                    {projectItems.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
                  </select>
                </label>
                <label>执行环境
                  <select value={jobDraft.executionTarget} onChange={(e) => setJobDraft((c) => ({ ...c, executionTarget: e.target.value as 'ssh' | 'local_sandbox' }))}>
                    <option value="ssh">远端 SSH 服务器</option>
                    <option value="local_sandbox">本地隔离沙箱</option>
                  </select>
                </label>
                <label>需要 GPU 数<input type="number" min={0} max={8} value={jobDraft.gpuCount} onChange={(e) => setJobDraft((c) => ({ ...c, gpuCount: Math.max(0, Number(e.target.value) || 0) }))} /></label>
                <label>工作目录<input value={jobDraft.workingDirectory} onChange={(e) => setJobDraft((c) => ({ ...c, workingDirectory: e.target.value }))} /></label>
                <label>执行命令<input value={jobDraft.command} onChange={(e) => setJobDraft((c) => ({ ...c, command: e.target.value }))} /></label>
              </div>
              <div className="orch-form-footer">
                <button className="button button--secondary button--small" onClick={() => setJobFormOpen(false)}>取消</button>
                <button className="button button--primary button--small" onClick={() => void saveExperimentJob()}><Plus size={13} />加入队列</button>
              </div>
            </div>
          )}

          <div className="orch-subblock">
            <h3>脚本扫描源（{scanSources.length}）</h3>
            <div className="orch-card-list">
              {scanSources.map((source) => (
                <article className="panel orch-row-card" key={source.id}>
                  <div className="orch-row-card__main">
                    <div className="orch-badges">
                      <strong>{source.name}</strong>
                      <span className="orch-pill orch-pill--neutral">{source.sourceType === 'local_dir' ? '本地目录' : '远端 SSH'}</span>
                      <span className="orch-pill orch-pill--blue">{source.path}</span>
                    </div>
                    <p className="orch-meta">规则：{source.pattern} · 上次扫描：{formatTime(source.lastScannedAt)}{source.lastError ? ` · 错误：${source.lastError}` : ''}</p>
                  </div>
                  <div className="orch-row-card__actions">
                    <button className="button button--secondary button--small" onClick={() => void scanOneSource(source.id)} disabled={scanningSourceId === source.id}>
                      {scanningSourceId === source.id ? <LoaderCircle size={12} className="spin" /> : <FolderSearch size={12} />}扫描
                    </button>
                    <button className="icon-button is-danger" title="删除扫描源" onClick={async () => { await api.deleteExperimentScanSource(source.id); setScanSources(await api.listExperimentScanSources()) }}>
                      <Trash2 size={14} />
                    </button>
                  </div>
                </article>
              ))}
            </div>
          </div>

          <div className="orch-subblock">
            <div className="orch-subblock__head">
              <h3>实验队列与运行记录（{visibleJobs.length}）</h3>
              <select aria-label="按实验状态筛选" value={expStatusFilter} onChange={(e) => setExpStatusFilter(e.target.value)}>
                <option value="all">全部状态</option>
                <option value="running">运行中</option>
                <option value="queued">排队中</option>
                <option value="needs_ai">待 AI 处理</option>
                <option value="completed">已完成</option>
                <option value="failed">失败</option>
                <option value="paused">已暂停</option>
              </select>
            </div>
            <div className="orch-card-list">
              {visibleJobs.map((job) => {
                const server = servers.find((s) => s.id === job.serverId)
                return (
                  <article className={`panel orch-row-card is-${job.status}`} key={job.id}>
                    <div className="orch-row-card__main">
                      <div className="orch-badges">
                        <strong>{job.name}</strong>
                        <span className={`orch-pill ${job.status === 'completed' ? 'orch-pill--green' : job.status === 'running' ? 'orch-pill--blue' : job.status === 'needs_ai' || job.status === 'failed' ? 'orch-pill--red' : 'orch-pill--neutral'}`}>
                          {experimentStatusLabel(job.status)}
                        </span>
                        <span className="orch-pill orch-pill--neutral">
                          {server?.name ?? (job.executionTarget === 'local_sandbox' ? '本地沙箱' : '待分配')}
                          {job.gpuIndices.length > 0 ? ` · GPU ${job.gpuIndices.join(', ')}` : ` · 需 ${job.gpuCount} 卡`}
                        </span>
                        {job.dependsOn.length > 0 && <span className="orch-pill orch-pill--orange">依赖：{job.dependsOn.join(', ')}</span>}
                      </div>
                      <p className="orch-meta"><code>{job.command}</code> · 重试 {job.retryCount}/{job.maxRetries}</p>
                      {job.aiDiagnosis && (
                        <div className="orch-ai-note">
                          <Sparkles size={13} />
                          <span><strong>AI 诊断：</strong>{job.aiDiagnosis}</span>
                        </div>
                      )}
                    </div>
                    <div className="orch-row-card__actions">
                      {(job.status === 'queued' || job.status === 'paused') && (
                        <button className="icon-button" title="立即启动" onClick={() => void controlJob(job, 'start_now')}><Play size={14} /></button>
                      )}
                      {job.status === 'queued' && (
                        <button className="icon-button" title="暂停" onClick={() => void controlJob(job, 'pause')}><Pause size={14} /></button>
                      )}
                      {(job.status === 'failed' || job.status === 'needs_ai' || job.status === 'cancelled' || job.status === 'paused') && (
                        <button className="icon-button" title="重新排队" onClick={() => void controlJob(job, 'retry')}><RotateCcw size={14} /></button>
                      )}
                      {job.status === 'running' && (
                        <button className="icon-button is-danger" title="停止实验" onClick={() => void controlJob(job, 'cancel')}><Square size={12} /></button>
                      )}
                      <button className="icon-button" title="查看日志" onClick={() => void inspectJobLog(job)}><ScrollText size={14} /></button>
                      <button className="icon-button" title="唤起 AI 诊断" onClick={() => void escalateJobToAi(job)}><Sparkles size={14} /></button>
                      <button className="icon-button is-danger" title="删除实验" onClick={async () => { await api.deleteExperimentJob(job.id); setExperimentJobs(await api.listExperimentJobs()) }}><Trash2 size={14} /></button>
                    </div>
                  </article>
                )
              })}
            </div>
          </div>
        </section>
      )}

      {/* =====================================================================
          TAB 3: AI PROVIDER ACCESS & TASK DISPATCH (Feature 4)
          ===================================================================== */}
      {tab === 'ai' && (
        <section className="orch-section" aria-label="AI 接入管理与任务理解调度">
          <header className="orch-section__header">
            <div>
              <h2>AI 接入管理与自然语言任务调度</h2>
              <p>接入 OpenAI 兼容 / DeepSeek / Anthropic / Gemini / 本地模型 API，直接用自然语言调度集群、分配显卡或诊断实验。</p>
            </div>
            <div className="orch-section__actions">
              <button className="button button--primary button--small" onClick={() => setProviderFormOpen(true)}>
                <Plus size={14} />添加 AI 提供方
              </button>
            </div>
          </header>

          {providerFormOpen && (
            <div className="panel orch-form-card">
              <header>
                <strong>配置 AI API 接入</strong>
                <button className="icon-button" onClick={() => setProviderFormOpen(false)}><X size={15} /></button>
              </header>
              <div className="orch-preset-row">
                {AI_PRESETS.map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    className="button button--secondary button--small"
                    onClick={() => setProviderDraft((c) => ({ ...c, name: preset.label, protocol: preset.protocol, baseUrl: preset.baseUrl, model: preset.model, apiKeyEnvVar: preset.envVar }))}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
              <div className="orch-form-grid">
                <label>名称<input value={providerDraft.name} placeholder="例如：DeepSeek 主调度" onChange={(e) => setProviderDraft((c) => ({ ...c, name: e.target.value }))} /></label>
                <label>协议类型
                  <select value={providerDraft.protocol} onChange={(e) => setProviderDraft((c) => ({ ...c, protocol: e.target.value as AiProviderProtocol }))}>
                    <option value="openai_compatible">OpenAI 兼容（DeepSeek / Qwen / vLLM / Ollama）</option>
                    <option value="anthropic">Anthropic Claude</option>
                    <option value="gemini">Google Gemini</option>
                  </select>
                </label>
                <label>API Base URL<input value={providerDraft.baseUrl} onChange={(e) => setProviderDraft((c) => ({ ...c, baseUrl: e.target.value }))} /></label>
                <label>模型名称<input value={providerDraft.model} onChange={(e) => setProviderDraft((c) => ({ ...c, model: e.target.value }))} /></label>
                <label>API Key（安全存储，不回显）<input type="password" value={providerDraft.apiKey ?? ''} placeholder="sk-..." onChange={(e) => setProviderDraft((c) => ({ ...c, apiKey: e.target.value }))} /></label>
                <label>或读取环境变量名<input value={providerDraft.apiKeyEnvVar ?? ''} placeholder="DEEPSEEK_API_KEY" onChange={(e) => setProviderDraft((c) => ({ ...c, apiKeyEnvVar: e.target.value }))} /></label>
              </div>
              <div className="orch-checkbox-row">
                <label className="orch-checkbox"><input type="checkbox" checked={providerDraft.isDefault ?? false} onChange={(e) => setProviderDraft((c) => ({ ...c, isDefault: e.target.checked }))} />设为默认 AI</label>
                <label className="orch-checkbox"><input type="checkbox" checked={providerDraft.allowToolExecution ?? true} onChange={(e) => setProviderDraft((c) => ({ ...c, allowToolExecution: e.target.checked }))} />允许 AI 直接调用 RackTop 写工具</label>
              </div>
              <div className="orch-form-footer">
                <button className="button button--secondary button--small" onClick={() => setProviderFormOpen(false)}>取消</button>
                <button className="button button--primary button--small" onClick={() => void saveProvider()}><Save size={13} />保存接入</button>
              </div>
            </div>
          )}

          <div className="orch-card-list">
            {aiProviders.map((provider) => {
              const test = providerTestResults[provider.id]
              return (
                <article className="panel orch-row-card" key={provider.id}>
                  <div className="orch-row-card__main">
                    <div className="orch-badges">
                      <Bot size={15} />
                      <strong>{provider.name}</strong>
                      {provider.isDefault && <span className="orch-pill orch-pill--blue">默认</span>}
                      <span className="orch-pill orch-pill--neutral">{provider.protocol}</span>
                      <span className="orch-pill orch-pill--purple">{provider.model}</span>
                      <span className={`orch-pill ${provider.allowToolExecution ? 'orch-pill--green' : 'orch-pill--orange'}`}>
                        {provider.allowToolExecution ? '可自动执行工具' : '仅规划建议'}
                      </span>
                    </div>
                    <p className="orch-meta">
                      {provider.baseUrl} · 密钥：{provider.hasApiKey ? provider.apiKeyPreview ?? '已保存' : provider.apiKeyEnvVar ? `ENV:${provider.apiKeyEnvVar}` : '未配置'}
                      {test && (test.ok ? ` · 连接正常 (${test.latencyMs}ms)` : ` · 测试失败：${test.error}`)}
                    </p>
                  </div>
                  <div className="orch-row-card__actions">
                    <button className="button button--secondary button--small" onClick={() => void testProvider(provider.id)} disabled={testingProviderId === provider.id}>
                      {testingProviderId === provider.id ? <LoaderCircle size={12} className="spin" /> : <CheckCircle2 size={12} />}测试连接
                    </button>
                    <button className="icon-button is-danger" title="删除提供方" onClick={async () => { await api.deleteAiProvider(provider.id); setAiProviders(await api.listAiProviders()) }}>
                      <Trash2 size={14} />
                    </button>
                  </div>
                </article>
              )
            })}
          </div>

          <div className="panel orch-dispatch-box">
            <header>
              <strong>AI 集群管理调度台</strong>
              <div className="orch-dispatch-controls">
                <select aria-label="选择 AI 提供方" value={dispatchProviderId} onChange={(e) => setDispatchProviderId(e.target.value)}>
                  {aiProviders.map((p) => <option key={p.id} value={p.id}>{p.name} ({p.model})</option>)}
                </select>
                <select aria-label="执行权限模式" value={dispatchMode} onChange={(e) => setDispatchMode(e.target.value as 'execute' | 'plan_only')}>
                  <option value="execute">自动执行（可调用工具）</option>
                  <option value="plan_only">仅分析规划（只读）</option>
                </select>
              </div>
            </header>
            <div className="orch-preset-row">
              {[
                '统计当前空闲显卡，并将最优空闲卡分配给需要算力的项目',
                '扫描所有实验脚本源并按依赖顺序安排运行',
                '检查失败或待 AI 处理的实验日志并给出修复方案',
              ].map((hint) => (
                <button key={hint} type="button" className="button button--quiet button--small" onClick={() => setDispatchPrompt(hint)}>{hint}</button>
              ))}
            </div>
            <div className="orch-dispatch-input">
              <textarea rows={3} placeholder="输入管理任务，例如：把 gpu-server-233 的 GPU 1 分配给 Llama 微调项目，然后启动排队中的实验…" value={dispatchPrompt} onChange={(e) => setDispatchPrompt(e.target.value)} />
              <button className="button button--primary" onClick={() => void runAiDispatch()} disabled={dispatching || !dispatchPrompt.trim()}>
                {dispatching ? <LoaderCircle size={14} className="spin" /> : <Send size={14} />}发送调度
              </button>
            </div>
          </div>

          <div className="orch-subblock">
            <h3>AI 调度历史与工具调用审计（{aiTasks.length}）</h3>
            <div className="orch-card-list">
              {aiTasks.map((task) => (
                <article className="panel orch-task-card" key={task.id}>
                  <header>
                    <div className="orch-badges">
                      <strong>{task.providerName}</strong>
                      <span className={`orch-pill ${task.status === 'completed' ? 'orch-pill--green' : task.status === 'failed' ? 'orch-pill--red' : 'orch-pill--blue'}`}>{task.status}</span>
                      <span className="orch-pill orch-pill--neutral">触发：{task.trigger}</span>
                      <span className="orch-pill orch-pill--neutral">工具调用：{task.toolCalls.length}</span>
                    </div>
                    <small>{formatTime(task.createdAt)}</small>
                  </header>
                  <p className="orch-task-prompt">{task.prompt}</p>
                  {task.responseText && <p className="orch-task-reply">{task.responseText}</p>}
                  {task.error && <p className="form-error">{task.error}</p>}
                  {task.toolCalls.length > 0 && (
                    <div className="orch-tool-trace">
                      {task.toolCalls.map((call) => (
                        <span key={call.id} className={`orch-pill ${call.ok ? 'orch-pill--green' : 'orch-pill--red'}`}>
                          <Wrench size={11} />{call.toolName} ({call.durationMs}ms){!call.executed ? ' [仅规划]' : ''}
                        </span>
                      ))}
                    </div>
                  )}
                </article>
              ))}
            </div>
          </div>
        </section>
      )}

      {/* =====================================================================
          TAB 4: EXTERNAL AGENT / MCP INTERFACE (Feature 1)
          ===================================================================== */}
      {tab === 'mcp' && (
        <section className="orch-section" aria-label="外部 AI Agent 与 MCP 工具接口">
          <header className="orch-section__header">
            <div>
              <h2>AI Agent 与 MCP 标准工具接口</h2>
              <p>提供本地认证 HTTP/MCP 服务（<code>/mcp</code> + <code>/api/v1/*</code>）与独立 stdio MCP 二进制（<code>racktop-mcp</code>），让 Claude、Codex、Cursor 等 Agent 直接管理 RackTop。</p>
            </div>
            <div className="orch-section__actions">
              <span className={`orch-pill ${apiStatus?.running ? 'orch-pill--green' : 'orch-pill--orange'}`}>
                {apiStatus?.running ? `运行中 · ${apiStatus.url}` : '未运行'}
              </span>
            </div>
          </header>

          <div className="panel orch-form-card">
            <div className="orch-form-grid">
              <label>监听地址（仅限本机）<input value={apiConfig.bindHost} onChange={(e) => setApiConfig((c) => ({ ...c, bindHost: e.target.value }))} /></label>
              <label>端口<input type="number" min={1024} max={65535} value={apiConfig.port} onChange={(e) => setApiConfig((c) => ({ ...c, port: Number(e.target.value) || 17820 }))} /></label>
              <label>Bearer Auth Token
                <div className="orch-inline-field">
                  <input type={showApiToken ? 'text' : 'password'} readOnly value={apiStatus?.authToken || apiConfig.authToken} />
                  <button type="button" className="icon-button" onClick={() => setShowApiToken((v) => !v)} title="显示/隐藏 Token"><KeyRound size={14} /></button>
                  <button type="button" className="icon-button" onClick={() => copyText('token', apiStatus?.authToken || apiConfig.authToken)} title="复制 Token">
                    {copiedKey === 'token' ? <Check size={14} /> : <Copy size={14} />}
                  </button>
                </div>
              </label>
            </div>
            <div className="orch-checkbox-row">
              <label className="orch-checkbox"><input type="checkbox" checked={apiConfig.enabled} onChange={(e) => setApiConfig((c) => ({ ...c, enabled: e.target.checked }))} />启动时自动开启本地 Agent API / HTTP MCP</label>
              <label className="orch-checkbox"><input type="checkbox" checked={apiConfig.requireAuth} onChange={(e) => setApiConfig((c) => ({ ...c, requireAuth: e.target.checked }))} />强制 Bearer Token 鉴权</label>
              <label className="orch-checkbox"><input type="checkbox" checked={apiConfig.allowWriteTools} onChange={(e) => setApiConfig((c) => ({ ...c, allowWriteTools: e.target.checked }))} />允许写工具（显卡分配 / 实验启停 / AI 调度）</label>
            </div>
            <div className="orch-form-footer">
              <button className="button button--secondary button--small" onClick={() => void rotateToken()}><Shield size={13} />重置 Token</button>
              <button className="button button--primary button--small" onClick={() => void saveAgentApi()}><Save size={13} />保存并应用</button>
            </div>
          </div>

          <div className="panel orch-code-card">
            <header>
              <strong>MCP 客户端快速接入配置（Claude / Cursor / Codex）</strong>
              <button className="button button--secondary button--small" onClick={() => copyText('mcp-json', mcpClientConfigJson)}>
                {copiedKey === 'mcp-json' ? <Check size={13} /> : <Copy size={13} />}复制 JSON
              </button>
            </header>
            <pre><code>{mcpClientConfigJson}</code></pre>
          </div>

          <div className="panel orch-tool-playground">
            <header>
              <strong>内置 MCP 工具浏览器与在线试运行（共 {tools.length} 个工具）</strong>
            </header>
            <div className="orch-playground-grid">
              <div className="orch-tool-list">
                {tools.map((tool) => (
                  <button
                    key={tool.name}
                    className={`orch-tool-item ${selectedToolName === tool.name ? 'is-selected' : ''}`}
                    onClick={() => { setSelectedToolName(tool.name); setToolArgsText('{}'); setToolCallOutput('') }}
                  >
                    <div>
                      <code>{tool.name}</code>
                      <span className={`orch-pill ${tool.mutating ? 'orch-pill--orange' : 'orch-pill--green'}`}>{tool.mutating ? '写' : '读'}</span>
                    </div>
                    <small>{tool.description}</small>
                  </button>
                ))}
              </div>
              <div className="orch-tool-runner">
                <label>工具参数（JSON）
                  <textarea rows={5} value={toolArgsText} onChange={(e) => setToolArgsText(e.target.value)} />
                </label>
                <button className="button button--primary button--small" onClick={() => void runToolTest()} disabled={runningTool}>
                  {runningTool ? <LoaderCircle size={13} className="spin" /> : <Play size={13} />}试运行 {selectedToolName}
                </button>
                {toolCallOutput && <pre className="orch-tool-output"><code>{toolCallOutput}</code></pre>}
              </div>
            </div>
          </div>
        </section>
      )}

      {/* Experiment Log Drawer */}
      {logDialogJob && (
        <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && setLogDialogJob(null)}>
          <section className="sheet orch-log-sheet" role="dialog" aria-modal="true">
            <header className="sheet__header">
              <div><p className="eyebrow">实验日志</p><h2>{logDialogJob.name}</h2></div>
              <button className="icon-button" onClick={() => setLogDialogJob(null)} aria-label="关闭"><X size={18} /></button>
            </header>
            <pre className="orch-log-body"><code>{logDialogContent}</code></pre>
            <footer className="sheet__footer">
              <button className="button button--secondary" onClick={() => void inspectJobLog(logDialogJob)}><RefreshCw size={13} />刷新</button>
              <button className="button button--primary" onClick={() => setLogDialogJob(null)}>关闭</button>
            </footer>
          </section>
        </div>
      )}

    </div>
  )
}
