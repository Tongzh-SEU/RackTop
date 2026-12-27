use crate::models::{
    CompactRelayGpu, CompactRelayProcess, CompactRelaySnapshot, GpuMetric, ProcessMetric,
    RelayAgentScriptBundle, RelayChannelConfig, RelaySyncItem, RelaySyncResult, Snapshot,
    SystemMetric,
};
use crate::storage::Database;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static ETAG_CACHE: LazyLock<Mutex<HashMap<String, (String, CompactRelaySnapshot)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn http_client() -> Result<reqwest::Client, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("RackTop-Relay/1.27")
        .build()
        .map_err(|error| format!("无法初始化中继 HTTP 客户端：{error}"))
}

pub fn sanitize_server_key(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['-', '.']);
    if trimmed.is_empty() {
        "server".into()
    } else {
        trimmed.to_string()
    }
}

pub fn compact_from_snapshot(snapshot: &Snapshot, server_key: &str) -> CompactRelaySnapshot {
    let gpus = snapshot
        .gpus
        .iter()
        .map(|gpu| CompactRelayGpu {
            i: gpu.index,
            u: gpu.uuid.clone(),
            n: gpu.name.clone(),
            ut: (gpu.utilization * 10.0).round() / 10.0,
            mu: gpu.memory_used_mb.round(),
            mt: gpu.memory_total_mb.round(),
            t: gpu.temperature_celsius.round(),
            p: (gpu.power_watts * 10.0).round() / 10.0,
        })
        .collect();
    let procs = snapshot
        .processes
        .iter()
        .take(24)
        .map(|proc_item| CompactRelayProcess {
            g: proc_item.gpu_index,
            pid: proc_item.pid,
            u: proc_item.username.clone(),
            m: proc_item.memory_used_mb.round(),
            cmd: proc_item.command.chars().take(120).collect(),
        })
        .collect();

    CompactRelaySnapshot {
        schema_version: 1,
        server_key: sanitize_server_key(server_key),
        hostname: snapshot.hostname.clone(),
        username: snapshot.username.clone(),
        os_id: snapshot.os_id.clone(),
        os_name: snapshot.os_name.clone(),
        timestamp: snapshot.timestamp,
        accelerator_vendor: snapshot.accelerator_vendor.clone(),
        cpu_pct: (snapshot.system.cpu_utilization * 10.0).round() / 10.0,
        mem_used_mb: (snapshot.system.memory_used_bytes as f64 / (1024.0 * 1024.0)).round(),
        mem_total_mb: (snapshot.system.memory_total_bytes as f64 / (1024.0 * 1024.0)).round(),
        load1: (snapshot.system.load1 * 100.0).round() / 100.0,
        gpus,
        procs,
    }
}

pub fn snapshot_from_compact(
    compact: &CompactRelaySnapshot,
    server_id: &str,
    expected_username: &str,
    provider_label: &str,
    stale: bool,
) -> Snapshot {
    let gpus: Vec<GpuMetric> = compact
        .gpus
        .iter()
        .map(|gpu| {
            let mem_util = if gpu.mt > 0.0 {
                ((gpu.mu / gpu.mt) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            let uuid = if gpu.u.trim().is_empty() {
                format!("relay-{server_id}-gpu-{}", gpu.i)
            } else {
                gpu.u.clone()
            };
            GpuMetric {
                index: gpu.i,
                uuid,
                name: gpu.n.clone(),
                utilization: gpu.ut,
                memory_utilization: mem_util,
                memory_used_mb: gpu.mu,
                memory_total_mb: gpu.mt,
                temperature_celsius: gpu.t,
                power_watts: gpu.p,
                ..GpuMetric::default()
            }
        })
        .collect();

    let processes: Vec<ProcessMetric> = compact
        .procs
        .iter()
        .map(|proc_item| {
            let gpu_uuid = gpus
                .iter()
                .find(|gpu| gpu.index == proc_item.g)
                .map(|gpu| gpu.uuid.clone())
                .unwrap_or_else(|| format!("relay-{server_id}-gpu-{}", proc_item.g));
            let is_current = !expected_username.is_empty() && proc_item.u == expected_username;
            ProcessMetric {
                gpu_uuid,
                gpu_index: proc_item.g,
                pid: proc_item.pid,
                parent_pid: 1,
                username: proc_item.u.clone(),
                command: proc_item.cmd.clone(),
                memory_used_mb: proc_item.m,
                sm_utilization: None,
                cpu_percent: 0.0,
                elapsed: "relay".into(),
                is_current_user: is_current,
                is_group_leader: true,
            }
        })
        .collect();

    let mem_used_bytes = (compact.mem_used_mb.max(0.0) * 1024.0 * 1024.0) as u64;
    let mem_total_bytes = (compact.mem_total_mb.max(0.0) * 1024.0 * 1024.0) as u64;
    let relay_note = if stale {
        format!("通过 {provider_label} 中继获取（数据可能已过期）")
    } else {
        format!("通过 {provider_label} 中继获取（无 SSH 离线模式）")
    };

    Snapshot {
        server_id: server_id.to_string(),
        hostname: compact.hostname.clone(),
        username: if compact.username.is_empty() {
            expected_username.to_string()
        } else {
            compact.username.clone()
        },
        os_id: if compact.os_id.is_empty() {
            "linux".into()
        } else {
            compact.os_id.clone()
        },
        os_name: if compact.os_name.is_empty() {
            "Linux (Relay)".into()
        } else {
            compact.os_name.clone()
        },
        timestamp: compact.timestamp,
        status: if stale {
            "warning".into()
        } else {
            "online".into()
        },
        accelerator_vendor: compact.accelerator_vendor.clone(),
        system: SystemMetric {
            cpu_model: "Relay Telemetry".into(),
            cpu_utilization: compact.cpu_pct,
            current_user_cpu_utilization: 0.0,
            current_user_memory_used_bytes: None,
            load1: compact.load1,
            load5: compact.load1,
            load15: compact.load1,
            memory_used_bytes: mem_used_bytes,
            memory_total_bytes: mem_total_bytes,
            swap_used_bytes: 0,
            swap_total_bytes: 0,
        },
        gpus,
        disks: Vec::new(),
        processes,
        cpu_processes: Vec::new(),
        processes_sampled: !compact.procs.is_empty(),
        nvidia_smi: "available".into(),
        nvidia_message: Some(relay_note),
    }
}

fn github_api_base(channel: &RelayChannelConfig) -> String {
    channel
        .endpoint_url
        .as_deref()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or("https://api.github.com")
        .trim_end_matches('/')
        .to_string()
}

fn github_contents_url(channel: &RelayChannelConfig, server_key: &str) -> Result<String, String> {
    let owner = channel
        .repo_owner
        .as_deref()
        .ok_or("缺少 GitHub 仓库所有者 repoOwner")?;
    let repo = channel
        .repo_name
        .as_deref()
        .ok_or("缺少 GitHub 仓库名称 repoName")?;
    let key = sanitize_server_key(server_key);
    let prefix = channel.path_prefix.trim_matches('/');
    let file_path = if prefix.is_empty() {
        format!("{key}.json")
    } else {
        format!("{prefix}/{key}.json")
    };
    Ok(format!(
        "{}/repos/{owner}/{repo}/contents/{file_path}",
        github_api_base(channel)
    ))
}

async fn fetch_from_github_repo(
    client: &reqwest::Client,
    channel: &RelayChannelConfig,
    token: Option<&str>,
    server_key: &str,
) -> Result<CompactRelaySnapshot, String> {
    let base_url = github_contents_url(channel, server_key)?;
    let url = format!("{base_url}?ref={}", channel.branch);
    let cache_key = format!("repo:{}:{url}", channel.id);

    let mut request = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(tok) = token.filter(|v| !v.trim().is_empty()) {
        request = request.bearer_auth(tok.trim());
    }
    if let Ok(cache) = ETAG_CACHE.lock() {
        if let Some((etag, _)) = cache.get(&cache_key) {
            request = request.header("If-None-Match", etag.as_str());
        }
    }

    let response = request
        .send()
        .await
        .map_err(|error| format!("请求 GitHub 仓库中继失败：{error}"))?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        if let Ok(cache) = ETAG_CACHE.lock() {
            if let Some((_, cached)) = cache.get(&cache_key) {
                return Ok(cached.clone());
            }
        }
    }
    let status = response.status();
    let etag = response
        .headers()
        .get("etag")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = response
        .text()
        .await
        .map_err(|error| format!("读取 GitHub 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(format!("GitHub 仓库中继返回 HTTP {status}：{body}"));
    }
    let payload: Value =
        serde_json::from_str(&body).map_err(|error| format!("解析 GitHub API JSON 失败：{error}"))?;
    let encoded = payload
        .get("content")
        .and_then(Value::as_str)
        .ok_or("GitHub Contents 响应缺少 content 字段")?;
    let cleaned: String = encoded.chars().filter(|ch| !ch.is_whitespace()).collect();
    let decoded = STANDARD
        .decode(cleaned)
        .map_err(|error| format!("解码 GitHub 文件内容失败：{error}"))?;
    let compact: CompactRelaySnapshot = serde_json::from_slice(&decoded)
        .map_err(|error| format!("解析中继快照 JSON 失败：{error}"))?;

    if let Some(etag_value) = etag {
        if let Ok(mut cache) = ETAG_CACHE.lock() {
            cache.insert(cache_key, (etag_value, compact.clone()));
        }
    }
    Ok(compact)
}

async fn push_to_github_repo(
    client: &reqwest::Client,
    channel: &RelayChannelConfig,
    token: Option<&str>,
    snapshot: &CompactRelaySnapshot,
) -> Result<(), String> {
    let tok = token
        .filter(|v| !v.trim().is_empty())
        .ok_or("推送到 GitHub 仓库中继需要配置 Fine-Grained PAT Token")?;
    let url = github_contents_url(channel, &snapshot.server_key)?;

    // Fetch existing SHA if the file already exists on the branch.
    let get_resp = client
        .get(format!("{url}?ref={}", channel.branch))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(tok.trim())
        .send()
        .await
        .map_err(|error| format!("检查 GitHub 中继文件 SHA 失败：{error}"))?;
    let existing_sha = if get_resp.status().is_success() {
        get_resp
            .json::<Value>()
            .await
            .ok()
            .and_then(|val| val.get("sha").and_then(Value::as_str).map(str::to_string))
    } else {
        None
    };

    let json_bytes = serde_json::to_vec(snapshot).map_err(|error| error.to_string())?;
    let content_b64 = STANDARD.encode(json_bytes);
    let mut body = json!({
        "message": format!("racktop telemetry: {} @ {}", snapshot.server_key, snapshot.timestamp),
        "content": content_b64,
        "branch": channel.branch
    });
    if let Some(sha) = existing_sha {
        body["sha"] = Value::String(sha);
    }

    let put_resp = client
        .put(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(tok.trim())
        .json(&body)
        .send()
        .await
        .map_err(|error| format!("上传中继快照到 GitHub 失败：{error}"))?;
    let status = put_resp.status();
    if !status.is_success() {
        let text = put_resp.text().await.unwrap_or_default();
        return Err(format!("GitHub 上传中继返回 HTTP {status}：{text}"));
    }
    Ok(())
}

async fn fetch_from_github_gist(
    client: &reqwest::Client,
    channel: &RelayChannelConfig,
    token: Option<&str>,
) -> Result<HashMap<String, CompactRelaySnapshot>, String> {
    let gist_id = channel
        .gist_id
        .as_deref()
        .ok_or("缺少 GitHub Gist ID")?;
    let url = format!("{}/gists/{gist_id}", github_api_base(channel));
    let mut request = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(tok) = token.filter(|v| !v.trim().is_empty()) {
        request = request.bearer_auth(tok.trim());
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("请求 GitHub Gist 中继失败：{error}"))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| format!("读取 GitHub Gist 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(format!("GitHub Gist 中继返回 HTTP {status}：{body}"));
    }
    let payload: Value =
        serde_json::from_str(&body).map_err(|error| format!("解析 Gist JSON 失败：{error}"))?;
    let files = payload
        .get("files")
        .and_then(Value::as_object)
        .ok_or("Gist 响应缺少 files 字段")?;

    let mut result = HashMap::new();
    for (filename, file_obj) in files {
        let Some(content) = file_obj.get("content").and_then(Value::as_str) else {
            continue;
        };
        if let Ok(compact) = serde_json::from_str::<CompactRelaySnapshot>(content) {
            let stem = filename
                .strip_suffix(".json")
                .unwrap_or(filename)
                .to_string();
            result.insert(sanitize_server_key(&compact.server_key), compact.clone());
            result.insert(sanitize_server_key(&stem), compact);
        }
    }
    Ok(result)
}

async fn push_to_github_gist(
    client: &reqwest::Client,
    channel: &RelayChannelConfig,
    token: Option<&str>,
    snapshot: &CompactRelaySnapshot,
) -> Result<(), String> {
    let tok = token
        .filter(|v| !v.trim().is_empty())
        .ok_or("推送到 GitHub Gist 中继需要配置 PAT Token")?;
    let gist_id = channel
        .gist_id
        .as_deref()
        .ok_or("缺少 GitHub Gist ID")?;
    let url = format!("{}/gists/{gist_id}", github_api_base(channel));
    let filename = format!("{}.json", sanitize_server_key(&snapshot.server_key));
    let content = serde_json::to_string(snapshot).map_err(|error| error.to_string())?;
    let body = json!({
        "files": {
            filename: { "content": content }
        }
    });
    let response = client
        .patch(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(tok.trim())
        .json(&body)
        .send()
        .await
        .map_err(|error| format!("更新 GitHub Gist 中继失败：{error}"))?;
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!("GitHub Gist 更新返回 HTTP {status}：{text}"));
    }
    Ok(())
}

async fn fetch_from_http_endpoint(
    client: &reqwest::Client,
    channel: &RelayChannelConfig,
    token: Option<&str>,
    server_key: &str,
) -> Result<CompactRelaySnapshot, String> {
    let base = channel
        .endpoint_url
        .as_deref()
        .ok_or("HTTP 中继缺少 endpointUrl")?
        .trim_end_matches('/');
    let key = sanitize_server_key(server_key);
    let prefix = channel.path_prefix.trim_matches('/');
    let url = if prefix.is_empty() {
        format!("{base}/{key}.json")
    } else {
        format!("{base}/{prefix}/{key}.json")
    };
    let mut request = client.get(&url);
    if let Some(tok) = token.filter(|v| !v.trim().is_empty()) {
        request = request.bearer_auth(tok.trim());
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("请求 HTTP 中继失败（{url}）：{error}"))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| format!("读取 HTTP 中继响应失败：{error}"))?;
    if !status.is_success() {
        return Err(format!("HTTP 中继返回 HTTP {status}：{body}"));
    }
    serde_json::from_str::<CompactRelaySnapshot>(&body)
        .map_err(|error| format!("解析 HTTP 中继快照 JSON 失败：{error}"))
}

async fn push_to_http_endpoint(
    client: &reqwest::Client,
    channel: &RelayChannelConfig,
    token: Option<&str>,
    snapshot: &CompactRelaySnapshot,
) -> Result<(), String> {
    let base = channel
        .endpoint_url
        .as_deref()
        .ok_or("HTTP 中继缺少 endpointUrl")?
        .trim_end_matches('/');
    let key = sanitize_server_key(&snapshot.server_key);
    let prefix = channel.path_prefix.trim_matches('/');
    let url = if prefix.is_empty() {
        format!("{base}/{key}.json")
    } else {
        format!("{base}/{prefix}/{key}.json")
    };
    let mut request = client.put(&url).json(snapshot);
    if let Some(tok) = token.filter(|v| !v.trim().is_empty()) {
        request = request.bearer_auth(tok.trim());
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("推送到 HTTP 中继失败（{url}）：{error}"))?;
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(format!("HTTP 中继写入返回 HTTP {status}：{text}"));
    }
    Ok(())
}

pub async fn push_snapshot_to_channel(
    database: &Database,
    channel_id: &str,
    snapshot: &CompactRelaySnapshot,
) -> Result<(), String> {
    let channel = database.get_relay_channel(channel_id)?;
    let token = database.load_relay_channel_token(&channel)?;
    let client = http_client()?;
    match channel.provider.as_str() {
        "github_repo" => push_to_github_repo(&client, &channel, token.as_deref(), snapshot).await,
        "github_gist" => push_to_github_gist(&client, &channel, token.as_deref(), snapshot).await,
        "http_endpoint" => {
            push_to_http_endpoint(&client, &channel, token.as_deref(), snapshot).await
        }
        other => Err(format!("不支持的中继类型：{other}")),
    }
}

pub async fn sync_channel(
    database: &Database,
    channel_id: &str,
) -> Result<RelaySyncResult, String> {
    let channel = database.get_relay_channel(channel_id)?;
    let token = database.load_relay_channel_token(&channel)?;
    let client = http_client()?;
    let now = now_unix();

    let gist_map = if channel.provider == "github_gist" {
        match fetch_from_github_gist(&client, &channel, token.as_deref()).await {
            Ok(map) => Some(map),
            Err(error) => {
                let _ = database.update_relay_channel_sync_status(&channel.id, now, Some(&error));
                return Err(error);
            }
        }
    } else {
        None
    };

    let provider_label = match channel.provider.as_str() {
        "github_repo" => "GitHub 私有仓库",
        "github_gist" => "GitHub Gist",
        _ => "HTTP 中继",
    };

    let mut items = Vec::new();
    let mut synced_count = 0usize;
    let mut stale_count = 0usize;
    let mut failed_count = 0usize;
    let mut errors = Vec::new();

    for mapping in &channel.server_mappings {
        let server = match database.get_server(&mapping.server_id) {
            Ok(server) => server,
            Err(error) => {
                failed_count += 1;
                errors.push(error.clone());
                items.push(RelaySyncItem {
                    server_id: mapping.server_id.clone(),
                    server_key: mapping.server_key.clone(),
                    updated: false,
                    stale: false,
                    timestamp: None,
                    age_seconds: None,
                    error: Some(error),
                });
                continue;
            }
        };

        let fetched = match channel.provider.as_str() {
            "github_repo" => {
                fetch_from_github_repo(&client, &channel, token.as_deref(), &mapping.server_key)
                    .await
            }
            "github_gist" => gist_map
                .as_ref()
                .and_then(|map| map.get(&sanitize_server_key(&mapping.server_key)).cloned())
                .ok_or_else(|| format!("Gist 中未找到服务器 {} 的快照文件", mapping.server_key)),
            "http_endpoint" => {
                fetch_from_http_endpoint(&client, &channel, token.as_deref(), &mapping.server_key)
                    .await
            }
            other => Err(format!("不支持的中继类型：{other}")),
        };

        match fetched {
            Ok(compact) => {
                let age = (now - compact.timestamp).max(0);
                let stale = age > channel.stale_after_seconds as i64;
                let snapshot = snapshot_from_compact(
                    &compact,
                    &server.id,
                    &server.username,
                    provider_label,
                    stale,
                );
                let _ = database.update_status(
                    &server.id,
                    &snapshot.status,
                    snapshot.nvidia_message.as_deref(),
                    Some(snapshot.timestamp),
                );
                let _ = database.save_snapshot(&snapshot);
                synced_count += 1;
                if stale {
                    stale_count += 1;
                }
                items.push(RelaySyncItem {
                    server_id: server.id,
                    server_key: mapping.server_key.clone(),
                    updated: true,
                    stale,
                    timestamp: Some(compact.timestamp),
                    age_seconds: Some(age),
                    error: None,
                });
            }
            Err(error) => {
                failed_count += 1;
                errors.push(format!("{}: {error}", mapping.server_key));
                items.push(RelaySyncItem {
                    server_id: server.id,
                    server_key: mapping.server_key.clone(),
                    updated: false,
                    stale: false,
                    timestamp: None,
                    age_seconds: None,
                    error: Some(error),
                });
            }
        }
    }

    let last_error = (!errors.is_empty()).then(|| errors.join("；"));
    let _ = database.update_relay_channel_sync_status(&channel.id, now, last_error.as_deref());

    Ok(RelaySyncResult {
        channel_id: channel.id,
        synced_count,
        stale_count,
        failed_count,
        items,
    })
}

/// Automatic fallback used when direct SSH collection fails for a server.
pub async fn try_fetch_fallback_snapshot(
    database: &Database,
    server_id: &str,
) -> Option<Snapshot> {
    let channels = database.list_relay_channels().ok()?;
    let server = database.get_server(server_id).ok()?;
    let client = http_client().ok()?;
    let now = now_unix();

    for channel in channels
        .into_iter()
        .filter(|ch| ch.enabled && ch.auto_fallback_on_ssh_error)
    {
        let Some(mapping) = channel
            .server_mappings
            .iter()
            .find(|item| item.server_id == server_id)
        else {
            continue;
        };
        let token = database.load_relay_channel_token(&channel).ok().flatten();
        let fetched = match channel.provider.as_str() {
            "github_repo" => {
                fetch_from_github_repo(&client, &channel, token.as_deref(), &mapping.server_key)
                    .await
            }
            "github_gist" => fetch_from_github_gist(&client, &channel, token.as_deref())
                .await
                .and_then(|map| {
                    map.get(&sanitize_server_key(&mapping.server_key))
                        .cloned()
                        .ok_or_else(|| "missing".into())
                }),
            "http_endpoint" => {
                fetch_from_http_endpoint(&client, &channel, token.as_deref(), &mapping.server_key)
                    .await
            }
            _ => continue,
        };
        if let Ok(compact) = fetched {
            let age = (now - compact.timestamp).max(0);
            let stale = age > channel.stale_after_seconds as i64;
            let provider_label = match channel.provider.as_str() {
                "github_repo" => "GitHub 私有仓库",
                "github_gist" => "GitHub Gist",
                _ => "HTTP 中继",
            };
            let snapshot = snapshot_from_compact(
                &compact,
                server_id,
                &server.username,
                provider_label,
                stale,
            );
            let _ = database.update_relay_channel_sync_status(&channel.id, now, None);
            return Some(snapshot);
        }
    }
    None
}

pub fn generate_relay_agent_script(
    channel: &RelayChannelConfig,
    server_key: &str,
) -> Result<RelayAgentScriptBundle, String> {
    let key = sanitize_server_key(server_key);
    let interval = channel.poll_interval_seconds.clamp(15, 600);
    let max_stale = channel.stale_after_seconds.max(interval * 3);

    let upload_block = match channel.provider.as_str() {
        "github_repo" => {
            let owner = channel.repo_owner.as_deref().unwrap_or("YOUR_OWNER");
            let repo = channel.repo_name.as_deref().unwrap_or("YOUR_PRIVATE_REPO");
            let branch = &channel.branch;
            let prefix = channel.path_prefix.trim_matches('/');
            let path = if prefix.is_empty() {
                format!("{key}.json")
            } else {
                format!("{prefix}/{key}.json")
            };
            let api_base = github_api_base(channel);
            format!(
                r#"upload_payload() {{
  payload="$1"
  ts="$2"
  url="{api_base}/repos/{owner}/{repo}/contents/{path}"
  sha="$(curl -fsSL -H "Authorization: Bearer $RACKTOP_RELAY_TOKEN" \
    -H "Accept: application/vnd.github+json" \
    "$url?ref={branch}" 2>/dev/null | sed -n 's/.*"sha"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1 || true)"
  b64="$(printf '%s' "$payload" | base64 | tr -d '\n')"
  if [ -n "$sha" ]; then
    body=$(printf '{{"message":"racktop telemetry: {key} @ %s","content":"%s","branch":"{branch}","sha":"%s"}}' "$ts" "$b64" "$sha")
  else
    body=$(printf '{{"message":"racktop telemetry: {key} @ %s","content":"%s","branch":"{branch}"}}' "$ts" "$b64")
  fi
  curl -fsSL -X PUT -H "Authorization: Bearer $RACKTOP_RELAY_TOKEN" \
    -H "Accept: application/vnd.github+json" \
    -H "Content-Type: application/json" \
    -d "$body" "$url" >/dev/null
}}"#
            )
        }
        "github_gist" => {
            let gist_id = channel.gist_id.as_deref().unwrap_or("YOUR_GIST_ID");
            let api_base = github_api_base(channel);
            format!(
                r#"upload_payload() {{
  payload="$1"
  escaped="$(printf '%s' "$payload" | sed 's/\\/\\\\/g; s/"/\\"/g')"
  body=$(printf '{{"files":{{"{key}.json":{{"content":"%s"}}}}}}' "$escaped")
  curl -fsSL -X PATCH -H "Authorization: Bearer $RACKTOP_RELAY_TOKEN" \
    -H "Accept: application/vnd.github+json" \
    -H "Content-Type: application/json" \
    -d "$body" "{api_base}/gists/{gist_id}" >/dev/null
}}"#
            )
        }
        _ => {
            let base = channel
                .endpoint_url
                .as_deref()
                .unwrap_or("https://your-relay.example.com")
                .trim_end_matches('/');
            let prefix = channel.path_prefix.trim_matches('/');
            let url = if prefix.is_empty() {
                format!("{base}/{key}.json")
            } else {
                format!("{base}/{prefix}/{key}.json")
            };
            format!(
                r#"upload_payload() {{
  payload="$1"
  auth_header=""
  if [ -n "${{RACKTOP_RELAY_TOKEN:-}}" ]; then auth_header="Authorization: Bearer $RACKTOP_RELAY_TOKEN"; fi
  curl -fsSL -X PUT ${{auth_header:+-H "$auth_header"}} \
    -H "Content-Type: application/json" \
    -d "$payload" "{url}" >/dev/null
}}"#
            )
        }
    };

    let script = format!(
        r#"#!/bin/sh
# RackTop Out-of-Band Telemetry Relay Agent ({provider})
# Server key: {key} | Interval: {interval}s | Max heartbeat without change: {max_stale}s
# Dependencies: sh, curl, base64, awk, nvidia-smi (optional)
set -eu

: "${{RACKTOP_RELAY_TOKEN:=}}"
INTERVAL="{interval}"
MAX_STALE="{max_stale}"
LAST_HASH=""
LAST_PUSH=0

collect_compact_json() {{
  ts="$(date +%s)"
  host="$(hostname 2>/dev/null || echo '{key}')"
  user="$(id -un 2>/dev/null || echo 'user')"
  load1="$(awk '{{print $1}}' /proc/loadavg 2>/dev/null || echo '0')"
  mem_total="$(awk '/^MemTotal:/ {{printf "%d", $2/1024}}' /proc/meminfo 2>/dev/null || echo '0')"
  mem_avail="$(awk '/^MemAvailable:/ {{printf "%d", $2/1024}}' /proc/meminfo 2>/dev/null || echo '0')"
  mem_used=$((mem_total - mem_avail))
  [ "$mem_used" -lt 0 ] && mem_used=0
  gpus_json="[]"
  if command -v nvidia-smi >/dev/null 2>&1; then
    gpus_json="$(nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits 2>/dev/null | awk -F',' '
      function trim(s) {{ gsub(/^[[:space:]]+|[[:space:]]+$/, "", s); gsub(/"/, "\\\"", s); return s }}
      BEGIN {{ printf "[" }}
      NR > 1 {{ printf "," }}
      {{ printf "{{\"i\":%d,\"u\":\"%s\",\"n\":\"%s\",\"ut\":%.1f,\"mu\":%.0f,\"mt\":%.0f,\"t\":%.0f,\"p\":%.1f}}", trim($1)+0, trim($2), trim($3), trim($4)+0, trim($5)+0, trim($6)+0, trim($7)+0, trim($8)+0 }}
      END {{ printf "]" }}
    ')"
  fi
  printf '{{"schemaVersion":1,"serverKey":"{key}","hostname":"%s","username":"%s","osId":"linux","osName":"Linux","timestamp":%s,"acceleratorVendor":"nvidia","cpuPct":0,"memUsedMb":%s,"memTotalMb":%s,"load1":%s,"gpus":%s,"procs":[]}}' \
    "$host" "$user" "$ts" "$mem_used" "$mem_total" "$load1" "$gpus_json"
}}

{upload_block}

while true; do
  now="$(date +%s)"
  payload="$(collect_compact_json)"
  # Strip timestamp to detect meaningful telemetry changes and reduce GitHub API writes.
  sig="$(printf '%s' "$payload" | sed 's/"timestamp":[0-9]*/"timestamp":0/' | cksum | awk '{{print $1}}')"
  elapsed=$((now - LAST_PUSH))
  if [ "$sig" != "$LAST_HASH" ] || [ "$elapsed" -ge "$MAX_STALE" ]; then
    if upload_payload "$payload" "$now"; then
      LAST_HASH="$sig"
      LAST_PUSH="$now"
    fi
  fi
  sleep "$INTERVAL"
done
"#,
        provider = channel.provider
    );

    let install_command = format!(
        "export RACKTOP_RELAY_TOKEN='<YOUR_FINE_GRAINED_TOKEN>' && chmod +x racktop-relay-{key}.sh && nohup ./racktop-relay-{key}.sh > ~/.racktop-relay-{key}.log 2>&1 &"
    );

    Ok(RelayAgentScriptBundle {
        channel_id: channel.id.clone(),
        server_key: key,
        provider: channel.provider.clone(),
        interval_seconds: interval,
        script,
        install_command,
    })
}
