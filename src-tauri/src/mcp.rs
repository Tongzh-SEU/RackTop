use crate::agent_tools::{
    execute_tool, get_prompt, list_prompts, list_resources, list_tool_definitions, read_resource,
};
use crate::storage::Database;
use serde_json::{Value, json};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub async fn handle_jsonrpc_message(
    database: &Database,
    message: Value,
    allow_write: bool,
) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no id) require no JSON-RPC response.
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap();

    let response = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(MCP_PROTOCOL_VERSION);
            let negotiated = match requested {
                "2025-03-26" | "2024-11-05" => requested,
                _ => MCP_PROTOCOL_VERSION,
            };
            Ok(json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "racktop-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "RackTop MCP server for GPU server telemetry, project GPU allocations (exact server + GPU index), automated experiment script scanning/scheduling, AI provider orchestration, and offline telemetry relay sync."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let tools: Vec<Value> = list_tool_definitions()
                .into_iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": tool.input_schema
                    })
                })
                .collect();
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(jsonrpc_error(id, -32602, "Missing tool name"));
            };
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match execute_tool(database, name, arguments, allow_write, 0).await {
                Ok(result) => {
                    let pretty =
                        serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".into());
                    Ok(json!({
                        "content": [{ "type": "text", "text": pretty }],
                        "structuredContent": result,
                        "isError": false
                    }))
                }
                Err(error) => Ok(json!({
                    "content": [{ "type": "text", "text": error }],
                    "isError": true
                })),
            }
        }
        "resources/list" => {
            let resources: Vec<Value> = list_resources()
                .into_iter()
                .map(|res| {
                    json!({
                        "uri": res.uri,
                        "name": res.name,
                        "description": res.description,
                        "mimeType": res.mime_type
                    })
                })
                .collect();
            Ok(json!({ "resources": resources }))
        }
        "resources/read" => {
            let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                return Some(jsonrpc_error(id, -32602, "Missing resource uri"));
            };
            match read_resource(database, uri) {
                Ok(value) => {
                    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into());
                    Ok(json!({
                        "contents": [{
                            "uri": uri,
                            "mimeType": "application/json",
                            "text": text
                        }]
                    }))
                }
                Err(error) => Err((-32602, error)),
            }
        }
        "prompts/list" => {
            let prompts: Vec<Value> = list_prompts()
                .into_iter()
                .map(|prompt| {
                    json!({
                        "name": prompt.name,
                        "description": prompt.description,
                        "arguments": prompt.arguments
                    })
                })
                .collect();
            Ok(json!({ "prompts": prompts }))
        }
        "prompts/get" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(jsonrpc_error(id, -32602, "Missing prompt name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            get_prompt(name, &args).map_err(|error| (-32602, error))
        }
        other => Err((-32601, format!("Method not found: {other}"))),
    };

    Some(match response {
        Ok(result) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        }),
        Err((code, msg)) => jsonrpc_error(id, code, &msg),
    })
}

pub fn jsonrpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}
