use racktop_lib::agent_api::AgentApiManager;
use racktop_lib::ai_manager;
use racktop_lib::experiments;
use racktop_lib::mcp;
use racktop_lib::models::{
    AgentApiConfig, AiDispatchRequest, AiProviderDraft, ExperimentRunnerConfig,
    ExperimentScanSourceDraft, GpuMetric, ProjectDraft, ProjectGpuAllocationDraft, ServerDraft,
    Snapshot, SystemMetric,
};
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
    assert!(tools.iter().any(|t| t["name"] == "racktop_dispatch_ai_task"));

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

