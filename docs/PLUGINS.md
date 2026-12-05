# Native plugins

A plugin adds tools backed by an external process. Discovery:

- `~/.cacode/plugins/<name>/plugin.toml` — always loaded
- `<workspace>/.cacode/plugins/<name>/plugin.toml` — only when the workspace is trusted

## Manifest

```toml
name = "tickets"
description = "Query the internal ticket tracker"
command = "python3"
args = ["tickets.py"]
timeout_ms = 30000

[[tools]]
name = "search"
description = "Search tickets by text"
input_schema = { type = "object", properties = { query = { type = "string" } }, required = ["query"] }
```

The tool is exposed to the model as `plugin__tickets__search`.

## Protocol

For each call CACode writes one JSON line to stdin and reads stdout:

```json
{"tool":"search","args":{"query":"login bug"}}
```

- Exit code 0 → stdout becomes the tool result (clamped to 24 KB).
- Non-zero → stderr (or stdout) is returned as the error.
- Timeout is `timeout_ms` (1s–10min); the process and its group are killed.
- Environment secrets are scrubbed (`*_API_KEY`, `*_TOKEN`, `*PASSWORD*`, …).
- Every call is gated like a shell command: `auto-edit` asks, `yolo` allows,
  `read-only` denies.
- `CACODE_PLUGIN_DIR` and `CACODE_WORKSPACE` are set for the child.

Inspect what is loaded:

```bash
cacode plugins list
cacode plugins dir
```

A WASM host can later implement the same manifest; the process protocol is the
portable baseline.
