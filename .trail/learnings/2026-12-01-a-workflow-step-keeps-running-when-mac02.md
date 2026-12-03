---
title: "A workflow step keeps running when a lease renewal is not confirmed, until no renewal could still land"
author: Mac02
date: 2026-12-01
branch: ui-departments-2
cost: { minutes: 61, tokens: 880937 }
id: l-7c496c3c
scope: repo
status: active
src: agent
touches:
  - plan/ui-department/phases/ws2/docs/HANDOFF.md
  - plan/ui-department/phases/ws2/docs/TASK.md
  - plan/ui-department/phases/ws2/docs/logs/b10-idle-gates-load.txt
  - plan/ui-department/phases/ws2/docs/logs/b10-idle-gates.txt
  - plan/ui-department/phases/ws2/docs/logs/b10-quiet-gates.txt
  - plan/ui-department/phases/ws2/docs/logs/b10-r4-doop-documents-under-load.txt
  - docs/doop-operations.md
  - integrations/doop/README.md
  - integrations/doop/managed.patch
  - integrations/doop/source.json
---

## Decided
A running I/O step no longer stops at the first lease renewal that times out. The worker keeps the window the database last confirmed (a renewal can only extend it, and no production code shortens a run deadline), retries every 2 s, and stops only when no renewal can land before that window ends. Only "not confirmed" outcomes are tolerated: a database timeout or the supervision guard elapsing. A refusal (the run was cancelled or the job was taken) still stops at once, and so does any other error.

## Tried and ruled out
Waiting for a quiet machine to get the full suite green: other sessions' test runs kept load at 10–51 on 12 cores, and the Doop agent tests then fail on their own wall-clock budgets whatever the lease does. Before this change, a renewal missing its 3.5 s guard under load interrupted the Doop edit step at about 12.5 s.

## Watch out
- For lease.renew, DatabaseTimeout now means "not confirmed, applied or not". Everywhere else it means definitely not applied, so a new caller that repeats a write on DatabaseTimeout must not rely on that for renewals.
- A revoked step whose renewals keep failing runs on until the confirmed window ends: up to lease − heartbeat, about 20 s for 30 s. That is safe only because every effect is prepared under a fenced database write; keep it that way.
- Read a red full suite against load first: the time the suite takes (about 39 min at normal speed, 59–85 min under load) is a good proxy.

In the code: src/application/workflow/supervise.rs (supervise_io), src/adapters/persistence/workflow/lease.rs (renew_io), tests in supervise_tests.rs and lease_unconfirmed_tests.rs; records in plan/ui-department/phases/ws2/docs/TASK.md "B11".
