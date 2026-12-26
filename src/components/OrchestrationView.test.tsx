// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { Project, ProjectGpuAllocation, Server, Snapshot } from '../types/models'
import { OrchestrationView } from './OrchestrationView'
import { ProjectView } from './ProjectView'

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true

class ResizeObserverStub implements ResizeObserver {
  constructor(_callback: ResizeObserverCallback) {}
  observe(_target: Element, _options?: ResizeObserverOptions) {}
  unobserve(_target: Element) {}
  disconnect() {}
}

globalThis.ResizeObserver = ResizeObserverStub

const server: Server = {
  id: 'demo-233',
  name: 'gpu-server-233',
  host: '10.201.37.233',
  port: 22,
  username: 'tongzh',
  tags: ['lab'],
  samplingIntervalSeconds: 2,
  historyRetentionDays: 90,
  remoteHistoryEnabled: false,
  authMethod: 'sshAgent',
  status: 'online',
}

const snapshot: Snapshot = {
  serverId: 'demo-233',
  hostname: 'gpu-server-233',
  username: 'tongzh',
  osId: 'ubuntu',
  osName: 'Ubuntu 22.04',
  timestamp: Math.floor(Date.now() / 1000),
  status: 'online',
  system: {
    cpuModel: 'Xeon',
    cpuUtilization: 10,
    currentUserCpuUtilization: 2,
    load1: 0.3,
    load5: 0.2,
    load15: 0.1,
    memoryUsedBytes: 8 * 1024 ** 3,
    memoryTotalBytes: 64 * 1024 ** 3,
    swapUsedBytes: 0,
    swapTotalBytes: 0,
  },
  gpus: [
    { index: 0, uuid: 'GPU-0', name: 'NVIDIA GeForce RTX 4090 D', utilization: 65, memoryUtilization: 50, memoryUsedMb: 12288, memoryTotalMb: 24564, temperatureCelsius: 64, powerWatts: 280 },
    { index: 1, uuid: 'GPU-1', name: 'NVIDIA GeForce RTX 4090 D', utilization: 0, memoryUtilization: 0, memoryUsedMb: 16, memoryTotalMb: 24564, temperatureCelsius: 40, powerWatts: 20 },
  ],
  processes: [],
  cpuProcesses: [],
  processesSampled: true,
  nvidiaSmi: 'available',
}

const project: Project = {
  id: 'demo-project-training',
  name: 'Llama 微调',
  kind: 'project',
  sourceServerId: 'demo-233',
  sourcePath: '~/projects/llama-finetune',
  sourceExists: true,
  sourceIsDirectory: true,
  sourceSizeBytes: 1024,
  sourceFileCount: 10,
  datasetIds: [],
  modelIds: [],
  targets: [],
  createdAt: 1,
  updatedAt: 2,
  status: 'synced',
}

const initialAllocation: ProjectGpuAllocation = {
  id: 'alloc-1',
  projectId: 'demo-project-training',
  serverId: 'demo-233',
  gpuIndex: 0,
  gpuUuid: 'GPU-0',
  gpuName: 'NVIDIA GeForce RTX 4090 D',
  mode: 'exclusive',
  status: 'active',
  priority: 100,
  assignedBy: 'agent:mcp',
  note: '主训练卡',
  createdAt: 1,
  updatedAt: 2,
}

describe('OrchestrationView & Project GPU allocation integration', () => {
  let container: HTMLDivElement | null = null
  let root: ReturnType<typeof createRoot> | null = null

  afterEach(() => {
    if (root) {
      act(() => root!.unmount())
      root = null
    }
    container?.remove()
    container = null
  })

  it('switches across all 5 orchestration tabs and runs MCP tool playground', async () => {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    const onAllocationsChange = vi.fn()

    await act(async () => {
      root!.render(
        <OrchestrationView
          servers={[server]}
          snapshots={{ [server.id]: snapshot }}
          projects={[project]}
          allocations={[initialAllocation]}
          onAllocationsChange={onAllocationsChange}
          onRefreshServers={vi.fn().mockResolvedValue(undefined)}
          onNotice={vi.fn()}
        />,
      )
      await new Promise((resolve) => setTimeout(resolve, 20))
    })

    // Tab 1: GPU Allocations
    expect(container.textContent).toContain('项目级显卡分配')
    expect(container.textContent).toContain('gpu-server-233 · GPU 0')

    // Tab 2: Experiments
    const expTab = [...container.querySelectorAll('[role="tab"]')].find((el) => el.textContent?.includes('实验自动化')) as HTMLButtonElement
    await act(async () => { expTab.click() })
    expect(container.textContent).toContain('自动实验加载与脚本调度引擎')

    // Tab 3: AI Management
    const aiTab = [...container.querySelectorAll('[role="tab"]')].find((el) => el.textContent?.includes('AI 接入管理')) as HTMLButtonElement
    await act(async () => { aiTab.click() })
    expect(container.textContent).toContain('AI 集群管理调度台')

    // Tab 4: Multi-Account Codex & Antigravity Agent Hub (Feature 6)
    const agentsTab = [...container.querySelectorAll('[role="tab"]')].find((el) => el.textContent?.includes('Agent 协同')) as HTMLButtonElement
    await act(async () => { agentsTab.click() })
    expect(container.textContent).toContain('OpenAI Codex')
    expect(container.textContent).toContain('Antigravity')
    expect(container.textContent).toContain('总 Agent 调度与 Codex ⇄ Antigravity 互相对话台')

    // Tab 5: MCP / Agent Interface + Live Tool Playground
    const mcpTab = [...container.querySelectorAll('[role="tab"]')].find((el) => el.textContent?.includes('Agent / MCP')) as HTMLButtonElement
    await act(async () => { mcpTab.click() })
    expect(container.textContent).toContain('mcpServers')
    const runToolBtn = [...container.querySelectorAll('button')].find((el) => el.textContent?.includes('试运行')) as HTMLButtonElement
    await act(async () => {
      runToolBtn.click()
      await new Promise((resolve) => setTimeout(resolve, 20))
    })
    expect(container.textContent).toContain('previewMode')

    // Tab 5: Offline Telemetry Relay
    const relayTab = [...container.querySelectorAll('[role="tab"]')].find((el) => el.textContent?.includes('离线中继')) as HTMLButtonElement
    await act(async () => { relayTab.click() })
    expect(container.textContent).toContain('无 SSH 离线遥测中继')
    expect(container.textContent).toContain('GitHub 私有仓库')
  })

  it('displays project GPU allocation pills on ProjectView cards and triggers manage callback', async () => {
    container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    const onManageGpuAllocations = vi.fn()

    await act(async () => {
      root!.render(
        <ProjectView
          projects={[project]}
          servers={[server]}
          gpuAllocations={[initialAllocation]}
          onManageGpuAllocations={onManageGpuAllocations}
          busyTargets={new Set()}
          syncProgress={[]}
          preparingProjectIds={new Set()}
          onAdd={vi.fn()}
          onEdit={vi.fn()}
          onDelete={vi.fn()}
          onInspect={vi.fn()}
          onSync={vi.fn()}
          onCancel={vi.fn()}
          onSyncAll={vi.fn()}
        />,
      )
    })

    expect(container.textContent).toContain('gpu-server-233 · GPU 0')
    const manageBtn = container.querySelector('.project-alloc-manage') as HTMLButtonElement
    expect(manageBtn).toBeTruthy()
    await act(async () => { manageBtn.click() })
    expect(onManageGpuAllocations).toHaveBeenCalledWith(project)
  })
})
