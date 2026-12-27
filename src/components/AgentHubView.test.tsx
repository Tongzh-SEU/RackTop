// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { AgentHubView } from './AgentHubView'

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true

describe('AgentHubView', () => {
  let root: ReturnType<typeof createRoot> | null = null

  afterEach(() => {
    if (root) act(() => root!.unmount())
    root = null
    document.body.innerHTML = ''
  })

  it('renders Codex & Antigravity multi-account quota summary and runs quota routing preview', async () => {
    const container = document.createElement('div')
    document.body.appendChild(container)
    root = createRoot(container)
    const onNotice = vi.fn()

    await act(async () => {
      root!.render(<AgentHubView onNotice={onNotice} />)
      await new Promise((r) => setTimeout(r, 20))
    })

    expect(container.textContent).toContain('OpenAI Codex')
    expect(container.textContent).toContain('Antigravity')
    expect(container.textContent).toContain('Codex 团队 API')

    const routeBtn = [...container.querySelectorAll('button')].find((b) => b.textContent?.includes('试算 Codex 路由')) as HTMLButtonElement
    await act(async () => {
      routeBtn.click()
      await new Promise((r) => setTimeout(r, 20))
    })
    expect(container.textContent).toContain('额度路由试算')
  })
})
