# Security Policy

## Reporting a vulnerability

Please **do not** open a public issue. Email **hi@cecepazhar.com** with the subject `CACode security` and include: affected version (`cacode --version`), a description, and reproduction steps. You will get an acknowledgement within 72 hours.

## Scope

CACode runs shell commands and edits files on your behalf. In scope: sandbox/permission bypasses, workspace path escapes, secret leakage (API keys, vault), unsafe handling of project hooks / `.mcp.json` / plugins, self-update archive/checksum handling, and the encrypted vault.

## Design notes (what is and is not protected)

- API keys live in `~/.cacode/secrets.enc` (ChaCha20-Poly1305, key in `vault.key`, mode 0600). This keeps keys out of dotfile repos and backups; it does **not** protect against malware running as your user.
- Linux `bash` runs in a bubblewrap sandbox when available; macOS uses `sandbox-exec` (Seatbelt). Windows has no filesystem sandbox yet: `CACODE_SANDBOX=required` refuses to run there, and `auto` runs commands permission-gated only.
- Native plugins (`~/.cacode/plugins`, trusted project `.cacode/plugins`) execute external programs. They are gated like shell commands, receive a scrubbed environment, and project plugins require workspace trust.
- Project `hooks.toml` / `.mcp.json` are ignored until you trust the workspace (`--trust-workspace`).
- CACode sends no telemetry. Network traffic goes only to the provider endpoints you configure and to `web_fetch` allowlisted domains.

Supported versions: the latest minor release.
