use racktop_lib::agent_hub;
use racktop_lib::models::{AgentAccountDraft, AgentDialogueRequest, AgentRouteRequest};
use racktop_lib::storage::Database;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn read_http(stream: &mut tokio::net::TcpStream) -> (String, String, HashMap<String, String>, Vec<u8>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return ("GET".into(), "/".into(), HashMap::new(), Vec::new());
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("GET / HTTP/1.1");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);
    (method, path, headers, body)
}

#[tokio::test]
async fn multi_account_codex_antigravity_quota_and_cross_dialogue() {
    let dir = TempDir::new().unwrap();
    let db = Database::open(&dir.path().join("racktop.sqlite")).unwrap();

    let codex_sessions = dir.path().join("codex-sessions").join("2026").join("12");
    std::fs::create_dir_all(&codex_sessions).unwrap();
    let rollout = format!(
        "{}\n{}\n",
        json!({
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": { "last_token_usage": { "input_tokens": 12000, "cached_input_tokens": 2000, "output_tokens": 3000 } },
                "rate_limits": {
                    "primary": { "used_percent": 80.0, "resets_at": 1799999999 },
                    "secondary": { "used_percent": 35.0, "resets_at": 1800500000 }
                }
            }
        }),
        json!({
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": { "last_token_usage": { "input_tokens": 8000, "cached_input_tokens": 1000, "output_tokens": 2000 } }
            }
        })
    );
    std::fs::write(codex_sessions.join("rollout-001.jsonl"), rollout).unwrap();

    let agy_dir = dir.path().join("antigravity-usage");
    std::fs::create_dir_all(&agy_dir).unwrap();
    std::fs::write(
        agy_dir.join("quota_status.json"),
        serde_json::to_string_pretty(&json!({
            "userStatus": {
                "cascadeModelConfigData": {
                    "clientModelConfigs": [
                        { "label": "Gemini 3 Pro", "quotaInfo": { "remainingFraction": 0.92, "resetTime": 1800012345 } },
                        { "label": "Claude 4.5 Sonnet", "quotaInfo": { "remainingFraction": 0.78, "resetTime": 1800012345 } }
                    ]
                }
            },
            "usage": { "input_tokens": 15000, "output_tokens": 4500, "cached_tokens": 3000 }
        }))
        .unwrap(),
    )
    .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let call_counter = Arc::new(AtomicUsize::new(0));
    let call_clone = call_counter.clone();
    let mock_server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let (_method, raw_path, _headers, body) = read_http(&mut stream).await;
            let path = raw_path.split('?').next().unwrap_or(&raw_path).to_string();

            let resp_json = if path == "/usage/codex-api" {
                json!({
                    "rate_limit": {
                        "primary_window": { "used_percent": 15.0, "reset_at": 1800001111 },
                        "secondary_window": { "used_percent": 10.0, "reset_at": 1800501111 }
                    },
                    "usage": { "input_tokens": 5000, "output_tokens": 1200, "cached_tokens": 500 }
                })
            } else if path == "/usage/agy-backup" {
                json!({ "modelQuotas": [{ "model": "gemini-3-pro", "remainingFraction": 0.35 }] })
            } else if path.contains("/chat/completions") {
                call_clone.fetch_add(1, Ordering::SeqCst);
                let req: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
                let user_msg = req["messages"]
                    .as_array()
                    .and_then(|arr| arr.last())
                    .and_then(|m| m["content"].as_str())
                    .unwrap_or("");
                let reply = if user_msg.contains("JSON 数组") {
                    serde_json::to_string(&json!([
                        { "title": "Antigravity 架构审查", "targetVendor": "antigravity", "instruction": "评估集群显存与实验排期" },
                        { "title": "Codex 实验脚本生成", "targetVendor": "codex", "instruction": "生成可执行脚本与清单" }
                    ]))
                    .unwrap()
                } else if user_msg.contains("汇总") {
                    "总 Agent 汇总：Antigravity 与 Codex 已协同完成规划与脚本落地。".into()
                } else {
                    "Codex 回复：已生成可执行训练脚本。".into()
                };
                json!({
                    "id": "chatcmpl-hub",
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": reply } }],
                    "usage": { "prompt_tokens": 420, "completion_tokens": 180 }
                })
            } else if path.contains(":generateContent") {
                call_clone.fetch_add(1, Ordering::SeqCst);
                json!({
                    "candidates": [{ "content": { "parts": [{ "text": "Antigravity 建议：按两阶段绑定 GPU 0,1 执行实验。" }] } }],
                    "usageMetadata": { "promptTokenCount": 360, "candidatesTokenCount": 140 }
                })
            } else {
                json!({ "ok": true })
            };

            let resp_bytes = serde_json::to_vec(&resp_json).unwrap();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                resp_bytes.len()
            );
            let _ = stream.write_all(http.as_bytes()).await;
            let _ = stream.write_all(&resp_bytes).await;
            let _ = stream.flush().await;
        }
    });

    let codex_local = db
        .save_agent_account(AgentAccountDraft {
            id: None,
            name: "Codex Personal (CLI)".into(),
            vendor: "codex".into(),
            auth_mode: "local_cli".into(),
            protocol: "openai_compatible".into(),
            base_url: format!("http://{addr}/v1"),
            model: "gpt-5.4-codex".into(),
            usage_source: "local_session_dir".into(),
            session_dir: Some(codex_sessions.to_string_lossy().to_string()),
            usage_api_url: None,
            api_key: Some("sk-codex-personal".into()),
            clear_api_key: false,
            api_key_env_var: None,
            capability_tags: vec!["coding".into(), "scripts".into()],
            priority: 100,
            monthly_budget_usd: 0.0,
            window_token_limit: 0,
            enabled: true,
        })
        .unwrap();

    let codex_api = db
        .save_agent_account(AgentAccountDraft {
            id: None,
            name: "Codex Team API".into(),
            vendor: "codex".into(),
            auth_mode: "api_key".into(),
            protocol: "openai_compatible".into(),
            base_url: format!("http://{addr}/v1"),
            model: "gpt-5.4-codex".into(),
            usage_source: "usage_api".into(),
            session_dir: None,
            usage_api_url: Some(format!("http://{addr}/usage/codex-api")),
            api_key: Some("sk-codex-team".into()),
            clear_api_key: false,
            api_key_env_var: None,
            capability_tags: vec!["coding".into(), "orchestration".into()],
            priority: 110,
            monthly_budget_usd: 100.0,
            window_token_limit: 0,
            enabled: true,
        })
        .unwrap();

    let agy_primary = db
        .save_agent_account(AgentAccountDraft {
            id: None,
            name: "Antigravity Main (OAuth)".into(),
            vendor: "antigravity".into(),
            auth_mode: "oauth_profile".into(),
            protocol: "gemini".into(),
            base_url: format!("http://{addr}"),
            model: "gemini-3-pro".into(),
            usage_source: "local_session_dir".into(),
            session_dir: Some(agy_dir.to_string_lossy().to_string()),
            usage_api_url: None,
            api_key: Some("ag-main-token".into()),
            clear_api_key: false,
            api_key_env_var: None,
            capability_tags: vec!["planning".into(), "review".into(), "orchestration".into()],
            priority: 120,
            monthly_budget_usd: 0.0,
            window_token_limit: 0,
            enabled: true,
        })
        .unwrap();

    let agy_backup = db
        .save_agent_account(AgentAccountDraft {
            id: None,
            name: "Antigravity Backup API".into(),
            vendor: "antigravity".into(),
            auth_mode: "api_key".into(),
            protocol: "gemini".into(),
            base_url: format!("http://{addr}"),
            model: "gemini-3-pro".into(),
            usage_source: "usage_api".into(),
            session_dir: None,
            usage_api_url: Some(format!("http://{addr}/usage/agy-backup")),
            api_key: Some("ag-backup-token".into()),
            clear_api_key: false,
            api_key_env_var: None,
            capability_tags: vec!["planning".into()],
            priority: 80,
            monthly_budget_usd: 0.0,
            window_token_limit: 0,
            enabled: true,
        })
        .unwrap();

    let summary = agent_hub::refresh_all_agent_usage(&db).await.unwrap();
    assert_eq!(summary.accounts.len(), 4);
    assert_eq!(summary.best_codex_account_id.as_deref(), Some(codex_api.id.as_str()));
    assert_eq!(summary.best_antigravity_account_id.as_deref(), Some(agy_primary.id.as_str()));

    let auto_codex = agent_hub::route_agent_account(
        &db,
        &AgentRouteRequest {
            preferred_vendor: Some("codex".into()),
            preferred_account_id: None,
            routing_mode: "auto_quota".into(),
            task_role: Some("coding".into()),
            min_remaining_percent: Some(5.0),
        },
    )
    .unwrap();
    assert_eq!(auto_codex.account.id, codex_api.id);

    let manual_agy = agent_hub::route_agent_account(
        &db,
        &AgentRouteRequest {
            preferred_vendor: Some("antigravity".into()),
            preferred_account_id: Some(agy_backup.id.clone()),
            routing_mode: "manual".into(),
            task_role: None,
            min_remaining_percent: None,
        },
    )
    .unwrap();
    assert_eq!(manual_agy.account.id, agy_backup.id);

    let master_session = agent_hub::run_agent_dialogue(
        &db,
        AgentDialogueRequest {
            title: Some("LLM 训练实验协同编排".into()),
            mode: "master_delegate".into(),
            routing_mode: "auto_quota".into(),
            master_account_id: Some(codex_api.id.clone()),
            codex_account_id: None,
            antigravity_account_id: None,
            project_id: None,
            goal: "规划两阶段实验并生成脚本".into(),
            rounds: 2,
            subtasks: Vec::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(master_session.status, "completed");
    assert_eq!(master_session.turns.len(), 4);

    let peer_session = agent_hub::run_agent_dialogue(
        &db,
        AgentDialogueRequest {
            title: Some("Codex 与 Antigravity 方案互审".into()),
            mode: "peer_dialogue".into(),
            routing_mode: "manual".into(),
            master_account_id: None,
            codex_account_id: Some(codex_local.id.clone()),
            antigravity_account_id: Some(agy_backup.id.clone()),
            project_id: None,
            goal: "讨论显存优化方案".into(),
            rounds: 2,
            subtasks: Vec::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(peer_session.status, "completed");
    assert_eq!(peer_session.turns.len(), 4);
    assert_eq!(peer_session.turns[0].account_id, agy_backup.id);
    assert_eq!(peer_session.turns[1].account_id, codex_local.id);
    assert!(call_counter.load(Ordering::SeqCst) >= 8);

    mock_server.abort();
}
