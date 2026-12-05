# Sandbox across operating systems

`cacode` wraps shell commands so writes are confined to the workspace and its
declared caches. Selection is automatic unless overridden.

| OS | Backend | Writes | Network |
|---|---|---|---|
| Linux x86_64/arm64 | `bwrap` (bubblewrap) | workspace + private `/tmp` + caches; `.git` read-only | denied unless `network = true` |
| macOS | `sandbox-exec` (Seatbelt profile) | workspace + `/private/tmp` + caches | denied unless `network = true` |
| Windows | none yet | **not confined** | not confined |

Config:

```bash
CACODE_SANDBOX=auto       # default: use backend when available
CACODE_SANDBOX=required   # fail instead of running unsandboxed
CACODE_SANDBOX=off        # never wrap
```

Additional writable paths and network are configured in `~/.cacode/config.toml`
(`sandbox_writable`, `sandbox_network`).

## Guarantees

- Secret-bearing directories (`~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.cacode`, …)
  are masked for sandboxed commands; secret environment variables are removed
  for **all** commands.
- A sandboxed write outside the allowed roots fails with `Read-only file system`
  and CACode appends a hint explaining the confinement.
- `.git` stays read-only so the agent cannot rewrite history silently.

## Windows

Process confinement via AppContainer/Job Objects is not implemented. `auto`
therefore runs commands unsandboxed and `required` refuses to run. If you need
isolation on Windows, run CACode inside WSL2, where bubblewrap can be installed.
