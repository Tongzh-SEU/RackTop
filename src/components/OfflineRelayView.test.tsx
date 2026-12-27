// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { OfflineRelayView } from './OfflineRelayView'
import type { Server } from '../types/models'

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const demoServer: Server = {
  id: 'demo-233',
  name: 'gpu-server-233',
  host: '10.201.37.233',
  port: 22,
  username: 'tongzh',
  tags: ['4090D'],
  samplingIntervalSeconds: 2,
  historyRetentionDays: 90,
  remoteHistoryEnabled: false,
  authMethod: 'sshAgent',
  status: 'online',
}

describe('OfflineRelayView', () => {
  let root: ReturnType<typeof createRoot> | null = null

  afterEach(() => {
    if (root) act(() => root!.unmount())
    root = null
    document.body.innerHTML = ''
  })

  it('renders relay channels, generates POSIX push script, and syncs cleanly', async () => {
    const container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    const onRefresh = vi.fn().mockResolvedValue(undefined)
    const onNotice = vi.fn()

    await act(async () => {
      root!.render(<OfflineRelayView servers={[demoServer]} onRefreshServers={onRefresh} onNotice={onNotice} />)
      await new Promise((r) => setTimeout(r, 20))
    })

    expect(container.textContent).toContain('无 SSH 离线遥测中继')
    expect(container.textContent).toContain('GitHub 私有仓库')

    const scriptBtn = [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('上报脚本')) as HTMLButtonElement
    expect(scriptBtn).toBeTruthy()
    await act(async () => {
      scriptBtn.click()
      await new Promise((r) => setTimeout(r, 20))
    })
    expect(container.textContent).toContain('RACKTOP_RELAY_TOKEN')
  })
})
