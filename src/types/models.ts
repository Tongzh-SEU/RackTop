export interface SshHop {
  host: string
  port: number
  username: string
  authMethod: AuthMethod
  identityFile?: string | null
  credentialId?: string | null
}

export type ServerStatus = 'online' | 'offline' | 'connecting' | 'warning' | 'unknown'
export type AuthMethod = 'sshAgent' | 'privateKey' | 'password' | 'sshConfig'
export type ServerNotificationMode = 'all' | 'off' | 'partial'
export type ServerNotificationCategory = 'task' | 'zombie' | 'memory' | 'system'

export interface ServerNotificationSettings {
  serverId: string
  mode: ServerNotificationMode
  task: boolean
  zombie: boolean
  memory: boolean
  system: boolean
}

export interface Server {
  id: string
  name: string
  location?: string | null
  host: string
  port: number
  username: string
  sshAlias?: string | null
  identityFile?: string | null
  proxyJump?: string | null
  sshHops?: SshHop[]
  tags: string[]
  samplingIntervalSeconds: number
  historyRetentionDays: number
  remoteHistoryEnabled: boolean
  remoteHistoryLastSyncAt?: number | null
  sortOrder?: number
  authMethod: AuthMethod
  status: ServerStatus
  lastError?: string | null
  lastSeenAt?: number | null
}

export interface GpuMetric {
  index: number
  uuid: string
  name: string
  utilization: number
  memoryUtilization: number
  memoryUsedMb: number
  memoryTotalMb: number
  temperatureCelsius: number
  powerWatts: number
  powerLimitWatts?: number | null
  smClockMhz?: number | null
  memoryClockMhz?: number | null
  performanceState?: string | null
  fanSpeedPercent?: number | null
  throttleReason?: string | null
  eccErrors?: number | null
  healthStatus?: string | null
  busId?: string | null
  chipId?: string | null
  hugepagesUsage?: string | null
}

export interface ProcessMetric {
  gpuUuid: string
  gpuIndex: number
  pid: number
  parentPid: number
  username: string
  command: string
  memoryUsedMb: number
  smUtilization: number | null
  cpuPercent: number
  elapsed: string
  isCurrentUser: boolean
  isGroupLeader: boolean
}

export interface CpuProcessMetric {
  pid: number
  parentPid: number
  username: string
  command: string
  cpuPercent: number
  memoryPercent: number
  memoryUsedBytes: number
  elapsed: string
  isCurrentUser: boolean
  isGroupLeader: boolean
}

export interface SystemMetric {
  cpuModel: string
  cpuUtilization: number
  currentUserCpuUtilization: number
  currentUserMemoryUsedBytes?: number | null
  load1: number
  load5: number
  load15: number
  memoryUsedBytes: number
  memoryTotalBytes: number
  swapUsedBytes: number
  swapTotalBytes: number
  cpuPhysicalCores?: number
  cpuLogicalCores?: number
  cpuFrequencyMhz?: number
  cpuMaxFrequencyMhz?: number
  cpuUserPercent?: number
  cpuSystemPercent?: number
  cpuIoWaitPercent?: number
  cpuStealPercent?: number
  cpuTemperatureCelsius?: number
  memoryAvailableBytes?: number
  memoryCacheBytes?: number
}

export interface Snapshot {
  serverId: string
  hostname: string
  username: string
  osId: string
  osName: string
  timestamp: number
  status: ServerStatus
  acceleratorVendor?: 'nvidia' | 'ascend' | 'ppu'
  system: SystemMetric
  gpus: GpuMetric[]
  disks?: DiskMetric[]
  processes: ProcessMetric[]
  cpuProcesses: CpuProcessMetric[]
  processesSampled: boolean
  nvidiaSmi: 'available' | 'degraded' | 'missing' | 'permissionDenied' | 'failed'
  nvidiaMessage?: string | null
}

export type MountScanStatus = 'pending' | 'scanning' | 'success' | 'timeout' | 'permissionDenied' | 'connectionFailed' | 'unrecognized' | 'duplicate' | 'failed' | 'busy'

export interface DiskScanState {
  serverId: string
  queued: boolean
  running: boolean
  lastAttemptAt: number
  nextRefreshAt: number
  retryAt: number | null
  mounts: { mountPoint: string; status: MountScanStatus; result: DiskMetric | null; collectedAt: number | null }[]
}

export interface DiskMetric {
  mountPoint: string
  usedBytes: number
  totalBytes: number
  availableBytes: number
  currentUserUsedBytes?: number | null
}

export interface HistoryPoint {
  gpuTemperatureMins?: Record<string, number>
  gpuTemperatureMaxes?: Record<string, number>
  gpuPowerMins?: Record<string, number>
  gpuPowerMaxes?: Record<string, number>
  gpuFanMins?: Record<string, number>
  gpuFanMaxes?: Record<string, number>
  timestamp: number
  isCompacted?: boolean
  cpuUtilization: number
  memoryUtilization: number
  swapUtilization: number
  gpuUtilizations: Record<string, number>
  gpuMemoryUtilizations: Record<string, number>
  gpuTemperaturesCelsius?: Record<string, number>
  gpuPowerWatts?: Record<string, number>
  gpuFanSpeedsPercent?: Record<string, number | null>
  gpuOtherUserOccupancies?: Record<string, boolean>
  cpuMin?: number
  cpuMax?: number
  memoryMin?: number
  memoryMax?: number
  swapMin?: number
  swapMax?: number
  gpuMins?: Record<string, number>
  gpuMaxes?: Record<string, number>
  gpuMemoryMins?: Record<string, number>
  gpuMemoryMaxes?: Record<string, number>
}

export interface HistoryHeatmapPoint {
  timestamp: number
  sampleCount: number
  cpuUtilization: number
  memoryUtilization: number
  gpuUtilizations: Record<string, number>
  gpuMemoryUtilizations: Record<string, number>
}

export interface RemoteHistorySyncResult {
  importedCount: number
  latestTimestamp?: number | null
}

export interface UsageUserAggregate {
  username: string
  activeSeconds: number
  memoryMbSeconds: number
}

export interface UsageDistribution {
  users: UsageUserAggregate[]
  coveredDays: number
  requestedDays: number
  coverageGpuSeconds: number
}

export interface HostKeyInfo {
  serverId: string
  host: string
  algorithm: string
  fingerprint: string
  keyLine: string
  changed: boolean
}

export interface AppSettings {
  defaultSamplingIntervalSeconds: number
  backgroundSamplingIntervalSeconds: number
  processIntervalSeconds: number
  realtimeWindowMinutes: number
  historyEnabled: boolean
  historyRetentionDays: number
  idleGpuThreshold: number
  idleMemoryThresholdMb: number
  idleDurationMinutes: number
  idleNotificationsEnabled?: boolean
  systemMemoryThresholdPercent?: number
  temperatureThresholdCelsius: number
  currentUserAccent: string
  theme: 'system' | 'light' | 'dark'
  fontSize: 'standard' | 'large'
  maxCardsPerRow?: number
  menuBarMode: 'compact' | 'expanded'
  reduceMotion: boolean
  showAddServerGuide: boolean
}

export interface IdleReservationFilters {
  gpuMemoryGb: number
  cpuMemoryGb: number
  otherUserProcess: 'none' | 'withoutOthers' | 'all'
  gpuModel: string
  cpuModel: string
  duration: number
  tag: string
  targetServerId?: string
  targetGpuUuid?: string
}

export type IdleReservationStatus = 'active' | 'paused' | 'completed' | 'expired'

export interface IdleReservation {
  id: string
  name: string
  filters: IdleReservationFilters
  createdAt: number
  expiresAt: number | null
  notifyMode: 'once' | 'continuous'
  status: IdleReservationStatus
  matchedGpuKeys: string[]
  currentAvailableGpuKeys?: string[]
  pendingConfirmationGpuKeys?: string[]
}

export interface GpuMemoryStallWarning {
  id: string
  serverId: string
  serverName: string
  gpuUuid: string
  gpuIndex: number
  gpuName: string
  acceleratorVendor?: Snapshot['acceleratorVendor']
  usernames: string[]
  defunctProcesses: Array<{ pid: number; username: string }>
  memoryUsedMb: number
  memoryTotalMb: number
  startedAt: number
  durationSeconds: number
}

export type DetailTab = 'overview' | 'processes' | 'terminal' | 'gpu' | 'cpu' | 'history' | 'connection'

export interface ServerDraft {
  id?: string
  name: string
  location?: string
  host: string
  port: number
  username: string
  sshAlias?: string
  identityFile?: string
  proxyJump?: string
  sshHops?: SshHop[]
  tags: string[]
  samplingIntervalSeconds: number
  historyRetentionDays: number
  remoteHistoryEnabled: boolean
  authMethod: AuthMethod
  password?: string
  savePassword?: boolean
}

export interface ServerConfigExport {
  path: string
  serverCount: number
  privateKeyCount: number
}

export interface ServerConfigImportPreview {
  importId: string
  servers: Array<{ draft: ServerDraft; includesPrivateKey: boolean; blockedReason?: string | null }>
  privateKeyCount: number
}

export interface ServerConfigImportResult {
  importedCount: number
  privateKeysInstalled: number
}

export interface RemoteCleanupResult {
  remoteCleaned: boolean
  cleanupPending: boolean
  message: string
}

export interface RemoteCleanupSweepResult {
  cleanedNames: string[]
  pendingNames: string[]
  expiredNames: string[]
}

export interface InteractionServerSummary {
  serverId: string
  serverName: string
  sentBytes: number
  responseBytes: number
  storedBytes: number
  lastStartedAt: number
  lastFinishedAt?: number | null
  lastCommand: string
  status: 'running' | 'success' | 'error'
  error?: string | null
}

export interface InteractionLogSummary {
  sentBytes: number
  responseBytes: number
  storedBytes: number
  localStorageBytes: number
  failureCount: number
  servers: InteractionServerSummary[]
}

export type ProjectKind = 'project' | 'dataset' | 'model'
export type ProjectTargetStatus = 'unknown' | 'found' | 'missing' | 'offline' | 'syncing' | 'paused' | 'synced' | 'conflict' | 'error'

export interface ProjectTarget {
  serverId: string
  path: string
  status: ProjectTargetStatus
  exists: boolean
  isDirectory: boolean
  sizeBytes: number
  fileCount: number
  modifiedAt?: number | null
  lastCheckedAt?: number | null
  lastSyncedAt?: number | null
  syncedSourceSizeBytes?: number | null
  syncedSourceFileCount?: number | null
  syncedSourceModifiedAt?: number | null
  syncedTargetSizeBytes?: number | null
  syncedTargetFileCount?: number | null
  syncedTargetModifiedAt?: number | null
  error?: string | null
}

export interface Project {
  id: string
  name: string
  kind: ProjectKind
  sourceServerId: string
  sourcePath: string
  sourceExists: boolean
  sourceIsDirectory: boolean
  sourceSizeBytes: number
  sourceFileCount: number
  sourceModifiedAt?: number | null
  datasetIds: string[]
  modelIds: string[]
  targets: ProjectTarget[]
  createdAt: number
  updatedAt: number
  lastSyncAt?: number | null
  status: ProjectTargetStatus
  lastError?: string | null
}

export interface ProjectDraft {
  id?: string
  name: string
  kind: ProjectKind
  sourceServerId: string
  sourcePath: string
  datasetIds: string[]
  modelIds: string[]
  targets: Array<{ serverId: string; path: string }>
}

export interface LinkedProjectResourcePlan {
  resourceId: string
  kind: 'dataset' | 'model'
  syncOnSave: boolean
  targets: Array<{ serverId: string; path: string }>
  /** All verified replicas to register on the resource; `targets` remains the transfer list. */
  registeredTargets?: Array<{ serverId: string; path: string }>
}

export interface ProjectPathCheck {
  serverId: string
  requestedPath: string
  suggestedPath: string
  exists: boolean
  isDirectory: boolean
  sizeBytes: number
  fileCount: number
  modifiedAt?: number | null
  matches: string[]
  error?: string | null
}

export interface ProjectSyncResult {
  projectId: string
  targetServerId: string
  transferredBytes: number
  message: string
}

export interface ProjectSyncProgress {
  projectId: string
  targetServerId: string
  transferredBytes: number
  resumedBytes: number
  totalBytes: number
  startedAt: number
  state: 'preparing' | 'transferring' | 'publishing'
}

export interface LaunchProfile {
  id: string
  name: string
  projectId?: string | null
  workingDirectory: string
  command: string
  projectLogPath?: string | null
  gpuCount: number
  gpuModel?: string | null
  minimumGpuMemoryGb: number
  datasetIds: string[]
  createdAt: number
  updatedAt: number
}

export type ManagedRunStatus = 'starting' | 'running' | 'completed' | 'failed' | 'stopped' | 'unknown'

export interface ManagedRun {
  id: string
  profileId?: string | null
  name: string
  projectId?: string | null
  serverId: string
  gpuUuids: string[]
  gpuIndices: number[]
  workingDirectory: string
  command: string
  pid: number
  logPath: string
  startedAt: number
  endedAt?: number | null
  status: ManagedRunStatus
  exitCode?: number | null
}

export interface ManagedRunLaunchResult {
  pid: number
  logPath: string
}

export interface ManagedRunRemoteStatus {
  status: 'running' | 'exited' | 'unknown'
  exitCode?: number | null
}

export type AgentProtocol = 'openai_compatible' | 'anthropic' | 'gemini'
export type AgentVendor = 'codex' | 'antigravity'
export type AgentAuthMode = 'api_key' | 'oauth_profile' | 'local_cli'
export type AgentUsageSource = 'local_session_dir' | 'usage_api' | 'metered_only'
export type AgentRoutingMode = 'auto_quota' | 'manual'
export type AgentDialogueMode = 'master_delegate' | 'peer_dialogue'

export interface AgentModelQuota {
  model: string
  remainingFraction: number
  usedPercent: number
  resetAt?: number | null
}

export interface AgentAccountConfig {
  id: string
  name: string
  vendor: AgentVendor
  authMode: AgentAuthMode
  protocol: AgentProtocol
  baseUrl: string
  model: string
  usageSource: AgentUsageSource
  sessionDir?: string | null
  usageApiUrl?: string | null
  apiKeyEnvVar?: string | null
  hasApiKey: boolean
  apiKeyPreview?: string | null
  capabilityTags: string[]
  priority: number
  monthlyBudgetUsd: number
  windowTokenLimit: number
  enabled: boolean
  sessionUsedPercent: number
  weeklyUsedPercent: number
  remainingPercent: number
  sessionResetAt?: number | null
  weeklyResetAt?: number | null
  inputTokens: number
  outputTokens: number
  cachedTokens: number
  estimatedCostUsd: number
  modelQuotas: AgentModelQuota[]
  healthStatus: 'healthy' | 'low_quota' | 'exhausted' | 'error' | 'unknown' | string
  lastSyncedAt?: number | null
  lastError?: string | null
  createdAt: number
  updatedAt: number
}

export interface AgentAccountDraft {
  id?: string
  name: string
  vendor: AgentVendor
  authMode: AgentAuthMode
  protocol: AgentProtocol
  baseUrl: string
  model: string
  usageSource: AgentUsageSource
  sessionDir?: string | null
  usageApiUrl?: string | null
  apiKey?: string | null
  clearApiKey?: boolean
  apiKeyEnvVar?: string | null
  capabilityTags: string[]
  priority: number
  monthlyBudgetUsd: number
  windowTokenLimit: number
  enabled: boolean
}

export interface AgentVendorUsageSummary {
  vendor: AgentVendor | string
  accountCount: number
  enabledCount: number
  healthyCount: number
  avgRemainingPercent: number
  maxRemainingPercent: number
  totalInputTokens: number
  totalOutputTokens: number
  totalCachedTokens: number
  totalCostUsd: number
  recommendedAccountId?: string | null
  recommendedAccountName?: string | null
}

export interface AgentUsageSummary {
  generatedAt: number
  vendors: AgentVendorUsageSummary[]
  accounts: AgentAccountConfig[]
  totalTokens: number
  totalCostUsd: number
  bestCodexAccountId?: string | null
  bestAntigravityAccountId?: string | null
  bestOverallAccountId?: string | null
}

export interface AgentRouteRequest {
  preferredVendor?: AgentVendor | null
  preferredAccountId?: string | null
  routingMode: AgentRoutingMode
  taskRole?: string | null
  minRemainingPercent?: number | null
}

export interface AgentRouteDecision {
  account: AgentAccountConfig
  routingMode: AgentRoutingMode | string
  score: number
  reason: string
}

export interface AgentSubtaskSpec {
  title: string
  targetVendor: 'auto' | AgentVendor
  accountId?: string | null
  instruction: string
}

export interface AgentDialogueTurn {
  id: string
  round: number
  speakerRole: 'master' | 'subagent' | 'codex' | 'antigravity' | 'synthesis' | string
  vendor: string
  accountId: string
  accountName: string
  model: string
  routingReason: string
  taskTitle: string
  prompt: string
  response: string
  inputTokens: number
  outputTokens: number
  estimatedCostUsd: number
  latencyMs: number
  ok: boolean
  error?: string | null
  createdAt: number
}

export interface AgentDialogueSession {
  id: string
  title: string
  mode: AgentDialogueMode | string
  routingMode: AgentRoutingMode | string
  masterAccountId?: string | null
  codexAccountId?: string | null
  antigravityAccountId?: string | null
  projectId?: string | null
  goal: string
  status: 'running' | 'completed' | 'failed' | string
  turns: AgentDialogueTurn[]
  finalSummary?: string | null
  totalTokens: number
  totalCostUsd: number
  createdAt: number
  finishedAt?: number | null
}

export interface AgentDialogueRequest {
  title?: string | null
  mode: AgentDialogueMode
  routingMode: AgentRoutingMode
  masterAccountId?: string | null
  codexAccountId?: string | null
  antigravityAccountId?: string | null
  projectId?: string | null
  goal: string
  rounds?: number
  subtasks?: AgentSubtaskSpec[]
}
