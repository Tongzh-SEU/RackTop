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

// Feature 1: Agent / MCP API
export interface AgentApiConfig {
  enabled: boolean
  bindHost: string
  port: number
  requireAuth: boolean
  allowWriteTools: boolean
  authToken: string
}

export interface AgentApiStatus {
  running: boolean
  url?: string | null
  mcpHttpUrl?: string | null
  bindHost: string
  port: number
  requireAuth: boolean
  allowWriteTools: boolean
  authToken?: string | null
  toolCount: number
  dataDir: string
  mcpStdioCommand: string
  lastError?: string | null
}

export interface AgentToolDefinition {
  name: string
  description: string
  inputSchema: Record<string, unknown>
  mutating: boolean
  category: string
}

// Feature 2: Project GPU Allocation
export type GpuAllocationMode = 'exclusive' | 'shared'
export type GpuAllocationStatus = 'active' | 'paused' | 'released'

export interface ProjectGpuAllocation {
  id: string
  projectId: string
  serverId: string
  gpuIndex: number
  gpuUuid?: string | null
  gpuName?: string | null
  mode: GpuAllocationMode
  status: GpuAllocationStatus
  priority: number
  assignedBy: string
  note?: string | null
  createdAt: number
  updatedAt: number
}

export interface ProjectGpuAllocationDraft {
  id?: string
  projectId: string
  serverId: string
  gpuIndex: number
  gpuUuid?: string | null
  gpuName?: string | null
  mode: GpuAllocationMode
  status?: GpuAllocationStatus
  priority?: number
  assignedBy?: string
  note?: string | null
  forceReassign?: boolean
}

export interface GpuAllocationConflict {
  serverId: string
  gpuIndex: number
  existingAllocationId: string
  existingProjectId: string
  existingProjectName?: string | null
  mode: string
  reason: string
}

// Feature 3: Automated Experiment Script Scanning & Runner
export type ExperimentScanSourceType = 'local_dir' | 'remote_ssh'
export type ExperimentExecutionTarget = 'ssh' | 'local_sandbox'
export type ExperimentJobStatus = 'queued' | 'running' | 'completed' | 'failed' | 'paused' | 'cancelled' | 'needs_ai'

export interface ExperimentScanSource {
  id: string
  name: string
  projectId?: string | null
  sourceType: ExperimentScanSourceType
  serverId?: string | null
  path: string
  pattern: string
  executionTarget: ExperimentExecutionTarget
  defaultGpuCount: number
  useProjectAllocations: boolean
  aiOnFailure: boolean
  enabled: boolean
  lastScannedAt?: number | null
  lastError?: string | null
  createdAt: number
  updatedAt: number
}

export interface ExperimentScanSourceDraft {
  id?: string
  name: string
  projectId?: string | null
  sourceType: ExperimentScanSourceType
  serverId?: string | null
  path: string
  pattern: string
  executionTarget: ExperimentExecutionTarget
  defaultGpuCount: number
  useProjectAllocations: boolean
  aiOnFailure: boolean
  enabled: boolean
}

export interface ExperimentJob {
  id: string
  projectId?: string | null
  sourceId?: string | null
  sourceKey?: string | null
  name: string
  scriptPath?: string | null
  workingDirectory: string
  command: string
  env: Record<string, string>
  executionTarget: ExperimentExecutionTarget
  serverId?: string | null
  gpuIndices: number[]
  gpuCount: number
  useProjectAllocations: boolean
  priority: number
  dependsOn: string[]
  status: ExperimentJobStatus
  retryCount: number
  maxRetries: number
  aiOnFailure: boolean
  aiProviderId?: string | null
  aiDiagnosis?: string | null
  aiTaskId?: string | null
  runId?: string | null
  pid?: number | null
  logPath?: string | null
  lastLogExcerpt?: string | null
  exitCode?: number | null
  errorMessage?: string | null
  createdAt: number
  updatedAt: number
  startedAt?: number | null
  finishedAt?: number | null
}

export interface ExperimentJobDraft {
  id?: string
  projectId?: string | null
  sourceId?: string | null
  sourceKey?: string | null
  name: string
  scriptPath?: string | null
  workingDirectory: string
  command: string
  env?: Record<string, string>
  executionTarget: ExperimentExecutionTarget
  serverId?: string | null
  gpuIndices?: number[]
  gpuCount: number
  useProjectAllocations: boolean
  priority?: number
  dependsOn?: string[]
  status?: ExperimentJobStatus
  maxRetries?: number
  aiOnFailure?: boolean
  aiProviderId?: string | null
}

export interface ExperimentRunnerConfig {
  enabled: boolean
  pollIntervalSeconds: number
  scanIntervalSeconds: number
  maxConcurrentRuns: number
  autoEscalateToAi: boolean
  defaultAiProviderId?: string | null
}

export interface ExperimentScanResult {
  sourceId: string
  discoveredCount: number
  createdCount: number
  skippedExistingCount: number
  jobs: ExperimentJob[]
  errors: string[]
}

export interface ExperimentTickReport {
  scannedSources: number
  newlyDiscovered: number
  completedJobs: string[]
  failedJobs: string[]
  retriedJobs: string[]
  aiEscalatedJobs: string[]
  startedJobs: string[]
  blockedJobs: string[]
  errors: string[]
}

// Feature 4: AI Provider Management & Task Dispatch
export type AiProviderProtocol = 'openai_compatible' | 'anthropic' | 'gemini'

export interface AiProviderConfig {
  id: string
  name: string
  protocol: AiProviderProtocol
  baseUrl: string
  model: string
  apiKeyEnvVar?: string | null
  hasApiKey: boolean
  apiKeyPreview?: string | null
  temperature: number
  maxTokens: number
  timeoutSeconds: number
  systemPrompt?: string | null
  isDefault: boolean
  enabled: boolean
  allowToolExecution: boolean
  createdAt: number
  updatedAt: number
}

export interface AiProviderDraft {
  id?: string
  name: string
  protocol: AiProviderProtocol
  baseUrl: string
  model: string
  apiKey?: string | null
  clearApiKey?: boolean
  apiKeyEnvVar?: string | null
  temperature?: number
  maxTokens?: number
  timeoutSeconds?: number
  systemPrompt?: string | null
  isDefault?: boolean
  enabled?: boolean
  allowToolExecution?: boolean
}

export interface AiProviderTestResult {
  ok: boolean
  providerId: string
  model: string
  latencyMs: number
  replyPreview?: string | null
  error?: string | null
}

export interface AiToolCallRecord {
  id: string
  toolName: string
  arguments: Record<string, unknown>
  result: unknown
  ok: boolean
  executed: boolean
  durationMs: number
}

export interface AiTaskRecord {
  id: string
  providerId: string
  providerName: string
  model: string
  trigger: string
  executionMode: 'execute' | 'plan_only' | string
  prompt: string
  contextSummary?: string | null
  projectId?: string | null
  experimentId?: string | null
  status: 'running' | 'completed' | 'failed' | string
  responseText?: string | null
  toolCalls: AiToolCallRecord[]
  error?: string | null
  createdAt: number
  finishedAt?: number | null
}

export interface AiDispatchRequest {
  providerId?: string | null
  prompt: string
  trigger?: string
  executionMode?: 'execute' | 'plan_only'
  projectId?: string | null
  experimentId?: string | null
  maxToolRounds?: number
}

