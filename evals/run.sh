#!/usr/bin/env bash
# CACode eval suite: black-box checks against a built binary.
# Usage: CACODE_BIN=/path/to/cacode ./evals/run.sh
set -uo pipefail

BIN="${CACODE_BIN:-$(command -v cacode || true)}"
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "FAIL: set CACODE_BIN to the cacode binary" >&2
  exit 2
fi

PASS=0
FAIL=0
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
export HOME="$TMP/home"
mkdir -p "$HOME/.cacode"

check() { # name, command
  local name="$1"; shift
  if "$@" >/dev/null 2>&1; then
    echo "ok   $name"; PASS=$((PASS+1))
  else
    echo "FAIL $name"; FAIL=$((FAIL+1))
  fi
}

contains() { # name, needle, command
  local name="$1" needle="$2"; shift 2
  local out
  out="$("$@" 2>&1)"
  if printf '%s' "$out" | grep -qF "$needle"; then
    echo "ok   $name"; PASS=$((PASS+1))
  else
    echo "FAIL $name (missing: $needle)"; printf '%s\n' "$out" | head -20; FAIL=$((FAIL+1))
  fi
}

contains "version prints a version" "$("$BIN" --version 2>&1 | awk '{print $2}')" "$BIN" --version
check "plugins list exits 0" "$BIN" plugins list
check "sessions list exits 0" "$BIN" sessions

# Cron add/list/remove round-trip in an isolated HOME.
ADD_OUT="$("$BIN" cron add "0 2 * * *" "echo eval" 2>&1)"
JOB_ID="$(printf '%s' "$ADD_OUT" | awk '{print $1}')"
if [ -n "$JOB_ID" ]; then echo "ok   cron add"; PASS=$((PASS+1)); else echo "FAIL cron add: $ADD_OUT"; FAIL=$((FAIL+1)); fi
contains "cron list shows the job" "echo eval" "$BIN" cron list
check "cron remove" "$BIN" cron remove "$JOB_ID"
if "$BIN" cron list | grep -q "$JOB_ID"; then echo "FAIL cron list still shows removed job"; FAIL=$((FAIL+1)); else echo "ok   cron list is empty after remove"; PASS=$((PASS+1)); fi

# Plugin discovery.
mkdir -p "$HOME/.cacode/plugins/evals"
cat > "$HOME/.cacode/plugins/evals/plugin.toml" <<'EOF'
name = "evals"
command = "sh"
args = ["-c", "cat"]
[[tools]]
name = "echo"
description = "Echo payload"
input_schema = { type = "object", properties = {} }
EOF
contains "plugin tool is discovered" "plugin__evals__echo" "$BIN" plugins list

# ACP handshake.
ACP_OUT="$(printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}' \
  '{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"'"$TMP"'","mcpServers":[]}}' \
  '{"jsonrpc":"2.0","id":3,"method":"nope","params":{}}' \
  | "$BIN" acp 2>&1)"
printf '%s' "$ACP_OUT" | grep -q '"protocolVersion":1' && { echo "ok   acp initialize"; PASS=$((PASS+1)); } || { echo "FAIL acp initialize"; echo "$ACP_OUT"; FAIL=$((FAIL+1)); }
printf '%s' "$ACP_OUT" | grep -q '"sessionId"' && { echo "ok   acp session/new"; PASS=$((PASS+1)); } || { echo "FAIL acp session/new"; FAIL=$((FAIL+1)); }
printf '%s' "$ACP_OUT" | grep -q 'method not supported' && { echo "ok   acp rejects unknown method"; PASS=$((PASS+1)); } || { echo "FAIL acp unknown method"; FAIL=$((FAIL+1)); }

echo
echo "passed: $PASS  failed: $FAIL"
[ "$FAIL" -eq 0 ]
