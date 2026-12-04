//! Minimal MCP server mode: expose CACode's tools over stdio JSON-RPC 2.0,
//! so other agents (or editors) can drive them. Invoked via `cacode serve --mcp`.
use crate::tools::{execute, ToolContext, Workspace};
use crate::types::ToolCall;
use crate::permission::PermissionMode;
use anyhow::Result;
use serde_json::{json, Value};
// (no std io imports needed)
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

pub async fn run(root: PathBuf, permission_mode: PermissionMode) -> Result<()> {
    let ws = Workspace::new(&root)?;
    let ctx = ToolContext::new(ws, permission_mode);

    let stdin = tokio::io::stdin();
    let mut reader = tokio::io::BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = reader.next_line().await? {
        let line = line.trim().to_string();
        if line.is_empty() { continue; }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        // Notifications have no id -> no response.
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        if id.is_none() {
            continue;
        }
        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "cacode", "version": env!("CARGO_PKG_VERSION") }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => {
                let tools: Vec<Value> = crate::tools::specs_for(&ctx).iter().map(|s| json!({
                    "name": s.name,
                    "description": s.description,
                    "inputSchema": s.schema,
                })).collect();
                json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools } })
            }
            "tools/call" => {
                let name = msg.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("");
                let args = msg.pointer("/params/arguments").cloned().unwrap_or_else(|| json!({}));
                let call = ToolCall { id: "srv".into(), tool: name.to_string(), args };
                match execute(&ctx, &call).await {
                    Ok(out) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "content": [{ "type": "text", "text": out }], "isError": false }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "content": [{ "type": "text", "text": e.to_string() }], "isError": true }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not supported: {}", method) }
            }),
        };
        let mut out = serde_json::to_string(&resp)?;
        out.push('\n');
        stdout.write_all(out.as_bytes()).await?;
        stdout.flush().await?;
    }
    Ok(())
}