pub mod agent_api;
pub mod agent_hub;
pub mod agent_tools;
pub mod ai_manager;
mod app_update;
mod config_transfer;
#[cfg(target_os = "linux")]
mod linux_app_update;
pub mod collector;
pub mod experiments;
mod host_key;
pub mod mcp;
pub mod models;
mod process_lifetime;
mod project_sync;
pub mod relay;
mod remote_history;
mod ssh_config;
pub mod ssh_routes;
mod ssh_keys;
pub mod storage;
pub mod storage_orchestration;
pub mod disk_scan;
mod terminal;
mod tray_theme;

#[cfg(target_os = "windows")]
use base64::{Engine as _, engine::general_purpose::STANDARD};
use models::{
    AgentAccountConfig, AgentAccountDraft, AgentApiConfig, AgentApiStatus, AgentDialogueRequest,
    AgentDialogueSession, AgentRouteDecision, AgentRouteRequest, AgentUsageSummary,
    AiDispatchRequest, AiProviderConfig, AiProviderDraft, AiProviderTestResult, AiTaskRecord,
    AppSettings, CompactRelaySnapshot, ExperimentJob, ExperimentJobDraft, ExperimentRunnerConfig,
    ExperimentScanResult, ExperimentScanSource, ExperimentScanSourceDraft, ExperimentTickReport,
    GpuAllocationConflict, HistoryHeatmapPoint, HistoryPoint, HostKeyInfo, IdleReservation,
    InteractionLogSummary, InteractionServerSummary, ManagedRunLaunchResult,
    ManagedRunRemoteStatus, Project, ProjectDraft, ProjectGpuAllocation, ProjectGpuAllocationDraft,
    ProjectPathCheck, ProjectSyncProgress, ProjectSyncResult, RelayAgentScriptBundle,
    RelayChannelConfig, RelayChannelDraft, RelaySyncResult, RemoteCleanupResult,
    RemoteCleanupSweepResult, RemoteHistorySyncResult, Server, ServerDraft,
    ServerNotificationSettings, Snapshot, UsageDistribution,
};
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::fs::OpenOptions;
#[cfg(target_os = "macos")]
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};
use storage::Database;
#[cfg(target_os = "macos")]
use tauri::menu::{HELP_SUBMENU_ID, SubmenuBuilder, WINDOW_SUBMENU_ID};
use tauri::{
    AppHandle, Emitter, Manager, State,
    image::Image,
    menu::{Menu, MenuBuilder, MenuItemBuilder},
    tray::TrayIconBuilder,
    WindowEvent,
};
use terminal::TerminalManager;
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
struct InteractionLogStore {
    next_id: AtomicU64,
    state: Mutex<InteractionLogState>,
}

#[derive(Default)]
struct InteractionLogState {
    sent_bytes: u64,
    response_bytes: u64,
    stored_bytes: u64,
    failure_count: u64,
    servers: HashMap<String, InteractionServerState>,
    interactions: HashMap<u64, String>,
}

struct InteractionServerState {
    id: u64,
    server_name: String,
    sent_bytes: u64,
    response_bytes: u64,
    stored_bytes: u64,
    last_started_at: i64,
    last_finished_at: Option<i64>,
    last_command: String,
    status: String,
    error: Option<String>,
}

impl InteractionLogStore {
    fn now_millis() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_millis() as i64)
            .unwrap_or_default()
    }

    fn begin(&self, server: &Server, command: String) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let sent_bytes = command.len() as u64;
        if let Ok(mut state) = self.state.lock() {
            state.sent_bytes = state.sent_bytes.saturating_add(sent_bytes);
            state.interactions.insert(id, server.id.clone());
            let entry =
                state
                    .servers
                    .entry(server.id.clone())
                    .or_insert_with(|| InteractionServerState {
                        id,
                        server_name: server.name.clone(),
                        sent_bytes: 0,
                        response_bytes: 0,
                        stored_bytes: 0,
                        last_started_at: 0,
                        last_finished_at: None,
                        last_command: String::new(),
                        status: "success".into(),
                        error: None,
                    });
            entry.id = id;
            entry.server_name = server.name.clone();
            entry.sent_bytes = entry.sent_bytes.saturating_add(sent_bytes);
            entry.last_started_at = Self::now_millis();
            entry.last_finished_at = None;
            entry.last_command = command;
            entry.status = "running".into();
            entry.error = None;
        }
        id
    }

    fn finish(&self, id: u64, response_bytes: u64, stored_bytes: u64, error: Option<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.response_bytes = state.response_bytes.saturating_add(response_bytes);
            state.stored_bytes = state.stored_bytes.saturating_add(stored_bytes);
            if error.is_some() {
                state.failure_count = state.failure_count.saturating_add(1);
            }
            if let Some(server_id) = state.interactions.remove(&id)
                && let Some(entry) = state.servers.get_mut(&server_id)
            {
                entry.response_bytes = entry.response_bytes.saturating_add(response_bytes);
                entry.stored_bytes = entry.stored_bytes.saturating_add(stored_bytes);
                if entry.id == id {
                    entry.last_finished_at = Some(Self::now_millis());
                    entry.status = if error.is_some() {
                        "error".into()
                    } else {
                        "success".into()
                    };
                    entry.error = error;
                }
            }
        }
    }

    fn summary(&self, local_storage_bytes: u64) -> Result<InteractionLogSummary, String> {
        let state = self.state.lock().map_err(|error| error.to_string())?;
        let mut servers: Vec<_> = state
            .servers
            .iter()
            .map(|(server_id, entry)| InteractionServerSummary {
                server_id: server_id.clone(),
                server_name: entry.server_name.clone(),
                sent_bytes: entry.sent_bytes,
                response_bytes: entry.response_bytes,
                stored_bytes: entry.stored_bytes,
                last_started_at: entry.last_started_at,
                last_finished_at: entry.last_finished_at,
                last_command: entry.last_command.clone(),
                status: entry.status.clone(),
                error: entry.error.clone(),
            })
            .collect();
        servers.sort_by(|left, right| left.server_name.cmp(&right.server_name));
        Ok(InteractionLogSummary {
            sent_bytes: state.sent_bytes,
            response_bytes: state.response_bytes,
            stored_bytes: state.stored_bytes,
            local_storage_bytes,
            failure_count: state.failure_count,
            servers,
        })
    }
}

#[cfg(test)]
mod interaction_log_tests {
    use super::*;

    fn server(id: &str, name: &str) -> Server {
        Server {
            id: id.into(),
            name: name.into(),
            location: None,
            host: "10.0.0.1".into(),
            port: 22,
            username: "test".into(),
            ssh_alias: None,
            identity_file: None,
            proxy_jump: None, ssh_hops: Vec::new(),
            tags: vec![],
            sampling_interval_seconds: 2,
            history_retention_days: 90,
            remote_history_enabled: false,
            remote_history_last_sync_at: None,
            sort_order: 0,
            auth_method: "sshAgent".into(),
            status: "online".into(),
            last_error: None,
            last_seen_at: None,
        }
    }

    #[test]
    fn aggregates_session_traffic_and_latest_state_per_server() {
        let logs = InteractionLogStore::default();
        let first = server("a", "Alpha");
        let second = server("b", "Beta");
        let first_id = logs.begin(&first, "abc".into());
        logs.finish(first_id, 20, 7, None);
        let second_id = logs.begin(&second, "hello".into());
        logs.finish(second_id, 4, 0, Some("offline".into()));

        let summary = logs.summary(512).unwrap();
        assert_eq!(summary.sent_bytes, 8);
        assert_eq!(summary.response_bytes, 24);
        assert_eq!(summary.stored_bytes, 7);
        assert_eq!(summary.local_storage_bytes, 512);
        assert_eq!(summary.failure_count, 1);
        assert_eq!(summary.servers.len(), 2);
        assert_eq!(summary.servers[0].server_name, "Alpha");
        assert_eq!(summary.servers[1].status, "error");
    }

    #[test]
    fn overlapping_interactions_keep_all_bytes_without_overwriting_newer_state() {
        let logs = InteractionLogStore::default();
        let target = server("a", "Alpha");
        let old_id = logs.begin(&target, "old".into());
        let new_id = logs.begin(&target, "new".into());
        logs.finish(old_id, 11, 3, Some("old failure".into()));
        assert_eq!(logs.summary(0).unwrap().servers[0].status, "running");
        logs.finish(new_id, 7, 2, None);

        let summary = logs.summary(0).unwrap();
        assert_eq!(summary.response_bytes, 18);
        assert_eq!(summary.stored_bytes, 5);
        assert_eq!(summary.failure_count, 1);
        assert_eq!(summary.servers[0].response_bytes, 18);
        assert_eq!(summary.servers[0].status, "success");
    }
}

#[tauri::command]
fn get_interaction_log_summary(
    database: State<'_, Arc<Database>>,
    logs: State<'_, InteractionLogStore>,
) -> Result<InteractionLogSummary, String> {
    logs.summary(database.storage_size_bytes())
}

#[tauri::command]
fn list_servers(database: State<'_, Arc<Database>>) -> Result<Vec<Server>, String> {
    database.list_servers()
}

#[tauri::command]
fn save_server(database: State<'_, Arc<Database>>, draft: ServerDraft) -> Result<Server, String> {
    database.save_server(draft)
}

#[tauri::command]
fn list_server_notification_settings(
    database: State<'_, Arc<Database>>,
) -> Result<Vec<ServerNotificationSettings>, String> {
    database.list_server_notification_settings()
}

#[tauri::command]
fn save_server_notification_settings(
    database: State<'_, Arc<Database>>,
    settings: ServerNotificationSettings,
) -> Result<ServerNotificationSettings, String> {
    database.save_server_notification_settings(settings)
}

#[tauri::command]
async fn delete_server(
    database: State<'_, Arc<Database>>,
    client_identity: State<'_, remote_history::ClientIdentity>,
    server_id: String,
    revoke_ssh_access: bool,
) -> Result<RemoteCleanupResult, String> {
    let client_id = client_identity.as_str();
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, false).unwrap_or(None)
    } else {
        None
    };
    let managed_public_key = if revoke_ssh_access {
        Some(
            ssh_keys::managed_public_key(&server)?
                .ok_or("这台服务器未使用 RackTop 专用密钥，无法自动撤销免密登录")?,
        )
    } else {
        None
    };
    match remote_history::remove(
        &server,
        password.as_deref(),
        managed_public_key.as_deref(),
        client_id,
    )
    .await
    {
        Ok(()) => {
            database.delete_server(&server_id)?;
            let suffix = if revoke_ssh_access {
                "，并已撤销 RackTop 免密登录"
            } else {
                ""
            };
            Ok(RemoteCleanupResult {
                remote_cleaned: true,
                cleanup_pending: false,
                message: format!(
                    "已删除“{}”的本机记录和远端关联{}",
                    server.name, suffix
                ),
            })
        }
        Err(error) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|reason| reason.to_string())?
                .as_secs() as i64;
            database.enqueue_remote_cleanup(&server, now, &error, managed_public_key.as_deref())?;
            database.delete_server_record(&server_id, false)?;
            let scope = if revoke_ssh_access {
                "远端数据与免密授权"
            } else {
                "远端数据"
            };
            Ok(RemoteCleanupResult {
                remote_cleaned: false,
                cleanup_pending: true,
                message: format!(
                    "已删除“{}”的本地记录；{}清理将在重新连接后自动重试 24 小时",
                    server.name, scope
                ),
            })
        }
    }
}

#[tauri::command]
fn reorder_servers(database: State<'_, Arc<Database>>, server_ids: Vec<String>) -> Result<(), String> {
    database.reorder_servers(&server_ids)
}

#[tauri::command]
fn start_terminal(
    app: tauri::AppHandle,
    database: State<'_, Arc<Database>>,
    terminals: State<'_, TerminalManager>,
    server_id: String,
    columns: u16,
    rows: u16,
    gpu_index: Option<u32>,
    accelerator_vendor: Option<String>,
) -> Result<String, String> {
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, true)?
    } else {
        None
    };
    terminals.start(
        app,
        &server,
        password.as_deref(),
        columns,
        rows,
        gpu_index,
        accelerator_vendor.as_deref().unwrap_or("nvidia"),
    )
}

#[tauri::command]
fn write_terminal(
    terminals: State<'_, TerminalManager>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    terminals.write(&session_id, data.as_bytes())
}

#[tauri::command]
fn resize_terminal(
    terminals: State<'_, TerminalManager>,
    session_id: String,
    columns: u16,
    rows: u16,
) -> Result<(), String> {
    terminals.resize(&session_id, columns, rows)
}

#[tauri::command]
fn close_terminal(terminals: State<'_, TerminalManager>, session_id: String) -> Result<(), String> {
    terminals.close(&session_id)
}

#[tauri::command]
fn open_setup_terminal(script: String) -> Result<(), String> {
    if script.trim().is_empty() {
        return Err("启动配置命令为空".into());
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;

        let script_path = std::env::temp_dir().join(format!(
            "racktop-ssh-setup-{}-{}.sh",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.to_string())?
                .as_nanos(),
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&script_path)
            .map_err(|error| format!("无法创建 macOS SSH 配置脚本：{error}"))?;
        file.write_all(script.as_bytes())
            .map_err(|error| format!("无法写入 macOS SSH 配置脚本：{error}"))?;
        file.sync_all()
            .map_err(|error| format!("无法保存 macOS SSH 配置脚本：{error}"))?;

        let path = shell_quote(script_path.to_string_lossy().as_ref());
        let command = format!(
            "clear; printf '%s\\n\\n' 'RackTop SSH 密钥快速配置'; cat {path}; printf '%s\\n\\n' '正在执行…'; /bin/sh {path}; status=$?; rm -f {path}; printf '\\n%s\\n' 'RackTop SSH 配置已结束。'; exit $status"
        );
        let apple_script_command = command.replace('\\', "\\\\").replace('"', "\\\"");
        Command::new("osascript").args(["-e", &format!("tell application \"Terminal\" to activate\ntell application \"Terminal\" to do script \"{apple_script_command}\"")]).spawn().map_err(|error| format!("无法打开 macOS Terminal：{error}"))?;
    }
    #[cfg(target_os = "windows")]
    {
        let encoded = powershell_encoded_command(&script);
        let launcher = format!(
            "Start-Process powershell.exe -ArgumentList @('-NoExit','-NoProfile','-EncodedCommand','{encoded}')"
        );
        Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", &launcher])
            .spawn()
            .map_err(|error| format!("无法打开 Windows PowerShell：{error}"))?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("x-terminal-emulator")
            .args([
                "-e",
                "sh",
                "-lc",
                &format!("{}; exec \"${{SHELL:-/bin/sh}}\"", script),
            ])
            .spawn()
            .map_err(|error| format!("无法打开系统终端：{error}"))?;
    }
    Ok(())
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\\"'\\\"'"))
}

#[cfg(target_os = "windows")]
fn powershell_encoded_command(value: &str) -> String {
    let utf16_le = value
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    STANDARD.encode(utf16_le)
}

#[tauri::command]
async fn verify_ssh_setup(draft: ServerDraft) -> Result<(), String> {
    if draft.host.trim().is_empty() || draft.username.trim().is_empty() {
        return Err("请先填写主机地址和用户名".into());
    }
    let server = Server {
        id: "ssh-setup-verification".into(),
        name: draft.name,
        location: draft.location,
        host: draft.host,
        port: draft.port,
        username: draft.username,
        ssh_alias: None,
        identity_file: Some("~/.ssh/racktop_ed25519".into()),
        proxy_jump: draft.proxy_jump,
        ssh_hops: draft.ssh_hops,
        tags: Vec::new(),
        sampling_interval_seconds: 2,
        history_retention_days: 90,
        remote_history_enabled: false,
        remote_history_last_sync_at: None,
        sort_order: 0,
        auth_method: "privateKey".into(),
        status: "unknown".into(),
        last_error: None,
        last_seen_at: None,
    };
    let (mut command, target) = collector::configured_ssh_command(&server, None)?;
    command
        .arg(target)
        .arg("printf '__RACKTOP_SSH_READY__\\n'")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let output = tokio::time::timeout(std::time::Duration::from_secs(12), command.output())
        .await
        .map_err(|_| "等待 RackTop 专用密钥验证超时".to_string())?
        .map_err(|error| format!("无法启动系统 ssh：{error}"))?;
    if !output.status.success() {
        return Err(collector::classify_ssh_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    if !String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.trim() == "__RACKTOP_SSH_READY__")
    {
        return Err("专用密钥登录后未返回验证标记".into());
    }
    Ok(())
}

#[tauri::command]
async fn collect_server(
    database: State<'_, Arc<Database>>,
    logs: State<'_, InteractionLogStore>,
    client_identity: State<'_, remote_history::ClientIdentity>,
    server_id: String,
    include_processes: bool,
    include_disks: bool,
    record_history: bool,
    allow_credential_prompt: bool,
) -> Result<Snapshot, String> {
    let server = database.get_server(&server_id)?;
    let log_id = logs.begin(
        &server,
        collector::collection_display_command(
            &server,
            include_processes,
            include_disks,
            client_identity.as_str(),
        ),
    );
    let password = match if server.auth_method == "password" {
        database.get_password(&server_id, allow_credential_prompt)
    } else {
        Ok(None)
    } {
        Ok(password) => password,
        Err(error) => {
            logs.finish(log_id, 0, 0, Some(error.clone()));
            return Err(error);
        }
    };
    match collector::collect_with_password_detailed(
        &server,
        password.as_deref(),
        include_processes,
        include_disks,
        client_identity.as_str(),
    )
    .await
    {
        Ok(collected) => {
            let response_bytes = collected.response_bytes;
            let snapshot = collected.snapshot;
            let mut stored_bytes = 0u64;
            let stored = (|| -> Result<(), String> {
                database.update_status(
                    &server_id,
                    &snapshot.status,
                    snapshot.nvidia_message.as_deref(),
                    Some(snapshot.timestamp),
                )?;
                if record_history {
                    stored_bytes = serde_json::to_vec(&snapshot)
                        .map_err(|error| error.to_string())?
                        .len() as u64;
                    database.save_snapshot(&snapshot)?;
                }
                if snapshot.processes_sampled {
                    let usage_rows = database.save_local_usage(&snapshot)?;
                    stored_bytes =
                        stored_bytes.saturating_add((usage_rows as u64).saturating_mul(96));
                }
                Ok(())
            })();
            match stored {
                Ok(()) => {
                    logs.finish(log_id, response_bytes, stored_bytes, None);
                    Ok(snapshot)
                }
                Err(error) => {
                    logs.finish(log_id, response_bytes, stored_bytes, Some(error.clone()));
                    Err(error)
                }
            }
        }
        Err(error) => {
            if let Some(relay_snapshot) =
                relay::try_fetch_fallback_snapshot(database.as_ref(), &server_id).await
            {
                let mut stored_bytes = 0u64;
                let _ = database.update_status(
                    &server_id,
                    &relay_snapshot.status,
                    relay_snapshot.nvidia_message.as_deref(),
                    Some(relay_snapshot.timestamp),
                );
                if record_history {
                    stored_bytes = serde_json::to_vec(&relay_snapshot)
                        .map(|bytes| bytes.len() as u64)
                        .unwrap_or_default();
                    let _ = database.save_snapshot(&relay_snapshot);
                }
                logs.finish(log_id, stored_bytes, stored_bytes, None);
                return Ok(relay_snapshot);
            }
            logs.finish(log_id, 0, 0, Some(error.clone()));
            Err(error)
        }
    }
}

#[tauri::command]
fn list_latest_snapshots(database: State<'_, Arc<Database>>) -> Result<Vec<Snapshot>, String> {
    database.list_latest_snapshots()
}

#[tauri::command]
async fn collect_disk_usage(app: AppHandle, database: State<'_, Arc<Database>>, manager: State<'_, disk_scan::DiskScanManager>, server_id: String, mounts: Vec<String>, force: Option<bool>) -> Result<disk_scan::DiskScanState, String> {
    if mounts.len() > 16 || mounts.iter().any(|mount| !mount.starts_with('/') || mount.contains(['\n', '\r', '\0'])) {
        return Err("磁盘挂载路径无效".into());
    }
    database.get_server(&server_id)?;
    let Some(reservation) = manager.reserve(&server_id)? else {
        return Ok(database.get_disk_scan(&server_id)?.unwrap_or_else(|| disk_scan::DiskScanState::new(&server_id)));
    };
    let mut state = database.get_disk_scan(&server_id)?.unwrap_or_else(|| disk_scan::DiskScanState::new(&server_id));
    if state.running || state.queued {
        state.finish(disk_scan::MountScanStatus::ConnectionFailed, disk_scan::now());
        database.save_disk_scan(&state)?;
    }
    let mounts = state.prepare(&mounts, disk_scan::now(), force.unwrap_or(false));
    if mounts.is_empty() { return Ok(state); }
    database.save_disk_scan(&state)?;
    let response = state.clone();
    tauri::async_runtime::spawn(async move {
        use disk_scan::MountScanStatus;
        let Ok(_slot) = reservation.acquire().await else { return; };
        let database = app.state::<Arc<Database>>();
        state.queued = false;
        state.running = true;
        if database.save_disk_scan(&state).is_err() { return; }
        let credentials = database.get_server(&server_id).and_then(|server| {
            let password = if server.auth_method == "password" { database.get_password(&server_id, false)? } else { None };
            Ok((server, password))
        });
        let outcome = match credentials {
            Ok((server, password)) => collector::scan_disk_usage(&server, password.as_deref(), &mounts, |update| {
                state.apply(update);
                database.save_disk_scan(&state)
            }).await,
            Err(_) => Err(MountScanStatus::ConnectionFailed),
        };
        state.finish(outcome.err().unwrap_or(MountScanStatus::Failed), disk_scan::now());
        let _ = database.save_disk_scan(&state);
    });
    Ok(response)
}

#[tauri::command]
fn get_disk_scan(
    database: State<'_, Arc<Database>>,
    server_id: String,
) -> Result<Option<disk_scan::DiskScanState>, String> {
    database.get_disk_scan(&server_id)
}

#[tauri::command]
fn storage_maintenance_active(database: State<'_, Arc<Database>>) -> bool {
    database.is_maintenance()
}

#[tauri::command]
async fn get_history(
    app: AppHandle,
    server_id: String,
    from_timestamp: i64,
    bucket_seconds: Option<i64>,
) -> Result<Vec<HistoryPoint>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Arc<Database>>();
        match bucket_seconds.filter(|seconds| *seconds > 0) {
            Some(seconds) => database.get_compacted_history(&server_id, from_timestamp, seconds),
            None => database.get_recent_history(&server_id, from_timestamp),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn get_history_heatmap(
    app: AppHandle,
    server_id: String,
    from_timestamp: i64,
    timezone_offset_seconds: i64,
    gpu_uuids: Vec<String>,
) -> Result<Vec<HistoryHeatmapPoint>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Arc<Database>>();
        if database.is_maintenance() {
            return Err("历史数据维护中，请稍等".into());
        }
        database.get_history_heatmap(
            &server_id,
            from_timestamp,
            timezone_offset_seconds,
            &gpu_uuids,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn get_usage_distribution(
    app: AppHandle,
    server_id: String,
    from_timestamp: i64,
    requested_days: i64,
) -> Result<UsageDistribution, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let database = app.state::<Arc<Database>>();
        if database.is_maintenance() {
            return Err("历史数据维护中，请稍等".into());
        }
        database.get_usage_distribution(&server_id, from_timestamp, requested_days)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn configure_remote_history(
    database: State<'_, Arc<Database>>,
    client_identity: State<'_, remote_history::ClientIdentity>,
    server_id: String,
) -> Result<(), String> {
    let client_id = client_identity.require()?;
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, false)?
    } else {
        None
    };
    remote_history::configure(&server, password.as_deref(), client_id).await
}

#[tauri::command]
async fn sync_remote_history(
    database: State<'_, Arc<Database>>,
    server_id: String,
) -> Result<RemoteHistorySyncResult, String> {
    let mut server = database.get_server(&server_id)?;
    if !server.remote_history_enabled {
        return Ok(RemoteHistorySyncResult {
            imported_count: 0,
            latest_timestamp: server.remote_history_last_sync_at,
        });
    }
    if !database.get_settings()?.history_enabled {
        return Ok(RemoteHistorySyncResult {
            imported_count: 0,
            latest_timestamp: server.remote_history_last_sync_at,
        });
    }
    let latest_gpu_uuids = database.list_latest_gpu_uuids()?;
    let current_gpu_uuids = latest_gpu_uuids
        .get(&server_id)
        .cloned()
        .unwrap_or_default();
    if !current_gpu_uuids.is_empty() {
        let foreign_gpu_uuids: std::collections::HashSet<String> = latest_gpu_uuids
            .iter()
            .filter(|(other_server_id, _)| *other_server_id != &server_id)
            .flat_map(|(_, uuids)| uuids.iter())
            .filter(|uuid| !current_gpu_uuids.contains(*uuid))
            .cloned()
            .collect();
        database.quarantine_foreign_remote_history(&server_id, &foreign_gpu_uuids)?;
        server = database.get_server(&server_id)?;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs() as i64;
    let since = database.remote_history_cursor(&server_id, now)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, false)?
    } else {
        None
    };
    let fetched_points = remote_history::fetch(
        &server,
        password.as_deref(),
        since,
    )
    .await?;
    let usage_points = remote_history::fetch_usage(
        &server,
        password.as_deref(),
        since,
    )
    .await?;
    let points: Vec<_> = fetched_points
        .iter()
        .filter(|point| point.timestamp >= now - 31 * 86_400 && point.timestamp <= now + 300)
        .cloned()
        .collect();
    if !fetched_points.is_empty() && points.is_empty() {
        return Err("远端历史时间戳超出有效范围，请检查服务器系统时间和时区".into());
    }
    let latest_timestamp = points
        .iter()
        .map(|point| point.timestamp)
        .max()
        .or(server.remote_history_last_sync_at);
    let imported_count = database.import_remote_data(&server_id, &points, &usage_points, now)?;
    Ok(RemoteHistorySyncResult {
        imported_count,
        latest_timestamp,
    })
}

#[tauri::command]
async fn retry_remote_cleanups(
    database: State<'_, Arc<Database>>,
    client_identity: State<'_, remote_history::ClientIdentity>,
) -> Result<RemoteCleanupSweepResult, String> {
    let client_id = client_identity.require()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs() as i64;
    let mut result = RemoteCleanupSweepResult {
        cleaned_names: Vec::new(),
        pending_names: Vec::new(),
        expired_names: Vec::new(),
    };
    for task in database.list_remote_cleanup_tasks()? {
        if task.expires_at <= now {
            database
                .finish_remote_cleanup(&task.server.id, task.server.auth_method == "password")?;
            result.expired_names.push(task.server.name);
            continue;
        }
        let password = if task.server.auth_method == "password" {
            database.get_password(&task.server.id, false)?
        } else {
            None
        };
        match remote_history::remove(
            &task.server,
            password.as_deref(),
            task.managed_public_key.as_deref(),
            client_id,
        )
        .await
        {
            Ok(()) => {
                database.finish_remote_cleanup(
                    &task.server.id,
                    task.server.auth_method == "password",
                )?;
                result.cleaned_names.push(task.server.name);
            }
            Err(error) => {
                database.update_remote_cleanup_error(&task.server.id, &error)?;
                result.pending_names.push(task.server.name);
            }
        }
    }
    Ok(result)
}

#[tauri::command]
fn list_idle_reservations(database: State<'_, Arc<Database>>) -> Result<Vec<IdleReservation>, String> {
    database.list_idle_reservations()
}

#[tauri::command]
fn save_idle_reservation(
    database: State<'_, Arc<Database>>,
    reservation: IdleReservation,
) -> Result<IdleReservation, String> {
    database.save_idle_reservation(reservation)
}

#[tauri::command]
fn delete_idle_reservation(
    database: State<'_, Arc<Database>>,
    reservation_id: String,
) -> Result<(), String> {
    database.delete_idle_reservation(&reservation_id)
}

#[tauri::command]
fn list_projects(database: State<'_, Arc<Database>>) -> Result<Vec<Project>, String> {
    database.list_projects()
}

#[tauri::command]
fn save_project(database: State<'_, Arc<Database>>, draft: ProjectDraft) -> Result<Project, String> {
    database.save_project(draft)
}

#[tauri::command]
fn delete_project(database: State<'_, Arc<Database>>, project_id: String) -> Result<(), String> {
    database.delete_project(&project_id)
}

#[tauri::command]
async fn probe_project_paths(
    database: State<'_, Arc<Database>>,
    draft: ProjectDraft,
) -> Result<Vec<ProjectPathCheck>, String> {
    project_sync::probe(database.as_ref(), &draft).await
}

#[tauri::command]
async fn suggest_project_paths(
    database: State<'_, Arc<Database>>,
    server_id: String,
    query: String,
) -> Result<Vec<String>, String> {
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server.id, false)?
    } else {
        None
    };
    project_sync::suggest_paths(&server, password.as_deref(), &query).await
}

#[tauri::command]
async fn inspect_project(
    database: State<'_, Arc<Database>>,
    project_id: String,
) -> Result<Project, String> {
    let project = database.get_project(&project_id)?;
    project_sync::inspect(database.as_ref(), &project).await
}

#[tauri::command]
async fn inspect_project_source(
    database: State<'_, Arc<Database>>,
    project_id: String,
) -> Result<Project, String> {
    let project = database.get_project(&project_id)?;
    project_sync::inspect_source(database.as_ref(), &project).await
}

#[tauri::command]
async fn sync_project(
    database: State<'_, Arc<Database>>,
    project_id: String,
    target_server_id: String,
    force: bool,
) -> Result<ProjectSyncResult, String> {
    let project = database.get_project(&project_id)?;
    project_sync::sync(database.as_ref(), &project, &target_server_id, force).await
}

#[tauri::command]
fn list_project_sync_progress() -> Vec<ProjectSyncProgress> {
    project_sync::list_progress()
}

#[tauri::command]
fn cancel_project_sync(project_id: String, target_server_id: String) -> Result<(), String> {
    if project_sync::cancel(&project_id, &target_server_id) {
        Ok(())
    } else {
        Err("找不到正在运行的同步任务".into())
    }
}

#[tauri::command]
fn import_ssh_config(path: Option<String>) -> Result<Vec<ServerDraft>, String> {
    let path = path
        .map(PathBuf::from)
        .map(Ok)
        .unwrap_or_else(ssh_config::default_config_path)?;
    ssh_config::import(&path)
}

#[tauri::command]
async fn export_server_config(
    app: AppHandle,
    passphrase: String,
    kind: String,
) -> Result<Option<config_transfer::SavedExport>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let exported = config_transfer::export(app.state::<Arc<Database>>().as_ref(), &passphrase, &kind)?;
        let mut dialog = if kind == "ssh" {
            app.dialog().file().set_file_name("ssh_config")
        } else {
            app.dialog().file().add_filter("RackTop 配置包", &["json"]).set_file_name("racktop-config.json")
        };
        if let Some(window) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        let Some(path) = dialog.blocking_save_file() else { return Ok(None) };
        let path = path.into_path().map_err(|error| error.to_string())?;
        config_transfer::save_export(&path, exported).map(Some)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn prepare_server_config_import(
    app: AppHandle,
    package: String,
    passphrase: String,
) -> Result<config_transfer::TransferPreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<config_transfer::ConfigTransferState>().prepare_import(&package, &passphrase)
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
fn parse_ssh_config(content: String) -> Result<Vec<ServerDraft>, String> {
    if content.len() > 32 * 1024 * 1024 { return Err("SSH Config 超过 32 MB".into()); }
    ssh_config::parse_transfer(&content)
}

#[tauri::command]
fn read_config_transfer_file(path: String) -> Result<config_transfer::DroppedConfigFile, String> {
    config_transfer::read_dropped_file(&PathBuf::from(path))
}

#[tauri::command]
fn commit_server_config_import(
    app: AppHandle,
    database: State<'_, Arc<Database>>,
    transfer: State<'_, config_transfer::ConfigTransferState>,
    import_id: String,
    selected_indexes: Vec<usize>,
) -> Result<config_transfer::TransferResult, String> {
    let app_data_dir = app.path().app_data_dir().map_err(|error| error.to_string())?;
    transfer.commit_import(&import_id, &selected_indexes, database.as_ref(), &app_data_dir)
}

#[tauri::command]
fn discard_server_config_import(
    transfer: State<'_, config_transfer::ConfigTransferState>,
    import_id: String,
) -> Result<(), String> {
    transfer.discard_import(&import_id)
}

#[tauri::command]
fn get_settings(database: State<'_, Arc<Database>>) -> Result<AppSettings, String> {
    database.get_settings()
}

#[tauri::command]
fn save_settings(
    database: State<'_, Arc<Database>>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    if settings.default_sampling_interval_seconds < 2 {
        return Err("前台采样间隔不能短于 2 秒".into());
    }
    if settings.background_sampling_interval_seconds < 5 || settings.process_interval_seconds < 2 {
        return Err("后台采样不能短于 5 秒，进程刷新不能短于 2 秒".into());
    }
    if settings.realtime_window_minutes < 10 || settings.history_retention_days == 0 {
        return Err("实时趋势窗口至少 10 分钟，历史保存至少 1 天".into());
    }
    if !(2..=5).contains(&settings.max_cards_per_row) {
        return Err("每行最多卡片数必须为 2–5".into());
    }
    if !settings.system_memory_threshold_percent.is_finite()
        || !(80.0..=100.0).contains(&settings.system_memory_threshold_percent)
    {
        return Err("系统 MEM 告警阈值必须为 80–100%".into());
    }
    database.save_settings(&settings)?;
    Ok(settings)
}

#[tauri::command]
async fn scan_host_key(
    database: State<'_, Arc<Database>>,
    server_id: String,
) -> Result<HostKeyInfo, String> {
    let server = database.get_server(&server_id)?;
    host_key::scan(&server).await
}

#[tauri::command]
fn trust_host_key(database: State<'_, Arc<Database>>, info: HostKeyInfo) -> Result<(), String> {
    let server = database.get_server(&info.server_id)?;
    host_key::trust(&server, &info)
}

#[tauri::command]
async fn install_nvidia_driver(
    database: State<'_, Arc<Database>>,
    server_id: String,
    confirmed: bool,
) -> Result<String, String> {
    if !confirmed {
        return Err("必须在界面明确确认后才能安装驱动".into());
    }
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, true)?
    } else {
        None
    };
    collector::install_nvidia_driver(&server, password.as_deref()).await
}

#[tauri::command]
async fn terminate_process(
    database: State<'_, Arc<Database>>,
    server_id: String,
    pid: u32,
    confirmed: bool,
) -> Result<String, String> {
    if !confirmed {
        return Err("必须在界面完成二次确认后才能结束进程".into());
    }
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, true)?
    } else {
        None
    };
    collector::terminate_process_tree(&server, password.as_deref(), pid).await
}

#[tauri::command]
async fn launch_managed_run(
    database: State<'_, Arc<Database>>,
    server_id: String,
    run_id: String,
    working_directory: String,
    command: String,
    gpu_indices: Vec<u32>,
    project_log_path: Option<String>,
    accelerator_vendor: Option<String>,
) -> Result<ManagedRunLaunchResult, String> {
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, true)?
    } else {
        None
    };
    collector::launch_managed_run(
        &server,
        password.as_deref(),
        &run_id,
        &working_directory,
        &command,
        &gpu_indices,
        project_log_path.as_deref(),
        accelerator_vendor.as_deref().unwrap_or("nvidia"),
    )
    .await
}

#[tauri::command]
async fn read_managed_run_log(
    database: State<'_, Arc<Database>>,
    server_id: String,
    run_id: String,
    lines: u32,
) -> Result<String, String> {
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, true)?
    } else {
        None
    };
    collector::read_managed_run_log(&server, password.as_deref(), &run_id, lines).await
}

#[tauri::command]
async fn get_managed_run_status(
    database: State<'_, Arc<Database>>,
    server_id: String,
    run_id: String,
    pid: u32,
) -> Result<ManagedRunRemoteStatus, String> {
    let server = database.get_server(&server_id)?;
    let password = if server.auth_method == "password" {
        database.get_password(&server_id, true)?
    } else {
        None
    };
    collector::managed_run_status(&server, password.as_deref(), &run_id, pid).await
}

// -----------------------------------------------------------------------------
// Feature 1: Agent / MCP API Commands
// -----------------------------------------------------------------------------

#[tauri::command]
fn get_agent_api_config(database: State<'_, Arc<Database>>) -> Result<AgentApiConfig, String> {
    database.get_agent_api_config()
}

#[tauri::command]
async fn save_agent_api_config(
    database: State<'_, Arc<Database>>,
    api_manager: State<'_, agent_api::AgentApiManager>,
    config: AgentApiConfig,
) -> Result<AgentApiStatus, String> {
    let saved = database.save_agent_api_config(&config)?;
    if saved.enabled {
        api_manager.start(database.inner().clone(), saved).await
    } else {
        api_manager.stop();
        api_manager.status(database.as_ref())
    }
}

#[tauri::command]
async fn rotate_agent_api_token(
    database: State<'_, Arc<Database>>,
    api_manager: State<'_, agent_api::AgentApiManager>,
) -> Result<AgentApiStatus, String> {
    let saved = database.rotate_agent_api_token()?;
    if saved.enabled {
        api_manager.start(database.inner().clone(), saved).await
    } else {
        api_manager.status(database.as_ref())
    }
}

#[tauri::command]
fn get_agent_api_status(
    database: State<'_, Arc<Database>>,
    api_manager: State<'_, agent_api::AgentApiManager>,
) -> Result<AgentApiStatus, String> {
    api_manager.status(database.as_ref())
}

#[tauri::command]
fn list_agent_tools() -> Vec<agent_tools::ToolDefinition> {
    agent_tools::list_tool_definitions()
}

#[tauri::command]
async fn invoke_agent_tool(
    database: State<'_, Arc<Database>>,
    tool_name: String,
    arguments: serde_json::Value,
    allow_write: Option<bool>,
) -> Result<serde_json::Value, String> {
    agent_tools::execute_tool(
        database.as_ref(),
        &tool_name,
        arguments,
        allow_write.unwrap_or(true),
        0,
    )
    .await
}

// -----------------------------------------------------------------------------
// Feature 2: Project GPU Allocation Commands
// -----------------------------------------------------------------------------

#[tauri::command]
fn list_project_gpu_allocations(
    database: State<'_, Arc<Database>>,
    project_id: Option<String>,
    server_id: Option<String>,
    status: Option<String>,
) -> Result<Vec<ProjectGpuAllocation>, String> {
    database.list_project_gpu_allocations(
        project_id.as_deref(),
        server_id.as_deref(),
        status.as_deref(),
    )
}

#[tauri::command]
fn save_project_gpu_allocation(
    database: State<'_, Arc<Database>>,
    draft: ProjectGpuAllocationDraft,
) -> Result<ProjectGpuAllocation, String> {
    database.save_project_gpu_allocation(draft)
}

#[tauri::command]
fn delete_project_gpu_allocation(
    database: State<'_, Arc<Database>>,
    allocation_id: String,
) -> Result<(), String> {
    database.delete_project_gpu_allocation(&allocation_id)
}

#[tauri::command]
fn check_gpu_allocation_conflicts(
    database: State<'_, Arc<Database>>,
    server_id: String,
    gpu_index: u32,
    mode: String,
    exclude_allocation_id: Option<String>,
    target_project_id: Option<String>,
) -> Result<Vec<GpuAllocationConflict>, String> {
    database.check_gpu_allocation_conflicts(
        &server_id,
        gpu_index,
        &mode,
        exclude_allocation_id.as_deref(),
        target_project_id.as_deref(),
    )
}

// -----------------------------------------------------------------------------
// Feature 3: Automated Experiment Script Scanning & Runner Commands
// -----------------------------------------------------------------------------

#[tauri::command]
fn get_experiment_runner_config(
    database: State<'_, Arc<Database>>,
) -> Result<ExperimentRunnerConfig, String> {
    database.get_experiment_runner_config()
}

#[tauri::command]
fn save_experiment_runner_config(
    database: State<'_, Arc<Database>>,
    config: ExperimentRunnerConfig,
) -> Result<ExperimentRunnerConfig, String> {
    database.save_experiment_runner_config(&config)
}

#[tauri::command]
fn list_experiment_scan_sources(
    database: State<'_, Arc<Database>>,
) -> Result<Vec<ExperimentScanSource>, String> {
    database.list_experiment_scan_sources()
}

#[tauri::command]
fn save_experiment_scan_source(
    database: State<'_, Arc<Database>>,
    draft: ExperimentScanSourceDraft,
) -> Result<ExperimentScanSource, String> {
    database.save_experiment_scan_source(draft)
}

#[tauri::command]
fn delete_experiment_scan_source(
    database: State<'_, Arc<Database>>,
    source_id: String,
) -> Result<(), String> {
    database.delete_experiment_scan_source(&source_id)
}

#[tauri::command]
async fn scan_experiment_source(
    database: State<'_, Arc<Database>>,
    source_id: String,
) -> Result<ExperimentScanResult, String> {
    experiments::scan_source(database.as_ref(), &source_id).await
}

#[tauri::command]
fn list_experiment_jobs(
    database: State<'_, Arc<Database>>,
    project_id: Option<String>,
    status: Option<String>,
) -> Result<Vec<ExperimentJob>, String> {
    database.list_experiment_jobs(project_id.as_deref(), status.as_deref())
}

#[tauri::command]
fn save_experiment_job(
    database: State<'_, Arc<Database>>,
    draft: ExperimentJobDraft,
) -> Result<ExperimentJob, String> {
    database.save_experiment_job(draft)
}

#[tauri::command]
fn delete_experiment_job(
    database: State<'_, Arc<Database>>,
    job_id: String,
) -> Result<(), String> {
    database.delete_experiment_job(&job_id)
}

#[tauri::command]
async fn control_experiment_job(
    database: State<'_, Arc<Database>>,
    job_id: String,
    action: String,
) -> Result<ExperimentJob, String> {
    experiments::control_experiment_job(database.as_ref(), &job_id, &action).await
}

#[tauri::command]
async fn tick_experiment_runner(
    database: State<'_, Arc<Database>>,
    runner: State<'_, experiments::ExperimentRunnerHandle>,
    include_scan: Option<bool>,
) -> Result<ExperimentTickReport, String> {
    runner
        .tick_now(database.as_ref(), include_scan.unwrap_or(true))
        .await
}

#[tauri::command]
async fn read_experiment_log(
    database: State<'_, Arc<Database>>,
    job_id: String,
    lines: Option<u32>,
) -> Result<String, String> {
    experiments::read_experiment_log(database.as_ref(), &job_id, lines.unwrap_or(200)).await
}

// -----------------------------------------------------------------------------
// Feature 4: AI Provider Management & Task Dispatch Commands
// -----------------------------------------------------------------------------

#[tauri::command]
fn list_ai_providers(database: State<'_, Arc<Database>>) -> Result<Vec<AiProviderConfig>, String> {
    database.list_ai_providers()
}

#[tauri::command]
fn save_ai_provider(
    database: State<'_, Arc<Database>>,
    draft: AiProviderDraft,
) -> Result<AiProviderConfig, String> {
    database.save_ai_provider(draft)
}

#[tauri::command]
fn delete_ai_provider(
    database: State<'_, Arc<Database>>,
    provider_id: String,
) -> Result<(), String> {
    database.delete_ai_provider(&provider_id)
}

#[tauri::command]
async fn test_ai_provider(
    database: State<'_, Arc<Database>>,
    provider_id: String,
) -> Result<AiProviderTestResult, String> {
    ai_manager::test_ai_provider(database.as_ref(), &provider_id).await
}

#[tauri::command]
fn list_ai_tasks(
    database: State<'_, Arc<Database>>,
    limit: Option<usize>,
) -> Result<Vec<AiTaskRecord>, String> {
    database.list_ai_tasks(limit.unwrap_or(30))
}

#[tauri::command]
async fn dispatch_ai_task(
    database: State<'_, Arc<Database>>,
    request: AiDispatchRequest,
) -> Result<AiTaskRecord, String> {
    ai_manager::dispatch_ai_task(database.as_ref(), request, 0).await
}

// -----------------------------------------------------------------------------
// Feature 5: Offline / SSH-Free Telemetry Relay Commands
// -----------------------------------------------------------------------------

#[tauri::command]
fn list_relay_channels(
    database: State<'_, Arc<Database>>,
) -> Result<Vec<RelayChannelConfig>, String> {
    database.list_relay_channels()
}

#[tauri::command]
fn save_relay_channel(
    database: State<'_, Arc<Database>>,
    draft: RelayChannelDraft,
) -> Result<RelayChannelConfig, String> {
    database.save_relay_channel(draft)
}

#[tauri::command]
fn delete_relay_channel(
    database: State<'_, Arc<Database>>,
    channel_id: String,
) -> Result<(), String> {
    database.delete_relay_channel(&channel_id)
}

#[tauri::command]
async fn sync_relay_channel(
    database: State<'_, Arc<Database>>,
    channel_id: String,
) -> Result<RelaySyncResult, String> {
    relay::sync_channel(database.as_ref(), &channel_id).await
}

#[tauri::command]
async fn push_relay_snapshot(
    database: State<'_, Arc<Database>>,
    channel_id: String,
    snapshot: CompactRelaySnapshot,
) -> Result<(), String> {
    relay::push_snapshot_to_channel(database.as_ref(), &channel_id, &snapshot).await
}

#[tauri::command]
fn generate_relay_agent_script(
    database: State<'_, Arc<Database>>,
    channel_id: String,
    server_key: String,
) -> Result<RelayAgentScriptBundle, String> {
    let channel = database.get_relay_channel(&channel_id)?;
    relay::generate_relay_agent_script(&channel, &server_key)
}

// -----------------------------------------------------------------------------
// Feature 6: Multi-Account Codex & Antigravity Agent Hub Commands
// -----------------------------------------------------------------------------

#[tauri::command]
fn list_agent_accounts(
    database: State<'_, Arc<Database>>,
    vendor: Option<String>,
) -> Result<Vec<AgentAccountConfig>, String> {
    database.list_agent_accounts(vendor.as_deref())
}

#[tauri::command]
fn save_agent_account(
    database: State<'_, Arc<Database>>,
    draft: AgentAccountDraft,
) -> Result<AgentAccountConfig, String> {
    database.save_agent_account(draft)
}

#[tauri::command]
fn delete_agent_account(
    database: State<'_, Arc<Database>>,
    account_id: String,
) -> Result<(), String> {
    database.delete_agent_account(&account_id)
}

#[tauri::command]
fn get_agent_usage_summary(
    database: State<'_, Arc<Database>>,
) -> Result<AgentUsageSummary, String> {
    agent_hub::build_usage_summary(database.as_ref())
}

#[tauri::command]
async fn refresh_agent_account_usage(
    database: State<'_, Arc<Database>>,
    account_id: String,
) -> Result<AgentAccountConfig, String> {
    agent_hub::refresh_agent_account_usage(database.as_ref(), &account_id).await
}

#[tauri::command]
async fn refresh_all_agent_usage(
    database: State<'_, Arc<Database>>,
) -> Result<AgentUsageSummary, String> {
    agent_hub::refresh_all_agent_usage(database.as_ref()).await
}

#[tauri::command]
fn route_agent_account(
    database: State<'_, Arc<Database>>,
    request: AgentRouteRequest,
) -> Result<AgentRouteDecision, String> {
    agent_hub::route_agent_account(database.as_ref(), &request)
}

#[tauri::command]
fn list_agent_dialogues(
    database: State<'_, Arc<Database>>,
    limit: Option<usize>,
) -> Result<Vec<AgentDialogueSession>, String> {
    database.list_agent_dialogues(limit.unwrap_or(20))
}

#[tauri::command]
async fn run_agent_dialogue(
    database: State<'_, Arc<Database>>,
    request: AgentDialogueRequest,
) -> Result<AgentDialogueSession, String> {
    agent_hub::run_agent_dialogue(database.as_ref(), request).await
}

fn tray_pixel(rgba: &mut [u8], width: usize, x: usize, y: usize, alpha: u8) {
    if x >= width || y >= 18 {
        return;
    }
    let index = (y * width + x) * 4;
    rgba[index..index + 4].copy_from_slice(&[0, 0, 0, alpha]);
}

fn tray_rect(
    rgba: &mut [u8],
    width: usize,
    x: usize,
    y: usize,
    rect_width: usize,
    rect_height: usize,
    alpha: u8,
) {
    for draw_y in y..y + rect_height {
        for draw_x in x..x + rect_width {
            tray_pixel(rgba, width, draw_x, draw_y, alpha);
        }
    }
}

const TRAY_DIGITS: [[u8; 15]; 10] = [
    [1, 1, 1, 1, 0, 1, 1, 0, 1, 1, 0, 1, 1, 1, 1],
    [0, 1, 0, 1, 1, 0, 0, 1, 0, 0, 1, 0, 1, 1, 1],
    [1, 1, 1, 0, 0, 1, 1, 1, 1, 1, 0, 0, 1, 1, 1],
    [1, 1, 1, 0, 0, 1, 0, 1, 1, 0, 0, 1, 1, 1, 1],
    [1, 0, 1, 1, 0, 1, 1, 1, 1, 0, 0, 1, 0, 0, 1],
    [1, 1, 1, 1, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 1],
    [1, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 1, 1, 1, 1],
    [1, 1, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 0, 1, 0],
    [1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1],
    [1, 1, 1, 1, 0, 1, 1, 1, 1, 0, 0, 1, 1, 1, 1],
];

fn tray_digit(rgba: &mut [u8], width: usize, x: usize, value: usize, alpha: u8) {
    for (index, pixel) in TRAY_DIGITS[value].iter().enumerate() {
        if *pixel == 0 {
            continue;
        }
        tray_rect(
            rgba,
            width,
            x + (index % 3) * 2,
            4 + (index / 3) * 2,
            2,
            2,
            alpha,
        );
    }
}

fn tray_count(rgba: &mut [u8], width: usize, x: usize, count: usize, alpha: u8) {
    let count = count.min(99);
    if count >= 10 {
        tray_digit(rgba, width, x, count / 10, alpha);
        tray_digit(rgba, width, x + 8, count % 10, alpha);
    } else {
        tray_digit(rgba, width, x + 4, count, alpha);
    }
}

fn render_tray_image(
    mode: &str,
    reservation_pending: usize,
    process_warnings: usize,
) -> (Vec<u8>, u32, u32) {
    let expanded = mode == "expanded";
    let width = if expanded { 78usize } else { 18usize };
    let mut rgba = vec![0u8; width * 18 * 4];

    if !expanded && reservation_pending + process_warnings > 0 {
        tray_rect(&mut rgba, width, 13, 2, 3, 3, 255);
    }
    if expanded {
        let reservation_alpha = if reservation_pending > 0 { 255 } else { 76 };
        let process_alpha = if process_warnings > 0 { 255 } else { 76 };

        // Bell and its fixed-width two-digit counter.
        tray_rect(&mut rgba, width, 22, 3, 5, 1, reservation_alpha);
        tray_rect(&mut rgba, width, 20, 5, 1, 6, reservation_alpha);
        tray_rect(&mut rgba, width, 28, 5, 1, 6, reservation_alpha);
        tray_rect(&mut rgba, width, 21, 11, 7, 2, reservation_alpha);
        tray_rect(&mut rgba, width, 24, 14, 2, 1, reservation_alpha);
        tray_count(&mut rgba, width, 31, reservation_pending, reservation_alpha);

        // Terminal window with an exclamation mark and its warning counter.
        tray_rect(&mut rgba, width, 49, 4, 11, 1, process_alpha);
        tray_rect(&mut rgba, width, 49, 5, 1, 9, process_alpha);
        tray_rect(&mut rgba, width, 59, 5, 1, 9, process_alpha);
        tray_rect(&mut rgba, width, 49, 13, 11, 1, process_alpha);
        tray_rect(&mut rgba, width, 54, 7, 2, 4, process_alpha);
        tray_rect(&mut rgba, width, 54, 12, 2, 1, process_alpha);
        tray_count(&mut rgba, width, 62, process_warnings, process_alpha);
    }
    // Render at 2x so the menu bar keeps an 18-point height on Retina displays.
    let output_width = width * 2;
    let mut output = vec![0; output_width * 36 * 4];
    for y in 0..36 {
        for x in 0..output_width {
            let src = ((y / 2) * width + x / 2) * 4;
            let dst = (y * output_width + x) * 4;
            output[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
    #[cfg(target_os = "macos")]
    let logo = include_bytes!("../icons/tray/macos-template.rgba");
    #[cfg(not(target_os = "macos"))]
    let logo = include_bytes!("../icons/tray/color.rgba");
    for y in 0..36 {
        for x in 0..36 {
            // Keep the existing compact-mode alert badge above the logo.
            if !expanded
                && reservation_pending + process_warnings > 0
                && (26..32).contains(&x)
                && (4..10).contains(&y)
            {
                continue;
            }
            let src = (y * 36 + x) * 4;
            let dst = (y * output_width + x) * 4;
            output[dst..dst + 4].copy_from_slice(&logo[src..src + 4]);
        }
    }
    (output, output_width as u32, 36)
}

fn tray_image(mode: &str, reservation_pending: usize, process_warnings: usize) -> Image<'static> {
    let (rgba, width, height) = render_tray_image(mode, reservation_pending, process_warnings);
    #[cfg(target_os = "windows")]
    let rgba = tray_theme::colorize(rgba, width as usize, tray_theme::system_uses_dark_taskbar());
    Image::new_owned(rgba, width, height)
}

#[cfg(test)]
mod tray_image_tests {
    use super::render_tray_image;

    #[test]
    fn tray_assets_have_transparent_edges_and_a_real_wave_cutout() {
        let mask = include_bytes!("../icons/tray/macos-template.rgba");
        let color = include_bytes!("../icons/tray/color.rgba");
        assert_eq!(mask.len(), 36 * 36 * 4);
        assert_eq!(color.len(), mask.len());
        let alpha = |x: usize, y: usize| mask[(y * 36 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(9, 9), 255);
        assert_eq!(alpha(9, 19), 0, "wave must expose the background");
        assert_eq!(color[3], 0, "no white border outside the logo");
        assert!(color.chunks_exact(4).any(|p| p[3] > 200 && p[2] > p[0]));
    }

    #[test]
    fn compact_and_expanded_images_keep_stable_dimensions() {
        let (compact, compact_width, compact_height) = render_tray_image("compact", 0, 0);
        let (compact_alert, alert_width, alert_height) = render_tray_image("compact", 1, 2);
        let (expanded, expanded_width, expanded_height) = render_tray_image("expanded", 0, 0);
        let (expanded_alert, expanded_alert_width, expanded_alert_height) =
            render_tray_image("expanded", 12, 3);

        assert_eq!((compact_width, compact_height), (36, 36));
        assert_eq!((alert_width, alert_height), (36, 36));
        assert_eq!((expanded_width, expanded_height), (156, 36));
        assert_eq!((expanded_alert_width, expanded_alert_height), (156, 36));
        assert_ne!(compact, compact_alert);
        assert_eq!(expanded.len(), expanded_alert.len());
        assert_ne!(expanded, expanded_alert);
    }
}

fn build_tray_menu(
    app: &AppHandle,
    reservation_pending: usize,
    process_warnings: usize,
) -> Result<Menu<tauri::Wry>, Box<dyn std::error::Error>> {
    let open = MenuItemBuilder::with_id("open", "打开 RackTop").build(app)?;
    let reservations = MenuItemBuilder::with_id(
        "reservations",
        format!("预约待处理  {}", reservation_pending),
    )
    .build(app)?;
    let processes = MenuItemBuilder::with_id(
        "mine-processes",
        format!("我的进程异常  {}", process_warnings),
    )
    .build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "退出").build(app)?;
    Ok(MenuBuilder::new(app)
        .item(&open)
        .separator()
        .items(&[&reservations, &processes])
        .separator()
        .item(&quit)
        .build()?)
}

#[cfg(target_os = "macos")]
fn build_application_menu(app: &AppHandle) -> Result<Menu<tauri::Wry>, Box<dyn std::error::Error>> {
    let about = MenuItemBuilder::with_id("menu-about", "关于 RackTop").build(app)?;
    let settings = MenuItemBuilder::with_id("menu-settings", "设置…")
        .accelerator("CmdOrCtrl+,")
        .build(app)?;
    let quit = MenuItemBuilder::with_id("menu-quit", "退出 RackTop")
        .accelerator("CmdOrCtrl+Q")
        .build(app)?;
    let racktop = SubmenuBuilder::new(app, "RackTop")
        .items(&[&about, &settings])
        .separator()
        .item(&quit)
        .build()?;

    let edit = SubmenuBuilder::new(app, "编辑")
        .undo_with_text("撤销")
        .redo_with_text("重做")
        .separator()
        .cut_with_text("剪切")
        .copy_with_text("复制")
        .paste_with_text("粘贴")
        .select_all_with_text("全选")
        .build()?;

    let add_server = MenuItemBuilder::with_id("menu-add-server", "添加服务器…")
        .accelerator("CmdOrCtrl+N")
        .build(app)?;
    let import_config =
        MenuItemBuilder::with_id("menu-import-config", "导入 SSH Config…").build(app)?;
    let refresh_all = MenuItemBuilder::with_id("menu-refresh-all", "刷新全部服务器")
        .accelerator("CmdOrCtrl+R")
        .build(app)?;
    let servers = SubmenuBuilder::new(app, "服务器")
        .items(&[&add_server, &import_config])
        .separator()
        .item(&refresh_all)
        .build()?;

    let fleet = MenuItemBuilder::with_id("menu-view-fleet", "算力总览")
        .accelerator("CmdOrCtrl+1")
        .build(app)?;
    let idle = MenuItemBuilder::with_id("menu-view-idle", "空闲算力")
        .accelerator("CmdOrCtrl+2")
        .build(app)?;
    let mine = MenuItemBuilder::with_id("menu-view-mine", "我的进程")
        .accelerator("CmdOrCtrl+3")
        .build(app)?;
    let logs = MenuItemBuilder::with_id("menu-view-logs", "日志")
        .accelerator("CmdOrCtrl+L")
        .build(app)?;
    let view = SubmenuBuilder::new(app, "查看")
        .items(&[&fleet, &idle, &mine])
        .separator()
        .item(&logs)
        .build()?;

    let window = SubmenuBuilder::with_id(app, WINDOW_SUBMENU_ID, "窗口")
        .minimize_with_text("最小化")
        .maximize_with_text("缩放")
        .fullscreen_with_text("进入全屏幕")
        .separator()
        .bring_all_to_front_with_text("全部置于顶层")
        .build()?;

    let guide = MenuItemBuilder::with_id("menu-help-guide", "使用说明").build(app)?;
    let project = MenuItemBuilder::with_id("menu-help-project", "打开项目主页").build(app)?;
    let help = SubmenuBuilder::with_id(app, HELP_SUBMENU_ID, "帮助")
        .items(&[&guide, &project])
        .build()?;

    Ok(MenuBuilder::new(app)
        .items(&[&racktop, &edit, &servers, &view, &window, &help])
        .build()?)
}

#[derive(Default)]
struct TraySummaryState(Mutex<Option<(String, usize, usize)>>);

#[tauri::command]
fn update_tray_summary(
    app: AppHandle,
    mode: String,
    reservation_pending: usize,
    process_warnings: usize,
) -> Result<(), String> {
    let mode = if mode == "expanded" {
        "expanded"
    } else {
        "compact"
    };
    let state = app.state::<TraySummaryState>();
    let mut previous = state.0.lock().map_err(|error| error.to_string())?;
    let next = (mode.to_string(), reservation_pending, process_warnings);
    if previous.as_ref() == Some(&next) {
        return Ok(());
    }
    let counts_changed = previous.as_ref().is_none_or(|(_, reservations, warnings)| {
        *reservations != reservation_pending || *warnings != process_warnings
    });
    let tray = app
        .tray_by_id("racktop-tray")
        .ok_or("找不到 RackTop 菜单栏图标")?;
    // Replacing an unchanged native menu dismisses it while the user is reading it.
    if counts_changed {
        let menu = build_tray_menu(&app, reservation_pending, process_warnings)
            .map_err(|error| error.to_string())?;
        tray.set_menu(Some(menu))
            .map_err(|error| error.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        let state = app.state::<tray_theme::WindowsTrayState>();
        *state.0.lock().map_err(|error| error.to_string())? =
            (mode.to_string(), reservation_pending, process_warnings);
    }
    tray.set_icon_with_as_template(
        Some(tray_image(mode, reservation_pending, process_warnings)),
        cfg!(target_os = "macos"),
    )
    .map_err(|error| error.to_string())?;
    tray.set_tooltip(Some(&format!(
        "RackTop · 预约待处理 {} · 我的进程异常 {}",
        reservation_pending, process_warnings
    )))
    .map_err(|error| error.to_string())?;
    *previous = Some(next);
    Ok(())
}

#[tauri::command]
fn window_minimize(window: tauri::WebviewWindow) -> Result<(), String> {
    window.minimize().map_err(|error| error.to_string())
}

#[tauri::command]
fn window_toggle_maximize(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.is_maximized().map_err(|error| error.to_string())? {
        window.unmaximize().map_err(|error| error.to_string())
    } else {
        window.maximize().map_err(|error| error.to_string())
    }
}

#[tauri::command]
fn window_close(window: tauri::WebviewWindow, terminals: State<'_, TerminalManager>) -> Result<(), String> {
    terminals.close_all();
    window.close().map_err(|error| error.to_string())
}

mod notification_activation;

pub fn run() {
    let builder = tauri::Builder::default().manage(notification_activation::PendingActivation::new());
    // Register before other plugins and setup so duplicates cannot start collectors.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _| {
        #[cfg(windows)]
        notification_activation::forward(app, _args.into_iter().skip(1));
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));
    builder
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            if let Err(error) = process_lifetime::install() {
                eprintln!("Windows 子进程生命周期隔离未启用：{error}");
            }
            let app_data = std::env::var("RACKTOP_DATA_DIR")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
                .map(Ok)
                .unwrap_or_else(|| {
                    app.path()
                        .app_data_dir()
                        .map_err(|error| Box::<dyn std::error::Error>::from(error))
                })?;
            let database = Arc::new(Database::open(&app_data.join("racktop.sqlite")).map_err(
                |error| Box::<dyn std::error::Error>::from(std::io::Error::other(error)),
            )?);
            let client_identity = remote_history::ClientIdentity::load_or_create(&app_data)
                .unwrap_or_else(|error| remote_history::ClientIdentity::unavailable(&error));
            let api_manager = agent_api::AgentApiManager::default();
            let runner_handle = experiments::ExperimentRunnerHandle::default();
            runner_handle.spawn_background(database.clone());
            app.manage(database.clone());
            app.manage(api_manager);
            app.manage(runner_handle);
            app.manage(client_identity);
            app.manage(config_transfer::ConfigTransferState::default());
            app.manage(TerminalManager::default());
            app.manage(disk_scan::DiskScanManager::default());
            app.manage(InteractionLogStore::default());
            #[cfg(target_os = "windows")]
            app.manage(tray_theme::WindowsTrayState::default());

            if let Ok(agent_config) = database.get_agent_api_config() {
                if agent_config.enabled {
                    let api_app = app.handle().clone();
                    let api_db = database.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = api_app
                            .state::<agent_api::AgentApiManager>()
                            .start(api_db, agent_config)
                            .await;
                    });
                }
            }

            app.state::<Arc<Database>>().set_maintenance(true);

            #[cfg(target_os = "windows")]
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_decorations(false);
                let _ = window.unmaximize();
                let _ =
                    window.set_size(tauri::Size::Logical(tauri::LogicalSize::new(1500.0, 900.0)));
            }

            #[cfg(target_os = "macos")]
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unmaximize();
                let _ =
                    window.set_size(tauri::Size::Logical(tauri::LogicalSize::new(1320.0, 820.0)));
            }

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }

            // Large SQLite VACUUM operations must never delay the first paint.
            // Run best-effort cleanup after the window is visible; a locked
            // database is harmless and will be retried on the next launch.
            let maintenance_handle = app.handle().clone();
            let maintenance_path = app_data.join("racktop.sqlite");
            std::thread::spawn(move || {
                if let Err(error) = Database::migrate_usage_in_background(&maintenance_path) {
                    eprintln!("Deferred usage migration skipped: {error}");
                } else if let Err(error) = maintenance_handle
                    .state::<Arc<Database>>()
                    .reclaim_storage_space()
                {
                    eprintln!("Deferred storage cleanup skipped: {error}");
                }
                maintenance_handle
                    .state::<Arc<Database>>()
                    .set_maintenance(false);
            });

            #[cfg(target_os = "macos")]
            app.set_menu(build_application_menu(&app.handle())?)?;

            app.manage(TraySummaryState(Mutex::new(Some(("compact".into(), 0, 0)))));
            let menu = build_tray_menu(&app.handle(), 0, 0)?;
            TrayIconBuilder::with_id("racktop-tray")
                .icon(tray_image("compact", 0, 0))
                .icon_as_template(cfg!(target_os = "macos"))
                .show_menu_on_left_click(!cfg!(target_os = "windows"))
                .on_tray_icon_event(|tray, event| {
                    #[cfg(target_os = "windows")]
                    if matches!(
                        event,
                        tauri::tray::TrayIconEvent::Click {
                            button: tauri::tray::MouseButton::Left,
                            button_state: tauri::tray::MouseButtonState::Up,
                            ..
                        }
                    ) {
                        if let Some(window) = tray.app_handle().get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.unminimize();
                            let _ = window.set_focus();
                        }
                    }
                    #[cfg(not(target_os = "windows"))]
                    let _ = (tray, event);
                })
                .tooltip("RackTop · GPU 与 CPU 监控")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" | "reservations" | "mine-processes" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                        let _ = app.emit("tray-action", event.id().as_ref());
                    }
                    "quit" => {
                        app.state::<agent_api::AgentApiManager>().stop();
                        app.state::<TerminalManager>().close_all();
                        app.exit(0)
                    }
                    _ => {}
                })
                .build(app)?;
            #[cfg(target_os = "windows")]
            tray_theme::watch_system_theme(app.handle().clone());
            Ok(())
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "menu-quit" => {
                app.state::<agent_api::AgentApiManager>().stop();
                app.state::<TerminalManager>().close_all();
                app.exit(0);
            }
            id if id.starts_with("menu-") => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
                let _ = app.emit("app-menu-action", id);
            }
            _ => {}
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                window.app_handle().state::<TerminalManager>().close_all();
            }
        })
        .invoke_handler(tauri::generate_handler![
            #[cfg(target_os = "linux")]
            linux_app_update::check_linux_app_update,
            app_update::install_windows_update,
            list_servers,
            save_server,
            notification_activation::send_server_notification,
            notification_activation::take_notification_activation,
            list_server_notification_settings,
            save_server_notification_settings,
            delete_server,
            retry_remote_cleanups,
            reorder_servers,
            start_terminal,
            write_terminal,
            resize_terminal,
            close_terminal,
            open_setup_terminal,
            verify_ssh_setup,
            collect_server,
            collect_disk_usage,
            get_disk_scan,
            list_latest_snapshots,
            get_interaction_log_summary,
            get_history,
            storage_maintenance_active,
            get_history_heatmap,
            get_usage_distribution,
            configure_remote_history,
            sync_remote_history,
            list_idle_reservations,
            save_idle_reservation,
            delete_idle_reservation,
            list_projects,
            save_project,
            delete_project,
            probe_project_paths,
            suggest_project_paths,
            inspect_project,
            inspect_project_source,
            sync_project,
            list_project_sync_progress,
            cancel_project_sync,
            import_ssh_config,
            parse_ssh_config,
            read_config_transfer_file,
            export_server_config,
            prepare_server_config_import,
            commit_server_config_import,
            discard_server_config_import,
            get_settings,
            save_settings,
            scan_host_key,
            trust_host_key,
            install_nvidia_driver,
            terminate_process,
            launch_managed_run,
            read_managed_run_log,
            get_managed_run_status,
            get_agent_api_config,
            save_agent_api_config,
            rotate_agent_api_token,
            get_agent_api_status,
            list_agent_tools,
            invoke_agent_tool,
            list_project_gpu_allocations,
            save_project_gpu_allocation,
            delete_project_gpu_allocation,
            check_gpu_allocation_conflicts,
            get_experiment_runner_config,
            save_experiment_runner_config,
            list_experiment_scan_sources,
            save_experiment_scan_source,
            delete_experiment_scan_source,
            scan_experiment_source,
            list_experiment_jobs,
            save_experiment_job,
            delete_experiment_job,
            control_experiment_job,
            tick_experiment_runner,
            read_experiment_log,
            list_ai_providers,
            save_ai_provider,
            delete_ai_provider,
            test_ai_provider,
            list_ai_tasks,
            dispatch_ai_task,
            list_relay_channels,
            save_relay_channel,
            delete_relay_channel,
            sync_relay_channel,
            push_relay_snapshot,
            generate_relay_agent_script,
            list_agent_accounts,
            save_agent_account,
            delete_agent_account,
            get_agent_usage_summary,
            refresh_agent_account_usage,
            refresh_all_agent_usage,
            route_agent_account,
            list_agent_dialogues,
            run_agent_dialogue,
            update_tray_summary,
            window_minimize,
            window_toggle_maximize,
            window_close
        ])
        .run(tauri::generate_context!())
        .expect("RackTop 启动失败");
}

#[cfg(test)]
mod ascend_tests;
