// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { CpuOverviewCard } from '../App'
import type { Snapshot } from '../types/models'
vi.mock('./SshTerminal', () => ({ SshTerminal: () => null }))
const snapshot = {
  system: { cpuModel: 'CPU', cpuUtilization: 20, currentUserCpuUtilization: 0,
    memoryUsedBytes: 32 * 1024 ** 3, memoryTotalBytes: 64 * 1024 ** 3,
    currentUserMemoryUsedBytes: 8 * 1024 ** 3, load1: 0 },
  processes: [], cpuProcesses: [],
} as unknown as Snapshot

describe('CPU overview memory usage', () => {
  it('labels process RSS separately from the system bar even without a visible process', () => {
    const html = renderToStaticMarkup(<CpuOverviewCard snapshot={snapshot} memoryPercent={50} onOpen={() => {}} />)
    expect(html).toContain('系统 MEM')
    expect(html).toContain('我的进程 RSS 合计（共享页可能重复） 8.0 GB')
    expect(html).not.toContain('metric-bar__own-marker')
  })
  it('shows RSS at the 2 GiB boundary', () => {
    const html = renderToStaticMarkup(<CpuOverviewCard snapshot={{ ...snapshot, system: { ...snapshot.system, currentUserMemoryUsedBytes: 2 * 1024 ** 3 } }} memoryPercent={50} onOpen={() => {}} />)
    expect(html).toContain('我的进程 RSS 合计（共享页可能重复） 2.0 GB')
  })
  it('preserves a larger RSS sum without putting it on the total usage scale', () => {
    const system = { ...snapshot.system, currentUserMemoryUsedBytes: 48 * 1024 ** 3 }
    const html = renderToStaticMarkup(<CpuOverviewCard snapshot={{ ...snapshot, system }} memoryPercent={50} onOpen={() => {}} />)
    expect(html).toContain('我的进程 RSS 合计（共享页可能重复） 48.0 GB')
    expect(html).toContain('width:50%')
    expect(html).not.toContain('--own-position')
  })
  it('does not invent usage for old snapshots or invalid total capacity', () => {
    for (const system of [
      { ...snapshot.system, currentUserMemoryUsedBytes: undefined },
      { ...snapshot.system, currentUserMemoryUsedBytes: 0 },
      { ...snapshot.system, currentUserMemoryUsedBytes: 20 * 1024 ** 2 },
      { ...snapshot.system, currentUserMemoryUsedBytes: 2 * 1024 ** 3 - 1 },
      { ...snapshot.system, memoryTotalBytes: 0 },
    ]) {
      const html = renderToStaticMarkup(<CpuOverviewCard snapshot={{ ...snapshot, system }} memoryPercent={0} onOpen={() => {}} />)
      expect(html).not.toContain('我的进程 RSS 合计')
    }
  })
})
