#!/bin/bash
set -euo pipefail
export WV_TRIAGE_DB=$1 WV_TRIAGE_COMPANY=$2 WV_TRIAGE_RUN=$3 WV_TRIAGE_SCENARIO=$4
own=/tmp/wviz-01a2b1b4/b56-r2
out="$own/proof/$WV_TRIAGE_SCENARIO"
mkdir -p "$out"
/usr/bin/python3 "$own/server.py" > "$out/server.txt" 2>&1 &
server=$!
cleanup() { kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true; }
trap cleanup EXIT
for (( attempt=1; attempt<=150; ++attempt )); do
    if curl --silent --fail --max-time 1 --output /dev/null http://127.0.0.1:53615/login; then break; fi
    if ! kill -0 "$server" 2>/dev/null; then echo 'The disposable application stopped before readiness.'; exit 1; fi
    sleep 1
done
NODE_PATH="$PWD/node_modules" WV_TRIAGE_OUT="$out" node "$own/triage-browser.cjs" 2>&1 | tee "$out/browser.txt"
