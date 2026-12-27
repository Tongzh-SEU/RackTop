use crate::models::{AgentAccountConfig, AgentAccountDraft, AgentDialogueSession};
use crate::storage::Database;
use rusqlite::{Connection, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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

fn uses_isolated_secret_store(db_dir: &Path) -> bool {
    if std::env::var_os("RACKTOP_DATA_DIR").is_some()
        || std::env::var_os("RACKTOP_ISOLATED_SECRETS").is_some()
        || cfg!(test)
    {
        return true;
    }
    let text = db_dir.to_string_lossy();
    text.contains("/tmp/") || text.contains("/var/folders/") || text.contains("scratch")
}

fn secret_store_path(db_dir: &Path) -> PathBuf {
    db_dir.join(".racktop-agent-hub-secrets.json")
}

fn read_isolated_secrets(db_dir: &Path) -> Result<HashMap<String, String>, String> {
    let path = secret_store_path(db_dir);
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let content = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    serde_json::from_str(&content).map_err(|error| error.to_string())
}

fn write_isolated_secrets(db_dir: &Path, secrets: &HashMap<String, String>) -> Result<(), String> {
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

fn keyring_account(secret_key: &str) -> String {
    format!("racktop-agent-hub:{secret_key}")
}

pub(crate) fn init_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS agent_accounts (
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
    fn store_agent_secret(&self, key: &str, secret: &str) -> Result<(), String> {
        let db_dir = self.data_dir();
        if uses_isolated_secret_store(&db_dir) {
            let mut map = read_isolated_secrets(&db_dir)?;
            map.insert(key.to_string(), secret.to_string());
            return write_isolated_secrets(&db_dir, &map);
        }
        let account = keyring_account(key);
        if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &account) {
            if entry.set_password(secret).is_ok() {
                return Ok(());
            }
        }
        let mut map = read_isolated_secrets(&db_dir)?;
        map.insert(key.to_string(), secret.to_string());
        write_isolated_secrets(&db_dir, &map)
    }

    fn delete_agent_secret(&self, key: &str) -> Result<(), String> {
        let db_dir = self.data_dir();
        if let Ok(mut map) = read_isolated_secrets(&db_dir) {
            if map.remove(key).is_some() {
                let _ = write_isolated_secrets(&db_dir, &map);
            }
        }
        if !uses_isolated_secret_store(&db_dir) {
            let account = keyring_account(key);
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &account) {
                let _ = entry.delete_credential();
            }
        }
        Ok(())
    }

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

        let mut has_api_key = existing.as_ref().map(|item| item.has_api_key).unwrap_or(false);
        let mut api_key_preview = existing
            .as_ref()
            .and_then(|item| item.api_key_preview.clone());

        if draft.clear_api_key {
            self.delete_agent_secret(&id)?;
            has_api_key = false;
            api_key_preview = None;
        } else if let Some(secret) = blank_to_none(draft.api_key) {
            self.store_agent_secret(&id, &secret)?;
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
        let _ = self.delete_agent_secret(id);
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
        let db_dir = self.data_dir();
        if uses_isolated_secret_store(&db_dir) {
            let map = read_isolated_secrets(&db_dir)?;
            if let Some(secret) = map.get(&account.id).filter(|s| !s.trim().is_empty()) {
                return Ok(Some(secret.clone()));
            }
        } else {
            let entry_key = keyring_account(&account.id);
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &entry_key) {
                if let Ok(secret) = entry.get_password() {
                    if !secret.trim().is_empty() {
                        return Ok(Some(secret));
                    }
                }
            }
            if let Ok(map) = read_isolated_secrets(&db_dir) {
                if let Some(secret) = map.get(&account.id).filter(|s| !s.trim().is_empty()) {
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
