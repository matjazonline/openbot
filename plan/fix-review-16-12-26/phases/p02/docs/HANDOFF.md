# Phases 02–05 implementation and verification

> **No backward compatibility.** Reset the database when a schema or payload change requires it.

## State on 20 December 2026

Commit `1665c97a` contains Phase 01 and Phase 02 batch 1. The follow-up
implementation includes the rest of Phase 02, Phases 03–05, their fixtures
and evidence, and the Trail learnings.
The [Phase 02](../../../fix-02-levels-folds-and-skills.md#results),
[Phase 03](../../../fix-03-learning-ui-and-copy.md#results),
[Phase 04](../../../fix-04-blueprint-and-retention-seams.md#results), and
[Phase 05](../../../fix-05-mcp-idempotency-key.md#results) results record the production
replays, focused tests and evidence gaps. The original snapshots and review assignments
remain historical.

## Scoped completion

All five implementation phases are complete on `origin/todo_fix-review-12-12-26`.
Commit `873c09e9` includes the implementation, tests, and restored R1 mutation log.
The verification basis includes 6,201 stock-stack library passes, 62 Chromium
passes, Clippy, fresh migrations, and the lease and Blueprint hold checks.
The user excluded archived evidence, Attribution, Doop, and Linux-only checks
from the remaining work. Their available results are recorded below from the
earlier gate. These exclusions apply to this follow-up.

## Combined verification

The Phase 02 gate reported 6,177 passes, four failures and 41 ignored in the database
suite, then 6,178 passes, three failures and 41 ignored at stock stack size. The
stock-stack run reported no overflow. The two failed authentication cases passed on
`en_US.UTF-8`. The managed-pass timeout passed in isolation. Phase 03 corrected the
room-history and lazy desk-request assertions. Lease and Blueprint hold budgets passed.

The final invocation is `cargo fmt --all --check` followed by `./scripts/check.sh`
from this checkout. It uses a task-owned UTF-8 PostgreSQL instance, pinned Node 24,
Python 3.13, Chrome, and Buildx. The clean Doop child process needs access to a Docker
daemon and a Docker-shared temporary directory. The final environment uses a scoped
Docker launcher and temporary directory under the shared home mount. The pinned
Garage fixture started and stopped in that environment.

The primary focused log is `/tmp/openbot-fr16-primary-focused.log`. The final gate
log is `/tmp/openbot-fr16-final-gate.log`. The combined runner exited 1. The
focused corrections and environment rechecks below record which failures cleared.

The primary focused run passed 128 cases. Eight of those passed again at the
stock 2 MiB stack size. The complete gate passed offline compilation, fresh
migration, the SQLx metadata check and the all-target test build. Its first
Clippy invocation flagged a redundant Blueprint borrow and misplaced doc
comments. After correction, `cargo fmt --all --check`, `git diff HEAD --check`
and `cargo clippy --locked --all-targets -- -D warnings` passed. The isolated
Clippy log is `/tmp/openbot-fr16-final-clippy-recheck.log`.

The first database sweep reported 6,197 passes, four failures and 41 ignored in
3,245 seconds. All four failed fixtures passed after correction at the stock
2 MiB stack size. The retention fixture now calls the storage service. The
foreign-parent fixture verifies the composite foreign key in isolation. The
Learning fixtures use a department-local skill consumer and a pre-provisioned
shared analyst. The full stock-stack sweep then passed on the corrected sources
with 6,201 passes, zero failures and 41 ignored in 3,803 seconds.

All 13 browser fixture producers and all 62 Chromium cases passed. The separate
`cargo test --locked --offline --test source_modules` run passed eight tests.
The lease budget passed 139 tests and the Blueprint hold budget passed five.
The final `cargo test --locked --offline --bin open_bots` replay passed all six
binary tests under the network guard. Clippy passed again on the final sources
with `cargo clippy --locked --all-targets -- -D warnings`. Its final log is
`/tmp/openbot-fr16-final-clippy-current.log`.

The extracted Memory service passed 178 tests with two ignored. Backup and
restore passed, and the standalone journey completed 13 steps using the
stand-in provider. The live OpenBot–Memory integration passed all seven tests.
The Memory image also passed its non-root, offline startup and RSS checks.
The first Knowledge image build exhausted the 8 GiB Docker VM during release
compilation. The same image check passed on a task-owned 16 GiB build VM
using the original Dockerfile and probe. The image ran as `mailagents` and
used approximately 1,453 MiB RSS against the 1,536 MiB budget inside the
2,048 MiB container. Both invalid-model startup probes passed.
The retry log is `/tmp/openbot-fr16-final-knowledge-recheck.log`.

The first extracted Attribution run reached the contract checks with 225
Rust tests passed and four ignored. The contract check needed the verification
dependencies from CI. The complete isolated rerun passed with the hash-pinned
Python requirements and the pinned Playwright package. It included 21
contract tests and all four standalone Chromium journeys. The Attribution
image smoke test passed. The OpenBot SSO browser test still failed its
independent secure-cookie assertion, which reproduced on an older binary with
Python 3.13 and the UTF-8 database. The recheck log is
`/tmp/openbot-fr16-final-attribution-recheck-v2.log`. The pinned Playwright
install pruned three cached browser artifacts used by the root package. The
root package's Chromium, headless shell and FFmpeg artifacts were restored.

The managed Doop service passed 2,711 tests with 17 skipped, including its
private media and PDF suites. Its image built and acceptance reached the
live disk workflow case. That case failed when the editor reached a terminal
state before a pending write approval. The same assertion reproduced on the
final binary and the `1665c97a` baseline against the same Doop image, using
separately migrated databases. The acceptance runner stopped before the
live bucket workflow case.

The original retained-evidence check failed because R1 and R2 referenced
the same mutation log. The R1 bytes were recovered from the section before
R2's appended results. R1 now points to its own file with its original
checksum. R2 retains its original file and checksum. Both mutation-log
checksums were verified.

The focused validation of the three archived Phase 11 batch 1 manifests then
failed on `logs/11A-P02-clippy.txt`. A digest comparison confirmed that the
retained Clippy log matches R3. R1 and R2 both reference that path with
different recorded checksums. Look for each round's original output and
verify its recorded checksum before relocating its manifest reference. The
Clippy log and its manifest references are preserved. The aggregate command
`python3 scripts/check-workflow-evidence.py --available-manifests` was stopped
at the user's request. The archive gate remains open.

On resume, the focused validator confirmed failures for R1 and R2 and a pass
for R3. A digest audit of 4,068 files referenced by 335 manifests found only
those two mismatches. The original worktree is absent. Local Git history,
including unreachable blobs, and the original session's saved files had
neither Clippy artifact. The session records show both Clippy invocations
wrote to the same path and retain excerpts, including diagnostics and exit
statuses, without the complete original bytes. The repair needs the original
R1 and R2 files. Their expected SHA-256 values are
`ad1531af80cea3735c04fa95427326b49e280115ee3427aa9ea09a2f20fdec84` and
`246a3da61b50de10c76b46387b9e6a1db1d6899ab6bf541a5b00846165bb2377`,
respectively.

Trail's check stopped at its 400 KB diff cap. It reported three wording overlaps
in the rig documentation, the init migration and the child writer. The rig
copy describes stable rerun keys, the wait index is unrelated to direct run
thread rules, and child coordinate allocation keeps the existing authorization.

Both task-owned PostgreSQL instances and the 16 GiB retry VM were stopped
after their dependent checks.

## State on 17 December 2026

Work in `/Users/mac02/orca/workspaces/openbot/review-code`, branch `review-code`, HEAD
`704ade705df89cd436e99c8271735bac635ea61a`. The implementation is **uncommitted**.
Keep the working tree, including untracked phase records and learnings. Starting from HEAD
alone loses the fixes. Check `git status --short --branch` and `git diff --stat` on resume.
The user retired the previous review workflow. Continue directly with [the plan](../../../README.md)
and [coordination r2](../../../COORDINATION.md). The old assignments in [TASK](TASK.md) and
review logs are historical. The phase notes target a Sol 6.2/medium implementer.

| Scope | Last verified state |
| --- | --- |
| 01 | [R3 accepted](../../p01/docs/REVIEW.md). Managed-pass authority, input trust, levels and reviewer eligibility are in the tree. The [p01 export](../../p01/docs/logs/FR16-P01-B1-R3.artifact.patch) is for isolated historical replays. Five pre-fix scripted paths went unexercised. |
| 02 batch 1 | [R3 accepted](REVIEW.md). Keep revision access checks, exclusive fold targets, frozen pins, bounded history, restore, publication and copy checks. The [318-test run](logs/p02-b1-resume-focused-v2.txt), [browser cases](logs/p02-b1-browser.txt) and [four final corrections](logs/p02-b1-r2-corrections-focused.txt) cover different points in the change. See [TASK](TASK.md) for missing historical level-six and parent-layer evidence and review-card coverage limits. |
| 02 batch 2 | [Design r2](logs/FR16-P02-B2-G2.decision.txt) settled F01–F06 **in design only**. Read the six r2 paragraphs at the end first. They supersede the earlier proposal in that file, especially the suggestion to put statistics in gather. Implementation and current-code tests are open. |

Before the plan edits the tree matched the [B1 snapshot](logs/FR16-P02-B1-R3.snapshot.txt)
`ff26877aa281854189af49fff8125498f30f69466ffffdb29df4d6dabc441157`, excluding
`plan/fix-review-16-12-26/phases/p02/docs`. The plan files themselves contribute to that
digest. Use it as a historical checkpoint.

## Historical restart instructions (17 December 2026)

1. Recover the two pre-fix cases. The [original run](logs/p02-b2-baseline-cases.txt) compiled,
   then stopped reporting during the large gather test. Neither test has a recorded verdict.
   Locate the detached **p01** checkout via [the saved path](logs/p02-b1-baseline-worktree-path.txt)
   and `git worktree list`. Check for both [fixture functions](logs/p02-b2-baseline-cases.rs.txt)
   in `src/adapters/persistence/workflow/learning_e2e_tests.rs`. If the temporary checkout is
   gone, use a fresh detached checkout at the HEAD above, apply the p01 export there and
   append those functions once. Keep these assertions about broken behavior out of the main tree.
2. In that checkout point `TEST_DATABASE_URL` at the local
   `openbot_fr16_p02_author_baseline_replay` database. Run these separately so either can
   finish independently. Save fresh output and exit status alongside the original log.

   ```sh
   CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked --offline --lib p02_b2_baseline_inherited_pressure -- --nocapture --test-threads=1
   CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked --offline --lib p02_b2_baseline_gather_exceeds -- --nocapture --test-threads=1
   ```

   Expect three analyst calls for three quiet passes and a gather over 524,288 bytes followed
   by a failed managed pass. Confirm the failure reason. If setup, claim release or scripted
   model teardown stalls, isolate that step and rerun before counting a reproduction.
3. Return to `review-code`. Use the local `openbot_fr16_p02_author` test base for corrected
   cases and a fresh owned database for the changed init migration. Tests truncate tables.
   Keep the shared database and other workers' databases out of these commands. Serialize
   builds if reusing the same Cargo target. Follow [02](../../../fix-02-levels-folds-and-skills.md#implementation-notes-for-the-remaining-batch)
   for implementation order, proof cases and the lock measurements.
4. Record the command, database, decisive assertions, failures and remaining gaps in each
   phase's Results section. Continue with [03](../../../fix-03-learning-ui-and-copy.md),
   [04](../../../fix-04-blueprint-and-retention-seams.md), then
   [05](../../../fix-05-mcp-idempotency-key.md). All three and the combined verification
   remain open. Run `cargo fmt --check` and `./scripts/check.sh` after integration when the
   machine is free of other suites. A commit requires explicit user confirmation.
