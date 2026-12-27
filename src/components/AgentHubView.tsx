import { useCallback, useEffect, useMemo, useState } from 'react'
import { Bot, LoaderCircle, MessageSquare, Plus, RefreshCw, Save, Send, Sparkles, Trash2, X } from 'lucide-react'
import { api } from '../services/api'
import type {
  AgentAccountConfig,
  AgentAccountDraft,
  AgentAuthMode,
  AgentDialogueMode,
  AgentDialogueSession,
  AgentProtocol,
  AgentRouteDecision,
  AgentRoutingMode,
  AgentUsageSource,
  AgentUsageSummary,
  AgentVendor,
} from '../types/models'

function formatTokenCount(tokens: number) {
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(2)}M`
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1)}K`
  return `${tokens}`
}

function formatTime(timestamp?: number | null) {
  if (!timestamp) return '尚未记录'
  return new Date(timestamp * 1_000).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false })
}

export function AgentHubView({ onNotice }: { onNotice: (message: string) => void }) {
  const [usage, setUsage] = useState<AgentUsageSummary | null>(null)
  const [dialogues, setDialogues] = useState<AgentDialogueSession[]>([])
  const [refreshing, setRefreshing] = useState(false)
  const [formOpen, setFormOpen] = useState(false)
  const [tagsText, setTagsText] = useState('coding, scripts')
  const [routePreview, setRoutePreview] = useState<AgentRouteDecision | null>(null)
  const [mode, setMode] = useState<AgentDialogueMode>('master_delegate')
  const [routingMode, setRoutingMode] = useState<AgentRoutingMode>('auto_quota')
  const [masterId, setMasterId] = useState('')
  const [codexId, setCodexId] = useState('')
  const [agyId, setAgyId] = useState('')
  const [rounds, setRounds] = useState(2)
  const [goal, setGoal] = useState('')
  const [running, setRunning] = useState(false)
  const [draft, setDraft] = useState<AgentAccountDraft>({
    name: '',
    vendor: 'codex',
    authMode: 'api_key',
    protocol: 'openai_compatible',
    baseUrl: 'https://api.openai.com/v1',
    model: 'gpt-5.4-codex',
    usageSource: 'local_session_dir',
    sessionDir: '~/.codex/sessions',
    usageApiUrl: '',
    apiKey: '',
    apiKeyEnvVar: 'OPENAI_API_KEY',
    capabilityTags: ['coding', 'scripts'],
    priority: 100,
    monthlyBudgetUsd: 0,
    windowTokenLimit: 0,
    enabled: true,
  })

  const reload = useCallback(async () => {
    try {
      const [u, d] = await Promise.all([api.getAgentUsageSummary(), api.listAgentDialogues(20)])
      setUsage(u)
      setDialogues(d)
    } catch (reason) {
      onNotice(`加载 Agent 数据失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }, [onNotice])

  useEffect(() => { void reload() }, [reload])

  const accounts = useMemo(() => usage?.accounts ?? [], [usage])
  const codexAccounts = useMemo(() => accounts.filter((a) => a.vendor === 'codex'), [accounts])
  const agyAccounts = useMemo(() => accounts.filter((a) => a.vendor === 'antigravity'), [accounts])

  async function refreshAll() {
    setRefreshing(true)
    try {
      setUsage(await api.refreshAllAgentUsage())
      onNotice('已汇总最新 Codex 与 Antigravity 多账号用量与剩余额度')
    } catch (reason) {
      onNotice(`刷新额度失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setRefreshing(false)
    }
  }

  async function saveAccount() {
    try {
      const capabilityTags = tagsText.split(/[，,\s]+/).map((t) => t.trim()).filter(Boolean)
      await api.saveAgentAccount({ ...draft, capabilityTags })
      setUsage(await api.getAgentUsageSummary())
      setFormOpen(false)
      onNotice(`已保存账号「${draft.name}」`)
    } catch (reason) {
      onNotice(`保存账号失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function previewRoute(vendor?: AgentVendor) {
    try {
      const decision = await api.routeAgentAccount({
        preferredVendor: vendor ?? null,
        preferredAccountId: routingMode === 'manual' ? (vendor === 'codex' ? codexId : vendor === 'antigravity' ? agyId : masterId) || null : null,
        routingMode,
      })
      setRoutePreview(decision)
      onNotice(decision.reason)
    } catch (reason) {
      onNotice(`额度路由试算失败：${String(reason).replace(/^Error:\s*/, '')}`)
    }
  }

  async function startDialogue() {
    if (!goal.trim()) return
    setRunning(true)
    try {
      const session = await api.runAgentDialogue({
        mode,
        routingMode,
        masterAccountId: masterId || null,
        codexAccountId: codexId || null,
        antigravityAccountId: agyId || null,
        rounds,
        goal: goal.trim(),
      })
      setDialogues(await api.listAgentDialogues(20))
      setUsage(await api.getAgentUsageSummary())
      setGoal('')
      onNotice(`协同对话完成（${session.turns.length} 轮，${formatTokenCount(session.totalTokens)} tokens）`)
    } catch (reason) {
      onNotice(`启动协同对话失败：${String(reason).replace(/^Error:\s*/, '')}`)
    } finally {
      setRunning(false)
    }
  }

  return (
    <div className="detail-page hub-page">
      <header className="hub-header">
        <div>
          <h2>AI Agent 管理：Codex &amp; Antigravity 多账号额度汇总与互相对话</h2>
          <p>统一汇聚多账号与 API Key 的剩余额度（本地会话日志解析、Usage API 轮询与实时计费），并支持总 Agent 自动/手动派发子 Agent 或两家直接互相对话。</p>
        </div>
        <div className="hub-header__actions">
          <button className="button button--secondary button--small" onClick={() => void refreshAll()} disabled={refreshing}>
            <RefreshCw size={13} className={refreshing ? 'spin' : ''} />刷新全部额度
          </button>
          <button className="button button--primary button--small" onClick={() => setFormOpen(true)}>
            <Plus size={14} />添加 Agent 账号
          </button>
        </div>
      </header>

      {usage && (
        <div className="hub-vendor-grid">
          {usage.vendors.map((vendor) => (
            <article className="panel hub-vendor-card" key={vendor.vendor}>
              <header>
                <div className="hub-badges">
                  <Bot size={15} />
                  <strong>{vendor.vendor === 'codex' ? 'OpenAI Codex' : 'Antigravity'}</strong>
                  <span className="hub-pill hub-pill--blue">{vendor.enabledCount}/{vendor.accountCount} 账号启用</span>
                </div>
                <span className="hub-pill hub-pill--green">最高剩余 {vendor.maxRemainingPercent.toFixed(0)}%</span>
              </header>
              <div className="hub-quota-bar">
                <span className={vendor.maxRemainingPercent <= 10 ? 'is-exhausted' : vendor.maxRemainingPercent <= 25 ? 'is-low' : 'is-healthy'} style={{ width: `${Math.max(2, Math.min(100, vendor.maxRemainingPercent))}%` }} />
              </div>
              <div className="hub-vendor-stats">
                <div className="hub-stat"><small>平均剩余额度</small><strong>{vendor.avgRemainingPercent.toFixed(1)}%</strong></div>
                <div className="hub-stat"><small>累计 Token</small><strong>{formatTokenCount(vendor.totalInputTokens + vendor.totalOutputTokens)}</strong></div>
                <div className="hub-stat"><small>估算费用</small><strong>${vendor.totalCostUsd.toFixed(2)}</strong></div>
              </div>
              <p className="hub-meta">推荐主用账号：<strong>{vendor.recommendedAccountName ?? '暂无可用账号'}</strong></p>
            </article>
          ))}
        </div>
      )}

      {formOpen && (
        <div className="panel hub-form-card">
          <header>
            <strong>配置 Codex / Antigravity 账号或 API</strong>
            <button className="icon-button" onClick={() => setFormOpen(false)}><X size={15} /></button>
          </header>
          <div className="hub-form-grid">
            <label>账号名称<input value={draft.name} placeholder="Codex 团队 API" onChange={(e) => setDraft((c) => ({ ...c, name: e.target.value }))} /></label>
            <label>Agent 厂商<select value={draft.vendor} onChange={(e) => setDraft((c) => ({ ...c, vendor: e.target.value as AgentVendor }))}><option value="codex">Codex</option><option value="antigravity">Antigravity</option></select></label>
            <label>接入形态<select value={draft.authMode} onChange={(e) => setDraft((c) => ({ ...c, authMode: e.target.value as AgentAuthMode }))}><option value="api_key">API Key</option><option value="oauth_profile">多账号 OAuth 配置</option><option value="local_cli">本地 CLI 订阅</option></select></label>
            <label>对话协议<select value={draft.protocol} onChange={(e) => setDraft((c) => ({ ...c, protocol: e.target.value as AgentProtocol }))}><option value="openai_compatible">OpenAI 兼容</option><option value="gemini">Google Gemini / Antigravity</option><option value="anthropic">Anthropic Claude</option></select></label>
            <label>API Base URL<input value={draft.baseUrl} onChange={(e) => setDraft((c) => ({ ...c, baseUrl: e.target.value }))} /></label>
            <label>默认模型<input value={draft.model} onChange={(e) => setDraft((c) => ({ ...c, model: e.target.value }))} /></label>
            <label>额度来源<select value={draft.usageSource} onChange={(e) => setDraft((c) => ({ ...c, usageSource: e.target.value as AgentUsageSource }))}><option value="local_session_dir">本地会话/额度目录</option><option value="usage_api">Usage API 轮询</option><option value="metered_only">实时计费</option></select></label>
            <label>会话目录 / Usage URL<input value={draft.usageSource === 'usage_api' ? (draft.usageApiUrl ?? '') : (draft.sessionDir ?? '')} onChange={(e) => setDraft((c) => c.usageSource === 'usage_api' ? { ...c, usageApiUrl: e.target.value } : { ...c, sessionDir: e.target.value })} /></label>
            <label>API Key（安全存储）<input type="password" value={draft.apiKey ?? ''} onChange={(e) => setDraft((c) => ({ ...c, apiKey: e.target.value }))} /></label>
            <label>能力标签<input value={tagsText} onChange={(e) => setTagsText(e.target.value)} /></label>
          </div>
          <div className="hub-form-footer">
            <button className="button button--secondary button--small" onClick={() => setFormOpen(false)}>取消</button>
            <button className="button button--primary button--small" onClick={() => void saveAccount()}><Save size={13} />保存账号</button>
          </div>
        </div>
      )}

      <div className="hub-card-list">
        {accounts.map((acc: AgentAccountConfig) => (
          <article className="panel hub-row-card" key={acc.id}>
            <div className="hub-row-card__main">
              <div className="hub-badges">
                <strong>{acc.name}</strong>
                <span className={`hub-pill ${acc.vendor === 'codex' ? 'hub-pill--blue' : 'hub-pill--purple'}`}>{acc.vendor === 'codex' ? 'Codex' : 'Antigravity'}</span>
                <span className="hub-pill hub-pill--neutral">{acc.authMode}</span>
                <span className="hub-pill hub-pill--neutral">{acc.model}</span>
                <span className="hub-pill hub-pill--green">剩余 {acc.remainingPercent.toFixed(1)}%</span>
              </div>
              <div className="hub-quota-bar">
                <span className={acc.remainingPercent <= 10 ? 'is-exhausted' : acc.remainingPercent <= 25 ? 'is-low' : 'is-healthy'} style={{ width: `${Math.max(2, Math.min(100, acc.remainingPercent))}%` }} />
              </div>
              <p className="hub-meta">5h 已用 {acc.sessionUsedPercent.toFixed(1)}% · 7d 已用 {acc.weeklyUsedPercent.toFixed(1)}% · Token {formatTokenCount(acc.inputTokens + acc.outputTokens)} · 估算 ${acc.estimatedCostUsd.toFixed(4)} · 来源：{acc.usageSource}</p>
            </div>
            <div className="hub-row-card__actions">
              <button className="button button--secondary button--small" onClick={async () => { await api.refreshAgentAccountUsage(acc.id); setUsage(await api.getAgentUsageSummary()) }}><RefreshCw size={12} />同步</button>
              <button className="icon-button is-danger" title="删除账号" onClick={async () => { await api.deleteAgentAccount(acc.id); setUsage(await api.getAgentUsageSummary()) }}><Trash2 size={14} /></button>
            </div>
          </article>
        ))}
      </div>

      <div className="panel hub-dispatch-box">
        <header>
          <strong><MessageSquare size={14} /> 总 Agent 调度与 Codex ⇄ Antigravity 互相对话台</strong>
          <div className="hub-dispatch-controls">
            <select aria-label="协同对话模式" value={mode} onChange={(e) => setMode(e.target.value as AgentDialogueMode)}>
              <option value="master_delegate">总 Agent 拆解并派发子 Agent</option>
              <option value="peer_dialogue">Codex ⇄ Antigravity 多轮直接互相对话</option>
            </select>
            <select aria-label="额度调度策略" value={routingMode} onChange={(e) => setRoutingMode(e.target.value as AgentRoutingMode)}>
              <option value="auto_quota">按剩余额度自动选择账号</option>
              <option value="manual">手动指定具体账号</option>
            </select>
            <button className="button button--secondary button--small" type="button" onClick={() => void previewRoute('codex')}>试算 Codex 路由</button>
            <button className="button button--secondary button--small" type="button" onClick={() => void previewRoute('antigravity')}>试算 Antigravity 路由</button>
          </div>
        </header>
        <div className="hub-form-grid">
          {mode === 'master_delegate' && (
            <label>总 Agent 账号<select value={masterId} onChange={(e) => setMasterId(e.target.value)}><option value="">自动路由（最高额度）</option>{accounts.map((a) => <option key={a.id} value={a.id}>[{a.vendor}] {a.name} ({a.remainingPercent.toFixed(0)}%)</option>)}</select></label>
          )}
          <label>Codex 账号<select value={codexId} onChange={(e) => setCodexId(e.target.value)}><option value="">自动选 Codex 最优额度</option>{codexAccounts.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.remainingPercent.toFixed(0)}%)</option>)}</select></label>
          <label>Antigravity 账号<select value={agyId} onChange={(e) => setAgyId(e.target.value)}><option value="">自动选 Antigravity 最优额度</option>{agyAccounts.map((a) => <option key={a.id} value={a.id}>{a.name} ({a.remainingPercent.toFixed(0)}%)</option>)}</select></label>
          {mode === 'peer_dialogue' && <label>互相对话轮数<input type="number" min={1} max={4} value={rounds} onChange={(e) => setRounds(Math.max(1, Math.min(4, Number(e.target.value) || 2)))} /></label>}
        </div>
        {routePreview && <div className="hub-ai-note"><Sparkles size={13} /><span><strong>额度路由试算：</strong>{routePreview.reason}</span></div>}
        <div className="hub-dispatch-input">
          <textarea rows={3} placeholder="输入协同目标：总 Agent 按 Codex 与 Antigravity 剩余额度派发子 Agent，或启动两者互相对话…" value={goal} onChange={(e) => setGoal(e.target.value)} />
          <button className="button button--primary" onClick={() => void startDialogue()} disabled={running || !goal.trim()}>
            {running ? <LoaderCircle size={14} className="spin" /> : <Send size={14} />}
            {mode === 'master_delegate' ? '派发子 Agent' : '开始互相对话'}
          </button>
        </div>
      </div>

      {dialogues.length > 0 && (
        <div className="hub-card-list">
          {dialogues.map((session) => (
            <article className="panel hub-task-card" key={session.id}>
              <header>
                <strong>{session.title}</strong>
                <small>{formatTokenCount(session.totalTokens)} tokens · ${session.totalCostUsd.toFixed(4)} · {formatTime(session.createdAt)}</small>
              </header>
              <div className="hub-dialogue-turns">
                {session.turns.map((turn) => (
                  <div className="hub-turn-card" key={turn.id}>
                    <header><span className={`hub-pill ${turn.vendor === 'codex' ? 'hub-pill--blue' : 'hub-pill--purple'}`}>R{turn.round} · {turn.accountName}</span><strong>{turn.taskTitle}</strong></header>
                    <small>{turn.routingReason}</small>
                    <p>{turn.response}</p>
                  </div>
                ))}
              </div>
            </article>
          ))}
        </div>
      )}
    </div>
  )
}
