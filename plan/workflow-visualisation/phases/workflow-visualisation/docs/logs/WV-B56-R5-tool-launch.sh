#!/bin/bash
set -euo pipefail
export WV_TRIAGE_DB=$1 WV_TRIAGE_COMPANY=$2 WV_TRIAGE_RUN=$3
[[ "$4" = completed-tools ]]
export WV_PROOF=/tmp/wviz-01a2b1b4/b56-r5-focus/final-tool/tool-proof
export WV_BROWSER_PORT=53626
export WV_BIND_LIBRARY=/tmp/wviz-01a2b1b4/b56-r5-focus/final-tool/tool-bind.dylib

mkdir -p "$WV_PROOF"
/usr/bin/python3 /tmp/wviz-01a2b1b4/b56-r5-focus/final-tool/server.py > "$WV_PROOF/server.txt" 2>&1 &
server=$!
cleanup() { kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true; }
trap cleanup EXIT
for (( attempt=1; attempt<=150; ++attempt )); do
    if curl --silent --fail --max-time 1 --output /dev/null http://127.0.0.1:53626/login; then break; fi
    if ! kill -0 "$server" 2>/dev/null; then echo 'The disposable application stopped before readiness.'; exit 1; fi
    sleep 1
done
NODE_PATH="$PWD/node_modules" node /tmp/wviz-01a2b1b4/b56-r5-focus/final-tool/tool-browser.cjs 2>&1 | tee "$WV_PROOF/browser.txt"
