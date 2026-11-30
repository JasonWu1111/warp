#!/bin/bash
#
# Claude Code PreToolUse hook for the Claude in Chrome tools. Starts the Chrome mirror service when
# an agent running inside WarpX is about to drive Chrome and the service is not already up.
#
# Run from the copy that ./script/chrome-mirror/install places outside the repository; that script
# prints the hook registration.

# The WarpX default; changing it requires changing AGENT_BROWSER_MIRROR_URL in
# app/src/workspace/view/right_panel.rs to match.
PORT=9333

[ "${TERM_PROGRAM:-}" = "WarpTerminal" ] || exit 0

if curl -s -o /dev/null -m 0.5 "http://127.0.0.1:${PORT}/status"; then
  exit 0
fi

command -v node > /dev/null 2>&1 || exit 0

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LOG_FILE="${TMPDIR:-/tmp}/warpx-chrome-mirror.log"

# Fully detached so the hook returns immediately and the service outlives the agent session.
nohup node "$SCRIPT_DIR/chrome-mirror.mjs" --port "$PORT" < /dev/null > "$LOG_FILE" 2>&1 &
disown

exit 0
