#!/bin/bash
set -euo pipefail
export WV_TRIAGE_DB=workflow_viz_browser_b56_local_feedback
export OUT=/tmp/wviz-01a2b1b4/b6/live-out
export WORKFLOW_TEST_URL=http://127.0.0.1:53617
mkdir -p "$OUT"
/usr/bin/python3 /tmp/wviz-01a2b1b4/b6/combined-server.py > "$OUT/server.txt" 2>&1 &
server=$!
cleanup() { kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true; }
trap cleanup EXIT
for (( attempt=1; attempt<=150; ++attempt )); do
    if curl --silent --fail --max-time 1 --output /dev/null "$WORKFLOW_TEST_URL/login"; then break; fi
    if ! kill -0 "$server" 2>/dev/null; then tail -20 "$OUT/server.txt"; exit 1; fi
    sleep 1
done
node scripts/tests/workflow-runs-browser.cjs
