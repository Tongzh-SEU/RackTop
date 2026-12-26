use base64::{Engine as _, engine::general_purpose::STANDARD};
use racktop_lib::agent_api::AgentApiManager;
use racktop_lib::agent_hub;
use racktop_lib::ai_manager;
use racktop_lib::experiments;
use racktop_lib::mcp;
use racktop_lib::models::{
    AgentAccountDraft, AgentApiConfig, AgentDialogueRequest, AgentRouteRequest, AiDispatchRequest,
    AiProviderDraft, CompactRelayGpu, CompactRelayProcess, CompactRelaySnapshot,
    ExperimentRunnerConfig, ExperimentScanSourceDraft, GpuMetric, ProjectDraft,
    ProjectGpuAllocationDraft, RelayChannelDraft, RelayServerMapping, ServerDraft, Snapshot,
    SystemMetric,
};
use racktop_lib::relay;
use racktop_lib::storage::Database;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn seed_server(db: &Database, id: &str, name: &str, host: &str) {
    db.save_server(ServerDraft {
        id: Some(id.into()),
        name: name.into(),
        location: Some("Sandbox Rack".into()),
        host: host.into(),
        port: 22,
        username: "researcher".into(),
        ssh_alias: None,
        identity_file: None,
        proxy_jump: None,
        ssh_hops: Vec::new(),
        tags: vec!["sandbox".into()],
        sampling_interval_seconds: 5,
        history_retention_days: 30,
        remote_history_enabled: false,
        auth_method: "sshAgent".into(),
        password: None,
        save_password: false,
    })
    .expect("seed server");
}

fn seed_snapshot(db: &Database, server_id: &str, gpu_count: u32) {
    let gpus: Vec<GpuMetric> = (0..gpu_count)
        .map(|idx| GpuMetric {
            index: idx,
            uuid: format!("GPU-{server_id}-{idx}"),
            name: "NVIDIA RTX 4090 Sandbox".into(),
            utilization: 0.0,
            memory_utilization: 0.0,
            memory_used_mb: 128.0,
            memory_total_mb: 24_576.0,
            temperature_celsius: 40.0,
            power_watts: 22.0,
            ..GpuMetric::default()
        })
        .collect();
    let snap = Snapshot {
        server_id: server_id.into(),
        hostname: server_id.into(),
        username: "researcher".into(),
        os_id: "ubuntu".into(),
        os_name: "Ubuntu 22.04".into(),
        timestamp: 1_760_000_000,
        status: "online".into(),
        accelerator_vendor: "nvidia".into(),
        system: SystemMetric {
            cpu_model: "Sandbox Xeon".into(),
            cpu_utilization: 8.0,
            current_user_cpu_utilization: 1.0,
            current_user_memory_used_bytes: Some(1_024 * 1_024 * 1_024),
            load1: 0.25,
            load5: 0.20,
            load15: 0.15,
            memory_used_bytes: 16 * 1_024 * 1_024 * 1_024,
            memory_total_bytes: 128 * 1_024 * 1_024 * 1_024,
            swap_used_bytes: 0,
            swap_total_bytes: 0,
        },
        gpus,
        disks: Vec::new(),
        processes: Vec::new(),
        cpu_processes: Vec::new(),
        processes_sampled: true,
        nvidia_smi: "available".into(),
        nvidia_message: None,
    };
    db.save_snapshot(&snap).expect("seed snapshot");
}

fn seed_project(db: &Database, id: &str, name: &str, server_id: &str, path: &str) {
    db.save_project(ProjectDraft {
        id: Some(id.into()),
        name: name.into(),
        kind: "project".into(),
        source_server_id: server_id.into(),
        source_path: path.into(),
        dataset_ids: Vec::new(),
        model_ids: Vec::new(),
        targets: Vec::new(),
    })
    .expect("seed project");
}

async fn read_simple_http_request(stream: &mut tokio::net::TcpStream) -> (String, String, HashMap<String, String>, Vec<u8>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut chunk).await.unwrap();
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
    let len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut chunk).await.unwrap();
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    (method, path, headers, body)
}

#[test]
fn project_gpu_allocation_dynamic_crud_and_conflict_checks() {
    let dir = TempDir::new().unwrap();
    let db = Database::open(&dir.path().join("racktop.sqlite")).unwrap();
    seed_server(&db, "srv-1", "GPU-Node-1", "10.0.0.1");
    seed_snapshot(&db, "srv-1", 4);
    seed_project(&db, "proj-a", "Llama-Finetune", "srv-1", "~/projects/llama");
    seed_project(&db, "proj-b", "Vision-Pretrain", "srv-1", "~/projects/vision");

    // Create exclusive allocation on srv-1 GPU 0 for proj-a
    let alloc_a = db
        .save_project_gpu_allocation(ProjectGpuAllocationDraft {
            id: None,
            project_id: "proj-a".into(),
            server_id: "srv-1".into(),
            gpu_index: 0,
            gpu_uuid: None,
            gpu_name: None,
            mode: "exclusive".into(),
            status: Some("active".into()),
            priority: Some(150),
            assigned_by: Some("user".into()),
            note: Some("Primary training GPU".into()),
            force_reassign: false,
        })
        .unwrap();
    assert_eq!(alloc_a.gpu_uuid.as_deref(), Some("GPU-srv-1-0"));
    assert_eq!(alloc_a.gpu_name.as_deref(), Some("NVIDIA RTX 4090 Sandbox"));

    // Exclusive conflict for proj-b on same server+GPU must be detected and rejected
    let conflicts = db
        .check_gpu_allocation_conflicts("srv-1", 0, "exclusive", None, Some("proj-b"))
        .unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].existing_project_id, "proj-a");

    let err = db
        .save_project_gpu_allocation(ProjectGpuAllocationDraft {
            id: None,
            project_id: "proj-b".into(),
            server_id: "srv-1".into(),
            gpu_index: 0,
            gpu_uuid: None,
            gpu_name: None,
            mode: "exclusive".into(),
            status: None,
            priority: None,
            assigned_by: None,
            note: None,
            force_reassign: false,
        })
        .unwrap_err();
    assert!(err.contains("独占"));

    // Shared mode allows both projects on GPU 1
    db.save_project_gpu_allocation(ProjectGpuAllocationDraft {
        id: None,
        project_id: "proj-a".into(),
        server_id: "srv-1".into(),
        gpu_index: 1,
        gpu_uuid: None,
        gpu_name: None,
        mode: "shared".into(),
        status: None,
        priority: Some(100),
        assigned_by: Some("agent:mcp".into()),
        note: None,
        force_reassign: false,
    })
    .unwrap();
    db.save_project_gpu_allocation(ProjectGpuAllocationDraft {
        id: None,
        project_id: "proj-b".into(),
        server_id: "srv-1".into(),
        gpu_index: 1,
        gpu_uuid: None,
        gpu_name: None,
        mode: "shared".into(),
        status: None,
        priority: Some(90),
        assigned_by: Some("agent:mcp".into()),
        note: None,
        force_reassign: false,
    })
    .unwrap();

    // Force reassign moves GPU 0 from proj-a to proj-b
    let reassigned = db
        .save_project_gpu_allocation(ProjectGpuAllocationDraft {
            id: None,
            project_id: "proj-b".into(),
            server_id: "srv-1".into(),
            gpu_index: 0,
            gpu_uuid: None,
            gpu_name: None,
            mode: "exclusive".into(),
            status: Some("active".into()),
            priority: Some(200),
            assigned_by: Some("ai:scheduler".into()),
            note: Some("Reassigned for urgent run".into()),
            force_reassign: true,
        })
        .unwrap();
    assert_eq!(reassigned.project_id, "proj-b");
    let gpu0_owners: Vec<_> = db
        .list_project_gpu_allocations(None, Some("srv-1"), Some("active"))
        .unwrap()
        .into_iter()
        .filter(|item| item.gpu_index == 0)
        .collect();
    assert_eq!(gpu0_owners.len(), 1);
    assert_eq!(gpu0_owners[0].project_id, "proj-b");

    // Dynamic update: move GPU 0 -> GPU 3 and delete
    let updated = db
        .save_project_gpu_allocation(ProjectGpuAllocationDraft {
            id: Some(reassigned.id.clone()),
            project_id: "proj-b".into(),
            server_id: "srv-1".into(),
            gpu_index: 3,
            gpu_uuid: None,
            gpu_name: None,
            mode: "exclusive".into(),
            status: Some("paused".into()),
            priority: Some(180),
            assigned_by: Some("user".into()),
            note: Some("Moved to GPU 3".into()),
            force_reassign: false,
        })
        .unwrap();
    assert_eq!(updated.gpu_index, 3);
    assert_eq!(updated.status, "paused");

    db.delete_project_gpu_allocation(&updated.id).unwrap();
    assert!(db.get_project_gpu_allocation(&updated.id).is_err());
}

#[tokio::test]
async fn mcp_protocol_and_authenticated_http_agent_api() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(Database::open(&dir.path().join("racktop.sqlite")).unwrap());
    seed_server(&db, "srv-1", "Node-Alpha", "10.0.0.10");
    seed_snapshot(&db, "srv-1", 2);
    seed_project(&db, "proj-1", "NLP-Core", "srv-1", "~/nlp");

    // 1. MCP JSON-RPC initialize & tools/list
    let init = mcp::handle_jsonrpc_message(
        &db,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2024-11-05" } }),
        true,
    )
    .await
    .unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "racktop-mcp");

    let list = mcp::handle_jsonrpc_message(
        &db,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
        true,
    )
    .await
    .unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    assert!(tools.len() >= 25);
    assert!(tools.iter().any(|t| t["name"] == "racktop_create_gpu_allocation"));
    assert!(tools.iter().any(|t| t["name"] == "racktop_sync_relay_channel"));

    // 2. Read-only mode blocks mutating tool call
    let blocked = mcp::handle_jsonrpc_message(
        &db,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "racktop_create_gpu_allocation",
                "arguments": { "projectId": "proj-1", "serverId": "srv-1", "gpuIndex": 0 }
            }
        }),
        false,
    )
    .await
    .unwrap();
    assert_eq!(blocked["result"]["isError"], true);

    // 3. Write-enabled MCP tool call creates allocation
    let created = mcp::handle_jsonrpc_message(
        &db,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "racktop_create_gpu_allocation",
                "arguments": { "projectId": "proj-1", "serverId": "srv-1", "gpuIndex": 0, "mode": "exclusive" }
            }
        }),
        true,
    )
    .await
    .unwrap();
    assert_eq!(created["result"]["isError"], false);
    assert_eq!(created["result"]["structuredContent"]["gpuIndex"], 0);

    // 4. Local Authenticated HTTP Agent API + /mcp endpoint on ephemeral port 0
    let manager = AgentApiManager::default();
    let token = "rtk_test_sandbox_bearer_12345".to_string();
    let status = manager
        .start(
            db.clone(),
            AgentApiConfig {
                enabled: true,
                bind_host: "127.0.0.1".into(),
                port: 0,
                require_auth: true,
                allow_write_tools: true,
                auth_token: token.clone(),
            },
        )
        .await
        .unwrap();
    assert!(status.running);
    let base_url = status.url.unwrap();
    assert!(dir.path().join("agent-api.json").exists());

    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::new();

    // Health endpoint requires no auth
    let health: Value = client
        .get(format!("{base_url}/api/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ok"], true);

    // Protected route rejects missing auth
    let unauth = client
        .get(format!("{base_url}/api/v1/allocations"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

    // Protected route succeeds with Bearer token
    let allocs: Vec<Value> = client
        .get(format!("{base_url}/api/v1/allocations"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(allocs.len(), 1);

    // HTTP /mcp JSON-RPC works end-to-end
    let mcp_http: Value = client
        .post(format!("{base_url}/mcp"))
        .bearer_auth(&token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "resources/read",
            "params": { "uri": "racktop://allocations" }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(mcp_http["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("proj-1"));

    manager.stop();
    assert!(!dir.path().join("agent-api.json").exists());
}

#[tokio::test]
async fn automated_experiment_pipeline_with_gpu_allocation_and_ai_wakeup() {
    let dir = TempDir::new().unwrap();
    let db = Database::open(&dir.path().join("racktop.sqlite")).unwrap();
    seed_server(&db, "srv-1", "Lab-4090", "10.0.0.2");
    seed_snapshot(&db, "srv-1", 4);
    seed_project(&db, "proj-exp", "AutoExp-Project", "srv-1", "~/exp");

    // Assign ONLY GPU 0 to proj-exp initially
    db.save_project_gpu_allocation(ProjectGpuAllocationDraft {
        id: None,
        project_id: "proj-exp".into(),
        server_id: "srv-1".into(),
        gpu_index: 0,
        gpu_uuid: None,
        gpu_name: None,
        mode: "exclusive".into(),
        status: Some("active".into()),
        priority: Some(100),
        assigned_by: Some("user".into()),
        note: None,
        force_reassign: false,
    })
    .unwrap();

    // Start a local mock OpenAI-compatible AI server performing real 2-turn tool calling
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let turn_counter = Arc::new(AtomicUsize::new(0));
    let turn_clone = turn_counter.clone();
    let mock_server = tokio::spawn(async move {
        for _ in 0..6 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let (_method, _path, _headers, body) = read_simple_http_request(&mut stream).await;
            let req_json: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
            let has_tool_result = req_json["messages"]
                .as_array()
                .map(|msgs| msgs.iter().any(|m| m["role"] == "tool"))
                .unwrap_or(false);
            turn_clone.fetch_add(1, Ordering::SeqCst);

            let response_payload = if !has_tool_result {
                // First turn: AI inspects allocations & assigns GPU 2 to proj-exp
                json!({
                    "id": "chatcmpl-mock-1",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "",
                            "tool_calls": [
                                {
                                    "id": "call_1",
                                    "type": "function",
                                    "function": {
                                        "name": "racktop_list_gpu_allocations",
                                        "arguments": "{\"projectId\":\"proj-exp\"}"
                                    }
                                },
                                {
                                    "id": "call_2",
                                    "type": "function",
                                    "function": {
                                        "name": "racktop_create_gpu_allocation",
                                        "arguments": "{\"projectId\":\"proj-exp\",\"serverId\":\"srv-1\",\"gpuIndex\":2,\"mode\":\"exclusive\",\"note\":\"AI 自动增配用于修复 OOM\"}"
                                    }
                                }
                            ]
                        }
                    }]
                })
            } else {
                // Second turn: AI delivers final diagnosis after observing tool results
                json!({
                    "id": "chatcmpl-mock-2",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "已诊断实验失败原因（OOM），并自动为项目 AutoExp-Project 增配 srv-1 的 GPU 2，可降低 batch size 后重试。"
                        }
                    }]
                })
            };

            let resp_bytes = serde_json::to_vec(&response_payload).unwrap();
            let http = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                resp_bytes.len()
            );
            let _ = stream.write_all(http.as_bytes()).await;
            let _ = stream.write_all(&resp_bytes).await;
            let _ = stream.flush().await;
        }
    });

    // Configure AI Provider pointing to the local sandbox mock server
    let provider = db
        .save_ai_provider(AiProviderDraft {
            id: None,
            name: "Sandbox-Mock-AI".into(),
            protocol: "openai_compatible".into(),
            base_url: format!("http://{mock_addr}/v1"),
            model: "mock-orchestrator-v1".into(),
            api_key: Some("sk-sandbox-test-key".into()),
            clear_api_key: false,
            api_key_env_var: None,
            temperature: 0.1,
            max_tokens: 1024,
            timeout_seconds: 15,
            system_prompt: None,
            is_default: true,
            enabled: true,
            allow_tool_execution: true,
        })
        .unwrap();

    // Prepare local sandbox experiment directory with manifest + failing script
    let exp_dir = dir.path().join("experiments");
    std::fs::create_dir_all(&exp_dir).unwrap();
    let step1_marker = exp_dir.join("step1.out");
    let step2_marker = exp_dir.join("step2.out");

    std::fs::write(
        exp_dir.join("racktop-experiments.json"),
        serde_json::to_string_pretty(&json!({
            "experiments": [
                {
                    "id": "exp_step1",
                    "name": "Step 1 Baseline",
                    "command": format!("echo \"GPU=$CUDA_VISIBLE_DEVICES\" > '{}'", step1_marker.display()),
                    "gpuCount": 1,
                    "priority": 200
                },
                {
                    "id": "exp_step2",
                    "name": "Step 2 Followup",
                    "command": format!("echo \"AFTER_STEP1_GPU=$CUDA_VISIBLE_DEVICES\" > '{}'", step2_marker.display()),
                    "gpuCount": 1,
                    "priority": 150,
                    "dependsOn": ["exp_step1"]
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    std::fs::write(
        exp_dir.join("exp_03_fail.sh"),
        "#!/bin/sh\n# @racktop name: OOM Crash Experiment\n# @racktop priority: 50\n# @racktop gpu_count: 1\n# @racktop ai_on_failure: true\necho 'RuntimeError: CUDA out of memory'\nexit 1\n",
    )
    .unwrap();

    db.save_experiment_runner_config(&ExperimentRunnerConfig {
        enabled: true,
        poll_interval_seconds: 2,
        scan_interval_seconds: 5,
        max_concurrent_runs: 2,
        auto_escalate_to_ai: true,
        default_ai_provider_id: Some(provider.id.clone()),
    })
    .unwrap();

    let source = db
        .save_experiment_scan_source(ExperimentScanSourceDraft {
            id: None,
            name: "Sandbox Local Scripts".into(),
            project_id: Some("proj-exp".into()),
            source_type: "local_dir".into(),
            server_id: Some("srv-1".into()),
            path: exp_dir.to_string_lossy().to_string(),
            pattern: "racktop-experiments.json,exp_*.sh".into(),
            execution_target: "local_sandbox".into(),
            default_gpu_count: 1,
            use_project_allocations: true,
            ai_on_failure: true,
            enabled: true,
        })
        .unwrap();

    // Tick 1: scans directory -> discovers 3 experiments -> starts Step 1 on allocated GPU 0
    let tick1 = experiments::tick_once(&db, true, true).await.unwrap();
    assert_eq!(tick1.scanned_sources, 1);
    assert_eq!(tick1.newly_discovered, 3);
    assert_eq!(tick1.started_jobs.len(), 1); // Only 1 allocated GPU (GPU 0), so Step 1 starts first

    // Wait briefly for Step 1 to finish, then Tick 2: completes Step 1 & seamlessly starts Step 2!
    tokio::time::sleep(std::time::Duration::from_millis(450)).await;
    let tick2 = experiments::tick_once(&db, true, true).await.unwrap();
    assert_eq!(tick2.newly_discovered, 0); // Deduplicated cleanly!
    assert_eq!(tick2.completed_jobs.len(), 1);
    assert_eq!(tick2.started_jobs.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&step1_marker).unwrap().trim(),
        "GPU=0"
    );

    // Wait for Step 2 to complete -> Tick 3 starts failing exp_03_fail.sh
    tokio::time::sleep(std::time::Duration::from_millis(450)).await;
    let tick3 = experiments::tick_once(&db, false, true).await.unwrap();
    assert_eq!(tick3.completed_jobs.len(), 1);
    assert_eq!(tick3.started_jobs.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&step2_marker).unwrap().trim(),
        "AFTER_STEP1_GPU=0"
    );

    // Wait for exp_03_fail.sh to exit(1) -> Tick 4 detects failure & automatically wakes AI!
    tokio::time::sleep(std::time::Duration::from_millis(450)).await;
    let tick4 = experiments::tick_once(&db, false, true).await.unwrap();
    assert_eq!(tick4.failed_jobs.len(), 1);
    assert_eq!(tick4.ai_escalated_jobs.len(), 1);

    let jobs = db.list_experiment_jobs(Some("proj-exp"), None).unwrap();
    let failed_job = jobs.iter().find(|j| j.name == "OOM Crash Experiment").unwrap();
    assert_eq!(failed_job.status, "needs_ai");
    assert!(failed_job
        .ai_diagnosis
        .as_deref()
        .unwrap_or("")
        .contains("GPU 2"));
    assert!(failed_job.ai_task_id.is_some());

    // Verify AI actually executed tool call to dynamically allocate GPU 2 to proj-exp!
    let allocs = db
        .list_project_gpu_allocations(Some("proj-exp"), Some("srv-1"), Some("active"))
        .unwrap();
    assert!(allocs.iter().any(|a| a.gpu_index == 0));
    assert!(allocs.iter().any(|a| a.gpu_index == 2 && a.assigned_by.starts_with("ai:")));

    // Verify AI task audit trail persisted both tool calls
    let tasks = db.list_ai_tasks(10).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].status, "completed");
    assert_eq!(tasks[0].tool_calls.len(), 2);
    assert_eq!(turn_counter.load(Ordering::SeqCst), 2);

    // Also test direct user AI dispatch
    let _ = source;
    let user_task = ai_manager::dispatch_ai_task(
        &db,
        AiDispatchRequest {
            provider_id: Some(provider.id),
            prompt: "汇总项目显卡分配".into(),
            trigger: Some("user".into()),
            execution_mode: Some("plan_only".into()),
            project_id: Some("proj-exp".into()),
            experiment_id: None,
            max_tool_rounds: Some(3),
        },
        0,
    )
    .await
    .unwrap();
    assert_eq!(user_task.status, "completed");
    // In plan_only mode, read tool executes while write tool is recorded as plannedOnly (executed=false)!
    assert!(user_task.tool_calls.iter().any(|c| c.tool_name == "racktop_list_gpu_allocations" && c.executed));
    assert!(user_task.tool_calls.iter().any(|c| c.tool_name == "racktop_create_gpu_allocation" && !c.executed));

    mock_server.abort();
}

#[tokio::test]
async fn offline_telemetry_relay_github_repo_gist_http_and_ssh_fallback() {
    let dir = TempDir::new().unwrap();
    let db = Database::open(&dir.path().join("racktop.sqlite")).unwrap();
    seed_server(&db, "srv-offline", "Campus-4090", "192.168.99.88");

    // Local mock server emulating GitHub Contents API, GitHub Gist API, and generic HTTP Relay!
    let store: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let store_clone = store.clone();
    let relay_mock = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let (method, raw_path, headers, body) = read_simple_http_request(&mut stream).await;
            let path = raw_path.split('?').next().unwrap_or(&raw_path).to_string();

            let (status, extra_headers, resp_body) = if path.starts_with("/repos/") {
                // GitHub Contents API emulation
                if method == "PUT" {
                    let payload: Value = serde_json::from_slice(&body).unwrap();
                    let content_b64 = payload["content"].as_str().unwrap().to_string();
                    let decoded = STANDARD.decode(content_b64).unwrap();
                    store_clone
                        .lock()
                        .unwrap()
                        .insert(path.clone(), String::from_utf8(decoded).unwrap());
                    (
                        "200 OK",
                        String::new(),
                        json!({ "content": { "sha": "sha-v1" } }).to_string(),
                    )
                } else if let Some(stored) = store_clone.lock().unwrap().get(&path).cloned() {
                    let etag = "\"etag-relay-v1\"";
                    if headers.get("if-none-match").map(String::as_str) == Some(etag) {
                        ("304 Not Modified", String::new(), String::new())
                    } else {
                        (
                            "200 OK",
                            format!("ETag: {etag}\r\n"),
                            json!({
                                "sha": "sha-v1",
                                "encoding": "base64",
                                "content": STANDARD.encode(stored.as_bytes())
                            })
                            .to_string(),
                        )
                    }
                } else {
                    ("404 Not Found", String::new(), "{\"message\":\"Not Found\"}".into())
                }
            } else if path.starts_with("/gists/") {
                if method == "PATCH" {
                    let payload: Value = serde_json::from_slice(&body).unwrap();
                    let mut map = store_clone.lock().unwrap();
                    if let Some(files) = payload["files"].as_object() {
                        for (fname, fobj) in files {
                            if let Some(content) = fobj["content"].as_str() {
                                map.insert(format!("gist:{fname}"), content.to_string());
                            }
                        }
                    }
                    ("200 OK", String::new(), "{\"ok\":true}".into())
                } else {
                    let map = store_clone.lock().unwrap();
                    let mut files = serde_json::Map::new();
                    for (k, v) in map.iter() {
                        if let Some(fname) = k.strip_prefix("gist:") {
                            files.insert(fname.to_string(), json!({ "content": v }));
                        }
                    }
                    ("200 OK", String::new(), json!({ "files": files }).to_string())
                }
            } else if method == "PUT" {
                let text = String::from_utf8(body).unwrap();
                store_clone.lock().unwrap().insert(path.clone(), text);
                ("200 OK", String::new(), "{\"ok\":true}".into())
            } else if let Some(stored) = store_clone.lock().unwrap().get(&path).cloned() {
                ("200 OK", String::new(), stored)
            } else {
                ("404 Not Found", String::new(), "{\"error\":\"missing\"}".into())
            };

            let http = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                resp_body.len()
            );
            let _ = stream.write_all(http.as_bytes()).await;
            let _ = stream.write_all(resp_body.as_bytes()).await;
            let _ = stream.flush().await;
        }
    });

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let compact = CompactRelaySnapshot {
        schema_version: 1,
        server_key: "campus-4090".into(),
        hostname: "campus-4090".into(),
        username: "researcher".into(),
        os_id: "ubuntu".into(),
        os_name: "Ubuntu 22.04".into(),
        timestamp: now - 10,
        accelerator_vendor: "nvidia".into(),
        cpu_pct: 22.5,
        mem_used_mb: 24_000.0,
        mem_total_mb: 131_072.0,
        load1: 1.4,
        gpus: vec![CompactRelayGpu {
            i: 0,
            u: "GPU-campus-0".into(),
            n: "NVIDIA GeForce RTX 4090".into(),
            ut: 88.0,
            mu: 19_200.0,
            mt: 24_564.0,
            t: 71.0,
            p: 340.0,
        }],
        procs: vec![CompactRelayProcess {
            g: 0,
            pid: 9876,
            u: "researcher".into(),
            m: 19_000.0,
            cmd: "python train_relay.py".into(),
        }],
    };

    // 1. Test Private GitHub Repo Relay (with ETag 304 on 2nd sync!)
    let gh_channel = db
        .save_relay_channel(RelayChannelDraft {
            id: None,
            name: "Private GH Repo Relay".into(),
            provider: "github_repo".into(),
            enabled: true,
            auto_fallback_on_ssh_error: true,
            poll_interval_seconds: 60,
            stale_after_seconds: 240,
            repo_owner: Some("alice".into()),
            repo_name: Some("racktop-private-telemetry".into()),
            branch: "racktop-telemetry".into(),
            path_prefix: "snapshots".into(),
            gist_id: None,
            endpoint_url: Some(format!("http://{addr}")),
            token: Some("ghp_sandbox_token".into()),
            clear_token: false,
            token_env_var: None,
            server_mappings: vec![RelayServerMapping {
                server_id: "srv-offline".into(),
                server_key: "campus-4090".into(),
            }],
        })
        .unwrap();

    relay::push_snapshot_to_channel(&db, &gh_channel.id, &compact)
        .await
        .unwrap();
    let sync1 = relay::sync_channel(&db, &gh_channel.id).await.unwrap();
    assert_eq!(sync1.synced_count, 1);
    assert_eq!(sync1.stale_count, 0);
    assert_eq!(sync1.failed_count, 0);

    // Second sync exercises 304 Not Modified ETag cache!
    let sync2 = relay::sync_channel(&db, &gh_channel.id).await.unwrap();
    assert_eq!(sync2.synced_count, 1);

    // Automatic SSH-fallback returns hydrated Snapshot with GPU telemetry!
    let fallback = relay::try_fetch_fallback_snapshot(&db, "srv-offline")
        .await
        .expect("fallback snapshot");
    assert_eq!(fallback.gpus.len(), 1);
    assert_eq!(fallback.gpus[0].utilization, 88.0);
    assert_eq!(fallback.processes.len(), 1);
    assert!(fallback.processes[0].is_current_user);

    // 2. Test GitHub Gist Relay
    let gist_channel = db
        .save_relay_channel(RelayChannelDraft {
            id: None,
            name: "Secret Gist Relay".into(),
            provider: "github_gist".into(),
            enabled: true,
            auto_fallback_on_ssh_error: false,
            poll_interval_seconds: 60,
            stale_after_seconds: 240,
            repo_owner: None,
            repo_name: None,
            branch: "racktop-telemetry".into(),
            path_prefix: "snapshots".into(),
            gist_id: Some("abc123gist".into()),
            endpoint_url: Some(format!("http://{addr}")),
            token: Some("ghp_sandbox_gist_token".into()),
            clear_token: false,
            token_env_var: None,
            server_mappings: vec![RelayServerMapping {
                server_id: "srv-offline".into(),
                server_key: "campus-4090".into(),
            }],
        })
        .unwrap();
    relay::push_snapshot_to_channel(&db, &gist_channel.id, &compact)
        .await
        .unwrap();
    let gist_sync = relay::sync_channel(&db, &gist_channel.id).await.unwrap();
    assert_eq!(gist_sync.synced_count, 1);

    // 3. Test Generic HTTP Endpoint Relay
    let http_channel = db
        .save_relay_channel(RelayChannelDraft {
            id: None,
            name: "Generic HTTP Relay".into(),
            provider: "http_endpoint".into(),
            enabled: true,
            auto_fallback_on_ssh_error: false,
            poll_interval_seconds: 30,
            stale_after_seconds: 120,
            repo_owner: None,
            repo_name: None,
            branch: "main".into(),
            path_prefix: "snapshots".into(),
            gist_id: None,
            endpoint_url: Some(format!("http://{addr}")),
            token: None,
            clear_token: false,
            token_env_var: None,
            server_mappings: vec![RelayServerMapping {
                server_id: "srv-offline".into(),
                server_key: "campus-4090".into(),
            }],
        })
        .unwrap();
    relay::push_snapshot_to_channel(&db, &http_channel.id, &compact)
        .await
        .unwrap();
    let http_sync = relay::sync_channel(&db, &http_channel.id).await.unwrap();
    assert_eq!(http_sync.synced_count, 1);

    // 4. Verify generated POSIX relay push script never embeds raw secret
    let script_bundle = relay::generate_relay_agent_script(&gh_channel, "campus-4090").unwrap();
    assert!(script_bundle.script.contains("RACKTOP_RELAY_TOKEN"));
    assert!(script_bundle.script.contains("racktop-private-telemetry"));
    assert!(!script_bundle.script.contains("ghp_sandbox_token"));

    relay_mock.abort();
}

#[tokio::test]
async fn multi_account_codex_antigravity_quota_and_cross_dialogue() {
    let dir = TempDir::new().unwrap();
    let db = Database::open(&dir.path().join("racktop.sqlite")).unwrap();

    // Seed local Codex session JSONL rollout (inspired by CodexBar / ccusage format)
    let codex_sessions = dir.path().join("codex-sessions").join("2026").join("12");
    std::fs::create_dir_all(&codex_sessions).unwrap();
    let rollout = format!(
        "{}\n{}\n",
        json!({
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "last_token_usage": {
                        "input_tokens": 12000,
                        "cached_input_tokens": 2000,
                        "output_tokens": 3000
                    }
                },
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
                "info": {
                    "last_token_usage": {
                        "input_tokens": 8000,
                        "cached_input_tokens": 1000,
                        "output_tokens": 2000
                    }
                }
            }
        })
    );
    std::fs::write(codex_sessions.join("rollout-001.jsonl"), rollout).unwrap();

    // Seed local Antigravity usage snapshot JSON (inspired by quota-usage-monitor / CodexBar)
    let agy_dir = dir.path().join("antigravity-usage");
    std::fs::create_dir_all(&agy_dir).unwrap();
    std::fs::write(
        agy_dir.join("quota_status.json"),
        serde_json::to_string_pretty(&json!({
            "userStatus": {
                "cascadeModelConfigData": {
                    "clientModelConfigs": [
                        {
                            "label": "Gemini 3 Pro",
                            "modelOrAlias": { "model": "gemini-3-pro" },
                            "quotaInfo": { "remainingFraction": 0.92, "resetTime": 1800012345 }
                        },
                        {
                            "label": "Claude 4.5 Sonnet",
                            "modelOrAlias": { "model": "claude-4.5-sonnet" },
                            "quotaInfo": { "remainingFraction": 0.78, "resetTime": 1800012345 }
                        }
                    ]
                }
            },
            "usage": {
                "input_tokens": 15000,
                "output_tokens": 4500,
                "cached_tokens": 3000
            }
        }))
        .unwrap(),
    )
    .unwrap();

    // Start local mock server supporting BOTH usage_api polling AND LLM dialogue endpoints!
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let call_counter = Arc::new(AtomicUsize::new(0));
    let call_clone = call_counter.clone();
    let mock_server = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let (_method, raw_path, _headers, body) = read_simple_http_request(&mut stream).await;
            let path = raw_path.split('?').next().unwrap_or(&raw_path).to_string();

            let resp_json = if path == "/usage/codex-api" {
                json!({
                    "rate_limit": {
                        "primary_window": { "used_percent": 15.0, "reset_at": 1800001111 },
                        "secondary_window": { "used_percent": 10.0, "reset_at": 1800501111 }
                    },
                    "usage": {
                        "input_tokens": 5000,
                        "output_tokens": 1200,
                        "cached_tokens": 500
                    }
                })
            } else if path == "/usage/agy-backup" {
                json!({
                    "modelQuotas": [
                        { "model": "gemini-3-pro", "remainingFraction": 0.35 }
                    ]
                })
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
                        {
                            "title": "Antigravity 架构与显卡排期审查",
                            "targetVendor": "antigravity",
                            "instruction": "评估 4090 集群显存余量并给出两阶段训练方案"
                        },
                        {
                            "title": "Codex 自动化实验脚本生成",
                            "targetVendor": "codex",
                            "instruction": "生成 racktop-experiments.json 与 bash 启动脚本"
                        }
                    ]))
                    .unwrap()
                } else if user_msg.contains("汇总") {
                    "总 Agent 汇总：Antigravity 与 Codex 已协同完成规划与脚本落地，可直接投入调度。".into()
                } else {
                    format!("Codex 执行回复：已收到任务并输出可执行脚本（摘录：{}）", user_msg.chars().take(24).collect::<String>())
                };
                json!({
                    "id": "chatcmpl-hub",
                    "choices": [{
                        "index": 0,
                        "message": { "role": "assistant", "content": reply }
                    }],
                    "usage": {
                        "prompt_tokens": 420,
                        "completion_tokens": 180
                    }
                })
            } else if path.contains(":generateContent") {
                call_clone.fetch_add(1, Ordering::SeqCst);
                json!({
                    "candidates": [{
                        "content": {
                            "parts": [{
                                "text": "Antigravity 架构建议：建议将实验分为 baseline 与 ablation 两阶段并绑定 GPU 0,1，交由 Codex 生成脚本。"
                            }]
                        }
                    }],
                    "usageMetadata": {
                        "promptTokenCount": 360,
                        "candidatesTokenCount": 140
                    }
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

    // Register 2 Codex accounts + 2 Antigravity accounts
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

    // Refresh all accounts from local JSONL / JSON + HTTP Usage APIs
    let summary = agent_hub::refresh_all_agent_usage(&db).await.unwrap();
    assert_eq!(summary.accounts.len(), 4);
    assert_eq!(summary.best_codex_account_id.as_deref(), Some(codex_api.id.as_str()));
    assert_eq!(
        summary.best_antigravity_account_id.as_deref(),
        Some(agy_primary.id.as_str())
    );
    let refreshed_codex_local = summary
        .accounts
        .iter()
        .find(|a| a.id == codex_local.id)
        .unwrap();
    assert_eq!(refreshed_codex_local.input_tokens, 20_000);
    assert_eq!(refreshed_codex_local.output_tokens, 5_000);
    assert_eq!(refreshed_codex_local.remaining_percent, 20.0);

    let refreshed_agy_primary = summary
        .accounts
        .iter()
        .find(|a| a.id == agy_primary.id)
        .unwrap();
    assert_eq!(refreshed_agy_primary.model_quotas.len(), 2);
    assert_eq!(refreshed_agy_primary.remaining_percent, 92.0);

    // Auto-quota router selects highest remaining quota per vendor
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

    // Manual router honors exact user-pinned account even if lower quota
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

    // 1. Master Agent -> Sub-Agent Delegation (auto_quota)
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
            goal: "规划两阶段 4090 实验并自动生成训练脚本".into(),
            rounds: 2,
            subtasks: Vec::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(master_session.status, "completed");
    assert_eq!(master_session.turns.len(), 4); // 1 master plan + 2 subagent turns + 1 synthesis
    assert!(master_session.turns.iter().any(|t| t.vendor == "antigravity" && t.account_id == agy_primary.id));
    assert!(master_session.turns.iter().any(|t| t.vendor == "codex" && t.account_id == codex_api.id));
    assert!(master_session.total_tokens > 0);
    assert!(master_session.final_summary.is_some());

    // 2. Peer Dialogue: Codex <-> Antigravity direct 2-round conversation (manual pinning)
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
            goal: "讨论显存碎片优化方案并收敛为可执行配置".into(),
            rounds: 2,
            subtasks: Vec::new(),
        },
    )
    .await
    .unwrap();
    assert_eq!(peer_session.status, "completed");
    assert_eq!(peer_session.turns.len(), 4); // 2 rounds * (Antigravity + Codex)
    assert_eq!(peer_session.turns[0].vendor, "antigravity");
    assert_eq!(peer_session.turns[0].account_id, agy_backup.id);
    assert_eq!(peer_session.turns[1].vendor, "codex");
    assert_eq!(peer_session.turns[1].account_id, codex_local.id);

    // Verify dialogues persisted + metered token usage incremented on accounts
    let dialogues = db.list_agent_dialogues(10).unwrap();
    assert_eq!(dialogues.len(), 2);
    let updated_codex_local = db.get_agent_account(&codex_local.id).unwrap();
    assert!(updated_codex_local.input_tokens > 20_000);

    // Verify MCP JSON-RPC exposes Feature 6 tools cleanly
    let mcp_usage = mcp::handle_jsonrpc_message(
        &db,
        json!({
            "jsonrpc": "2.0",
            "id": 77,
            "method": "tools/call",
            "params": {
                "name": "racktop_get_agent_usage_summary",
                "arguments": {}
            }
        }),
        true,
    )
    .await
    .unwrap();
    let usage_text = mcp_usage["result"]["content"][0]["text"].as_str().unwrap();
    assert!(usage_text.contains("bestCodexAccountId"));
    assert!(usage_text.contains("bestAntigravityAccountId"));
    assert!(call_counter.load(Ordering::SeqCst) >= 8);

    mock_server.abort();
}
