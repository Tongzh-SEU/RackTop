// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { LanguageProvider, LOCALE_STORAGE_KEY, translateZhToEn, useI18n } from './index'
import { OrchestrationView } from '../components/OrchestrationView'
import { SettingsSheet } from '../App'
import type { AppSettings, Project, ProjectGpuAllocation, Server, Snapshot } from '../types/models'

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true

class ResizeObserverStub implements ResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
}
globalThis.ResizeObserver = ResizeObserverStub

const server: Server = {
  id: 'srv-i18n',
  name: 'gpu-node-01',
  host: '10.0.0.10',
  port: 22,
  username: 'alice',
  tags: ['4090'],
  samplingIntervalSeconds: 2,
  historyRetentionDays: 90,
  remoteHistoryEnabled: false,
  authMethod: 'sshAgent',
  status: 'online',
}

const snapshot: Snapshot = {
  serverId: 'srv-i18n',
  hostname: 'gpu-node-01',
  username: 'alice',
  osId: 'ubuntu',
  osName: 'Ubuntu 22.04',
  timestamp: Math.floor(Date.now() / 1000),
  status: 'online',
  system: {
    cpuModel: 'Xeon',
    cpuUtilization: 10,
    currentUserCpuUtilization: 2,
    load1: 0.4,
    load5: 0.3,
    load15: 0.2,
    memoryUsedBytes: 8 * 1024 ** 3,
    memoryTotalBytes: 64 * 1024 ** 3,
    swapUsedBytes: 0,
    swapTotalBytes: 0,
  },
  gpus: [
    { index: 0, uuid: 'GPU-0', name: 'RTX 4090', utilization: 25, memoryUtilization: 30, memoryUsedMb: 8192, memoryTotalMb: 24564, temperatureCelsius: 55, powerWatts: 180 },
  ],
  processes: [],
  cpuProcesses: [],
  processesSampled: true,
  nvidiaSmi: 'available',
}

const project: Project = {
  id: 'proj-i18n',
  name: 'Vision-Pretrain',
  kind: 'project',
  sourceServerId: 'srv-i18n',
  sourcePath: '~/vision',
  sourceExists: true,
  sourceIsDirectory: true,
  sourceSizeBytes: 2048,
  sourceFileCount: 8,
  datasetIds: [],
  modelIds: [],
  targets: [],
  createdAt: 1,
  updatedAt: 2,
  status: 'synced',
}

const allocation: ProjectGpuAllocation = {
  id: 'alloc-i18n',
  projectId: 'proj-i18n',
  serverId: 'srv-i18n',
  gpuIndex: 0,
  gpuUuid: 'GPU-0',
  gpuName: 'RTX 4090',
  mode: 'exclusive',
  status: 'active',
  priority: 100,
  assignedBy: 'agent:mcp',
  note: 'Primary training GPU',
  createdAt: 1,
  updatedAt: 2,
}

const baseSettings: AppSettings = {
  defaultSamplingIntervalSeconds: 2,
  backgroundSamplingIntervalSeconds: 15,
  processIntervalSeconds: 5,
  realtimeWindowMinutes: 30,
  historyEnabled: true,
  historyRetentionDays: 90,
  idleGpuThreshold: 10,
  idleMemoryThresholdMb: 40960,
  idleDurationMinutes: 10,
  temperatureThresholdCelsius: 85,
  currentUserAccent: '#0a84ff',
  theme: 'system',
  fontSize: 'standard',
  menuBarMode: 'compact',
  reduceMotion: false,
  showAddServerGuide: true,
}

describe('Bilingual Chinese/English (zh-CN / en) support', () => {
  let root: ReturnType<typeof createRoot> | null = null

  afterEach(() => {
    if (root) {
      act(() => root!.unmount())
      root = null
    }
    document.body.innerHTML = ''
    window.localStorage.removeItem(LOCALE_STORAGE_KEY)
  })

  it('translates static labels and dynamic interpolated strings accurately', () => {
    expect(translateZhToEn('算力总览')).toBe('Fleet Overview')
    expect(translateZhToEn('AI 与调度中心')).toBe('AI & Orchestration Hub')
    expect(translateZhToEn('3 / 4 台在线')).toBe('3 / 4 online')
    expect(translateZhToEn('最高剩余 88%')).toBe('Max 88% left')
    expect(translateZhToEn('剩余 92.0%')).toBe('92.0% left')
    expect(translateZhToEn('周期 60s')).toBe('Every 60s')
    expect(translateZhToEn('每行最多卡片数')).toBe('Max Cards Per Row')
  })

  it('switches OrchestrationView and SettingsSheet live between Chinese and English and restores losslessly', async () => {
    const container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)

    function Harness() {
      const { locale, toggleLocale } = useI18n()
      return (
        <div>
          <button type="button" data-testid="toggle-lang" onClick={toggleLocale}>
            {locale}
          </button>
          <OrchestrationView
            servers={[server]}
            snapshots={{ [server.id]: snapshot }}
            projects={[project]}
            allocations={[allocation]}
            initialTab="agents"
            onAllocationsChange={vi.fn()}
            onRefreshServers={vi.fn().mockResolvedValue(undefined)}
            onNotice={vi.fn()}
          />
          <SettingsSheet
            settings={baseSettings}
            onboardingVisible
            onClose={vi.fn()}
            onSave={vi.fn().mockResolvedValue(undefined)}
          />
        </div>
      )
    }

    await act(async () => {
      root!.render(
        <LanguageProvider initialLocale="zh-CN">
          <Harness />
        </LanguageProvider>,
      )
      await new Promise((r) => setTimeout(r, 25))
    })

    // Default Chinese
    expect(container.textContent).toContain('AI Agent 管理：Codex & Antigravity 多账号额度汇总与互相对话')
    expect(container.textContent).toContain('保存设置')

    // Switch to English
    const toggleBtn = container.querySelector('[data-testid="toggle-lang"]') as HTMLButtonElement
    await act(async () => {
      toggleBtn.click()
      await new Promise((r) => setTimeout(r, 25))
    })

    expect(document.documentElement.lang).toBe('en')
    expect(container.textContent).toContain('AI Agent Hub: Multi-Account Codex & Antigravity Quota & Cross-Dialogue')
    expect(container.textContent).toContain('Save Settings')
    expect(container.textContent).toContain('Refresh All Quotas')

    // Switch back to Chinese -> original Chinese restored losslessly
    await act(async () => {
      toggleBtn.click()
      await new Promise((r) => setTimeout(r, 25))
    })

    expect(document.documentElement.lang).toBe('zh-CN')
    expect(container.textContent).toContain('保存设置')
    expect(container.textContent).toContain('刷新全部额度')
  })
})
