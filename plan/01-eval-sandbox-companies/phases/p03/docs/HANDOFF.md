# ESC p03 handoff · paused 29 December 2026

No backward compatibility. We will reset the database when needed.

**Stopped at the user’s request after the active runs finished.** P01 and p02 are accepted in phase. P03 remains open. Its implementation is local, with no independent implementation verdict. Do not start new work until the user resumes. The previous authorization covers p01 through p03 in order, then a handoff. No p04/p05 implementation, deployment, external messages, shared reset or additional commit or push.

**Final status at 12:31 CET** — 33 of 49 repository gates passed. The two library runs reported [50 distinct failing cases](logs/ESC-P03-I40-stock-failure-ids.txt), with 10 in common. The corrected Linux runner built and listed both reference tests. Measurement and the Astra 6.3 implementation review remain pending. See [the final author record](TASK.md#final-author-a-handoff-after-the-active-runs-ended).

## Resume here

1. Reconcile [I40](logs/ESC-P03-I40-source.snapshot.txt), [coordination r23](logs/coordination-r23.txt) and the [stop record](TASK.md#stop-after-active-verification). Preserve the whole worktree. Check that the old session has ended before transferring coordination authority. Follow `implement-astra-reviewed-2-3` for context recovery, roles, notices and review. Use the same workers in the same live session. A new root must establish its own workers and record the authority transfer before assigning work.
2. Run the two pending [03C](../../../03-full-company-cloning-and-stubs.md) reference tests with the preserved optimized runner in a quiet window. The previous complete comparison used an earlier company-agent creation path. Resolve the choice in [company evals](../../../../02-company-evals/README.md) only after valid corrected evidence. Preserve all earlier runs.
3. Reconcile every outstanding gate and failed case below against its original assertion. Reproduce relevant failures through their actual entry points. Fix affected defects, verify the affected paths and rerun wider checks where warranted. Keep unrelated failures separate and demonstrate why. Keep the approved limits. Recheck coordination before contract changes, review and acceptance.
4. Freeze the resulting artifact including deliverable documentation. Finish the criterion map, caller impact and evidence in [TASK](TASK.md). Validate the evidence manifest using the skill scripts. Request **ESC-P03-B1-R1** on the entire batch from the independent Astra 6.3 reviewer. Recheck grouped corrections and verify the digest after an explicit pass. Only then can p03 be accepted. Stop at p03.

## What is in the tree

The p03 changes cover full-company setup cloning, scoped stand-ins, inert connection stubs, fidelity and omission reporting, clone-only setup, frozen snapshots, attempt installation and teardown, concurrency and cost measurements. I39 brought the company-agent creation flows back through their common owner, moved injection to the canonical ingress owner, addressed test cleanup and exact schema and audit assertions, and implemented D14 ordinary export. I40 corrected the required `scheduled_for` input in one test fixture.

- [I39 focused group](logs/ESC-P03-I39-native-focused.txt) passed 79 of 80. The failing rich export test stopped in fixture setup. [I40 replay](logs/ESC-P03-I40-blueprint-projection-fixture-replay.txt) passed all three, including the rich export and empty preview. The [30 owner cases](logs/ESC-P03-I39-company-agent-owner-replay.txt), [37 reconciliation cases](logs/ESC-P03-I39-reconciliation-replays.txt), [two 2 MiB replays](logs/ESC-P03-I39-stack-only-replays.txt) and [eight source module tests](logs/ESC-P03-I39-source-modules.txt) passed. Selections overlap.
- Earlier [I38 aggregate](logs/ESC-P03-final-full-check.txt) and [59-failure index](logs/ESC-P03-I38-database-failure-index.txt) are historical. The [I40 aggregate](logs/ESC-P03-I40-full-check.txt) is the latest full run.

### Final run before pause

The [I40 full check](logs/ESC-P03-I40-full-check.txt) finished 29 December at 12:31 CET with [exit 1](logs/ESC-P03-I40-full-check-exit.txt). **33 of 49 gates passed, 16 failed.** The [exact failure IDs](logs/ESC-P03-I40-stock-failure-ids.txt) cover both runs. Treat them as unresolved until verified. No follow-up replays were started after the stop request.

| Check | Result |
| --- | --- |
| Regular database group | 6,520 passed, 32 failed, 51 ignored |
| Stock 2 MiB stack group | 6,524 passed, 28 failed, 51 ignored. Ordinary failures, no stack overflow |
| Browser | 14/14 fixture producers and 69/69 protocols passed |
| Budgets | Lease 147/147 and Blueprint hold 9/9 passed |
| Native reference | Passed at 1,035 writes and 4,564 top-level application statements per install |
| Build and boundaries | Formatting, offline compilation, Clippy, migration, SQLx metadata, test compilation, transport, egress, workflows and integrations passed |

The two test groups overlap. Investigate invite authority, Gmail, reconciliation bounds, Cloudroom, Doop, MCP, Blueprint, learning and request ceiling failures using the list above. Earlier baselines and replays are in TASK. Do not infer the cause of an I40 failure from an older result.

The other 14 failures were the local plugin, Doop boundaries, retained workflow evidence, three production image gates, five memory gates, two attribution gates and managed Doop. The [pinned plugin replay](logs/ESC-P03-I40-plugin-pinned-abi-replay.txt) and [standalone Doop checks](logs/ESC-P03-I40-doop-runner-boundaries-standalone.txt) passed separately. The aggregate still recorded the checkout ABI mismatch, process visibility restrictions, inherited 11A evidence mismatch, unavailable Docker, guarded dependency downloads and service environment failures including SQLx macro loading. See the [stop record](TASK.md#stop-after-active-verification) for details. Retain the [Trail check](logs/ESC-P03-I39-trail-check.txt) and [baseline comparison](logs/ESC-P03-I39-trail-check-resume-base.txt) for disposition before a future commit.

## Artifact and review scope

- Worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` on `01eval-handoff`. The last authorized push is `5218e65e891b78accbf76a320b0f30a5228b238d`. HEAD and the local origin tracking ref agree. All changes since that checkpoint, including this handoff, remain local.
- Phase start and review base `10898718dcbe001edb5068faa6d5cd0078f10b57`. Inspect the committed changes since this base **and** the tracked and untracked worktree delta. Distinguish the [starting files](logs/ESC-P03-start.snapshot.txt) and accepted [p01 R2](../../p01/docs/REVIEW.md#esc-p01-b1-r2) `0506cc9fef1a646cb377bb5405ed9758f5455baa7813410f1e71eb1b85534f82` and [p02 R3](../../p02/docs/REVIEW.md#esc-p02-b1-r3) `7c71867a33654d7c137eea8d0ec7d7fdb4161f6f2959a8f12d4c1ad6e67a152e`. A copy of the p02 inputs is in `$T/<p02 digest>`.
- I40 source digest `50fd412f08854adeaa27bbd32f2cbfec1ddd5e4b4935cb94b4b70080202a019a`. Reproduce from the worktree root with the same four exact exclusions. The digest includes HEAD. Do not compare it across commits without checking file content.

```bash
P=plan/01-eval-sandbox-companies
D="$P/phases/p03/docs"
S="$PWD/.agents/skills/implement-astra-reviewed-2-3"
T=/tmp/esc-p02-1227.7JHoCicq
cmp "$P/COORDINATION.md" "$D/logs/coordination-r23.txt"
PATH="$T:$PATH" bash "$S/scripts/snapshot.sh" "$P/phases/p01/docs" "$P/phases/p02/docs" "$D" "$P/COORDINATION.md" | cmp - "$D/logs/ESC-P03-I40-source.snapshot.txt"
```

[Plan](../../../README.md), [03A–C](../../../03-full-company-cloning-and-stubs.md), [05 verification](../../../05-integration-and-verification.md), [archived portability dependency](../../../../.archive/blueprint-integration-portability/README.md) and [authority](../../../COORDINATION.md) govern. Authority is `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/01-eval-sandbox-companies/COORDINATION.md`, writer this root. R23 has ESC-C001/002 r2, C003/004/005 r1, C006 r1 for future p04, C007 r3 for p03 and future p05, C008 r1 for p03 and future p04/p05. Preserve the [C007 decision](logs/ESC-P03-B1-D13.txt) and [C008 acknowledgement](TASK.md#esc-c008-r1-acknowledgement).

[REVIEW](REVIEW.md), [notes](agent-review-notes.md) and [findings](agent-review-findings.md) contain AR1–AR14. Approved revisions include D2 paired timing, D3 final reply, D5 operators, D7 workflow history, D9 skill history, D11 and D13 admission and settlement, and [D14 ordinary export](logs/ESC-P03-B1-D14.txt). F1–F11 were resolved at design review. R1 still needs to verify the code and execution evidence.

- Root `01a2b250-eb16-7280-921a-ab9585b3f4ce` ran gpt-6.3-astra/high for coordination, resources and handoff.
- Author `/root/author` `01a2b25a-89af-7063-9df7-8c7878ad1934` ran gpt-6.2-sol/xhigh for decisions, code, tests, corrections and TASK.
- Reviewer `/root/reviewer` `01a2b252-5bc6-7563-8dbb-efd4ceb17293` ran gpt-6.3-astra/high in an independent context, as requested. Keep Astra 6.3 for review. The host compaction threshold was not confirmed.

## Linux evidence and fixtures

[Original I38 comparison](logs/ESC-P03-I38-linux-comparison-timing.txt) completed 32 solo and 32 eight-wide pairs at 1.163 s and 3.943 s paired p95 after an [incomplete run](logs/ESC-P03-I38-linux-reference-timing.txt). That result points to one company per subject and repeat. [D2](logs/ESC-P03-B1-D2.txt) requires the greater of the two complete paired p95 values, with one company per attempt only at or below two seconds in both modes. Keep the state-writing exceptions and original deadlines. The corrected path still needs its own measurements.

The [I39 optimized build](logs/ESC-P03-I39-linux-release-discovery.txt) finished and listed both ignored tests. **Neither test ran on this binary.** Retained guest path `target/esc-p03-I39-linux-reference-runner`, SHA-256 `77cdcf072ddb673c30e44e9d5ec4be1b9878894ec285a1ed4ba590723656831b`. Extra build swap disabled. Guest database pg03c stopped and guests linux03, p03 and db2 stopped. Only linux03 is needed for the next measurement.

[Linux environment](logs/ESC-P03-I39-linux-environment.txt) is an isolated Ubuntu ARM64 guest on the Mac with four virtual CPUs, 6 GiB RAM and the CI PostgreSQL 18.6 Debian image on guest loopback. [Round14 migration](logs/ESC-P03-I39-round14-linux-migration.txt) is installed on `open_bots_esc_p03_round14`. The migration tunnel is closed. No host mounts or hosted CI job. The [2,874-input comparison](logs/ESC-P03-I40-linux-input-equivalence.txt) confirms I40 differs from I39 only in the corrected native test fixture. Production and cost code match.

On an authorized resume, first check that the private directory still exists. These paths are temporary. If absent, rebuild from the recorded inputs and reproduce the migrated fixture. From the same worktree root with the variables above, bring up only the isolated guest, verify the expected runner and inputs, then use the existing guarded helpers. Do not start a second copy if already running.

```bash
(
  set -eu
  cd "$T/ci-db"
  export HOME="$PWD/home" LIMA_HOME="$PWD/l" XDG_CACHE_HOME="$PWD/c"
  export PATH="$PWD/bin:/usr/bin:/bin:/usr/sbin:/sbin"
  unset SSH_AUTH_SOCK
  limactl start --tty=false linux03
  limactl shell linux03 -- sudo -n swapon /home/mac03.guest/p03/swap
  limactl shell linux03 -- sudo -n nerdctl start pg03c
)
runner=target/esc-p03-I39-linux-reference-runner
"$T/ci-db/linux/guest-shell" sha256sum "$runner" input.sha256
bash "$T/p03-I39-linux-verify.sh" "$runner" counters
bash "$T/p03-I39-linux-reference-timing-window.sh" "$runner"
```

Check for competing work before timing. The window helper refers to the previous native process IDs, so inspect current processes separately. Keep every attempt’s logs. Afterward use the same private Lima environment for `limactl shell linux03 -- sudo -n nerdctl stop pg03c` and `limactl stop linux03`.

Native PostgreSQL 18.7 clusters in `$T/data` (63996, C locale) and `$T/native-unicode/data` (65354, en_US.UTF-8) are stopped. Use the Unicode cluster for the final native gates. [Private pgvector 0.8.7 server](logs/ESC-P03-private-memory-postgres.txt) is in `$T/pg-vector/root/Cellar/postgresql@18/18.7/bin`. See `$T/p03-I40-full-gates-unicode.sh`, the private `build-env` and guarded `db-run` wrappers. Scope and redact credentials. Avoid shared databases. Preserve these stopped fixtures for continuation.

[Earlier checkpoints](HANDOFF-history.md) are historical. See [TASK](TASK.md) for all commands, dispositions and test-to-requirement mappings.
