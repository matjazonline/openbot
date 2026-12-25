# Restore four failing full-suite gates

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

The Gmail verification run `run_0f23760a4500` exited 1 with **39 of 45 gates passing**.
The ordinary Rust suite passed 6,430 tests, all 14 ignored browser fixture producers
passed and all three Gmail journeys passed. This plan covers four of the six
failed gates. The other two are tracked in the [backlog](../todo.md).
The original records are `stage025-full.log`, `stage026-full-audit.log` and
`stage026-review.md` in the run's private evidence directory.

| Batch | Gate | Evidence before changes |
| --- | --- | --- |
| FS01 | Retained workflow evidence | Two historical manifests reference overwritten output. |
| FS02 | Knowledge production image | The release build ran out of memory before the smoke test. |
| FS03 | Stack budget | A learning queue test timed out under load. Exact replay passed. |
| FS04 | Browser protocols using native markup | Directory search timed out. Exact and Departments replays passed. |

FS01 and FS02 also failed on clean `735deef7`. All four batches are independent.
For FS03 and FS04, capture the failure or demonstrate the ordering problem in a
controlled regression before changing behavior. If neither succeeds, record the
remaining uncertainty.

## Reproduction and evidence

Work from the repository root in Bash. Record the revision, environment, commands,
exit codes, executed counts and sanitized diagnostics for each batch. Use the
[runner prerequisites](../../README.md#running-checks) and
[Gmail preflight](../fix-gmail/README.md#full-gate-and-prerequisites-gmr-06).
The failing run used Node 24.21.0, npm 11.19.0, Python 3.13, Unicode PostgreSQL
18.7, a private scratch directory and `umask 077`.

For focused database tests use a fresh, disposable loopback database per run.
Set `DATABASE_URL` and `TEST_DATABASE_URL` to that database, unset
`ALLOW_MISSING_DATABASE_URL`, run `SQLX_OFFLINE=false cargo sqlx migrate run`
and use `SQLX_OFFLINE=true` for offline builds. Test setup can truncate tables.
Keep Rust test traffic under `scripts/test-network-isolation.sh`. Use synthetic
accounts and fixtures. Retain failure evidence before cleaning up owned resources.
Require the named tests to execute and report missing prerequisites separately.

## FS01 · Retained workflow evidence

In the [phase logs](../.archive/departments/11-access-rules/phases/p02/docs/logs/),
`11A-P02-B1-R{1,2,3}.evidence.json` all name `logs/11A-P02-clippy.txt`.
Their SHA-256 prefixes are respectively `ad1531af`, `246a3da6` and `7141cd05`.
The retained file matches R3. A read-only scan of 4,104 distinct referenced paths
found only the R1 and R2 mismatches. Git records the file at `b517cdad` and
its archive move at `e5a4d66a`.

1. Compare the full recorded digests to the original review artifacts, historical
   blobs and any retained copies. Verify the round, command and fixture for each.
2. Restore authenticated R1 and R2 bytes at distinct round-specific paths. Update
   only the corresponding references, preserving digests, outcomes and R3. If an
   original is unavailable, document the missing evidence and leave recovery open
   for an explicit archive decision. Never substitute a fresh run or rehash R3.
3. Check all three manifests together. Keep the validator's rejection of changed
   bytes and missing files. Require the aggregate scan to reach the final manifest.

```sh
logs=plan/.archive/departments/11-access-rules/phases/p02/docs/logs
python3 -B scripts/check-workflow-evidence.py "$logs"/11A-P02-B1-R{1,2,3}.evidence.json
python3 -B scripts/tests/workflow-evidence.py
python3 -B scripts/check-workflow-evidence.py --available-manifests
```

## FS02 · Knowledge production image

The [builder](../../Dockerfile#L19) ran `cargo build --release --locked` with
two jobs. Both attempts ended in SIGKILL and `ResourceExhausted` while compiling
`open_bots` on the same 8,308,359,168-byte Colima daemon. The image was never
tested at runtime.

1. Record architecture, daemon and builder limits, competing load, cache state,
   peak memory and OOM events for the failing step. Compare a clean builder
   and a warm rebuild. Vary one factor at a time, starting with build concurrency.
2. If concurrent compilation causes the peak, bound it in the builder. If the
   runner is undersized, document and verify a measured build prerequisite.
   Keep pinned inputs, locked offline SQLx compilation and the non-root runtime.
   Any raised resource limit needs an early CI failure threshold.
3. Run the [real image gate](../../scripts/check-support.sh#L73) with a unique
   tag. Require the model, retrieval, peak RSS, permissions and missing or
   tampered artifact checks to pass. Remove only the test tag after inspection.

```sh
source scripts/check-support.sh
check_knowledge_image="openbot-check-knowledge:fs02-$(uuidgen | tr '[:upper:]' '[:lower:]')"
check_knowledge_image
```

## FS03 · Stack budget and learning queue progress

At 2,048 KiB the library suite passed 6,415 tests, failed one and ignored 45.
The [20-second wait](../../src/adapters/persistence/workflow/learning_fold_tests.rs#L786)
expired with the managed run still `running` while awaiting `waiting`. There was
no overflow. The exact replay passed once.

1. Repeat the [three concurrent runs](../../src/adapters/persistence/workflow/learning_e2e_tests.rs#L2457)
   under representative library-suite load. Capture worker wakeups, claims,
   leases, pool waits, blocking transactions and step progress for each run
   on timeout. Compare with isolated execution at the same stack budget.
2. Distinguish shared fixture interference from a worker progress defect. Fix
   the owning layer and reproduce the ordering with competing claimants.
   Preserve concurrency, the 20-second signal and the stock stack budget.
3. Require both copied workflows to fail, only the registered pass to claim
   the signal, one model turn, the correct pending review and successful
   disposition. Run the exact case and the complete budget gate.

```sh
case_name=adapters::persistence::workflow::tests::message_tests::learning_e2e_tests::learning_e2e_only_registered_pass_can_claim_the_department_queue
cargo test --locked --offline --lib "$case_name" -- --exact --list
scripts/test-network-isolation.sh scripts/stack-budget.sh --offline "$case_name" -- --exact
scripts/test-network-isolation.sh scripts/stack-budget.sh --offline
```

## FS04 · Departments directory search in native markup

Native browser protocols passed 67 of 68. After typing `Sup`, the
[directory test](../../scripts/tests/departments-browser.mjs#L235) saw no
`q` parameter within five seconds. Fresh producers passed 2/2, the exact case
passed 1/1 and Departments passed 32/32. Keep this Node 24 failure separate
from the earlier Node 26 WebGL issue.

1. Regenerate both native fixture sets. Under the full browser workload capture
   the fixture identity, initial DOM, listener readiness, input events, request
   URLs, responses, console errors and history updates. Trace the
   [250 ms debounce](../../src/adapters/http/pages/department_workspace/workspace.js#L321)
   through form submission, response selection and `history.pushState`.
2. Reproduce the observed ordering using the existing controlled clock and
   delayed responses. Fix the demonstrated lifecycle defect or synchronize
   the fixture on observable readiness. Keep the real typing and history test.
   Avoid sleeps, blind retries and global timeout increases.
3. Require `q=Sup`, one matching row, retained focus and value, clearing,
   sorting, paging and back/forward navigation. Retain the poll-during-debounce
   control, stale response protection and single poll timer. Run the complete
   native markup group with all producers in the final gate.

```sh
export DEPARTMENT_BROWSER_FIXTURES="$(mktemp -d "${TMPDIR:?}/departments.XXXXXX")"
scripts/test-network-isolation.sh cargo test --locked --offline --lib department_workspace_export_browser_fixtures -- --ignored
node --test --test-name-pattern='^department_workspace_directory_search_sort_paging_and_history$' scripts/tests/departments-browser.mjs
node --test scripts/tests/departments-browser.mjs
```

## Final verification

Run the relevant path checks in [AGENTS.md](../../AGENTS.md) after each batch.
For Rust changes run `cargo fmt --all -- --check` and
`cargo check --locked --offline --all-targets`. For new or moved Rust files
run `cargo test --locked --offline --test source_modules`.

After integration, restore the preflight maintenance database URLs, unset
`TEST_DATABASE_URL` and `STACK_BUDGET_KIB`, and let the runner own its database.
Run once from the same revision without fail-fast or concurrent test sessions.

```sh
git diff HEAD --check
(umask 077 && ./scripts/check.sh)
```

Require exit 0 and a passing result for every gate, including formatting,
offline compilation, migrations, SQLx metadata, database-backed tests, browser
producers and protocols, budgets and images. Compare the summary with the
original 45 gates and account for any inventory changes. Report the four
batch outcomes separately from the overall result. Any outstanding failure
keeps the full suite red.
Record Linux-only supervisor results from CI separately on macOS. Report
blocked, failed or unreached checks explicitly. Focused passes alone leave
the full-suite result open.
