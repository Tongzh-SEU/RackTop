use crate::models::{
    AgentAccountConfig, AgentDialogueRequest, AgentDialogueSession, AgentDialogueTurn,
    AgentModelQuota, AgentRouteDecision, AgentRouteRequest, AgentSubtaskSpec, AgentUsageSummary,
    AgentVendorUsageSummary,
};
use crate::storage::Database;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn http_client(timeout_seconds: u64) -> Result<reqwest::Client, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_seconds.clamp(5, 300)))
        .user_agent("RackTop-AgentHub/1.27")
        .build()
        .map_err(|error| format!("无法创建 Agent HTTP 客户端：{error}"))
}

fn expand_local_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(trimmed));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn estimate_cost_usd(vendor: &str, input_tokens: u64, output_tokens: u64, cached_tokens: u64) -> f64 {
    // Representative blended API rates ($ per 1M tokens) used when upstream does not report cost.
    let (in_rate, cached_rate, out_rate) = match vendor {
        "codex" => (1.75, 0.25, 14.0),
        "antigravity" => (1.25, 0.30, 10.0),
        _ => (1.50, 0.30, 8.0),
    };
    let uncached = input_tokens.saturating_sub(cached_tokens) as f64;
    let cost = (uncached * in_rate + cached_tokens as f64 * cached_rate + output_tokens as f64 * out_rate)
        / 1_000_000.0;
    (cost * 10_000.0).round() / 10_000.0
}

fn compute_remaining_and_health(account: &mut AgentAccountConfig) {
    let mut remaining = 100.0_f64;

    if account.session_used_percent > 0.0 || account.weekly_used_percent > 0.0 {
        let session_rem = (100.0 - account.session_used_percent).clamp(0.0, 100.0);
        let weekly_rem = (100.0 - account.weekly_used_percent).clamp(0.0, 100.0);
        remaining = remaining.min(session_rem).min(weekly_rem);
    }

    if !account.model_quotas.is_empty() {
        let max_model_rem = account
            .model_quotas
            .iter()
            .map(|q| (q.remaining_fraction * 100.0).clamp(0.0, 100.0))
            .fold(0.0_f64, f64::max);
        remaining = remaining.min(max_model_rem);
    }

    if account.monthly_budget_usd > 0.0 {
        let budget_rem =
            ((1.0 - account.estimated_cost_usd / account.monthly_budget_usd) * 100.0)
                .clamp(0.0, 100.0);
        remaining = remaining.min(budget_rem);
    }

    if account.window_token_limit > 0 {
        let total = account.input_tokens.saturating_add(account.output_tokens);
        let token_rem =
            ((1.0 - total as f64 / account.window_token_limit as f64) * 100.0).clamp(0.0, 100.0);
        remaining = remaining.min(token_rem);
    }

    account.remaining_percent = (remaining * 10.0).round() / 10.0;
    account.health_status = if account.last_error.is_some() && account.remaining_percent <= 0.0 {
        "error".into()
    } else if account.remaining_percent <= 2.0 {
        "exhausted".into()
    } else if account.remaining_percent <= 20.0 {
        "low_quota".into()
    } else {
        "healthy".into()
    };
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, out, depth + 1);
        } else if path.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if matches!(ext, "jsonl" | "json") {
                    out.push(path);
                }
            }
        }
    }
}

fn apply_usage_json_value(
    account: &mut AgentAccountConfig,
    val: &Value,
    accum_in: &mut u64,
    accum_out: &mut u64,
    accum_cached: &mut u64,
) {
    // 1. Codex CLI rollout JSONL event format (`event_msg` -> `token_count`)
    if let Some(payload) = val.get("payload") {
        if payload.get("type").and_then(Value::as_str) == Some("token_count") {
            if let Some(info) = payload.get("info") {
                if let Some(total) = info.get("total_token_usage") {
                    let i_tok = total.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    let c_tok = total
                        .get("cached_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let o_tok = total
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .saturating_add(
                            total
                                .get("reasoning_output_tokens")
                                .and_then(Value::as_u64)
                                .unwrap_or(0),
                        );
                    *accum_in = (*accum_in).max(i_tok);
                    *accum_cached = (*accum_cached).max(c_tok);
                    *accum_out = (*accum_out).max(o_tok);
                } else if let Some(delta) = info.get("last_token_usage") {
                    let i_tok = delta.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    let c_tok = delta
                        .get("cached_input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let o_tok = delta
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .saturating_add(
                            delta
                                .get("reasoning_output_tokens")
                                .and_then(Value::as_u64)
                                .unwrap_or(0),
                        );
                    *accum_in = accum_in.saturating_add(i_tok);
                    *accum_cached = accum_cached.saturating_add(c_tok);
                    *accum_out = accum_out.saturating_add(o_tok);
                }
            }
            if let Some(rl) = payload.get("rate_limits") {
                if let Some(primary) = rl.get("primary") {
                    if let Some(pct) = primary.get("used_percent").and_then(Value::as_f64) {
                        account.session_used_percent = pct.clamp(0.0, 100.0);
                    }
                    if let Some(reset) = primary.get("resets_at").and_then(Value::as_i64) {
                        account.session_reset_at = Some(reset);
                    }
                }
                if let Some(secondary) = rl.get("secondary") {
                    if let Some(pct) = secondary.get("used_percent").and_then(Value::as_f64) {
                        account.weekly_used_percent = pct.clamp(0.0, 100.0);
                    }
                    if let Some(reset) = secondary.get("resets_at").and_then(Value::as_i64) {
                        account.weekly_reset_at = Some(reset);
                    }
                }
            }
        }
    }

    // 2. Codex backend `wham/usage` format (`rate_limit.primary_window` / `secondary_window`)
    if let Some(rl) = val.get("rate_limit") {
        if let Some(primary) = rl.get("primary_window") {
            if let Some(pct) = primary.get("used_percent").and_then(Value::as_f64) {
                account.session_used_percent = pct.clamp(0.0, 100.0);
            }
            if let Some(reset) = primary.get("reset_at").and_then(Value::as_i64) {
                account.session_reset_at = Some(reset);
            }
        }
        if let Some(secondary) = rl.get("secondary_window") {
            if let Some(pct) = secondary.get("used_percent").and_then(Value::as_f64) {
                account.weekly_used_percent = pct.clamp(0.0, 100.0);
            }
            if let Some(reset) = secondary.get("reset_at").and_then(Value::as_i64) {
                account.weekly_reset_at = Some(reset);
            }
        }
    }

    // 3. Antigravity `GetUserStatus` / `cascadeModelConfigData.clientModelConfigs` format
    let client_configs = val
        .get("userStatus")
        .and_then(|s| s.get("cascadeModelConfigData"))
        .or_else(|| val.get("cascadeModelConfigData"))
        .and_then(|c| c.get("clientModelConfigs"))
        .and_then(Value::as_array);
    if let Some(configs) = client_configs {
        let mut parsed_quotas = Vec::new();
        for cfg in configs {
            let label = cfg
                .get("label")
                .or_else(|| cfg.get("modelOrAlias").and_then(|m| m.get("model")))
                .and_then(Value::as_str)
                .unwrap_or("antigravity-model");
            if let Some(qi) = cfg.get("quotaInfo") {
                let frac = qi
                    .get("remainingFraction")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                let reset_at = qi.get("resetTime").and_then(Value::as_i64);
                parsed_quotas.push(AgentModelQuota {
                    model: label.to_string(),
                    remaining_fraction: frac,
                    used_percent: ((1.0 - frac) * 100.0 * 10.0).round() / 10.0,
                    reset_at,
                });
            }
        }
        if !parsed_quotas.is_empty() {
            let min_used = parsed_quotas
                .iter()
                .map(|q| q.used_percent)
                .fold(100.0_f64, f64::min);
            account.session_used_percent = (min_used * 10.0).round() / 10.0;
            account.model_quotas = parsed_quotas;
        }
    }

    // 4. OpenAI Organization Usage API (`data[].results[]`)
    if let Some(buckets) = val.get("data").and_then(Value::as_array) {
        for bucket in buckets {
            if let Some(results) = bucket.get("results").and_then(Value::as_array) {
                for res in results {
                    *accum_in += res.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                    *accum_cached += res
                        .get("input_cached_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    *accum_out += res
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                }
            }
        }
    }

    // 5. Normalized RackTop / Custom Quota JSON format
    if let Some(pct) = val.get("sessionUsedPercent").and_then(Value::as_f64) {
        account.session_used_percent = pct.clamp(0.0, 100.0);
    }
    if let Some(pct) = val.get("weeklyUsedPercent").and_then(Value::as_f64) {
        account.weekly_used_percent = pct.clamp(0.0, 100.0);
    }
    if let Some(reset) = val.get("sessionResetAt").and_then(Value::as_i64) {
        account.session_reset_at = Some(reset);
    }
    if let Some(reset) = val.get("weeklyResetAt").and_then(Value::as_i64) {
        account.weekly_reset_at = Some(reset);
    }
    if let Some(v) = val.get("inputTokens").and_then(Value::as_u64) {
        *accum_in += v;
    }
    if let Some(v) = val.get("outputTokens").and_then(Value::as_u64) {
        *accum_out += v;
    }
    if let Some(v) = val.get("cachedTokens").and_then(Value::as_u64) {
        *accum_cached += v;
    }
    if let Some(quotas) = val.get("modelQuotas").and_then(Value::as_array) {
        let mut parsed = Vec::new();
        for item in quotas {
            if let Some(model) = item.get("model").and_then(Value::as_str) {
                let frac = item
                    .get("remainingFraction")
                    .and_then(Value::as_f64)
                    .unwrap_or_else(|| {
                        1.0 - item.get("usedPercent").and_then(Value::as_f64).unwrap_or(0.0) / 100.0
                    })
                    .clamp(0.0, 1.0);
                parsed.push(AgentModelQuota {
                    model: model.to_string(),
                    remaining_fraction: frac,
                    used_percent: ((1.0 - frac) * 100.0 * 10.0).round() / 10.0,
                    reset_at: item.get("resetAt").and_then(Value::as_i64),
                });
            }
        }
        if !parsed.is_empty() {
            account.model_quotas = parsed;
        }
    }
}

pub async fn refresh_agent_account_usage(
    database: &Database,
    account_id: &str,
) -> Result<AgentAccountConfig, String> {
    let mut account = database.get_agent_account(account_id)?;
    let now = now_unix();
    let mut total_in = 0u64;
    let mut total_out = 0u64;
    let mut total_cached = 0u64;

    match account.usage_source.as_str() {
        "local_session_dir" => {
            let Some(ref raw_dir) = account.session_dir else {
                return Err("本地会话扫描模式需要配置 sessionDir 目录".into());
            };
            let dir = expand_local_path(raw_dir);
            if !dir.exists() {
                let err = format!("本地会话/用量目录不存在：{}", dir.display());
                account.last_error = Some(err.clone());
                account.last_synced_at = Some(now);
                account.updated_at = now;
                let _ = database.persist_agent_account(&account);
                return Err(err);
            }
            let mut files = Vec::new();
            if dir.is_file() {
                files.push(dir);
            } else {
                collect_files_recursive(&dir, &mut files, 0);
                files.sort();
            }
            for file in files {
                let Ok(content) = std::fs::read_to_string(&file) else {
                    continue;
                };
                let mut file_in = 0u64;
                let mut file_out = 0u64;
                let mut file_cached = 0u64;
                if file.extension().and_then(|e| e.to_str()) == Some("json") {
                    if let Ok(val) = serde_json::from_str::<Value>(&content) {
                        apply_usage_json_value(
                            &mut account,
                            &val,
                            &mut file_in,
                            &mut file_out,
                            &mut file_cached,
                        );
                    }
                } else {
                    for line in content.lines() {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                            apply_usage_json_value(
                                &mut account,
                                &val,
                                &mut file_in,
                                &mut file_out,
                                &mut file_cached,
                            );
                        }
                    }
                }
                total_in = total_in.saturating_add(file_in);
                total_out = total_out.saturating_add(file_out);
                total_cached = total_cached.saturating_add(file_cached);
            }
            account.input_tokens = total_in.max(account.input_tokens);
            account.output_tokens = total_out.max(account.output_tokens);
            account.cached_tokens = total_cached.max(account.cached_tokens);
            account.estimated_cost_usd = estimate_cost_usd(
                &account.vendor,
                account.input_tokens,
                account.output_tokens,
                account.cached_tokens,
            );
            account.last_error = None;
        }
        "usage_api" => {
            let Some(ref url) = account.usage_api_url else {
                return Err("API 用量采集模式需要配置 usageApiUrl".into());
            };
            let secret = database.load_agent_account_secret(&account)?;
            let client = http_client(20)?;
            let mut req = client.get(url);
            if let Some(tok) = secret.as_deref().filter(|s| !s.trim().is_empty()) {
                req = req.bearer_auth(tok.trim());
            }
            let resp = req
                .send()
                .await
                .map_err(|error| format!("请求 Agent 用量接口失败：{error}"))?;
            let status = resp.status();
            let text = resp
                .text()
                .await
                .map_err(|error| format!("读取 Agent 用量响应失败：{error}"))?;
            if !status.is_success() {
                let err = format!("用量接口返回 HTTP {status}：{text}");
                account.last_error = Some(err.clone());
                account.last_synced_at = Some(now);
                account.updated_at = now;
                let _ = database.persist_agent_account(&account);
                return Err(err);
            }
            let payload: Value = serde_json::from_str(&text)
                .map_err(|error| format!("解析用量 JSON 失败：{error}"))?;
            apply_usage_json_value(
                &mut account,
                &payload,
                &mut total_in,
                &mut total_out,
                &mut total_cached,
            );
            if total_in > 0 || total_out > 0 {
                account.input_tokens = total_in.max(account.input_tokens);
                account.output_tokens = total_out.max(account.output_tokens);
                account.cached_tokens = total_cached.max(account.cached_tokens);
            }
            account.estimated_cost_usd = payload
                .get("estimatedCostUsd")
                .and_then(Value::as_f64)
                .unwrap_or_else(|| {
                    estimate_cost_usd(
                        &account.vendor,
                        account.input_tokens,
                        account.output_tokens,
                        account.cached_tokens,
                    )
                });
            account.last_error = None;
        }
        _ => {
            account.estimated_cost_usd = estimate_cost_usd(
                &account.vendor,
                account.input_tokens,
                account.output_tokens,
                account.cached_tokens,
            );
            account.last_error = None;
        }
    }

    compute_remaining_and_health(&mut account);
    account.last_synced_at = Some(now);
    account.updated_at = now;
    database.persist_agent_account(&account)?;
    Ok(account)
}

pub async fn refresh_all_agent_usage(database: &Database) -> Result<AgentUsageSummary, String> {
    let accounts = database.list_agent_accounts(None)?;
    for account in accounts.into_iter().filter(|a| a.enabled) {
        let _ = refresh_agent_account_usage(database, &account.id).await;
    }
    build_usage_summary(database)
}

fn score_account(account: &AgentAccountConfig, task_role: Option<&str>) -> f64 {
    let role_bonus = task_role
        .map(|role| {
            let role_l = role.to_ascii_lowercase();
            if account
                .capability_tags
                .iter()
                .any(|tag| tag.to_ascii_lowercase() == role_l)
            {
                15.0
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    account.remaining_percent + (account.priority as f64 * 0.1) + role_bonus
}

pub fn build_usage_summary(database: &Database) -> Result<AgentUsageSummary, String> {
    let accounts = database.list_agent_accounts(None)?;
    let mut vendors = Vec::new();

    for vendor in ["codex", "antigravity"] {
        let items: Vec<&AgentAccountConfig> =
            accounts.iter().filter(|a| a.vendor == vendor).collect();
        let enabled: Vec<&AgentAccountConfig> = items.iter().copied().filter(|a| a.enabled).collect();
        let healthy: Vec<&AgentAccountConfig> = enabled
            .iter()
            .copied()
            .filter(|a| a.health_status == "healthy" || a.health_status == "low_quota")
            .collect();
        let avg_rem = if enabled.is_empty() {
            0.0
        } else {
            (enabled.iter().map(|a| a.remaining_percent).sum::<f64>() / enabled.len() as f64 * 10.0)
                .round()
                / 10.0
        };
        let max_rem = enabled
            .iter()
            .map(|a| a.remaining_percent)
            .fold(0.0_f64, f64::max);
        let best = healthy
            .iter()
            .copied()
            .max_by(|a, b| score_account(a, None).total_cmp(&score_account(b, None)));

        vendors.push(AgentVendorUsageSummary {
            vendor: vendor.into(),
            account_count: items.len(),
            enabled_count: enabled.len(),
            healthy_count: healthy.len(),
            avg_remaining_percent: avg_rem,
            max_remaining_percent: max_rem,
            total_input_tokens: items.iter().map(|a| a.input_tokens).sum(),
            total_output_tokens: items.iter().map(|a| a.output_tokens).sum(),
            total_cached_tokens: items.iter().map(|a| a.cached_tokens).sum(),
            total_cost_usd: (items.iter().map(|a| a.estimated_cost_usd).sum::<f64>() * 10_000.0)
                .round()
                / 10_000.0,
            recommended_account_id: best.map(|a| a.id.clone()),
            recommended_account_name: best.map(|a| a.name.clone()),
        });
    }

    let best_codex = vendors
        .iter()
        .find(|v| v.vendor == "codex")
        .and_then(|v| v.recommended_account_id.clone());
    let best_antigravity = vendors
        .iter()
        .find(|v| v.vendor == "antigravity")
        .and_then(|v| v.recommended_account_id.clone());
    let best_overall = accounts
        .iter()
        .filter(|a| a.enabled && a.health_status != "exhausted" && a.health_status != "error")
        .max_by(|a, b| score_account(a, None).total_cmp(&score_account(b, None)))
        .map(|a| a.id.clone());

    let total_tokens = accounts
        .iter()
        .map(|a| a.input_tokens.saturating_add(a.output_tokens))
        .sum();
    let total_cost_usd =
        (accounts.iter().map(|a| a.estimated_cost_usd).sum::<f64>() * 10_000.0).round() / 10_000.0;

    Ok(AgentUsageSummary {
        generated_at: now_unix(),
        vendors,
        accounts,
        total_tokens,
        total_cost_usd,
        best_codex_account_id: best_codex,
        best_antigravity_account_id: best_antigravity,
        best_overall_account_id: best_overall,
    })
}

pub fn route_agent_account(
    database: &Database,
    request: &AgentRouteRequest,
) -> Result<AgentRouteDecision, String> {
    let accounts = database.list_agent_accounts(None)?;
    let min_rem = request.min_remaining_percent.unwrap_or(1.0);

    if request.routing_mode == "manual" {
        if let Some(ref account_id) = request
            .preferred_account_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
        {
            let account = accounts
                .into_iter()
                .find(|a| a.id == *account_id)
                .ok_or_else(|| format!("手动指定的 Agent 账号不存在：{account_id}"))?;
            if !account.enabled {
                return Err(format!("手动指定的 Agent 账号“{}”已禁用", account.name));
            }
            return Ok(AgentRouteDecision {
                score: score_account(&account, request.task_role.as_deref()),
                reason: format!(
                    "手动指定账号：{}（{} · 剩余额度 {:.1}%）",
                    account.name, account.vendor, account.remaining_percent
                ),
                routing_mode: "manual".into(),
                account,
            });
        }
    }

    let preferred_vendor = request
        .preferred_vendor
        .as_deref()
        .filter(|v| !v.trim().is_empty() && *v != "auto");

    let mut candidates: Vec<AgentAccountConfig> = accounts
        .into_iter()
        .filter(|a| a.enabled && a.remaining_percent >= min_rem && a.health_status != "exhausted")
        .filter(|a| preferred_vendor.is_none_or(|v| a.vendor == v))
        .collect();

    if candidates.is_empty() {
        return Err(match preferred_vendor {
            Some(v) => format!("没有可用的 {v} 账号（可能已禁用或剩余额度不足 {min_rem:.0}%）"),
            None => "没有可用的 Codex 或 Antigravity 账号，请先在 Agent 协同中心添加".into(),
        });
    }

    candidates.sort_by(|a, b| {
        score_account(b, request.task_role.as_deref())
            .total_cmp(&score_account(a, request.task_role.as_deref()))
    });
    let chosen = candidates.remove(0);
    let score = score_account(&chosen, request.task_role.as_deref());
    let reason = format!(
        "自动额度路由：选中 {}（{} · 剩余 {:.1}%，5h 已用 {:.1}%，优先级 {}）",
        chosen.name,
        chosen.vendor,
        chosen.remaining_percent,
        chosen.session_used_percent,
        chosen.priority
    );
    Ok(AgentRouteDecision {
        account: chosen,
        routing_mode: "auto_quota".into(),
        score: (score * 10.0).round() / 10.0,
        reason,
    })
}

async fn invoke_account_llm(
    database: &Database,
    account: &AgentAccountConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<(String, u64, u64, u64), String> {
    let secret = database.load_agent_account_secret(account)?;
    let client = http_client(90)?;
    let started = Instant::now();

    let (reply, in_tok, out_tok) = match account.protocol.as_str() {
        "anthropic" => {
            let trimmed = account.base_url.trim_end_matches('/');
            let url = if trimmed.ends_with("/messages") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1") {
                format!("{trimmed}/messages")
            } else {
                format!("{trimmed}/v1/messages")
            };
            let mut req = client
                .post(&url)
                .header("anthropic-version", "2023-06-01")
                .json(&json!({
                    "model": account.model,
                    "system": system_prompt,
                    "max_tokens": 2048,
                    "messages": [{ "role": "user", "content": user_prompt }]
                }));
            if let Some(key) = secret.as_deref().filter(|s| !s.trim().is_empty()) {
                req = req.header("x-api-key", key.trim());
            }
            let resp = req
                .send()
                .await
                .map_err(|error| format!("调用 {} 失败：{error}", account.name))?;
            let status = resp.status();
            let text = resp.text().await.map_err(|e| e.to_string())?;
            if !status.is_success() {
                return Err(format!("{} 返回 HTTP {status}：{text}", account.name));
            }
            let val: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let content = val["content"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            let i = val["usage"]["input_tokens"].as_u64().unwrap_or(0);
            let o = val["usage"]["output_tokens"].as_u64().unwrap_or(0);
            (content, i, o)
        }
        "gemini" => {
            let trimmed = account.base_url.trim_end_matches('/');
            let mut url = if trimmed.contains(":generateContent") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
                format!("{trimmed}/models/{}:generateContent", account.model)
            } else {
                format!("{trimmed}/v1beta/models/{}:generateContent", account.model)
            };
            if let Some(key) = secret.as_deref().filter(|s| !s.trim().is_empty()) {
                let sep = if url.contains('?') { '&' } else { '?' };
                url.push_str(&format!("{sep}key={}", key.trim()));
            }
            let resp = client
                .post(&url)
                .json(&json!({
                    "systemInstruction": { "parts": [{ "text": system_prompt }] },
                    "contents": [{ "role": "user", "parts": [{ "text": user_prompt }] }]
                }))
                .send()
                .await
                .map_err(|error| format!("调用 {} 失败：{error}", account.name))?;
            let status = resp.status();
            let text = resp.text().await.map_err(|e| e.to_string())?;
            if !status.is_success() {
                return Err(format!("{} 返回 HTTP {status}：{text}", account.name));
            }
            let val: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let content = val["candidates"][0]["content"]["parts"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| p.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            let i = val["usageMetadata"]["promptTokenCount"]
                .as_u64()
                .unwrap_or(0);
            let o = val["usageMetadata"]["candidatesTokenCount"]
                .as_u64()
                .unwrap_or(0);
            (content, i, o)
        }
        _ => {
            let trimmed = account.base_url.trim_end_matches('/');
            let url = if trimmed.ends_with("/chat/completions") {
                trimmed.to_string()
            } else if trimmed.ends_with("/v1") {
                format!("{trimmed}/chat/completions")
            } else {
                format!("{trimmed}/v1/chat/completions")
            };
            let mut req = client.post(&url).json(&json!({
                "model": account.model,
                "temperature": 0.2,
                "max_tokens": 2048,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            }));
            if let Some(key) = secret.as_deref().filter(|s| !s.trim().is_empty()) {
                req = req.bearer_auth(key.trim());
            }
            let resp = req
                .send()
                .await
                .map_err(|error| format!("调用 {} 失败：{error}", account.name))?;
            let status = resp.status();
            let text = resp.text().await.map_err(|e| e.to_string())?;
            if !status.is_success() {
                return Err(format!("{} 返回 HTTP {status}：{text}", account.name));
            }
            let val: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let content = val["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let i = val["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
            let o = val["usage"]["completion_tokens"].as_u64().unwrap_or(0);
            (content, i, o)
        }
    };

    let latency_ms = started.elapsed().as_millis() as u64;
    let final_in = if in_tok > 0 {
        in_tok
    } else {
        ((system_prompt.len() + user_prompt.len()) / 4).max(1) as u64
    };
    let final_out = if out_tok > 0 {
        out_tok
    } else {
        (reply.len() / 4).max(1) as u64
    };

    // Meter tokens & cost back onto the account immediately.
    if let Ok(mut latest) = database.get_agent_account(&account.id) {
        latest.input_tokens = latest.input_tokens.saturating_add(final_in);
        latest.output_tokens = latest.output_tokens.saturating_add(final_out);
        latest.estimated_cost_usd = estimate_cost_usd(
            &latest.vendor,
            latest.input_tokens,
            latest.output_tokens,
            latest.cached_tokens,
        );
        compute_remaining_and_health(&mut latest);
        latest.updated_at = now_unix();
        let _ = database.persist_agent_account(&latest);
    }

    Ok((reply, final_in, final_out, latency_ms))
}

fn parse_master_subtasks(master_reply: &str) -> Vec<AgentSubtaskSpec> {
    let trimmed = master_reply.trim();
    let candidate = if let Some(start) = trimmed.find("```json") {
        let rest = &trimmed[start + 7..];
        rest.find("```").map(|end| rest[..end].trim()).unwrap_or(rest)
    } else if let Some(start) = trimmed.find('[') {
        trimmed
            .rfind(']')
            .map(|end| &trimmed[start..=end])
            .unwrap_or(trimmed)
    } else {
        trimmed
    };

    if let Ok(list) = serde_json::from_str::<Vec<AgentSubtaskSpec>>(candidate) {
        if !list.is_empty() {
            return list;
        }
    }
    if let Ok(obj) = serde_json::from_str::<Value>(candidate) {
        if let Some(subtasks) = obj.get("subtasks") {
            if let Ok(list) = serde_json::from_value::<Vec<AgentSubtaskSpec>>(subtasks.clone()) {
                if !list.is_empty() {
                    return list;
                }
            }
        }
    }
    Vec::new()
}

pub async fn run_agent_dialogue(
    database: &Database,
    request: AgentDialogueRequest,
) -> Result<AgentDialogueSession, String> {
    if request.goal.trim().is_empty() {
        return Err("协同任务目标不能为空".into());
    }
    if !matches!(request.mode.as_str(), "master_delegate" | "peer_dialogue") {
        return Err("协同模式必须为 master_delegate 或 peer_dialogue".into());
    }
    if !matches!(request.routing_mode.as_str(), "auto_quota" | "manual") {
        return Err("额度路由模式必须为 auto_quota 或 manual".into());
    }

    let now = now_unix();
    let title = request
        .title
        .clone()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| request.goal.chars().take(36).collect());
    let mut session = AgentDialogueSession {
        id: Uuid::new_v4().to_string(),
        title,
        mode: request.mode.clone(),
        routing_mode: request.routing_mode.clone(),
        master_account_id: request.master_account_id.clone(),
        codex_account_id: request.codex_account_id.clone(),
        antigravity_account_id: request.antigravity_account_id.clone(),
        project_id: request.project_id.clone(),
        goal: request.goal.trim().to_string(),
        status: "running".into(),
        turns: Vec::new(),
        final_summary: None,
        total_tokens: 0,
        total_cost_usd: 0.0,
        created_at: now,
        finished_at: None,
    };
    database.save_agent_dialogue(&session)?;

    let usage_snapshot = build_usage_summary(database)?;
    let account_brief: Vec<Value> = usage_snapshot
        .accounts
        .iter()
        .filter(|a| a.enabled)
        .map(|a| {
            json!({
                "id": a.id,
                "name": a.name,
                "vendor": a.vendor,
                "model": a.model,
                "remainingPercent": a.remaining_percent,
                "capabilities": a.capability_tags
            })
        })
        .collect();

    let execute_turn = |session: &mut AgentDialogueSession,
                        round: u32,
                        speaker_role: &str,
                        decision: &AgentRouteDecision,
                        task_title: &str,
                        prompt: &str,
                        outcome: Result<(String, u64, u64, u64), String>| {
        let ts = now_unix();
        match outcome {
            Ok((response, in_tok, out_tok, latency_ms)) => {
                let cost = estimate_cost_usd(&decision.account.vendor, in_tok, out_tok, 0);
                session.total_tokens = session
                    .total_tokens
                    .saturating_add(in_tok.saturating_add(out_tok));
                session.total_cost_usd = ((session.total_cost_usd + cost) * 10_000.0).round() / 10_000.0;
                session.turns.push(AgentDialogueTurn {
                    id: Uuid::new_v4().to_string(),
                    round,
                    speaker_role: speaker_role.into(),
                    vendor: decision.account.vendor.clone(),
                    account_id: decision.account.id.clone(),
                    account_name: decision.account.name.clone(),
                    model: decision.account.model.clone(),
                    routing_reason: decision.reason.clone(),
                    task_title: task_title.into(),
                    prompt: prompt.into(),
                    response,
                    input_tokens: in_tok,
                    output_tokens: out_tok,
                    estimated_cost_usd: cost,
                    latency_ms,
                    ok: true,
                    error: None,
                    created_at: ts,
                });
            }
            Err(error) => {
                session.turns.push(AgentDialogueTurn {
                    id: Uuid::new_v4().to_string(),
                    round,
                    speaker_role: speaker_role.into(),
                    vendor: decision.account.vendor.clone(),
                    account_id: decision.account.id.clone(),
                    account_name: decision.account.name.clone(),
                    model: decision.account.model.clone(),
                    routing_reason: decision.reason.clone(),
                    task_title: task_title.into(),
                    prompt: prompt.into(),
                    response: String::new(),
                    input_tokens: 0,
                    output_tokens: 0,
                    estimated_cost_usd: 0.0,
                    latency_ms: 0,
                    ok: false,
                    error: Some(error),
                    created_at: ts,
                });
            }
        }
    };

    if request.mode == "master_delegate" {
        // 1. Resolve Master Agent
        let master_decision = route_agent_account(
            database,
            &AgentRouteRequest {
                preferred_vendor: None,
                preferred_account_id: request.master_account_id.clone(),
                routing_mode: if request.master_account_id.is_some() {
                    "manual".into()
                } else {
                    request.routing_mode.clone()
                },
                task_role: Some("orchestration".into()),
                min_remaining_percent: Some(1.0),
            },
        )?;
        session.master_account_id = Some(master_decision.account.id.clone());

        let subtasks = if !request.subtasks.is_empty() {
            request.subtasks.clone()
        } else {
            let plan_prompt = format!(
                "目标任务：{}\n可用子 Agent 账号及实时剩余额度：{}\n\n请将该任务拆分为 2 个互补子任务（例如一个由 Antigravity 规划/审查，一个由 Codex 编写脚本/实现），严格以 JSON 数组返回：[{{\"title\":\"...\",\"targetVendor\":\"antigravity\"|\"codex\"|\"auto\",\"instruction\":\"...\"}}]",
                session.goal,
                serde_json::to_string(&account_brief).unwrap_or_default()
            );
            let outcome = invoke_account_llm(
                database,
                &master_decision.account,
                "你是 RackTop 总编排 Agent，负责根据 Codex 与 Antigravity 多账号实时额度拆分任务并分配给最合适的子 Agent。",
                &plan_prompt,
            )
            .await;
            let raw_reply = outcome
                .as_ref()
                .map(|(text, ..)| text.clone())
                .unwrap_or_default();
            execute_turn(
                &mut session,
                1,
                "master",
                &master_decision,
                "总 Agent 任务拆解与额度规划",
                &plan_prompt,
                outcome,
            );
            let _ = database.save_agent_dialogue(&session);

            let parsed = parse_master_subtasks(&raw_reply);
            if parsed.is_empty() {
                vec![
                    AgentSubtaskSpec {
                        title: "架构与实验策略规划".into(),
                        target_vendor: "antigravity".into(),
                        account_id: request.antigravity_account_id.clone(),
                        instruction: format!("围绕目标制定详细方案与风险检查：{}", session.goal),
                    },
                    AgentSubtaskSpec {
                        title: "可执行代码与脚本实现".into(),
                        target_vendor: "codex".into(),
                        account_id: request.codex_account_id.clone(),
                        instruction: format!("根据目标输出具体可执行脚本与验证步骤：{}", session.goal),
                    },
                ]
            } else {
                parsed
            }
        };

        // 2. Execute each Sub-Agent with automatic or manual quota routing
        let mut sub_outputs = Vec::new();
        for (idx, sub) in subtasks.iter().enumerate() {
            let explicit_acc = sub.account_id.clone().or_else(|| {
                if request.routing_mode == "manual" {
                    if sub.target_vendor == "codex" {
                        request.codex_account_id.clone()
                    } else if sub.target_vendor == "antigravity" {
                        request.antigravity_account_id.clone()
                    } else {
                        None
                    }
                } else {
                    None
                }
            });
            let sub_decision = route_agent_account(
                database,
                &AgentRouteRequest {
                    preferred_vendor: Some(sub.target_vendor.clone()),
                    preferred_account_id: explicit_acc.clone(),
                    routing_mode: if explicit_acc.is_some() {
                        "manual".into()
                    } else {
                        "auto_quota".into()
                    },
                    task_role: None,
                    min_remaining_percent: Some(1.0),
                },
            )
            .or_else(|_| {
                // Fallback to any healthy account if specific vendor is exhausted.
                route_agent_account(
                    database,
                    &AgentRouteRequest {
                        preferred_vendor: None,
                        preferred_account_id: None,
                        routing_mode: "auto_quota".into(),
                        task_role: None,
                        min_remaining_percent: Some(1.0),
                    },
                )
            })?;

            let sub_prompt = format!(
                "总目标：{}\n你负责的子任务（#{} {}）：\n{}\n{}\n\n请输出简洁、结构化、可直接落地的结果。",
                session.goal,
                idx + 1,
                sub.title,
                sub.instruction,
                if sub_outputs.is_empty() {
                    String::new()
                } else {
                    format!("前置子 Agent 已完成产出：\n{}", sub_outputs.join("\n---\n"))
                }
            );
            let outcome = invoke_account_llm(
                database,
                &sub_decision.account,
                &format!(
                    "你是 RackTop 调度的 {} 子 Agent（账号：{}），专注高质量完成分配到的子任务。",
                    sub_decision.account.vendor, sub_decision.account.name
                ),
                &sub_prompt,
            )
            .await;
            if let Ok((ref reply, ..)) = outcome {
                sub_outputs.push(format!(
                    "[{} / {} · {}]:\n{}",
                    sub.title, sub_decision.account.vendor, sub_decision.account.name, reply
                ));
            }
            execute_turn(
                &mut session,
                (idx + 2) as u32,
                "subagent",
                &sub_decision,
                &sub.title,
                &sub_prompt,
                outcome,
            );
            let _ = database.save_agent_dialogue(&session);
        }

        // 3. Master Agent final synthesis
        let synth_prompt = format!(
            "总目标：{}\n各子 Agent 产出如下：\n{}\n\n请汇总最终结论与下一步执行清单。",
            session.goal,
            sub_outputs.join("\n\n")
        );
        let synth_outcome = invoke_account_llm(
            database,
            &master_decision.account,
            "你是 RackTop 总编排 Agent，请整合所有 Codex 与 Antigravity 子 Agent 的产出并给出清晰总结。",
            &synth_prompt,
        )
        .await;
        let summary_text = synth_outcome
            .as_ref()
            .map(|(text, ..)| text.clone())
            .ok();
        execute_turn(
            &mut session,
            (subtasks.len() + 2) as u32,
            "synthesis",
            &master_decision,
            "总 Agent 汇总与结论",
            &synth_prompt,
            synth_outcome,
        );
        session.final_summary = summary_text;
    } else {
        // peer_dialogue: Direct multi-round cross-dialogue between Antigravity <-> Codex
        let rounds = request.rounds.clamp(1, 6);
        let agy_decision = route_agent_account(
            database,
            &AgentRouteRequest {
                preferred_vendor: Some("antigravity".into()),
                preferred_account_id: request.antigravity_account_id.clone(),
                routing_mode: if request.antigravity_account_id.is_some() {
                    "manual".into()
                } else {
                    request.routing_mode.clone()
                },
                task_role: Some("planning".into()),
                min_remaining_percent: Some(1.0),
            },
        )?;
        let codex_decision = route_agent_account(
            database,
            &AgentRouteRequest {
                preferred_vendor: Some("codex".into()),
                preferred_account_id: request.codex_account_id.clone(),
                routing_mode: if request.codex_account_id.is_some() {
                    "manual".into()
                } else {
                    request.routing_mode.clone()
                },
                task_role: Some("coding".into()),
                min_remaining_percent: Some(1.0),
            },
        )?;
        session.antigravity_account_id = Some(agy_decision.account.id.clone());
        session.codex_account_id = Some(codex_decision.account.id.clone());

        let mut transcript = Vec::new();
        for round in 1..=rounds {
            // Antigravity speaks
            let agy_prompt = if transcript.is_empty() {
                format!(
                    "协作目标：{}\n这是第 1 轮对话，请先提出整体方案、架构边界与关键约束，交给 Codex 实现与核验。",
                    session.goal
                )
            } else {
                format!(
                    "协作目标：{}\n历史对话：\n{}\n\n这是第 {round} 轮，请审查 Codex 上一轮回复，指出改进点或确认达成一致。",
                    session.goal,
                    transcript.join("\n\n")
                )
            };
            let agy_out = invoke_account_llm(
                database,
                &agy_decision.account,
                "你是 Antigravity 协作 Agent，正在与 Codex Agent 进行多轮技术对话以共同完成目标。",
                &agy_prompt,
            )
            .await;
            if let Ok((ref text, ..)) = agy_out {
                transcript.push(format!("[Round {round} · Antigravity ({})]:\n{text}", agy_decision.account.name));
            }
            execute_turn(
                &mut session,
                round,
                "antigravity",
                &agy_decision,
                &format!("第 {round} 轮 · Antigravity 发言"),
                &agy_prompt,
                agy_out,
            );
            let _ = database.save_agent_dialogue(&session);

            // Codex responds
            let codex_prompt = format!(
                "协作目标：{}\n对话记录：\n{}\n\n这是第 {round} 轮，请直接回应 Antigravity，给出具体的代码/脚本/执行方案与边界处理。",
                session.goal,
                transcript.join("\n\n")
            );
            let codex_out = invoke_account_llm(
                database,
                &codex_decision.account,
                "你是 Codex 协作 Agent，正在与 Antigravity Agent 进行多轮技术对话并负责工程落地与验证。",
                &codex_prompt,
            )
            .await;
            if let Ok((ref text, ..)) = codex_out {
                transcript.push(format!("[Round {round} · Codex ({})]:\n{text}", codex_decision.account.name));
            }
            execute_turn(
                &mut session,
                round,
                "codex",
                &codex_decision,
                &format!("第 {round} 轮 · Codex 回应"),
                &codex_prompt,
                codex_out,
            );
            let _ = database.save_agent_dialogue(&session);
        }

        session.final_summary = session
            .turns
            .last()
            .filter(|turn| turn.ok)
            .map(|turn| turn.response.clone());
    }

    let any_failed = session.turns.iter().all(|turn| !turn.ok);
    session.status = if any_failed {
        "failed".into()
    } else {
        "completed".into()
    };
    session.finished_at = Some(now_unix());
    database.save_agent_dialogue(&session)?;
    Ok(session)
}
