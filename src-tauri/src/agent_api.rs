use crate::agent_hub;
use crate::agent_tools::{build_cluster_overview, execute_tool, list_tool_definitions};
use crate::ai_manager;
use crate::experiments;
use crate::mcp;
use crate::models::{
    AgentAccountDraft, AgentApiConfig, AgentApiStatus, AgentDialogueRequest, AgentRouteRequest,
    AiDispatchRequest, ExperimentJobDraft, ProjectDraft, ProjectGpuAllocationDraft,
};
use crate::relay;
use crate::storage::Database;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;

struct RunningServer {
    bind_host: String,
    port: u16,
    require_auth: bool,
    allow_write_tools: bool,
    auth_token: String,
    shutdown_tx: Option<oneshot::Sender<()>>,
    manifest_path: PathBuf,
}

#[derive(Default)]
pub struct AgentApiManager {
    inner: Mutex<Option<RunningServer>>,
    last_error: Mutex<Option<String>>,
}

impl AgentApiManager {
    pub fn mcp_stdio_command(database: &Database) -> String {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|dir| dir.join("racktop-mcp")))
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_else(|| "racktop-mcp".into());
        format!("{exe} --data-dir {}", database.data_dir().display())
    }

    pub fn status(&self, database: &Database) -> Result<AgentApiStatus, String> {
        let config = database.get_agent_api_config()?;
        let guard = self.inner.lock().map_err(|error| error.to_string())?;
        let last_error = self
            .last_error
            .lock()
            .map_err(|error| error.to_string())?
            .clone();
        let data_dir = database.data_dir().to_string_lossy().to_string();
        let mcp_stdio_command = Self::mcp_stdio_command(database);
        let tool_count = list_tool_definitions().len();

        if let Some(running) = guard.as_ref() {
            let base = format!("http://{}:{}", running.bind_host, running.port);
            return Ok(AgentApiStatus {
                running: true,
                url: Some(base.clone()),
                mcp_http_url: Some(format!("{base}/mcp")),
                bind_host: running.bind_host.clone(),
                port: running.port,
                require_auth: running.require_auth,
                allow_write_tools: running.allow_write_tools,
                auth_token: Some(running.auth_token.clone()),
                tool_count,
                data_dir,
                mcp_stdio_command,
                last_error: None,
            });
        }

        Ok(AgentApiStatus {
            running: false,
            url: None,
            mcp_http_url: None,
            bind_host: config.bind_host,
            port: config.port,
            require_auth: config.require_auth,
            allow_write_tools: config.allow_write_tools,
            auth_token: Some(config.auth_token),
            tool_count,
            data_dir,
            mcp_stdio_command,
            last_error,
        })
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(mut running) = guard.take() {
                if let Some(tx) = running.shutdown_tx.take() {
                    let _ = tx.send(());
                }
                let _ = std::fs::remove_file(&running.manifest_path);
            }
        }
    }

    pub async fn start(
        &self,
        database: Arc<Database>,
        config: AgentApiConfig,
    ) -> Result<AgentApiStatus, String> {
        self.stop();
        let addr = format!("{}:{}", config.bind_host, config.port);
        let listener = match TcpListener::bind(&addr).await {
            Ok(listener) => listener,
            Err(error) => {
                let message = format!("无法启动 Agent API 服务（{addr}）：{error}");
                if let Ok(mut err) = self.last_error.lock() {
                    *err = Some(message.clone());
                }
                return Err(message);
            }
        };
        let actual_port = listener
            .local_addr()
            .map(|local| local.port())
            .unwrap_or(config.port);
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

        let manifest_path = database.data_dir().join("agent-api.json");
        let base_url = format!("http://{}:{}", config.bind_host, actual_port);
        let manifest = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "url": base_url,
            "mcpHttpUrl": format!("{base_url}/mcp"),
            "requireAuth": config.require_auth,
            "allowWriteTools": config.allow_write_tools,
            "token": config.auth_token,
            "dataDir": database.data_dir(),
            "mcpStdioCommand": Self::mcp_stdio_command(&database)
        });
        let _ = std::fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&manifest).unwrap_or_default(),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&manifest_path, std::fs::Permissions::from_mode(0o600));
        }

        let server_db = database.clone();
        let server_config = AgentApiConfig {
            port: actual_port,
            ..config.clone()
        };

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _peer)) = accepted else { continue };
                        let db = server_db.clone();
                        let cfg = server_config.clone();
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, db, cfg).await;
                        });
                    }
                }
            }
        });

        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(RunningServer {
                bind_host: config.bind_host,
                port: actual_port,
                require_auth: config.require_auth,
                allow_write_tools: config.allow_write_tools,
                auth_token: config.auth_token,
                shutdown_tx: Some(shutdown_tx),
                manifest_path,
            });
        }
        if let Ok(mut err) = self.last_error.lock() {
            *err = None;
        }
        self.status(&database)
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, String> {
    let mut buffer = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|error| error.to_string())?;
        if n == 0 {
            return Err("empty connection".into());
        }
        buffer.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buffer.len() > 64 * 1024 {
            return Err("headers too large".into());
        }
    }

    let head = String::from_utf8_lossy(&buffer[..header_end]);
    let mut lines = head.lines();
    let request_line = lines.next().ok_or("missing request line")?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_ascii_uppercase();
    let raw_target = parts.next().unwrap_or("/");
    let (path, raw_query) = raw_target
        .split_once('?')
        .map(|(p, q)| (p.to_string(), q))
        .unwrap_or_else(|| (raw_target.to_string(), ""));
    let mut query = HashMap::new();
    for pair in raw_query.split('&').filter(|item| !item.is_empty()) {
        if let Some((k, v)) = pair.split_once('=') {
            query.insert(k.to_string(), v.to_string());
        }
    }

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_HTTP_BODY_BYTES {
        return Err("body too large".into());
    }

    let mut body = buffer[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|error| error.to_string())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    Ok(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

async fn write_json_response(
    stream: &mut TcpStream,
    status_code: u16,
    reason: &str,
    payload: &Value,
) -> Result<(), String> {
    let body = serde_json::to_vec(payload).map_err(|error| error.to_string())?;
    let response = format!(
        "HTTP/1.1 {status_code} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Authorization, Content-Type\r\nAccess-Control-Allow-Methods: GET, POST, PUT, DELETE, OPTIONS\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(response.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    stream
        .write_all(&body)
        .await
        .map_err(|error| error.to_string())?;
    stream.flush().await.map_err(|error| error.to_string())
}

fn check_auth(request: &HttpRequest, config: &AgentApiConfig) -> bool {
    if !config.require_auth {
        return true;
    }
    let Some(header) = request.headers.get("authorization") else {
        return false;
    };
    let Some(token) = header.strip_prefix("Bearer ") else {
        return false;
    };
    token.trim() == config.auth_token
}

async fn handle_connection(
    mut stream: TcpStream,
    database: Arc<Database>,
    config: AgentApiConfig,
) -> Result<(), String> {
    let request = read_http_request(&mut stream).await?;

    if request.method == "OPTIONS" {
        return write_json_response(&mut stream, 200, "OK", &json!({ "ok": true })).await;
    }

    if request.method == "GET" && request.path == "/api/v1/health" {
        return write_json_response(
            &mut stream,
            200,
            "OK",
            &json!({
                "ok": true,
                "service": "racktop-agent-api",
                "version": env!("CARGO_PKG_VERSION"),
                "mcpEndpoint": "/mcp"
            }),
        )
        .await;
    }

    if !check_auth(&request, &config) {
        return write_json_response(
            &mut stream,
            401,
            "Unauthorized",
            &json!({ "error": "Unauthorized: missing or invalid Bearer token" }),
        )
        .await;
    }

    // Streamable HTTP MCP JSON-RPC endpoint.
    if request.method == "POST" && request.path == "/mcp" {
        let message: Value = match serde_json::from_slice(&request.body) {
            Ok(val) => val,
            Err(error) => {
                return write_json_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    &mcp::jsonrpc_error(Value::Null, -32700, &format!("Parse error: {error}")),
                )
                .await;
            }
        };
        let reply = mcp::handle_jsonrpc_message(&database, message, config.allow_write_tools)
            .await
            .unwrap_or_else(|| json!({ "ok": true }));
        return write_json_response(&mut stream, 200, "OK", &reply).await;
    }

    let result = route_rest(&database, &request, config.allow_write_tools).await;
    match result {
        Ok(value) => write_json_response(&mut stream, 200, "OK", &value).await,
        Err((status, reason, message)) => {
            write_json_response(&mut stream, status, reason, &json!({ "error": message })).await
        }
    }
}

async fn route_rest(
    database: &Database,
    request: &HttpRequest,
    allow_write: bool,
) -> Result<Value, (u16, &'static str, String)> {
    let parse_body = || -> Result<Value, (u16, &'static str, String)> {
        if request.body.is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_slice(&request.body)
            .map_err(|error| (400, "Bad Request", format!("JSON 解析失败：{error}")))
    };

    let require_write = || -> Result<(), (u16, &'static str, String)> {
        if !allow_write {
            return Err((403, "Forbidden", "当前 Agent API 处于只读模式".into()));
        }
        Ok(())
    };

    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/api/v1/overview") => {
            build_cluster_overview(database).map_err(|e| (500, "Internal Server Error", e))
        }
        ("GET", "/api/v1/servers") => serde_json::to_value(
            database
                .list_servers()
                .map_err(|e| (500, "Internal Server Error", e))?,
        )
        .map_err(|e| (500, "Internal Server Error", e.to_string())),
        ("GET", "/api/v1/snapshots") => serde_json::to_value(
            database
                .list_latest_snapshots()
                .map_err(|e| (500, "Internal Server Error", e))?,
        )
        .map_err(|e| (500, "Internal Server Error", e.to_string())),
        ("GET", "/api/v1/projects") => serde_json::to_value(
            database
                .list_projects()
                .map_err(|e| (500, "Internal Server Error", e))?,
        )
        .map_err(|e| (500, "Internal Server Error", e.to_string())),
        ("POST", "/api/v1/projects") => {
            require_write()?;
            let draft: ProjectDraft = serde_json::from_value(parse_body()?)
                .map_err(|e| (400, "Bad Request", e.to_string()))?;
            serde_json::to_value(
                database
                    .save_project(draft)
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("GET", "/api/v1/allocations") => {
            let project_id = request.query.get("projectId").map(String::as_str);
            let server_id = request.query.get("serverId").map(String::as_str);
            let status = request.query.get("status").map(String::as_str);
            serde_json::to_value(
                database
                    .list_project_gpu_allocations(project_id, server_id, status)
                    .map_err(|e| (500, "Internal Server Error", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("POST", "/api/v1/allocations") => {
            require_write()?;
            let mut draft: ProjectGpuAllocationDraft = serde_json::from_value(parse_body()?)
                .map_err(|e| (400, "Bad Request", e.to_string()))?;
            if draft.assigned_by.is_none() {
                draft.assigned_by = Some("agent:http".into());
            }
            serde_json::to_value(
                database
                    .save_project_gpu_allocation(draft)
                    .map_err(|e| (409, "Conflict", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("PUT", path) if path.starts_with("/api/v1/allocations/") => {
            require_write()?;
            let id = path.trim_start_matches("/api/v1/allocations/");
            let mut body = parse_body()?;
            if let Some(obj) = body.as_object_mut() {
                obj.insert("id".into(), Value::String(id.to_string()));
            }
            execute_tool(database, "racktop_update_gpu_allocation", body, true, 0)
                .await
                .map_err(|e| (400, "Bad Request", e))
        }
        ("DELETE", path) if path.starts_with("/api/v1/allocations/") => {
            require_write()?;
            let id = path.trim_start_matches("/api/v1/allocations/");
            database
                .delete_project_gpu_allocation(id)
                .map_err(|e| (404, "Not Found", e))?;
            Ok(json!({ "deleted": true, "id": id }))
        }
        ("GET", "/api/v1/experiments") => {
            let project_id = request.query.get("projectId").map(String::as_str);
            let status = request.query.get("status").map(String::as_str);
            serde_json::to_value(
                database
                    .list_experiment_jobs(project_id, status)
                    .map_err(|e| (500, "Internal Server Error", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("POST", "/api/v1/experiments") => {
            require_write()?;
            let draft: ExperimentJobDraft = serde_json::from_value(parse_body()?)
                .map_err(|e| (400, "Bad Request", e.to_string()))?;
            serde_json::to_value(
                database
                    .save_experiment_job(draft)
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("DELETE", path) if path.starts_with("/api/v1/experiments/") => {
            require_write()?;
            let id = path.trim_start_matches("/api/v1/experiments/");
            database
                .delete_experiment_job(id)
                .map_err(|e| (404, "Not Found", e))?;
            Ok(json!({ "deleted": true, "id": id }))
        }
        ("POST", "/api/v1/experiments/scan") => {
            require_write()?;
            execute_tool(
                database,
                "racktop_scan_experiment_scripts",
                parse_body()?,
                true,
                0,
            )
            .await
            .map_err(|e| (400, "Bad Request", e))
        }
        ("POST", "/api/v1/experiments/tick") => {
            require_write()?;
            let body = parse_body()?;
            let include_scan = body
                .get("includeScan")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            serde_json::to_value(
                experiments::tick_once(database, include_scan, true)
                    .await
                    .map_err(|e| (500, "Internal Server Error", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("POST", path)
            if path.starts_with("/api/v1/experiments/") && path.ends_with("/control") =>
        {
            require_write()?;
            let job_id = path
                .trim_start_matches("/api/v1/experiments/")
                .trim_end_matches("/control");
            let body = parse_body()?;
            let action = body
                .get("action")
                .and_then(Value::as_str)
                .ok_or((400, "Bad Request", "缺少 action 参数".into()))?;
            serde_json::to_value(
                experiments::control_experiment_job(database, job_id, action)
                    .await
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("GET", "/api/v1/ai/providers") => serde_json::to_value(
            database
                .list_ai_providers()
                .map_err(|e| (500, "Internal Server Error", e))?,
        )
        .map_err(|e| (500, "Internal Server Error", e.to_string())),
        ("GET", "/api/v1/ai/tasks") => {
            let limit = request
                .query
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(20);
            serde_json::to_value(
                database
                    .list_ai_tasks(limit)
                    .map_err(|e| (500, "Internal Server Error", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("POST", "/api/v1/ai/dispatch") => {
            require_write()?;
            let mut req: AiDispatchRequest = serde_json::from_value(parse_body()?)
                .map_err(|e| (400, "Bad Request", e.to_string()))?;
            if req.trigger.is_none() {
                req.trigger = Some("api".into());
            }
            serde_json::to_value(
                ai_manager::dispatch_ai_task(database, req, 0)
                    .await
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("GET", "/api/v1/relays") => serde_json::to_value(
            database
                .list_relay_channels()
                .map_err(|e| (500, "Internal Server Error", e))?,
        )
        .map_err(|e| (500, "Internal Server Error", e.to_string())),
        ("POST", path) if path.starts_with("/api/v1/relays/") && path.ends_with("/sync") => {
            require_write()?;
            let channel_id = path
                .trim_start_matches("/api/v1/relays/")
                .trim_end_matches("/sync");
            serde_json::to_value(
                relay::sync_channel(database, channel_id)
                    .await
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("GET", "/api/v1/agents/accounts") => {
            let vendor = request.query.get("vendor").map(String::as_str);
            serde_json::to_value(
                database
                    .list_agent_accounts(vendor)
                    .map_err(|e| (500, "Internal Server Error", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("POST", "/api/v1/agents/accounts") => {
            require_write()?;
            let draft: AgentAccountDraft = serde_json::from_value(parse_body()?)
                .map_err(|e| (400, "Bad Request", e.to_string()))?;
            serde_json::to_value(
                database
                    .save_agent_account(draft)
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("DELETE", path) if path.starts_with("/api/v1/agents/accounts/") => {
            require_write()?;
            let id = path.trim_start_matches("/api/v1/agents/accounts/");
            database
                .delete_agent_account(id)
                .map_err(|e| (404, "Not Found", e))?;
            Ok(json!({ "deleted": true, "id": id }))
        }
        ("GET", "/api/v1/agents/usage") => serde_json::to_value(
            agent_hub::build_usage_summary(database)
                .map_err(|e| (500, "Internal Server Error", e))?,
        )
        .map_err(|e| (500, "Internal Server Error", e.to_string())),
        ("POST", "/api/v1/agents/usage/refresh") => {
            require_write()?;
            let body = parse_body()?;
            if let Some(account_id) = body.get("accountId").and_then(Value::as_str) {
                serde_json::to_value(
                    agent_hub::refresh_agent_account_usage(database, account_id)
                        .await
                        .map_err(|e| (400, "Bad Request", e))?,
                )
                .map_err(|e| (500, "Internal Server Error", e.to_string()))
            } else {
                serde_json::to_value(
                    agent_hub::refresh_all_agent_usage(database)
                        .await
                        .map_err(|e| (500, "Internal Server Error", e))?,
                )
                .map_err(|e| (500, "Internal Server Error", e.to_string()))
            }
        }
        ("POST", "/api/v1/agents/route") => {
            let req: AgentRouteRequest = serde_json::from_value(parse_body()?)
                .map_err(|e| (400, "Bad Request", e.to_string()))?;
            serde_json::to_value(
                agent_hub::route_agent_account(database, &req)
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("GET", "/api/v1/agents/dialogues") => {
            let limit = request
                .query
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(20);
            serde_json::to_value(
                database
                    .list_agent_dialogues(limit)
                    .map_err(|e| (500, "Internal Server Error", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("POST", "/api/v1/agents/dialogues") => {
            require_write()?;
            let req: AgentDialogueRequest = serde_json::from_value(parse_body()?)
                .map_err(|e| (400, "Bad Request", e.to_string()))?;
            serde_json::to_value(
                agent_hub::run_agent_dialogue(database, req)
                    .await
                    .map_err(|e| (400, "Bad Request", e))?,
            )
            .map_err(|e| (500, "Internal Server Error", e.to_string()))
        }
        ("GET", "/api/v1/tools") => serde_json::to_value(list_tool_definitions())
            .map_err(|e| (500, "Internal Server Error", e.to_string())),
        ("POST", path) if path.starts_with("/api/v1/tools/") => {
            let name = path.trim_start_matches("/api/v1/tools/");
            execute_tool(database, name, parse_body()?, allow_write, 0)
                .await
                .map_err(|e| (400, "Bad Request", e))
        }
        _ => Err((
            404,
            "Not Found",
            format!("Route not found: {} {}", request.method, request.path),
        )),
    }
}
