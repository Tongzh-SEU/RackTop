import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { aggregateTelemetryPreview } from '../utils/telemetryPreview'
import { isPermissionGranted, requestPermission, sendNotification } from '@tauri-apps/plugin-notification'
import type { AgentAccountConfig, AgentAccountDraft, AgentApiConfig, AgentApiStatus, AgentDialogueRequest, AgentDialogueSession, AgentRouteDecision, AgentRouteRequest, AgentToolDefinition, AgentUsageSummary, AgentVendorUsageSummary, AiDispatchRequest, AiProviderConfig, AiProviderDraft, AiProviderTestResult, AiTaskRecord, AppSettings, CompactRelaySnapshot, ExperimentJob, ExperimentJobDraft, ExperimentRunnerConfig, ExperimentScanResult, ExperimentScanSource, ExperimentScanSourceDraft, ExperimentTickReport, GpuAllocationConflict, HistoryHeatmapPoint, HistoryPoint, HostKeyInfo, IdleReservation, InteractionLogSummary, InteractionServerSummary, ManagedRunLaunchResult, ManagedRunRemoteStatus, Project, ProjectDraft, ProjectGpuAllocation, ProjectGpuAllocationDraft, ProjectPathCheck, ProjectSyncProgress, ProjectSyncResult, RelayAgentScriptBundle, RelayChannelConfig, RelayChannelDraft, RelaySyncResult, RemoteCleanupResult, RemoteCleanupSweepResult, RemoteHistorySyncResult, Server, ServerConfigExport, ServerConfigImportPreview, ServerConfigImportResult, ServerDraft, ServerNotificationSettings, Snapshot, UsageDistribution } from '../types/models'
import { clampPercent, gpuMemoryPercent, hasOtherUserGpuWorkload } from '../utils/gpu'
import { normalizeIdleFilters } from '../utils/idleFilters'
import { RACKTOP_MANAGED_IDENTITY_PATH } from '../utils/sshSetup'
import type { ReleaseInfo } from '../utils/updateCheck'
import type { DiskScanState } from '../types/models'

const demoDiskScans = new Map<string, DiskScanState>()

const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

type NotificationTarget = { serverId: string; gpuUuid?: string | null; reservationId?: string }

const now = Math.floor(Date.now() / 1000)
const demoServers: Server[] = [
  {
    id: 'demo-233',
    name: 'gpu-server-233',
    location: '计算中心 3 楼 · R2 机架',
    host: '10.201.37.233',
    port: 22,
    username: 'tongzh',
    tags: ['lab', '4090D'],
    samplingIntervalSeconds: 2,
    historyRetentionDays: 90,
    remoteHistoryEnabled: false,
    sortOrder: 0,
    authMethod: 'privateKey',
    identityFile: RACKTOP_MANAGED_IDENTITY_PATH,
    status: 'online',
    lastSeenAt: now,
  },
  {
    id: 'demo-132',
    name: 'a100-server-132',
    location: '实验室 301 · A12 机位',
    host: '10.201.127.132',
    port: 22,
    username: 'tongzh',
    tags: ['lab', 'A100'],
    samplingIntervalSeconds: 2,
    historyRetentionDays: 90,
    remoteHistoryEnabled: false,
    sortOrder: 1,
    authMethod: 'privateKey',
    identityFile: RACKTOP_MANAGED_IDENTITY_PATH,
    status: 'online',
    lastSeenAt: now,
  },
  {
  id: 'demo-4090', name: '4*4090', location: '计算中心 2 楼 · R5 机架', host: '10.201.37.240', port: 22, username: 'tongzh', tags: ['lab', '4090'], samplingIntervalSeconds: 2, historyRetentionDays: 90, remoteHistoryEnabled: false, sortOrder: 2, authMethod: 'sshAgent', status: 'online', lastSeenAt: now,
  },
  {
  id: 'demo-h100', name: '8*H100', location: '计算中心 1 楼 · H2 机架', host: '10.201.37.250', port: 22, username: 'tongzh', tags: ['lab', 'H100'], samplingIntervalSeconds: 2, historyRetentionDays: 90, remoteHistoryEnabled: false, sortOrder: 3, authMethod: 'sshAgent', status: 'online', lastSeenAt: now,
  },
  {
  id: 'demo-ascend', name: '昇腾训练节点', location: '智算中心 · N3 机架', host: '10.201.37.260', port: 22, username: 'tongzh', tags: ['lab', 'Ascend 910B'], samplingIntervalSeconds: 2, historyRetentionDays: 90, remoteHistoryEnabled: false, sortOrder: 4, authMethod: 'sshAgent', status: 'online', lastSeenAt: now,
  },
  {
  id: 'demo-ppu', name: '真武 PPU 训练节点', location: '智算中心 · P2 机架', host: '10.201.37.270', port: 22, username: 'tongzh', tags: ['lab', 'PPU'], samplingIntervalSeconds: 2, historyRetentionDays: 90, remoteHistoryEnabled: false, sortOrder: 5, authMethod: 'sshAgent', status: 'online', lastSeenAt: now,
  },
]

const defaultSettings: AppSettings = {
  defaultSamplingIntervalSeconds: 2,
  backgroundSamplingIntervalSeconds: 15,
  processIntervalSeconds: 5,
  realtimeWindowMinutes: 30,
  historyEnabled: true,
  historyRetentionDays: 90,
  idleGpuThreshold: 10,
  idleMemoryThresholdMb: 40960,
  idleDurationMinutes: 10,
  idleNotificationsEnabled: true,
  systemMemoryThresholdPercent: 90,
  temperatureThresholdCelsius: 85,
  currentUserAccent: '#0a84ff',
  theme: 'system',
  fontSize: 'standard',
  maxCardsPerRow: 3,
  menuBarMode: 'compact',
  reduceMotion: false,
  showAddServerGuide: true,
}

const demoSnapshot: Snapshot = {
  serverId: 'demo-233',
  hostname: 'gpu-server-233',
  username: 'tongzh',
  osId: 'ubuntu',
  osName: 'Ubuntu Linux',
  timestamp: now,
  status: 'online',
  system: {
    cpuModel: 'Intel Xeon Gold 6430',
    cpuUtilization: 13.8,
    currentUserCpuUtilization: 5.2,
    currentUserMemoryUsedBytes: 12 * 1024 ** 3,
    load1: 0.06,
    load5: 0.11,
    load15: 0.09,
    memoryUsedBytes: 12_693_184_512,
    memoryTotalBytes: 132_553_027_584,
    swapUsedBytes: 0,
    swapTotalBytes: 0,
    cpuPhysicalCores: 16,
    cpuLogicalCores: 32,
    cpuFrequencyMhz: 2800,
    cpuMaxFrequencyMhz: 3500,
    cpuUserPercent: 8.7,
    cpuSystemPercent: 3.1,
    cpuIoWaitPercent: 1.4,
    cpuStealPercent: 0,
    cpuTemperatureCelsius: 52,
    memoryAvailableBytes: 116_266_106_880,
    memoryCacheBytes: 18_790_481_920,
  },
  gpus: [
    { index: 0, uuid: 'GPU-9e1c', name: 'NVIDIA GeForce RTX 4090 D', utilization: 78, memoryUtilization: 64, memoryUsedMb: 18435, memoryTotalMb: 24564, temperatureCelsius: 68, powerWatts: 318.4, powerLimitWatts: 425, smClockMhz: 2520, memoryClockMhz: 10501, performanceState: 'P2', fanSpeedPercent: 62, throttleReason: '正常' },
    { index: 1, uuid: 'GPU-d3f2', name: 'NVIDIA GeForce RTX 4090 D', utilization: 0, memoryUtilization: 0, memoryUsedMb: 15, memoryTotalMb: 24564, temperatureCelsius: 45, powerWatts: 18.81, powerLimitWatts: 425, smClockMhz: 210, memoryClockMhz: 405, performanceState: 'P8', fanSpeedPercent: 28, throttleReason: '空闲' },
  ],
  disks: [
    { mountPoint: '/', usedBytes: 386 * 1024 ** 3, totalBytes: 1024 * 1024 ** 3, availableBytes: 638 * 1024 ** 3, currentUserUsedBytes: 82 * 1024 ** 3 },
  ],
  processes: [
    { gpuUuid: 'GPU-9e1c', gpuIndex: 0, pid: 42861, parentPid: 1, username: 'tongzh', command: 'python train.py --config configs/llama3-8b.yaml --devices 0', memoryUsedMb: 18432, smUtilization: 76, cpuPercent: 18.2, elapsed: '01:42:18', isCurrentUser: true, isGroupLeader: true },
  ],
  cpuProcesses: [],
  processesSampled: true,
  nvidiaSmi: 'available',
}

const a100Snapshot: Snapshot = {
  serverId: 'demo-132',
  hostname: 'ubuntu-R8428-A12',
  username: 'tongzh',
  osId: 'ubuntu',
  osName: 'Ubuntu 22.04 LTS',
  timestamp: now,
  status: 'online',
  system: {
    cpuModel: 'AMD EPYC 9654 96-Core Processor',
    cpuUtilization: 1.8,
    currentUserCpuUtilization: 2.9,
    currentUserMemoryUsedBytes: 8 * 1024 ** 3,
    load1: 2.27,
    load5: 2.06,
    load15: 1.98,
    memoryUsedBytes: 32_547_074_048,
    memoryTotalBytes: 270_270_775_296,
    swapUsedBytes: 92_151_808,
    swapTotalBytes: 8_589_930_496,
    cpuPhysicalCores: 96,
    cpuLogicalCores: 192,
    cpuFrequencyMhz: 2400,
    cpuMaxFrequencyMhz: 3700,
    cpuUserPercent: 0.8,
    cpuSystemPercent: 0.5,
    cpuIoWaitPercent: 0.3,
    cpuStealPercent: 0,
    cpuTemperatureCelsius: 47,
    memoryAvailableBytes: 231_928_233_984,
    memoryCacheBytes: 74_518_691_840,
  },
  gpus: [
    { index: 0, uuid: 'GPU-f689', name: 'NVIDIA A100-PCIE-40GB', utilization: 100, memoryUtilization: 81, memoryUsedMb: 37705, memoryTotalMb: 40960, temperatureCelsius: 67, powerWatts: 252.58, powerLimitWatts: 300, smClockMhz: 1410, memoryClockMhz: 1215, performanceState: 'P0', throttleReason: '正常', eccErrors: 0 },
    { index: 1, uuid: 'GPU-4b25', name: 'NVIDIA A100-PCIE-40GB', utilization: 0, memoryUtilization: 0, memoryUsedMb: 11943, memoryTotalMb: 40960, temperatureCelsius: 35, powerWatts: 40.83, powerLimitWatts: 300, smClockMhz: 765, memoryClockMhz: 1215, performanceState: 'P2', throttleReason: '应用时钟', eccErrors: 0 },
    { index: 2, uuid: 'GPU-86d3', name: 'NVIDIA A100-PCIE-40GB', utilization: 0, memoryUtilization: 0, memoryUsedMb: 14, memoryTotalMb: 40960, temperatureCelsius: 34, powerWatts: 34.92, powerLimitWatts: 300, smClockMhz: 210, memoryClockMhz: 1215, performanceState: 'P8', throttleReason: '空闲', eccErrors: 0 },
  ],
  disks: [
    { mountPoint: '/', usedBytes: 428 * 1024 ** 3, totalBytes: 2 * 1024 ** 4, availableBytes: 1620 * 1024 ** 3, currentUserUsedBytes: 64 * 1024 ** 3 },
    { mountPoint: '/data', usedBytes: 3.4 * 1024 ** 4, totalBytes: 8 * 1024 ** 4, availableBytes: 4.6 * 1024 ** 4, currentUserUsedBytes: 620 * 1024 ** 3 },
  ],
  processes: [
    { gpuUuid: 'GPU-f689', gpuIndex: 0, pid: 2146705, parentPid: 1, username: 'zxy', command: 'VLLM::EngineCore', memoryUsedMb: 37682, smUtilization: 99, cpuPercent: 27, elapsed: '13:15:10', isCurrentUser: false, isGroupLeader: true },
    { gpuUuid: 'GPU-4b25', gpuIndex: 1, pid: 1542739, parentPid: 1, username: 'qjz', command: 'VLLM::EngineCore', memoryUsedMb: 11920, smUtilization: null, cpuPercent: 5, elapsed: '3-03:49:20', isCurrentUser: false, isGroupLeader: true },
  ],
  cpuProcesses: [
    { pid: 2146812, parentPid: 2146705, username: 'zxy', command: 'python vllm-worker.py', cpuPercent: 18.4, memoryPercent: 2.1, memoryUsedBytes: 5_675_417_600, elapsed: '13:14:58', isCurrentUser: false, isGroupLeader: false },
    { pid: 1542810, parentPid: 1542739, username: 'qjz', command: 'python tokenizer-worker.py', cpuPercent: 4.2, memoryPercent: 0.8, memoryUsedBytes: 2_162_166_784, elapsed: '3-03:48:59', isCurrentUser: false, isGroupLeader: false },
  ],
  processesSampled: true,
  nvidiaSmi: 'available',
}

const ascendSnapshot: Snapshot = {
  ...demoSnapshot,
  serverId: 'demo-ascend',
  hostname: 'ascend-910b-node',
  acceleratorVendor: 'ascend',
  system: { ...demoSnapshot.system, cpuModel: 'Kunpeng 920', cpuUtilization: 21.6, currentUserCpuUtilization: 12.4 },
  gpus: [
    { index: 0, uuid: 'NPU-0-0', name: 'Ascend 910B', utilization: 72, memoryUtilization: 58, memoryUsedMb: 37_980, memoryTotalMb: 65_536, temperatureCelsius: 61, powerWatts: 286, healthStatus: 'OK', busId: '0000:C1:00.0', chipId: '0', hugepagesUsage: '0 / 0' },
    { index: 1, uuid: 'NPU-1-0', name: 'Ascend 910B', utilization: 0, memoryUtilization: 0, memoryUsedMb: 24, memoryTotalMb: 65_536, temperatureCelsius: 42, powerWatts: 46, healthStatus: 'OK', busId: '0000:C2:00.0', chipId: '0', hugepagesUsage: '0 / 0' },
  ],
  processes: [
    { gpuUuid: 'NPU-0-0', gpuIndex: 0, pid: 31284, parentPid: 1, username: 'tongzh', command: 'python train.py --device npu:0', memoryUsedMb: 37_888, smUtilization: null, cpuPercent: 24.1, elapsed: '00:48:12', isCurrentUser: true, isGroupLeader: true },
  ],
}

const ppuSnapshot: Snapshot = {
  ...demoSnapshot,
  serverId: 'demo-ppu',
  hostname: 'ppu-training-node',
  acceleratorVendor: 'ppu',
  system: { ...demoSnapshot.system, cpuModel: 'Hygon C86 7390', cpuUtilization: 18.2, currentUserCpuUtilization: 9.6 },
  gpus: [
    { index: 0, uuid: 'PPU-a16f', name: 'Zhenwu PPU', utilization: 84, memoryUtilization: 68, memoryUsedMb: 44_564, memoryTotalMb: 65_536, temperatureCelsius: 64, powerWatts: 292 },
    { index: 1, uuid: 'PPU-b27e', name: 'Zhenwu PPU', utilization: 0, memoryUtilization: 0, memoryUsedMb: 32, memoryTotalMb: 65_536, temperatureCelsius: 43, powerWatts: 51 },
  ],
  processes: [
    { gpuUuid: 'PPU-a16f', gpuIndex: 0, pid: 28640, parentPid: 1, username: 'tongzh', command: 'python train.py --devices 0', memoryUsedMb: 44_512, smUtilization: null, cpuPercent: 21.8, elapsed: '01:12:36', isCurrentUser: true, isGroupLeader: true },
  ],
}

function browserSnapshotFor(serverId: string): Snapshot {
  const source = serverId === 'demo-132' ? a100Snapshot
    : serverId === 'demo-ascend' ? ascendSnapshot
    : serverId === 'demo-ppu' ? ppuSnapshot : demoSnapshot
  // Browser-only demo data: enough rows to exercise multiple batches and a partial last batch.
  return {
    ...source,
    serverId,
    processes: Array.from({ length: 37 }, (_, index) => ({
      ...source.processes[0],
      pid: 50000 + index,
      parentPid: 1,
      command: `python preview_gpu_task_${index + 1}.py`,
      memoryUsedMb: 256 + index * 8,
      isGroupLeader: true,
    })),
    cpuProcesses: Array.from({ length: 43 }, (_, index) => ({
      pid: 60000 + index,
      parentPid: 1,
      username: source.username,
      command: `python preview_cpu_task_${index + 1}.py`,
      cpuPercent: 0.5 + index / 10,
      memoryPercent: 0.5,
      memoryUsedBytes: (1024 + index * 8) * 1024 ** 2,
      elapsed: '00:12:34',
      isCurrentUser: true,
      isGroupLeader: true,
    })),
  }
}

let browserServers = [...demoServers]
let browserServerNotificationSettings = new Map<string, ServerNotificationSettings>()
let browserSettings = { ...defaultSettings }
let browserReservations: IdleReservation[] = []
let browserProjects: Project[] = [
  {
    id: 'demo-project-waterflower', name: '水仙花数', kind: 'project', sourceServerId: 'demo-233', sourcePath: '~/projects/narcissistic-number',
    sourceExists: true, sourceIsDirectory: true, sourceSizeBytes: 48 * 1024, sourceFileCount: 5, sourceModifiedAt: now - 420,
    datasetIds: ['demo-dataset-apps'], modelIds: [],
    targets: [
      { serverId: 'demo-132', path: '~/projects/narcissistic-number', status: 'found', exists: true, isDirectory: true, sizeBytes: 42 * 1024, fileCount: 4, modifiedAt: now - 3_600, lastCheckedAt: now - 30, lastSyncedAt: now - 86_400, syncedSourceSizeBytes: 40 * 1024, syncedSourceFileCount: 4, syncedSourceModifiedAt: now - 86_800, syncedTargetSizeBytes: 40 * 1024, syncedTargetFileCount: 4, syncedTargetModifiedAt: now - 86_800 },
      { serverId: 'demo-4090', path: '~/projects/narcissistic-number', status: 'synced', exists: true, isDirectory: true, sizeBytes: 48 * 1024, fileCount: 5, modifiedAt: now - 420, lastCheckedAt: now - 25, lastSyncedAt: now - 360, syncedSourceSizeBytes: 48 * 1024, syncedSourceFileCount: 5, syncedSourceModifiedAt: now - 420, syncedTargetSizeBytes: 48 * 1024, syncedTargetFileCount: 5, syncedTargetModifiedAt: now - 420 },
      { serverId: 'demo-h100', path: '~/workspace/narcissistic-number', status: 'missing', exists: false, isDirectory: false, sizeBytes: 0, fileCount: 0, modifiedAt: null, lastCheckedAt: now - 20 },
      { serverId: 'demo-ascend', path: '~/projects/narcissistic-number', status: 'synced', exists: true, isDirectory: true, sizeBytes: 48 * 1024, fileCount: 5, modifiedAt: now - 420, lastCheckedAt: now - 15, lastSyncedAt: now - 300, syncedSourceSizeBytes: 48 * 1024, syncedSourceFileCount: 5, syncedSourceModifiedAt: now - 420, syncedTargetSizeBytes: 48 * 1024, syncedTargetFileCount: 5, syncedTargetModifiedAt: now - 420 },
    ],
    createdAt: now - 172_800, updatedAt: now - 30, lastSyncAt: now - 86_400, status: 'unknown', lastError: null,
  },
  {
    id: 'demo-project-training', name: 'Llama 微调', kind: 'project', sourceServerId: 'demo-132', sourcePath: '~/projects/llama-finetune',
    sourceExists: true, sourceIsDirectory: true, sourceSizeBytes: 286 * 1024 ** 2, sourceFileCount: 318, sourceModifiedAt: now - 120,
    datasetIds: ['demo-dataset-apps'], modelIds: ['demo-model-llama'],
    targets: [
      { serverId: 'demo-233', path: '~/projects/llama-finetune', status: 'conflict', exists: true, isDirectory: true, sizeBytes: 282 * 1024 ** 2, fileCount: 320, modifiedAt: now - 60, lastCheckedAt: now - 20, lastSyncedAt: now - 7_200, syncedSourceSizeBytes: 282 * 1024 ** 2, syncedSourceFileCount: 318, syncedSourceModifiedAt: now - 7_300, syncedTargetSizeBytes: 282 * 1024 ** 2, syncedTargetFileCount: 318, syncedTargetModifiedAt: now - 7_300, error: '目标内容已在上次同步后修改' },
    ],
    createdAt: now - 604_800, updatedAt: now - 20, lastSyncAt: now - 7_200, status: 'error', lastError: '目标内容已修改',
  },
  {
    id: 'demo-dataset-apps', name: 'APPS_hf', kind: 'dataset', sourceServerId: 'demo-233', sourcePath: '~/datasets/APPS_hf',
    sourceExists: true, sourceIsDirectory: true, sourceSizeBytes: 8.6 * 1024 ** 3, sourceFileCount: 12_480, sourceModifiedAt: now - 3_600,
    datasetIds: [], modelIds: [],
    targets: [
      { serverId: 'demo-132', path: '~/datasets/APPS_hf', status: 'synced', exists: true, isDirectory: true, sizeBytes: 8.6 * 1024 ** 3, fileCount: 12_480, modifiedAt: now - 3_600, lastCheckedAt: now - 20, lastSyncedAt: now - 3_000, syncedSourceSizeBytes: 8.6 * 1024 ** 3, syncedSourceFileCount: 12_480, syncedSourceModifiedAt: now - 3_600, syncedTargetSizeBytes: 8.6 * 1024 ** 3, syncedTargetFileCount: 12_480, syncedTargetModifiedAt: now - 3_600 },
      { serverId: 'demo-4090', path: '~/datasets/APPS_hf', status: 'found', exists: true, isDirectory: true, sizeBytes: 8.4 * 1024 ** 3, fileCount: 12_102, modifiedAt: now - 86_400, lastCheckedAt: now - 20 },
      { serverId: 'demo-h100', path: '~/datasets/APPS_hf', status: 'missing', exists: false, isDirectory: false, sizeBytes: 0, fileCount: 0, modifiedAt: null, lastCheckedAt: now - 20 },
      { serverId: 'demo-ascend', path: '~/datasets/APPS_hf', status: 'synced', exists: true, isDirectory: true, sizeBytes: 8.6 * 1024 ** 3, fileCount: 12_480, modifiedAt: now - 3_600, lastCheckedAt: now - 15, lastSyncedAt: now - 300, syncedSourceSizeBytes: 8.6 * 1024 ** 3, syncedSourceFileCount: 12_480, syncedSourceModifiedAt: now - 3_600, syncedTargetSizeBytes: 8.6 * 1024 ** 3, syncedTargetFileCount: 12_480, syncedTargetModifiedAt: now - 3_600 },
    ],
    createdAt: now - 1_209_600, updatedAt: now - 20, lastSyncAt: now - 3_000, status: 'synced', lastError: null,
  },
  {
    id: 'demo-model-llama', name: 'Llama-3-8B', kind: 'model', sourceServerId: 'demo-132', sourcePath: '~/models/Llama-3-8B',
    sourceExists: true, sourceIsDirectory: true, sourceSizeBytes: 15.2 * 1024 ** 3, sourceFileCount: 18, sourceModifiedAt: now - 1_800,
    datasetIds: [], modelIds: [],
    targets: [
      { serverId: 'demo-233', path: '~/models/Llama-3-8B', status: 'synced', exists: true, isDirectory: true, sizeBytes: 15.2 * 1024 ** 3, fileCount: 18, modifiedAt: now - 1_800, lastCheckedAt: now - 40, lastSyncedAt: now - 1_200, syncedSourceSizeBytes: 15.2 * 1024 ** 3, syncedSourceFileCount: 18, syncedSourceModifiedAt: now - 1_800, syncedTargetSizeBytes: 15.2 * 1024 ** 3, syncedTargetFileCount: 18, syncedTargetModifiedAt: now - 1_800 },
      { serverId: 'demo-h100', path: '~/models/Llama-3-8B', status: 'missing', exists: false, isDirectory: false, sizeBytes: 0, fileCount: 0, modifiedAt: null, lastCheckedAt: now - 35 },
    ],
    createdAt: now - 86_400, updatedAt: now - 35, lastSyncAt: now - 1_200, status: 'unknown', lastError: null,
  },
]
const browserProjectSyncProgress: ProjectSyncProgress[] = [{ projectId: 'demo-project-waterflower', targetServerId: 'demo-h100', transferredBytes: 31 * 1024, resumedBytes: 12 * 1024, totalBytes: 48 * 1024, startedAt: now - 12, state: 'transferring' }]
let browserAgentApiConfig: AgentApiConfig = {
  enabled: true,
  bindHost: '127.0.0.1',
  port: 17820,
  requireAuth: true,
  allowWriteTools: true,
  authToken: 'rtk_demo_sandbox_token_preview',
}
let browserGpuAllocations: ProjectGpuAllocation[] = [
  {
    id: 'demo-alloc-1',
    projectId: 'demo-project-training',
    serverId: 'demo-233',
    gpuIndex: 0,
    gpuUuid: 'GPU-9e1c',
    gpuName: 'NVIDIA GeForce RTX 4090 D',
    mode: 'exclusive',
    status: 'active',
    priority: 120,
    assignedBy: 'user',
    note: 'Llama-3 8B 主训练卡',
    createdAt: now - 7_200,
    updatedAt: now - 600,
  },
  {
    id: 'demo-alloc-2',
    projectId: 'demo-project-training',
    serverId: 'demo-132',
    gpuIndex: 2,
    gpuUuid: 'GPU-86d3',
    gpuName: 'NVIDIA A100-PCIE-40GB',
    mode: 'exclusive',
    status: 'active',
    priority: 100,
    assignedBy: 'agent:mcp',
    note: '自动评估与消融实验',
    createdAt: now - 3_600,
    updatedAt: now - 300,
  },
  {
    id: 'demo-alloc-3',
    projectId: 'demo-project-waterflower',
    serverId: 'demo-233',
    gpuIndex: 1,
    gpuUuid: 'GPU-d3f2',
    gpuName: 'NVIDIA GeForce RTX 4090 D',
    mode: 'shared',
    status: 'active',
    priority: 80,
    assignedBy: 'ai:DeepSeek-R1',
    note: '轻量实验队列复用卡',
    createdAt: now - 1_800,
    updatedAt: now - 120,
  },
]
let browserRunnerConfig: ExperimentRunnerConfig = {
  enabled: true,
  pollIntervalSeconds: 8,
  scanIntervalSeconds: 15,
  maxConcurrentRuns: 2,
  autoEscalateToAi: true,
  defaultAiProviderId: 'demo-ai-deepseek',
}
let browserScanSources: ExperimentScanSource[] = [
  {
    id: 'demo-source-1',
    name: 'Llama 微调实验脚本库',
    projectId: 'demo-project-training',
    sourceType: 'remote_ssh',
    serverId: 'demo-132',
    path: '~/projects/llama-finetune/experiments',
    pattern: 'racktop-experiments.json,exp_*.sh,run_*.sh',
    executionTarget: 'ssh',
    defaultGpuCount: 1,
    useProjectAllocations: true,
    aiOnFailure: true,
    enabled: true,
    lastScannedAt: now - 45,
    lastError: null,
    createdAt: now - 14_400,
    updatedAt: now - 45,
  },
]
let browserExperimentJobs: ExperimentJob[] = [
  {
    id: 'demo-exp-1',
    projectId: 'demo-project-training',
    sourceId: 'demo-source-1',
    sourceKey: 'exp_01_baseline.sh',
    name: 'Baseline LoRA r=16',
    scriptPath: '~/projects/llama-finetune/experiments/exp_01_baseline.sh',
    workingDirectory: '~/projects/llama-finetune',
    command: 'sh experiments/exp_01_baseline.sh',
    env: {},
    executionTarget: 'ssh',
    serverId: 'demo-233',
    gpuIndices: [0],
    gpuCount: 1,
    useProjectAllocations: true,
    priority: 120,
    dependsOn: [],
    status: 'running',
    retryCount: 0,
    maxRetries: 1,
    aiOnFailure: true,
    aiProviderId: 'demo-ai-deepseek',
    aiDiagnosis: null,
    aiTaskId: null,
    runId: 'exp-demo-01',
    pid: 42861,
    logPath: '~/.racktop/runs/exp-demo-01/output.log',
    lastLogExcerpt: 'epoch 2/3 | step 1840 | loss 0.8421 | throughput 42.3 tok/s',
    exitCode: null,
    errorMessage: null,
    createdAt: now - 5_400,
    updatedAt: now - 20,
    startedAt: now - 5_100,
    finishedAt: null,
  },
  {
    id: 'demo-exp-2',
    projectId: 'demo-project-training',
    sourceId: 'demo-source-1',
    sourceKey: 'exp_02_lr_sweep.sh',
    name: 'LR Sweep 2e-4 (待接力)',
    scriptPath: '~/projects/llama-finetune/experiments/exp_02_lr_sweep.sh',
    workingDirectory: '~/projects/llama-finetune',
    command: 'sh experiments/exp_02_lr_sweep.sh',
    env: {},
    executionTarget: 'ssh',
    serverId: 'demo-132',
    gpuIndices: [2],
    gpuCount: 1,
    useProjectAllocations: true,
    priority: 100,
    dependsOn: ['exp_01_baseline.sh'],
    status: 'queued',
    retryCount: 0,
    maxRetries: 1,
    aiOnFailure: true,
    aiProviderId: 'demo-ai-deepseek',
    aiDiagnosis: null,
    aiTaskId: null,
    runId: null,
    pid: null,
    logPath: null,
    lastLogExcerpt: null,
    exitCode: null,
    errorMessage: null,
    createdAt: now - 4_800,
    updatedAt: now - 4_800,
    startedAt: null,
    finishedAt: null,
  },
  {
    id: 'demo-exp-3',
    projectId: 'demo-project-training',
    sourceId: 'demo-source-1',
    sourceKey: 'exp_03_batch64_oom.sh',
    name: 'Batch=64 全量微调 (已唤起 AI)',
    scriptPath: '~/projects/llama-finetune/experiments/exp_03_batch64_oom.sh',
    workingDirectory: '~/projects/llama-finetune',
    command: 'python train.py --batch-size 64 --bf16',
    env: {},
    executionTarget: 'ssh',
    serverId: 'demo-233',
    gpuIndices: [1],
    gpuCount: 1,
    useProjectAllocations: true,
    priority: 90,
    dependsOn: [],
    status: 'needs_ai',
    retryCount: 1,
    maxRetries: 1,
    aiOnFailure: true,
    aiProviderId: 'demo-ai-deepseek',
    aiDiagnosis: '日志显示 CUDA out of memory（24GB 4090D 显存不足以容纳 batch=64）。建议改用已分配的 A100-40GB（demo-132 · GPU 2）或将 batch_size 降至 16 并开启 gradient_accumulation_steps=4。',
    aiTaskId: 'demo-ai-task-1',
    runId: 'exp-demo-03',
    pid: null,
    logPath: '~/.racktop/runs/exp-demo-03/output.log',
    lastLogExcerpt: 'torch.cuda.OutOfMemoryError: CUDA out of memory. Tried to allocate 2.40 GiB (GPU 1; 23.99 GiB total capacity)',
    exitCode: 1,
    errorMessage: '实验退出码非零（exit_code=1）',
    createdAt: now - 2_400,
    updatedAt: now - 300,
    startedAt: now - 2_100,
    finishedAt: now - 320,
  },
]
let browserAiProviders: AiProviderConfig[] = [
  {
    id: 'demo-ai-deepseek',
    name: 'DeepSeek-R1 / Chat',
    protocol: 'openai_compatible',
    baseUrl: 'https://api.deepseek.com/v1',
    model: 'deepseek-chat',
    apiKeyEnvVar: 'DEEPSEEK_API_KEY',
    hasApiKey: true,
    apiKeyPreview: 'sk-d••••9f2a',
    temperature: 0.2,
    maxTokens: 2048,
    timeoutSeconds: 60,
    systemPrompt: null,
    isDefault: true,
    enabled: true,
    allowToolExecution: true,
    createdAt: now - 86_400,
    updatedAt: now - 3_600,
  },
]
let browserAiTasks: AiTaskRecord[] = [
  {
    id: 'demo-ai-task-1',
    providerId: 'demo-ai-deepseek',
    providerName: 'DeepSeek-R1 / Chat',
    model: 'deepseek-chat',
    trigger: 'experiment_failure',
    executionMode: 'execute',
    prompt: '诊断实验 exp_03_batch64_oom.sh 失败原因并检查可用高显存 GPU',
    contextSummary: null,
    projectId: 'demo-project-training',
    experimentId: 'demo-exp-3',
    status: 'completed',
    responseText: '已读取实验日志并检查空闲算力：原卡 4090D (24GB) 发生 OOM；检测到项目已分配 a100-server-132 的 GPU 2（40GB 显存空闲），建议迁移至该卡或降低 batch_size。',
    toolCalls: [
      { id: 'tc-1', toolName: 'racktop_get_experiment_logs', arguments: { jobId: 'demo-exp-3' }, result: { logs: 'CUDA out of memory' }, ok: true, executed: true, durationMs: 42 },
      { id: 'tc-2', toolName: 'racktop_list_gpu_allocations', arguments: { projectId: 'demo-project-training' }, result: [{ serverId: 'demo-132', gpuIndex: 2 }], ok: true, executed: true, durationMs: 12 },
    ],
    error: null,
    createdAt: now - 315,
    finishedAt: now - 305,
  },
]
let browserRelayChannels: RelayChannelConfig[] = [
  {
    id: 'demo-relay-github',
    name: '私有 GitHub 遥测中继（移动端同步）',
    provider: 'github_repo',
    enabled: true,
    autoFallbackOnSshError: true,
    pollIntervalSeconds: 60,
    staleAfterSeconds: 240,
    repoOwner: 'your-username',
    repoName: 'racktop-telemetry-private',
    branch: 'racktop-telemetry',
    pathPrefix: 'snapshots',
    gistId: null,
    endpointUrl: null,
    tokenEnvVar: 'RACKTOP_RELAY_TOKEN',
    hasToken: true,
    tokenPreview: 'ghp_••••81c3',
    serverMappings: [
      { serverId: 'demo-233', serverKey: 'gpu-server-233' },
      { serverId: 'demo-132', serverKey: 'a100-server-132' },
    ],
    lastSyncAt: now - 35,
    lastError: null,
    createdAt: now - 43_200,
    updatedAt: now - 35,
  },
]
const browserDemoTools: AgentToolDefinition[] = [
  { name: 'racktop_get_cluster_overview', description: '获取服务器、GPU、项目、显卡分配、实验队列与 AI 提供方的总览。', inputSchema: { type: 'object', properties: {} }, mutating: false, category: 'cluster' },
  { name: 'racktop_list_idle_gpus', description: '查询所有服务器空闲显卡及项目归属标记。', inputSchema: { type: 'object', properties: { minFreeMemoryGb: { type: 'number' } } }, mutating: false, category: 'cluster' },
  { name: 'racktop_list_gpu_allocations', description: '按项目或服务器查询精确到显卡号的显卡分配。', inputSchema: { type: 'object', properties: { projectId: { type: 'string' }, serverId: { type: 'string' } } }, mutating: false, category: 'allocations' },
  { name: 'racktop_create_gpu_allocation', description: '将指定服务器的指定 GPU 编号分配给项目（支持独占/共享）。', inputSchema: { type: 'object', properties: { projectId: { type: 'string' }, serverId: { type: 'string' }, gpuIndex: { type: 'integer' } }, required: ['projectId', 'serverId', 'gpuIndex'] }, mutating: true, category: 'allocations' },
  { name: 'racktop_update_gpu_allocation', description: '动态修改现有显卡分配的服务器、卡号、模式、状态或优先级。', inputSchema: { type: 'object', properties: { id: { type: 'string' } }, required: ['id'] }, mutating: true, category: 'allocations' },
  { name: 'racktop_delete_gpu_allocation', description: '释放并删除一条项目显卡分配记录。', inputSchema: { type: 'object', properties: { id: { type: 'string' } }, required: ['id'] }, mutating: true, category: 'allocations' },
  { name: 'racktop_scan_experiment_scripts', description: '扫描本地或远端实验目录/清单并自动入队新实验。', inputSchema: { type: 'object', properties: { sourceId: { type: 'string' } } }, mutating: true, category: 'experiments' },
  { name: 'racktop_control_experiment_runner', description: '启停自动实验调度器或立即触发一次扫描与无缝调度。', inputSchema: { type: 'object', properties: { action: { type: 'string' } }, required: ['action'] }, mutating: true, category: 'experiments' },
  { name: 'racktop_dispatch_ai_task', description: '调用已接入的 AI API 理解管理意图并自动执行集群/实验操作。', inputSchema: { type: 'object', properties: { prompt: { type: 'string' } }, required: ['prompt'] }, mutating: true, category: 'ai' },
  { name: 'racktop_sync_relay_channel', description: '在 SSH 不可达时通过私有 GitHub 仓库 / Gist / HTTPS 中继拉取最新服务器快照。', inputSchema: { type: 'object', properties: { channelId: { type: 'string' } }, required: ['channelId'] }, mutating: true, category: 'relay' },
  { name: 'racktop_get_agent_usage_summary', description: '汇总多账号 Codex 与 Antigravity 的剩余额度、5h/7d 窗口与 Token/费用统计。', inputSchema: { type: 'object', properties: {} }, mutating: false, category: 'agents' },
  { name: 'racktop_run_agent_dialogue', description: '启动总 Agent 拆解子 Agent 或 Codex ⇄ Antigravity 跨模型多轮互相对话。', inputSchema: { type: 'object', properties: { goal: { type: 'string' }, mode: { type: 'string' } }, required: ['goal'] }, mutating: true, category: 'agents' },
]
let browserAgentAccounts: AgentAccountConfig[] = [
  {
    id: 'demo-codex-personal',
    name: 'Codex 个人订阅 (CLI)',
    vendor: 'codex',
    authMode: 'local_cli',
    protocol: 'openai_compatible',
    baseUrl: 'https://api.openai.com/v1',
    model: 'gpt-5.4-codex',
    usageSource: 'local_session_dir',
    sessionDir: '~/.codex/sessions',
    usageApiUrl: null,
    apiKeyEnvVar: 'OPENAI_API_KEY',
    hasApiKey: true,
    apiKeyPreview: 'sk-c••••a81e',
    capabilityTags: ['coding', 'scripts', 'debugging'],
    priority: 100,
    monthlyBudgetUsd: 0,
    windowTokenLimit: 0,
    enabled: true,
    sessionUsedPercent: 72,
    weeklyUsedPercent: 44,
    remainingPercent: 28,
    sessionResetAt: now + 7_200,
    weeklyResetAt: now + 240_000,
    inputTokens: 482_000,
    outputTokens: 96_500,
    cachedTokens: 120_000,
    estimatedCostUsd: 2.02,
    modelQuotas: [],
    healthStatus: 'healthy',
    lastSyncedAt: now - 45,
    lastError: null,
    createdAt: now - 86_400,
    updatedAt: now - 45,
  },
  {
    id: 'demo-codex-team',
    name: 'Codex 团队 API (备用高额)',
    vendor: 'codex',
    authMode: 'api_key',
    protocol: 'openai_compatible',
    baseUrl: 'https://api.openai.com/v1',
    model: 'gpt-5.4-codex',
    usageSource: 'usage_api',
    sessionDir: null,
    usageApiUrl: 'https://api.openai.com/v1/organization/usage/completions',
    apiKeyEnvVar: 'CODEX_TEAM_API_KEY',
    hasApiKey: true,
    apiKeyPreview: 'sk-t••••994c',
    capabilityTags: ['coding', 'orchestration', 'batch'],
    priority: 115,
    monthlyBudgetUsd: 200,
    windowTokenLimit: 0,
    enabled: true,
    sessionUsedPercent: 14,
    weeklyUsedPercent: 11,
    remainingPercent: 86,
    sessionResetAt: now + 14_400,
    weeklyResetAt: now + 420_000,
    inputTokens: 145_000,
    outputTokens: 32_000,
    cachedTokens: 28_000,
    estimatedCostUsd: 0.66,
    modelQuotas: [],
    healthStatus: 'healthy',
    lastSyncedAt: now - 30,
    lastError: null,
    createdAt: now - 86_400,
    updatedAt: now - 30,
  },
  {
    id: 'demo-agy-main',
    name: 'Antigravity 主账号 (OAuth)',
    vendor: 'antigravity',
    authMode: 'oauth_profile',
    protocol: 'gemini',
    baseUrl: 'https://generativelanguage.googleapis.com/v1beta',
    model: 'gemini-3-pro',
    usageSource: 'local_session_dir',
    sessionDir: '~/.gemini/antigravity/usage',
    usageApiUrl: null,
    apiKeyEnvVar: 'GEMINI_API_KEY',
    hasApiKey: true,
    apiKeyPreview: 'AIza••••72d1',
    capabilityTags: ['planning', 'architecture', 'review', 'orchestration'],
    priority: 120,
    monthlyBudgetUsd: 0,
    windowTokenLimit: 0,
    enabled: true,
    sessionUsedPercent: 12,
    weeklyUsedPercent: 18,
    remainingPercent: 88,
    sessionResetAt: now + 10_800,
    weeklyResetAt: now + 300_000,
    inputTokens: 310_000,
    outputTokens: 78_000,
    cachedTokens: 85_000,
    estimatedCostUsd: 1.09,
    modelQuotas: [
      { model: 'Gemini 3 Pro', remainingFraction: 0.88, usedPercent: 12, resetAt: now + 10_800 },
      { model: 'Claude 4.5 Sonnet', remainingFraction: 0.74, usedPercent: 26, resetAt: now + 10_800 },
    ],
    healthStatus: 'healthy',
    lastSyncedAt: now - 25,
    lastError: null,
    createdAt: now - 86_400,
    updatedAt: now - 25,
  },
  {
    id: 'demo-agy-api',
    name: 'Antigravity 科研 API (备用)',
    vendor: 'antigravity',
    authMode: 'api_key',
    protocol: 'gemini',
    baseUrl: 'https://generativelanguage.googleapis.com/v1beta',
    model: 'gemini-2.5-flash',
    usageSource: 'metered_only',
    sessionDir: null,
    usageApiUrl: null,
    apiKeyEnvVar: 'ANTIGRAVITY_BACKUP_KEY',
    hasApiKey: true,
    apiKeyPreview: 'AIza••••53ab',
    capabilityTags: ['review', 'fast'],
    priority: 90,
    monthlyBudgetUsd: 50,
    windowTokenLimit: 0,
    enabled: true,
    sessionUsedPercent: 35,
    weeklyUsedPercent: 35,
    remainingPercent: 65,
    sessionResetAt: null,
    weeklyResetAt: null,
    inputTokens: 92_000,
    outputTokens: 21_000,
    cachedTokens: 12_000,
    estimatedCostUsd: 0.31,
    modelQuotas: [
      { model: 'Gemini 2.5 Flash', remainingFraction: 0.65, usedPercent: 35, resetAt: null },
    ],
    healthStatus: 'healthy',
    lastSyncedAt: now - 60,
    lastError: null,
    createdAt: now - 43_200,
    updatedAt: now - 60,
  },
]
let browserAgentDialogues: AgentDialogueSession[] = [
  {
    id: 'demo-dialogue-1',
    title: 'Llama 微调实验规划与脚本协同',
    mode: 'master_delegate',
    routingMode: 'auto_quota',
    masterAccountId: 'demo-agy-main',
    codexAccountId: 'demo-codex-team',
    antigravityAccountId: 'demo-agy-main',
    projectId: 'demo-project-training',
    goal: '根据当前 4090D / A100 空闲显存设计两阶段实验方案并自动生成 racktop-experiments.json',
    status: 'completed',
    turns: [
      {
        id: 'dt-1',
        round: 1,
        speakerRole: 'master',
        vendor: 'antigravity',
        accountId: 'demo-agy-main',
        accountName: 'Antigravity 主账号 (OAuth)',
        model: 'gemini-3-pro',
        routingReason: '按实时剩余额度自动选择 Antigravity 主账号 (88% 剩余)',
        taskTitle: '总 Agent 任务拆解与额度规划',
        prompt: '拆分为架构排期与脚本实现两个子任务',
        response: '已拆解为 2 个子任务：① Antigravity 负责显存与批次排期规划；② Codex 团队 API（86% 剩余，避开 28% 个人号）负责生成可执行实验清单与脚本。',
        inputTokens: 640,
        outputTokens: 240,
        estimatedCostUsd: 0.0032,
        latencyMs: 520,
        ok: true,
        error: null,
        createdAt: now - 600,
      },
      {
        id: 'dt-2',
        round: 2,
        speakerRole: 'subagent',
        vendor: 'codex',
        accountId: 'demo-codex-team',
        accountName: 'Codex 团队 API (备用高额)',
        model: 'gpt-5.4-codex',
        routingReason: '自动额度路由命中 Codex 团队 API (剩余 86% > 个人号 28%)',
        taskTitle: 'Codex 生成自动化实验脚本',
        prompt: '生成 racktop-experiments.json 与 bash 脚本',
        response: '已生成包含 dependsOn 依赖链与 CUDA_VISIBLE_DEVICES 自动注入的 racktop-experiments.json，可直接由 RackTop 扫描入队。',
        inputTokens: 820,
        outputTokens: 410,
        estimatedCostUsd: 0.0071,
        latencyMs: 690,
        ok: true,
        error: null,
        createdAt: now - 590,
      },
    ],
    finalSummary: 'Antigravity 主账号完成排期，Codex 团队 API 接力输出脚本并保留了个人订阅额度，整体方案已就绪。',
    totalTokens: 2110,
    totalCostUsd: 0.0103,
    createdAt: now - 600,
    finishedAt: now - 585,
  },
]

function buildBrowserAgentUsageSummary(): AgentUsageSummary {
  const vendors: AgentVendorUsageSummary[] = ['codex', 'antigravity'].map((vendor) => {
    const list = browserAgentAccounts.filter((a) => a.vendor === vendor)
    const enabled = list.filter((a) => a.enabled)
    const healthy = enabled.filter((a) => a.healthStatus === 'healthy' || a.healthStatus === 'low_quota')
    const sorted = [...enabled].sort((a, b) => (b.remainingPercent + b.priority * 0.15) - (a.remainingPercent + a.priority * 0.15))
    const best = sorted[0]
    return {
      vendor,
      accountCount: list.length,
      enabledCount: enabled.length,
      healthyCount: healthy.length,
      avgRemainingPercent: enabled.length ? Math.round((enabled.reduce((s, a) => s + a.remainingPercent, 0) / enabled.length) * 10) / 10 : 0,
      maxRemainingPercent: enabled.length ? Math.max(...enabled.map((a) => a.remainingPercent)) : 0,
      totalInputTokens: list.reduce((s, a) => s + a.inputTokens, 0),
      totalOutputTokens: list.reduce((s, a) => s + a.outputTokens, 0),
      totalCachedTokens: list.reduce((s, a) => s + a.cachedTokens, 0),
      totalCostUsd: Math.round(list.reduce((s, a) => s + a.estimatedCostUsd, 0) * 10000) / 10000,
      recommendedAccountId: best?.id ?? null,
      recommendedAccountName: best?.name ?? null,
    }
  })
  const bestOverall = [...browserAgentAccounts.filter((a) => a.enabled)].sort((a, b) => b.remainingPercent - a.remainingPercent)[0]
  return {
    generatedAt: Math.floor(Date.now() / 1000),
    vendors,
    accounts: [...browserAgentAccounts],
    totalTokens: browserAgentAccounts.reduce((s, a) => s + a.inputTokens + a.outputTokens, 0),
    totalCostUsd: Math.round(browserAgentAccounts.reduce((s, a) => s + a.estimatedCostUsd, 0) * 10000) / 10000,
    bestCodexAccountId: vendors.find((v) => v.vendor === 'codex')?.recommendedAccountId ?? null,
    bestAntigravityAccountId: vendors.find((v) => v.vendor === 'antigravity')?.recommendedAccountId ?? null,
    bestOverallAccountId: bestOverall?.id ?? null,
  }
}
const historyRequests = new Map<string, { expiresAt: number; request: Promise<HistoryPoint[]>; timer: ReturnType<typeof setTimeout> }>()
const MAX_HISTORY_REQUESTS = 32
const browserInteractionSummary: InteractionLogSummary = { sentBytes: 0, responseBytes: 0, storedBytes: 0, localStorageBytes: 36.3 * 1024 ** 2, failureCount: 0, servers: [] }

function rollingHistory(snapshot: Snapshot, fromTimestamp?: number): HistoryPoint[] {
  const historyNow = Math.floor(Date.now() / 1000)
  const length = fromTimestamp == null ? 121 : Math.min(8641, Math.max(2, Math.ceil((historyNow - fromTimestamp) / 30) + 1))
  return Array.from({ length }, (_, index) => {
    const phase = index / 6
    return {
      timestamp: historyNow - (length - 1 - index) * 30,
      cpuUtilization: clampPercent(Math.max(2, snapshot.system.cpuUtilization + Math.sin(phase) * 8)),
      memoryUtilization: clampPercent((snapshot.system.memoryUsedBytes / snapshot.system.memoryTotalBytes) * 100),
      swapUtilization: clampPercent(snapshot.system.swapTotalBytes ? (snapshot.system.swapUsedBytes / snapshot.system.swapTotalBytes) * 100 : 0),
      gpuUtilizations: Object.fromEntries(snapshot.gpus.map((gpu, gpuIndex) => [gpu.uuid, clampPercent(gpu.utilization + Math.sin(phase + gpuIndex) * 4)])),
      gpuMemoryUtilizations: Object.fromEntries(snapshot.gpus.map((gpu) => [gpu.uuid, gpuMemoryPercent(gpu)])),
      gpuTemperaturesCelsius: Object.fromEntries(snapshot.gpus.map((gpu) => [gpu.uuid, gpu.temperatureCelsius + Math.sin(phase + gpu.index) * 1.5])),
      gpuPowerWatts: Object.fromEntries(snapshot.gpus.map((gpu) => [gpu.uuid, Math.max(0, gpu.powerWatts + Math.sin(phase + gpu.index) * 3)])),
      gpuFanSpeedsPercent: Object.fromEntries(snapshot.gpus.map((gpu) => [gpu.uuid, gpu.fanSpeedPercent == null ? null : clampPercent(gpu.fanSpeedPercent + Math.sin(phase + gpu.index) * 4)])),
      gpuOtherUserOccupancies: Object.fromEntries(snapshot.gpus.map((gpu) => [gpu.uuid, hasOtherUserGpuWorkload(gpu, snapshot.processes)])),
    }
  })
}

export const api = {
  isStorageMaintenanceActive: async (): Promise<boolean> => isTauri ? invoke<boolean>('storage_maintenance_active') : new URLSearchParams(window.location.search).get('maintenance') === '1',
  isDesktop: isTauri,
  async listServers(): Promise<Server[]> {
    return isTauri ? invoke('list_servers') : browserServers
  },
  async listLatestSnapshots(): Promise<Snapshot[]> {
    if (isTauri) return invoke('list_latest_snapshots')
    return browserServers.map((server) => {
      const source = browserSnapshotFor(server.id)
      return { ...source, serverId: server.id }
    })
  },
  async saveServer(draft: ServerDraft): Promise<Server> {
    if (isTauri) return invoke('save_server', { draft })
    const server: Server = {
      ...draft,
      id: draft.id ?? crypto.randomUUID(),
      sortOrder: browserServers.find((item) => item.id === draft.id)?.sortOrder ?? browserServers.length,
      status: 'unknown',
      lastError: null,
      lastSeenAt: null,
    }
    browserServers = [...browserServers.filter((item) => item.id !== server.id), server]
    return server
  },
  async listServerNotificationSettings(): Promise<ServerNotificationSettings[]> {
    if (isTauri) return invoke('list_server_notification_settings')
    return browserServers.map((server) => browserServerNotificationSettings.get(server.id) ?? { serverId: server.id, mode: 'all', task: true, zombie: true, memory: true, system: true })
  },
  async saveServerNotificationSettings(settings: ServerNotificationSettings): Promise<ServerNotificationSettings> {
    if (isTauri) return invoke('save_server_notification_settings', { settings })
    browserServerNotificationSettings.set(settings.serverId, settings)
    return settings
  },
  async verifySshSetup(draft: ServerDraft): Promise<void> {
    if (isTauri) return invoke('verify_ssh_setup', { draft })
  },
  async deleteServer(serverId: string, revokeSshAccess = false): Promise<RemoteCleanupResult> {
    if (isTauri) return invoke('delete_server', { serverId, revokeSshAccess })
    browserServers = browserServers.filter((server) => server.id !== serverId)
    browserProjects = browserProjects.map((project) => {
      const sourceRemoved = project.sourceServerId === serverId
      const targets = project.targets.filter((target) => target.serverId !== serverId)
      const targetRemoved = targets.length !== project.targets.length
      if (!sourceRemoved && !targetRemoved) return project
      return {
        ...project,
        sourceExists: sourceRemoved ? false : project.sourceExists,
        status: sourceRemoved ? 'error' : 'unknown',
        lastError: sourceRemoved ? '主服务器已移除' : null,
        targets,
      }
    })
    return { remoteCleaned: true, cleanupPending: false, message: '服务器已删除' }
  },
  async retryRemoteCleanups(): Promise<RemoteCleanupSweepResult> {
    if (isTauri) return invoke('retry_remote_cleanups')
    return { cleanedNames: [], pendingNames: [], expiredNames: [] }
  },
  async reorderServers(serverIds: string[]): Promise<void> {
    if (isTauri) return invoke('reorder_servers', { serverIds })
    const order = new Map(serverIds.map((id, index) => [id, index]))
    browserServers = [...browserServers].sort((left, right) => (order.get(left.id) ?? Number.MAX_SAFE_INTEGER) - (order.get(right.id) ?? Number.MAX_SAFE_INTEGER)).map((server, index) => ({ ...server, sortOrder: index }))
  },
  async startTerminal(serverId: string, columns: number, rows: number, gpuIndex?: number, acceleratorVendor: Snapshot['acceleratorVendor'] = 'nvidia'): Promise<string> {
    if (!isTauri) throw new Error('终端仅在 RackTop 桌面 App 中可用')
    return invoke('start_terminal', { serverId, columns, rows, gpuIndex: gpuIndex ?? null, acceleratorVendor })
  },
  async writeTerminal(sessionId: string, data: string): Promise<void> {
    if (isTauri) return invoke('write_terminal', { sessionId, data })
  },
  async resizeTerminal(sessionId: string, columns: number, rows: number): Promise<void> {
    if (isTauri) return invoke('resize_terminal', { sessionId, columns, rows })
  },
  async closeTerminal(sessionId: string): Promise<void> {
    if (isTauri) return invoke('close_terminal', { sessionId })
  },
  async updateTraySummary(mode: AppSettings['menuBarMode'], reservationPending: number, processWarnings: number): Promise<void> {
    if (isTauri) return invoke('update_tray_summary', { mode, reservationPending, processWarnings })
  },
  async collectServer(serverId: string, includeProcesses = true, includeDisks = true, recordHistory = true, allowCredentialPrompt = false): Promise<Snapshot> {
    if (isTauri) return invoke('collect_server', { serverId, includeProcesses, includeDisks, recordHistory, allowCredentialPrompt })
    const server = browserServers.find((item) => item.id === serverId)
    const remoteCommand = `RACKTOP_INCLUDE_PROCESSES=${includeProcesses ? 1 : 0} RACKTOP_INCLUDE_DISKS=${includeDisks ? 1 : 0}; export LANG=C LC_ALL=C; printf '__RACKTOP_USER__\\n'; id -un; printf '__RACKTOP_HOST__\\n'; hostname; head -n 1 /proc/stat; grep -E '^(MemTotal|MemAvailable|SwapTotal|SwapFree):' /proc/meminfo; nvidia-smi --query-gpu=index,name,uuid,utilization.gpu,utilization.memory,memory.used,memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits; ps -eo user:64=,uid=,pid=,ppid=,pgid=,pcpu=,pmem=,rss=,etime=,args= --sort=-pcpu`
    const command = `ssh -o BatchMode=yes ${server?.username ?? 'user'}@${server?.host ?? 'host'} '${remoteCommand}'`
    const sentBytes = new TextEncoder().encode(command).length
    const startedAt = Date.now()
    let entry: InteractionServerSummary = browserInteractionSummary.servers.find((item) => item.serverId === serverId) ?? { serverId, serverName: server?.name ?? serverId, sentBytes: 0, responseBytes: 0, storedBytes: 0, lastStartedAt: startedAt, lastFinishedAt: null, lastCommand: command, status: 'running' }
    entry = { ...entry, serverName: server?.name ?? serverId, sentBytes: entry.sentBytes + sentBytes, lastStartedAt: startedAt, lastFinishedAt: null, lastCommand: command, status: 'running', error: null }
    browserInteractionSummary.sentBytes += sentBytes
    browserInteractionSummary.servers = [...browserInteractionSummary.servers.filter((item) => item.serverId !== serverId), entry].sort((left, right) => left.serverName.localeCompare(right.serverName, 'zh-CN'))
    await new Promise((resolve) => setTimeout(resolve, 450))
    const source = browserSnapshotFor(serverId)
    const snapshot = { ...source, serverId, timestamp: Math.floor(Date.now() / 1000), processesSampled: includeProcesses, disks: includeDisks ? source.disks : [] }
    const responseBytes = new TextEncoder().encode(JSON.stringify(snapshot)).length
    const storedBytes = recordHistory ? responseBytes : 0
    browserInteractionSummary.responseBytes += responseBytes
    browserInteractionSummary.storedBytes += storedBytes
    browserInteractionSummary.servers = browserInteractionSummary.servers.map((item) => item.serverId === serverId ? { ...item, lastFinishedAt: Date.now(), responseBytes: item.responseBytes + responseBytes, storedBytes: item.storedBytes + storedBytes, status: 'success' } : item)
    return snapshot
  },
  async collectDiskUsage(serverId: string, mounts: string[], force = false): Promise<DiskScanState> {
    if (isTauri) return invoke('collect_disk_usage', { serverId, mounts, force })
    const now = Math.floor(Date.now() / 1000)
    const previous = demoDiskScans.get(serverId)
    if (previous && (previous.running || (!force && now < previous.nextRefreshAt))) return structuredClone(previous)
    const state: DiskScanState = { serverId, queued: false, running: true, lastAttemptAt: now, nextRefreshAt: now + 86400, retryAt: null, mounts: mounts.map((mountPoint) => ({ mountPoint, status: 'pending', result: previous?.mounts.find((item) => item.mountPoint === mountPoint)?.result ?? null, collectedAt: previous?.mounts.find((item) => item.mountPoint === mountPoint)?.collectedAt ?? null })) }
    demoDiskScans.set(serverId, state)
    state.mounts.forEach((mount, index) => window.setTimeout(() => {
      mount.result = browserSnapshotFor(serverId).disks?.find((disk) => disk.mountPoint === mount.mountPoint) ?? null
      mount.status = mount.result ? 'success' : 'unrecognized'
      mount.collectedAt = mount.result ? Math.floor(Date.now() / 1000) : null
      if (index === state.mounts.length - 1) state.running = false
    }, 1200 * (index + 1)))
    if (!state.mounts.length) state.running = false
    return structuredClone(state)
  },
  async getDiskScan(serverId: string): Promise<DiskScanState | null> {
    if (isTauri) return invoke('get_disk_scan', { serverId })
    return structuredClone(demoDiskScans.get(serverId) ?? null)
  },
  async getInteractionLogSummary(): Promise<InteractionLogSummary> {
    return isTauri ? invoke('get_interaction_log_summary') : { ...browserInteractionSummary, servers: browserInteractionSummary.servers.map((item) => ({ ...item })) }
  },
  async getHistory(serverId: string, fromTimestamp: number, bucketSeconds?: number): Promise<HistoryPoint[]> {
    const cacheKey = `${serverId}:${Math.floor(fromTimestamp / 30)}:${bucketSeconds ?? 0}`
    const cached = historyRequests.get(cacheKey)
    if (cached && cached.expiresAt > Date.now()) return cached.request
    const request = (async () => {
      if (isTauri) return invoke<HistoryPoint[]>('get_history', { serverId, fromTimestamp, bucketSeconds: bucketSeconds ?? null })
      const source = browserSnapshotFor(serverId)
      const points = rollingHistory({ ...source, serverId }, fromTimestamp)
      if (!bucketSeconds) return points
      return aggregateTelemetryPreview(points, bucketSeconds)
    })()
    if (cached) clearTimeout(cached.timer)
    historyRequests.delete(cacheKey)
    // Expiry must release resolved arrays even when no further requests arrive.
    const remove = () => {
      if (historyRequests.get(cacheKey)?.request === request) {
        clearTimeout(timer)
        historyRequests.delete(cacheKey)
      }
    }
    const timer = setTimeout(remove, 5_000)
    historyRequests.set(cacheKey, { expiresAt: Date.now() + 5_000, request, timer })
    while (historyRequests.size > MAX_HISTORY_REQUESTS) {
      const oldest = historyRequests.keys().next().value!
      clearTimeout(historyRequests.get(oldest)!.timer)
      historyRequests.delete(oldest)
    }
    void request.catch(remove)
    return request
  },
  async getHistoryHeatmap(serverId: string, fromTimestamp: number, timezoneOffsetSeconds: number, gpuUuids: string[]): Promise<HistoryHeatmapPoint[]> {
    if (isTauri) return invoke('get_history_heatmap', { serverId, fromTimestamp, timezoneOffsetSeconds, gpuUuids })
    const source = serverId === 'demo-132' ? a100Snapshot : demoSnapshot
    const firstBucket = Math.floor((fromTimestamp + timezoneOffsetSeconds) / 10_800) * 10_800 - timezoneOffsetSeconds
    const lastBucket = Math.floor((Math.floor(Date.now() / 1000) + timezoneOffsetSeconds) / 10_800) * 10_800 - timezoneOffsetSeconds
    return Array.from({ length: Math.max(0, Math.floor((lastBucket - firstBucket) / 10_800) + 1) }, (_, index) => {
      const timestamp = firstBucket + index * 10_800
      const phase = index / 3
      return {
        timestamp,
        sampleCount: 180,
        cpuUtilization: clampPercent(source.system.cpuUtilization + Math.sin(phase) * 14),
        memoryUtilization: clampPercent(source.system.memoryTotalBytes ? source.system.memoryUsedBytes / source.system.memoryTotalBytes * 100 + Math.sin(phase / 2) * 3 : 0),
        gpuUtilizations: Object.fromEntries(gpuUuids.map((uuid, gpuIndex) => [uuid, clampPercent((source.gpus.find((gpu) => gpu.uuid === uuid)?.utilization ?? 0) + Math.sin(phase + gpuIndex) * 24)])),
        gpuMemoryUtilizations: Object.fromEntries(gpuUuids.map((uuid, gpuIndex) => [uuid, clampPercent(gpuMemoryPercent(source.gpus.find((gpu) => gpu.uuid === uuid) ?? source.gpus[gpuIndex]) + Math.sin(phase / 3 + gpuIndex) * 5)])),
      }
    })
  },
  async getUsageDistribution(serverId: string, fromTimestamp: number, requestedDays: number): Promise<UsageDistribution> {
    if (isTauri) return invoke('get_usage_distribution', { serverId, fromTimestamp, requestedDays })
    return { users: [], coveredDays: 0, requestedDays, coverageGpuSeconds: 0 }
  },
  async configureRemoteHistory(serverId: string): Promise<void> {
    if (isTauri) return invoke('configure_remote_history', { serverId })
  },
  async syncRemoteHistory(serverId: string): Promise<RemoteHistorySyncResult> {
    if (isTauri) return invoke('sync_remote_history', { serverId })
    return { importedCount: 0, latestTimestamp: null }
  },
  async listIdleReservations(): Promise<IdleReservation[]> {
    const reservations: IdleReservation[] = isTauri ? await invoke('list_idle_reservations') : browserReservations
    return reservations.map((reservation) => ({ ...reservation, filters: normalizeIdleFilters(reservation.filters) }))
  },
  async saveIdleReservation(reservation: IdleReservation): Promise<IdleReservation> {
    const normalized = { ...reservation, filters: normalizeIdleFilters(reservation.filters) }
    if (isTauri) return invoke('save_idle_reservation', { reservation: normalized })
    browserReservations = [normalized, ...browserReservations.filter((item) => item.id !== normalized.id)]
    return normalized
  },
  async deleteIdleReservation(reservationId: string): Promise<void> {
    if (isTauri) return invoke('delete_idle_reservation', { reservationId })
    browserReservations = browserReservations.filter((item) => item.id !== reservationId)
  },
  async listProjects(): Promise<Project[]> {
    return isTauri ? invoke('list_projects') : browserProjects
  },
  async saveProject(draft: ProjectDraft): Promise<Project> {
    if (isTauri) return invoke('save_project', { draft })
    const previous = browserProjects.find((item) => item.id === draft.id)
    const timestamp = Math.floor(Date.now() / 1000)
    const project: Project = {
      id: draft.id ?? crypto.randomUUID(), name: draft.name, kind: draft.kind,
      sourceServerId: draft.sourceServerId, sourcePath: draft.sourcePath,
      sourceExists: previous?.sourceExists ?? false, sourceIsDirectory: previous?.sourceIsDirectory ?? true,
      sourceSizeBytes: previous?.sourceSizeBytes ?? 0, sourceFileCount: previous?.sourceFileCount ?? 0, sourceModifiedAt: previous?.sourceModifiedAt ?? null,
      datasetIds: draft.kind === 'project' ? draft.datasetIds : [],
      modelIds: draft.kind === 'project' ? draft.modelIds : [],
      targets: draft.targets.map((target) => ({ serverId: target.serverId, path: target.path, status: 'unknown', exists: false, isDirectory: true, sizeBytes: 0, fileCount: 0, modifiedAt: null })),
      createdAt: previous?.createdAt ?? timestamp, updatedAt: timestamp, lastSyncAt: previous?.lastSyncAt ?? null,
      status: 'unknown', lastError: null,
    }
    browserProjects = [project, ...browserProjects.filter((item) => item.id !== project.id)]
    return project
  },
  async deleteProject(projectId: string): Promise<void> {
    if (isTauri) return invoke('delete_project', { projectId })
    browserProjects = browserProjects.filter((item) => item.id !== projectId)
  },
  async probeProjectPaths(draft: ProjectDraft): Promise<ProjectPathCheck[]> {
    if (isTauri) return invoke('probe_project_paths', { draft })
    return [
      { serverId: draft.sourceServerId, requestedPath: draft.sourcePath, suggestedPath: draft.sourcePath, exists: true, isDirectory: true, sizeBytes: 8.6 * 1024 ** 3, fileCount: 1240, modifiedAt: now - 420, matches: [] },
      ...draft.targets.map((target, index) => ({ serverId: target.serverId, requestedPath: target.path, suggestedPath: target.path, exists: index === 0, isDirectory: true, sizeBytes: index === 0 ? 8.4 * 1024 ** 3 : 0, fileCount: index === 0 ? 1214 : 0, modifiedAt: index === 0 ? now - 3_600 : null, matches: [] })),
    ]
  },
  async suggestProjectPaths(serverId: string, query: string): Promise<string[]> {
    if (isTauri) return invoke('suggest_project_paths', { serverId, query })
    const directoryNames = serverId === 'demo-132'
      ? ['datasets', 'llama-finetune', 'models', 'projects', 'shared']
      : ['checkpoints', 'datasets', 'llama-finetune', 'projects', 'workspace']
    const lastSlash = query.lastIndexOf('/')
    const parent = lastSlash >= 0 ? query.slice(0, lastSlash + 1) : '~/'
    const prefix = lastSlash >= 0 ? query.slice(lastSlash + 1).toLowerCase() : query.toLowerCase()
    return directoryNames.filter((name) => name.toLowerCase().startsWith(prefix)).map((name) => `${parent}${name}`).slice(0, 12)
  },
  async inspectProject(projectId: string): Promise<Project> {
    if (isTauri) return invoke('inspect_project', { projectId })
    const project = browserProjects.find((item) => item.id === projectId)
    if (!project) throw new Error('项目不存在')
    return project
  },
  async inspectProjectSource(projectId: string): Promise<Project> {
    if (isTauri) return invoke('inspect_project_source', { projectId })
    const project = browserProjects.find((item) => item.id === projectId)
    if (!project) throw new Error('项目不存在')
    return project
  },
  async syncProject(projectId: string, targetServerId: string, force = false): Promise<ProjectSyncResult> {
    if (isTauri) return invoke('sync_project', { projectId, targetServerId, force })
    await new Promise((resolve) => window.setTimeout(resolve, 600))
    const timestamp = Math.floor(Date.now() / 1000)
    browserProjects = browserProjects.map((project) => project.id === projectId ? { ...project, status: 'synced', lastSyncAt: timestamp, targets: project.targets.map((target) => target.serverId === targetServerId ? { ...target, status: 'synced', exists: true, lastSyncedAt: timestamp, syncedSourceSizeBytes: project.sourceSizeBytes, syncedSourceFileCount: project.sourceFileCount, syncedSourceModifiedAt: project.sourceModifiedAt } : target) } : project)
    return { projectId, targetServerId, transferredBytes: 8.6 * 1024 ** 3, message: '同步完成' }
  },
  async listProjectSyncProgress(): Promise<ProjectSyncProgress[]> {
    return isTauri ? invoke('list_project_sync_progress') : browserProjectSyncProgress
  },
  async cancelProjectSync(projectId: string, targetServerId: string): Promise<void> {
    if (isTauri) return invoke('cancel_project_sync', { projectId, targetServerId })
  },
  async importSshConfig(path?: string): Promise<ServerDraft[]> {
    if (isTauri) return invoke('import_ssh_config', { path: path || null })
    return []
  },
  async exportServerConfig(passphrase: string, kind: 'racktop' | 'ssh'): Promise<ServerConfigExport | null> {
    if (!isTauri) throw new Error('请在 RackTop 桌面版中导出配置')
    return invoke('export_server_config', { passphrase, kind })
  },
  async parseSshConfig(content: string): Promise<ServerDraft[]> {
    if (!isTauri) throw new Error('请在 RackTop 桌面版中导入 SSH Config')
    return invoke('parse_ssh_config', { content })
  },
  async readConfigTransferFile(path: string): Promise<{ name: string; contents: string }> {
    if (!isTauri) throw new Error('请在 RackTop 桌面版中导入配置')
    return invoke('read_config_transfer_file', { path })
  },
  async prepareServerConfigImport(packageContents: string, passphrase: string): Promise<ServerConfigImportPreview> {
    if (!isTauri) throw new Error('请在 RackTop 桌面版中导入配置')
    return invoke('prepare_server_config_import', { package: packageContents, passphrase })
  },
  async commitServerConfigImport(importId: string, selectedIndexes: number[]): Promise<ServerConfigImportResult> {
    if (!isTauri) throw new Error('请在 RackTop 桌面版中导入配置')
    return invoke('commit_server_config_import', { importId, selectedIndexes })
  },
  async discardServerConfigImport(importId: string): Promise<void> {
    if (!isTauri) return
    await invoke('discard_server_config_import', { importId })
  },
  async getSettings(): Promise<AppSettings> {
    return isTauri ? invoke('get_settings') : browserSettings
  },
  async saveSettings(settings: AppSettings): Promise<AppSettings> {
    if (isTauri) return invoke('save_settings', { settings })
    browserSettings = settings
    return settings
  },
  async getLatestRelease(): Promise<ReleaseInfo> {
    if (!isTauri) return { version: '1.25.2', url: 'https://github.com/Tongzh-SEU/RackTop/releases/tag/v1.25.2', publishedAt: new Date().toISOString() }
    const response = await fetch('https://api.github.com/repos/Tongzh-SEU/RackTop/releases/latest', {
      headers: { Accept: 'application/vnd.github+json' },
    })
    if (!response.ok) throw new Error(`GitHub Release 检查失败（HTTP ${response.status}）`)
    const release = await response.json() as { tag_name?: string; html_url?: string; published_at?: string }
    if (!release.tag_name || !release.html_url) throw new Error('GitHub Release 返回内容不完整')
    return { version: release.tag_name.replace(/^v/i, ''), url: release.html_url, publishedAt: release.published_at }
  },
  async retryNvidia(serverId: string): Promise<Snapshot> {
    return this.collectServer(serverId, true, true, true, true)
  },
  async scanHostKey(serverId: string): Promise<HostKeyInfo> {
    if (isTauri) return invoke('scan_host_key', { serverId })
    return { serverId, host: 'demo.local', algorithm: 'ssh-ed25519', fingerprint: 'SHA256:demoFingerprint', keyLine: 'demo.local ssh-ed25519 AAAA', changed: false }
  },
  async trustHostKey(info: HostKeyInfo): Promise<void> {
    if (isTauri) return invoke('trust_host_key', { info })
  },
  async installNvidiaDriver(serverId: string): Promise<string> {
    if (isTauri) return invoke('install_nvidia_driver', { serverId, confirmed: true })
    return `已在演示服务器 ${serverId} 上模拟执行安装。`
  },
  async terminateProcess(serverId: string, pid: number): Promise<string> {
    if (isTauri) return invoke('terminate_process', { serverId, pid, confirmed: true })
    return `已在演示服务器 ${serverId} 上模拟结束 PID ${pid}。`
  },
  async launchManagedRun(serverId: string, runId: string, workingDirectory: string, command: string, gpuIndices: number[], projectLogPath: string | null = null, acceleratorVendor: Snapshot['acceleratorVendor'] = 'nvidia'): Promise<ManagedRunLaunchResult> {
    if (isTauri) return invoke('launch_managed_run', { serverId, runId, workingDirectory, command, gpuIndices, projectLogPath, acceleratorVendor })
    await new Promise((resolve) => window.setTimeout(resolve, 500))
    return { pid: 60_000 + Math.floor(Math.random() * 9_000), logPath: `~/.racktop/runs/${runId}/output.log` }
  },
  async readManagedRunLog(serverId: string, runId: string, lines = 400): Promise<string> {
    if (isTauri) return invoke('read_managed_run_log', { serverId, runId, lines })
    return `[RackTop 演示日志]\nserver=${serverId}\nrun=${runId}\nstep 1840 · loss 0.8421\nstep 1841 · loss 0.8376`
  },
  async getManagedRunStatus(serverId: string, runId: string, pid: number): Promise<ManagedRunRemoteStatus> {
    if (isTauri) return invoke('get_managed_run_status', { serverId, runId, pid })
    return { status: 'running', exitCode: null }
  },
  async notify(title: string, body: string, extra?: NotificationTarget): Promise<void> {
    if (!isTauri) return
    // Gate every notification path, including cleanup and connection failures.
    const enabled = () => api.getSettings().then((settings) => settings.idleNotificationsEnabled !== false).catch(() => false)
    if (!await enabled()) return
    let granted = await isPermissionGranted()
    if (!granted) granted = (await requestPermission()) === 'granted'
    if (!granted || !await enabled()) return
    if (extra?.serverId) {
      try {
        await invoke('send_server_notification', { title, body, target: extra })
        return
      } catch (error) {
        console.error('无法发送带跳转的通知', error)
      }
    }
    sendNotification({ title, body, extra, autoCancel: true })
  },
  async onNotificationAction(callback: (extra: Record<string, unknown>) => void): Promise<() => void> {
    if (!isTauri) return () => {}
    const receive = async () => {
      const target = await invoke<NotificationTarget | null>('take_notification_activation')
      if (target) callback(target)
    }
    const read = () => { void receive().catch((error) => console.error('无法读取通知跳转', error)) }
    const unlisten = await listen('notification-activation', read)
    read()
    return unlisten
  },

  // Feature 1: Agent / MCP API
  async getAgentApiConfig(): Promise<AgentApiConfig> {
    return isTauri ? invoke('get_agent_api_config') : { ...browserAgentApiConfig }
  },
  async saveAgentApiConfig(config: AgentApiConfig): Promise<AgentApiStatus> {
    if (isTauri) return invoke('save_agent_api_config', { config })
    browserAgentApiConfig = { ...config }
    return this.getAgentApiStatus()
  },
  async rotateAgentApiToken(): Promise<AgentApiStatus> {
    if (isTauri) return invoke('rotate_agent_api_token')
    browserAgentApiConfig = { ...browserAgentApiConfig, authToken: `rtk_${crypto.randomUUID().replace(/-/g, '')}` }
    return this.getAgentApiStatus()
  },
  async getAgentApiStatus(): Promise<AgentApiStatus> {
    if (isTauri) return invoke('get_agent_api_status')
    const base = `http://${browserAgentApiConfig.bindHost}:${browserAgentApiConfig.port}`
    return {
      running: browserAgentApiConfig.enabled,
      url: browserAgentApiConfig.enabled ? base : null,
      mcpHttpUrl: browserAgentApiConfig.enabled ? `${base}/mcp` : null,
      bindHost: browserAgentApiConfig.bindHost,
      port: browserAgentApiConfig.port,
      requireAuth: browserAgentApiConfig.requireAuth,
      allowWriteTools: browserAgentApiConfig.allowWriteTools,
      authToken: browserAgentApiConfig.authToken,
      toolCount: browserDemoTools.length,
      dataDir: '~/Library/Application Support/com.racktop.desktop',
      mcpStdioCommand: 'racktop-mcp --data-dir ~/Library/Application\\ Support/com.racktop.desktop',
      lastError: null,
    }
  },
  async listAgentTools(): Promise<AgentToolDefinition[]> {
    return isTauri ? invoke('list_agent_tools') : browserDemoTools
  },
  async invokeAgentTool(toolName: string, args: Record<string, unknown>, allowWrite = true): Promise<unknown> {
    if (isTauri) return invoke('invoke_agent_tool', { toolName, arguments: args, allowWrite })
    if (toolName === 'racktop_list_gpu_allocations') return browserGpuAllocations
    if (toolName === 'racktop_list_experiments') return browserExperimentJobs
    if (toolName === 'racktop_list_relay_channels') return browserRelayChannels
    if (toolName === 'racktop_get_agent_usage_summary') return buildBrowserAgentUsageSummary()
    return { ok: true, toolName, arguments: args, previewMode: true, allocations: browserGpuAllocations.length, experiments: browserExperimentJobs.length }
  },

  // Feature 2: Project GPU Allocations
  async listProjectGpuAllocations(projectId?: string, serverId?: string, status?: string): Promise<ProjectGpuAllocation[]> {
    if (isTauri) return invoke('list_project_gpu_allocations', { projectId: projectId ?? null, serverId: serverId ?? null, status: status ?? null })
    return browserGpuAllocations.filter((item) => (!projectId || item.projectId === projectId) && (!serverId || item.serverId === serverId) && (!status || item.status === status))
  },
  async saveProjectGpuAllocation(draft: ProjectGpuAllocationDraft): Promise<ProjectGpuAllocation> {
    if (isTauri) return invoke('save_project_gpu_allocation', { draft })
    const ts = Math.floor(Date.now() / 1000)
    const id = draft.id ?? crypto.randomUUID()
    const status = draft.status ?? 'active'
    if (status === 'active') {
      const conflicts = browserGpuAllocations.filter((item) => item.id !== id && item.status === 'active' && item.serverId === draft.serverId && item.gpuIndex === draft.gpuIndex && (item.projectId === draft.projectId || item.mode === 'exclusive' || draft.mode === 'exclusive'))
      if (conflicts.length > 0) {
        if (draft.forceReassign && conflicts.every((c) => c.projectId !== draft.projectId)) {
          const removeIds = new Set(conflicts.map((c) => c.id))
          browserGpuAllocations = browserGpuAllocations.filter((item) => !removeIds.has(item.id))
        } else {
          throw new Error(`GPU ${draft.gpuIndex} 存在分配冲突`)
        }
      }
    }
    const snap = browserSnapshotFor(draft.serverId)
    const gpu = snap.gpus.find((item) => item.index === draft.gpuIndex)
    const existing = browserGpuAllocations.find((item) => item.id === id)
    const saved: ProjectGpuAllocation = {
      id,
      projectId: draft.projectId,
      serverId: draft.serverId,
      gpuIndex: draft.gpuIndex,
      gpuUuid: draft.gpuUuid ?? gpu?.uuid ?? null,
      gpuName: draft.gpuName ?? gpu?.name ?? null,
      mode: draft.mode,
      status,
      priority: draft.priority ?? 100,
      assignedBy: draft.assignedBy ?? 'user',
      note: draft.note ?? null,
      createdAt: existing?.createdAt ?? ts,
      updatedAt: ts,
    }
    browserGpuAllocations = [saved, ...browserGpuAllocations.filter((item) => item.id !== id)]
    return saved
  },
  async deleteProjectGpuAllocation(allocationId: string): Promise<void> {
    if (isTauri) return invoke('delete_project_gpu_allocation', { allocationId })
    browserGpuAllocations = browserGpuAllocations.filter((item) => item.id !== allocationId)
  },
  async checkGpuAllocationConflicts(serverId: string, gpuIndex: number, mode: string, excludeAllocationId?: string, targetProjectId?: string): Promise<GpuAllocationConflict[]> {
    if (isTauri) return invoke('check_gpu_allocation_conflicts', { serverId, gpuIndex, mode, excludeAllocationId: excludeAllocationId ?? null, targetProjectId: targetProjectId ?? null })
    return browserGpuAllocations
      .filter((item) => item.status === 'active' && item.serverId === serverId && item.gpuIndex === gpuIndex && item.id !== excludeAllocationId && (item.projectId === targetProjectId || item.mode === 'exclusive' || mode === 'exclusive'))
      .map((item) => ({
        serverId: item.serverId,
        gpuIndex: item.gpuIndex,
        existingAllocationId: item.id,
        existingProjectId: item.projectId,
        existingProjectName: browserProjects.find((p) => p.id === item.projectId)?.name ?? null,
        mode: item.mode,
        reason: `GPU ${gpuIndex} 已分配给项目 ${browserProjects.find((p) => p.id === item.projectId)?.name ?? item.projectId}`,
      }))
  },

  // Feature 3: Experiment Automation
  async getExperimentRunnerConfig(): Promise<ExperimentRunnerConfig> {
    return isTauri ? invoke('get_experiment_runner_config') : { ...browserRunnerConfig }
  },
  async saveExperimentRunnerConfig(config: ExperimentRunnerConfig): Promise<ExperimentRunnerConfig> {
    if (isTauri) return invoke('save_experiment_runner_config', { config })
    browserRunnerConfig = { ...config }
    return { ...browserRunnerConfig }
  },
  async listExperimentScanSources(): Promise<ExperimentScanSource[]> {
    return isTauri ? invoke('list_experiment_scan_sources') : [...browserScanSources]
  },
  async saveExperimentScanSource(draft: ExperimentScanSourceDraft): Promise<ExperimentScanSource> {
    if (isTauri) return invoke('save_experiment_scan_source', { draft })
    const ts = Math.floor(Date.now() / 1000)
    const id = draft.id ?? crypto.randomUUID()
    const existing = browserScanSources.find((item) => item.id === id)
    const saved: ExperimentScanSource = { ...draft, id, lastScannedAt: existing?.lastScannedAt ?? null, lastError: null, createdAt: existing?.createdAt ?? ts, updatedAt: ts }
    browserScanSources = [saved, ...browserScanSources.filter((item) => item.id !== id)]
    return saved
  },
  async deleteExperimentScanSource(sourceId: string): Promise<void> {
    if (isTauri) return invoke('delete_experiment_scan_source', { sourceId })
    browserScanSources = browserScanSources.filter((item) => item.id !== sourceId)
  },
  async scanExperimentSource(sourceId: string): Promise<ExperimentScanResult> {
    if (isTauri) return invoke('scan_experiment_source', { sourceId })
    return { sourceId, discoveredCount: 2, createdCount: 0, skippedExistingCount: 2, jobs: [], errors: [] }
  },
  async listExperimentJobs(projectId?: string, status?: string): Promise<ExperimentJob[]> {
    if (isTauri) return invoke('list_experiment_jobs', { projectId: projectId ?? null, status: status ?? null })
    return browserExperimentJobs.filter((job) => (!projectId || job.projectId === projectId) && (!status || job.status === status))
  },
  async saveExperimentJob(draft: ExperimentJobDraft): Promise<ExperimentJob> {
    if (isTauri) return invoke('save_experiment_job', { draft })
    const ts = Math.floor(Date.now() / 1000)
    const id = draft.id ?? crypto.randomUUID()
    const existing = browserExperimentJobs.find((item) => item.id === id)
    const saved: ExperimentJob = {
      id,
      projectId: draft.projectId ?? null,
      sourceId: draft.sourceId ?? null,
      sourceKey: draft.sourceKey ?? null,
      name: draft.name,
      scriptPath: draft.scriptPath ?? null,
      workingDirectory: draft.workingDirectory,
      command: draft.command,
      env: draft.env ?? {},
      executionTarget: draft.executionTarget,
      serverId: draft.serverId ?? null,
      gpuIndices: draft.gpuIndices ?? [],
      gpuCount: draft.gpuCount,
      useProjectAllocations: draft.useProjectAllocations,
      priority: draft.priority ?? 100,
      dependsOn: draft.dependsOn ?? [],
      status: draft.status ?? 'queued',
      retryCount: existing?.retryCount ?? 0,
      maxRetries: draft.maxRetries ?? 0,
      aiOnFailure: draft.aiOnFailure ?? true,
      aiProviderId: draft.aiProviderId ?? null,
      aiDiagnosis: existing?.aiDiagnosis ?? null,
      aiTaskId: existing?.aiTaskId ?? null,
      runId: existing?.runId ?? null,
      pid: existing?.pid ?? null,
      logPath: existing?.logPath ?? null,
      lastLogExcerpt: existing?.lastLogExcerpt ?? null,
      exitCode: existing?.exitCode ?? null,
      errorMessage: existing?.errorMessage ?? null,
      createdAt: existing?.createdAt ?? ts,
      updatedAt: ts,
      startedAt: existing?.startedAt ?? null,
      finishedAt: existing?.finishedAt ?? null,
    }
    browserExperimentJobs = [saved, ...browserExperimentJobs.filter((item) => item.id !== id)]
    return saved
  },
  async deleteExperimentJob(jobId: string): Promise<void> {
    if (isTauri) return invoke('delete_experiment_job', { jobId })
    browserExperimentJobs = browserExperimentJobs.filter((item) => item.id !== jobId)
  },
  async controlExperimentJob(jobId: string, action: 'start_now' | 'pause' | 'resume' | 'retry' | 'cancel'): Promise<ExperimentJob> {
    if (isTauri) return invoke('control_experiment_job', { jobId, action })
    const ts = Math.floor(Date.now() / 1000)
    let updated: ExperimentJob | undefined
    browserExperimentJobs = browserExperimentJobs.map((job) => {
      if (job.id !== jobId) return job
      const nextStatus = action === 'pause' ? 'paused' : action === 'cancel' ? 'cancelled' : action === 'start_now' ? 'running' : 'queued'
      updated = { ...job, status: nextStatus, updatedAt: ts, startedAt: action === 'start_now' ? ts : job.startedAt }
      return updated
    })
    if (!updated) throw new Error('实验任务不存在')
    return updated
  },
  async tickExperimentRunner(includeScan = true): Promise<ExperimentTickReport> {
    if (isTauri) return invoke('tick_experiment_runner', { includeScan })
    return { scannedSources: browserScanSources.length, newlyDiscovered: 0, completedJobs: [], failedJobs: [], retriedJobs: [], aiEscalatedJobs: [], startedJobs: [], blockedJobs: [], errors: [] }
  },
  async readExperimentLog(jobId: string, lines = 200): Promise<string> {
    if (isTauri) return invoke('read_experiment_log', { jobId, lines })
    return browserExperimentJobs.find((job) => job.id === jobId)?.lastLogExcerpt ?? '[演示模式] 暂无日志输出'
  },

  // Feature 4: AI Provider Management & Dispatch
  async listAiProviders(): Promise<AiProviderConfig[]> {
    return isTauri ? invoke('list_ai_providers') : [...browserAiProviders]
  },
  async saveAiProvider(draft: AiProviderDraft): Promise<AiProviderConfig> {
    if (isTauri) return invoke('save_ai_provider', { draft })
    const ts = Math.floor(Date.now() / 1000)
    const id = draft.id ?? crypto.randomUUID()
    const existing = browserAiProviders.find((item) => item.id === id)
    const saved: AiProviderConfig = {
      id,
      name: draft.name,
      protocol: draft.protocol,
      baseUrl: draft.baseUrl,
      model: draft.model,
      apiKeyEnvVar: draft.apiKeyEnvVar ?? null,
      hasApiKey: draft.clearApiKey ? false : Boolean(draft.apiKey || existing?.hasApiKey),
      apiKeyPreview: draft.clearApiKey ? null : draft.apiKey ? `${draft.apiKey.slice(0, 4)}••••` : existing?.apiKeyPreview ?? null,
      temperature: draft.temperature ?? 0.2,
      maxTokens: draft.maxTokens ?? 2048,
      timeoutSeconds: draft.timeoutSeconds ?? 60,
      systemPrompt: draft.systemPrompt ?? null,
      isDefault: Boolean(draft.isDefault),
      enabled: draft.enabled ?? true,
      allowToolExecution: draft.allowToolExecution ?? true,
      createdAt: existing?.createdAt ?? ts,
      updatedAt: ts,
    }
    if (saved.isDefault) browserAiProviders = browserAiProviders.map((item) => ({ ...item, isDefault: false }))
    browserAiProviders = [saved, ...browserAiProviders.filter((item) => item.id !== id)]
    return saved
  },
  async deleteAiProvider(providerId: string): Promise<void> {
    if (isTauri) return invoke('delete_ai_provider', { providerId })
    browserAiProviders = browserAiProviders.filter((item) => item.id !== providerId)
  },
  async testAiProvider(providerId: string): Promise<AiProviderTestResult> {
    if (isTauri) return invoke('test_ai_provider', { providerId })
    const provider = browserAiProviders.find((item) => item.id === providerId)
    return { ok: true, providerId, model: provider?.model ?? 'demo-model', latencyMs: 142, replyPreview: 'OK（浏览器演示模式）', error: null }
  },
  async listAiTasks(limit = 30): Promise<AiTaskRecord[]> {
    return isTauri ? invoke('list_ai_tasks', { limit }) : browserAiTasks.slice(0, limit)
  },
  async dispatchAiTask(request: AiDispatchRequest): Promise<AiTaskRecord> {
    if (isTauri) return invoke('dispatch_ai_task', { request })
    const ts = Math.floor(Date.now() / 1000)
    const provider = browserAiProviders.find((item) => item.id === request.providerId) ?? browserAiProviders[0]
    const task: AiTaskRecord = {
      id: crypto.randomUUID(),
      providerId: provider?.id ?? 'demo-ai',
      providerName: provider?.name ?? 'Demo AI',
      model: provider?.model ?? 'demo-model',
      trigger: request.trigger ?? 'user',
      executionMode: request.executionMode ?? 'execute',
      prompt: request.prompt,
      contextSummary: null,
      projectId: request.projectId ?? null,
      experimentId: request.experimentId ?? null,
      status: 'completed',
      responseText: `已理解任务“${request.prompt}”：当前集群共有 ${browserGpuAllocations.length} 条项目显卡分配与 ${browserExperimentJobs.length} 个实验任务（浏览器演示回复）。`,
      toolCalls: [{ id: crypto.randomUUID(), toolName: 'racktop_get_cluster_overview', arguments: {}, result: { ok: true }, ok: true, executed: true, durationMs: 18 }],
      error: null,
      createdAt: ts,
      finishedAt: ts + 1,
    }
    browserAiTasks = [task, ...browserAiTasks]
    return task
  },

  // Feature 5: Offline Telemetry Relay
  async listRelayChannels(): Promise<RelayChannelConfig[]> {
    return isTauri ? invoke('list_relay_channels') : [...browserRelayChannels]
  },
  async saveRelayChannel(draft: RelayChannelDraft): Promise<RelayChannelConfig> {
    if (isTauri) return invoke('save_relay_channel', { draft })
    const ts = Math.floor(Date.now() / 1000)
    const id = draft.id ?? crypto.randomUUID()
    const existing = browserRelayChannels.find((item) => item.id === id)
    const saved: RelayChannelConfig = {
      id,
      name: draft.name,
      provider: draft.provider,
      enabled: draft.enabled,
      autoFallbackOnSshError: draft.autoFallbackOnSshError,
      pollIntervalSeconds: draft.pollIntervalSeconds,
      staleAfterSeconds: draft.staleAfterSeconds,
      repoOwner: draft.repoOwner ?? null,
      repoName: draft.repoName ?? null,
      branch: draft.branch ?? 'racktop-telemetry',
      pathPrefix: draft.pathPrefix ?? 'snapshots',
      gistId: draft.gistId ?? null,
      endpointUrl: draft.endpointUrl ?? null,
      tokenEnvVar: draft.tokenEnvVar ?? null,
      hasToken: draft.clearToken ? false : Boolean(draft.token || existing?.hasToken),
      tokenPreview: draft.clearToken ? null : draft.token ? `${draft.token.slice(0, 4)}••••` : existing?.tokenPreview ?? null,
      serverMappings: draft.serverMappings,
      lastSyncAt: existing?.lastSyncAt ?? null,
      lastError: null,
      createdAt: existing?.createdAt ?? ts,
      updatedAt: ts,
    }
    browserRelayChannels = [saved, ...browserRelayChannels.filter((item) => item.id !== id)]
    return saved
  },
  async deleteRelayChannel(channelId: string): Promise<void> {
    if (isTauri) return invoke('delete_relay_channel', { channelId })
    browserRelayChannels = browserRelayChannels.filter((item) => item.id !== channelId)
  },
  async syncRelayChannel(channelId: string): Promise<RelaySyncResult> {
    if (isTauri) return invoke('sync_relay_channel', { channelId })
    const channel = browserRelayChannels.find((item) => item.id === channelId)
    const ts = Math.floor(Date.now() / 1000)
    return {
      channelId,
      syncedCount: channel?.serverMappings.length ?? 0,
      staleCount: 0,
      failedCount: 0,
      items: (channel?.serverMappings ?? []).map((m) => ({ serverId: m.serverId, serverKey: m.serverKey, updated: true, stale: false, timestamp: ts, ageSeconds: 2, error: null })),
    }
  },
  async pushRelaySnapshot(channelId: string, snapshot: CompactRelaySnapshot): Promise<void> {
    if (isTauri) return invoke('push_relay_snapshot', { channelId, snapshot })
  },
  async generateRelayAgentScript(channelId: string, serverKey: string): Promise<RelayAgentScriptBundle> {
    if (isTauri) return invoke('generate_relay_agent_script', { channelId, serverKey })
    const channel = browserRelayChannels.find((item) => item.id === channelId)
    return {
      channelId,
      serverKey,
      provider: channel?.provider ?? 'github_repo',
      intervalSeconds: channel?.pollIntervalSeconds ?? 60,
      script: `#!/bin/sh\n# RackTop Relay Agent (${channel?.provider ?? 'github_repo'}) for ${serverKey}\n# Pushes compact GPU telemetry every ${channel?.pollIntervalSeconds ?? 60}s`,
      installCommand: `export RACKTOP_RELAY_TOKEN='<TOKEN>' && chmod +x racktop-relay-${serverKey}.sh && nohup ./racktop-relay-${serverKey}.sh &`,
    }
  },

  // Feature 6: Multi-Account Codex & Antigravity Agent Hub + Cross-Dialogue
  async listAgentAccounts(vendor?: string): Promise<AgentAccountConfig[]> {
    if (isTauri) return invoke('list_agent_accounts', { vendor: vendor ?? null })
    return browserAgentAccounts.filter((item) => !vendor || item.vendor === vendor)
  },
  async saveAgentAccount(draft: AgentAccountDraft): Promise<AgentAccountConfig> {
    if (isTauri) return invoke('save_agent_account', { draft })
    const ts = Math.floor(Date.now() / 1000)
    const id = draft.id ?? crypto.randomUUID()
    const existing = browserAgentAccounts.find((item) => item.id === id)
    const saved: AgentAccountConfig = {
      id,
      name: draft.name,
      vendor: draft.vendor,
      authMode: draft.authMode,
      protocol: draft.protocol,
      baseUrl: draft.baseUrl,
      model: draft.model,
      usageSource: draft.usageSource,
      sessionDir: draft.sessionDir ?? null,
      usageApiUrl: draft.usageApiUrl ?? null,
      apiKeyEnvVar: draft.apiKeyEnvVar ?? null,
      hasApiKey: draft.clearApiKey ? false : Boolean(draft.apiKey || existing?.hasApiKey),
      apiKeyPreview: draft.clearApiKey ? null : draft.apiKey ? `${draft.apiKey.slice(0, 4)}••••` : existing?.apiKeyPreview ?? null,
      capabilityTags: draft.capabilityTags,
      priority: draft.priority,
      monthlyBudgetUsd: draft.monthlyBudgetUsd,
      windowTokenLimit: draft.windowTokenLimit,
      enabled: draft.enabled,
      sessionUsedPercent: existing?.sessionUsedPercent ?? 0,
      weeklyUsedPercent: existing?.weeklyUsedPercent ?? 0,
      remainingPercent: existing?.remainingPercent ?? 100,
      sessionResetAt: existing?.sessionResetAt ?? null,
      weeklyResetAt: existing?.weeklyResetAt ?? null,
      inputTokens: existing?.inputTokens ?? 0,
      outputTokens: existing?.outputTokens ?? 0,
      cachedTokens: existing?.cachedTokens ?? 0,
      estimatedCostUsd: existing?.estimatedCostUsd ?? 0,
      modelQuotas: existing?.modelQuotas ?? [],
      healthStatus: existing?.healthStatus ?? 'healthy',
      lastSyncedAt: existing?.lastSyncedAt ?? ts,
      lastError: null,
      createdAt: existing?.createdAt ?? ts,
      updatedAt: ts,
    }
    browserAgentAccounts = [saved, ...browserAgentAccounts.filter((item) => item.id !== id)]
    return saved
  },
  async deleteAgentAccount(accountId: string): Promise<void> {
    if (isTauri) return invoke('delete_agent_account', { accountId })
    browserAgentAccounts = browserAgentAccounts.filter((item) => item.id !== accountId)
  },
  async getAgentUsageSummary(): Promise<AgentUsageSummary> {
    return isTauri ? invoke('get_agent_usage_summary') : buildBrowserAgentUsageSummary()
  },
  async refreshAgentAccountUsage(accountId: string): Promise<AgentAccountConfig> {
    if (isTauri) return invoke('refresh_agent_account_usage', { accountId })
    const ts = Math.floor(Date.now() / 1000)
    const found = browserAgentAccounts.find((item) => item.id === accountId)
    if (!found) throw new Error('Agent 账号不存在')
    const updated = { ...found, lastSyncedAt: ts, updatedAt: ts }
    browserAgentAccounts = browserAgentAccounts.map((item) => (item.id === accountId ? updated : item))
    return updated
  },
  async refreshAllAgentUsage(): Promise<AgentUsageSummary> {
    if (isTauri) return invoke('refresh_all_agent_usage')
    const ts = Math.floor(Date.now() / 1000)
    browserAgentAccounts = browserAgentAccounts.map((item) => ({ ...item, lastSyncedAt: ts, updatedAt: ts }))
    return buildBrowserAgentUsageSummary()
  },
  async routeAgentAccount(request: AgentRouteRequest): Promise<AgentRouteDecision> {
    if (isTauri) return invoke('route_agent_account', { request })
    const enabled = browserAgentAccounts.filter((a) => a.enabled)
    if (request.routingMode === 'manual' && request.preferredAccountId) {
      const picked = enabled.find((a) => a.id === request.preferredAccountId)
      if (!picked) throw new Error('手动指定的账号不可用')
      return { account: picked, routingMode: 'manual', score: picked.remainingPercent, reason: `手动指定账号「${picked.name}」（剩余额度 ${picked.remainingPercent}%）` }
    }
    const candidates = enabled.filter((a) => !request.preferredVendor || a.vendor === request.preferredVendor)
    const picked = [...candidates].sort((a, b) => (b.remainingPercent + b.priority * 0.15) - (a.remainingPercent + a.priority * 0.15))[0]
    if (!picked) throw new Error('无可用 Agent 账号')
    return { account: picked, routingMode: 'auto_quota', score: picked.remainingPercent, reason: `按剩余额度自动路由至「${picked.name}」（剩余 ${picked.remainingPercent}%）` }
  },
  async listAgentDialogues(limit = 20): Promise<AgentDialogueSession[]> {
    return isTauri ? invoke('list_agent_dialogues', { limit }) : browserAgentDialogues.slice(0, limit)
  },
  async runAgentDialogue(request: AgentDialogueRequest): Promise<AgentDialogueSession> {
    if (isTauri) return invoke('run_agent_dialogue', { request })
    const ts = Math.floor(Date.now() / 1000)
    const agyDecision = await this.routeAgentAccount({
      preferredVendor: 'antigravity',
      preferredAccountId: request.antigravityAccountId ?? null,
      routingMode: request.antigravityAccountId ? 'manual' : request.routingMode,
    })
    const codexDecision = await this.routeAgentAccount({
      preferredVendor: 'codex',
      preferredAccountId: request.codexAccountId ?? null,
      routingMode: request.codexAccountId ? 'manual' : request.routingMode,
    })
    const turns = request.mode === 'peer_dialogue'
      ? [
          {
            id: crypto.randomUUID(),
            round: 1,
            speakerRole: 'antigravity',
            vendor: 'antigravity',
            accountId: agyDecision.account.id,
            accountName: agyDecision.account.name,
            model: agyDecision.account.model,
            routingReason: agyDecision.reason,
            taskTitle: '第 1 轮 · Antigravity 发起架构方案',
            prompt: request.goal,
            response: `Antigravity (${agyDecision.account.name}) 针对「${request.goal}」提出分阶段架构与风险清单，请 Codex 审核并补全可执行脚本。`,
            inputTokens: 480,
            outputTokens: 210,
            estimatedCostUsd: 0.0027,
            latencyMs: 410,
            ok: true,
            error: null,
            createdAt: ts,
          },
          {
            id: crypto.randomUUID(),
            round: 1,
            speakerRole: 'codex',
            vendor: 'codex',
            accountId: codexDecision.account.id,
            accountName: codexDecision.account.name,
            model: codexDecision.account.model,
            routingReason: codexDecision.reason,
            taskTitle: '第 1 轮 · Codex 评审与落地实现',
            prompt: '响应 Antigravity 方案并输出实现细节',
            response: `Codex (${codexDecision.account.name}) 已确认方案可行，补充了显卡隔离环境变量与故障自动重试脚本，建议直接交付调度器。`,
            inputTokens: 560,
            outputTokens: 280,
            estimatedCostUsd: 0.0049,
            latencyMs: 530,
            ok: true,
            error: null,
            createdAt: ts + 1,
          },
        ]
      : [
          {
            id: crypto.randomUUID(),
            round: 1,
            speakerRole: 'master',
            vendor: agyDecision.account.vendor,
            accountId: agyDecision.account.id,
            accountName: agyDecision.account.name,
            model: agyDecision.account.model,
            routingReason: agyDecision.reason,
            taskTitle: '总 Agent 任务拆解与子 Agent 派发',
            prompt: request.goal,
            response: `总 Agent 已将「${request.goal}」按剩余额度派发给 ${agyDecision.account.name}（规划）与 ${codexDecision.account.name}（代码实现）。`,
            inputTokens: 510,
            outputTokens: 190,
            estimatedCostUsd: 0.0025,
            latencyMs: 390,
            ok: true,
            error: null,
            createdAt: ts,
          },
          {
            id: crypto.randomUUID(),
            round: 2,
            speakerRole: 'subagent',
            vendor: 'codex',
            accountId: codexDecision.account.id,
            accountName: codexDecision.account.name,
            model: codexDecision.account.model,
            routingReason: codexDecision.reason,
            taskTitle: '子 Agent (Codex) 执行交付',
            prompt: `执行子任务：${request.goal}`,
            response: `已使用 ${codexDecision.account.name}（${codexDecision.account.model}）完成实现脚本与校验步骤，可直接入队运行。`,
            inputTokens: 640,
            outputTokens: 320,
            estimatedCostUsd: 0.0056,
            latencyMs: 540,
            ok: true,
            error: null,
            createdAt: ts + 1,
          },
        ]
    const session: AgentDialogueSession = {
      id: crypto.randomUUID(),
      title: request.title?.trim() || request.goal.slice(0, 32),
      mode: request.mode,
      routingMode: request.routingMode,
      masterAccountId: request.masterAccountId ?? agyDecision.account.id,
      codexAccountId: codexDecision.account.id,
      antigravityAccountId: agyDecision.account.id,
      projectId: request.projectId ?? null,
      goal: request.goal,
      status: 'completed',
      turns,
      finalSummary: `${agyDecision.account.name} 与 ${codexDecision.account.name} 已完成协同闭环（浏览器演示模式）。`,
      totalTokens: turns.reduce((s, t) => s + t.inputTokens + t.outputTokens, 0),
      totalCostUsd: Math.round(turns.reduce((s, t) => s + t.estimatedCostUsd, 0) * 10000) / 10000,
      createdAt: ts,
      finishedAt: ts + 2,
    }
    browserAgentDialogues = [session, ...browserAgentDialogues]
    return session
  },
}
