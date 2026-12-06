# Phase p05 review record (`plan/building-3d/05-review-fixes.md`)

- **Workflow:** `implement-opus-reviewed-2_4`.
- **Phase and worktree:** `p05`, `/Users/mac02/orca/workspaces/openbot/plan08_ph1` (branch `plan08_ph1`).
- **Records:**
  - task: [TASK.md](TASK.md)
  - review-round notes: [agent-review-notes.md](agent-review-notes.md)
  - findings: [agent-review-findings.md](agent-review-findings.md)
- **Reviewer (B):** Opus 5.5 / xhigh, fresh context. The user authorized this substitute for Fable / medium under `B3D-G04/r2`.

## Rounds

| Round | Stage | Input identity | Outcome | Findings |
| --- | --- | --- | --- | --- |
| [B3D-P05-G1-R1](agent-review-notes.md#b3d-p05-g1-r1--architecture-gate-b3d-p05-g1-decision-revision-r1) | Architecture gate `B3D-P05-G1`, decision revision r1 (D1.1–D1.7, D2.1–D2.4, D3.1–D3.4) | Decision text `logs/B3D-P05-G1-r1.decisions.md` (sha256 `9b13d1d7…`). HEAD `afdbc381…`. Artifact `c699a50b…` (exclusions as in TASK.md). Coordination rev 7 (`logs/coordination-rev7.md`, sha256 `eecf5b13…`). | **Changes required**: 3 Medium and 4 Low actionable findings, plus 2 optional suggestions | F1 (Medium), F2 (Medium), F3 (Medium), F4 (Low), F5 (Low), F6 (Low), F7 (Low); optional S1, S2 |
| [B3D-P05-G1-R2](agent-review-notes.md#b3d-p05-g1-r2--correction-recheck-of-architecture-gate-b3d-p05-g1-decision-revision-r2) | Correction recheck of `B3D-P05-G1`, decision revision **r2** (D1.1–D1.7, D2.1–D2.5, D3.1–D3.4) | Decision text `logs/B3D-P05-G1-r2.decisions.md` (sha256 `bfe34c38…`). HEAD `afdbc381…`. Artifact `c699a50b…`, unchanged. Coordination rev 7 (`eecf5b13…`). | **Changes required (Low only)**: R1-F1…F7 fixed, R1-S1/S2 adopted; 1 new Low verification finding and 1 optional suggestion | R2-F1 (Low); optional R2-S1 |
| [B3D-P05-G1-R3](agent-review-notes.md#b3d-p05-g1-r3--correction-recheck-of-architecture-gate-b3d-p05-g1-decision-revision-r3) | Correction recheck of `B3D-P05-G1`, decision revision **r3** (changed: D1.1, D2.2, D2.4, D2.5; the mapping; Contract impact) | Decision text `logs/B3D-P05-G1-r3.decisions.md` (sha256 `35aca845…`). HEAD `afdbc381…`. Artifact `c699a50b…`, unchanged. Coordination rev 7 (`eecf5b13…`). | **Changes required (Low only)**: R2-F1 fixed (K-2 placement split out), R2-S1 adopted; 2 new Low findings and 1 optional suggestion | R3-F1 (Low), R3-F2 (Low); optional R3-S1 |
| [B3D-P05-G1-R4](agent-review-notes.md#b3d-p05-g1-r4--correction-recheck-of-architecture-gate-b3d-p05-g1-decision-revision-r4) | Correction recheck of `B3D-P05-G1`, decision revision **r4** (changed: D2.2's live same-floor page branch; mapping rows B-j and K-2) | Decision text `logs/B3D-P05-G1-r4.decisions.md` (sha256 `1c968bce…`). HEAD `afdbc381…`. Artifact `c699a50b…`, unchanged. Coordination rev 7 (`eecf5b13…`). | **PASS for r4.** R3-F1 and R3-F2 fixed; R3-S1 declined with an accepted reason; no actionable findings remain | Optional R4-S1 only |
| [B3D-P05-B1-R1](agent-review-notes.md#b3d-p05-b1-r1--batch-review-of-b1-05a--05b--05c--05d) | Batch review of B1 (05A, 05B, 05C, 05D records and docs) against the plan and gate r4 | Artifact `6bb990ad…` (supersedes `bae0f1dc…`; delta: two `.trail/learnings` notes). HEAD `afdbc381…`. Six exclusions. Coordination rev 7 (`eecf5b13…`, equals the pin). Evidence manifest valid against `6bb990ad…` (8 PASS). | **Changes required (Low only)**: no production correctness, concurrency or authorization defect; 3 Low verification/rule findings, plus 2 optional suggestions. R4-S1 adopted and verified. | F1 (Low), F2 (Low), F3 (Low); optional S1, S2 |
| [B3D-P05-B1-R2](agent-review-notes.md#b3d-p05-b1-r2--correction-recheck-of-batch-b1-findings-b1-r1-f1-f2-f3-s1-s2) | Correction recheck of B1 by finding ID (B1-R1-F1, F2, F3; S1, S2) | Artifact `07b03e44…` (supersedes `203f7e3b…`; delta: one `.trail/learnings` note). HEAD `afdbc381…`. Six exclusions. Coordination rev 7 (`eecf5b13…`, equals pin `logs/B3D-P05-B1-R2.coordination.md`). Evidence `logs/B3D-P05-B1-R2.evidence.json` valid against `07b03e44…` (10 PASS). | **PASS for batch B1.** F1, F2 and F3 are fixed; S1 and S2 are adopted. F1's correction also fixed a real backoff defect (the 1 s step was skipped after a live outage). No new findings. | none |
| [B3D-P05-B1-R3](agent-review-notes.md#b3d-p05-b1-r3--affected-recheck-concurrent-writer-delta-and-the-05d-final-gate-evidence) | Affected recheck after R2: concurrent-writer delta (not p05) and the 05D final-gate evidence | Artifact `78598571…` (R2 PASS was at `07b03e44…`). HEAD `afdbc381…`. Six exclusions. Coordination rev 7 (`eecf5b13…`, equals pin `logs/B3D-P05-FINAL.coordination.md`). Evidence `logs/B3D-P05-FINAL.evidence.json` valid against `78598571…` (10 PASS, 7 FAIL, 1 NOT EXERCISED). | **PASS for batch B1.** The delta is docs plus the `main.rs` notice list, with no effect on p05. Every p05-affected final-gate check passes (browser stage on its rerun after ENOSPC). The six unrelated FAILs are confirmed environmental or pre-existing at HEAD. | optional S1 only |
| [B3D-P05-B1-R4](agent-review-notes.md#b3d-p05-b1-r4--recheck-of-b3d-p05-b1-r3-s1-implemented-at-the-users-request) | Recheck of optional B3D-P05-B1-R3-S1, implemented at the user's request | Artifact `4aa793ad…` (R3 PASS was at `78598571…`; delta: one hunk in `departments-browser.mjs` `setup()`). HEAD `afdbc381…`. Six exclusions. Coordination **rev 8** (`57d17708…`, equals pin `logs/B3D-P05-B1-R4.coordination.md`). Evidence `logs/B3D-P05-B1-R4.evidence.json` valid against `4aa793ad…` (2 PASS). | **PASS for batch B1.** R3-S1 adopted and verified: a failed launch now exits at once (1 s) instead of hanging; the normal suite passes 32/32. No new findings. | none |

### Finding index — `B3D-P05-G1-R1`

| ID | Kind | Severity | One line |
| --- | --- | --- | --- |
| [B3D-P05-G1-R1-F1](agent-review-findings.md#b3d-p05-g1-r1-f1--a-lag-or-resync-pass-with-no-visible-change-emits-nothing-contradicts-the-requirement-and-existing-tests) | actionable | Medium | D1.3/D1.4 merge lag and the recheck into one `full` flag and diff every full read. A `Resync` or lag that finds nothing changed sends no `floor`. This contradicts 05A ("lag and Resync send `floor`" still pass), 03A.4, `docs/departments.md` and D1's own failure-mode list, and breaks three existing DB tests. |
| [B3D-P05-G1-R1-F2](agent-review-findings.md#b3d-p05-g1-r1-f2--the-structure-key-leaves-out-the-office-contents-the-scene-draws-so-people-lead-and-prop-changes-never-reach-the-scene-while-the-stream-is-live) | actionable | Medium | The structure key (server and browser) leaves out the people, lead and props the scene draws. While the stream is live these are never redrawn, not even after Refresh, which contradicts 03A.7 ("member" counts as structure) and 05A.5. |
| [B3D-P05-G1-R1-F3](agent-review-findings.md#b3d-p05-g1-r1-f3--without-the-poll-a-stream-refused-once-on-reconnect-never-recovers-refresh-does-not-reconnect-it-either) | actionable | Medium | With the poll removed, a non-200 on reconnect (a DB error at the initial read, or a 502/503 during a deploy) leaves the EventSource permanently closed. `connectStream` will not reopen it for the same URL, so the view freezes until the user changes floor or switches tabs. |
| [B3D-P05-G1-R1-F4](agent-review-findings.md#b3d-p05-g1-r1-f4--the-automatic-refresh-in-d24-can-override-a-users-navigation-that-is-still-loading) | actionable | Low | D2.4's unconditional `refresh('refresh')` aborts and replaces a user navigation that is still loading (`hx-sync` replace plus the generation check), so the last user intent is lost. |
| [B3D-P05-G1-R1-F5](agent-review-findings.md#b3d-p05-g1-r1-f5--when-the-stream-moves-to-a-different-floor-the-list-lift-and-header-keep-showing-the-old-floor) | actionable | Low | When the stream moves to another floor because the building shrank, the scene is rebuilt but D2.4 ("same floor" only) does not refresh the list, lift or header. |
| [B3D-P05-G1-R1-F6](agent-review-findings.md#b3d-p05-g1-r1-f6--the-d2-verification-plan-tests-only-the-live-branch-of-the-new-ownership-protocol) | actionable | Low | The D2 verification plan covers only the "live" branch. Missing: page update before the first frame, after a stream error, and on another floor, and "exactly one" region request for D2.4. |
| [B3D-P05-G1-R1-F7](agent-review-findings.md#b3d-p05-g1-r1-f7--the-d3-consistency-claim-has-no-test-case-that-could-break-it) | actionable | Low | The D3 claim that both reads give the same counts has no test case that could break it: no multi-agent version, no version with an empty `agent_ids`, no undrawn desk, and the work read is not compared with the full read. |
| [B3D-P05-G1-R1-S1](agent-review-findings.md#b3d-p05-g1-r1-s1--optional-when-a-desk-event-carries-floor-counts-update-currentsummary-too) | optional | Info | When a `desk` event carries floor counts, update `current.summary.floors[open]` too, so the next full read does not send a redundant `floor` event. |
| [B3D-P05-G1-R1-S2](agent-review-findings.md#b3d-p05-g1-r1-s2--optional-give-the-ports-result-tuples-named-fields-srcagentsmd-name-your-tuples) | optional | Low | Give the D3.1/D3.2 port results named fields instead of tuples of three or four values (`src/AGENTS.md`). |

### Freshness check (B, before returning `B3D-P05-G1-R1`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the exact exclusions after the review records were written. It is `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263` and matches the assignment.
- **Decision text:** `logs/B3D-P05-G1-r1.decisions.md` hashes to `9b13d1d722c76ed084c752a86e4afd46e7e065b45b07d51ca827887c22f35287` and matches.
- **Coordination:** `plan/building-3d/COORDINATION.md` is still revision 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`, identical to the pinned copy. No new notices target p05.
- **Checks:** inspection only; no tests were run, as the assignment states. Nothing was executed that a later round could reuse as test evidence.

### Finding index — `B3D-P05-G1-R2`

The R1 findings keep their IDs; their R2 dispositions are in each finding's resolution history.

| ID | Kind | Severity | Status after R2 / one line |
| --- | --- | --- | --- |
| [B3D-P05-G1-R1-F1](agent-review-findings.md#b3d-p05-g1-r1-f1--a-lag-or-resync-pass-with-no-visible-change-emits-nothing-contradicts-the-requirement-and-existing-tests) | actionable | Medium | **Fixed in r2.** D1.3 `Pass {resync, recheck}`; in D1.4, `resync` sends an unconditional `floor`; row A-3 maps the three existing tests. |
| [B3D-P05-G1-R1-F2](agent-review-findings.md#b3d-p05-g1-r1-f2--the-structure-key-leaves-out-the-office-contents-the-scene-draws-so-people-lead-and-prop-changes-never-reach-the-scene-while-the-stream-is-live) | actionable | Medium | **Fixed in r2.** The D1.2 key is the whole projection with work reduced to presence; D2.2 uses it; rows A-8 and B-f. |
| [B3D-P05-G1-R1-F3](agent-review-findings.md#b3d-p05-g1-r1-f3--without-the-poll-a-stream-refused-once-on-reconnect-never-recovers-refresh-does-not-reconnect-it-either) | actionable | Medium | **Fixed in r2.** D2.5 reconnects with backoff, `connectStream` replaces a `CLOSED` source; row B-h. |
| [B3D-P05-G1-R1-F4](agent-review-findings.md#b3d-p05-g1-r1-f4--the-automatic-refresh-in-d24-can-override-a-users-navigation-that-is-still-loading) | actionable | Low | **Fixed in r2.** D2.4 queues the refresh behind a busy request or pending search; row B-g. |
| [B3D-P05-G1-R1-F5](agent-review-findings.md#b3d-p05-g1-r1-f5--when-the-stream-moves-to-a-different-floor-the-list-lift-and-header-keep-showing-the-old-floor) | actionable | Low | **Fixed in r2.** The key includes the floor index; row B-f. |
| [B3D-P05-G1-R1-F6](agent-review-findings.md#b3d-p05-g1-r1-f6--the-d2-verification-plan-tests-only-the-live-branch-of-the-new-ownership-protocol) | actionable | Low | **Fixed in r2.** Rows B-b…B-i. The new r2 branch is tracked as R2-F1. |
| [B3D-P05-G1-R1-F7](agent-review-findings.md#b3d-p05-g1-r1-f7--the-d3-consistency-claim-has-no-test-case-that-could-break-it) | actionable | Low | **Fixed in r2.** D3.2 uses two independent aggregates; row C-2. |
| [B3D-P05-G1-R1-S1](agent-review-findings.md#b3d-p05-g1-r1-s1--optional-when-a-desk-event-carries-floor-counts-update-currentsummary-too) | optional | Info | **Adopted** (D1.1 mirror). |
| [B3D-P05-G1-R1-S2](agent-review-findings.md#b3d-p05-g1-r1-s2--optional-give-the-ports-result-tuples-named-fields-srcagentsmd-name-your-tuples) | optional | Low | **Adopted** (named D3 types). |
| [B3D-P05-G1-R2-F1](agent-review-findings.md#b3d-p05-g1-r2-f1--the-new-reconnect-branch-and-the-no-loop-premise-have-no-decisive-check-and-the-contract-impact-table-predates-r2) | actionable | Low | **Open.** The new branch "live, same floor, key differs → reconnect" has no row. The D2.4 no-loop premises (the Rust and JavaScript keys agree; a change in work alone never triggers) have no decisive check. Contract impact predates r2. Only rows need adding; no decision text changes. |
| [B3D-P05-G1-R2-S1](agent-review-findings.md#b3d-p05-g1-r2-s1--optional-a-permanently-refused-stream-could-trigger-one-region-refresh-so-a-404-or-logout-is-handled) | optional | Low | **Open (optional).** When D2.5 sees `CLOSED`, also run one `poll`-kind region refresh, so a 404 or logout is handled instead of retrying every 30 s forever. |

### Freshness check (B, before returning `B3D-P05-G1-R2`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the exact exclusions after writing the R2 records: `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`. It matches.
- **Decision text:** `logs/B3D-P05-G1-r2.decisions.md` sha256 `bfe34c38ff17200a93a0c97645640babd19149ce5eab1851c027507a0618b252`, which matches. Its text also matches TASK.md's r2 gate section and Acceptance mapping.
- **Coordination:** `COORDINATION.md` is still rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`. No new p05 notice.
- **Checks:** inspection only; no tests were run.

### Finding index — `B3D-P05-G1-R3`

| ID | Kind | Severity | Status after R3 / one line |
| --- | --- | --- | --- |
| [B3D-P05-G1-R2-F1](agent-review-findings.md#b3d-p05-g1-r2-f1--the-new-reconnect-branch-and-the-no-loop-premise-have-no-decisive-check-and-the-contract-impact-table-predates-r2) | actionable | Low | **Fixed in r3.** Rows B-j, extended B-a/B-i, K-1 and K-2, and the Contract impact table. Where K-2 runs is tracked as R3-F2. |
| [B3D-P05-G1-R2-S1](agent-review-findings.md#b3d-p05-g1-r2-s1--optional-a-permanently-refused-stream-could-trigger-one-region-refresh-so-a-404-or-logout-is-handled) | optional | Low | **Adopted** (D2.5: one refresh per outage; row B-k). |
| [B3D-P05-G1-R3-F1](agent-review-findings.md#b3d-p05-g1-r3-f1--d22s-two-key-differs-page-branches-do-not-apply-the-pages-selection-or-re-sync-the-list-and-lift) | actionable | Low | **Open.** In D2.2 the two "key differs" page branches while live do not apply the page's selection or re-sync the list and lift DOM, which 05B.1 requires. Fix: state these actions once for every live same-floor page update, and add a B-j assertion. |
| [B3D-P05-G1-R3-F2](agent-review-findings.md#b3d-p05-g1-r3-f2--k-2-is-mapped-to-a-test-step-that-runs-before-its-fixture-is-exported) | actionable | Low | **Open.** K-2 is mapped to `building-pathfinding.test.mjs`, which runs before the fixture export in CI (`ci.yml:114` before `:271`) and in `check.sh` (line 156 before line 194), so it would never be exercised. Fix: move it to the departments browser step and make it fail when the fixture is missing. |
| [B3D-P05-G1-R3-S1](agent-review-findings.md#b3d-p05-g1-r3-s1--optional-clear-refreshedfor-when-a-reconnect-is-issued-so-a-quick-back-and-forth-structure-change-cannot-leave-the-region-stale) | optional | Low | **Open (optional).** Clear `refreshedFor` when a reconnect is issued, so a K → P → K flip within one round trip cannot leave the region stale. This changes B-j(1)'s expected count to two. |

### Freshness check (B, before returning `B3D-P05-G1-R3`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the exact exclusions after writing the R3 records: `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`. It matches.
- **Decision text:** `logs/B3D-P05-G1-r3.decisions.md` sha256 `35aca8454e65c084d764aa1d30d8d92eb1f506e149ce3c1c1eacf710940b09c7`, which matches. Its text also matches TASK.md's gate section, Acceptance mapping and Contract impact.
- **Coordination:** `COORDINATION.md` is still rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`. No new p05 notice.
- **Checks:** inspection only; no tests were run. The CI and `check.sh` step order cited in R3-F2 was confirmed with `grep -n` on `ci.yml` and `scripts/check.sh`.

### Finding index — `B3D-P05-G1-R4`

| ID | Kind | Severity | Status after R4 / one line |
| --- | --- | --- | --- |
| [B3D-P05-G1-R3-F1](agent-review-findings.md#b3d-p05-g1-r3-f1--d22s-two-key-differs-page-branches-do-not-apply-the-pages-selection-or-re-sync-the-list-and-lift) | actionable | Low | **Fixed in r4.** The selection and list/lift re-sync are stated once for every live same-floor page branch; B-j asserts the selection. |
| [B3D-P05-G1-R3-F2](agent-review-findings.md#b3d-p05-g1-r3-f2--k-2-is-mapped-to-a-test-step-that-runs-before-its-fixture-is-exported) | actionable | Low | **Fixed in r4.** K-2 is in `departments-browser.mjs`, which runs after the export in CI (`ci.yml:271-276`) and `check.sh` (line 194 before line 195), and it fails when the fixture is missing. |
| [B3D-P05-G1-R3-S1](agent-review-findings.md#b3d-p05-g1-r3-s1--optional-clear-refreshedfor-when-a-reconnect-is-issued-so-a-quick-back-and-forth-structure-change-cannot-leave-the-region-stale) | optional | Low | **Declined, reason accepted** (TASK.md Decisions log). The next Refresh or selection restores the region; I verified this against the D2.2 rules. |
| [B3D-P05-G1-R4-S1](agent-review-findings.md#b3d-p05-g1-r4-s1--optional-assert-the-re-synced-list-and-lift-dom-not-only-the-state-attribute) | optional | Low | **Open (optional, for the batch review).** B-a and B-j should assert the re-synced list badge, seat and lift DOM, not only the state attribute. |

**Gate status:** `B3D-P05-G1` decision revision **r4: PASS** (round `B3D-P05-G1-R4`). No actionable finding from R1–R4 is open. The pass accepts the decisions and the verification plan; executing that plan is left to the batch review.

### Freshness check (B, before returning `B3D-P05-G1-R4`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the exact exclusions after writing the R4 records: `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`. It matches.
- **Decision text:** `logs/B3D-P05-G1-r4.decisions.md` sha256 `1c968bce5c106cadc7bef6298d0e792db88814e9d378dde4e7650d4a968130cb`, which matches. Its text also matches TASK.md's gate section, Acceptance mapping and Contract impact.
- **Coordination:** `COORDINATION.md` is still rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`. No new p05 notice.
- **Checks:** inspection only; no tests were run. The CI and `check.sh` step order for K-2 was confirmed with `grep -n`.

### Finding index — `B3D-P05-B1-R1`

| ID | Kind | Severity | Status / one line |
| --- | --- | --- | --- |
| [B3D-P05-G1-R4-S1](agent-review-findings.md#b3d-p05-g1-r4-s1--optional-assert-the-re-synced-list-and-lift-dom-not-only-the-state-attribute) | optional | Low | **Adopted, verified.** B-a and B-j assert the list badge, the active seat and the lift DOM (`departments-browser.mjs:1120-1122`, `:1363-1365`). |
| [B3D-P05-B1-R1-F1](agent-review-findings.md#b3d-p05-b1-r1-f1--the-d25-reconnect-backoff-bound-is-asserted-by-no-test) | actionable | Low | **Open.** D2.5's backoff (1 s, doubling, 30 s cap, reset on first frame) is asserted by no test. B-h's `>= urls + 2/3` polls and B-k pass with an immediate-retry loop. |
| [B3D-P05-B1-R1-F2](agent-review-findings.md#b3d-p05-b1-r1-f2--the-new-count-rows-are-positional-tuples-with-same-typed-counts) | actionable | Low | **Open.** The new count rows (`persistence/building.rs:243`, `:250`, `:386`) are positional tuples with two same-typed `i64` counts, against `src/AGENTS.md` "Name your tuples" and r4 D3. |
| [B3D-P05-B1-R1-F3](agent-review-findings.md#b3d-p05-b1-r1-f3--the-new-04-limits-rows-for-spacing-and-recheck-name-tests-that-do-not-pin-the-production-values) | actionable | Low | **Open.** The new 04 Limits rows for spacing (250 ms) and recheck (30 s) name tests that use the copies `BUILDING_LIKE`/`FAST_RECHECK`. Changing `BUILDING_REFRESH` fails nothing. |
| [B3D-P05-B1-R1-S1](agent-review-findings.md#b3d-p05-b1-r1-s1--optional-retire-the-04-limits-row-for-the-removed-coalesced-window) | optional | Low | **Open (optional).** Retire 04's "Desks per coalesced window" row (`04:85`); its mechanism and test are gone. |
| [B3D-P05-B1-R1-S2](agent-review-findings.md#b3d-p05-b1-r1-s2--optional-give-the-k-2-fixture-a-document-with-non-zero-work) | optional | Low | **Open (optional).** Both K-2 documents carry zero work. Seed one run with a parent desk so the fixture includes non-zero counts, an active seat and an origin desk. |

**Batch status:** `B3D-P05-B1-R1` — **changes required (Low only).** I found no defect in the stream, browser, SQL or authorization logic. The open items are verification and rule-compliance fixes. The 05D final gate is still pending, after acceptance.

### Freshness check (B, before returning `B3D-P05-B1-R1`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with `snapshot.sh` and the six exclusions after writing these records: `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7`. It matches the assignment.
- **Coordination:** `COORDINATION.md` rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`, identical to `logs/B3D-P05-B1-R1.coordination.md`. No new p05 notice.
- **Evidence:** `check-evidence.py --expect-artifact 6bb990ad…`: retained evidence valid, 8 PASS.
- **Checks I ran:**
  - focused Rust: 30 passed (`logs/B3D-P05-B1-R1.review-rust.txt`);
  - departments browser: 32 passed, against the shared fixtures, read-only (`logs/B3D-P05-B1-R1.review-browser.txt`).
  - Not run: the 05D final gate.

### Finding index — `B3D-P05-B1-R2`

| ID | Kind | Severity | Status after R2 / one line |
| --- | --- | --- | --- |
| [B3D-P05-B1-R1-F1](agent-review-findings.md#b3d-p05-b1-r1-f1--the-d25-reconnect-backoff-bound-is-asserted-by-no-test) | actionable | Low | **Fixed.** B-h asserts retry gaps of at least 950 ms, then at least 1950 ms, plus the reset, using server-side times. A node unit test pins the sequence up to the 30 s cap. The delay now doubles only when the view's timer fires, so the skipped 1 s step is fixed. Mutations fail B-h. |
| [B3D-P05-B1-R1-F2](agent-review-findings.md#b3d-p05-b1-r1-f2--the-new-count-rows-are-positional-tuples-with-same-typed-counts) | actionable | Low | **Fixed.** `SeatCountRow`, `PeopleCountRow` and `OpenWorkCountRow` are `sqlx::FromRow`, matched to the SQL column aliases. |
| [B3D-P05-B1-R1-F3](agent-review-findings.md#b3d-p05-b1-r1-f3--the-new-04-limits-rows-for-spacing-and-recheck-name-tests-that-do-not-pin-the-production-values) | actionable | Low | **Fixed.** `BUILDING_REFRESH` is pinned by `the_building_stream_timing_is_the_one_its_limits_list`. The scheduler tests run on it or derive from it, and the 04 rows name them. |
| [B3D-P05-B1-R1-S1](agent-review-findings.md#b3d-p05-b1-r1-s1--optional-retire-the-04-limits-row-for-the-removed-coalesced-window) | optional | Low | **Adopted.** The row is removed, with an amendment note. |
| [B3D-P05-B1-R1-S2](agent-review-findings.md#b3d-p05-b1-r1-s2--optional-give-the-k-2-fixture-a-document-with-non-zero-work) | optional | Low | **Adopted.** The K-1 document is the third K-2 case ("every work value"), and K-2 now requires non-zero work, an origin desk and an active seat. |

**Batch status:** `B3D-P05-B1-R2` — **PASS for batch B1** at `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`. No actionable finding is open. The 05D final gate still has to run.

### Freshness check (B, before returning `B3D-P05-B1-R2`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the six exclusions after writing these records: `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`. It matches the updated assignment.
- **Coordination:** rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`, identical to `logs/B3D-P05-B1-R2.coordination.md`. No new p05 notice.
- **Evidence:** `B3D-P05-B1-R2.evidence.json` is valid against `07b03e44…` (10 PASS).
- **My checks:** 32 Rust tests passed, 5 node unit tests passed and 32 browser tests passed (logs `B3D-P05-B1-R2.review-*.txt`). The 05D final gate was not run.

### Finding index — `B3D-P05-B1-R3`

| ID | Kind | Severity | Status / one line |
| --- | --- | --- | --- |
| [B3D-P05-B1-R3-S1](agent-review-findings.md#b3d-p05-b1-r3-s1--optional-close-the-browser-test-server-when-the-browser-fails-to-launch) | optional | Low | **Open (optional; pre-existing at HEAD).** `setup()` leaks its HTTP server when `chromium.launch()` throws, which made an ENOSPC failure hang the gate for about 6 h. |

**Batch status:** `B3D-P05-B1-R3` — **PASS for batch B1** at `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`. No actionable finding is open.

Handoff remarks, no finding:
- The p05 commit must exclude the concurrent writer's files and its eight `main.rs` entries.
- The p01 logs' trailing blank lines will fail the patch-whitespace check at commit time.
- TASK.md's "11" failed browser tests should read 10.

### Freshness check (B, before returning `B3D-P05-B1-R3`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the six exclusions after writing these records: `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`. It matches.
- **Coordination:** rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`, identical to `logs/B3D-P05-FINAL.coordination.md`.
- **Evidence:** `B3D-P05-FINAL.evidence.json` is valid against `78598571…`.
- **My checks:** fmt exit 0; bin tests 6 passed; docs check PASS (229); `lib.rs` and `source_modules.rs` equal HEAD (`logs/B3D-P05-B1-R3.review-delta.txt`). I also checked each gate classification against its log, as recorded in the R3 note.

### Finding index — `B3D-P05-B1-R4`

| ID | Kind | Severity | Status after R4 / one line |
| --- | --- | --- | --- |
| [B3D-P05-B1-R3-S1](agent-review-findings.md#b3d-p05-b1-r3-s1--optional-close-the-browser-test-server-when-the-browser-fails-to-launch) | optional | Low | **Adopted, verified.** A failed `chromium.launch()` closes the server and re-throws. With launches forced to fail, the file exits after 1 s instead of hanging. |

**Batch status:** `B3D-P05-B1-R4` — **PASS for batch B1** at `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`. No finding is open, actionable or optional.

Handoff:
- COORDINATION rev 8's acceptance line names `78598571…` and needs restamping to `4aa793ad…`.
- The R3 commit-time remarks still stand.

### Freshness check (B, before returning `B3D-P05-B1-R4`)

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the six exclusions after writing these records: `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`. It matches.
- **Coordination:** rev 8, sha256 `57d17708f8be02616a8d90bacab7faa8ed5ae1049ec2ab0fd8983399c2fde2b0`, identical to `logs/B3D-P05-B1-R4.coordination.md`.
- **Evidence:** `B3D-P05-B1-R4.evidence.json` is valid against `4aa793ad…` (2 PASS).
- **My checks:**
  - forced launch failure: exit 1 after 1 s, 31 launch failures, K-2 passing;
  - normal departments suite: 32/32 (`logs/B3D-P05-B1-R4.review-browser.txt`).
