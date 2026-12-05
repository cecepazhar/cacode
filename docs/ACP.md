# Agent Client Protocol (ACP)

`cacode acp` speaks ACP v1 over stdio (JSON-RPC 2.0, one JSON object per line).
It is designed for Zed and other editors that implement ACP.

Implemented:

| Method | Notes |
|---|---|
| `initialize` | Protocol v1, no auth methods, no session loading |
| `session/new` | `cwd` (required by clients), returns `sessionId` |
| `session/prompt` | Runs the normal ReAct loop; returns `stopReason` |
| `session/cancel` | Cancels the in-flight turn |
| `ping` | Liveness |

Notifications sent to the client: `session/update` with
`agent_message_chunk`, `agent_thought_chunk`, `tool_call`,
`tool_call_update`.

## Example

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}
{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/home/me/project","mcpServers":[]}}
{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":"sess_...","prompt":[{"type":"text","text":"summarise the repo"}]}}
```

## Permission model

ACP clients do not expose an approval UI for shell commands in this server.
Prompts therefore run in `auto-edit` (edits auto-approved, non-allowlisted
commands still denied) and any interactive approval request is rejected with
an explanatory message. Use `--permission-mode yolo` only in trusted sandboxes.

## Limitations

- `session/load` is not implemented (`loadSession: false`).
- Image/audio prompt blocks are ignored; only `text` and `resource_link` are read.
- MCP servers supplied by the client are not started yet; CACode uses its own
  `~/.cacode/mcp.json` and trusted `.mcp.json`.
