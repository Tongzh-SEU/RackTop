use racktop_lib::{mcp, storage::Database};
use serde_json::Value;
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn resolve_data_dir(args: &[String]) -> PathBuf {
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--data-dir" {
            if let Some(value) = args.get(index + 1) {
                return PathBuf::from(value);
            }
        }
        index += 1;
    }
    if let Ok(env_dir) = std::env::var("RACKTOP_DATA_DIR") {
        if !env_dir.trim().is_empty() {
            return PathBuf::from(env_dir);
        }
    }
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("com.racktop.desktop")
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        eprintln!(
            "racktop-mcp — RackTop Model Context Protocol (MCP) stdio server\n\
             Usage: racktop-mcp [--data-dir <PATH>] [--read-only]\n\
             Environment: RACKTOP_DATA_DIR overrides the default RackTop app data directory."
        );
        return;
    }
    let allow_write = !args.iter().any(|arg| arg == "--read-only");
    let data_dir = resolve_data_dir(&args);
    let db_path = data_dir.join("racktop.sqlite");
    let database = match Database::open(&db_path) {
        Ok(db) => db,
        Err(error) => {
            eprintln!("racktop-mcp failed to open database {}: {error}", db_path.display());
            std::process::exit(1);
        }
    };

    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin).lines();

    while let Ok(Some(line)) = reader.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(message) => mcp::handle_jsonrpc_message(&database, message, allow_write).await,
            Err(error) => Some(mcp::jsonrpc_error(
                Value::Null,
                -32700,
                &format!("Parse error: {error}"),
            )),
        };
        if let Some(payload) = response {
            if let Ok(serialized) = serde_json::to_string(&payload) {
                if stdout.write_all(serialized.as_bytes()).await.is_err()
                    || stdout.write_all(b"\n").await.is_err()
                    || stdout.flush().await.is_err()
                {
                    break;
                }
            }
        }
    }
}
