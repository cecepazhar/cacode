# Scheduled jobs (`cacode cron`)

Run a prompt on a schedule in a fresh, isolated `cacode -p` process.

```bash
cacode cron add "0 2 * * *" "run cargo test and summarise failures"
cacode cron add "*/30 * * * *" "check git status and report drift" --cwd ~/Product/cacode
cacode cron list
cacode cron remove <id>
cacode cron run            # foreground scheduler, ticks every 30s
cacode cron run --once     # run anything already due, then exit
```

- Store: `~/.cacode/cron.toml`
- Logs: `~/.cacode/jobs/<job-id>-<timestamp>.log`
- Schedule: standard 5-field cron (`m h dom mon dow`) or 6/7-field (`sec m h dom mon dow [year]`).
- Each job runs with `--permission-mode` (default `auto-edit`) and its own session,
  so it cannot corrupt an interactive session.
- For true unattended operation use a systemd timer or `cacode cron run` under
  tmux/supervisor; the scheduler does not daemonize itself.

Exit status is recorded as `ok` / `failed: <reason>` in `last_status`.
