import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), permission: vi.fn(), request: vi.fn(), send: vi.fn(), listen: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: mocks.listen }))
vi.mock('@tauri-apps/plugin-notification', () => ({ isPermissionGranted: mocks.permission, requestPermission: mocks.request, sendNotification: mocks.send }))

beforeEach(() => {
  vi.resetModules()
  vi.stubGlobal('window', { __TAURI_INTERNALS__: {} })
  mocks.invoke.mockReset().mockResolvedValue({ idleNotificationsEnabled: true })
  mocks.permission.mockReset().mockResolvedValue(true)
  mocks.request.mockReset().mockResolvedValue('granted')
  mocks.send.mockReset()
  mocks.listen.mockReset()
})
afterEach(() => vi.unstubAllGlobals())

it.each(['服务器已离线', '预约条件已满足', '显存占用预警', '远端数据需要手动清理'])('globally blocks %s without requesting permission', async (title) => {
  const { api } = await import('./api')
  mocks.invoke.mockResolvedValue({ idleNotificationsEnabled: false })
  await api.notify(title, 'test')
  expect(mocks.permission).not.toHaveBeenCalled()
  expect(mocks.request).not.toHaveBeenCalled()
  expect(mocks.send).not.toHaveBeenCalled()
})

it('uses a plain notification when there is no server target', async () => {
  const { api } = await import('./api')
  await api.notify('title', 'body')
  expect(mocks.send).toHaveBeenCalledWith({ title: 'title', body: 'body', extra: undefined, autoCancel: true })
})

it('sends alerts with a native server target', async () => {
  const { api } = await import('./api')
  await api.notify('显存占用预警', 'body', { serverId: 's1' })
  expect(mocks.invoke).toHaveBeenCalledWith('send_server_notification', {
    title: '显存占用预警', body: 'body', target: { serverId: 's1' },
  })
  expect(mocks.send).not.toHaveBeenCalled()
})

it('reads the pending activation at startup and when a native click arrives', async () => {
  const { api } = await import('./api')
  const onTarget = vi.fn()
  const unlisten = vi.fn()
  let nativeClick!: () => void
  mocks.listen.mockImplementation(async (_event, callback) => {
    nativeClick = callback
    return unlisten
  })
  mocks.invoke.mockResolvedValueOnce({ serverId: 'startup' }).mockResolvedValueOnce({ serverId: 'running' })
  const dispose = await api.onNotificationAction(onTarget)
  nativeClick()
  await vi.waitFor(() => expect(onTarget.mock.calls).toEqual([
    [{ serverId: 'startup' }],
    [{ serverId: 'running' }],
  ]))
  dispose()
  expect(unlisten).toHaveBeenCalledOnce()
})

it('rechecks the switch after awaiting permission', async () => {
  const { api } = await import('./api')
  mocks.permission.mockResolvedValue(false)
  mocks.request.mockImplementation(async () => {
    mocks.invoke.mockResolvedValue({ idleNotificationsEnabled: false })
    return 'granted'
  })
  await api.notify('title', 'body')
  expect(mocks.send).not.toHaveBeenCalled()
})

it('does not send when settings cannot be read', async () => {
  const { api } = await import('./api')
  mocks.invoke.mockRejectedValue(new Error('database unavailable'))
  await api.notify('title', 'body')
  expect(mocks.send).not.toHaveBeenCalled()
})

it('does not send when system permission is denied', async () => {
  const { api } = await import('./api')
  mocks.permission.mockResolvedValue(false)
  mocks.request.mockResolvedValue('denied')
  await api.notify('title', 'body')
  expect(mocks.send).not.toHaveBeenCalled()
})
