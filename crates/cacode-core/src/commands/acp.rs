//! Agent Client Protocol (ACP) v1 server: `cacode acp`.
//!
//! ACP is the JSON-RPC 2.0 protocol used by Zed and other editors to drive a
//! coding agent. This implementation exposes the baseline methods:
//! `initialize`, `session/new`, `session/prompt`, `session/cancel`, plus the
//! `session/update` notification stream. Prompts run through the normal ReAct
//! loop, so tools, permissions and cost accounting behave exactly like the CLI.

use crate::commands::chat::{ReActAgent, TurnOutcome};
use crate::config::CaCodeConfig;
use crate::events::{AgentEvent, ApprovalDecision};
use crate::llm::Credentials;
use crate::permission::PermissionMode;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

type Sessions = Arc<Mutex<HashMap<String, ReActAgent>>>;
type Cancels = Arc<Mutex<HashMap<String, CancellationToken>>>;

pub async fn run() -> Result<()> {
    let cfg = CaCodeConfig::load().unwrap_or_default();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(v) = out_rx.recv().await {
            if let Ok(mut line) = serde_json::to_string(&v) {
                line.push('\n');
                if stdout.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                let _ = stdout.flush().await;
            }
        }
    });

    let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
    let cancels: Cancels = Arc::new(Mutex::new(HashMap::new()));
    let tool_ids = Arc::new(AtomicU64::new(1));
    let tool_calls: Arc<Mutex<HashMap<String, std::collections::VecDeque<String>>>> = Arc::new(Mutex::new(HashMap::new()));
    let mut reader = tokio::io::BufReader::new(tokio::io::stdin()).lines();

    while let Some(line) = reader.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(line) else { continue };
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no id.
        if id.is_none() {
            if method == "session/cancel" {
                let sid = params.get("sessionId").and_then(|v| v.as_str()).unwrap_or("");
                if let Ok(c) = cancels.lock() {
                    if let Some(tok) = c.get(sid) {
                        tok.cancel();
                    }
                }
            }
            continue;
        }
        let id = id.unwrap_or(Value::Null);

        match method {
            "initialize" => {
                let _ = out_tx.send(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentCapabilities": {
                            "loadSession": false,
                            "promptCapabilities": { "image": false, "audio": false, "embeddedContext": false },
                            "mcpCapabilities": { "http": false, "sse": false }
                        },
                        "agentInfo": {
                            "name": "cacode",
                            "title": "CACode",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "authMethods": []
                    }
                }));
            }
            "authenticate" => {
                let _ = out_tx.send(json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
            }
            "ping" => {
                let _ = out_tx.send(json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
            }
            "session/new" => {
                let cwd = params.get("cwd").and_then(|v| v.as_str()).unwrap_or(".");
                let root = PathBuf::from(cwd).canonicalize().unwrap_or_else(|_| PathBuf::from(cwd));
                let agent = make_agent(&cfg, &root);
                let sid = format!("sess_{}", crate::sessions::new_id());
                if let Ok(mut s) = sessions.lock() {
                    s.insert(sid.clone(), agent);
                } else {
                    let _ = out_tx.send(error(&id, -32603, "session store poisoned"));
                    continue;
                }
                let _ = out_tx.send(json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": sid } }));
            }
            "session/prompt" => {
                let sid = params.get("sessionId").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let prompt = prompt_text(&params);
                if prompt.trim().is_empty() {
                    let _ = out_tx.send(error(&id, -32602, "empty prompt"));
                    continue;
                }
                let agent = sessions.lock().ok().and_then(|mut s| s.remove(&sid));
                let Some(mut agent) = agent else {
                    let _ = out_tx.send(error(&id, -32002, "unknown or busy session"));
                    continue;
                };
                let cancel = CancellationToken::new();
                if let Ok(mut c) = cancels.lock() {
                    c.insert(sid.clone(), cancel.clone());
                }
                let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
                agent.event_tx = Some(ev_tx);
                agent.add_user(&prompt);

                let out = out_tx.clone();
                let sessions2 = sessions.clone();
                let cancels2 = cancels.clone();
                let tools2 = tool_ids.clone();
                let calls2 = tool_calls.clone();
                let sid2 = sid.clone();
                let id2 = id.clone();
                tokio::spawn(async move {
                    let mut task = tokio::spawn(async move {
                        let outcome = agent.run_loop(None, cancel).await;
                        agent.detach_events();
                        (agent, outcome)
                    });
                    loop {
                        tokio::select! {
                            ev = ev_rx.recv() => {
                                let Some(ev) = ev else { break };
                                forward_event(&out, &sid2, &ev, &tools2, &calls2);
                                if let AgentEvent::ApprovalRequired(t) = &ev {
                                    t.respond(ApprovalDecision::Reject(Some("ACP: interactive approval is not implemented; use a permissive mode".into())));
                                }
                            }
                            res = &mut task => {
                                match res {
                                    Ok((agent, outcome)) => {
                                        let reason = stop_reason(&outcome);
                                        if let Ok(mut s) = sessions2.lock() { s.insert(sid2.clone(), agent); }
                                        if let Ok(mut c) = cancels2.lock() { c.remove(&sid2); }
                                        let _ = out.send(json!({
                                            "jsonrpc": "2.0",
                                            "id": id2,
                                            "result": { "stopReason": reason }
                                        }));
                                    }
                                    Err(e) => {
                                        if let Ok(mut c) = cancels2.lock() { c.remove(&sid2); }
                                        let _ = out.send(error(&id2, -32603, &format!("agent task failed: {}", e)));
                                    }
                                }
                                break;
                            }
                        }
                    }
                });
            }
            "session/cancel" => {
                let sid = params.get("sessionId").and_then(|v| v.as_str()).unwrap_or("");
                if let Ok(c) = cancels.lock() {
                    if let Some(tok) = c.get(sid) {
                        tok.cancel();
                    }
                }
                let _ = out_tx.send(json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
            }
            _ => {
                let _ = out_tx.send(error(&id, -32601, &format!("method not supported: {}", method)));
            }
        }
    }
    drop(out_tx);
    let _ = writer.await;
    Ok(())
}

fn make_agent(cfg: &CaCodeConfig, root: &Path) -> ReActAgent {
    let mut agent = ReActAgent::with_credentials(Credentials::from_config(cfg));
    if let Some(m) = PermissionMode::parse(&cfg.permission_mode) {
        agent.permission_mode = m;
    }
    // ACP clients expect unattended progress; use auto-edit unless the user
    // explicitly chose a stricter mode in config.
    if agent.permission_mode == PermissionMode::Ask {
        agent.permission_mode = PermissionMode::AutoEdit;
    }
    agent.subagent_limit = cfg.max_subagents.clamp(1, 64);
    agent.max_steps = cfg.max_steps.max(1);
    agent.sandbox = cfg.sandbox_config();
    agent.web_allow_domains = cfg.web_allow_domains.clone();
    agent.workspace_root = Some(root.to_path_buf());
    agent
}

fn prompt_text(params: &Value) -> String {
    let Some(parts) = params.get("prompt").and_then(|v| v.as_array()) else { return String::new() };
    let mut out = String::new();
    for p in parts {
        match p.get("type").and_then(|v| v.as_str()) {
            Some("text") => {
                if let Some(t) = p.get("text").and_then(|v| v.as_str()) {
                    out.push_str(t);
                    out.push('\n');
                }
            }
            Some("resource_link") => {
                if let Some(uri) = p.get("uri").and_then(|v| v.as_str()) {
                    out.push_str(&format!("[resource: {}]\n", uri));
                }
            }
            _ => {}
        }
    }
    out
}

fn stop_reason(outcome: &TurnOutcome) -> &'static str {
    match outcome {
        TurnOutcome::Finished => "end_turn",
        TurnOutcome::StepBudget | TurnOutcome::TokenBudget | TurnOutcome::LoopDetected => "max_turn_requests",
        TurnOutcome::Cancelled => "cancelled",
        TurnOutcome::Failed(_) => "refusal",
    }
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn forward_event(
    out: &mpsc::UnboundedSender<Value>,
    sid: &str,
    ev: &AgentEvent,
    tools: &AtomicU64,
    calls: &Mutex<HashMap<String, std::collections::VecDeque<String>>>,
) {
    let update = match ev {
        AgentEvent::AssistantDelta(text) if !text.is_empty() => json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": text }
        }),
        AgentEvent::Thinking(text) if !text.is_empty() => json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": text }
        }),
        AgentEvent::ToolStart { tool, args } => {
            let id = format!("call_{}", tools.fetch_add(1, Ordering::SeqCst));
            if let Ok(mut m) = calls.lock() {
                m.entry(tool.clone()).or_default().push_back(id.clone());
            }
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "title": tool,
                "kind": "other",
                "status": "pending",
                "rawInput": serde_json::from_str::<Value>(args).unwrap_or_else(|_| json!(args))
            })
        }
        AgentEvent::ToolOutput { tool, output, is_error } => {
            let id = calls
                .lock()
                .ok()
                .and_then(|mut m| m.get_mut(tool).and_then(|q| q.pop_front()))
                .unwrap_or_else(|| tool.clone());
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": if *is_error { "failed" } else { "completed" },
                "content": [{ "type": "content", "content": { "type": "text", "text": crate::text::clamp_output(output, 4000, 80) } }],
                "title": tool
            })
        }
        AgentEvent::Error(e) => json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": format!("Error: {}", e) }
        }),
        AgentEvent::Cancelled => json!({
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "[cancelled]" }
        }),
        _ => return,
    };
    let _ = out.send(json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": { "sessionId": sid, "update": update }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_text_joins_text_blocks() {
        let p = json!({ "prompt": [{ "type": "text", "text": "hello" }, { "type": "text", "text": "world" }] });
        assert_eq!(prompt_text(&p), "hello\nworld\n");
    }

    #[test]
    fn stop_reasons_match_acp() {
        assert_eq!(stop_reason(&TurnOutcome::Finished), "end_turn");
        assert_eq!(stop_reason(&TurnOutcome::Cancelled), "cancelled");
    }
}
