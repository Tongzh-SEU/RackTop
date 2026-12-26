use crate::models::{
    AgentAccountConfig, AgentAccountDraft, AgentApiConfig, AgentDialogueSession, AiProviderConfig,
    AiProviderDraft, AiTaskRecord, ExperimentJob, ExperimentJobDraft, ExperimentRunnerConfig,
    ExperimentScanSource, ExperimentScanSourceDraft, GpuAllocationConflict, ProjectGpuAllocation,
    ProjectGpuAllocationDraft, RelayChannelConfig, RelayChannelDraft,
};
use crate::storage::Database;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

fn now_unix() -> Result<i64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .map_err(|error| error.to_string())
}

fn blank_to_none(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    })
}

fn mask_secret_preview(secret: &str) -> String {
    let trimmed = secret.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 6 {
        return "••••••".into();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••{suffix}")
}

fn uses_isolated_secret_store(db_dir: &std::path::Path) -> bool {
    if std::env::var_os("RACKTOP_DATA_DIR").is_some()
        || std::env::var_os("RACKTOP_ISOLATED_SECRETS").is_some()
        || cfg!(test)
    {
        return true;
    }
    let text = db_dir.to_string_lossy();
    text.contains("/tmp/") || text.contains("/var/folders/") || text.contains("scratch")
}

fn secret_store_path(db_dir: &std::path::Path) -> PathBuf {
    db_dir.join(".racktop-ai-secrets.json")
}

fn read_isolated_secrets(db_dir: &std::path::Path) -> Result<HashMap<String, String>, String> {
    let path = secret_store_path(db_dir);
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let content = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    serde_json::from_str(&content).map_err(|error| error.to_string())
}

fn write_isolated_secrets(
    db_dir: &std::path::Path,
    secrets: &HashMap<String, String>,
) -> Result<(), String> {
    let path = secret_store_path(db_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let payload = serde_json::to_string_pretty(secrets).map_err(|error| error.to_string())?;
    std::fs::write(&path, payload).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn ai_keyring_account(provider_id: &str) -> String {
    format!("racktop-ai-provider:{provider_id}")
}

pub(crate) fn init_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS project_gpu_allocations (
                id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                server_id TEXT NOT NULL,
                gpu_index INTEGER NOT NULL,
                gpu_uuid TEXT,
                gpu_name TEXT,
                mode TEXT NOT NULL DEFAULT 'exclusive',
                status TEXT NOT NULL DEFAULT 'active',
                priority INTEGER NOT NULL DEFAULT 100,
                assigned_by TEXT NOT NULL DEFAULT 'user',
                note TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_gpu_alloc_project ON project_gpu_allocations(project_id);
             CREATE INDEX IF NOT EXISTS idx_gpu_alloc_server_gpu ON project_gpu_allocations(server_id, gpu_index);
             CREATE TABLE IF NOT EXISTS experiment_scan_sources (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                project_id TEXT,
                source_type TEXT NOT NULL DEFAULT 'remote_ssh',
                server_id TEXT,
                path TEXT NOT NULL,
                pattern TEXT NOT NULL DEFAULT 'racktop-experiments.json,exp_*.sh,run_*.sh,experiment_*.sh',
                execution_target TEXT NOT NULL DEFAULT 'ssh',
                default_gpu_count INTEGER NOT NULL DEFAULT 1,
                use_project_allocations INTEGER NOT NULL DEFAULT 1,
                ai_on_failure INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 1,
                last_scanned_at INTEGER,
                last_error TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS experiment_jobs (
                id TEXT PRIMARY KEY,
                project_id TEXT,
                source_id TEXT,
                source_key TEXT,
                name TEXT NOT NULL,
                script_path TEXT,
                working_directory TEXT NOT NULL,
                command TEXT NOT NULL,
                env_json TEXT NOT NULL DEFAULT '{}',
                execution_target TEXT NOT NULL DEFAULT 'ssh',
                server_id TEXT,
                gpu_indices_json TEXT NOT NULL DEFAULT '[]',
                gpu_count INTEGER NOT NULL DEFAULT 1,
                use_project_allocations INTEGER NOT NULL DEFAULT 1,
                priority INTEGER NOT NULL DEFAULT 100,
                depends_on_json TEXT NOT NULL DEFAULT '[]',
                status TEXT NOT NULL DEFAULT 'queued',
                retry_count INTEGER NOT NULL DEFAULT 0,
                max_retries INTEGER NOT NULL DEFAULT 0,
                ai_on_failure INTEGER NOT NULL DEFAULT 1,
                ai_provider_id TEXT,
                ai_diagnosis TEXT,
                ai_task_id TEXT,
                run_id TEXT,
                pid INTEGER,
                log_path TEXT,
                last_log_excerpt TEXT,
                exit_code INTEGER,
                error_message TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                started_at INTEGER,
                finished_at INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_experiments_status ON experiment_jobs(status, priority DESC, created_at ASC);
             CREATE INDEX IF NOT EXISTS idx_experiments_project ON experiment_jobs(project_id);
             CREATE INDEX IF NOT EXISTS idx_experiments_source_key ON experiment_jobs(source_id, source_key);
             CREATE TABLE IF NOT EXISTS ai_providers (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                protocol TEXT NOT NULL DEFAULT 'openai_compatible',
                base_url TEXT NOT NULL,
                model TEXT NOT NULL,
                api_key_env_var TEXT,
                has_api_key INTEGER NOT NULL DEFAULT 0,
                api_key_preview TEXT,
                temperature REAL NOT NULL DEFAULT 0.2,
                max_tokens INTEGER NOT NULL DEFAULT 2048,
                timeout_seconds INTEGER NOT NULL DEFAULT 60,
                system_prompt TEXT,
                is_default INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1,
                allow_tool_execution INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS ai_tasks (
                id TEXT PRIMARY KEY,
                provider_id TEXT NOT NULL,
                provider_name TEXT NOT NULL,
                model TEXT NOT NULL,
                trigger TEXT NOT NULL DEFAULT 'user',
                execution_mode TEXT NOT NULL DEFAULT 'execute',
                prompt TEXT NOT NULL,
                context_summary TEXT,
                project_id TEXT,
                experiment_id TEXT,
                status TEXT NOT NULL,
                response_text TEXT,
                tool_calls_json TEXT NOT NULL DEFAULT '[]',
                error TEXT,
                created_at INTEGER NOT NULL,
                finished_at INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_ai_tasks_created ON ai_tasks(created_at DESC);
             CREATE TABLE IF NOT EXISTS relay_channels (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                provider TEXT NOT NULL DEFAULT 'github_repo',
                enabled INTEGER NOT NULL DEFAULT 1,
                auto_fallback_on_ssh_error INTEGER NOT NULL DEFAULT 1,
                poll_interval_seconds INTEGER NOT NULL DEFAULT 60,
                stale_after_seconds INTEGER NOT NULL DEFAULT 240,
                repo_owner TEXT,
                repo_name TEXT,
                branch TEXT NOT NULL DEFAULT 'racktop-telemetry',
                path_prefix TEXT NOT NULL DEFAULT 'snapshots',
                gist_id TEXT,
                endpoint_url TEXT,
                token_env_var TEXT,
                has_token INTEGER NOT NULL DEFAULT 0,
                token_preview TEXT,
                server_mappings_json TEXT NOT NULL DEFAULT '[]',
                last_sync_at INTEGER,
                last_error TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS agent_accounts (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                vendor TEXT NOT NULL,
                auth_mode TEXT NOT NULL DEFAULT 'api_key',
                protocol TEXT NOT NULL DEFAULT 'openai_compatible',
                base_url TEXT NOT NULL,
                model TEXT NOT NULL,
                usage_source TEXT NOT NULL DEFAULT 'metered_only',
                session_dir TEXT,
                usage_api_url TEXT,
                api_key_env_var TEXT,
                has_api_key INTEGER NOT NULL DEFAULT 0,
                api_key_preview TEXT,
                capability_tags_json TEXT NOT NULL DEFAULT '[]',
                priority INTEGER NOT NULL DEFAULT 100,
                monthly_budget_usd REAL NOT NULL DEFAULT 0,
                window_token_limit INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1,
                session_used_percent REAL NOT NULL DEFAULT 0,
                weekly_used_percent REAL NOT NULL DEFAULT 0,
                remaining_percent REAL NOT NULL DEFAULT 100,
                session_reset_at INTEGER,
                weekly_reset_at INTEGER,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                cached_tokens INTEGER NOT NULL DEFAULT 0,
                estimated_cost_usd REAL NOT NULL DEFAULT 0,
                model_quotas_json TEXT NOT NULL DEFAULT '[]',
                health_status TEXT NOT NULL DEFAULT 'healthy',
                last_synced_at INTEGER,
                last_error TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_agent_accounts_vendor ON agent_accounts(vendor, enabled, priority DESC);
             CREATE TABLE IF NOT EXISTS agent_dialogues (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                mode TEXT NOT NULL DEFAULT 'master_delegate',
                routing_mode TEXT NOT NULL DEFAULT 'auto_quota',
                master_account_id TEXT,
                codex_account_id TEXT,
                antigravity_account_id TEXT,
                project_id TEXT,
                goal TEXT NOT NULL,
                status TEXT NOT NULL,
                turns_json TEXT NOT NULL DEFAULT '[]',
                final_summary TEXT,
                total_tokens INTEGER NOT NULL DEFAULT 0,
                total_cost_usd REAL NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                finished_at INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_agent_dialogues_created ON agent_dialogues(created_at DESC);",
        )
        .map_err(|error| error.to_string())
}

impl Database {
    // -------------------------------------------------------------------------
    // Feature 1: Agent API / MCP Configuration
    // -------------------------------------------------------------------------

    pub fn get_agent_api_config(&self) -> Result<AgentApiConfig, String> {
        let existing: Option<AgentApiConfig> = self.with_connection(|connection| {
            let json: Option<String> = connection
                .query_row(
                    "SELECT value_json FROM settings WHERE key='agent_api'",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|error| error.to_string())?;
            json.map(|value| serde_json::from_str(&value).map_err(|error| error.to_string()))
                .transpose()
        })?;
        let mut config = existing.unwrap_or_default();
        if config.auth_token.trim().is_empty() {
            config.auth_token = format!("rtk_{}", Uuid::new_v4().simple());
            self.save_agent_api_config(&config)?;
        }
        Ok(config)
    }

    pub fn save_agent_api_config(&self, config: &AgentApiConfig) -> Result<AgentApiConfig, String> {
        let host = config.bind_host.trim();
        if host != "127.0.0.1" && host != "localhost" && host != "::1" {
            return Err("出于安全考虑，Agent API 仅允许绑定本机地址（127.0.0.1 / localhost / ::1）".into());
        }
        let mut normalized = config.clone();
        normalized.bind_host = host.to_string();
        if normalized.auth_token.trim().is_empty() {
            normalized.auth_token = format!("rtk_{}", Uuid::new_v4().simple());
        }
        let json = serde_json::to_string(&normalized).map_err(|error| error.to_string())?;
        self.with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO settings(key,value_json) VALUES('agent_api',?1)
                     ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",
                    [json],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })?;
        Ok(normalized)
    }

    pub fn rotate_agent_api_token(&self) -> Result<AgentApiConfig, String> {
        let mut config = self.get_agent_api_config()?;
        config.auth_token = format!("rtk_{}", Uuid::new_v4().simple());
        self.save_agent_api_config(&config)
    }

    // -------------------------------------------------------------------------
    // Feature 2: Project GPU Allocations (Exact Server + GPU Index CRUD)
    // -------------------------------------------------------------------------

    pub fn list_project_gpu_allocations(
        &self,
        project_id: Option<&str>,
        server_id: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<ProjectGpuAllocation>, String> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,project_id,server_id,gpu_index,gpu_uuid,gpu_name,mode,status,priority,assigned_by,note,created_at,updated_at
                     FROM project_gpu_allocations
                     ORDER BY priority DESC, server_id ASC, gpu_index ASC, created_at ASC",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    Ok(ProjectGpuAllocation {
                        id: row.get(0)?,
                        project_id: row.get(1)?,
                        server_id: row.get(2)?,
                        gpu_index: row.get::<_, i64>(3)?.max(0) as u32,
                        gpu_uuid: row.get(4)?,
                        gpu_name: row.get(5)?,
                        mode: row.get(6)?,
                        status: row.get(7)?,
                        priority: row.get(8)?,
                        assigned_by: row.get(9)?,
                        note: row.get(10)?,
                        created_at: row.get(11)?,
                        updated_at: row.get(12)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows
                .into_iter()
                .filter(|item| {
                    project_id.is_none_or(|id| item.project_id == id)
                        && server_id.is_none_or(|id| item.server_id == id)
                        && status.is_none_or(|value| item.status == value)
                })
                .collect())
        })
    }

    pub fn get_project_gpu_allocation(&self, id: &str) -> Result<ProjectGpuAllocation, String> {
        self.list_project_gpu_allocations(None, None, None)?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("显卡分配记录不存在：{id}"))
    }

    pub fn check_gpu_allocation_conflicts(
        &self,
        server_id: &str,
        gpu_index: u32,
        mode: &str,
        exclude_allocation_id: Option<&str>,
        target_project_id: Option<&str>,
    ) -> Result<Vec<GpuAllocationConflict>, String> {
        let allocations = self.list_project_gpu_allocations(None, Some(server_id), Some("active"))?;
        let projects: HashMap<String, String> = self
            .list_projects()?
            .into_iter()
            .map(|project| (project.id, project.name))
            .collect();
        let mut conflicts = Vec::new();
        for existing in allocations {
            if existing.gpu_index != gpu_index {
                continue;
            }
            if exclude_allocation_id == Some(existing.id.as_str()) {
                continue;
            }
            let same_project = target_project_id == Some(existing.project_id.as_str());
            if same_project || mode == "exclusive" || existing.mode == "exclusive" {
                let project_name = projects.get(&existing.project_id).cloned();
                let label = project_name.as_deref().unwrap_or(&existing.project_id);
                let reason = if same_project {
                    format!("项目“{label}”已分配此服务器的 GPU {gpu_index}")
                } else if existing.mode == "exclusive" {
                    format!("GPU {gpu_index} 已被项目“{label}”独占分配")
                } else {
                    format!("请求独占 GPU {gpu_index}，但项目“{label}”当前正在共享使用")
                };
                conflicts.push(GpuAllocationConflict {
                    server_id: existing.server_id,
                    gpu_index: existing.gpu_index,
                    existing_allocation_id: existing.id,
                    existing_project_id: existing.project_id,
                    existing_project_name: project_name,
                    mode: existing.mode,
                    reason,
                });
            }
        }
        Ok(conflicts)
    }

    pub fn save_project_gpu_allocation(
        &self,
        draft: ProjectGpuAllocationDraft,
    ) -> Result<ProjectGpuAllocation, String> {
        let project = self.get_project(&draft.project_id)?;
        if project.kind != "project" {
            return Err("只能为“项目”类型的条目分配显卡，数据集和模型不支持直接分配显卡".into());
        }
        self.get_server(&draft.server_id)?;
        let mode = draft.mode.trim().to_string();
        if !matches!(mode.as_str(), "exclusive" | "shared") {
            return Err("显卡分配模式无效，必须为 exclusive 或 shared".into());
        }
        let status = draft
            .status
            .clone()
            .unwrap_or_else(|| "active".into())
            .trim()
            .to_string();
        if !matches!(status.as_str(), "active" | "paused" | "released") {
            return Err("显卡分配状态无效，必须为 active、paused 或 released".into());
        }
        let assigned_by = blank_to_none(draft.assigned_by).unwrap_or_else(|| "user".into());
        let priority = draft.priority.unwrap_or(100);

        if status == "active" {
            let conflicts = self.check_gpu_allocation_conflicts(
                &draft.server_id,
                draft.gpu_index,
                &mode,
                draft.id.as_deref(),
                Some(&draft.project_id),
            )?;
            if !conflicts.is_empty() {
                if draft.force_reassign {
                    for conflict in &conflicts {
                        if conflict.existing_project_id != draft.project_id {
                            self.delete_project_gpu_allocation(&conflict.existing_allocation_id)?;
                        } else {
                            return Err(conflict.reason.clone());
                        }
                    }
                } else {
                    return Err(conflicts
                        .iter()
                        .map(|item| item.reason.as_str())
                        .collect::<Vec<_>>()
                        .join("；"));
                }
            }
        }

        // Auto-enrich GPU UUID & name from latest snapshot when not explicitly provided.
        let mut gpu_uuid = blank_to_none(draft.gpu_uuid);
        let mut gpu_name = blank_to_none(draft.gpu_name);
        if gpu_uuid.is_none() || gpu_name.is_none() {
            if let Ok(snapshots) = self.list_latest_snapshots() {
                if let Some(gpu) = snapshots
                    .into_iter()
                    .find(|snapshot| snapshot.server_id == draft.server_id)
                    .and_then(|snapshot| {
                        snapshot
                            .gpus
                            .into_iter()
                            .find(|gpu| gpu.index == draft.gpu_index)
                    })
                {
                    if gpu_uuid.is_none() {
                        gpu_uuid = Some(gpu.uuid);
                    }
                    if gpu_name.is_none() {
                        gpu_name = Some(gpu.name);
                    }
                }
            }
        }

        let now = now_unix()?;
        let id = draft
            .id
            .and_then(|value| {
                let trimmed = value.trim().to_string();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let note = blank_to_none(draft.note);
        let created_at = self.with_connection(|connection| {
            let existing_created: Option<i64> = connection
                .query_row(
                    "SELECT created_at FROM project_gpu_allocations WHERE id=?1",
                    [&id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|error| error.to_string())?;
            let created_at = existing_created.unwrap_or(now);
            connection
                .execute(
                    "INSERT INTO project_gpu_allocations
                     (id,project_id,server_id,gpu_index,gpu_uuid,gpu_name,mode,status,priority,assigned_by,note,created_at,updated_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
                     ON CONFLICT(id) DO UPDATE SET
                       project_id=excluded.project_id,
                       server_id=excluded.server_id,
                       gpu_index=excluded.gpu_index,
                       gpu_uuid=excluded.gpu_uuid,
                       gpu_name=excluded.gpu_name,
                       mode=excluded.mode,
                       status=excluded.status,
                       priority=excluded.priority,
                       assigned_by=excluded.assigned_by,
                       note=excluded.note,
                       updated_at=excluded.updated_at",
                    params![
                        id,
                        draft.project_id,
                        draft.server_id,
                        draft.gpu_index as i64,
                        gpu_uuid,
                        gpu_name,
                        mode,
                        status,
                        priority,
                        assigned_by,
                        note,
                        created_at,
                        now
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(created_at)
        })?;

        Ok(ProjectGpuAllocation {
            id,
            project_id: draft.project_id,
            server_id: draft.server_id,
            gpu_index: draft.gpu_index,
            gpu_uuid,
            gpu_name,
            mode,
            status,
            priority,
            assigned_by,
            note,
            created_at,
            updated_at: now,
        })
    }

    pub fn delete_project_gpu_allocation(&self, id: &str) -> Result<(), String> {
        self.with_connection(|connection| {
            let affected = connection
                .execute("DELETE FROM project_gpu_allocations WHERE id=?1", [id])
                .map_err(|error| error.to_string())?;
            if affected == 0 {
                return Err(format!("显卡分配记录不存在：{id}"));
            }
            Ok(())
        })
    }

    // -------------------------------------------------------------------------
    // Feature 3: Experiment Scan Sources, Runner Config & Jobs
    // -------------------------------------------------------------------------

    pub fn get_experiment_runner_config(&self) -> Result<ExperimentRunnerConfig, String> {
        self.with_connection(|connection| {
            let json: Option<String> = connection
                .query_row(
                    "SELECT value_json FROM settings WHERE key='experiment_runner'",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|error| error.to_string())?;
            json.map(|value| serde_json::from_str(&value).map_err(|error| error.to_string()))
                .transpose()
                .map(|value| value.unwrap_or_default())
        })
    }

    pub fn save_experiment_runner_config(
        &self,
        config: &ExperimentRunnerConfig,
    ) -> Result<ExperimentRunnerConfig, String> {
        if config.poll_interval_seconds < 2 {
            return Err("实验轮询间隔不能短于 2 秒".into());
        }
        if config.scan_interval_seconds < 5 {
            return Err("实验目录扫描间隔不能短于 5 秒".into());
        }
        if config.max_concurrent_runs == 0 || config.max_concurrent_runs > 32 {
            return Err("最大并发实验数必须为 1–32".into());
        }
        let json = serde_json::to_string(config).map_err(|error| error.to_string())?;
        self.with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO settings(key,value_json) VALUES('experiment_runner',?1)
                     ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json",
                    [json],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })?;
        Ok(config.clone())
    }

    pub fn list_experiment_scan_sources(&self) -> Result<Vec<ExperimentScanSource>, String> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,name,project_id,source_type,server_id,path,pattern,execution_target,default_gpu_count,use_project_allocations,ai_on_failure,enabled,last_scanned_at,last_error,created_at,updated_at
                     FROM experiment_scan_sources ORDER BY created_at DESC",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    Ok(ExperimentScanSource {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        project_id: row.get(2)?,
                        source_type: row.get(3)?,
                        server_id: row.get(4)?,
                        path: row.get(5)?,
                        pattern: row.get(6)?,
                        execution_target: row.get(7)?,
                        default_gpu_count: row.get::<_, i64>(8)?.max(0) as u32,
                        use_project_allocations: row.get::<_, i64>(9)? != 0,
                        ai_on_failure: row.get::<_, i64>(10)? != 0,
                        enabled: row.get::<_, i64>(11)? != 0,
                        last_scanned_at: row.get(12)?,
                        last_error: row.get(13)?,
                        created_at: row.get(14)?,
                        updated_at: row.get(15)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows)
        })
    }

    pub fn save_experiment_scan_source(
        &self,
        draft: ExperimentScanSourceDraft,
    ) -> Result<ExperimentScanSource, String> {
        let name = draft.name.trim().to_string();
        let path = draft.path.trim().to_string();
        if name.is_empty() || path.is_empty() {
            return Err("扫描源名称和路径不能为空".into());
        }
        if !matches!(draft.source_type.as_str(), "local_dir" | "remote_ssh") {
            return Err("扫描源类型无效，必须为 local_dir 或 remote_ssh".into());
        }
        if !matches!(draft.execution_target.as_str(), "ssh" | "local_sandbox") {
            return Err("执行目标无效，必须为 ssh 或 local_sandbox".into());
        }
        if draft.source_type == "remote_ssh" && blank_to_none(draft.server_id.clone()).is_none() {
            return Err("远端 SSH 扫描源必须指定服务器".into());
        }
        if let Some(ref project_id) = blank_to_none(draft.project_id.clone()) {
            self.get_project(project_id)?;
        }
        let server_id = blank_to_none(draft.server_id);
        if let Some(ref sid) = server_id {
            self.get_server(sid)?;
        }
        let project_id = blank_to_none(draft.project_id);
        let pattern = if draft.pattern.trim().is_empty() {
            "racktop-experiments.json,exp_*.sh,run_*.sh,experiment_*.sh".into()
        } else {
            draft.pattern.trim().to_string()
        };
        let now = now_unix()?;
        let id = draft
            .id
            .and_then(|value| {
                let trimmed = value.trim().to_string();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let (created_at, last_scanned_at, last_error) = self.with_connection(|connection| {
            let existing: Option<(i64, Option<i64>, Option<String>)> = connection
                .query_row(
                    "SELECT created_at,last_scanned_at,last_error FROM experiment_scan_sources WHERE id=?1",
                    [&id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(|error| error.to_string())?;
            let (created_at, last_scanned_at, last_error) =
                existing.unwrap_or((now, None, None));
            connection
                .execute(
                    "INSERT INTO experiment_scan_sources
                     (id,name,project_id,source_type,server_id,path,pattern,execution_target,default_gpu_count,use_project_allocations,ai_on_failure,enabled,last_scanned_at,last_error,created_at,updated_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
                     ON CONFLICT(id) DO UPDATE SET
                       name=excluded.name,
                       project_id=excluded.project_id,
                       source_type=excluded.source_type,
                       server_id=excluded.server_id,
                       path=excluded.path,
                       pattern=excluded.pattern,
                       execution_target=excluded.execution_target,
                       default_gpu_count=excluded.default_gpu_count,
                       use_project_allocations=excluded.use_project_allocations,
                       ai_on_failure=excluded.ai_on_failure,
                       enabled=excluded.enabled,
                       updated_at=excluded.updated_at",
                    params![
                        id,
                        name,
                        project_id,
                        draft.source_type,
                        server_id,
                        path,
                        pattern,
                        draft.execution_target,
                        draft.default_gpu_count as i64,
                        draft.use_project_allocations as i64,
                        draft.ai_on_failure as i64,
                        draft.enabled as i64,
                        last_scanned_at,
                        last_error,
                        created_at,
                        now
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok((created_at, last_scanned_at, last_error))
        })?;
        Ok(ExperimentScanSource {
            id,
            name,
            project_id,
            source_type: draft.source_type,
            server_id,
            path,
            pattern,
            execution_target: draft.execution_target,
            default_gpu_count: draft.default_gpu_count,
            use_project_allocations: draft.use_project_allocations,
            ai_on_failure: draft.ai_on_failure,
            enabled: draft.enabled,
            last_scanned_at,
            last_error,
            created_at,
            updated_at: now,
        })
    }

    pub fn update_experiment_scan_source_status(
        &self,
        source_id: &str,
        scanned_at: i64,
        last_error: Option<&str>,
    ) -> Result<(), String> {
        self.with_connection(|connection| {
            connection
                .execute(
                    "UPDATE experiment_scan_sources SET last_scanned_at=?2,last_error=?3,updated_at=?2 WHERE id=?1",
                    params![source_id, scanned_at, last_error],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }

    pub fn delete_experiment_scan_source(&self, id: &str) -> Result<(), String> {
        self.with_connection(|connection| {
            connection
                .execute("DELETE FROM experiment_scan_sources WHERE id=?1", [id])
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }

    pub fn list_experiment_jobs(
        &self,
        project_id: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<ExperimentJob>, String> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,project_id,source_id,source_key,name,script_path,working_directory,command,env_json,execution_target,server_id,gpu_indices_json,gpu_count,use_project_allocations,priority,depends_on_json,status,retry_count,max_retries,ai_on_failure,ai_provider_id,ai_diagnosis,ai_task_id,run_id,pid,log_path,last_log_excerpt,exit_code,error_message,created_at,updated_at,started_at,finished_at
                     FROM experiment_jobs
                     ORDER BY priority DESC, created_at ASC",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    let env_json: String = row.get(8)?;
                    let gpu_indices_json: String = row.get(11)?;
                    let depends_on_json: String = row.get(15)?;
                    Ok(ExperimentJob {
                        id: row.get(0)?,
                        project_id: row.get(1)?,
                        source_id: row.get(2)?,
                        source_key: row.get(3)?,
                        name: row.get(4)?,
                        script_path: row.get(5)?,
                        working_directory: row.get(6)?,
                        command: row.get(7)?,
                        env: serde_json::from_str(&env_json).unwrap_or_default(),
                        execution_target: row.get(9)?,
                        server_id: row.get(10)?,
                        gpu_indices: serde_json::from_str(&gpu_indices_json).unwrap_or_default(),
                        gpu_count: row.get::<_, i64>(12)?.max(0) as u32,
                        use_project_allocations: row.get::<_, i64>(13)? != 0,
                        priority: row.get(14)?,
                        depends_on: serde_json::from_str(&depends_on_json).unwrap_or_default(),
                        status: row.get(16)?,
                        retry_count: row.get::<_, i64>(17)?.max(0) as u32,
                        max_retries: row.get::<_, i64>(18)?.max(0) as u32,
                        ai_on_failure: row.get::<_, i64>(19)? != 0,
                        ai_provider_id: row.get(20)?,
                        ai_diagnosis: row.get(21)?,
                        ai_task_id: row.get(22)?,
                        run_id: row.get(23)?,
                        pid: row.get::<_, Option<i64>>(24)?.map(|v| v.max(0) as u32),
                        log_path: row.get(25)?,
                        last_log_excerpt: row.get(26)?,
                        exit_code: row.get(27)?,
                        error_message: row.get(28)?,
                        created_at: row.get(29)?,
                        updated_at: row.get(30)?,
                        started_at: row.get(31)?,
                        finished_at: row.get(32)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows
                .into_iter()
                .filter(|job| {
                    project_id.is_none_or(|id| job.project_id.as_deref() == Some(id))
                        && status.is_none_or(|value| job.status == value)
                })
                .collect())
        })
    }

    pub fn get_experiment_job(&self, id: &str) -> Result<ExperimentJob, String> {
        self.list_experiment_jobs(None, None)?
            .into_iter()
            .find(|job| job.id == id)
            .ok_or_else(|| format!("实验任务不存在：{id}"))
    }

    pub fn find_experiment_by_source_key(
        &self,
        source_id: &str,
        source_key: &str,
    ) -> Result<Option<ExperimentJob>, String> {
        Ok(self
            .list_experiment_jobs(None, None)?
            .into_iter()
            .find(|job| {
                job.source_id.as_deref() == Some(source_id)
                    && job.source_key.as_deref() == Some(source_key)
            }))
    }

    pub fn save_experiment_job(&self, draft: ExperimentJobDraft) -> Result<ExperimentJob, String> {
        let name = draft.name.trim().to_string();
        let command = draft.command.trim().to_string();
        let working_directory = draft.working_directory.trim().to_string();
        if name.is_empty() || command.is_empty() || working_directory.is_empty() {
            return Err("实验名称、工作目录和执行命令不能为空".into());
        }
        if !matches!(draft.execution_target.as_str(), "ssh" | "local_sandbox") {
            return Err("执行目标无效，必须为 ssh 或 local_sandbox".into());
        }
        let status = draft
            .status
            .clone()
            .unwrap_or_else(|| "queued".into())
            .trim()
            .to_string();
        if !matches!(
            status.as_str(),
            "queued" | "running" | "completed" | "failed" | "paused" | "cancelled" | "needs_ai"
        ) {
            return Err(format!("实验状态无效：{status}"));
        }
        let now = now_unix()?;
        let id = draft
            .id
            .and_then(|value| {
                let trimmed = value.trim().to_string();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let existing = self
            .list_experiment_jobs(None, None)?
            .into_iter()
            .find(|job| job.id == id);
        let job = ExperimentJob {
            id,
            project_id: blank_to_none(draft.project_id),
            source_id: blank_to_none(draft.source_id),
            source_key: blank_to_none(draft.source_key),
            name,
            script_path: blank_to_none(draft.script_path),
            working_directory,
            command,
            env: draft.env,
            execution_target: draft.execution_target,
            server_id: blank_to_none(draft.server_id),
            gpu_indices: draft.gpu_indices,
            gpu_count: draft.gpu_count,
            use_project_allocations: draft.use_project_allocations,
            priority: draft.priority,
            depends_on: draft.depends_on,
            status,
            retry_count: existing.as_ref().map(|item| item.retry_count).unwrap_or(0),
            max_retries: draft.max_retries,
            ai_on_failure: draft.ai_on_failure,
            ai_provider_id: blank_to_none(draft.ai_provider_id),
            ai_diagnosis: existing.as_ref().and_then(|item| item.ai_diagnosis.clone()),
            ai_task_id: existing.as_ref().and_then(|item| item.ai_task_id.clone()),
            run_id: existing.as_ref().and_then(|item| item.run_id.clone()),
            pid: existing.as_ref().and_then(|item| item.pid),
            log_path: existing.as_ref().and_then(|item| item.log_path.clone()),
            last_log_excerpt: existing
                .as_ref()
                .and_then(|item| item.last_log_excerpt.clone()),
            exit_code: existing.as_ref().and_then(|item| item.exit_code),
            error_message: existing.as_ref().and_then(|item| item.error_message.clone()),
            created_at: existing.as_ref().map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
            started_at: existing.as_ref().and_then(|item| item.started_at),
            finished_at: existing.as_ref().and_then(|item| item.finished_at),
        };
        self.persist_experiment_job(&job)?;
        Ok(job)
    }

    pub fn persist_experiment_job(&self, job: &ExperimentJob) -> Result<(), String> {
        let env_json = serde_json::to_string(&job.env).map_err(|error| error.to_string())?;
        let gpu_indices_json =
            serde_json::to_string(&job.gpu_indices).map_err(|error| error.to_string())?;
        let depends_on_json =
            serde_json::to_string(&job.depends_on).map_err(|error| error.to_string())?;
        self.with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO experiment_jobs
                     (id,project_id,source_id,source_key,name,script_path,working_directory,command,env_json,execution_target,server_id,gpu_indices_json,gpu_count,use_project_allocations,priority,depends_on_json,status,retry_count,max_retries,ai_on_failure,ai_provider_id,ai_diagnosis,ai_task_id,run_id,pid,log_path,last_log_excerpt,exit_code,error_message,created_at,updated_at,started_at,finished_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33)
                     ON CONFLICT(id) DO UPDATE SET
                       project_id=excluded.project_id,
                       source_id=excluded.source_id,
                       source_key=excluded.source_key,
                       name=excluded.name,
                       script_path=excluded.script_path,
                       working_directory=excluded.working_directory,
                       command=excluded.command,
                       env_json=excluded.env_json,
                       execution_target=excluded.execution_target,
                       server_id=excluded.server_id,
                       gpu_indices_json=excluded.gpu_indices_json,
                       gpu_count=excluded.gpu_count,
                       use_project_allocations=excluded.use_project_allocations,
                       priority=excluded.priority,
                       depends_on_json=excluded.depends_on_json,
                       status=excluded.status,
                       retry_count=excluded.retry_count,
                       max_retries=excluded.max_retries,
                       ai_on_failure=excluded.ai_on_failure,
                       ai_provider_id=excluded.ai_provider_id,
                       ai_diagnosis=excluded.ai_diagnosis,
                       ai_task_id=excluded.ai_task_id,
                       run_id=excluded.run_id,
                       pid=excluded.pid,
                       log_path=excluded.log_path,
                       last_log_excerpt=excluded.last_log_excerpt,
                       exit_code=excluded.exit_code,
                       error_message=excluded.error_message,
                       updated_at=excluded.updated_at,
                       started_at=excluded.started_at,
                       finished_at=excluded.finished_at",
                    params![
                        job.id,
                        job.project_id,
                        job.source_id,
                        job.source_key,
                        job.name,
                        job.script_path,
                        job.working_directory,
                        job.command,
                        env_json,
                        job.execution_target,
                        job.server_id,
                        gpu_indices_json,
                        job.gpu_count as i64,
                        job.use_project_allocations as i64,
                        job.priority,
                        depends_on_json,
                        job.status,
                        job.retry_count as i64,
                        job.max_retries as i64,
                        job.ai_on_failure as i64,
                        job.ai_provider_id,
                        job.ai_diagnosis,
                        job.ai_task_id,
                        job.run_id,
                        job.pid.map(|value| value as i64),
                        job.log_path,
                        job.last_log_excerpt,
                        job.exit_code,
                        job.error_message,
                        job.created_at,
                        job.updated_at,
                        job.started_at,
                        job.finished_at,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }

    pub fn delete_experiment_job(&self, id: &str) -> Result<(), String> {
        self.with_connection(|connection| {
            let affected = connection
                .execute("DELETE FROM experiment_jobs WHERE id=?1", [id])
                .map_err(|error| error.to_string())?;
            if affected == 0 {
                return Err(format!("实验任务不存在：{id}"));
            }
            Ok(())
        })
    }

    // -------------------------------------------------------------------------
    // Feature 4: AI Provider Management & Task Records
    // -------------------------------------------------------------------------

    pub fn list_ai_providers(&self) -> Result<Vec<AiProviderConfig>, String> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,name,protocol,base_url,model,api_key_env_var,has_api_key,api_key_preview,temperature,max_tokens,timeout_seconds,system_prompt,is_default,enabled,allow_tool_execution,created_at,updated_at
                     FROM ai_providers ORDER BY is_default DESC, created_at ASC",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    Ok(AiProviderConfig {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        protocol: row.get(2)?,
                        base_url: row.get(3)?,
                        model: row.get(4)?,
                        api_key_env_var: row.get(5)?,
                        has_api_key: row.get::<_, i64>(6)? != 0,
                        api_key_preview: row.get(7)?,
                        temperature: row.get::<_, f64>(8)? as f32,
                        max_tokens: row.get::<_, i64>(9)?.max(1) as u32,
                        timeout_seconds: row.get::<_, i64>(10)?.max(5) as u64,
                        system_prompt: row.get(11)?,
                        is_default: row.get::<_, i64>(12)? != 0,
                        enabled: row.get::<_, i64>(13)? != 0,
                        allow_tool_execution: row.get::<_, i64>(14)? != 0,
                        created_at: row.get(15)?,
                        updated_at: row.get(16)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows)
        })
    }

    pub fn get_ai_provider(&self, id: &str) -> Result<AiProviderConfig, String> {
        self.list_ai_providers()?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("AI 接入配置不存在：{id}"))
    }

    pub fn resolve_ai_provider(&self, provider_id: Option<&str>) -> Result<AiProviderConfig, String> {
        let providers = self.list_ai_providers()?;
        if let Some(id) = provider_id.filter(|value| !value.trim().is_empty()) {
            let found = providers
                .into_iter()
                .find(|item| item.id == id)
                .ok_or_else(|| format!("指定的 AI 接入配置不存在：{id}"))?;
            if !found.enabled {
                return Err(format!("AI 接入配置“{}”当前已禁用", found.name));
            }
            return Ok(found);
        }
        providers
            .iter()
            .find(|item| item.enabled && item.is_default)
            .or_else(|| providers.iter().find(|item| item.enabled))
            .cloned()
            .ok_or_else(|| "尚未配置可用的 AI 接入提供方，请先在“AI 接入管理”中添加并启用".into())
    }

    pub fn save_ai_provider(&self, draft: AiProviderDraft) -> Result<AiProviderConfig, String> {
        let name = draft.name.trim().to_string();
        let base_url = draft.base_url.trim().trim_end_matches('/').to_string();
        let model = draft.model.trim().to_string();
        if name.is_empty() || base_url.is_empty() || model.is_empty() {
            return Err("AI 接入名称、API 地址和模型名称不能为空".into());
        }
        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            return Err("AI API 地址必须以 http:// 或 https:// 开头".into());
        }
        if !matches!(
            draft.protocol.as_str(),
            "openai_compatible" | "anthropic" | "gemini"
        ) {
            return Err("AI 协议无效，支持 openai_compatible、anthropic 或 gemini".into());
        }
        let now = now_unix()?;
        let id = draft
            .id
            .and_then(|value| {
                let trimmed = value.trim().to_string();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let existing = self
            .list_ai_providers()?
            .into_iter()
            .find(|item| item.id == id);

        let mut has_api_key = existing.as_ref().map(|item| item.has_api_key).unwrap_or(false);
        let mut api_key_preview = existing
            .as_ref()
            .and_then(|item| item.api_key_preview.clone());

        if draft.clear_api_key {
            self.delete_ai_provider_secret(&id)?;
            has_api_key = false;
            api_key_preview = None;
        } else if let Some(secret) = blank_to_none(draft.api_key) {
            self.store_ai_provider_secret(&id, &secret)?;
            has_api_key = true;
            api_key_preview = Some(mask_secret_preview(&secret));
        }

        let api_key_env_var = blank_to_none(draft.api_key_env_var);
        let system_prompt = blank_to_none(draft.system_prompt);
        let temperature = draft.temperature.clamp(0.0, 2.0);
        let max_tokens = draft.max_tokens.clamp(64, 65_536);
        let timeout_seconds = draft.timeout_seconds.clamp(5, 600);
        let created_at = existing.as_ref().map(|item| item.created_at).unwrap_or(now);

        // If this is the very first enabled provider, make it default automatically.
        let existing_any = !self.list_ai_providers()?.is_empty();
        let is_default = draft.is_default || (!existing_any && draft.enabled);

        self.with_connection(|connection| {
            if is_default {
                connection
                    .execute("UPDATE ai_providers SET is_default=0", [])
                    .map_err(|error| error.to_string())?;
            }
            connection
                .execute(
                    "INSERT INTO ai_providers
                     (id,name,protocol,base_url,model,api_key_env_var,has_api_key,api_key_preview,temperature,max_tokens,timeout_seconds,system_prompt,is_default,enabled,allow_tool_execution,created_at,updated_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
                     ON CONFLICT(id) DO UPDATE SET
                       name=excluded.name,
                       protocol=excluded.protocol,
                       base_url=excluded.base_url,
                       model=excluded.model,
                       api_key_env_var=excluded.api_key_env_var,
                       has_api_key=excluded.has_api_key,
                       api_key_preview=excluded.api_key_preview,
                       temperature=excluded.temperature,
                       max_tokens=excluded.max_tokens,
                       timeout_seconds=excluded.timeout_seconds,
                       system_prompt=excluded.system_prompt,
                       is_default=excluded.is_default,
                       enabled=excluded.enabled,
                       allow_tool_execution=excluded.allow_tool_execution,
                       updated_at=excluded.updated_at",
                    params![
                        id,
                        name,
                        draft.protocol,
                        base_url,
                        model,
                        api_key_env_var,
                        has_api_key as i64,
                        api_key_preview,
                        temperature as f64,
                        max_tokens as i64,
                        timeout_seconds as i64,
                        system_prompt,
                        is_default as i64,
                        draft.enabled as i64,
                        draft.allow_tool_execution as i64,
                        created_at,
                        now
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })?;

        Ok(AiProviderConfig {
            id,
            name,
            protocol: draft.protocol,
            base_url,
            model,
            api_key_env_var,
            has_api_key,
            api_key_preview,
            temperature,
            max_tokens,
            timeout_seconds,
            system_prompt,
            is_default,
            enabled: draft.enabled,
            allow_tool_execution: draft.allow_tool_execution,
            created_at,
            updated_at: now,
        })
    }

    pub fn delete_ai_provider(&self, id: &str) -> Result<(), String> {
        let _ = self.delete_ai_provider_secret(id);
        self.with_connection(|connection| {
            let affected = connection
                .execute("DELETE FROM ai_providers WHERE id=?1", [id])
                .map_err(|error| error.to_string())?;
            if affected == 0 {
                return Err(format!("AI 接入配置不存在：{id}"));
            }
            Ok(())
        })
    }

    pub fn store_ai_provider_secret(&self, provider_id: &str, secret: &str) -> Result<(), String> {
        let db_dir = self.data_dir();
        if uses_isolated_secret_store(&db_dir) {
            let mut map = read_isolated_secrets(&db_dir)?;
            map.insert(provider_id.to_string(), secret.to_string());
            return write_isolated_secrets(&db_dir, &map);
        }
        let account = ai_keyring_account(provider_id);
        match keyring::Entry::new("com.racktop.desktop", &account)
            .and_then(|entry| entry.set_password(secret))
        {
            Ok(()) => Ok(()),
            Err(_) => {
                // Fallback to 0600 file inside app data dir if keyring is unavailable (e.g. headless Linux).
                let mut map = read_isolated_secrets(&db_dir)?;
                map.insert(provider_id.to_string(), secret.to_string());
                write_isolated_secrets(&db_dir, &map)
            }
        }
    }

    pub fn load_ai_provider_secret(
        &self,
        provider: &AiProviderConfig,
    ) -> Result<Option<String>, String> {
        let db_dir = self.data_dir();
        if uses_isolated_secret_store(&db_dir) {
            let map = read_isolated_secrets(&db_dir)?;
            if let Some(secret) = map.get(&provider.id).filter(|s| !s.trim().is_empty()) {
                return Ok(Some(secret.clone()));
            }
        } else {
            let account = ai_keyring_account(&provider.id);
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &account) {
                if let Ok(secret) = entry.get_password() {
                    if !secret.trim().is_empty() {
                        return Ok(Some(secret));
                    }
                }
            }
            if let Ok(map) = read_isolated_secrets(&db_dir) {
                if let Some(secret) = map.get(&provider.id).filter(|s| !s.trim().is_empty()) {
                    return Ok(Some(secret.clone()));
                }
            }
        }
        if let Some(ref env_var) = provider.api_key_env_var {
            if let Ok(value) = std::env::var(env_var) {
                if !value.trim().is_empty() {
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }

    pub fn delete_ai_provider_secret(&self, provider_id: &str) -> Result<(), String> {
        let db_dir = self.data_dir();
        if let Ok(mut map) = read_isolated_secrets(&db_dir) {
            if map.remove(provider_id).is_some() {
                let _ = write_isolated_secrets(&db_dir, &map);
            }
        }
        if !uses_isolated_secret_store(&db_dir) {
            let account = ai_keyring_account(provider_id);
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &account) {
                let _ = entry.delete_credential();
            }
        }
        Ok(())
    }

    pub fn list_ai_tasks(&self, limit: usize) -> Result<Vec<AiTaskRecord>, String> {
        let limit = limit.clamp(1, 200) as i64;
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,provider_id,provider_name,model,trigger,execution_mode,prompt,context_summary,project_id,experiment_id,status,response_text,tool_calls_json,error,created_at,finished_at
                     FROM ai_tasks ORDER BY created_at DESC LIMIT ?1",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([limit], |row| {
                    let tool_calls_json: String = row.get(12)?;
                    Ok(AiTaskRecord {
                        id: row.get(0)?,
                        provider_id: row.get(1)?,
                        provider_name: row.get(2)?,
                        model: row.get(3)?,
                        trigger: row.get(4)?,
                        execution_mode: row.get(5)?,
                        prompt: row.get(6)?,
                        context_summary: row.get(7)?,
                        project_id: row.get(8)?,
                        experiment_id: row.get(9)?,
                        status: row.get(10)?,
                        response_text: row.get(11)?,
                        tool_calls: serde_json::from_str(&tool_calls_json).unwrap_or_default(),
                        error: row.get(13)?,
                        created_at: row.get(14)?,
                        finished_at: row.get(15)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows)
        })
    }

    pub fn save_ai_task(&self, record: &AiTaskRecord) -> Result<(), String> {
        let tool_calls_json =
            serde_json::to_string(&record.tool_calls).map_err(|error| error.to_string())?;
        self.with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO ai_tasks
                     (id,provider_id,provider_name,model,trigger,execution_mode,prompt,context_summary,project_id,experiment_id,status,response_text,tool_calls_json,error,created_at,finished_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
                     ON CONFLICT(id) DO UPDATE SET
                       status=excluded.status,
                       response_text=excluded.response_text,
                       tool_calls_json=excluded.tool_calls_json,
                       error=excluded.error,
                       finished_at=excluded.finished_at",
                    params![
                        record.id,
                        record.provider_id,
                        record.provider_name,
                        record.model,
                        record.trigger,
                        record.execution_mode,
                        record.prompt,
                        record.context_summary,
                        record.project_id,
                        record.experiment_id,
                        record.status,
                        record.response_text,
                        tool_calls_json,
                        record.error,
                        record.created_at,
                        record.finished_at,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }

    // -------------------------------------------------------------------------
    // Feature 5: Offline / SSH-Free Telemetry Relay Channels
    // -------------------------------------------------------------------------

    pub fn list_relay_channels(&self) -> Result<Vec<RelayChannelConfig>, String> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,name,provider,enabled,auto_fallback_on_ssh_error,poll_interval_seconds,stale_after_seconds,repo_owner,repo_name,branch,path_prefix,gist_id,endpoint_url,token_env_var,has_token,token_preview,server_mappings_json,last_sync_at,last_error,created_at,updated_at
                     FROM relay_channels ORDER BY created_at ASC",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    let mappings_json: String = row.get(16)?;
                    Ok(RelayChannelConfig {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        provider: row.get(2)?,
                        enabled: row.get::<_, i64>(3)? != 0,
                        auto_fallback_on_ssh_error: row.get::<_, i64>(4)? != 0,
                        poll_interval_seconds: row.get::<_, i64>(5)?.max(15) as u64,
                        stale_after_seconds: row.get::<_, i64>(6)?.max(30) as u64,
                        repo_owner: row.get(7)?,
                        repo_name: row.get(8)?,
                        branch: row.get(9)?,
                        path_prefix: row.get(10)?,
                        gist_id: row.get(11)?,
                        endpoint_url: row.get(12)?,
                        token_env_var: row.get(13)?,
                        has_token: row.get::<_, i64>(14)? != 0,
                        token_preview: row.get(15)?,
                        server_mappings: serde_json::from_str(&mappings_json).unwrap_or_default(),
                        last_sync_at: row.get(17)?,
                        last_error: row.get(18)?,
                        created_at: row.get(19)?,
                        updated_at: row.get(20)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows)
        })
    }

    pub fn get_relay_channel(&self, id: &str) -> Result<RelayChannelConfig, String> {
        self.list_relay_channels()?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("遥测中继通道不存在：{id}"))
    }

    pub fn save_relay_channel(
        &self,
        draft: RelayChannelDraft,
    ) -> Result<RelayChannelConfig, String> {
        let name = draft.name.trim().to_string();
        if name.is_empty() {
            return Err("中继通道名称不能为空".into());
        }
        if !matches!(
            draft.provider.as_str(),
            "github_repo" | "github_gist" | "http_endpoint"
        ) {
            return Err(
                "中继类型无效，支持 github_repo（私有仓库）、github_gist 或 http_endpoint".into(),
            );
        }
        let repo_owner = blank_to_none(draft.repo_owner);
        let repo_name = blank_to_none(draft.repo_name);
        let gist_id = blank_to_none(draft.gist_id);
        let endpoint_url = blank_to_none(draft.endpoint_url)
            .map(|url| url.trim_end_matches('/').to_string());
        match draft.provider.as_str() {
            "github_repo" => {
                if repo_owner.is_none() || repo_name.is_none() {
                    return Err("GitHub 私有仓库中继需要填写仓库所有者（Owner）和仓库名（Repo）".into());
                }
            }
            "github_gist" => {
                if gist_id.is_none() {
                    return Err("GitHub Gist 中继需要填写 Gist ID".into());
                }
            }
            "http_endpoint" => {
                let Some(ref url) = endpoint_url else {
                    return Err("HTTP 中继需要填写服务端点 URL".into());
                };
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err("HTTP 中继 URL 必须以 http:// 或 https:// 开头".into());
                }
            }
            _ => {}
        }
        let branch = if draft.branch.trim().is_empty() {
            "racktop-telemetry".into()
        } else {
            draft.branch.trim().to_string()
        };
        let path_prefix = if draft.path_prefix.trim().is_empty() {
            "snapshots".into()
        } else {
            draft
                .path_prefix
                .trim()
                .trim_matches('/')
                .to_string()
        };
        let poll_interval_seconds = draft.poll_interval_seconds.clamp(15, 600);
        let stale_after_seconds = draft
            .stale_after_seconds
            .max(poll_interval_seconds.saturating_mul(2))
            .clamp(30, 86_400);

        let now = now_unix()?;
        let id = draft
            .id
            .and_then(|value| {
                let trimmed = value.trim().to_string();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let existing = self
            .list_relay_channels()?
            .into_iter()
            .find(|item| item.id == id);

        let secret_key = format!("relay:{id}");
        let mut has_token = existing.as_ref().map(|item| item.has_token).unwrap_or(false);
        let mut token_preview = existing
            .as_ref()
            .and_then(|item| item.token_preview.clone());

        if draft.clear_token {
            self.delete_ai_provider_secret(&secret_key)?;
            has_token = false;
            token_preview = None;
        } else if let Some(secret) = blank_to_none(draft.token) {
            self.store_ai_provider_secret(&secret_key, &secret)?;
            has_token = true;
            token_preview = Some(mask_secret_preview(&secret));
        }

        let token_env_var = blank_to_none(draft.token_env_var);
        let mappings_json =
            serde_json::to_string(&draft.server_mappings).map_err(|error| error.to_string())?;
        let created_at = existing.as_ref().map(|item| item.created_at).unwrap_or(now);
        let last_sync_at = existing.as_ref().and_then(|item| item.last_sync_at);
        let last_error = existing.as_ref().and_then(|item| item.last_error.clone());

        self.with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO relay_channels
                     (id,name,provider,enabled,auto_fallback_on_ssh_error,poll_interval_seconds,stale_after_seconds,repo_owner,repo_name,branch,path_prefix,gist_id,endpoint_url,token_env_var,has_token,token_preview,server_mappings_json,last_sync_at,last_error,created_at,updated_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)
                     ON CONFLICT(id) DO UPDATE SET
                       name=excluded.name,
                       provider=excluded.provider,
                       enabled=excluded.enabled,
                       auto_fallback_on_ssh_error=excluded.auto_fallback_on_ssh_error,
                       poll_interval_seconds=excluded.poll_interval_seconds,
                       stale_after_seconds=excluded.stale_after_seconds,
                       repo_owner=excluded.repo_owner,
                       repo_name=excluded.repo_name,
                       branch=excluded.branch,
                       path_prefix=excluded.path_prefix,
                       gist_id=excluded.gist_id,
                       endpoint_url=excluded.endpoint_url,
                       token_env_var=excluded.token_env_var,
                       has_token=excluded.has_token,
                       token_preview=excluded.token_preview,
                       server_mappings_json=excluded.server_mappings_json,
                       updated_at=excluded.updated_at",
                    params![
                        id,
                        name,
                        draft.provider,
                        draft.enabled as i64,
                        draft.auto_fallback_on_ssh_error as i64,
                        poll_interval_seconds as i64,
                        stale_after_seconds as i64,
                        repo_owner,
                        repo_name,
                        branch,
                        path_prefix,
                        gist_id,
                        endpoint_url,
                        token_env_var,
                        has_token as i64,
                        token_preview,
                        mappings_json,
                        last_sync_at,
                        last_error,
                        created_at,
                        now
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })?;

        Ok(RelayChannelConfig {
            id,
            name,
            provider: draft.provider,
            enabled: draft.enabled,
            auto_fallback_on_ssh_error: draft.auto_fallback_on_ssh_error,
            poll_interval_seconds,
            stale_after_seconds,
            repo_owner,
            repo_name,
            branch,
            path_prefix,
            gist_id,
            endpoint_url,
            token_env_var,
            has_token,
            token_preview,
            server_mappings: draft.server_mappings,
            last_sync_at,
            last_error,
            created_at,
            updated_at: now,
        })
    }

    pub fn update_relay_channel_sync_status(
        &self,
        channel_id: &str,
        synced_at: i64,
        last_error: Option<&str>,
    ) -> Result<(), String> {
        self.with_connection(|connection| {
            connection
                .execute(
                    "UPDATE relay_channels SET last_sync_at=?2,last_error=?3,updated_at=?2 WHERE id=?1",
                    params![channel_id, synced_at, last_error],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }

    pub fn delete_relay_channel(&self, id: &str) -> Result<(), String> {
        let _ = self.delete_ai_provider_secret(&format!("relay:{id}"));
        self.with_connection(|connection| {
            let affected = connection
                .execute("DELETE FROM relay_channels WHERE id=?1", [id])
                .map_err(|error| error.to_string())?;
            if affected == 0 {
                return Err(format!("遥测中继通道不存在：{id}"));
            }
            Ok(())
        })
    }

    pub fn load_relay_channel_token(
        &self,
        channel: &RelayChannelConfig,
    ) -> Result<Option<String>, String> {
        let secret_key = format!("relay:{}", channel.id);
        let db_dir = self.data_dir();
        if uses_isolated_secret_store(&db_dir) {
            let map = read_isolated_secrets(&db_dir)?;
            if let Some(secret) = map.get(&secret_key).filter(|s| !s.trim().is_empty()) {
                return Ok(Some(secret.clone()));
            }
        } else {
            let account = ai_keyring_account(&secret_key);
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &account) {
                if let Ok(secret) = entry.get_password() {
                    if !secret.trim().is_empty() {
                        return Ok(Some(secret));
                    }
                }
            }
            if let Ok(map) = read_isolated_secrets(&db_dir) {
                if let Some(secret) = map.get(&secret_key).filter(|s| !s.trim().is_empty()) {
                    return Ok(Some(secret.clone()));
                }
            }
        }
        if let Some(ref env_var) = channel.token_env_var {
            if let Ok(value) = std::env::var(env_var) {
                if !value.trim().is_empty() {
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }

    // -------------------------------------------------------------------------
    // Feature 6: Multi-Account Codex & Antigravity Agent Hub Storage
    // -------------------------------------------------------------------------

    pub fn list_agent_accounts(
        &self,
        vendor_filter: Option<&str>,
    ) -> Result<Vec<AgentAccountConfig>, String> {
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,name,vendor,auth_mode,protocol,base_url,model,usage_source,session_dir,usage_api_url,api_key_env_var,has_api_key,api_key_preview,capability_tags_json,priority,monthly_budget_usd,window_token_limit,enabled,session_used_percent,weekly_used_percent,remaining_percent,session_reset_at,weekly_reset_at,input_tokens,output_tokens,cached_tokens,estimated_cost_usd,model_quotas_json,health_status,last_synced_at,last_error,created_at,updated_at
                     FROM agent_accounts
                     ORDER BY vendor ASC, priority DESC, created_at ASC",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    let tags_json: String = row.get(13)?;
                    let quotas_json: String = row.get(27)?;
                    Ok(AgentAccountConfig {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        vendor: row.get(2)?,
                        auth_mode: row.get(3)?,
                        protocol: row.get(4)?,
                        base_url: row.get(5)?,
                        model: row.get(6)?,
                        usage_source: row.get(7)?,
                        session_dir: row.get(8)?,
                        usage_api_url: row.get(9)?,
                        api_key_env_var: row.get(10)?,
                        has_api_key: row.get::<_, i64>(11)? != 0,
                        api_key_preview: row.get(12)?,
                        capability_tags: serde_json::from_str(&tags_json).unwrap_or_default(),
                        priority: row.get(14)?,
                        monthly_budget_usd: row.get(15)?,
                        window_token_limit: row.get::<_, i64>(16)?.max(0) as u64,
                        enabled: row.get::<_, i64>(17)? != 0,
                        session_used_percent: row.get(18)?,
                        weekly_used_percent: row.get(19)?,
                        remaining_percent: row.get(20)?,
                        session_reset_at: row.get(21)?,
                        weekly_reset_at: row.get(22)?,
                        input_tokens: row.get::<_, i64>(23)?.max(0) as u64,
                        output_tokens: row.get::<_, i64>(24)?.max(0) as u64,
                        cached_tokens: row.get::<_, i64>(25)?.max(0) as u64,
                        estimated_cost_usd: row.get(26)?,
                        model_quotas: serde_json::from_str(&quotas_json).unwrap_or_default(),
                        health_status: row.get(28)?,
                        last_synced_at: row.get(29)?,
                        last_error: row.get(30)?,
                        created_at: row.get(31)?,
                        updated_at: row.get(32)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows
                .into_iter()
                .filter(|item| {
                    vendor_filter
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .is_none_or(|vendor| item.vendor == vendor)
                })
                .collect())
        })
    }

    pub fn get_agent_account(&self, id: &str) -> Result<AgentAccountConfig, String> {
        self.list_agent_accounts(None)?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("Agent 账号不存在：{id}"))
    }

    pub fn save_agent_account(
        &self,
        draft: AgentAccountDraft,
    ) -> Result<AgentAccountConfig, String> {
        let name = draft.name.trim().to_string();
        let vendor = draft.vendor.trim().to_ascii_lowercase();
        let base_url = draft.base_url.trim().trim_end_matches('/').to_string();
        let model = draft.model.trim().to_string();
        if name.is_empty() || base_url.is_empty() || model.is_empty() {
            return Err("Agent 账号名称、API 地址与模型名称不能为空".into());
        }
        if !matches!(vendor.as_str(), "codex" | "antigravity") {
            return Err("Agent 厂商仅支持 codex 或 antigravity".into());
        }
        if !matches!(
            draft.auth_mode.as_str(),
            "api_key" | "oauth_profile" | "local_cli"
        ) {
            return Err("认证方式无效，支持 api_key、oauth_profile 或 local_cli".into());
        }
        if !matches!(
            draft.protocol.as_str(),
            "openai_compatible" | "anthropic" | "gemini"
        ) {
            return Err("协议无效，支持 openai_compatible、anthropic 或 gemini".into());
        }
        if !matches!(
            draft.usage_source.as_str(),
            "local_session_dir" | "usage_api" | "metered_only"
        ) {
            return Err("额度来源无效，支持 local_session_dir、usage_api 或 metered_only".into());
        }
        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            return Err("Agent API 地址必须以 http:// 或 https:// 开头".into());
        }

        let now = now_unix()?;
        let id = draft
            .id
            .and_then(|value| {
                let trimmed = value.trim().to_string();
                (!trimmed.is_empty()).then_some(trimmed)
            })
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let existing = self
            .list_agent_accounts(None)?
            .into_iter()
            .find(|item| item.id == id);

        let secret_key = format!("agent:{id}");
        let mut has_api_key = existing.as_ref().map(|item| item.has_api_key).unwrap_or(false);
        let mut api_key_preview = existing
            .as_ref()
            .and_then(|item| item.api_key_preview.clone());

        if draft.clear_api_key {
            self.delete_ai_provider_secret(&secret_key)?;
            has_api_key = false;
            api_key_preview = None;
        } else if let Some(secret) = blank_to_none(draft.api_key) {
            self.store_ai_provider_secret(&secret_key, &secret)?;
            has_api_key = true;
            api_key_preview = Some(mask_secret_preview(&secret));
        }

        let capability_tags: Vec<String> = draft
            .capability_tags
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();

        let account = AgentAccountConfig {
            id,
            name,
            vendor,
            auth_mode: draft.auth_mode,
            protocol: draft.protocol,
            base_url,
            model,
            usage_source: draft.usage_source,
            session_dir: blank_to_none(draft.session_dir),
            usage_api_url: blank_to_none(draft.usage_api_url),
            api_key_env_var: blank_to_none(draft.api_key_env_var),
            has_api_key,
            api_key_preview,
            capability_tags,
            priority: draft.priority,
            monthly_budget_usd: draft.monthly_budget_usd.max(0.0),
            window_token_limit: draft.window_token_limit,
            enabled: draft.enabled,
            session_used_percent: existing
                .as_ref()
                .map(|item| item.session_used_percent)
                .unwrap_or(0.0),
            weekly_used_percent: existing
                .as_ref()
                .map(|item| item.weekly_used_percent)
                .unwrap_or(0.0),
            remaining_percent: existing
                .as_ref()
                .map(|item| item.remaining_percent)
                .unwrap_or(100.0),
            session_reset_at: existing.as_ref().and_then(|item| item.session_reset_at),
            weekly_reset_at: existing.as_ref().and_then(|item| item.weekly_reset_at),
            input_tokens: existing.as_ref().map(|item| item.input_tokens).unwrap_or(0),
            output_tokens: existing.as_ref().map(|item| item.output_tokens).unwrap_or(0),
            cached_tokens: existing.as_ref().map(|item| item.cached_tokens).unwrap_or(0),
            estimated_cost_usd: existing
                .as_ref()
                .map(|item| item.estimated_cost_usd)
                .unwrap_or(0.0),
            model_quotas: existing
                .as_ref()
                .map(|item| item.model_quotas.clone())
                .unwrap_or_default(),
            health_status: existing
                .as_ref()
                .map(|item| item.health_status.clone())
                .unwrap_or_else(|| "healthy".into()),
            last_synced_at: existing.as_ref().and_then(|item| item.last_synced_at),
            last_error: existing.as_ref().and_then(|item| item.last_error.clone()),
            created_at: existing.as_ref().map(|item| item.created_at).unwrap_or(now),
            updated_at: now,
        };
        self.persist_agent_account(&account)?;
        Ok(account)
    }

    pub fn persist_agent_account(&self, account: &AgentAccountConfig) -> Result<(), String> {
        let tags_json =
            serde_json::to_string(&account.capability_tags).map_err(|error| error.to_string())?;
        let quotas_json =
            serde_json::to_string(&account.model_quotas).map_err(|error| error.to_string())?;
        self.with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO agent_accounts
                     (id,name,vendor,auth_mode,protocol,base_url,model,usage_source,session_dir,usage_api_url,api_key_env_var,has_api_key,api_key_preview,capability_tags_json,priority,monthly_budget_usd,window_token_limit,enabled,session_used_percent,weekly_used_percent,remaining_percent,session_reset_at,weekly_reset_at,input_tokens,output_tokens,cached_tokens,estimated_cost_usd,model_quotas_json,health_status,last_synced_at,last_error,created_at,updated_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33)
                     ON CONFLICT(id) DO UPDATE SET
                       name=excluded.name,
                       vendor=excluded.vendor,
                       auth_mode=excluded.auth_mode,
                       protocol=excluded.protocol,
                       base_url=excluded.base_url,
                       model=excluded.model,
                       usage_source=excluded.usage_source,
                       session_dir=excluded.session_dir,
                       usage_api_url=excluded.usage_api_url,
                       api_key_env_var=excluded.api_key_env_var,
                       has_api_key=excluded.has_api_key,
                       api_key_preview=excluded.api_key_preview,
                       capability_tags_json=excluded.capability_tags_json,
                       priority=excluded.priority,
                       monthly_budget_usd=excluded.monthly_budget_usd,
                       window_token_limit=excluded.window_token_limit,
                       enabled=excluded.enabled,
                       session_used_percent=excluded.session_used_percent,
                       weekly_used_percent=excluded.weekly_used_percent,
                       remaining_percent=excluded.remaining_percent,
                       session_reset_at=excluded.session_reset_at,
                       weekly_reset_at=excluded.weekly_reset_at,
                       input_tokens=excluded.input_tokens,
                       output_tokens=excluded.output_tokens,
                       cached_tokens=excluded.cached_tokens,
                       estimated_cost_usd=excluded.estimated_cost_usd,
                       model_quotas_json=excluded.model_quotas_json,
                       health_status=excluded.health_status,
                       last_synced_at=excluded.last_synced_at,
                       last_error=excluded.last_error,
                       updated_at=excluded.updated_at",
                    params![
                        account.id,
                        account.name,
                        account.vendor,
                        account.auth_mode,
                        account.protocol,
                        account.base_url,
                        account.model,
                        account.usage_source,
                        account.session_dir,
                        account.usage_api_url,
                        account.api_key_env_var,
                        account.has_api_key as i64,
                        account.api_key_preview,
                        tags_json,
                        account.priority,
                        account.monthly_budget_usd,
                        account.window_token_limit as i64,
                        account.enabled as i64,
                        account.session_used_percent,
                        account.weekly_used_percent,
                        account.remaining_percent,
                        account.session_reset_at,
                        account.weekly_reset_at,
                        account.input_tokens as i64,
                        account.output_tokens as i64,
                        account.cached_tokens as i64,
                        account.estimated_cost_usd,
                        quotas_json,
                        account.health_status,
                        account.last_synced_at,
                        account.last_error,
                        account.created_at,
                        account.updated_at,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }

    pub fn delete_agent_account(&self, id: &str) -> Result<(), String> {
        let _ = self.delete_ai_provider_secret(&format!("agent:{id}"));
        self.with_connection(|connection| {
            let affected = connection
                .execute("DELETE FROM agent_accounts WHERE id=?1", [id])
                .map_err(|error| error.to_string())?;
            if affected == 0 {
                return Err(format!("Agent 账号不存在：{id}"));
            }
            Ok(())
        })
    }

    pub fn load_agent_account_secret(
        &self,
        account: &AgentAccountConfig,
    ) -> Result<Option<String>, String> {
        let secret_key = format!("agent:{}", account.id);
        let db_dir = self.data_dir();
        if uses_isolated_secret_store(&db_dir) {
            let map = read_isolated_secrets(&db_dir)?;
            if let Some(secret) = map.get(&secret_key).filter(|s| !s.trim().is_empty()) {
                return Ok(Some(secret.clone()));
            }
        } else {
            let entry_key = ai_keyring_account(&secret_key);
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &entry_key) {
                if let Ok(secret) = entry.get_password() {
                    if !secret.trim().is_empty() {
                        return Ok(Some(secret));
                    }
                }
            }
            if let Ok(map) = read_isolated_secrets(&db_dir) {
                if let Some(secret) = map.get(&secret_key).filter(|s| !s.trim().is_empty()) {
                    return Ok(Some(secret.clone()));
                }
            }
        }
        if let Some(ref env_var) = account.api_key_env_var {
            if let Ok(value) = std::env::var(env_var) {
                if !value.trim().is_empty() {
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }

    pub fn list_agent_dialogues(
        &self,
        limit: usize,
    ) -> Result<Vec<AgentDialogueSession>, String> {
        let limit = limit.clamp(1, 200) as i64;
        self.with_connection(|connection| {
            let mut statement = connection
                .prepare(
                    "SELECT id,title,mode,routing_mode,master_account_id,codex_account_id,antigravity_account_id,project_id,goal,status,turns_json,final_summary,total_tokens,total_cost_usd,created_at,finished_at
                     FROM agent_dialogues ORDER BY created_at DESC LIMIT ?1",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([limit], |row| {
                    let turns_json: String = row.get(10)?;
                    Ok(AgentDialogueSession {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        mode: row.get(2)?,
                        routing_mode: row.get(3)?,
                        master_account_id: row.get(4)?,
                        codex_account_id: row.get(5)?,
                        antigravity_account_id: row.get(6)?,
                        project_id: row.get(7)?,
                        goal: row.get(8)?,
                        status: row.get(9)?,
                        turns: serde_json::from_str(&turns_json).unwrap_or_default(),
                        final_summary: row.get(11)?,
                        total_tokens: row.get::<_, i64>(12)?.max(0) as u64,
                        total_cost_usd: row.get(13)?,
                        created_at: row.get(14)?,
                        finished_at: row.get(15)?,
                    })
                })
                .map_err(|error| error.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?;
            Ok(rows)
        })
    }

    pub fn save_agent_dialogue(&self, session: &AgentDialogueSession) -> Result<(), String> {
        let turns_json =
            serde_json::to_string(&session.turns).map_err(|error| error.to_string())?;
        self.with_connection(|connection| {
            connection
                .execute(
                    "INSERT INTO agent_dialogues
                     (id,title,mode,routing_mode,master_account_id,codex_account_id,antigravity_account_id,project_id,goal,status,turns_json,final_summary,total_tokens,total_cost_usd,created_at,finished_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
                     ON CONFLICT(id) DO UPDATE SET
                       title=excluded.title,
                       mode=excluded.mode,
                       routing_mode=excluded.routing_mode,
                       master_account_id=excluded.master_account_id,
                       codex_account_id=excluded.codex_account_id,
                       antigravity_account_id=excluded.antigravity_account_id,
                       project_id=excluded.project_id,
                       goal=excluded.goal,
                       status=excluded.status,
                       turns_json=excluded.turns_json,
                       final_summary=excluded.final_summary,
                       total_tokens=excluded.total_tokens,
                       total_cost_usd=excluded.total_cost_usd,
                       finished_at=excluded.finished_at",
                    params![
                        session.id,
                        session.title,
                        session.mode,
                        session.routing_mode,
                        session.master_account_id,
                        session.codex_account_id,
                        session.antigravity_account_id,
                        session.project_id,
                        session.goal,
                        session.status,
                        turns_json,
                        session.final_summary,
                        session.total_tokens as i64,
                        session.total_cost_usd,
                        session.created_at,
                        session.finished_at,
                    ],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        })
    }
}
