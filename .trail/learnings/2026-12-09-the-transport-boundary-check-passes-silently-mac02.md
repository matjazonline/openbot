---
title: The transport boundary check passes silently when ripgrep is not a real binary on PATH
author: Mac02
date: 2026-12-09
branch: main
cost: { minutes: 22, tokens: 237535 }
id: l-a06a4e9c
scope: repo
status: active
replaces: l-8ece2c97
src: agent
touches:
  - scripts/transport-boundary-check.sh
  - scripts/tests/transport-boundary.sh
  - scripts/check.sh
---

## Watch out
The transport boundary gate and its fixture test call `rg` from bash. In a Claude Code session `rg` is often only a shell function wrapping the Claude binary, which bash subprocesses can't see. `rg --files` then lists nothing, every rule scans no files, and the real check reports "passed". Only the fixture test notices, failing in 0 s with "gate accepted rig in application". In this state the gate hid two real violations for several phases.

## Decided
Before trusting the gate, put a real `rg` on PATH. On a host without system ripgrep, a symlink named `rg` that points to the Claude Code binary works, because it runs as ripgrep 14 when invoked under that name. Treat a 0 s pass or failure of this gate as an environment problem, never as clean.

In the code:
- scripts/transport-boundary-check.sh (`rg --files`, `scan_production`)
- scripts/tests/transport-boundary.sh
- check.sh gate "Transport abstraction boundary"
- workaround: `ln -sf "$CLAUDE_CODE_EXECPATH" <dir>/rg && PATH=<dir>:$PATH`
