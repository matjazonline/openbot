# Restore four failing full-suite gates

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

The previous Gmail verification run exited 1 with **39 of 45 gates passing**. Its ordinary
Rust suite passed 6,430 tests, all 14 ignored browser producers passed and all
three Gmail journeys passed. Use the private full log, audit, clean baseline
and focused replays as historical evidence only. Keep both Doop gates in the
runner and their work in the [backlog](../todo.md#doop-verification-follow-ups).

| Requirement in execution order | Gate and owner | Required observation |
| --- | --- | --- |
| [FS01](#fs01--retained-workflow-evidence) | Retained workflow evidence · phase records | Every output authentic and every manifest validated |
| [FS02](#fs02--knowledge-production-image) | Knowledge production image · builder and image probe | Measured cold and warm builds plus real smoke checks |
| [FS03](#fs03--stack-budget-and-learning-queue-progress) | Stack budget · learning fixture and workflow worker | Competing workers make progress with exclusive signal ownership |
| [FS04](#fs04--departments-directory-search-in-native-markup) | Browser protocols using native markup · Departments workspace | Real typing updates the directory and history under the demonstrated schedule |

The four batches are independent. A blocked batch stays open while independent
work proceeds. For each attempt keep private logs of the revision and working
diff digest, inputs, resource limits, command, status, selected/passed/failed/
ignored counts, first failure and cleanup. Use new paths per attempt. A skip,
missing prerequisite, zero selection or unreached assertion leaves a gap.
For FS03 and FS04 require a trace identifying the first broken transition and
a regression that fails before and passes after the change under the same
conditions. A controlled schedule must be reachable through the existing
entry point. A green replay alone leaves the original failure unresolved.

## Reproduction and evidence

Use Bash at the repository root with `umask 077` and `set +e`. Run commands separately,
record each exit and stop dependent steps on failure. Keep the runner and
its safeguards intact. Use synthetic traffic only. No schema, deployment,
grant or production data changes are planned. Discard only resources created
by this attempt. If a change fails its controls, preserve the trace and
withdraw only that change.

For FS01 use Git and Python. For FS02 use the pinned image inputs, Docker and
Python, with the checkout and short private `TMPDIR` shared with Docker.
For FS03, FS04 and integration use the [runner prerequisites](../../README.md#running-checks)
and [Gmail preflight](../.archive/fix-gmail/README.md#full-gate-and-prerequisites-gmr-06).
Reuse the locked npm installs, both Playwright Chromium builds and hashed
attribution virtualenv. Use a clean shell with the pinned tools first on
`PATH`. Set `PG_ADMIN` to an owned disposable PostgreSQL 18 loopback superuser
URL ending in `/postgres` without query or embedded password. Confirm cluster
identity before creating anything. The earlier run used PostgreSQL 18.7 and
Python 3.13. Check these settings before focused DB runs and again from a
fresh shell before integration.

```bash
umask 077
unset TEST_DATABASE_URL ALLOW_MISSING_DATABASE_URL CARGO_NET_OFFLINE
unset STACK_BUDGET_KIB RUST_MIN_STACK RUST_TEST_THREADS
export DATABASE_URL="${PG_ADMIN:?}" MEMORY_TEST_DATABASE_URL="$PG_ADMIN"
export MEMORY_INTEGRATION_ADMIN_URL="$PG_ADMIN" ATTRIBUTION_TEST_ADMIN_URL="$PG_ADMIN"
export TMPDIR="${TMPDIR:?}" DOOP_TEST_UI_CHROME="${DOOP_TEST_UI_CHROME:?}"
export ATTRIBUTION_CONTRACT_PYTHON="${ATTRIBUTION_CONTRACT_PYTHON:?}"
export SQLX_OFFLINE=true
test -d "$TMPDIR" && test -w "$TMPDIR" && test -x "$DOOP_TEST_UI_CHROME"
(set -e; for tool in git rg openssl rsync createdb dropdb docker; do command -v "$tool"; done)
rustup toolchain list
rustc +1.95.0 --version
cargo sqlx --version
node --version
npm --version
python3 --version
"$ATTRIBUTION_CONTRACT_PYTHON" -m pip check
"$DOOP_TEST_UI_CHROME" --version
node -e 'require("fs").accessSync(require("@playwright/test").chromium.executablePath(), 1)'
(cd services/attribution/browser && node -e 'require("fs").accessSync(require("playwright").chromium.executablePath(), 1)')
docker info --format '{{.ID}} {{.MemTotal}}'
env -i PATH="$PATH" HOME="$HOME" docker info --format '{{.ID}} {{.MemTotal}}'
psql --version
pg_dump --version
pg_restore --version
psql "$PG_ADMIN" -X -v ON_ERROR_STOP=1 \
  -c "SELECT inet_server_addr(), inet_server_port(), current_database(), version(), rolsuper FROM pg_roles WHERE rolname=current_user" \
  -c "SHOW server_encoding" -c "SELECT datctype FROM pg_database WHERE datname=current_database()" \
  -c "SELECT name FROM pg_available_extensions WHERE name IN ('vector','pg_stat_statements')" \
  -c "SHOW shared_preload_libraries" -c "SHOW pg_stat_statements.track" \
  -c "SHOW pg_stat_statements.track_utility" -c "SHOW log_parameter_max_length" \
  -c "SHOW log_parameter_max_length_on_error"
```

Require Node 24.21.0, npm 11.19.0, Python 3.11+, SQLx CLI 0.8.6,
sandboxed Chrome, the same isolated daemon in both probes, matching PG18
clients, UTF-8 with Unicode classification, both extensions available,
`pg_stat_statements` preloaded and the last four settings `top/off/0/0`.
Use the following helper for each focused DB command. Test setup truncates
tables. Do not share a test session or point it at the maintenance database.

```bash
focused_db() (
  set -euo pipefail
  db="fs_$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
  [[ "$db" =~ ^fs_[a-f0-9]{32}$ ]]
  createdb --maintenance-db="$PG_ADMIN" "$db"
  trap 'dropdb --maintenance-db="$PG_ADMIN" "$db" || echo "Cleanup required for $db" >&2' EXIT
  export DATABASE_URL="${PG_ADMIN%/*}/$db"
  export TEST_DATABASE_URL="$DATABASE_URL"
  SQLX_OFFLINE=false cargo sqlx migrate run
  source scripts/check-support.sh
  check_query_statistics
  scripts/test-network-isolation.sh "$@"
)
```

Invoke the helper directly. Preserve the test status and verify cleanup even
after interruption. Check for any leftover child databases on the isolated
cluster. Keep build/model downloads outside the network guard.

## FS01 · Retained workflow evidence

The [round records](../.archive/departments/11-access-rules/phases/p02/docs/REVIEW.md)
and [phase logs](../.archive/departments/11-access-rules/phases/p02/docs/logs/)
bind `11A-P02-B1-R{1,2,3}` to separate artifacts. Their Clippy checks share
`logs/11A-P02-clippy.txt` but require SHA-256 prefixes `ad1531af`, `246a3da6`
and `7141cd05` respectively. [Validation](../../scripts/check-workflow-evidence.py#L79)
stops on the first invalid record. Run each separately first. R1 and R2
fail with hash mismatches, R3 validates. The aggregate also failed on clean `735deef7`.

**Recovery is blocked on current evidence.** A read-only inventory found
just those two mismatches among 6,330 file references to 4,104 paths in 337
manifests. Git records the addition at `b517cdad` and move at `e5a4d66a`.
Only R3 matched across the plan tree, local Git blobs including unreachable
objects and the prior Gmail audit directory.

1. Compare the full recorded digests against any newly supplied original
   review bundle or retained build output. Check the round, artifact, input
   list, `cargo +1.95.0 clippy --locked --offline --all-targets` command
   and fixture. Record sources searched, errors and matches. The local
   inventory plus any identified authorized originals suffices. Missing
   access is a limitation. Without both originals leave the archive intact
   and request an explicit disposition. Never regenerate, infer bytes,
   rehash R3, downgrade outcomes, omit manifests or relax validation.
2. Only with both matches, copy the exact bytes into separate
   `logs/11A-P02-B1-R1-clippy.txt` and `logs/11A-P02-B1-R2-clippy.txt`.
   Change just those two path fields together. Verify the files are
   retainable and compare all other fields and R3 byte for byte. Preserve
   superseded failures and unexercised checks as recorded.
3. Require three valid manifests together, the existing 12 validator cases
   including missing/changed files, then a complete aggregate through
   `CWT-FINAL-R1`. Reconcile inventory changes. Validating retention does
   not turn historical failures into passes.

```bash
logs=plan/.archive/departments/11-access-rules/phases/p02/docs/logs
for round in 1 2 3; do
  python3 -B scripts/check-workflow-evidence.py "$logs/11A-P02-B1-R$round.evidence.json"
  printf 'R%s exit=%s\n' "$round" "$?"
done
python3 -B scripts/check-workflow-evidence.py "$logs"/11A-P02-B1-R{1,2,3}.evidence.json
python3 -B scripts/tests/workflow-evidence.py
python3 -B scripts/check-workflow-evidence.py --available-manifests
```

## FS02 · Knowledge production image

The [builder](../../Dockerfile#L10) sets two Cargo jobs. Baseline and Gmail
candidate [image gates](../../scripts/check-support.sh#L73) exited 102 at
`cargo build --release --locked` on the same 8,308,359,168-byte Colima daemon.
SIGKILL and `ResourceExhausted` during `open_bots` compilation establish a
build failure. Neither attempt measured peak demand or reached runtime.

1. Reproduce the unchanged gate first. Record source and lock digests,
   architecture, Docker/BuildKit versions and driver, CPU, daemon RAM,
   builder and ancestor cgroup limits, swap, free disk and competing load.
   Use an owned isolated builder/daemon with local image loading. Verify
   the actual builder in plain progress logs. Keep toolchains, inputs,
   platform, network, CPU, memory, swap and unrelated work fixed.
2. Measure the whole build and the overlapping model and compile stages.
   On the Linux builder record timestamped cgroup v2 `memory.current`
   and swap samples, `memory.peak` for a fresh scope and before/after
   `memory.events` (especially `max`, `oom` and `oom_kill`) for the build
   and limiting ancestors. Correlate with VM kernel OOM victim, process,
   step times and exit. Capture before ephemeral scopes vanish. An
   equivalent VM monitor must distinguish the build from other processes.
   Record sample interval and any missed peak as a lower bound. SIGKILL
   alone, host RAM or the runtime model RSS cannot establish build demand.
3. Compare two jobs with one by changing only `CARGO_BUILD_JOBS` in the
   builder for the trial. For each variant start from separate empty layer,
   registry and target caches. `--no-cache` alone preserves cache mounts.
   Repeat on that builder with warm mounts and force layer execution.
   Record cache hits and whether rustc actually compiled the library.
   A cached repeat tests reuse only. Repeat the winning cold build in
   another fresh scope to confirm headroom. Record the smallest effective
   finite memory cap minus the highest peak in that scope, plus swap use.
   Require positive headroom and no new OOM kills on both cold trials.
   Never prune shared caches.
4. Keep a builder-only reduction if measured peaks fall and the controls
   pass. If even one job exceeds capacity, test the same inputs with
   only isolated builder memory varied. Document a sufficient measured
   prerequisite and its margin only with evidence. A raised bound requires
   an earlier failing CI check and a below-bound negative control. Keep
   uncertainty open if telemetry or reproducibility is missing. Preserve
   pinned bases, SQLx offline, locked release, model integrity and runtime.

Run each build command separately with a fresh tag. Use `check_knowledge_image`
for cold and ordinary warm runs. For the forced warm comparison use the
second pair on the same builder, probing only a successful build. Inspect
each image and save its ID and JSON before removing its unique tag with
`docker image rm "$check_knowledge_image"`. On failure check for a created
tag and remove only owned resources. Retire the isolated builder last.

```bash
source scripts/check-support.sh
export BUILDKIT_PROGRESS=plain
knowledge_tag() {
  check_knowledge_image="openbot-check-knowledge:fs02-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
}
knowledge_tag
check_knowledge_image
```

```bash
knowledge_tag
docker build --no-cache --tag "$check_knowledge_image" .
python3 scripts/check-knowledge-image.py --image "$check_knowledge_image"
```

Require successful cold, forced warm and unchanged gate runs. The
[image probe](../../scripts/check-knowledge-image.py#L49) must confirm a
non-root user, root-owned non-writable model, licenses, offline read-only
2,048 MiB container matching Fly, peak RSS at most 1,536 MiB, model identity,
384 dimensions, normalization, token and batch limits, multilingual and
exact retrieval, and bounded corpus. Both missing and tampered mounts must
fail at artifact validation before DB access in `model-check` and startup.

## FS03 · Stack budget and learning queue progress

At 2,048 KiB the library suite passed 6,415 tests, failed one and ignored 45.
The [20-second wait](../../src/adapters/persistence/workflow/learning_fold_tests.rs#L736)
saw `running` instead of `waiting`. There was no stack overflow. An exact
replay passed 1/1. `FoldFixture::new` already owns a migrated database.
The [three joined drivers](../../src/adapters/persistence/workflow/learning_e2e_tests.rs#L2457)
each watch one run but their [workers](../../src/application/workflow/worker.rs#L88)
poll across runs. Production [starts workers](../../src/infra/workflow.rs#L588)
with shared shutdown. Dropping a worker can interrupt a committed claim.

1. List and replay the existing exact test. Compare with default parallel
   library load at the same stack budget. Capture a monotonic timeline by
   worker, watched run, actual job/run, step, generation, lease expiry,
   cancellation, wakeup, progress and transaction outcome. Include pool
   waits, blockers, worker errors and CPU pressure at the deadline. Keep
   payloads out of traces. Distinguish slow starts and lock waits from
   dropped work or failed retry.
2. Proposed competing-worker regression in the same module, selected by
   `learning_e2e_concurrent_pass_worker_progress`. Use barriers at observable
   claim and watcher transitions to exercise this hypothesis through the
   real worker and PostgreSQL. Do not sleep out the deadline.

```text
A watches copied gather, B watches copied apply, C watches managed pass
A claims a managed step and commits its lease
another worker finishes copied gather before A completes the managed step
release the watcher, then release the step and observe ownership and progress
```

   Prove cancellation actually strands the same generation past the
   unchanged deadline (fixture lease 30 s), or demonstrate the other
   observed cause. Control by allowing completion before cancellation.
   A forced pause lasting the timeout proves nothing.
3. If proven, group the three workers for the concurrent phase in the
   fixture. Observe all target states concurrently, stop and join workers
   together after all three settle, and cancel and drain on error. Keep
   single-run callers and production shutdown intact. If progress fails
   independently in the worker, fix only the demonstrated owner and cover
   expiry, stale completion and retry with competing claimants. Preserve
   [claim resolution](../../src/adapters/persistence/workflow/lease.rs#L27)
   by generation and [run_step](../../src/adapters/persistence/workflow/learning_steps/mod.rs#L67)
   as the bounded gather/apply transaction. Keep registered binding,
   version and authority checks, company → run/execution/job fence →
   department → ordered pending signals with `SKIP LOCKED` in
   [gather](../../src/adapters/persistence/workflow/learning_steps/gather.rs#L34),
   receipt replay, lease checks and rollback. No serialization or limit increases.
4. Require both copies failed, only the registered pass claimed the signal,
   one model turn, managed `waiting` with that dismissal, approval applied,
   run succeeded and signal dismissed. Both stale and wrong-version runs
   must fail without gather output. Run the exact case, the added schedule
   by its listed full name, affected fixture callers and the complete budget.
   If lease code changes include the existing lease budget.

```bash
case_name=adapters::persistence::workflow::tests::message_tests::learning_e2e_tests::learning_e2e_only_registered_pass_can_claim_the_department_queue
focused_db cargo test --locked --offline --lib "$case_name" -- --exact --list
focused_db scripts/stack-budget.sh --offline "$case_name" -- --exact
focused_db scripts/stack-budget.sh --offline -- learning_e2e_tests:: learning_fold_tests::
focused_db scripts/stack-budget.sh --offline
```

## FS04 · Departments directory search in native markup

Native protocols passed 67/68. The [directory test](../../scripts/tests/departments-browser.mjs#L235)
typed `Sup` but saw `q=null` after five seconds. Fresh producers passed 2/2,
the exact case 1/1 and Departments 32/32 on replay. Keep the Node 24 result
separate from the older Node 26 WebGL issue.

1. Regenerate the [normal](../../src/adapters/http/routes/department_workspace_tests.rs#L947)
   and [live](../../src/adapters/persistence/workflow/department_workspace_live_tests.rs#L392)
   exports together. Record both manifests and IDs, Support URL mapping,
   exported `app.js` hash, served htmx 2.0.4, CSP and browser versions.
   Use the real [directory form](../../src/adapters/http/pages/department_workspace/directory.rs#L33)
   in the workspace. Compare isolated and concurrent browser runs.
2. Trace page load and mount, active element, input values and timestamps,
   form connection, [250 ms debounce](../../src/adapters/http/pages/department_workspace/workspace.js#L320),
   `requestSubmit`, htmx `beforeRequest`, serialized form and actual URL,
   server `state.reads`, fixture lookup and status, `beforeOnLoad` owner,
   generation, company and target, morph, `pushState` and subsequent URLs.
   Capture console, page errors and aborts. Identify the first divergence
   between the last input and history. Visibility alone cannot prove readiness.
3. Proposed regression in the same Node suite, selected with
   `--test-name-pattern='^department_workspace_directory_search_ordering$'`.
   Use `page.clock`, `state.hold`
   and `state.pending` to replay the observed ordering. For example, hold
   a valid prior refresh, type `Sup` with the real control, release around
   debounce expiry and compare with release before typing. Verify the
   request was pending and the response delivered or aborted as intended.
   If a gap between keys matters, inspect the intermediate query and
   whether its exported page exists. A synthetic fixture 404 alone cannot
   establish a production race. Reproduce the lost query with real input,
   then verify the same ordering and its control both succeed after repair.
4. Fix a proven fixture mapping or synchronize on actual controller readiness
   only if the harness owns the fault. For a proven page defect fix the
   affected lifecycle in `workspace.js`. Preserve generation and company
   checks, cleanup after navigation, refusal on revocation and retry after
   transient failures. Keep the real-time case, five-second assertion,
   focus, value, `q=Sup`, one row, `zzz` empty state, clear, sort, disjoint
   paging and back/forward. Verify no page errors, one poll timer, poll
   during debounce and stale responses with and without abort. No synthetic
   history writes, blind retries, sleeps or broader timeouts.

```bash
dept_dir=$(mktemp -d "${TMPDIR:?}/departments.XXXXXX")
export DEPARTMENT_BROWSER_FIXTURES="$dept_dir"
focused_db cargo test --locked --offline --lib department_workspace_export_browser_fixtures -- --ignored --list
focused_db cargo test --locked --offline --lib department_workspace_export_browser_fixtures -- --ignored
node --test --test-name-pattern='^department_workspace_directory_search_sort_paging_and_history$' scripts/tests/departments-browser.mjs
node --test scripts/tests/departments-browser.mjs
```

Require both distinct producers, one exact pass and all Departments cases
including the proposed regression. Discard the owned export after diagnostics
and unset `DEPARTMENT_BROWSER_FIXTURES`. For representative concurrency use
the [complete native group](../../scripts/check.sh#L192) during integration.
Its other pages also need exports from the ordinary suite. A two-producer
directory alone cannot drive that group. If full load is needed earlier,
replay only the runner's fixture exports (lines 57–76 with a fresh physical
`check_work`), ordinary isolated tests, `check_browser_fixtures` and the
exact 16-file `node --test` invocation on a newly migrated DB. Keep that
one database and export tree through all producers, then clean them up.

## Final verification

After each change run its focused checks and applicable [repository gates](../../AGENTS.md).
Use `npm run build:css` after UI edits and verify generated CSS. For Rust
run `cargo fmt --all -- --check`, `cargo check --locked --offline --all-targets`
and `cargo clippy --locked --offline --all-targets -- -D warnings`.
Use `focused_db cargo test --locked --offline --test source_modules` for new
or moved Rust files and `focused_db scripts/lease-budget.sh --offline` for
lease changes. Reconcile SQLx metadata against a migrated disposable database
if queries change. Retain all boundary checks.

After integration repeat the preflight with the maintenance URLs, no focused
exports, no stack or missing-DB override and no concurrent sessions. Record
revision, status and input hashes before and after the unmodified runner.
Check the runner inventory, formatting, offline compilation, migrations,
SQLx, database tests, ignored producers, browsers, budgets and images. Save
the full log privately with `FS_LOG` set to a new file outside the checkout.
Run once without fail-fast, preserving the actual exit even when red.

```bash
git diff HEAD --check
python3 -B scripts/tests/check-runner.py
(umask 077; set -C; ./scripts/check.sh >"${FS_LOG:?}" 2>&1)
full_status=$?
printf 'Full runner exit=%s\n' "$full_status"
```

- **Scoped acceptance** requires positive focused and integrated evidence
  for FS01 through FS04 on the same candidate, including confirmed schedule
  regressions, all browser producers and native protocols. Reconcile against
  14 ignored producers and 68 native cases plus reviewed additions. Missing
  originals, unresolved timing, unmeasured builds or blocked controls keep
  scope open even if a later run is green.
- **Full acceptance** requires exit 0 and every gate passing. Compare the
  summary with the original 45 gates, account for inventory drift, report
  failures, blocked prerequisites and unreached subchecks separately. Map
  each failure to a batch, the unchanged `Doop runner boundaries` or
  `Managed Doop service and private integration` backlog items, or another
  cause with evidence. Even only backlog failures keep the suite red.
  Record Linux-only isolation coverage separately from macOS results.
