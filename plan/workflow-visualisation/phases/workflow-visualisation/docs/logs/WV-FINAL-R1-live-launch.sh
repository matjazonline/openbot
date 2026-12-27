#!/bin/bash
set -euo pipefail
export WV_TRIAGE_DB=workflow_viz_browser_b56_r3
export WV_BROWSER_PORT=53617
export WV_BIND_LIBRARY=/tmp/wviz-01a2b1b4/b6/combined-bind.dylib
export WORKFLOW_TEST_URL=http://127.0.0.1:53617
export OUT=/tmp/wviz-01a2b1b4/b56-r3/live-proof
mkdir -p "$OUT"
/usr/bin/python3 /tmp/wviz-01a2b1b4/b56-r3/server.py > "$OUT/server.txt" 2>&1 &
server=$!
cleanup() { kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true; }
trap cleanup EXIT
for (( attempt=1; attempt<=150; ++attempt )); do
    if curl --silent --fail --max-time 1 --output /dev/null "$WORKFLOW_TEST_URL/login"; then break; fi
    if ! kill -0 "$server" 2>/dev/null; then echo 'The disposable application stopped before readiness.'; exit 1; fi
    sleep 1
done
curl --silent --fail "$WORKFLOW_TEST_URL/assets/app.js" > "$OUT/compiled-app.js"
python3 - "$OUT/compiled-app.js" <<'PY'
import sys
from pathlib import Path
asset = Path('assets/workflow-runs-exploration.js').read_bytes()
assert asset in Path(sys.argv[1]).read_bytes()
print('PASS the running application serves the final workflow exploration JavaScript byte-for-byte')
PY
node scripts/tests/workflow-runs-browser.cjs
