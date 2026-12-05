# Slash commands

Available in the TUI and the non-TUI REPL (`cacode chat`).

## Session context

| Command | Effect |
|---|---|
| `/add-dir <path>` | Add a directory as an additional read/write root for every session in this process. Rebuilds the tool context immediately; the path must exist. |
| `/btw <note>` | Queue a note in the conversation without asking the model to reply. The next turn sees it as user context. |
| `/loop <seconds> <prompt>` | Re-run a prompt on an interval while the session is idle. `/loop stop` cancels. In the TUI the loop yields to interactive turns; approvals are rejected while it runs unattended. |
| `/permissions <mode>` | `ask`, `auto-edit`, `yolo`, `read-only` |
| `/plan` | Read-only investigation until a plan is approved |
| `/trust` | Trust the workspace for project hooks and `.mcp.json` |
| `/mcp` | Show hooks and MCP tools |
| `/jobs` | Background shell jobs |

## Notes

- `/add-dir` is session-scoped and not written to config. It does not recursively
  trust project hooks; use `/trust` for that.
- `/loop` in the REPL blocks the prompt while it runs; Ctrl-C stops it. In the
  TUI it is cooperative and stops when the app exits.
- For unattended schedules that survive restarts, use `cacode cron` instead
  (see `docs/CRON.md`).
