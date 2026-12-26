# Improve workflow scaling and correctness

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Status** — Planned. The December 22 review covered company workflow templates
(`7b5221a9`) and the December 16 review fixes merged in `6ee76f6c`. The measurements below
describe that baseline. Implementation and regression verification are pending.

| Batch | Finding | Priority | Acceptance criterion |
| --- | --- | --- | --- |
| 1 | #1 Reused template IDs | High | A stale page cannot change, delete or copy a replacement. |
| 2 | #2 Unrelated review deferrals | High | Only feedback actually submitted for review can expire with it. |
| 2 | #3 Queue starvation | High | A repeatedly ignored or rejected batch cannot block the next eligible signal. |
| 3 | #4 Managed Learning templates | Medium | A managed pass cannot become a reusable company template. |
| 4 | #5 Unbounded publication history | Medium | Learning and skill operations read bounded step metadata as version history grows. |
| 5 | #6 Retention observation timeouts | Medium | Global gauges remain accurate and finish within the existing database budget. |

Implement the high-priority batches first. Keep the two queue fixes together because they
share a transition. Batch 3 builds on the template changes in batch 1. Batches 4 and 5
can be measured independently.

## Batch 1 — Separate template identity from create retries

[The HTTP command](../../src/adapters/http/routes/workflows/company_templates.rs#L85)
derives the template UUID from the company and command key. [Storage](../../src/adapters/persistence/workflow/company_templates.rs#L186)
hard-deletes that row and starts a replacement at revision 1. A page left open on the
original revision 1 can therefore delete the replacement. The copy transaction's
`created_at` check covers only replacement between its own read and commit. Existing
copies can also show the replacement's title.

- Give every newly inserted template a fresh UUID. Keep the company-scoped create key
  separately as a unique column on the live row, using the existing keyed derivation.
  Resolve the key under the company management lock before counting toward the 64-row cap.
  A matching original version replays the live template even after edits. A different
  original version conflicts. Concurrent creates must resolve to one row.
- Preserve the current hard-delete lifetime for create keys. Deleting the row releases the
  key. A later create with that key is a new template with a new UUID. Document this
  explicitly in [the API contract](../../docs/workflow-language-v1.md). This revises
  [the original D6 identity rule](../.archive/company-workflow-templates/README.md#decisions).
- Keep optimistic revisions and commit-time authority checks. Existing draft provenance
  stays attached to the original UUID. Preserve keyed copy retries after deletion, even
  when the source has since been replaced. A fresh copy command against the deleted UUID
  must fail. Remove redundant incarnation checks only after proving both race orders.

**Focused proof.** Drive the JSON routes and workspace forms with two admins. Save A, keep
its forms open, copy it, delete it and save B with the same key. Exercise stale edit, source
replacement, delete and copy. Assert B is untouched and the old draft shows a deleted
origin. Race equal and conflicting creates, including at 63 entries, and copy against
deletion. Check tenant isolation and demotion during a write.

Run `cargo test --locked --offline --lib -- company_template`.

## Batch 2 — Settle feedback per signal and rotate unfinished work

[Gather](../../src/adapters/persistence/workflow/learning_steps/gather.rs#L160) looks for an
expired or cancelled review anywhere in the previous pass. Its requeue advances
`queued_at` only for explicit application refusals. The next claim orders by that timestamp
and ID. In the review's SQL replay, all 25 claims matched one expired review. After a
rejection the same 25 were claimed again while signal 26 stayed pending.

### #2 Charge only reviewed signals

- Use the frozen managed decision proposal for the same company, department, run,
  execution and wait. Match a signal against the sources of proposed review items or the
  proposed dismissals. A fold alone cites no signals. Deduplicate repeated citations.
  Use the original proposal before display masking or reviewer edits.
- Charge once only when that signal was included and the unsubmitted review expired or
  was cancelled. A failed proposal, ignored signal, refusal, submitted rejection or
  cancellation before review cannot earn a deferral. Preserve the refusal reset policy.
  Drop at the existing second qualifying deferral and increment the cumulative counter
  only for a successful transition. Keep capacity drops separate.

### #3 Give the next eligible signal a turn

- Move every unresolved claim from a finished pass behind feedback already waiting, even
  when no deferral is due. Preserve `created_at`, clearance, external classification and
  the order within a returned batch. Keep deterministic claim ordering, the 25-signal
  pass limit and the 500 total / 250 external limits across pending and claimed rows.
- Extract the disposition decision into a small, pure application function with named
  inputs and outcomes. Keep SQL, locks and conditional writes in persistence. Use the
  existing [apply results](../../src/adapters/persistence/workflow/learning_steps/apply.rs#L1054)
  to distinguish settled, refused and still-reviewable sources. Do not add a second
  implementation of the policy to the large `apply_on` function.
- Keep the existing department lock, lease fence and receipt replay. A busy pass must
  leave the active pass's claims alone. Update [Learning](../../docs/learning.md) and
  the status UI to explain retries, deferrals and drops.

**Focused proof.** Extend the [managed pass tests](../../src/adapters/persistence/workflow/learning_pass_tests.rs#L1063)
through the production worker with a scripted analyst. Include one cited signal, one
dismissal, one ignored signal, a repeated citation and a refused item. Expire one review
and cancel another. Verify each signal and both counters. Cover fold-only reviews,
submitted rejections, failed proposals, receipt replay, competing passes and a submission
racing expiry. With 26 eligible signals, ignore the first 25 in one test and reject them
in another. Assert signal 26 enters the next pass and the other 25 remain recoverable.

Run `cargo test --locked --offline --lib -- learning_pass learning_e2e learning_capture`
and `scripts/lease-budget.sh --offline`.

## Batch 3 — Keep managed Learning workflows out of reusable templates

[The published-version lookup](../../src/adapters/persistence/workflow/company_templates.rs#L148)
excludes private MCP brokers but admits the managed Learning workflow. Its first step
requires [the registered binding and provisioned version](../../src/adapters/persistence/workflow/learning_steps/mod.rs#L261).
An ordinary copy cannot meet that requirement.

- Centralize the distinction between reusable and managed workflows. Use the reserved
  catalogue entry and registered department workflow IDs as authoritative facts. Check
  every version of a managed workflow, including when its schedule is disabled. Preserve
  the internal provisioning path and the runtime authorization check.
- Apply the rule to the Versions tab, form prefill, JSON create and source replacement.
  Recheck under the write lock. Keep shipped selection, Blueprint preview and apply, and
  Agent Builder consistent. Preserve broker privacy and ordinary company copies as
  portable procedures. Update [workflow operations](../../docs/workflow-operations.md)
  and [Blueprint documentation](../../docs/blueprints.md).

**Focused proof.** Provision a real department pass. Attempt to reuse its current and
older versions from both surfaces, including replacement of an existing ordinary template.
Assert no new row or revision change. Verify managed execution still works, direct copies
cannot obtain Learning authority, and ordinary templates still publish and run.

Run `cargo test --locked --offline --lib -- company_template learning_e2e blueprint`.

## Batch 4 — Bound workflow metadata reads

[WorkflowSources](../../src/adapters/persistence/workflow/source_metadata.rs#L43) collects
every published UUID and YAML source, parses every version and later re-reads the UUID
arrays under the write fence. [Gather prefetch](../../src/adapters/persistence/workflow/learning_steps/gather_sources.rs#L18)
does this before selecting the final 25 claims. At 100 workflows × 50 versions × 100 KiB,
the source text alone is about 488 MiB. This is a sizing example.

- Inventory production publication writers and consumers. Separate the latest published
  step type and labels, unpublished draft fallback, historical model-only step membership
  and active binding checks. Keep the existing semantics for each consumer, including
  older classifiers that still require the 4 KiB instruction limit.
- Derive compact step facts from the same parsed definition used at publication. Store
  them atomically with the version. Index historical membership by company, workflow and
  step key. Query only the requested keys and latest descriptors. Bound draft parsing,
  workflow selection and result bytes. Preserve signal priority and report omissions.
  Never truncate a set required for validation or treat incomplete metadata as permission.
- Replace history-sized fence comparisons with a transactionally maintained change
  identity that covers relevant publications, removals and draft edits. Recheck active
  bindings and attachments where required. Keep expensive decoding outside locks.
  Exercise Learning gather/apply, manual writes, folds, skill edits/restores, practice
  moves and Blueprint publication through their real callers.

**Focused proof.** Hold the requested steps constant and grow publication history from
1 to 50 to 500 versions. Record query plans, returned rows and bytes, YAML decodes,
peak memory and time under the company lock. Add a CI regression assertion that the
read path does not fetch or decode historical YAML as history grows. Race publication,
draft edits and binding changes against prefetch. Verify stale writes roll back and a
retry sees current facts. Include the 4,096/4,097-byte boundary and an older active version.

Run `cargo test --locked --offline --lib -- learning_ layer_skill skill_ practice_move blueprint`,
`scripts/lease-budget.sh --offline` and `scripts/blueprint-hold-budget.sh --offline`.

## Batch 5 — Keep retention gauges affordable

[Observation](../../src/adapters/persistence/workflow/storage.rs#L190) evaluates the full
[tree eligibility predicate](../../src/adapters/persistence/workflow/storage_retention_eligible.sql)
for each terminal root every sweep. The review used PostgreSQL 18.7, 100 companies,
synthetic single-run terminal trees and empty dependent tables.

| Terminal roots | Previous minimum timestamp query | Current eligibility query |
| ---: | ---: | ---: |
| 100,000 | 0.724 ms | 725.412 ms |
| 800,000 | 3.453 ms | Cancelled at the 5-second statement timeout |

The previous query included protected roots. Its timing is a baseline only.

- Start with a set-based query that maps blockers to distinct company and root IDs using
  `workflow_run_budgets`. Compute the oldest eligible finish and count protected roots
  from a consistent snapshot. Include recent terminal trees, child blockers and multiple
  blockers per root. Preserve the zero value for an empty eligible set and publish no
  successful observation timestamp on error.
- Preserve the 90-day deletion cutoff, sweep cursor, shutdown behavior and final locked
  eligibility check in [retirement](../../src/adapters/persistence/workflow/storage_retention.rs#L37).
  Metrics never authorize deletion. Compare both paths against the same blocker fixtures.
  Keep the existing 5-second SQL and 6-second application budgets. If the set-based query
  misses them, evaluate incremental maintenance with explicit freshness and recovery tests.

**Focused proof.** Reproduce both sizes in an isolated migrated database, then add
representative jobs, decisions, deliveries, claims, reruns and child trees. Run `ANALYZE`
and capture `EXPLAIN (ANALYZE, BUFFERS)` plus repeated wall times. Exercise the actual
maintenance operation and monitoring sink. Require accurate gauges within the existing
budgets at both sizes. Test blocker removal, competing collectors, timeout and shutdown.
Keep a repeatable scale fixture and a CI check for a return to per-root eligibility work.

Run `cargo test --locked --offline --lib -- run_retention storage_tests learning_pass_retention`.

## Verification and completion

For each batch, reproduce the defect before the fix and replay it through the production
entry point afterward. Use an isolated migrated PostgreSQL database for database tests.
Record commands, fixture sizes, results and unavailable checks here. Update affected UI
copy and documentation in the same batch.

- Edit the [single init migration](../../migrations/20260817000000_init_schema.sql) in place.
  Apply it to a fresh database and regenerate SQLx metadata with
  `cargo sqlx prepare -- --all-targets` after SQL changes.
- Run `cargo test --locked --offline --test source_modules` when adding or moving Rust
  files. Run the path-specific gates in [AGENTS.md](../../AGENTS.md) for affected interfaces.
- After all batches, run `./scripts/check.sh` once for formatting, offline compilation,
  migrations, SQLx metadata, database-backed tests, browser checks and repository gates.
  Rerun affected checks after fixes. Report failures, skipped checks and unresolved risks.
  Run `trail check` before committing or submitting for review.
