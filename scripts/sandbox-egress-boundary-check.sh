#!/usr/bin/env bash
set -euo pipefail

command -v rg >/dev/null || { echo "ripgrep (rg) is required for the sandbox egress boundary" >&2; exit 2; }
repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
exec python3 "$repo_root/scripts/sandbox-egress-boundary.py" "$repo_root"
