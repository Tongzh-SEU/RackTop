use crate::models::{RelayChannelConfig, RelayChannelDraft};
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
    db_dir.join(".racktop-relay-secrets.json")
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
    format!("racktop-relay:{secret_key}")
}

pub(crate) fn init_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS relay_channels (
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
             );",
        )
        .map_err(|error| error.to_string())
}

impl Database {
    fn store_relay_secret(&self, key: &str, secret: &str) -> Result<(), String> {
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

    fn delete_relay_secret(&self, key: &str) -> Result<(), String> {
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
            return Err("遥测中继通道名称不能为空".into());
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
            draft.path_prefix.trim().trim_matches('/').to_string()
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

        let mut has_token = existing.as_ref().map(|item| item.has_token).unwrap_or(false);
        let mut token_preview = existing
            .as_ref()
            .and_then(|item| item.token_preview.clone());

        if draft.clear_token {
            self.delete_relay_secret(&id)?;
            has_token = false;
            token_preview = None;
        } else if let Some(secret) = blank_to_none(draft.token) {
            self.store_relay_secret(&id, &secret)?;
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
        let _ = self.delete_relay_secret(id);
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
        let db_dir = self.data_dir();
        if uses_isolated_secret_store(&db_dir) {
            let map = read_isolated_secrets(&db_dir)?;
            if let Some(secret) = map.get(&channel.id).filter(|s| !s.trim().is_empty()) {
                return Ok(Some(secret.clone()));
            }
        } else {
            let account = keyring_account(&channel.id);
            if let Ok(entry) = keyring::Entry::new("com.racktop.desktop", &account) {
                if let Ok(secret) = entry.get_password() {
                    if !secret.trim().is_empty() {
                        return Ok(Some(secret));
                    }
                }
            }
            if let Ok(map) = read_isolated_secrets(&db_dir) {
                if let Some(secret) = map.get(&channel.id).filter(|s| !s.trim().is_empty()) {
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
}
