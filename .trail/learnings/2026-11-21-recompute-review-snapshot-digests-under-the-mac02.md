---
title: Recompute review snapshot digests under the C locale
author: Mac02
date: 2026-11-21
branch: ui-departments
cost: { minutes: 5, tokens: 37290 }
id: l-bf71e19e
scope: repo
status: active
src: agent
touches:
  - README.md
  - ".agents/skills/implement-astra-reviewed-2-3/scripts/snapshot.sh"
---

## Decided
Recompute a workflow source-snapshot digest with LC_ALL=C (or C.UTF-8) when verifying a frozen digest recorded by an earlier session. The snapshot scripts sort the file list with the ambient locale, so the same unchanged tree hashes differently under en_US.UTF-8.

## Tried and ruled out
Treating a digest mismatch on resume as a source change: the file lists were identical apart from ordering (e.g. department.rs vs department_workspace.rs, README.md vs numbered plan docs), and both the astra-2-3 and opus-2_4 snapshot scripts reproduced the frozen digest once LC_ALL=C was set.

## Watch out
This Mac's shells default to LANG=en_US.UTF-8, while Codex sessions record digests under C ordering. Always state the locale next to a recorded digest.

In the code:
LC_ALL=C bash .claude/skills/implement-opus-reviewed-2_4/scripts/snapshot.sh <phase-docs> plan/<plan>/COORDINATION.md
(also .agents/skills/implement-astra-reviewed-2-3/scripts/snapshot.sh; same result under C)
