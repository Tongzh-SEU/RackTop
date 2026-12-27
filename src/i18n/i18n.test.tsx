// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { LanguageProvider, LOCALE_STORAGE_KEY, translateZhToEn, useI18n } from './index'
import { SettingsSheet } from '../App'
import type { AppSettings } from '../types/models'

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true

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
    expect(translateZhToEn('导入 / 导出配置')).toBe('Import / Export Config')
    expect(translateZhToEn('3 / 4 台在线')).toBe('3 / 4 online')
    expect(translateZhToEn('最高剩余 88%')).toBe('Max 88% left')
    expect(translateZhToEn('每行最多卡片数')).toBe('Max Cards Per Row')
  })

  it('switches SettingsSheet and primary navigation live between Chinese and English and restores losslessly', async () => {
    const container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)

    function Harness() {
      const { locale, toggleLocale } = useI18n()
      return (
        <div>
          <nav>
            <button type="button">总览</button>
            <button type="button">空闲算力</button>
            <button type="button">我的进程</button>
            <button type="button">我的项目</button>
          </nav>
          <button type="button" data-testid="toggle-lang" onClick={toggleLocale}>
            {locale}
          </button>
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

    expect(container.textContent).toContain('空闲算力')
    expect(container.textContent).toContain('保存设置')

    const toggleBtn = container.querySelector('[data-testid="toggle-lang"]') as HTMLButtonElement
    await act(async () => {
      toggleBtn.click()
      await new Promise((r) => setTimeout(r, 25))
    })

    expect(document.documentElement.lang).toBe('en')
    expect(container.textContent).toContain('Idle Compute')
    expect(container.textContent).toContain('Save Settings')
    expect(container.textContent).toContain('Interface Language')

    await act(async () => {
      toggleBtn.click()
      await new Promise((r) => setTimeout(r, 25))
    })

    expect(document.documentElement.lang).toBe('zh-CN')
    expect(container.textContent).toContain('空闲算力')
    expect(container.textContent).toContain('保存设置')
  })
})
