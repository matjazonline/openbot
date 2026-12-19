# Resume at Phase 02, batch 2

> **No backward compatibility.** Reset the database when a schema or payload change requires it.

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

## First session back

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
