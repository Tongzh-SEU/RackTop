use crate::agent_tools::{ToolDefinition, execute_tool, list_tool_definitions};
use crate::models::{
    AiDispatchRequest, AiProviderConfig, AiProviderTestResult, AiTaskRecord, AiToolCallRecord,
};
use crate::storage::Database;
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn ensure_rustls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn http_client(timeout_seconds: u64) -> Result<reqwest::Client, String> {
    ensure_rustls_provider();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_seconds.clamp(5, 600)))
        .build()
        .map_err(|error| format!("无法创建 HTTP 客户端：{error}"))
}

#[derive(Debug)]
struct ModelToolCall {
    id: String,
    name: String,
    arguments: Value,
}

#[derive(Debug)]
struct ModelTurn {
    text: Option<String>,
    tool_calls: Vec<ModelToolCall>,
}

fn build_cluster_context_summary(database: &Database) -> String {
    let servers = database.list_servers().unwrap_or_default();
    let snapshots = database.list_latest_snapshots().unwrap_or_default();
    let projects = database.list_projects().unwrap_or_default();
    let allocations = database
        .list_project_gpu_allocations(None, None, None)
        .unwrap_or_default();
    let experiments = database
        .list_experiment_jobs(None, None)
        .unwrap_or_default();

    let server_summary: Vec<Value> = servers
        .iter()
        .map(|server| {
            let snap = snapshots.iter().find(|item| item.server_id == server.id);
            let gpus: Vec<Value> = snap
                .map(|s| {
                    s.gpus
                        .iter()
                        .map(|gpu| {
                            json!({
                                "index": gpu.index,
                                "name": gpu.name,
                                "utilPct": gpu.utilization,
                                "memUsedMb": gpu.memory_used_mb,
                                "memTotalMb": gpu.memory_total_mb
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "id": server.id,
                "name": server.name,
                "host": server.host,
                "status": server.status,
                "gpus": gpus
            })
        })
        .collect();

    let project_summary: Vec<Value> = projects
        .iter()
        .filter(|p| p.kind == "project")
        .map(|p| json!({ "id": p.id, "name": p.name, "sourceServerId": p.source_server_id, "sourcePath": p.source_path }))
        .collect();

    let alloc_summary: Vec<Value> = allocations
        .iter()
        .map(|a| {
            json!({
                "id": a.id,
                "projectId": a.project_id,
                "serverId": a.server_id,
                "gpuIndex": a.gpu_index,
                "mode": a.mode,
                "status": a.status,
                "priority": a.priority
            })
        })
        .collect();

    let exp_summary: Vec<Value> = experiments
        .iter()
        .take(25)
        .map(|e| {
            json!({
                "id": e.id,
                "name": e.name,
                "projectId": e.project_id,
                "status": e.status,
                "serverId": e.server_id,
                "gpuIndices": e.gpu_indices,
                "gpuCount": e.gpu_count,
                "exitCode": e.exit_code,
                "errorMessage": e.error_message
            })
        })
        .collect();

    serde_json::to_string_pretty(&json!({
        "servers": server_summary,
        "projects": project_summary,
        "gpuAllocations": alloc_summary,
        "experiments": exp_summary
    }))
    .unwrap_or_else(|_| "{}".into())
}

fn openai_tools_schema(tools: &[ToolDefinition]) -> Value {
    Value::Array(
        tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.input_schema
                    }
                })
            })
            .collect(),
    )
}

fn anthropic_tools_schema(tools: &[ToolDefinition]) -> Value {
    Value::Array(
        tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": tool.input_schema
                })
            })
            .collect(),
    )
}

fn gemini_tools_schema(tools: &[ToolDefinition]) -> Value {
    json!([{
        "functionDeclarations": tools.iter().map(|tool| json!({
            "name": tool.name,
            "description": tool.description,
            "parameters": tool.input_schema
        })).collect::<Vec<_>>()
    }])
}

fn openai_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

fn anthropic_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/messages") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/messages")
    } else {
        format!("{trimmed}/v1/messages")
    }
}

fn gemini_endpoint(base_url: &str, model: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.contains(":generateContent") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
        format!("{trimmed}/models/{model}:generateContent")
    } else {
        format!("{trimmed}/v1beta/models/{model}:generateContent")
    }
}

async fn call_openai_compatible(
    client: &reqwest::Client,
    provider: &AiProviderConfig,
    api_key: Option<&str>,
    messages: &[Value],
    tools: &[ToolDefinition],
) -> Result<ModelTurn, String> {
    let url = openai_endpoint(&provider.base_url);
    let mut body = json!({
        "model": provider.model,
        "messages": messages,
        "temperature": provider.temperature,
        "max_tokens": provider.max_tokens
    });
    if !tools.is_empty() {
        body["tools"] = openai_tools_schema(tools);
        body["tool_choice"] = json!("auto");
    }

    let mut request = client.post(&url).json(&body);
    if let Some(key) = api_key.filter(|value| !value.trim().is_empty()) {
        request = request.bearer_auth(key.trim());
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("调用 AI API 失败（{url}）：{error}"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("读取 AI API 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(format!("AI API 返回 HTTP {status}：{text}"));
    }
    let payload: Value =
        serde_json::from_str(&text).map_err(|error| format!("解析 AI JSON 响应失败：{error}"))?;
    let message = payload
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(|choice| choice.get("message"))
        .ok_or_else(|| format!("AI 响应缺少 choices[0].message：{text}"))?;

    let content = message
        .get("content")
        .and_then(Value::as_str)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let mut tool_calls = Vec::new();
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let Some(function) = call.get("function") else {
                continue;
            };
            let Some(name) = function.get("name").and_then(Value::as_str) else {
                continue;
            };
            let arguments = match function.get("arguments") {
                Some(Value::String(raw)) => serde_json::from_str(raw).unwrap_or_else(|_| json!({})),
                Some(other) => other.clone(),
                None => json!({}),
            };
            tool_calls.push(ModelToolCall {
                id,
                name: name.to_string(),
                arguments,
            });
        }
    }

    Ok(ModelTurn {
        text: content,
        tool_calls,
    })
}

async fn call_anthropic(
    client: &reqwest::Client,
    provider: &AiProviderConfig,
    api_key: Option<&str>,
    system_prompt: &str,
    messages: &[Value],
    tools: &[ToolDefinition],
) -> Result<ModelTurn, String> {
    let url = anthropic_endpoint(&provider.base_url);
    let mut body = json!({
        "model": provider.model,
        "system": system_prompt,
        "messages": messages,
        "temperature": provider.temperature,
        "max_tokens": provider.max_tokens
    });
    if !tools.is_empty() {
        body["tools"] = anthropic_tools_schema(tools);
    }

    let mut request = client
        .post(&url)
        .header("anthropic-version", "2023-06-01")
        .json(&body);
    if let Some(key) = api_key.filter(|value| !value.trim().is_empty()) {
        request = request.header("x-api-key", key.trim());
    }
    let response = request
        .send()
        .await
        .map_err(|error| format!("调用 Anthropic API 失败（{url}）：{error}"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("读取 Anthropic 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(format!("Anthropic API 返回 HTTP {status}：{text}"));
    }
    let payload: Value =
        serde_json::from_str(&text).map_err(|error| format!("解析 Anthropic JSON 失败：{error}"))?;

    let mut texts = Vec::new();
    let mut tool_calls = Vec::new();
    if let Some(blocks) = payload.get("content").and_then(Value::as_array) {
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(t) = block.get("text").and_then(Value::as_str) {
                        texts.push(t.to_string());
                    }
                }
                Some("tool_use") => {
                    let id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| Uuid::new_v4().to_string());
                    if let Some(name) = block.get("name").and_then(Value::as_str) {
                        tool_calls.push(ModelToolCall {
                            id,
                            name: name.to_string(),
                            arguments: block.get("input").cloned().unwrap_or_else(|| json!({})),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    let combined = texts.join("\n").trim().to_string();
    Ok(ModelTurn {
        text: (!combined.is_empty()).then_some(combined),
        tool_calls,
    })
}

async fn call_gemini(
    client: &reqwest::Client,
    provider: &AiProviderConfig,
    api_key: Option<&str>,
    system_prompt: &str,
    contents: &[Value],
    tools: &[ToolDefinition],
) -> Result<ModelTurn, String> {
    let mut url = gemini_endpoint(&provider.base_url, &provider.model);
    if let Some(key) = api_key.filter(|value| !value.trim().is_empty()) {
        let separator = if url.contains('?') { '&' } else { '?' };
        url.push_str(&format!("{separator}key={}", key.trim()));
    }
    let mut body = json!({
        "systemInstruction": { "parts": [{ "text": system_prompt }] },
        "contents": contents,
        "generationConfig": {
            "temperature": provider.temperature,
            "maxOutputTokens": provider.max_tokens
        }
    });
    if !tools.is_empty() {
        body["tools"] = gemini_tools_schema(tools);
    }

    let response = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|error| format!("调用 Gemini API 失败：{error}"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("读取 Gemini 响应失败：{error}"))?;
    if !status.is_success() {
        return Err(format!("Gemini API 返回 HTTP {status}：{text}"));
    }
    let payload: Value =
        serde_json::from_str(&text).map_err(|error| format!("解析 Gemini JSON 失败：{error}"))?;
    let mut texts = Vec::new();
    let mut tool_calls = Vec::new();
    if let Some(parts) = payload
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
    {
        for part in parts {
            if let Some(t) = part.get("text").and_then(Value::as_str) {
                texts.push(t.to_string());
            }
            if let Some(fc) = part.get("functionCall") {
                if let Some(name) = fc.get("name").and_then(Value::as_str) {
                    tool_calls.push(ModelToolCall {
                        id: Uuid::new_v4().to_string(),
                        name: name.to_string(),
                        arguments: fc.get("args").cloned().unwrap_or_else(|| json!({})),
                    });
                }
            }
        }
    }
    let combined = texts.join("\n").trim().to_string();
    Ok(ModelTurn {
        text: (!combined.is_empty()).then_some(combined),
        tool_calls,
    })
}

pub async fn test_ai_provider(
    database: &Database,
    provider_id: &str,
) -> Result<AiProviderTestResult, String> {
    let provider = database.get_ai_provider(provider_id)?;
    let api_key = database.load_ai_provider_secret(&provider)?;
    let client = http_client(provider.timeout_seconds.min(30))?;
    let started = Instant::now();

    let probe = match provider.protocol.as_str() {
        "anthropic" => {
            call_anthropic(
                &client,
                &provider,
                api_key.as_deref(),
                "You are a concise connectivity probe.",
                &[json!({ "role": "user", "content": "Reply with OK." })],
                &[],
            )
            .await
        }
        "gemini" => {
            call_gemini(
                &client,
                &provider,
                api_key.as_deref(),
                "You are a concise connectivity probe.",
                &[json!({ "role": "user", "parts": [{ "text": "Reply with OK." }] })],
                &[],
            )
            .await
        }
        _ => {
            call_openai_compatible(
                &client,
                &provider,
                api_key.as_deref(),
                &[
                    json!({ "role": "system", "content": "Reply with OK." }),
                    json!({ "role": "user", "content": "Connectivity check." }),
                ],
                &[],
            )
            .await
        }
    };

    let latency_ms = started.elapsed().as_millis() as u64;
    match probe {
        Ok(turn) => Ok(AiProviderTestResult {
            ok: true,
            provider_id: provider.id,
            model: provider.model,
            latency_ms,
            reply_preview: turn.text.or_else(|| Some("OK".into())),
            error: None,
        }),
        Err(error) => Ok(AiProviderTestResult {
            ok: false,
            provider_id: provider.id,
            model: provider.model,
            latency_ms,
            reply_preview: None,
            error: Some(error),
        }),
    }
}

pub fn dispatch_ai_task<'a>(
    database: &'a Database,
    request: AiDispatchRequest,
    recursion_depth: u8,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<AiTaskRecord, String>> + Send + 'a>> {
    Box::pin(async move {
        if recursion_depth > 1 {
            return Err("AI 递归调度达到上限，已阻止嵌套调用".into());
        }
        if request.prompt.trim().is_empty() {
            return Err("任务提示词不能为空".into());
        }
        let provider = database.resolve_ai_provider(request.provider_id.as_deref())?;
        let api_key = database.load_ai_provider_secret(&provider)?;
        let client = http_client(provider.timeout_seconds)?;

        let execution_mode = request
            .execution_mode
            .clone()
            .unwrap_or_else(|| {
                if provider.allow_tool_execution {
                    "execute".into()
                } else {
                    "plan_only".into()
                }
            });
        let allow_write = execution_mode == "execute" && provider.allow_tool_execution;
        let trigger = request.trigger.clone().unwrap_or_else(|| "user".into());
        let max_rounds = request.max_tool_rounds.unwrap_or(6).clamp(1, 10);

        let context_summary = build_cluster_context_summary(database);
        let task_id = Uuid::new_v4().to_string();
        let created_at = now_unix();
        let mut record = AiTaskRecord {
            id: task_id.clone(),
            provider_id: provider.id.clone(),
            provider_name: provider.name.clone(),
            model: provider.model.clone(),
            trigger,
            execution_mode: execution_mode.clone(),
            prompt: request.prompt.trim().to_string(),
            context_summary: Some(context_summary.clone()),
            project_id: request.project_id.clone(),
            experiment_id: request.experiment_id.clone(),
            status: "running".into(),
            response_text: None,
            tool_calls: Vec::new(),
            error: None,
            created_at,
            finished_at: None,
        };
        database.save_ai_task(&record)?;

        let tools: Vec<ToolDefinition> = list_tool_definitions()
            .into_iter()
            .filter(|tool| tool.name != "racktop_dispatch_ai_task")
            .collect();

        let base_system = provider.system_prompt.clone().unwrap_or_else(|| {
            "你是 RackTop GPU 集群与实验编排智能管理助手。你可以通过工具查询服务器与 GPU 实时状态、管理项目级显卡分配（精确到服务器和显卡号）、扫描与调度自动化实验脚本。操作前请确认目标 ID 和显卡冲突，并在最后给出简洁明确的中文总结。".into()
        });
        let system_prompt = format!(
            "{base_system}\n\n当前执行模式：{execution_mode}（写操作权限：{}）。\n当前集群上下文：\n{context_summary}",
            if allow_write { "允许" } else { "仅规划/只读" }
        );

        let user_prompt = record.prompt.clone();
        let result: Result<String, String> = match provider.protocol.as_str() {
            "anthropic" => {
                run_anthropic_loop(
                    database,
                    &client,
                    &provider,
                    api_key.as_deref(),
                    &system_prompt,
                    &user_prompt,
                    &tools,
                    allow_write,
                    max_rounds,
                    &mut record,
                )
                .await
            }
            "gemini" => {
                run_gemini_loop(
                    database,
                    &client,
                    &provider,
                    api_key.as_deref(),
                    &system_prompt,
                    &user_prompt,
                    &tools,
                    allow_write,
                    max_rounds,
                    &mut record,
                )
                .await
            }
            _ => {
                run_openai_loop(
                    database,
                    &client,
                    &provider,
                    api_key.as_deref(),
                    &system_prompt,
                    &user_prompt,
                    &tools,
                    allow_write,
                    max_rounds,
                    &mut record,
                )
                .await
            }
        };

        record.finished_at = Some(now_unix());
        match result {
            Ok(final_text) => {
                record.status = "completed".into();
                record.response_text = Some(final_text);
                record.error = None;
            }
            Err(error) => {
                record.status = "failed".into();
                record.error = Some(error);
            }
        }
        database.save_ai_task(&record)?;
        Ok(record)
    })
}

async fn execute_agent_tool_for_ai(
    database: &Database,
    provider: &AiProviderConfig,
    tool_call: &ModelToolCall,
    tools: &[ToolDefinition],
    allow_write: bool,
) -> AiToolCallRecord {
    let started = Instant::now();
    let is_mutating = tools
        .iter()
        .find(|item| item.name == tool_call.name)
        .map(|item| item.mutating)
        .unwrap_or(true);

    if is_mutating && !allow_write {
        return AiToolCallRecord {
            id: tool_call.id.clone(),
            tool_name: tool_call.name.clone(),
            arguments: tool_call.arguments.clone(),
            result: json!({
                "plannedOnly": true,
                "message": "当前为只读/仅规划模式，已记录计划操作但未实际执行写操作。"
            }),
            ok: true,
            executed: false,
            duration_ms: started.elapsed().as_millis() as u64,
        };
    }

    let mut args = tool_call.arguments.clone();
    if tool_call.name == "racktop_create_gpu_allocation"
        || tool_call.name == "racktop_update_gpu_allocation"
    {
        if let Some(obj) = args.as_object_mut() {
            obj.entry("assignedBy".to_string())
                .or_insert_with(|| Value::String(format!("ai:{}", provider.name)));
        }
    }

    match execute_tool(database, &tool_call.name, args, allow_write, 1).await {
        Ok(value) => AiToolCallRecord {
            id: tool_call.id.clone(),
            tool_name: tool_call.name.clone(),
            arguments: tool_call.arguments.clone(),
            result: value,
            ok: true,
            executed: true,
            duration_ms: started.elapsed().as_millis() as u64,
        },
        Err(error) => AiToolCallRecord {
            id: tool_call.id.clone(),
            tool_name: tool_call.name.clone(),
            arguments: tool_call.arguments.clone(),
            result: json!({ "error": error }),
            ok: false,
            executed: true,
            duration_ms: started.elapsed().as_millis() as u64,
        },
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_openai_loop(
    database: &Database,
    client: &reqwest::Client,
    provider: &AiProviderConfig,
    api_key: Option<&str>,
    system_prompt: &str,
    user_prompt: &str,
    tools: &[ToolDefinition],
    allow_write: bool,
    max_rounds: u32,
    record: &mut AiTaskRecord,
) -> Result<String, String> {
    let mut messages = vec![
        json!({ "role": "system", "content": system_prompt }),
        json!({ "role": "user", "content": user_prompt }),
    ];

    for _ in 0..max_rounds {
        let turn = call_openai_compatible(client, provider, api_key, &messages, tools).await?;
        if turn.tool_calls.is_empty() {
            return Ok(turn.text.unwrap_or_else(|| "AI 已完成处理。".into()));
        }
        let assistant_tool_calls: Vec<Value> = turn
            .tool_calls
            .iter()
            .map(|call| {
                json!({
                    "id": call.id,
                    "type": "function",
                    "function": {
                        "name": call.name,
                        "arguments": serde_json::to_string(&call.arguments).unwrap_or_else(|_| "{}".into())
                    }
                })
            })
            .collect();
        messages.push(json!({
            "role": "assistant",
            "content": turn.text.unwrap_or_default(),
            "tool_calls": assistant_tool_calls
        }));

        for call in &turn.tool_calls {
            let outcome =
                execute_agent_tool_for_ai(database, provider, call, tools, allow_write).await;
            let result_text =
                serde_json::to_string(&outcome.result).unwrap_or_else(|_| "{}".into());
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": result_text
            }));
            record.tool_calls.push(outcome);
            let _ = database.save_ai_task(record);
        }
    }

    Ok("AI 工具调用已达到最大轮次，请查看上方执行的工具记录。".into())
}

#[allow(clippy::too_many_arguments)]
async fn run_anthropic_loop(
    database: &Database,
    client: &reqwest::Client,
    provider: &AiProviderConfig,
    api_key: Option<&str>,
    system_prompt: &str,
    user_prompt: &str,
    tools: &[ToolDefinition],
    allow_write: bool,
    max_rounds: u32,
    record: &mut AiTaskRecord,
) -> Result<String, String> {
    let mut messages = vec![json!({ "role": "user", "content": user_prompt })];

    for _ in 0..max_rounds {
        let turn =
            call_anthropic(client, provider, api_key, system_prompt, &messages, tools).await?;
        if turn.tool_calls.is_empty() {
            return Ok(turn.text.unwrap_or_else(|| "AI 已完成处理。".into()));
        }
        let mut assistant_blocks = Vec::new();
        if let Some(ref text) = turn.text {
            assistant_blocks.push(json!({ "type": "text", "text": text }));
        }
        for call in &turn.tool_calls {
            assistant_blocks.push(json!({
                "type": "tool_use",
                "id": call.id,
                "name": call.name,
                "input": call.arguments
            }));
        }
        messages.push(json!({ "role": "assistant", "content": assistant_blocks }));

        let mut tool_results = Vec::new();
        for call in &turn.tool_calls {
            let outcome =
                execute_agent_tool_for_ai(database, provider, call, tools, allow_write).await;
            tool_results.push(json!({
                "type": "tool_result",
                "tool_use_id": call.id,
                "content": serde_json::to_string(&outcome.result).unwrap_or_else(|_| "{}".into()),
                "is_error": !outcome.ok
            }));
            record.tool_calls.push(outcome);
            let _ = database.save_ai_task(record);
        }
        messages.push(json!({ "role": "user", "content": tool_results }));
    }

    Ok("AI 工具调用已达到最大轮次，请查看上方执行的工具记录。".into())
}

#[allow(clippy::too_many_arguments)]
async fn run_gemini_loop(
    database: &Database,
    client: &reqwest::Client,
    provider: &AiProviderConfig,
    api_key: Option<&str>,
    system_prompt: &str,
    user_prompt: &str,
    tools: &[ToolDefinition],
    allow_write: bool,
    max_rounds: u32,
    record: &mut AiTaskRecord,
) -> Result<String, String> {
    let mut contents = vec![json!({ "role": "user", "parts": [{ "text": user_prompt }] })];

    for _ in 0..max_rounds {
        let turn = call_gemini(client, provider, api_key, system_prompt, &contents, tools).await?;
        if turn.tool_calls.is_empty() {
            return Ok(turn.text.unwrap_or_else(|| "AI 已完成处理。".into()));
        }
        let mut model_parts = Vec::new();
        if let Some(ref text) = turn.text {
            model_parts.push(json!({ "text": text }));
        }
        for call in &turn.tool_calls {
            model_parts.push(json!({
                "functionCall": { "name": call.name, "args": call.arguments }
            }));
        }
        contents.push(json!({ "role": "model", "parts": model_parts }));

        let mut response_parts = Vec::new();
        for call in &turn.tool_calls {
            let outcome =
                execute_agent_tool_for_ai(database, provider, call, tools, allow_write).await;
            response_parts.push(json!({
                "functionResponse": {
                    "name": call.name,
                    "response": { "result": outcome.result }
                }
            }));
            record.tool_calls.push(outcome);
            let _ = database.save_ai_task(record);
        }
        contents.push(json!({ "role": "user", "parts": response_parts }));
    }

    Ok("AI 工具调用已达到最大轮次，请查看上方执行的工具记录。".into())
}
