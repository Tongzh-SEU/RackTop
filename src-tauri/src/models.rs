use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHop {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_method: String,
    pub identity_file: Option<String>,
    pub credential_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub name: String,
    pub location: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub ssh_alias: Option<String>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    #[serde(default)]
    pub ssh_hops: Vec<SshHop>,
    pub tags: Vec<String>,
    pub sampling_interval_seconds: u64,
    pub history_retention_days: u32,
    #[serde(default)]
    pub remote_history_enabled: bool,
    #[serde(default)]
    pub remote_history_last_sync_at: Option<i64>,
    #[serde(default)]
    pub sort_order: i64,
    pub auth_method: String,
    pub status: String,
    pub last_error: Option<String>,
    pub last_seen_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDraft {
    pub id: Option<String>,
    pub name: String,
    pub location: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub ssh_alias: Option<String>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    #[serde(default)]
    pub ssh_hops: Vec<SshHop>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub sampling_interval_seconds: u64,
    pub history_retention_days: u32,
    #[serde(default)]
    pub remote_history_enabled: bool,
    pub auth_method: String,
    pub password: Option<String>,
    #[serde(default)]
    pub save_password: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerNotificationSettings {
    pub server_id: String,
    pub mode: String,
    pub task: bool,
    pub zombie: bool,
    pub memory: bool,
    pub system: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCleanupResult {
    pub remote_cleaned: bool,
    pub cleanup_pending: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteCleanupSweepResult {
    pub cleaned_names: Vec<String>,
    pub pending_names: Vec<String>,
    pub expired_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionServerSummary {
    pub server_id: String,
    pub server_name: String,
    pub sent_bytes: u64,
    pub response_bytes: u64,
    pub stored_bytes: u64,
    pub last_started_at: i64,
    pub last_finished_at: Option<i64>,
    pub last_command: String,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionLogSummary {
    pub sent_bytes: u64,
    pub response_bytes: u64,
    pub stored_bytes: u64,
    pub local_storage_bytes: u64,
    pub failure_count: u64,
    pub servers: Vec<InteractionServerSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTarget {
    pub server_id: String,
    pub path: String,
    pub status: String,
    pub exists: bool,
    pub is_directory: bool,
    pub size_bytes: u64,
    pub file_count: u64,
    #[serde(default)]
    pub modified_at: Option<i64>,
    pub last_checked_at: Option<i64>,
    pub last_synced_at: Option<i64>,
    #[serde(default)]
    pub synced_source_size_bytes: Option<u64>,
    #[serde(default)]
    pub synced_source_file_count: Option<u64>,
    #[serde(default)]
    pub synced_source_modified_at: Option<i64>,
    #[serde(default)]
    pub synced_target_size_bytes: Option<u64>,
    #[serde(default)]
    pub synced_target_file_count: Option<u64>,
    #[serde(default)]
    pub synced_target_modified_at: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub source_server_id: String,
    pub source_path: String,
    pub source_exists: bool,
    pub source_is_directory: bool,
    pub source_size_bytes: u64,
    pub source_file_count: u64,
    pub source_modified_at: Option<i64>,
    #[serde(default)]
    pub dataset_ids: Vec<String>,
    #[serde(default)]
    pub model_ids: Vec<String>,
    pub targets: Vec<ProjectTarget>,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_sync_at: Option<i64>,
    pub status: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTargetDraft {
    pub server_id: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDraft {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub source_server_id: String,
    pub source_path: String,
    #[serde(default)]
    pub dataset_ids: Vec<String>,
    #[serde(default)]
    pub model_ids: Vec<String>,
    pub targets: Vec<ProjectTargetDraft>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPathCheck {
    pub server_id: String,
    pub requested_path: String,
    pub suggested_path: String,
    pub exists: bool,
    pub is_directory: bool,
    pub size_bytes: u64,
    pub file_count: u64,
    pub modified_at: Option<i64>,
    pub matches: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSyncResult {
    pub project_id: String,
    pub target_server_id: String,
    pub transferred_bytes: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSyncProgress {
    pub project_id: String,
    pub target_server_id: String,
    pub transferred_bytes: u64,
    pub resumed_bytes: u64,
    pub total_bytes: u64,
    pub started_at: i64,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedRunLaunchResult {
    pub pid: u32,
    pub log_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedRunRemoteStatus {
    pub status: String,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuMetric {
    pub index: u32,
    pub uuid: String,
    pub name: String,
    pub utilization: f64,
    pub memory_utilization: f64,
    pub memory_used_mb: f64,
    pub memory_total_mb: f64,
    pub temperature_celsius: f64,
    pub power_watts: f64,
    #[serde(default)]
    pub power_limit_watts: Option<f64>,
    #[serde(default)]
    pub sm_clock_mhz: Option<f64>,
    #[serde(default)]
    pub memory_clock_mhz: Option<f64>,
    #[serde(default)]
    pub performance_state: Option<String>,
    #[serde(default)]
    pub fan_speed_percent: Option<f64>,
    #[serde(default)]
    pub throttle_reason: Option<String>,
    #[serde(default)]
    pub ecc_errors: Option<u64>,
    #[serde(default)]
    pub health_status: Option<String>,
    #[serde(default)]
    pub bus_id: Option<String>,
    #[serde(default)]
    pub chip_id: Option<String>,
    #[serde(default)]
    pub hugepages_usage: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskMetric {
    pub mount_point: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub available_bytes: u64,
    #[serde(default)]
    pub current_user_used_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMetric {
    pub gpu_uuid: String,
    pub gpu_index: u32,
    pub pid: u32,
    pub parent_pid: u32,
    pub username: String,
    pub command: String,
    pub memory_used_mb: f64,
    pub sm_utilization: Option<f64>,
    pub cpu_percent: f64,
    pub elapsed: String,
    pub is_current_user: bool,
    pub is_group_leader: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuProcessMetric {
    pub pid: u32,
    pub parent_pid: u32,
    pub username: String,
    pub command: String,
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub memory_used_bytes: u64,
    pub elapsed: String,
    pub is_current_user: bool,
    pub is_group_leader: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SystemMetric {
    #[serde(default)]
    pub cpu_model: String,
    pub cpu_utilization: f64,
    pub current_user_cpu_utilization: f64,
    #[serde(default)]
    pub current_user_memory_used_bytes: Option<u64>,
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub server_id: String,
    pub hostname: String,
    pub username: String,
    pub os_id: String,
    pub os_name: String,
    pub timestamp: i64,
    pub status: String,
    #[serde(default = "default_accelerator_vendor")]
    pub accelerator_vendor: String,
    pub system: SystemMetric,
    pub gpus: Vec<GpuMetric>,
    #[serde(default)]
    pub disks: Vec<DiskMetric>,
    pub processes: Vec<ProcessMetric>,
    #[serde(default)]
    pub cpu_processes: Vec<CpuProcessMetric>,
    #[serde(default)]
    pub processes_sampled: bool,
    pub nvidia_smi: String,
    pub nvidia_message: Option<String>,
}

fn default_accelerator_vendor() -> String {
    "nvidia".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPoint {
    #[serde(default, flatten)]
    pub telemetry_ranges: GpuTelemetryRanges,
    pub timestamp: i64,
    #[serde(default)]
    pub is_compacted: bool,
    pub cpu_utilization: f64,
    pub memory_utilization: f64,
    #[serde(default)]
    pub swap_utilization: f64,
    pub gpu_utilizations: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_memory_utilizations: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_temperatures_celsius: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_power_watts: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_fan_speeds_percent: HashMap<String, Option<f64>>,
    #[serde(default)]
    pub gpu_other_user_occupancies: HashMap<String, bool>,
    #[serde(default)]
    pub cpu_min: f64,
    #[serde(default)]
    pub cpu_max: f64,
    #[serde(default)]
    pub memory_min: f64,
    #[serde(default)]
    pub memory_max: f64,
    #[serde(default)]
    pub swap_min: f64,
    #[serde(default)]
    pub swap_max: f64,
    #[serde(default)]
    pub gpu_mins: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_maxes: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_memory_mins: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_memory_maxes: HashMap<String, f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuTelemetryRanges {
    #[serde(default)]
    pub gpu_temperature_mins: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_temperature_maxes: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_power_mins: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_power_maxes: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_fan_mins: HashMap<String, f64>,
    #[serde(default)]
    pub gpu_fan_maxes: HashMap<String, f64>,
}

impl GpuTelemetryRanges {
    pub fn from_snapshot(snapshot: &Snapshot) -> Self {
        let temperatures: HashMap<_, _> = snapshot
            .gpus
            .iter()
            .map(|gpu| (gpu.uuid.clone(), gpu.temperature_celsius))
            .collect();
        let power: HashMap<_, _> = snapshot
            .gpus
            .iter()
            .map(|gpu| (gpu.uuid.clone(), gpu.power_watts))
            .collect();
        let fan: HashMap<_, _> = snapshot
            .gpus
            .iter()
            .filter_map(|gpu| gpu.fan_speed_percent.map(|value| (gpu.uuid.clone(), value)))
            .collect();
        Self {
            gpu_temperature_mins: temperatures.clone(),
            gpu_temperature_maxes: temperatures,
            gpu_power_mins: power.clone(),
            gpu_power_maxes: power,
            gpu_fan_mins: fan.clone(),
            gpu_fan_maxes: fan,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryHeatmapPoint {
    pub timestamp: i64,
    pub sample_count: i64,
    pub cpu_utilization: f64,
    pub memory_utilization: f64,
    pub gpu_utilizations: HashMap<String, f64>,
    pub gpu_memory_utilizations: HashMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHistorySyncResult {
    pub imported_count: usize,
    pub latest_timestamp: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsagePoint {
    pub timestamp: i64,
    #[serde(default = "default_usage_bucket_seconds")]
    pub bucket_seconds: i64,
    pub gpu_uuid: String,
    pub username: String,
    pub active_seconds: i64,
    pub memory_mb_seconds: f64,
    pub coverage_seconds: i64,
}

fn default_usage_bucket_seconds() -> i64 { 60 }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageUserAggregate {
    pub username: String,
    pub active_seconds: i64,
    pub memory_mb_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageDistribution {
    pub users: Vec<UsageUserAggregate>,
    pub covered_days: i64,
    pub requested_days: i64,
    pub coverage_gpu_seconds: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdleReservation {
    pub id: String,
    pub name: String,
    pub filters: serde_json::Value,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub notify_mode: String,
    pub status: String,
    #[serde(default)]
    pub matched_gpu_keys: Vec<String>,
    #[serde(default)]
    pub current_available_gpu_keys: Vec<String>,
    #[serde(default)]
    pub pending_confirmation_gpu_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyInfo {
    pub server_id: String,
    pub host: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub key_line: String,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub default_sampling_interval_seconds: u64,
    pub background_sampling_interval_seconds: u64,
    pub process_interval_seconds: u64,
    pub realtime_window_minutes: u64,
    pub history_enabled: bool,
    pub history_retention_days: u32,
    pub idle_gpu_threshold: f64,
    pub idle_memory_threshold_mb: f64,
    pub idle_duration_minutes: u64,
    #[serde(default = "default_true")]
    pub idle_notifications_enabled: bool,
    #[serde(default = "default_system_memory_threshold")]
    pub system_memory_threshold_percent: f64,
    pub temperature_threshold_celsius: f64,
    pub current_user_accent: String,
    pub theme: String,
    #[serde(default = "default_font_size")]
    pub font_size: String,
    #[serde(default = "default_max_cards_per_row")]
    pub max_cards_per_row: u8,
    #[serde(default = "default_menu_bar_mode")]
    pub menu_bar_mode: String,
    pub reduce_motion: bool,
    #[serde(default = "default_true")]
    pub show_add_server_guide: bool,
}

fn default_true() -> bool {
    true
}
fn default_menu_bar_mode() -> String {
    "compact".into()
}
fn default_font_size() -> String {
    "standard".into()
}
fn default_max_cards_per_row() -> u8 {
    3
}

fn default_system_memory_threshold() -> f64 {
    90.0
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_sampling_interval_seconds: 2,
            background_sampling_interval_seconds: 15,
            process_interval_seconds: 5,
            realtime_window_minutes: 30,
            history_enabled: true,
            history_retention_days: 90,
            idle_gpu_threshold: 10.0,
            idle_memory_threshold_mb: 40960.0,
            idle_duration_minutes: 10,
            idle_notifications_enabled: true,
            system_memory_threshold_percent: default_system_memory_threshold(),
            temperature_threshold_celsius: 85.0,
            current_user_accent: "#0a84ff".into(),
            theme: "system".into(),
            font_size: default_font_size(),
            max_cards_per_row: default_max_cards_per_row(),
            menu_bar_mode: default_menu_bar_mode(),
            reduce_motion: false,
            show_add_server_guide: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RelayServerMapping {
    pub server_id: String,
    pub server_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RelayChannelConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "default_relay_provider")]
    pub provider: String, // "github_repo" | "github_gist" | "http_endpoint"
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub auto_fallback_on_ssh_error: bool,
    #[serde(default = "default_relay_poll_seconds")]
    pub poll_interval_seconds: u64,
    #[serde(default = "default_relay_stale_seconds")]
    pub stale_after_seconds: u64,
    #[serde(default)]
    pub repo_owner: Option<String>,
    #[serde(default)]
    pub repo_name: Option<String>,
    #[serde(default = "default_relay_branch")]
    pub branch: String,
    #[serde(default = "default_relay_path_prefix")]
    pub path_prefix: String,
    #[serde(default)]
    pub gist_id: Option<String>,
    #[serde(default)]
    pub endpoint_url: Option<String>,
    #[serde(default)]
    pub token_env_var: Option<String>,
    #[serde(default)]
    pub has_token: bool,
    #[serde(default)]
    pub token_preview: Option<String>,
    #[serde(default)]
    pub server_mappings: Vec<RelayServerMapping>,
    #[serde(default)]
    pub last_sync_at: Option<i64>,
    #[serde(default)]
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

fn default_relay_provider() -> String {
    "github_repo".into()
}
fn default_relay_poll_seconds() -> u64 {
    60
}
fn default_relay_stale_seconds() -> u64 {
    240
}
fn default_relay_branch() -> String {
    "racktop-telemetry".into()
}
fn default_relay_path_prefix() -> String {
    "snapshots".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayChannelDraft {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default = "default_relay_provider")]
    pub provider: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub auto_fallback_on_ssh_error: bool,
    #[serde(default = "default_relay_poll_seconds")]
    pub poll_interval_seconds: u64,
    #[serde(default = "default_relay_stale_seconds")]
    pub stale_after_seconds: u64,
    #[serde(default)]
    pub repo_owner: Option<String>,
    #[serde(default)]
    pub repo_name: Option<String>,
    #[serde(default = "default_relay_branch")]
    pub branch: String,
    #[serde(default = "default_relay_path_prefix")]
    pub path_prefix: String,
    #[serde(default)]
    pub gist_id: Option<String>,
    #[serde(default)]
    pub endpoint_url: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub clear_token: bool,
    #[serde(default)]
    pub token_env_var: Option<String>,
    #[serde(default)]
    pub server_mappings: Vec<RelayServerMapping>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactRelayGpu {
    pub i: u32,
    #[serde(default)]
    pub u: String,
    pub n: String,
    pub ut: f64,
    pub mu: f64,
    pub mt: f64,
    #[serde(default)]
    pub t: f64,
    #[serde(default)]
    pub p: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactRelayProcess {
    pub g: u32,
    pub pid: u32,
    pub u: String,
    pub m: f64,
    pub cmd: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactRelaySnapshot {
    #[serde(default = "default_relay_schema_version")]
    pub schema_version: u32,
    pub server_key: String,
    pub hostname: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub os_id: String,
    #[serde(default)]
    pub os_name: String,
    pub timestamp: i64,
    #[serde(default = "default_relay_vendor")]
    pub accelerator_vendor: String,
    #[serde(default)]
    pub cpu_pct: f64,
    #[serde(default)]
    pub mem_used_mb: f64,
    #[serde(default)]
    pub mem_total_mb: f64,
    #[serde(default)]
    pub load1: f64,
    #[serde(default)]
    pub gpus: Vec<CompactRelayGpu>,
    #[serde(default)]
    pub procs: Vec<CompactRelayProcess>,
}

fn default_relay_schema_version() -> u32 {
    1
}
fn default_relay_vendor() -> String {
    "nvidia".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelaySyncItem {
    pub server_id: String,
    pub server_key: String,
    pub updated: bool,
    pub stale: bool,
    #[serde(default)]
    pub timestamp: Option<i64>,
    #[serde(default)]
    pub age_seconds: Option<i64>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelaySyncResult {
    pub channel_id: String,
    pub synced_count: usize,
    pub stale_count: usize,
    pub failed_count: usize,
    pub items: Vec<RelaySyncItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayAgentScriptBundle {
    pub channel_id: String,
    pub server_key: String,
    pub provider: String,
    pub interval_seconds: u64,
    pub script: String,
    pub install_command: String,
}

#[cfg(test)]
mod tests {
    use super::AppSettings;

    #[test]
    fn new_install_keeps_local_history_for_ninety_days_by_default() {
        let settings = AppSettings::default();
        assert_eq!(settings.history_retention_days, 90);
        assert!(settings.history_enabled);
        assert_eq!(settings.menu_bar_mode, "compact");
    }

    #[test]
    fn existing_settings_default_to_compact_menu_bar() {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("menuBarMode");
        let settings: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(settings.menu_bar_mode, "compact");
    }

    #[test]
    fn existing_settings_default_to_standard_font_size() {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("fontSize");
        let settings: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(settings.font_size, "standard");
    }

    #[test]
    fn card_column_preference_defaults_and_round_trips() {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("maxCardsPerRow");
        let mut settings: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(settings.max_cards_per_row, 3);
        for columns in 2..=5 {
            settings.max_cards_per_row = columns;
            let restored: AppSettings = serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
            assert_eq!(restored.max_cards_per_row, columns);
        }
    }

    #[test]
    fn existing_settings_default_to_enabled_notifications() {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("idleNotificationsEnabled");
        let settings: AppSettings = serde_json::from_value(value).unwrap();
        assert!(settings.idle_notifications_enabled);
    }

    #[test]
    fn notification_preference_round_trips_as_disabled() {
        let mut settings = AppSettings::default();
        settings.idle_notifications_enabled = false;
        let value = serde_json::to_value(&settings).unwrap();
        assert_eq!(value["idleNotificationsEnabled"], false);
        let restored: AppSettings = serde_json::from_value(value).unwrap();
        assert!(!restored.idle_notifications_enabled);
    }

    #[test]
    fn memory_alert_threshold_defaults_for_old_settings_and_round_trips() {
        let mut value = serde_json::to_value(AppSettings::default()).unwrap();
        value.as_object_mut().unwrap().remove("systemMemoryThresholdPercent");
        let old: AppSettings = serde_json::from_value(value).unwrap();
        assert_eq!(old.system_memory_threshold_percent, 90.0);
        for threshold in [80.0, 90.0, 100.0] {
            let settings = AppSettings { system_memory_threshold_percent: threshold, ..AppSettings::default() };
            let restored: AppSettings = serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
            assert_eq!(restored.system_memory_threshold_percent, threshold);
        }
    }
}
