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

export type RelayProviderKind = 'github_repo' | 'github_gist' | 'http_endpoint'

export interface RelayServerMapping {
  serverId: string
  serverKey: string
}

export interface RelayChannelConfig {
  id: string
  name: string
  provider: RelayProviderKind
  enabled: boolean
  autoFallbackOnSshError: boolean
  pollIntervalSeconds: number
  staleAfterSeconds: number
  repoOwner?: string | null
  repoName?: string | null
  branch: string
  pathPrefix: string
  gistId?: string | null
  endpointUrl?: string | null
  tokenEnvVar?: string | null
  hasToken: boolean
  tokenPreview?: string | null
  serverMappings: RelayServerMapping[]
  lastSyncAt?: number | null
  lastError?: string | null
  createdAt: number
  updatedAt: number
}

export interface RelayChannelDraft {
  id?: string
  name: string
  provider: RelayProviderKind
  enabled: boolean
  autoFallbackOnSshError: boolean
  pollIntervalSeconds: number
  staleAfterSeconds: number
  repoOwner?: string | null
  repoName?: string | null
  branch?: string
  pathPrefix?: string
  gistId?: string | null
  endpointUrl?: string | null
  token?: string | null
  clearToken?: boolean
  tokenEnvVar?: string | null
  serverMappings: RelayServerMapping[]
}

export interface CompactRelayGpu {
  i: number
  u?: string
  n: string
  ut: number
  mu: number
  mt: number
  t?: number
  p?: number
}

export interface CompactRelayProcess {
  g: number
  pid: number
  u: string
  m: number
  cmd: string
}

export interface CompactRelaySnapshot {
  schemaVersion: number
  serverKey: string
  hostname: string
  username?: string
  osId?: string
  osName?: string
  timestamp: number
  acceleratorVendor?: string
  cpuPct?: number
  memUsedMb?: number
  memTotalMb?: number
  load1?: number
  gpus: CompactRelayGpu[]
  procs: CompactRelayProcess[]
}

export interface RelaySyncItem {
  serverId: string
  serverKey: string
  updated: boolean
  stale: boolean
  timestamp?: number | null
  ageSeconds?: number | null
  error?: string | null
}

export interface RelaySyncResult {
  channelId: string
  syncedCount: number
  staleCount: number
  failedCount: number
  items: RelaySyncItem[]
}

export interface RelayAgentScriptBundle {
  channelId: string
  serverKey: string
  provider: string
  intervalSeconds: number
  script: string
  installCommand: string
}
