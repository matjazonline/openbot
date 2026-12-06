# 05 — Integration, Verification, and Operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Verify end-to-end security, concurrency resilience, Blueprint portability, and operator
documentation for signed webhooks and diff-gated change-watchers, then pass the repository's full
CI verification gate.

Depends on Steps [01](01-unified-trigger-contracts-and-admission-spine.md) through
[04](04-authoring-ui-testing-and-observability.md).

## Batch 05A — End-to-end and adversarial verification suite

Add integration suites under `src/adapters/persistence/workflow/`:

1. **Adversarial webhook security suite:**
   - Forged HMAC signatures, truncated headers, replayed timestamps (>5 min), duplicate delivery
     IDs, oversized bodies, malformed JSON, and cross-company `company_slug`/`endpoint_key` swaps
     all fail closed with zero information disclosure.
2. **End-to-end change-watcher + workflow journey:**
   - Watcher polls scripted HubSpot/GitHub API -> baseline poll seeds 10 existing items with 0 runs
     -> second unchanged poll admits 0 runs -> third poll adds 1 new deal -> admits 1 deterministic
     workflow run with only the net-new deal -> workflow marks item `reported` -> fourth poll
     admits 0 runs.
3. **Competing-claimants concurrency suite:**
   - Concurrent webhook deliveries with identical `idempotency_key` admit exactly 1 run.
   - Concurrent `ChangeWatchWorker` instances racing on due watchers execute 1 fetch and preserve
     consistent `watch_seen_items` state.
   - Concurrent secret rotation + active webhook ingress drops zero valid requests.
4. **Blueprint portability & sandbox wall:**
   - Export/apply a department containing webhook triggers and change-watchers -> verify trigger
     configs port cleanly, secrets never export, imported webhooks start paused, and sandbox
     companies (Plan 01) never execute live change-watch polls.

## Batch 05B — Operator docs and final full-suite gate

- Document webhook verification headers, secret rotation runbook, rate-limit tuning, and
  change-watcher best practices in `docs/workflow-operations.md` and `docs/deploy.md`.
- Refresh Trail index (`trail build`) if needed and run `trail check`.
- Run the **final full verification suite** before declaring completion:
  ```sh
  cargo fmt --check
  git diff --check
  python3 scripts/check-integration-docs.py
  ./scripts/check.sh
  ```
  Record exact commands, results, and any unavailable environment prerequisites explicitly.
