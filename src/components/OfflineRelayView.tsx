import { useCallback, useEffect, useState } from 'react'
import { Check, Copy, LoaderCircle, Plus, Radio, RefreshCw, Save, Server as ServerIcon, Trash2, X } from 'lucide-react'
import { api } from '../services/api'
import type { RelayAgentScriptBundle, RelayChannelConfig, RelayChannelDraft, RelayProviderKind, RelaySyncResult, Server } from '../types/models'

function formatTime(timestamp?: number | null) {
  if (!timestamp) return '尚未记录'
  return new Date(timestamp * 1_000).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false })
}

export function OfflineRelayView({
  servers,
  onRefreshServers,
  onNotice,
}: {
  servers: Server[]
  onRefreshServers: () => Promise<void>
  onNotice: (message: string) => void
}) {
  const [channels, setChannels] = useState<RelayChannelConfig[]>([])
  const [loading, setLoading] = useState(true)
  const [formOpen, setFormOpen] = useState(false)
  const [syncingId, setSyncingId] = useState<string | null>(null)
  const [syncResults, setSyncResults] = useState<Record<string, RelaySyncResult>>({})
  const [scriptBundle, setScriptBundle] = useState<RelayAgentScriptBundle | null>(null)
  const [copied, setCopied] = useState(false)
  const [draft, setDraft] = useState<RelayChannelDraft>({
    name: '',
    provider: 'github_repo',
    enabled: true,
    autoFallbackOnSshError: true,
    pollIntervalSeconds: 60,
    staleAfterSeconds: 240,
    repoOwner: '',
    repoName: '',
    branch: 'racktop-telemetry',
    pathPrefix: 'snapshots',
    gistId: '',
    endpointUrl: '',
    token: '',
    tokenEnvVar: 'RACKTOP_RELAY_TOKEN',
    serverMappings: [],
  })

  const reload = useCallback(async () => {
    setLoading(true)
    try {
      setChannels(await api.listRelayChannels())
    } catch (reason) {
      onNotice(`加载离线中继失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setLoading(false)
    }
  }, [onNotice])

  useEffect(() => { void reload() }, [reload])

  function openNew() {
    setDraft({
      name: '私有 GitHub 遥测中继',
      provider: 'github_repo',
      enabled: true,
      autoFallbackOnSshError: true,
      pollIntervalSeconds: 60,
      staleAfterSeconds: 240,
      repoOwner: '',
      repoName: 'racktop-telemetry-private',
      branch: 'racktop-telemetry',
      pathPrefix: 'snapshots',
      gistId: '',
      endpointUrl: '',
      token: '',
      tokenEnvVar: 'RACKTOP_RELAY_TOKEN',
      serverMappings: servers.slice(0, 4).map((s) => ({ serverId: s.id, serverKey: s.name.toLowerCase().replace(/[^a-z0-9._-]+/g, '-') })),
    })
    setFormOpen(true)
  }

  async function saveChannel() {
    try {
      await api.saveRelayChannel(draft)
      setChannels(await api.listRelayChannels())
      setFormOpen(false)
      onNotice('已保存离线遥测中继通道')
    } catch (reason) {
      onNotice(`保存中继通道失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function syncOne(channelId: string) {
    setSyncingId(channelId)
    try {
      const result = await api.syncRelayChannel(channelId)
      setSyncResults((cur) => ({ ...cur, [channelId]: result }))
      setChannels(await api.listRelayChannels())
      await onRefreshServers()
      onNotice(`中继拉取完成：成功 ${result.syncedCount} 台，过期 ${result.staleCount} 台，失败 ${result.failedCount} 台`)
    } catch (reason) {
      onNotice(`中继拉取失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setSyncingId(null)
    }
  }

  return (
    <div className="detail-page relay-page">
      <header className="relay-header">
        <div>
          <h2>无 SSH 离线遥测中继（为未来移动端同步奠基）</h2>
          <p>当 SSH 端口不可达或身处外网时，由 GPU 服务器定时将精简 ~1 KB JSON 状态推送至私有 GitHub 仓库（ETag 零配额轮询）、Secret Gist 或 HTTPS 端点，SSH 断连时自动回退。</p>
        </div>
        <div className="relay-header__actions">
          <button className="button button--secondary button--small" onClick={() => void reload()} disabled={loading}>
            <RefreshCw size={13} className={loading ? 'spin' : ''} />刷新
          </button>
          <button className="button button--primary button--small" onClick={openNew}>
            <Plus size={14} />新增中继通道
          </button>
        </div>
      </header>

      {formOpen && (
        <div className="panel relay-form-card">
          <header>
            <strong>配置离线遥测中继通道</strong>
            <button className="icon-button" onClick={() => setFormOpen(false)}><X size={15} /></button>
          </header>
          <div className="relay-form-grid">
            <label>通道名称<input value={draft.name} onChange={(e) => setDraft((c) => ({ ...c, name: e.target.value }))} /></label>
            <label>中继模式
              <select value={draft.provider} onChange={(e) => setDraft((c) => ({ ...c, provider: e.target.value as RelayProviderKind }))}>
                <option value="github_repo">私有 GitHub 仓库（ETag 零配额轮询）</option>
                <option value="github_gist">私有 GitHub Gist（零 Git 历史膨胀）</option>
                <option value="http_endpoint">自建 HTTPS / Cloudflare Worker 端点</option>
              </select>
            </label>
            {draft.provider === 'github_repo' && <>
              <label>GitHub Owner<input placeholder="your-github-username" value={draft.repoOwner ?? ''} onChange={(e) => setDraft((c) => ({ ...c, repoOwner: e.target.value }))} /></label>
              <label>私有仓库名<input placeholder="racktop-telemetry-private" value={draft.repoName ?? ''} onChange={(e) => setDraft((c) => ({ ...c, repoName: e.target.value }))} /></label>
              <label>专用分支<input value={draft.branch ?? 'racktop-telemetry'} onChange={(e) => setDraft((c) => ({ ...c, branch: e.target.value }))} /></label>
              <label>目录前缀<input value={draft.pathPrefix ?? 'snapshots'} onChange={(e) => setDraft((c) => ({ ...c, pathPrefix: e.target.value }))} /></label>
            </>}
            {draft.provider === 'github_gist' && (
              <label>Secret Gist ID<input value={draft.gistId ?? ''} onChange={(e) => setDraft((c) => ({ ...c, gistId: e.target.value }))} /></label>
            )}
            {draft.provider === 'http_endpoint' && (
              <label>HTTPS 中继 URL<input placeholder="https://relay.example.com" value={draft.endpointUrl ?? ''} onChange={(e) => setDraft((c) => ({ ...c, endpointUrl: e.target.value }))} /></label>
            )}
            <label>同步周期（秒）<input type="number" min={15} max={600} value={draft.pollIntervalSeconds} onChange={(e) => setDraft((c) => ({ ...c, pollIntervalSeconds: Number(e.target.value) || 60 }))} /></label>
            <label>过期判定（秒）<input type="number" min={30} max={86400} value={draft.staleAfterSeconds} onChange={(e) => setDraft((c) => ({ ...c, staleAfterSeconds: Number(e.target.value) || 240 }))} /></label>
            <label>访问 Token（Fine-Grained PAT）<input type="password" value={draft.token ?? ''} onChange={(e) => setDraft((c) => ({ ...c, token: e.target.value }))} /></label>
            <label>或环境变量名<input value={draft.tokenEnvVar ?? ''} onChange={(e) => setDraft((c) => ({ ...c, tokenEnvVar: e.target.value }))} /></label>
          </div>
          <label className="relay-checkbox">
            <input type="checkbox" checked={draft.autoFallbackOnSshError} onChange={(e) => setDraft((c) => ({ ...c, autoFallbackOnSshError: e.target.checked }))} />
            当直接 SSH 连接失败时自动回退从本中继拉取快照
          </label>
          <div className="relay-form-footer">
            <button className="button button--secondary button--small" onClick={() => setFormOpen(false)}>取消</button>
            <button className="button button--primary button--small" onClick={() => void saveChannel()}><Save size={13} />保存中继通道</button>
          </div>
        </div>
      )}

      <div className="relay-card-list">
        {channels.map((channel) => {
          const sync = syncResults[channel.id]
          return (
            <article className="panel relay-row-card" key={channel.id}>
              <div className="relay-row-card__main">
                <div className="relay-badges">
                  <Radio size={15} />
                  <strong>{channel.name}</strong>
                  <span className="relay-pill relay-pill--blue">
                    {channel.provider === 'github_repo' ? 'GitHub 私有仓库' : channel.provider === 'github_gist' ? 'GitHub Gist' : 'HTTPS 中继'}
                  </span>
                  {channel.autoFallbackOnSshError && <span className="relay-pill relay-pill--green">SSH 断连自动回退</span>}
                  <span className="relay-pill relay-pill--neutral">周期 {channel.pollIntervalSeconds}s</span>
                </div>
                <p className="relay-meta">
                  {channel.provider === 'github_repo'
                    ? `${channel.repoOwner}/${channel.repoName} @ ${channel.branch}/${channel.pathPrefix}`
                    : channel.provider === 'github_gist'
                      ? `Gist: ${channel.gistId}`
                      : channel.endpointUrl}
                  {' · '}映射 {channel.serverMappings.length} 台服务器 · 上次同步：{formatTime(channel.lastSyncAt)}
                  {channel.lastError ? ` · ${channel.lastError}` : ''}
                </p>
                {channel.serverMappings.length > 0 && (
                  <div className="relay-script-buttons">
                    {channel.serverMappings.map((mapping) => {
                      const srv = servers.find((s) => s.id === mapping.serverId)
                      return (
                        <button
                          key={`${mapping.serverId}:${mapping.serverKey}`}
                          className="button button--quiet button--small"
                          onClick={async () => setScriptBundle(await api.generateRelayAgentScript(channel.id, mapping.serverKey))}
                        >
                          <ServerIcon size={11} />生成 {srv?.name ?? mapping.serverKey} 上报脚本
                        </button>
                      )
                    })}
                  </div>
                )}
                {sync && <p className="relay-meta">最近拉取：更新 {sync.syncedCount} 台，过期 {sync.staleCount} 台，失败 {sync.failedCount} 台</p>}
              </div>
              <div className="relay-row-card__actions">
                <button className="button button--secondary button--small" onClick={() => void syncOne(channel.id)} disabled={syncingId === channel.id}>
                  {syncingId === channel.id ? <LoaderCircle size={12} className="spin" /> : <RefreshCw size={12} />}立即同步
                </button>
                <button className="icon-button is-danger" title="删除中继" onClick={async () => { await api.deleteRelayChannel(channel.id); setChannels(await api.listRelayChannels()) }}>
                  <Trash2 size={14} />
                </button>
              </div>
            </article>
          )
        })}
        {channels.length === 0 && !loading && (
          <div className="inline-empty">
            <Radio size={24} />
            <strong>尚未配置离线遥测中继</strong>
            <p>配置一个私有 GitHub 仓库、Secret Gist 或 HTTPS 端点，即使无法直连 SSH（或使用未来移动端）也能实时掌握每张显卡状态。</p>
          </div>
        )}
      </div>

      {scriptBundle && (
        <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && setScriptBundle(null)}>
          <section className="sheet relay-script-sheet" role="dialog" aria-modal="true">
            <header className="sheet__header">
              <div><p className="eyebrow">服务端上报脚本（无 Python 依赖）</p><h2>racktop-relay-{scriptBundle.serverKey}.sh</h2></div>
              <button className="icon-button" onClick={() => setScriptBundle(null)} aria-label="关闭"><X size={18} /></button>
            </header>
            <div className="relay-script-body">
              <pre><code>{scriptBundle.script}</code></pre>
              <p className="relay-meta"><strong>启动命令：</strong><code>{scriptBundle.installCommand}</code></p>
            </div>
            <footer className="sheet__footer">
              <button className="button button--secondary" onClick={() => { void navigator.clipboard?.writeText(scriptBundle.script); setCopied(true); onNotice('已复制上报脚本') }}>
                {copied ? <Check size={13} /> : <Copy size={13} />}复制脚本
              </button>
              <button className="button button--primary" onClick={() => setScriptBundle(null)}>完成</button>
            </footer>
          </section>
        </div>
      )}
    </div>
  )
}
