# p05 agent review notes (`implement-opus-reviewed-2_4`)

Shared review-round log for phase `p05` of plan `building-3d`. Findings:
[agent-review-findings.md](agent-review-findings.md). Task record: [TASK.md](TASK.md). Review record:
[REVIEW.md](REVIEW.md).

---

## B3D-P05-G1-R1 — Architecture gate `B3D-P05-G1`, decision revision r1

### Identity

- **Date:** 2026-12-05.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Task [TASK.md](TASK.md). Review [REVIEW.md](REVIEW.md).
- **Batch and stage:** B1 (05A + 05C + 05B + 05D); architecture gate before dependent edits.
- **Reviewer:** Opus 5.5 / xhigh, a fresh-context substitute the user authorized (`B3D-G04/r2`) for Fable / medium.
- **Phase and worktree:** phase `p05`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Commits:** phase start, review base and HEAD are all `afdbc381658ca21548440fafa55c839aef8a59a0`. Nothing has been committed since; the reviewed state is the working tree.
- **Artifact digest:** `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`, computed by `scripts/snapshot.sh` with the exact exclusions `plan/building-3d/COORDINATION.md plan/building-3d/phases/p0{1..5}/docs`.
  - Recomputed at the start of review: matches.
  - Recomputed before returning: see the freshness check below.
- **Gated decisions:** D1.1–D1.7, D2.1–D2.4, D3.1–D3.4, revision r1.
  - Immutable text: `logs/B3D-P05-G1-r1.decisions.md`, sha256 `9b13d1d722c76ed084c752a86e4afd46e7e065b45b07d51ca827887c22f35287`, verified.
  - That text appears verbatim in `TASK.md` (checked by substring comparison).
- **Coordination:**
  - Authoritative file: `plan/building-3d/COORDINATION.md`, revision 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`. It is byte-identical to the pinned copy `logs/coordination-rev7.md`.
  - Applicable plan-wide instructions: `B3D-G02/r1`, `B3D-G03/r1`, `B3D-G04/r1`, and `B3D-G04/r2` (which changes only the reviewer). No cross-phase notice targets p05.
  - `B3D-G03/r1` ("reuse `live_updates.rs` and `DepartmentWorkspace` unchanged unless explicitly gated"): satisfied by this gate.
- **Freshness:** the digest and the coordination hash were rechecked just before returning; the result is recorded at the end of this entry.

### Coverage and evidence

All coverage below is **inspection only**. No tests were run, as the assignment states. An architecture-gate pass would accept the verification plan, not executed tests.

- **Requirements read in full:**
  - `plan/building-3d/05-review-fixes.md`: F1–F9, 05A–05D, the focused checks, the limits and the final gate.
  - For context: `README.md`, `03-live-updates-and-movement.md`, `04-integration-and-verification.md`, and the Building view section of `docs/departments.md` (lines 395–440).
  - Instructions: `AGENTS.md`, `src/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`.
  - The trail learning `.trail/learnings/2026-12-05-a-coalescing-sse-stream-must-diff-mac02.md`.
- **Code inspected:** the decisions apply to the pre-existing staged p01–p04 code, which was read rather than reviewed as new work.
  - Stream and scheduler:
    - `routes/building_events.rs`, whole file: `FloorSnapshotState`, `Coalescer`, `has_team_company_access`, `build_event_stream`.
    - `routes/building_events_tests.rs`: the coalescer unit test, the refusal test, the reconnect test, the wake and burst test, the Resync/lag test, and the non-inspector and revocation test.
    - `routes/live_updates.rs`, whole file.
    - `routes/ui_run_counts.rs`, whole file, and the scheduler tests in `ui_run_counts_tests.rs` (lines 1–60).
  - Application, port and persistence:
    - `application/department_workspace/building.rs`, whole file.
    - `application/department_workspace/mod.rs`: `WorkspaceScope`, `scope()`.
    - `application/attention.rs`: `inspection`, `read_context`.
    - `application/use_cases/company.rs`: `readable_company`, `list_accessible_companies`.
    - `adapters/persistence/company.rs`: `company_access` against `list_accessible_by_user_id`, which carries `LIMIT 200`.
    - `membership_of` in the init schema. It returns only team (root-member) rows, so `is_team()` cannot be false after `scope()` succeeds.
    - `ports/building.rs` and `persistence/building.rs`, both whole files.
    - The `workflow_runs_open_by_channel` index and the `workflow_versions.agent_ids` constraint (init schema).
    - `ThreadActivity::from_run`.
  - Browser:
    - `assets/building/building-view.js`: state, `writeStateAttribute`, `applyDeskEvent`, `applyFloorEvent`, `connectStream` and `closeStream`, `update()`.
    - `assets/building/scene-kit.js`, lines 600–680: props, lead and people are drawn.
    - `pages/department_workspace/workspace.js`, whole file.
    - `pages/department_workspace/building.rs`, lines 200–243: the stream URL uses the resolved floor.
    - The live-update status script in `pages/mailbox.rs`.
    - The SSE fixture server and the recovery case in `scripts/tests/departments-browser.mjs`.
- **Assumptions challenged and conclusions:**
  - **D1.2 closes F1.** Every drawn desk in each read is compared with `current`, and `current` changes only when the matching event is emitted. This removes the `current = next` loss at `building_events.rs:387-401`.
    - The 05A lost-update test can tell the fixed stream from the buggy one, provided it accumulates frames across both wakes.
    - **Holds.**
  - **Invariant: what the browser holds equals `current`.**
    - The browser cannot adopt a page document for the stream's floor while live (D2.2.1).
    - A page document for another floor changes the stream URL, so the browser reconnects and receives a fresh first frame (`pages/department_workspace/building.rs:238-240`).
    - Floor counts carried by `desk` events are tracked separately in `current` (D1.1). This gives a stale-`current` direction only, which means redundant sends but no lost updates (S1).
    - Escalations: a work read that sees the access key change or > 20 differing desks escalates to a full read before emitting anything.
    - **Holds**, except for the office content outside the key (F2).
  - **Work/full split against revocation.**
    - Every pass reads `scope()` first.
    - The access key covers the floor index, the ordered (department, archived) list, the inspectable desks on the floor including undrawn ones, and which drawn desks are readable. Any change escalates to a full read, which emits `floor` because the inspectable flag in the structure key differs.
    - Revocation with no run event is caught by the 30 s recheck.
    - Inspectable desks are a subset of readable desks (`attention.rs:277-285`), so losing readability also changes the key.
    - The remaining window is the usual time-of-check gap between `scope()` and the work statements, the same as for any page read.
    - **No leak found.**
  - **D1.6, taking access from the scope.**
    - `company_access` and `list_accessible_by_user_id` both use `membership_of`.
    - The old check went through a list capped at `LIMIT 200`, so it could wrongly refuse a user with more than 200 companies. D1.6 removes that cap.
    - **Sound.**
  - **Run-counts behaviour under D1.3.**
    - The behaviour is identical: debounce 0, the leading-edge rule, `biased` ordering, `MissedTickBehavior::Skip`, and construction in the pending state.
    - The tests at `ui_run_counts_tests.rs:1-60` need only call-site changes (constructor and `Option`). That departs slightly from the plan's "pass unchanged", which D1.3 discloses.
    - The test inventory comparison is planned (`logs/p05-tests-before.txt`).
    - **Holds.**
  - **Lag/Resync emission: defect (F1).**
    - D1.3 folds lag and the recheck into one flag. D1.4 makes every full read diff-based.
    - The 05A requirement, 03A.4, `docs/departments.md` and three existing DB tests all expect `floor` on Resync or lag.
  - **D2 permanent staleness: two defects.**
    - Office content outside the key is never redrawn while live (F2).
    - After a refusal on reconnect, nothing reconnects the stream and no poll remains (F3).
  - **D2.4 loop:**
    - The structural refresh lands in D2.2.1 or adopts another floor and reconnects once. Page updates never dispatch, so **no loop**.
    - Separate issues: the refresh can override a user's navigation still loading (F4), and a floor-index change does not refresh the region (F5).
  - **D3 consistency and bounds.**
    - Open runs: `COUNT(*)` over `('queued','running','waiting')` equals the sum of `open_total`, because `from_run` maps every open state to a non-failed activity.
    - Working agents: the distinct agents of the open runs' versions equal the union of active pairs on each floor.
    - Bounds: both statements return floors + 1 rows. The inputs are bounded by the `scope()` read, as today.
    - The single statement in D3.2 can still break this equality (agent fan-out, empty `agent_ids`), and the plan has no test case that would catch it (F7).
- **Coverage of the requirements by the decisions and the verification plan:**
  - 05A.1–6, 05B.1–4 and 05C.1–3 each map to a decision.
  - 05C.4–6 and 05D are explicitly routine and left to the batch review.
  - Gaps:
    - "existing stream tests still pass" conflicts with D1.4 (F1);
    - the D2 branches other than "live" (F6);
    - D3 test cases that could break the consistency claim (F7).
  - The competing-claimant requirement (AGENTS.md) is mapped (05A competing writers).
- **Unverified:**
  - Chromium's default EventSource reconnect delay is taken from general knowledge, so F3's statement that the existing recovery case misses the 503 branch is marked "likely".
  - The browser scene's use of `doc.floor.open_work` was not traced.
- **Read lightly:**
  - `scene-kit.js` beyond lines 600–680.
  - The middle of `departments-browser.mjs` (lines 600–900).
  - `pages/department_workspace/building.rs` outside lines 200–243 and the `failed` badge.

### Outcome

- **Changes required** for decision revision r1.
- **Actionable:**
  - [B3D-P05-G1-R1-F1](agent-review-findings.md#b3d-p05-g1-r1-f1--a-lag-or-resync-pass-with-no-visible-change-emits-nothing-contradicts-the-requirement-and-existing-tests) (Medium)
  - [B3D-P05-G1-R1-F2](agent-review-findings.md#b3d-p05-g1-r1-f2--the-structure-key-leaves-out-the-office-contents-the-scene-draws-so-people-lead-and-prop-changes-never-reach-the-scene-while-the-stream-is-live) (Medium)
  - [B3D-P05-G1-R1-F3](agent-review-findings.md#b3d-p05-g1-r1-f3--without-the-poll-a-stream-refused-once-on-reconnect-never-recovers-refresh-does-not-reconnect-it-either) (Medium)
  - [B3D-P05-G1-R1-F4](agent-review-findings.md#b3d-p05-g1-r1-f4--the-automatic-refresh-in-d24-can-override-a-users-navigation-that-is-still-loading) (Low)
  - [B3D-P05-G1-R1-F5](agent-review-findings.md#b3d-p05-g1-r1-f5--when-the-stream-moves-to-a-different-floor-the-list-lift-and-header-keep-showing-the-old-floor) (Low)
  - [B3D-P05-G1-R1-F6](agent-review-findings.md#b3d-p05-g1-r1-f6--the-d2-verification-plan-tests-only-the-live-branch-of-the-new-ownership-protocol) (Low)
  - [B3D-P05-G1-R1-F7](agent-review-findings.md#b3d-p05-g1-r1-f7--the-d3-consistency-claim-has-no-test-case-that-could-break-it) (Low)
- **Optional:**
  - [B3D-P05-G1-R1-S1](agent-review-findings.md#b3d-p05-g1-r1-s1--optional-when-a-desk-event-carries-floor-counts-update-currentsummary-too)
  - [B3D-P05-G1-R1-S2](agent-review-findings.md#b3d-p05-g1-r1-s2--optional-give-the-ports-result-tuples-named-fields-srcagentsmd-name-your-tuples)
- **What a recheck must cover:**
  - the revised D1.3/D1.4 trigger semantics;
  - the structure-key definition in D1.1, D1.4 and D2.2;
  - the recovery rule added to D2.1/D2.3;
  - D2.4's deferral and floor-change dispatch;
  - the added mapping rows.
- **Reusable as-is:** the analysis of D1.2 (F1 closure), D1.5, D1.6, D1.7, the run-counts part of D1.3, and D3.1/D3.3/D3.4, unless those decisions change.
- **Unresolved question for the author:** none blocking beyond the findings.

### Process and instruction feedback

- **Batch size and gate:** a gate was warranted and its scope was right; D1–D3 are each costly to unwind. Combining 05A–05C into one batch is reviewable at gate level.
- **Origin of the defects:** all seven actionable findings come from the gated decisions themselves, not from an implementation.
  - F1 and F2 come from taking the plan's local wording ("full read sends `floor` when … changed"; "the same key the server uses in `FloorSnapshotState`") without reconciling it with other requirements: "existing tests still pass", 03A.7 "member" as structure, and what the renderer draws.
  - F3 comes from removing the poll without stating what happens when the client connection fails.
- **What helped and what was missing in the author's records:**
  - Useful: the immutable decision extract and the pinned coordination copy made the gate input unambiguous.
  - Missing: the acceptance mapping did not list existing tests whose assertions the decisions change.
- **Candidate instructions** (evidence: this round; recording them does not authorize edits):
  1. (Gate scope) When a decision merges trigger paths or changes an emission rule, the acceptance mapping lists every existing test that asserts on those triggers, with the frame it expects (F1).
  2. (`src/adapters/http/AGENTS.md`) A hand-built `EventSource` that replaces polling needs a rule for a permanently failed connection (`readyState === CLOSED` after a non-200), and refreshes triggered by the stream must not preempt a user navigation still loading (F3, F4).
  3. (Plan/gate scope) A re-render key is derived from the renderer's inputs, not from an existing server struct (F2).

### Freshness check before returning

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`.
- **Artifact digest:** `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`, recomputed with the exact exclusions after these records were written. It matches.
- **Decision text:** sha256 `9b13d1d7…`, matches.
- **Coordination:** `COORDINATION.md` is still revision 7, sha256 `eecf5b13…`, the same as the pinned copy. No new p05 notice.
- Details are in [REVIEW.md](REVIEW.md).

---

## B3D-P05-G1-R2 — Correction recheck of architecture gate `B3D-P05-G1`, decision revision r2

### Identity

- **Date:** 2026-12-05.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Task [TASK.md](TASK.md). Review [REVIEW.md](REVIEW.md).
- **Batch and stage:** B1; correction recheck of the architecture gate.
- **Reviewer:** Opus 5.5 / xhigh, the same session as R1 (`B3D-G04/r2`).
- **Phase and worktree:** phase `p05`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Commits:** HEAD and review base `afdbc381658ca21548440fafa55c839aef8a59a0`.
- **Artifact digest:** `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`, recomputed with the same exclusions at the start: it matches, and there are no source edits.
- **Gated decisions:** D1.1–D1.7, D2.1–D2.5, D3.1–D3.4, revision **r2**.
  - Immutable text: `logs/B3D-P05-G1-r2.decisions.md`, sha256 `bfe34c38ff17200a93a0c97645640babd19149ce5eab1851c027507a0618b252`, verified.
  - Its gate section and its "Acceptance mapping" each appear verbatim in TASK.md (substring check).
  - r1 is kept unchanged at `logs/B3D-P05-G1-r1.decisions.md` (`9b13d1d7…`).
- **Coordination:** `COORDINATION.md` rev 7, sha256 `eecf5b13…`, the same as the pinned copy. Applicable instructions are unchanged (`B3D-G02/r1`, `B3D-G03/r1`, `B3D-G04/r1` and `r2`). There is no p05 notice.

### Coverage and evidence

The recheck is inspection only; no tests were run.

- **By finding ID.** Each disposition is recorded in the finding's resolution history.
  - F1 is fixed by D1.3 `Pass {resync, recheck}` and the D1.4 table. I traced the three existing tests against r2.
  - F2 is fixed by the D1.2 key, D2.2 and rows A-8/B-f.
  - F3 is fixed by D2.5 and B-h.
  - F4 is fixed by D2.4's queueing and B-g.
  - F5 is fixed: the key now includes the floor index, and B-f covers it.
  - F6 is fixed by B-b…B-i, except for the new reconnect branch (now R2-F1).
  - F7 is fixed by D3.2's two aggregates and C-2.
  - S1 and S2 were adopted.
- **New or changed r2 content, reviewed in full:**
  - **D1.1 mirror.** The patch list matches the browser's `applyDeskEvent` once the browser also writes `floor.open_work`/`working_agents`. Today it does not (`building-view.js:830-837`); that is an implementation obligation noted under S1. The access key is recorded at every read.
  - **D1.2 structure key and its three-step comparison.** After a full-read pass the mirror equals the new projection:
    - a key difference sends `floor`;
    - more than 20 desks differing sends `floor`;
    - a patched mirror that still differs (other floors' counts, building totals) sends `floor`;
    - otherwise `desk` events go out.

    Putting other floors' structural counts in the key is justified: the scene's storey lights use `fl.agents` and `fl.offices` (`scene-kit.js:495, 848`). Whether page and stream give the same key for one database state: both serialize the same `building()` struct, and the page's `selected` affects only floor resolution. The orderings are deterministic: desks, seats and people use `ORDER BY`, and there is one lead per unit by the `department_roles_one_lead` unique index. `encode_building_json` only `\u`-escapes `&<>`, which `JSON.parse` undoes.
  - **D1.3/D1.4 and run counts.** Run counts ignore the pass contents. Their timing and assertions are unchanged.
  - **D1.4 work read.**
    - A different access key leads to a full read with the same scope. This covers grant or revocation, a changed department set or archive state, and a different clamp.
    - More than 20 differing desks lead to a full read that sends `floor`.
    - With 1 to 20 differing desks, `desk` events carry the work-read counts and patch the mirror. That is consistent with D1.1 and, through C-2, with the aggregate.
    - With no desk differing, nothing is sent.
  - **D2.2 branches.**
    - Stream, key differs: rebuild, plus one region refresh only if the key also differs from the embedded page document.
    - Stream, key equal: applied in place.
    - Page, not live or another floor: adopted.
    - Page, live, key equal: the page's selection only.
    - Page, live, key differs: reconnect. The new first frame is read after the page, so the newer state wins.
    - With deterministic and semantically equal keys, the D2.4 no-loop argument holds. Each further refresh or reconnect needs a new structural database change; at most a couple of redundant queued refreshes occur in the race of a navigation and a stream frame.
    - Its two premises have no decisive check: the Rust and JavaScript reductions agree, and a change in work alone never changes the key. That is **R2-F1**.
  - **D2.4 queueing.** `dw.busy` or a pending search sets `dw.structureRefresh`, which is issued from `afterRequest` for the then-current URL and collapses repeats. A failed in-flight request still reaches `afterRequest`.
  - **D2.5 recovery.** Bounded backoff (1 s to 30 s, reset by the first frame); `connectStream` replaces a `CLOSED` source. It cannot tell a 404 or 401 from a 503, so a revoked or logged-out tab retries forever at 30 s. That load is bounded and leaks no data: optional **R2-S1**.
  - **D3 named types and the D3.2 SQL shape.** The aggregate counts runs without fan-out over agents. Working agents are distinct agents over distinct `(floor, version)`, which equals the work read's union of distinct `(channel, version)` → agent. Both return floors + 1 rows.
- **Contract impact section of TASK.md:** stale with respect to r2, folded into R2-F1.
- **Reused from R1 without change:** the analysis of D1.5, D1.6, D1.7, the run-counts part of D1.3, and D3.1/D3.3/D3.4. Their text is unchanged in substance.
- **Read lightly:** the parts of r2 that restate r1 word for word (D1.6, D1.7, D3.3, D3.4).

### Outcome

- **Changes required (Low only).**
  - Actionable: [B3D-P05-G1-R2-F1](agent-review-findings.md#b3d-p05-g1-r2-f1--the-new-reconnect-branch-and-the-no-loop-premise-have-no-decisive-check-and-the-contract-impact-table-predates-r2) (Low, verification). It needs mapping and Contract impact rows only; no decision text changes.
  - Optional: [B3D-P05-G1-R2-S1](agent-review-findings.md#b3d-p05-g1-r2-s1--optional-a-permanently-refused-stream-could-trigger-one-region-refresh-so-a-404-or-logout-is-handled).
- **R1 findings:** F1–F7 are fixed in the decision. S1 and S2 were adopted.
- **The next recheck needs to cover only:**
  - the added and extended mapping rows;
  - the updated Contract impact table;
  - that r3 changes no decision clause. If it does, the changed clause is reviewed as well.

### Process and instruction feedback

- **How the correction went:** this was an effective single-round correction. Every R1 finding is answered with a pointer to a clause and a mapping row, which made the recheck by ID efficient.
- **What r2 introduced:** a second implementation of one decision (the structure key in Rust and JavaScript) and a new branch (reconnect). The verification plan did not grow to match either.
- **Candidate instruction** (gate scope; evidence: R2-F1): when a gated decision duplicates a rule across languages and an idempotence or no-loop argument depends on it, the mapping includes a check that the copies agree on the cases that must not trigger.

### Freshness check before returning

- See the R2 entry in [REVIEW.md](REVIEW.md).

---

## B3D-P05-G1-R3 — Correction recheck of architecture gate `B3D-P05-G1`, decision revision r3

### Identity

- **Date:** 2026-12-05.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Task [TASK.md](TASK.md). Review [REVIEW.md](REVIEW.md).
- **Batch and stage:** B1; correction recheck of the architecture gate.
- **Reviewer:** Opus 5.5 / xhigh, the same session as R1 and R2.
- **Phase and worktree:** phase `p05`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Commits:** HEAD and review base `afdbc381658ca21548440fafa55c839aef8a59a0`.
- **Artifact digest:** `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`, recomputed at the start with the same exclusions: it matches, and there are no source edits.
- **Gated decisions:** revision **r3**.
  - Immutable text: `logs/B3D-P05-G1-r3.decisions.md`, sha256 `35aca8454e65c084d764aa1d30d8d92eb1f506e149ce3c1c1eacf710940b09c7`, verified.
  - Its gate section, Acceptance mapping and Contract impact each appear verbatim in TASK.md (substring check).
  - r1 and r2 are kept unchanged (`9b13d1d7…`, `bfe34c38…`).
- **Coordination:** `COORDINATION.md` rev 7, sha256 `eecf5b13…`, unchanged. There is no p05 notice.

### Coverage and evidence

The recheck is inspection only; no tests were run.

- **Change set.** A line diff of r2 against r3 confirms the changes stay within the stated scope:
  - D1.1: one sentence about the browser's `applyDeskEvent`.
  - D2.2: `pageKey` and the memos, the stream "then, in either case" rule, and the three branches for a page update while live on the same floor.
  - D2.4: the no-loop argument.
  - D2.5: one refresh per outage.
  - Mapping: B-a and B-i extended; B-j, B-k, K-1 and K-2 added.
  - The Contract impact table was rewritten.
  - All other clauses are byte-identical to r2, so R2's analysis of them carries over.
- **R2-F1: fixed**, apart from where K-2 runs (now R3-F2). R2-S1: adopted (D2.5 and B-k). Details are in each finding's resolution history.
- **D2.2 memos and the D2.4 no-loop argument.** I traced these sequences against the r3 rules:

  | # | Case | Sequence | Result |
  | --- | --- | --- | --- |
  | 1 | Ordinary structural change | Frame S2 → rebuild and one refresh (`refreshedFor = S2`) → page S2 equals `state.doc` → keep | One refresh |
  | 2 | Lasting disagreement | Frame S2 → refresh → page S1 → reconnect (`reconnectedFor = S1`) → frame S2 equals `refreshedFor` → nothing → later page S1 equals `reconnectedFor` → keep | Ends |
  | 3 | Newer page | Frame S2 → refresh → page S1 → reconnect → frame S1 → rebuild; it equals `pageKey`, so no refresh | Matches B-j(2) |
  | 4 | Navigation in flight when a frame arrives | The refresh is queued behind the navigation, so it is read later and wins | Correct |
  | 5 | Floor change | The page is adopted; the keys include the floor index | No spurious memo effects |
  | 6 | Remount on tab return | The memos are fresh | No stale suppression |

  - The bound is therefore structural: at most one refresh per stream key and one reconnect per page key, provided keys are deterministic.
  - I confirmed in R2 that keys are deterministic: ordered reads, one lead per unit, and the same serde struct on both paths.
  - Memo staleness: only a K → P → K flip within one round trip leaves the region stale. That is optional R3-S1.
- **Branch actions.**
  - Only the "key equal" branch says to apply the page's selection and re-sync the DOM. The two "key differs" branches drop both, against 05B.1. That is **R3-F1**.
- **D2.5 once-per-outage refresh.**
  - It goes through D2.4's queue and is reset by the next first frame, so it is bounded by the reconnect backoff.
  - A 200 is adopted while not live, and `connectStream` replaces the `CLOSED` source at once.
  - A 404 or 401 runs the workspace's existing handling.
  - A 503 shows "Could not refresh" with Retry.
  - No loop.
- **D1.1.** The browser now writes `floor.open_work`/`working_agents`. Nothing that matters reads them beyond mirror equality: the keys reduce them to presence, and the storey takes the payload directly. Not testing it is acceptable.
- **Mapping and impact.**
  - B-j's expected counts match the memo semantics in cases 2 and 3.
  - B-k matches the R2-S1 design.
  - K-1 covers each structural class.
  - K-2's fixture is produced by `department_workspace_export_browser_fixtures`, but its mapped command (`building-pathfinding.test.mjs`) runs before that export in both CI (`ci.yml:114-115` before `:271-276`) and `scripts/check.sh` (line 156 before line 194). It cannot be exercised there. That is **R3-F2**.
  - The Contract impact table now lists every r2/r3 contract I identified in R2.
- **Read lightly:** the r3 Contract impact rows carried unchanged from r1 (RefreshScheduler, BuildingReads, DeskWork, snapshot, WorkspaceScope, poll schedule, fingerprint). These were reviewed in R1.

### Outcome

- **Changes required (Low only).**
  - Actionable:
    - [B3D-P05-G1-R3-F1](agent-review-findings.md#b3d-p05-g1-r3-f1--d22s-two-key-differs-page-branches-do-not-apply-the-pages-selection-or-re-sync-the-list-and-lift) (Low): one sentence in D2.2 plus a B-j assertion.
    - [B3D-P05-G1-R3-F2](agent-review-findings.md#b3d-p05-g1-r3-f2--k-2-is-mapped-to-a-test-step-that-runs-before-its-fixture-is-exported) (Low): K-2's check column, and a test that fails rather than skips when the fixture is missing.
  - Optional: [B3D-P05-G1-R3-S1](agent-review-findings.md#b3d-p05-g1-r3-s1--optional-clear-refreshedfor-when-a-reconnect-is-issued-so-a-quick-back-and-forth-structure-change-cannot-leave-the-region-stale).
- **Earlier findings:** R1-F1…F7 stay fixed, R1-S1 and R1-S2 adopted, R2-F1 fixed (with the K-2 placement split out as R3-F2), R2-S1 adopted.
- **The next recheck needs to cover only:** the D2.2 branch wording, B-j's added assertions, and K-2's placement. It can reuse everything else unless other clauses change.

### Process and instruction feedback

- **Trend:** the rounds are converging. R1 had 3 Medium and 4 Low findings, R2 had 1 Low, and R3 has 2 Low, both narrow text or mapping fixes.
- **Candidate instructions** (evidence: R3-F1 and R3-F2):
  - (gate scope) When a decision enumerates branches, state the actions common to all branches once, above them.
  - (verification contracts) A check that consumes an exported fixture names the CI step and local gate that run after the producer, and fails when the fixture is absent.

### Freshness check before returning

- See the R3 entry in [REVIEW.md](REVIEW.md).

---

## B3D-P05-G1-R4 — Correction recheck of architecture gate `B3D-P05-G1`, decision revision r4

### Identity

- **Date:** 2026-12-05.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Task [TASK.md](TASK.md). Review [REVIEW.md](REVIEW.md).
- **Batch and stage:** B1; correction recheck of the architecture gate.
- **Reviewer:** Opus 5.5 / xhigh, the same session as R1–R3.
- **Phase and worktree:** phase `p05`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Commits:** HEAD and review base `afdbc381658ca21548440fafa55c839aef8a59a0`.
- **Artifact digest:** `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`, recomputed at the start with the same exclusions: it matches, and there are no source edits.
- **Gated decisions:** revision **r4**.
  - Immutable text: `logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce5c106cadc7bef6298d0e792db88814e9d378dde4e7650d4a968130cb`, verified.
  - Its gate section, Acceptance mapping and Contract impact each appear verbatim in TASK.md (substring check).
  - r1–r3 are kept unchanged.
- **Coordination:** `COORDINATION.md` rev 7, sha256 `eecf5b13…`, unchanged. There is no p05 notice.

### Coverage and evidence

The recheck is inspection only; no tests were run.

- **Change set.** A line diff of r3 against r4 touches only:
  - the preamble;
  - D2.2's "live and same floor" page branch, rewritten as one shared action with three stream-action sub-branches;
  - mapping rows B-j (adds the selection assertion) and K-2 (placement and fail-on-missing).

  Every other clause is byte-identical to r3, so R3's analysis carries over, including the memo and no-loop traces, D2.5 and D1.1.
- **R3-F1: fixed.**
  - The shared step (keep `state.doc`, apply `data-dw-selected` with the desk/agent reset, re-sync the list and lift DOM) now covers all three live same-floor sub-branches, as 05B.1 requires.
  - It does not disturb the memo logic: the memos govern only the stream action.
  - A DOM-level assertion was not added; that is optional R4-S1.
- **R3-F2: fixed.**
  - K-2 now lives in `departments-browser.mjs` and fails when its fixture is missing.
  - Run order checked:
    - CI: `ci.yml:271-276` runs the export, then the node test.
    - `scripts/check.sh`: line 194 (the export, via `check_browser_fixtures` in `scripts/check-support.sh:49-66`) runs before line 195 (the browser protocols, including `departments-browser.mjs`).
  - The file asserts `DEPARTMENT_BROWSER_FIXTURES` at load (`departments-browser.mjs:13-14`).
- **R3-S1: declined by the author; I accept that.** I checked the stated recovery claim against the D2.2 rules: a Refresh in the stale state reads K, equal to `state.doc`, and the morph restores the region. The effect is limited to page-rendered HTML, needs a structure that reverts within one round trip, and leaks nothing.
- **Whole-gate coverage after R1–R4.**
  - Requirements 05A.1–6, 05B.1–4 and 05C.1–3 map to D1–D3. 05C.4–6 and 05D are routine and left to the batch review.
  - The focused checks of 05A, 05B and 05C each have a mapping row:
    - A-1…A-10 cover the stream;
    - B-a…B-k cover the browser;
    - C-1…C-6 cover the counts, SQL and cleanups;
    - K-1 and K-2 cover the structure key;
    - D-1 and D-2 cover records and docs.
  - The competing-claimant requirement from AGENTS.md is A-2, and the out-of-order reads required by `src/adapters/http/AGENTS.md` are B-a, B-b and B-j.

### Outcome

- **PASS for `B3D-P05-G1` decision revision r4.**
  - It passes D1.1–D1.7, D2.1–D2.5 and D3.1–D3.4 as text, together with their verification plan (Acceptance mapping A-1…D-2 and Contract impact).
  - Artifact `c699a50b…` and HEAD `afdbc381…` are unchanged.
- **Findings:**
  - All actionable findings across R1–R4 are resolved: R1-F1…F7, R2-F1, R3-F1, R3-F2.
  - Optional suggestions: R1-S1, R1-S2 and R2-S1 adopted; R3-S1 declined with an accepted reason; R4-S1 open and non-blocking.
- **What the PASS does not cover:** this is an architecture-gate pass. It accepts the decisions and the verification plan, not executed tests. The batch review must still:
  - verify that each mapping row is implemented with the stated decisive assertion;
  - verify that the browser's `applyDeskEvent` writes `floor.open_work`/`working_agents` (D1.1);
  - check the Rust/JS key parity (K-2) and the D3.2 SQL shape (C-2), including its query plan;
  - run the focused checks of 05A, 05B and 05C and then the 05D final gate.

### Process and instruction feedback

- **Convergence:** four rounds, with severity falling each time:

  | Round | Findings |
  | --- | --- |
  | R1 | 3 Medium, 4 Low |
  | R2 | 1 Low |
  | R3 | 2 Low |
  | R4 | 0 actionable |

- **Where the defects came from:** each correction round introduced or exposed a new, narrower gap in the parts it had just changed:
  - the r2 reconnect branch and the copy of the key in two languages;
  - in r3, the branch actions and where K-2 runs.

  This supports the R2 and R3 candidate instructions (state actions common to all branches once; place fixture-consuming checks after their producer; check duplicated rules for parity).
- **What helped:** the immutable decision extracts and the r→r+1 line diffs made each recheck narrow and cheap.
- **New instruction candidates:** none beyond those recorded in R1–R3.

### Freshness check before returning

- See the R4 entry in [REVIEW.md](REVIEW.md).

---

## B3D-P05-B1-R1 — Batch review of B1 (05A + 05B + 05C + 05D)

### Identity

- **Date:** 2026-12-05.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Task [TASK.md](TASK.md). Review [REVIEW.md](REVIEW.md). Findings [agent-review-findings.md](agent-review-findings.md).
- **Batch and stage:** B1 (05A, 05B, 05C, 05D records and docs); batch review after gate `B3D-P05-G1` r4 PASS. The 05D final gate has not run yet; it is scheduled after B1's acceptance.
- **Reviewer:** Opus 5.5 / xhigh (`B3D-G04/r2`), the same session as the G1 rounds.
- **Phase and worktree:** `p05`; `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Commits:** HEAD and review base `afdbc381658ca21548440fafa55c839aef8a59a0`. The p05 delta is the unstaged diff (31 files) plus the untracked p05 files, with `.claude/skills/new-test-server/` returned to untracked.
- **Artifact digest:** `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7`, recomputed with `snapshot.sh` and the six exclusions (`plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p0{1..5}/docs`). It matches.
  - It supersedes the frozen `bae0f1dc…`. The only delta is two untracked notes: `.trail/learnings/2026-12-05-reconnecting-the-building-stream-to-the-mac02.md` and `…-use-clock-fast-forward-not-run-mac02.md`.
  - I read both notes. They are accurate, describe the code as it is, and contain nothing sensitive.
- **Requirements:** `plan/building-3d/05-review-fixes.md` (05A–05D, Limits, Final gate); gate r4 (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`); root, `src/`, `src/adapters/persistence/` and `src/adapters/http/` AGENTS guides.
- **Coordination:** `COORDINATION.md` rev 7, sha256 `eecf5b13…`, which equals the pin `logs/B3D-P05-B1-R1.coordination.md`. There is no p05 notice.
- **Evidence manifest:** `logs/B3D-P05-B1-R1.evidence.json` (sha256 `fc718a59…`) is now stamped with `6bb990ad…`. `check-evidence.py --expect-artifact 6bb990ad…` reports retained evidence valid, 8 PASS.

### Coverage

I read every changed production file in full or as a whole diff:

- **Stream:** `building_events.rs` (new body), `live_updates.rs`, `ui_run_counts.rs`.
- **Application:** `department_workspace/building.rs`, `department_workspace/mod.rs`.
- **Persistence and ports:** `persistence/building.rs`, `ports/building.rs`.
- **Browser and pages:** `building-view.js`, `workspace.js`, `scene-kit.js`, `pages/department_workspace/building.rs`, `assets.rs`, `building_assets.rs`, `app.css.in`.
- **Docs and plans:** `main.rs`, `docs/departments.md`, plans 03/04/README/COORDINATION.

I also read every new or changed test:

- `building_events_tests.rs`: A-1, A-2, A-3, A-5/A-10, A-6, A-7, A-8, A-9, and the over-20 test.
- `live_updates` scheduler tests and `ui_run_counts_tests.rs`.
- `building_tests.rs` (K-1) and `department_workspace_building_tests.rs` (C-1, C-2/C-3, C-6).
- Page test (C-4), `ui_stream_tests.rs` `next_within`, the K-2 fixture export, and `departments-browser.mjs` (K-2, B-a…B-k).

I traced callers and consumers of each changed contract:

- **SSE emission:** the stream and `building-view.js`.
- **The mirror and `applyDeskEvent`:** both write the same fields, and both write seat `active` as `Some(agent ∈ active)` or `None`.
- **Structure key:** Rust and JS. `NO_WORK` follows `DeskWork`'s serde field order.
- **`dw:building-structure`:** `workspace.js`.
- **`RefreshScheduler`:** run counts behave identically. With `pending` and `debounce = 0`, `due` equals `eligible`.
- **`BuildingReads`:** the Postgres implementation and the recording decorator.
- **`WorkspaceScope.inspectable`:** a HashMap. Every user of `inspectable_desks` order is a SQL `ANY` filter (`detail.rs:216`, `:304`, `mod.rs:666`).
- **`snapshot_of`:** archived units get `metrics`, `attention` and `work` as `None`. The public `members`/`desks` still validate the department.
- **`fingerprint`/`IMMUTABLE_CACHE`, and `failed` removal:** grep finds no `failed` in `building-view.js`, `scene-kit.js` or the page.

### Correctness against r4 (verified)

- **D1.1 mirror.**
  - `Mirror.patch` replaces whole desks. A desk event is emitted only when the structure keys are equal, or from `FloorWork::apply_to` over mirror desks, so this equals patching only work and `active`.
  - It also sets `floor` and `building.floors[open]` `open_work`/`working_agents`. The browser `applyDeskEvent` (`building-view.js:867-917`) writes the same fields.
  - The mirror changes only together with the event it sends (`building_events.rs:278`, `:339-346`, `:486-501`).
- **D1.2 compare.** Each rule is checked in order:
  - key differs → `floor`;
  - more than 20 desks changed → `floor`;
  - a changed desk without work → `floor`;
  - patched mirror ≠ next → `floor`;
  - otherwise desk events (`building_events.rs:235-280`).
  - `structure_key` (`building.rs:549-577`) matches D1.2 field for field; K-1 covers it.
- **D1.3 scheduler.**
  - A pass is due at `max(pending_since + debounce, eligible)`. The select is biased so the sleep is checked first. `Lagged` sets `resync` and the tick sets `recheck`.
  - Building is constructed `after_read`, inside the stream after the first frame. The author's Decisions log records that this costs at most one redundant work read.
  - The recheck uses `MissedTickBehavior::Skip`.
- **D1.4 read selection.** Each case is handled (`building_events.rs:317-363`):
  - resync → full read, unconditional `floor`;
  - recheck → full read plus compare;
  - wake → `building_floor_work`. Equal access with 1–20 changed desks gives desk events. Equal access with more than 20 gives a full read and `floor`. Unequal access gives a full read plus compare.
  - The work read runs exactly `building_open_work` and `building_open_work_by_floor` over the floor's inspectable desks (A-5).
  - The full read takes floor counts from the same by-floor statement over all inspectable placements, so the counts are equal by construction. C-2 asserts it.
  - Reads are not transactional. Every run commit is followed by its wake, which starts another pass, so desk state converges. Counts on undrawn desks wait for the recheck, as D1.5 says.
- **D1.5–D1.7.**
  - `wake_for` runs after every pass, over drawn desks with work.
  - `team_scope` uses `scope()` and `is_team`. `NotFound` or not team gives a 404 at first and `Revoked` later; other errors end the stream with a warning.
  - `has_team_company_access` is removed.
  - The metric carries `outcome` and `read` labels; `Revoked` is not measured, which is outside D1.7's label set.
- **D1.6 authorization.**
  - Every pass re-reads the scope.
  - A desk event can only come from a fresh scope whose access key equals the mirror's. That key covers the floor, the offices with their archived flag, the inspectable desks of the floor's offices and the readable drawn desks. So a desk that lost inspection or readability always escalates to a full read.
  - `origin_desks` are limited to the floor's inspectable desks (`persistence/building.rs:338-342`).
- **D2 browser** (`building-view.js:944-1097`, `:1376-1393`).
  - `adoptDocument` follows D2.2 branch for branch, including all three live same-floor page branches with the selection and list/lift re-sync (R3-F1).
  - `pageKey` is refreshed on every page update. `update()` runs after every morph through `syncBuilding`.
  - `refreshedFor` and `reconnectedFor` bound the loop as D2.4 argues.
  - D2.5: `closeStream({retrying})` keeps the paused notice for a same-URL retry. `CLOSED` triggers `scheduleReconnect` and, once per outage after the stream was live, one structure refresh. `connectStream` replaces a `CLOSED` source for the same URL, and the timer checks `eventSource === es`.
  - `workspace.js`: `schedule()` sets no timer while `[data-dw-building]` is present. The structure refresh waits behind `dw.busy` or `searchPending`, runs from `afterRequest` once, and several dispatches collapse into one (B-g).
- **D3.**
  - `GROUPING SETS ((floor), ())`, and the two independent aggregates full-joined on `total` and `floor IS NOT DISTINCT FROM`.
  - On an empty input, each CTE still yields its grand-total row.
  - The `active_seat_rows!` fragment, including the principal join, is shared by the seat count and the drawn seats (C-3).
  - Guards return `Internal`, and `OFFICES_PER_FLOOR` lives in the port.
  - The query plan uses the `workflow_runs_open_by_channel` copy (`logs/p05-query-plan.txt`).
- **05D.**
  - 03A.4–5, 03 "Where it stands", 03B.1, 04 Limits, `docs/departments.md`, the README row and `NO_BACKWARD_COMPATIBILITY_NOTES` are amended. The plan carries the no-compatibility note.
  - D-1: `git status` shows `?? .claude/skills/new-test-server/` and `git ls-files --stage` lists 0 entries.

### What the mapped tests prove, and what stand-ins leave unproved

- **Proved as mapped:**
  - A-1: it reads the body between the two wakes, as 05A's focused check requires.
  - A-2: two concurrent writers × 4 rounds. The test-side `apply_frame` is independent of the mirror and is compared with a fresh `building()`.
  - A-3 and A-9: the existing tests, including the access-key escalation path in the non-inspector test, part 2.
  - A-4.
  - A-5 and A-10: the exact port calls, plus the histogram with `outcome=desk,read=work`.
  - A-6, A-7 and A-8: with `FAST_RECHECK`.
  - The over-20 test.
  - K-1, C-1, C-2/C-3, C-4, C-5 and C-6.
  - B-a…B-k. R4-S1 was adopted: B-a and B-j assert the list badge, the active seat and the lift DOM (`departments-browser.mjs:1120-1122`, `:1363-1365`).
- **Unproved, carried by findings:**
  - D2.5's backoff bound. No test fails if the retry is immediate, uncapped, or never reset (F1).
  - The 04 Limits rows for spacing (250 ms) and recheck (30 s). Their tests use copies of the timing, never `BUILDING_REFRESH`, so changing the production value fails nothing (F3).
- **Unproved, accepted or optional:**
  - A-1 failing on the starting artifact was not re-run; the author records this. By reading the old `Coalescer` code, it only sent desks in the wake set, so the test's design is sound.
  - K-2's exported documents carry no non-zero work: every `DeskWork` is default, no seat is `active: true`, every count is 0. K-2 therefore proves presence handling and field order. Cross-language parity for non-zero work holds only transitively, through K-1 (Rust) and B-i (JS). `origin_desks` is never non-empty in any JS test (optional S2).
  - B-f asserts the rebuild and the single region request, but not that the added desk is in the scene's state. The fixture server's static HTML cannot show it in the list.
  - The 30 s production recheck and 250 ms debounce are exercised only as constants (A-1, A-2, A-5 and the over-20 test pass `BUILDING_REFRESH`), not timed.

### Checks I ran (fixture-isolated; logs under `logs/`)

- `set -a && . ./.env && set +a && SQLX_OFFLINE=true cargo test --lib -- building_events live_updates ui_run_counts structure_key_ignores_work building_floor_work_matches building_floor_read_past` → **30 passed, 0 failed** (61.8 s). Log `logs/B3D-P05-B1-R1.review-rust.txt`.
- `DEPARTMENT_BROWSER_FIXTURES=/Users/mac02/.claude/jobs/3c1cfd17/tmp/departments-browser node --test scripts/tests/departments-browser.mjs` → **32 passed, 0 failed**, against the shared fixtures, read-only. Log `logs/B3D-P05-B1-R1.review-browser.txt`.
- I inspected the K-2 fixture with a read-only Python script; the result is in the stand-ins above.
- Not run by me: the full suite, `stack-budget.sh`, clippy, migrations, CSS, run-counts browser, query plan, and docs check. These are the 05D final gate, scheduled after acceptance. The author's focused results are in the manifest.

### Outcome

- **Changes required (Low only):** 3 actionable Low findings, plus 2 optional suggestions. I found no correctness, concurrency or authorization defect in the production code.
  - [B3D-P05-B1-R1-F1](agent-review-findings.md#b3d-p05-b1-r1-f1--the-d25-reconnect-backoff-bound-is-asserted-by-no-test) — Low (verification). D2.5's backoff (1 s, doubling, 30 s cap, reset on first frame) is asserted by no test; B-h and B-k pass with an immediate-retry loop.
  - [B3D-P05-B1-R1-F2](agent-review-findings.md#b3d-p05-b1-r1-f2--the-new-count-rows-are-positional-tuples-with-same-typed-counts) — Low (rule compliance). The three new count rows are positional tuples with two same-typed `i64` counts, against `src/AGENTS.md` "Name your tuples" and r4 D3's "Named result types are used throughout".
  - [B3D-P05-B1-R1-F3](agent-review-findings.md#b3d-p05-b1-r1-f3--the-new-04-limits-rows-for-spacing-and-recheck-name-tests-that-do-not-pin-the-production-values) — Low (verification and limits rule). The new 04 Limits rows for spacing and recheck name tests that use copies (`BUILDING_LIKE`, `FAST_RECHECK`), so changing `BUILDING_REFRESH` fails nothing.
  - Optional [S1](agent-review-findings.md#b3d-p05-b1-r1-s1--optional-retire-the-04-limits-row-for-the-removed-coalesced-window): retire 04's stale "Desks per coalesced window" row.
  - Optional [S2](agent-review-findings.md#b3d-p05-b1-r1-s2--optional-give-the-k-2-fixture-a-document-with-non-zero-work): give the K-2 fixture one document with non-zero work, an active seat and an origin desk.
- **The recheck needs to cover:** the F1/F3 test changes, the F2 row structs (C-1/C-2 rerun), and the dispositions of S1/S2. The production logic reviewed here can be reused unless it changes.

### Process and instruction feedback

- **Mapping rows and decisions:** the r4 decisions specified values (backoff 1 s → 30 s; spacing 250 ms; recheck 30 s), but the mapping rows' decisive assertions named only behaviour. Tests then met the rows and left the values free (F1, F3).
  - **Candidate instruction:** when a decision or a Limits row states a number, its mapped assertion must reference the production constant, or fail when that constant changes.
- **D3's "Named result types are used throughout"** was applied at the port and not to the adapter's `query_as` rows (F2). A one-line grep for `Vec<(` over changed persistence files at self-review would catch this.

### Freshness check before returning

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the six exclusions after writing these records: `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7`. It matches.
- **Coordination:** rev 7, sha256 `eecf5b13…`, which equals the pin. No new p05 notice.
- **Evidence manifest:** valid against `6bb990ad…`, 8 PASS.

## B3D-P05-B1-R2 — Correction recheck of batch B1 (findings B1-R1-F1, F2, F3; S1, S2)

### Identity

- **Date:** 2026-12-05.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Task [TASK.md](TASK.md) ("B1-R1 corrections", the last Decisions log entry, mapping rows A-4, B-h, K-2 and D-2, and the Contract impact rows). Review [REVIEW.md](REVIEW.md). Findings [agent-review-findings.md](agent-review-findings.md).
- **Batch and stage:** B1; correction recheck by finding ID. The 05D final gate is still pending, after acceptance.
- **Reviewer:** Opus 5.5 / xhigh (`B3D-G04/r2`), the same session as R1.
- **Commits:** HEAD and review base `afdbc381658ca21548440fafa55c839aef8a59a0`; nothing committed.
- **Artifact digest:** `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`, recomputed with the six exclusions; it matches.
  - The coordinator first sent `203f7e3b…`, which I also matched at the start.
  - The only delta from it is the untracked learning `.trail/learnings/2026-12-05-a-scheduler-test-cannot-show-the-mac02.md`. I read it; it describes the F3 spacing reasoning and the F1 backoff cause accurately.
- **Gate decision:** unchanged, `logs/B3D-P05-G1-r4.decisions.md`.
- **Coordination:** rev 7, sha256 `eecf5b13…`, which equals the new pin `logs/B3D-P05-B1-R2.coordination.md`. No p05 notice.
- **Evidence:**
  - `logs/B3D-P05-B1-R2.evidence.json` validates against `07b03e44…` (10 PASS).
  - The R1 manifest still validates against its own artifact `6bb990ad…` (8 PASS). Its pinned logs are kept, and the R2 logs use `p05-r2-*` names.

### Recheck by finding

- **B1-R1-F1 (backoff unasserted): fixed.**
  - B-h now uses server-side request times. It asserts the view's retries are at least 950 ms, then at least 1950 ms apart, and that after a frame the first retry of the next outage lands in [950, 3000) ms.
  - A node unit test pins `RECONNECT_MIN_MS` and `nextReconnectDelay` to [1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000].
  - The finding exposed a real defect: after a live outage the outage refresh's immediate reconnect cancelled the 1 s timer after the delay had already doubled, so the first view retry waited 2 s. The delay now doubles only when the view's timer fires (`building-view.js:1038-1047`).
  - I checked for loops: the only automatic page update in an outage is the once-per-outage refresh, `reconnectedFor` needs a live stream, and Building has no poll.
  - The mutation log shows that no doubling, no reset and immediate retry each fail B-h.
- **B1-R1-F2 (positional count tuples): fixed.**
  - There are three `sqlx::FromRow` row structs, and their field names match the SQL aliases. The SQL text is unchanged.
  - C-1 and C-2 still distinguish agents from seats and runs from agents.
- **B1-R1-F3 (04 Limits not pinned): fixed.**
  - A test asserts `BUILDING_REFRESH` equals {250 ms, 250 ms, 30 s}.
  - The debounce and recheck test runs on it with exact times: 250 ms, and 30.25 s after construction, which I traced on the paused clock.
  - `FAST_RECHECK` derives from it. The 04 rows name these tests.
  - The spacing test keeps `spacing: 1 s`. I accept the reason: the scheduler marks a wake that arrived during a read as pending only when `next()` runs after `finished()`, so with debounce equal to spacing the two bounds coincide.
- **B1-R1-S1: adopted.** The coalesced-window row is removed, with an amendment note under the table.
- **B1-R1-S2: adopted** through the K-1 document as the third fixture case, "every work value". I read the re-exported fixture: three cases, the third with non-zero counts, an origin desk and seats `[true, false]`. K-2 now requires such a document.

### Change-set check

I compared the R2 tree with what I reviewed in R1. The production deltas are:

- `building-view.js`: the exported `RECONNECT_MIN_MS`, the pure `nextReconnectDelay`, and the `scheduleReconnect` body;
- `persistence/building.rs`: the row structs;
- `building_events.rs`: `BUILDING_REFRESH` is `pub(super)`;
- `building.rs`: `pub(crate) mod building_tests`, still `#[cfg(test)]`.

The scheduler's production code in `live_updates.rs` is unchanged; only its tests changed. The remaining deltas are tests, the fixture export, the 04 Limits table and the records.

Nit, not a finding: TASK.md's last Decisions log entry repeats its S1 and S2 bullets. It can be tidied at handoff.

### Checks I ran (fixture-isolated; logs under `logs/`)

- `set -a && . ./.env && set +a && SQLX_OFFLINE=true cargo test --lib -- building_events live_updates ui_run_counts structure_key_ignores_work building_floor_work_matches building_floor_read_past building_projection_caps` → **32 passed, 0 failed**, including `the_building_stream_timing_is_the_one_its_limits_list`, the rebased debounce/recheck and spacing tests, C-1, C-2 (through the F2 row structs) and K-1. Log `logs/B3D-P05-B1-R2.review-rust.txt`.
- `node --test scripts/tests/building-pathfinding.test.mjs` → **5 passed**, including `stream_reconnect_backoff_doubles_from_one_second_to_a_thirty_second_cap`. Then `DEPARTMENT_BROWSER_FIXTURES=/Users/mac02/.claude/jobs/3c1cfd17/tmp/departments-browser node --test scripts/tests/departments-browser.mjs` → **32 passed, 0 failed**, against the re-exported shared fixtures, read-only. The run includes B-h with its gap and reset assertions (14.5 s) and K-2 on three cases. Log `logs/B3D-P05-B1-R2.review-browser.txt`.
- I relied on the author's logs for the remaining checks (fmt, offline check, clippy, query plan, docs check and inventory: `logs/p05-r2-*`). Each records exit 0 or PASS. Not run: the 05D final gate.

### Outcome

- **PASS for batch B1 at artifact `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`.**
  - B1-R1-F1, F2 and F3 are fixed; S1 and S2 are adopted. No new finding.
  - Together with R1's review of the unchanged production logic, B1 (05A–05D) meets the plan and gate r4.
- **What this PASS does not cover:** the 05D final gate (fmt, offline compilation, clippy, fresh-DB migrations, the full DB suite, `stack-budget.sh`, CSS, departments, run-counts and pathfinding browser tests, query plan, docs check, content policy, `scripts/check.sh`). The scheduler in `live_updates.rs` counts as shared code, so the full suite is required.

### Process and instruction feedback

- **Asserting a number found a bug:** F1 asked only for an assertion on the backoff numbers, and measuring server-side request times found a real defect: the first 1 s step was skipped. Counting reconnects had hidden it.
  - **Candidate instruction:** for timer- or backoff-driven behaviour, assert the intervals from server-side timestamps or the fake clock, not only that the event happened.
- **The corrections stayed in scope:** one production behaviour change (F1), recorded with a mutation log, and no unrelated edits.

### Freshness check before returning

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the six exclusions after writing these records: `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`. It matches the updated assignment.
- **Coordination:** rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`, identical to `logs/B3D-P05-B1-R2.coordination.md`. No new p05 notice.
- **Evidence:** `B3D-P05-B1-R2.evidence.json` is valid against `07b03e44…` (10 PASS).
- **My checks:** 32 Rust tests passed, 5 node unit tests passed and 32 browser tests passed (logs `B3D-P05-B1-R2.review-*.txt`). The 05D final gate was not run.

## B3D-P05-B1-R3 — Affected recheck: concurrent-writer delta and the 05D final-gate evidence

### Identity

- **Date:** 2026-12-06.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Task [TASK.md](TASK.md) (Check results → "Final gate", "Concurrent writer"). Review [REVIEW.md](REVIEW.md). Findings [agent-review-findings.md](agent-review-findings.md).
- **Batch and stage:** B1; affected recheck after R2's PASS at `07b03e44…`.
- **Reviewer:** Opus 5.5 / xhigh (`B3D-G04/r2`), the same session.
- **Commits:** HEAD and review base `afdbc381658ca21548440fafa55c839aef8a59a0`; nothing committed.
- **Artifact digest:** `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`, recomputed with the six exclusions; it matches.
- **Coordination:** rev 7, sha256 `eecf5b13…`, which equals the pin `logs/B3D-P05-FINAL.coordination.md`.
- **Evidence:** `logs/B3D-P05-FINAL.evidence.json` validates against `78598571…` (10 PASS, 7 FAIL, 1 NOT EXERCISED).

### The concurrent-writer delta (not p05 work)

- **Scope check.** I listed every file newer than R2's last artifact file (`.trail/learnings/2026-12-05-a-scheduler-test-cannot-show-the-mac02.md`), excluding `target/`, `.git/`, `node_modules/`, `.trail/cache/` and the p05 records. The only files are:
  - the three foreign learnings;
  - `plan/blueprint-integration-portability/` (4 files) and `plan/builder-workflow/` (4 files);
  - the three edited `plan/01-eval-sandbox-companies/` files;
  - `src/main.rs`, plus `src/lib.rs` and `tests/source_modules.rs`, which `git diff --quiet HEAD` confirms equal HEAD;
  - gitignored plugin build outputs under `integrations/cloudroom-plugin/{build-tests,dist}`, written by the gate's plugin step and outside the digest (`git check-ignore`).

  No p05 production, test or fixture file is newer than R2's freeze.
- **`src/main.rs`.** `git diff HEAD` shows only `NO_BACKWARD_COMPATIBILITY_NOTES` entries: p05's `plan/building-3d/05-review-fixes.md`, which is intact, and the eight new `blueprint-integration-portability`/`builder-workflow` paths. Each of the eight files carries the no-backward-compatibility note, as the root AGENTS.md requires. The edit is a constant list, so the library and its tests are unaffected.
- **Combined integration effects.** The delta is documentation and a startup-warning list. Nothing in it touches the Building stream, the browser view, the SQL, the scheduler or any p05 test input.
  - The integration docs check now counts 229 startup reset notices (221 before, plus 8).
  - The only process consequence is at commit time: the `src/main.rs` hunk now mixes p05's entry with the foreign entries, and the foreign files share the worktree. A p05 commit, once the user authorizes it, must stage p05's own line and files only, or coordinate with the other plan's owner.
- **Checks I reran on the delta** (`logs/B3D-P05-B1-R3.review-delta.txt`):
  - `cargo fmt --all -- --check`: exit 0;
  - `cargo test --locked --offline --bin open_bots`: 6 passed (the shell printed no exit status, but the `test result: ok` line confirms the pass);
  - `scripts/check-integration-docs.py`: PASS, 229 notices;
  - `src/lib.rs` and `tests/source_modules.rs` equal HEAD.
  - The author's clippy `-D warnings` run after the edit is in `logs/p05-final-foreign-delta.txt`.

### The final gate: classification checked against the logs

- **How it ran.** The run is `logs/p05-final-check-script.sh`: `scripts/check.sh` with the eight external-service gates replaced by NOT RUN lines, on a fresh database. The summary (`p05-final-check.txt:13007-13042`) matches the manifest.
- **Affected checks: PASS.**
  - Static checks: formatting, fetch locked, offline compilation, clippy.
  - Fresh-DB migrations, SQLx metadata against the migrated schema, compile tests.
  - DB-backed suite: 3032 s, PASS.
  - Fixture producers, stack budget (2048 KiB) and lease budget.
  - Generated CSS; Frontend protocols, which include `building-pathfinding.test.mjs` with the backoff unit test.
  - Integration documentation; query plan (`p05-final-query-plan.txt`).
- **Browser protocols: FAIL in the gate, then PASS on rerun; I accept the rerun.**
  - The gate's run had 52 tests, 42 passed and 10 failed. All 10 failures are `browserType.launch: ENOSPC … mkdtemp` (10 matches), and each test failed in under 2 ms, before any page loaded. So this was the environment (disk full), not test behaviour. The disk now has 415 GiB free.
  - The rerun of the same 15 files on the gate's own exported fixtures passed 52/52, exit 0 (`p05-final-browser-rerun.txt`). My R2 run of `departments-browser.mjs` on the same p05 code also passed 32/32.
  - Records nit: TASK.md says "11 departments tests failed"; the log shows 10.
- **Unrelated FAILs: each classification holds.**
  - **Blueprint hold budget.** `blueprint_apply_timing_each_kind_stays_under_its_cost_budget` fails on "Removals" per-unit cost: 9.05 ms in the gate and 8.10 ms in the rerun, against the 8 ms budget. It fails the same way at HEAD in a clean temporary worktree: 9.59 ms, with 5740 tests filtered out, which is HEAD's count (`p05-final-blueprint-head.txt`). That temporary worktree is no longer listed by `git worktree list`. p05 touches no blueprint or department persistence code.
  - **Patch whitespace.** Only `plan/building-3d/phases/p01/docs/logs/p01-b1-query-plan.txt` and `p01-b1-r2-query-plan.txt` (blank line at EOF). These are p01 records, not p05's. They will still fail a whitespace check when the plan is committed; see the handoff remark below.
  - **Retained workflow evidence.** `evidence hash mismatch: logs/11A-P02-mutation.txt`. I reproduced it directly with `check-evidence.py` on `plan/.archive/departments/11-access-rules/phases/p02/docs/logs/*.evidence.json`. `git status` shows no working-tree change under `plan/.archive/`, and the file is committed in `e5a4d66a`. Pre-existing at HEAD.
  - **Transport abstraction boundary.** `scripts/transport-boundary-check.sh:14` exits 2 without a `rg` binary. `/bin/bash -c 'command -v rg'` finds none on this machine; `rg` exists only as a shell function from the Claude shell snapshot. The scripts are unchanged by p05. Environment.
  - **Query statistics prerequisites.** `unrecognized configuration parameter "pg_stat_statements.track"`: the extension is not preloaded in the local Postgres. Environment.
  - **Reproducible plugin package.** `use the pinned Node runtime`: v26.13.1 against v24.21.0. Environment.
  - **NOT EXERCISED:** the eight external-service gates. CI runs them.
- **Observation (pre-existing, not p05).** The browser stage hung for about 6 h because `setup()` in `departments-browser.mjs` starts its HTTP server and then calls `chromium.launch()` with no cleanup if the launch throws (`departments-browser.mjs:104-105`). HEAD has the same order (`git show HEAD:…` lines 75-76). This is logged as optional R3-S1.

### Outcome

- **PASS for batch B1 at artifact `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`.**
  - The concurrent-writer delta is not p05 work and has no integration effect on p05.
  - Every p05-affected final-gate check passes; the browser stage passes on its rerun after an environment failure.
  - Each of the six unrelated FAILs is environmental or pre-existing at HEAD, as classified.
  - No actionable finding. One optional suggestion: [B3D-P05-B1-R3-S1](agent-review-findings.md#b3d-p05-b1-r3-s1--optional-close-the-browser-test-server-when-the-browser-fails-to-launch).
- **Handoff remarks (no finding):**
  - The p05 commit must exclude the foreign delta, including the eight foreign `main.rs` entries.
  - The p01 log whitespace will fail the patch-whitespace check at commit time unless those files are trimmed or excluded. That is p01's record, outside p05's scope.
  - Correct "11" to "10" in TASK.md's browser line.

### Freshness check before returning

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the six exclusions after writing these records: `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`. It matches.
- **Coordination:** rev 7, sha256 `eecf5b133e30b7e69b5f82710fc1f0c7fc10f1d5f0d81c8e97cc968f91226567`, identical to `logs/B3D-P05-FINAL.coordination.md`.
- **Evidence:** `B3D-P05-FINAL.evidence.json` is valid against `78598571…` (10 PASS, 7 FAIL, 1 NOT EXERCISED).

## B3D-P05-B1-R4 — Recheck of B3D-P05-B1-R3-S1 (implemented at the user's request)

### Identity

- **Date:** 2026-12-06.
- **Workflow and records:** `implement-opus-reviewed-2_4`. Review [REVIEW.md](REVIEW.md). Findings [agent-review-findings.md](agent-review-findings.md).
- **Batch and stage:** B1; recheck of an optional suggestion after R3's PASS at `78598571…`.
- **Reviewer:** Opus 5.5 / xhigh (`B3D-G04/r2`), the same session.
- **Commits:** HEAD and review base `afdbc381658ca21548440fafa55c839aef8a59a0`; nothing committed.
- **Artifact digest:** `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`, recomputed with the six exclusions; it matches.
- **Coordination:** `COORDINATION.md` is now **rev 8**, sha256 `57d17708…`, which equals the pin `logs/B3D-P05-B1-R4.coordination.md`.
  - The only diff from rev 7 is the revision number and the p05 row and status line, now "`accepted in phase`, `B3D-P05-B1-R3`, `78598571...`".
  - That line names the R3 artifact. The artifact has since moved to `4aa793ad…`, so the root needs to restamp it after this round.
- **Evidence:** `logs/B3D-P05-B1-R4.evidence.json` validates against `4aa793ad…` (2 PASS).

### Change-set check

- **Changed files.** Only two non-record files are newer than R3's final evidence: `plan/building-3d/COORDINATION.md` (excluded from the digest) and `scripts/tests/departments-browser.mjs`. I excluded the gitignored plugin build outputs from that listing.
- **The hunk** (`departments-browser.mjs:105-110`). `chromium.launch().catch(async error => { await new Promise(resolve => server.close(resolve)); throw error; })`, with a comment.
  - The server opens at `:104` and is closed on a failed launch before the error is re-thrown.
  - A successful launch is unchanged, and `close()` still closes both the browser and the server.
  - `setup()` is the file's only `listen` and only `chromium.launch`.

### Checks I ran (`logs/B3D-P05-B1-R4.review-browser.txt`)

- **Forced launch failure** (`PLAYWRIGHT_BROWSERS_PATH` pointed at an empty temp directory, `timeout 120`): exit 1 after 1 s, with 32 tests, 1 passed (K-2, which needs no browser) and 31 failed with `browserType.launch: Executable doesn't exist`. The file no longer hangs.
- **Normal suite** on the shared fixtures, read-only: 32/32, exit 0.
- **Reverted-fix control:** the author's control, with the fix reverted and the run killed at 180 s, is in `logs/p05-r4-launch-failure.txt`. I did not repeat it, because it would mean editing a project file.

### Outcome

- **PASS for batch B1 at artifact `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`.**
  - B3D-P05-B1-R3-S1 is adopted and verified. No new finding.
  - The same latent hang in nine suites outside p05 has been reported to the user and is not a p05 finding.
- **Handoff:**
  - Restamp the COORDINATION rev 8 acceptance line from `78598571…` to `4aa793ad…`.
  - The R3 handoff remarks still stand: separate the other session's delta at commit time, and fix the p01 log whitespace.

### Freshness check before returning

- **Branch and HEAD:** `plan08_ph1` at `afdbc381658ca21548440fafa55c839aef8a59a0`, unchanged.
- **Artifact digest:** recomputed with the six exclusions after writing these records: `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`. It matches.
- **Coordination:** rev 8, sha256 `57d17708f8be02616a8d90bacab7faa8ed5ae1049ec2ab0fd8983399c2fde2b0`, identical to `logs/B3D-P05-B1-R4.coordination.md`.
- **Evidence:** `B3D-P05-B1-R4.evidence.json` is valid against `4aa793ad…` (2 PASS).
