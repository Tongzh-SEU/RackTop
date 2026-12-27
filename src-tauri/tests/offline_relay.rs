use base64::{Engine as _, engine::general_purpose::STANDARD};
use racktop_lib::models::{
    CompactRelayGpu, CompactRelayProcess, CompactRelaySnapshot, RelayChannelDraft,
    RelayServerMapping, ServerDraft,
};
use racktop_lib::relay;
use racktop_lib::storage::Database;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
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
async fn offline_telemetry_relay_github_repo_gist_http_and_ssh_fallback() {
    let dir = TempDir::new().unwrap();
    let db = Database::open(&dir.path().join("racktop.sqlite")).unwrap();
    db.save_server(ServerDraft {
        id: Some("srv-offline".into()),
        name: "Campus-4090".into(),
        location: Some("Sandbox Rack".into()),
        host: "192.168.99.88".into(),
        port: 22,
        username: "researcher".into(),
        ssh_alias: None,
        identity_file: None,
        proxy_jump: None,
        ssh_hops: Vec::new(),
        tags: vec!["4090".into()],
        sampling_interval_seconds: 2,
        history_retention_days: 90,
        remote_history_enabled: false,
        auth_method: "sshAgent".into(),
        password: None,
        save_password: false,
    })
    .unwrap();

    let store: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let store_clone = store.clone();
    let relay_mock = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let (method, raw_path, headers, body) = read_http(&mut stream).await;
            let path = raw_path.split('?').next().unwrap_or(&raw_path).to_string();

            let (status, extra_headers, resp_body) = if path.starts_with("/repos/") {
                if method == "PUT" {
                    let payload: Value = serde_json::from_slice(&body).unwrap();
                    let decoded = STANDARD.decode(payload["content"].as_str().unwrap()).unwrap();
                    store_clone
                        .lock()
                        .unwrap()
                        .insert(path.clone(), String::from_utf8(decoded).unwrap());
                    ("200 OK", String::new(), json!({ "content": { "sha": "sha-v1" } }).to_string())
                } else if let Some(stored) = store_clone.lock().unwrap().get(&path).cloned() {
                    let etag = "\"etag-relay-v1\"";
                    if headers.get("if-none-match").map(String::as_str) == Some(etag) {
                        ("304 Not Modified", String::new(), String::new())
                    } else {
                        (
                            "200 OK",
                            format!("ETag: {etag}\r\n"),
                            json!({ "sha": "sha-v1", "encoding": "base64", "content": STANDARD.encode(stored.as_bytes()) }).to_string(),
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
                store_clone.lock().unwrap().insert(path.clone(), String::from_utf8(body).unwrap());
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

    relay::push_snapshot_to_channel(&db, &gh_channel.id, &compact).await.unwrap();
    let sync1 = relay::sync_channel(&db, &gh_channel.id).await.unwrap();
    assert_eq!(sync1.synced_count, 1);
    let sync2 = relay::sync_channel(&db, &gh_channel.id).await.unwrap();
    assert_eq!(sync2.synced_count, 1);

    let fallback = relay::try_fetch_fallback_snapshot(&db, "srv-offline")
        .await
        .expect("fallback snapshot");
    assert_eq!(fallback.gpus[0].utilization, 88.0);
    assert!(fallback.processes[0].is_current_user);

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
    relay::push_snapshot_to_channel(&db, &gist_channel.id, &compact).await.unwrap();
    assert_eq!(relay::sync_channel(&db, &gist_channel.id).await.unwrap().synced_count, 1);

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
    relay::push_snapshot_to_channel(&db, &http_channel.id, &compact).await.unwrap();
    assert_eq!(relay::sync_channel(&db, &http_channel.id).await.unwrap().synced_count, 1);

    let bundle = relay::generate_relay_agent_script(&gh_channel, "campus-4090").unwrap();
    assert!(bundle.script.contains("RACKTOP_RELAY_TOKEN"));
    assert!(!bundle.script.contains("ghp_sandbox_token"));

    relay_mock.abort();
}
