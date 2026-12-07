# p05 agent review findings (`implement-opus-reviewed-2_4`)

Shared findings log for phase `p05` of plan `building-3d`. Review-round notes:
[agent-review-notes.md](agent-review-notes.md). Task record: [TASK.md](TASK.md). Review record:
[REVIEW.md](REVIEW.md).

---

## B3D-P05-G1-R1-F1 — A lag or `Resync` pass with no visible change emits nothing; contradicts the requirement and existing tests

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 (05A–05D) · stage: architecture gate `B3D-P05-G1`, decision revision r1 · round note `B3D-P05-G1-R1` · reviewer Opus 5.5 / xhigh (user-authorized substitute for Fable / medium, `B3D-G04/r2`) · phase `p05` · worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1` · HEAD `afdbc381658ca21548440fafa55c839aef8a59a0` · artifact `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263` · decision text `logs/B3D-P05-G1-r1.decisions.md` (sha256 `9b13d1d7…`).
- **Classification:** actionable defect · **Medium** · architecture / requirements. Originates in the gated decision (D1.3 + D1.4), not in an implementation.
- **Evidence:**
  - D1.3 merges `Wake::Lagged` (broadcast lag or `Resync`) and the recheck tick into one `Pass {full: bool}`. D1.4 then makes every full read's emission diff-based: `floor` only when structure, summary or open-floor counts differ (or > 20 desks differ), otherwise `desk` events, otherwise nothing. A `Resync` or lag that finds nothing changed therefore emits no frame.
  - The requirement says the opposite. 05A focused checks: "Existing stream tests still pass: lag and Resync send `floor`". 03A.4: "`floor` … sent on `Wake::Lagged`". 03 focused checks: "lag and `Resync` send `floor`". `docs/departments.md:431-433`: "initial connect, reconnect, lag, … send a `floor` event". D1's own failure-mode list says "lag or `Resync` cause a full read and a `floor` event". So the decision contradicts itself as well as the plan.
  - Three existing DB-backed tests in `src/adapters/http/routes/building_events_tests.rs` would fail under D1.4 as written. `Frames::next` panics when no frame arrives within its timeout.
    - `building_stream_resync_and_broadcast_lag_send_floor_event` (lines 537–579): `Resync` right after the first frame, with no data change, must yield `floor`.
    - `building_stream_non_inspector_gets_no_work_and_revocation_sends_floor_then_suppresses_desks`, member part (lines 589–620): a run on a desk the member cannot inspect, then `Resync`. Nothing the member can see changes.
    - The same test, revoked-manager part (lines 679–695): a run on the now-uninspectable desk, then `Resync`. This uses `floor` as an ordering fence, and nothing visible changes.
  - The decision cannot be implemented as written without weakening these tests, which the plan forbids ("still pass"). D1.3's single boolean cannot tell lag from the recheck, and 05A.3 wants the recheck to stay diff-based ("`desk` events otherwise").
- **Required change:** carry the reason in the pass, for example `Pass { lagged: bool, recheck: bool }` or an enum. A lag or `Resync` pass sends an unconditional `floor` and resets `current`, as 03A.4 and the existing tests require. The recheck, an access-key change and a > 20 escalation stay diff-based. Amend D1.1/D1.4 and the failure-mode bullet to match, and map the three existing tests explicitly in the acceptance mapping.
- **Instruction lesson:** cause: the decision folded two triggers with different contracts into one flag without re-checking the "existing tests still pass" list. Candidate (author-side, plan/gate scope): when a gated decision merges trigger paths, list every existing test that asserts on one of those triggers in the acceptance mapping, with its expected frame. Evidence: this finding.
- **Resolution history:**
  - 2026-12-05 — open (raised against r1).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2` against r2** (`logs/B3D-P05-G1-r2.decisions.md`, sha256 `bfe34c38…`; artifact `c699a50b…` unchanged): **fixed in the decision.**
    - D1.3 now returns `Pass { resync, recheck }`.
    - In the D1.4 table, `resync` sends an unconditional `floor`, and a `recheck` without `resync` is compared by D1.2.
    - The failure-mode list now agrees ("lag or `Resync` always sends `floor`").
    - Mapping row A-3 names the three existing tests. I traced each against r2:
      - Resync and broadcast lag: a `resync` pass sends `floor`.
      - Non-inspector: the member's run wake is filtered (the mirror has no inspectable drawn desks), and the `Resync` sends `floor`.
      - Revoked manager: run2's wake leads to a work read, the access key differs, the full read's D1.2 key differs (work presence goes from `Some` to `None`), so `floor` is sent. run3 is filtered, and the `Resync` sends `floor`.
      - Membership removal: `scope()` returns NotFound and the stream ends.
    - All pass by inspection. Execution is still owed by the batch.


---

## B3D-P05-G1-R1-F2 — The structure key leaves out the office contents the scene draws, so people, lead and prop changes never reach the scene while the stream is live

- **Context:** as F1 (gate `B3D-P05-G1` r1, round `B3D-P05-G1-R1`, artifact `c699a50b…`).
- **Classification:** actionable defect · **Medium** · architecture / requirements. Originates in the gated decision (D1.1/D1.4 `structure`, D2.2 structure key, combined with D2.2.1 and D2.3).
- **Evidence:**
  - The server key (`FloorSnapshotState`, `src/adapters/http/routes/building_events.rs:88-111`) is units (id, archived) → desks (id, readable, inspectable, seat agent ids). D2.2 adopts the same key in the browser.
  - The scene draws more than that from each office. `assets/building/scene-kit.js:628-666` places the bookcase, rack and cabinet from `unit.props`, a lead figure from `unit.lead` (robot or person by `lead.kind`), and a standing figure for each `unit.people` entry.
  - Under r1 these changes are lost while the stream is live:
    - A lead or prop change alters neither the structure key, nor `BuildingSummary`, nor the open-floor counts. D1.4 never emits for it.
    - A person joining or leaving changes `floors[open].people`, so the summary differs and a `floor` event is sent. D2.2.3 then adopts it in place without `rebuildScene()`, so the figure is never drawn.
    - D2.2.1 drops page documents for the same floor while live, and D2.3 removes the 30 s poll. Even **Refresh** therefore leaves the scene as it was, while the list shows the server's fresh HTML.
    - The scene recovers only on a floor change, a different structure-key change, or a tab hide and show.
  - Requirements this misses:
    - 03A.7 names "a new department, desk **or member**" as a structure change that "appear[s] … on the next `floor` resync".
    - 05A.5 says the recheck's full read catches structure changes.
    - 05B.4 wants the list fallback to show the same as the scene.
  - In p04 the page poll redrew these every 30 s. That was the F2 rollback bug, but it did deliver them. p05 removes that path and gives the stream no replacement.
- **Required change:** define one structure key, used identically on the server (D1.1/D1.4) and in the browser (D2.2). It is the open floor's units with the work-derived fields removed (`desk.work`, `seat.active`, the open-work counts), or at least the current key plus each unit's people ids, lead (principal id and kind), props and `inspects`. Any difference sends a `floor` event, rebuilds the scene and triggers the D2.4 region refresh. Add a recheck stream test (a lead or member change produces a `floor` event) and a browser assertion (`scene_builds` increments and the figure is present).
- **Instruction lesson:** hypothesis: the plan text ("the same key the server uses in `FloorSnapshotState`") was taken as the full definition without checking what the renderer actually draws. Candidate (plan/gate scope): a structure key that decides whether to re-render must be derived from the renderer's inputs, not from an existing server struct. Evidence: this finding.
- **Resolution history:**
  - 2026-12-05 — open (raised against r1).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2` against r2**: **fixed in the decision.**
    - D1.2 defines one structure key, used on both server and browser: the whole projection with work reduced to presence. It includes every office field (people, lead, props, `inspects`, …), every desk field, the seats, and the floor list with its structural counts.
    - Changes outside work now reach the browser:
      - The recheck's full read compares the key and sends `floor`.
      - D2.2 rebuilds the scene when the key differs and refreshes the region if the page document differs too.
      - A Refresh while live with a different key reconnects the stream, and its first frame decides.
    - Mapping row A-8 (member added or lead changed, through the recheck) and row B-f (added person: `scene_builds` +1, exactly one region request) test it.
    - The scene also uses other floors' `agents`/`offices` for its storey lights (`scene-kit.js:495, 848`), so keeping the building's structural counts in the key is justified.


---

## B3D-P05-G1-R1-F3 — Without the poll, a stream refused once on reconnect never recovers; Refresh does not reconnect it either

- **Context:** as F1.
- **Classification:** actionable defect · **Medium** · architecture / liveness. Originates in the gated decision (D2.1/D2.3 together with D1.6's "EventSource reconnects"). It makes a pre-existing p03/p04 client gap consequential.
- **Evidence:**
  - D1.6 says that on a read error the server warns, ends the stream, and "EventSource reconnects". The reconnect re-runs the handler's initial `scope()` + `building()` read. If that fails, the handler returns a non-200 (`?` → 500). A deploy can also produce a proxy 502/503. Per the EventSource standard, a non-200 or non-`text/event-stream` response fails the connection: `readyState` becomes `CLOSED` and the browser makes no further attempts.
  - `assets/building/building-view.js:903-933`:
    - `onerror` keeps `eventSource` set and has no retry for `CLOSED`.
    - `connectStream(url)` returns early when `eventSource && state.streamUrl === url` (line 905).
    - A page update for the same floor therefore cannot reconnect, and neither can **Refresh** or a selection on the same floor.
  - D2.3 removes the 30 s poll on Building. The view, which the stream owns, stays frozen until a floor change, navigation or tab hide and show. Meanwhile the shell keeps showing "Live updates paused. Reconnecting…" (`src/adapters/http/pages/mailbox.rs:350-363`), which is not true.
  - The existing browser recovery case does not exercise this. `scripts/tests/departments-browser.mjs:991-996` turns `sseDrop` off as soon as the paused notice shows, about 1 s after the drop, which is likely before Chromium's default reconnect delay, so the fixture's 503 branch (lines 74–76) is probably never reached. No test asserts recovery after a non-200 reconnect.
- **Required change:** D2 must state a recovery rule for a stream that has failed permanently. Examples:
  - when `error` fires with `readyState === CLOSED`, reconnect with bounded backoff;
  - have `connectStream` replace a `CLOSED` source even when the URL is unchanged, so Refresh and page updates restore it;
  - resume the 30 s poll only while the Building stream is not live.

  Add a browser check in which the SSE endpoint answers 503 for longer than the reconnect delay and then recovers. The view must become live again (a `floor` frame is applied) without a floor change.
- **Instruction lesson:** candidate (`src/adapters/http/AGENTS.md`, "Make partial-page updates race-safe"): a hand-built `EventSource` that replaces polling needs an explicit rule for a failed connection (`readyState === CLOSED` after a non-200), because unlike the htmx SSE extension it does not retry. Evidence: this finding. The cause of the gap is a hypothesis: the plan assumed the stream is always alive ("the stream and its recheck replace the poll").
- **Resolution history:**
  - 2026-12-05 — open (raised against r1).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2` against r2**: **fixed in the decision.**
    - D2.5 handles `error` with `readyState === CLOSED`: it reconnects with backoff from 1 s up to 30 s, and the first frame resets the backoff.
    - `connectStream` replaces a `CLOSED` source even for the same URL, so Refresh and page updates reconnect at once.
    - Mapping row B-h: the SSE endpoint answers 503 for longer than the reconnect delay, and the view then becomes live again without a floor change.
    - An optional follow-up on access loss and logout is [B3D-P05-G1-R2-S1](#b3d-p05-g1-r2-s1--optional-a-permanently-refused-stream-could-trigger-one-region-refresh-so-a-404-or-logout-is-handled).


---

## B3D-P05-G1-R1-F4 — The automatic refresh in D2.4 can override a user's navigation that is still loading

- **Context:** as F1.
- **Classification:** actionable defect · **Low** · architecture / correctness (partial-page race). Originates in the gated decision (D2.4).
- **Evidence:**
  - D2.4 answers a `dw:building-structure` event with one unconditional `refresh('refresh')`.
  - In `src/adapters/http/pages/department_workspace/workspace.js:34-44`, only `kind === 'poll'` is held back while `dw.busy` or `dw.searchPending`. A `'refresh'` sent during a user navigation:
    - requests `dw.root.dataset.dwCurrent`, the URL from before the navigation;
    - increments `dw.generation` (line 176);
    - is sent under `hx-sync="#department-workspace:replace"` (`pages/department_workspace/mod.rs:554`), which aborts the navigation request.
  - The navigation response is then dropped by the generation check (line 186), and the region shows the old URL. The user's click is lost.
  - `src/adapters/http/AGENTS.md` ("Make partial-page updates race-safe"): the last user intent wins. A refresh triggered by the stream is not a user intent.
- **Required change:** in D2.4, when `dw.busy` or a search is pending, defer the structural refresh until the request in flight completes. Then refresh the then-current URL, or skip the refresh if that response was read after the `floor` event. Add a browser check: hold a navigation request, push a `floor` event that changes the structure, release the request, and confirm the navigation wins.
- **Instruction lesson:** candidate (`src/adapters/http/AGENTS.md`): region refreshes that a server event triggers must never preempt an accepted user navigation; queue them behind it. Evidence: this finding.
- **Resolution history:**
  - 2026-12-05 — open (raised against r1).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2` against r2**: **fixed in the decision.**
    - D2.4 queues the refresh while `dw.busy` or a search is pending, issues it from `htmx:afterRequest` for the then-current URL, and collapses repeated dispatches into one.
    - A user navigation is therefore never aborted.
    - Mapping row B-g holds the navigation, pushes a structural `floor` event, and releases the navigation: the navigation's selection must apply, with one queued refresh after it.


---

## B3D-P05-G1-R1-F5 — When the stream moves to a different floor, the list, lift and header keep showing the old floor

- **Context:** as F1.
- **Classification:** actionable defect · **Low** · requirements. Originates in the gated decision (D2.4's "on the same floor" restriction).
- **Evidence:**
  - D1's failure-mode list includes "the floor clamps differently after the building shrinks … a `floor` event with the new index is sent". D2.2.2 rebuilds the scene for that new floor.
  - D2.4 dispatches the region refresh only for a structure change "on the same floor". The page-rendered list fallback, lift highlight and header (`pages/department_workspace/building.rs:215-243`) keep showing the floor that no longer exists until the user acts. There is no poll (D2.3).
  - Without WebGL the list is the whole view. `syncFloorDom` updates only desk items it finds in the list, so the new floor's work is never shown.
  - 05B.4: one region refresh "so the list fallback shows the same desks as the scene".
- **Required change:** also dispatch `dw:building-structure` when a stream `floor` event changes the floor index. This cannot loop: the refreshed page resolves the same clamp, its `data-dw-building-events` URL carries the new floor, and the result falls under D2.2.1 or reconnects once. Assert the refresh happens once in the browser check for 05B.4.
- **Instruction lesson:** cause unknown (likely an over-narrow loop guard). No instruction change is supported.
- **Resolution history:**
  - 2026-12-05 — open (raised against r1).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2` against r2**: **fixed in the decision.**
    - The D1.2 key includes the floor index.
    - A stream `floor` event with a new index therefore differs from both `state.doc` and the page document, so the scene is rebuilt and the region refreshed once. The refreshed page then carries the new stream URL and reconnects once.
    - Mapping row B-f includes "changed floor index".


---

## B3D-P05-G1-R1-F6 — The D2 verification plan tests only the "live" branch of the new ownership protocol

- **Context:** as F1.
- **Classification:** actionable defect · **Low** · verification (the gate's verification plan, `TASK.md` "Acceptance mapping" rows F2/05B.1–2, 05B.3, 05B.4).
- **Evidence:**
  - D2.1/D2.2 add a state machine: live versus not live, same floor versus different floor, and structure key changed or not. The mapping exercises only "page update with older work while live", `scene_builds`, the absence of the poll, and adding a desk.
  - These branches are not mapped:
    - a page document that arrives **before the first frame** is adopted, and the first frame then wins;
    - after a stream **error**, a page update is adopted;
    - a page document for **another floor** is adopted while live.
  - If "live" were never cleared on error, the browser would keep its document for good. No mapped test would fail.
  - D2.4's no-loop claim needs "exactly one region request over N seconds". The 05B.4 row says only "one region request".
  - `src/adapters/http/AGENTS.md` asks a new partial-page protocol to test reads that complete out of order. Only one order (the stream newer than the page) is covered.
- **Required change:** add these rows with their decisive assertions:
  - (a) after an injected stream error, Refresh adopts the page's desk state;
  - (b) a page update held until before the first frame is adopted, and the first frame's desk state then wins;
  - (c) a stream `floor` event that changes the structure produces exactly one region request over at least 35 s of page clock.
- **Instruction lesson:** none beyond `references/verification-contracts.md` (select cases that tell the branches apart). Evidence of recurrence: none yet.
- **Resolution history:**
  - 2026-12-05 — open (raised against r1).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2` against r2**: **fixed.** Mapping rows B-b (before the first frame), B-c (after a stream error), B-d (another floor while live), B-f (exactly one region request over ≥ 35 s), B-g and B-h, plus B-i (in place), cover the branches that were missing in r1. r2 adds a new branch (live, same floor, key differs → reconnect) that has no row; this is recorded separately as [B3D-P05-G1-R2-F1](#b3d-p05-g1-r2-f1--the-new-reconnect-branch-and-the-no-loop-premise-have-no-decisive-check-and-the-contract-impact-table-predates-r2).


---

## B3D-P05-G1-R1-F7 — The D3 consistency claim has no test case that could break it

- **Context:** as F1.
- **Classification:** actionable defect · **Low** · verification (TASK mapping row 05C.2; decision D3.2 and its "Consistency" paragraph).
- **Evidence:**
  - D1.1/D1.4 rely on the work read's open-floor counts (summed from per-desk rows) equalling the full read's D3.2 aggregate for the same database state. If they differ, the open floor's counts swap back and forth between the values in work-read `desk` events and recheck `floor` events, and an extra `floor` event follows every recheck.
  - D3.2 asks for **one** statement that returns both open runs and distinct working agents. A straightforward join to `unnest(version.agent_ids)`:
    - counts a run once per agent of its version;
    - drops runs whose version has `agent_ids = '{}'`. That is permitted: `workflow_versions_agent_ids_check` only forbids NULL elements (`migrations/20260817000000_init_schema.sql:6132-6133`).
  - The per-desk statement (`BUILDING_OPEN_RUN_COUNTS_SQL`) has neither effect.
  - The mapping row "counts equal per-desk sums" names no fixture that would catch either effect, and it compares against per-desk sums rather than the production pair (`building_floor_work` against `building`).
- **Required change:** the 05C.2 database-backed test compares `DepartmentWorkspace::building_floor_work(...)` floor counts with `building(...)`'s open-floor summary for the same state. Its fixture includes a version with two agents, a version with no agents, and a run on an undrawn (7th) inspectable desk.
- **Instruction lesson:** none new (covered by `references/verification-contracts.md`).
- **Resolution history:**
  - 2026-12-05 — open (raised against r1).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2` against r2**: **fixed in the decision.**
    - D3.2 now uses two independent aggregates, full-joined on the grouping row:
      - runs are counted without fan-out over agents, and empty `agent_ids` are kept;
      - working agents are the distinct agents of the distinct `(floor, version)` pairs.
    - This equals the work read's union of active pairs per floor, built from `BUILDING_ACTIVE_SEATS_SQL`'s distinct `(channel, version)`.
    - Mapping row C-2 compares `building_floor_work` with `building` using a two-agent version, an empty-agent version and an undrawn desk.


---

## B3D-P05-G1-R1-S1 — Optional: when a `desk` event carries floor counts, update `current.summary` too

- **Context:** as F1.
- **Classification:** optional suggestion · Info · architecture.
- **Evidence:**
  - D1.1 tracks `summary` and the open-floor counts separately.
  - `applyDeskEvent` (`assets/building/building-view.js:830-837`) writes the event's counts into `state.doc.building.floors[floor]`.
  - If the server updates only its separate counts, `current.summary.floors[open]` lags behind the browser. The next full read then sends a redundant `floor` event. This is not a lost update, but D1.1's "every value in `current` equals what the browser received" is then only approximately true.
- **Suggestion:** update `current.summary.floors[open]` together with the open-floor counts whenever a `desk` event carries them, mirroring the browser.
- **Resolution history:**
  - 2026-12-05 — open (optional; no recheck required).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2`**: adopted.
    - D1.1 keeps `mirror: BuildingProjection`, which is replaced by `floor` events and patched by `desk` events exactly as `applyDeskEvent` does.
    - D1.2's third step ("patching still leaves it unequal → `floor`") makes every full-read pass leave the mirror equal to the new projection.
    - Implementation note for the batch review: today's `applyDeskEvent` does not write `state.doc.floor.open_work`/`working_agents` (`building-view.js:830-837`), so the browser must add that write to match the D1.1 patch list. Closed.


---

## B3D-P05-G1-R1-S2 — Optional: give the port's result tuples named fields (`src/AGENTS.md` "Name your tuples")

- **Context:** as F1.
- **Classification:** optional suggestion at the gate · Low · maintainability. The batch review will treat a literal tuple port as a rule violation.
- **Evidence:** D3.1 states the port result as `floors: Vec<(floor, agents, seats, people)>, building: (agents, seats, people)`. D3.2 leaves its result shape unstated. `src/AGENTS.md` ("Name your tuples") requires a struct with named fields for any tuple of three or more elements, or with two elements of the same type.
- **Suggestion:** name the record types in the port, for example `FloorStructuralCount { floor, agents, seats, people }`, `StructuralCount { agents, seats, people }`, and `FloorOpenWork { floor, open_runs, working_agents }`.
- **Resolution history:**
  - 2026-12-05 — open (optional).
  - 2026-12-05 — **recheck `B3D-P05-G1-R2`**: adopted. D3 names `DepartmentPlacement`, `BuildingStructuralCounts`, `FloorStructuralCount`, `StructuralCount`, `DeskPlacement`, `OpenWorkCounts`, `FloorOpenWork` and `OpenWorkTotals`. Closed.


---

## B3D-P05-G1-R2-F1 — The new reconnect branch and the no-loop premise have no decisive check, and the Contract impact table predates r2

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: correction recheck of architecture gate `B3D-P05-G1`, decision revision **r2** (`logs/B3D-P05-G1-r2.decisions.md`, sha256 `bfe34c38ff17200a93a0c97645640babd19149ce5eab1851c027507a0618b252`) · round note `B3D-P05-G1-R2` · reviewer Opus 5.5 / xhigh · phase `p05` · worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1` · HEAD `afdbc381…` · artifact `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`.
- **Classification:** actionable defect · **Low** · verification. It concerns the gate's verification plan: TASK.md "Acceptance mapping" as embedded in r2, and "Contract impact". It does not change any decision.
- **Evidence:**
  - **The new branch has no row.** r2 adds D2.2 "page update: live, same floor, key differs → keep `state.doc` and reconnect the stream; the first frame decides; if it still differs from the page, D2.4 refreshes once". No mapping row exercises it:
    - B-a is an older-work page update, where the key is equal;
    - B-d is another floor;
    - B-f is a stream-pushed structure change.
  - **The no-loop claim rests on two unchecked premises.** D2.4's argument is "a refresh needs a new stream frame whose structure differs from the page, which requires a new database change". That holds only if:
    - (i) the Rust key and the JavaScript `structureKey` are the same reduction, two hand-written copies of one decision (`src/AGENTS.md`, "One decision, one place");
    - (ii) a difference in work alone never changes the key.

    If the JavaScript copy left one reduced field unreduced (say a floor or building `open_work`, `seat.active`, or `origin_desks` inside `work`), every recheck `floor` event that carries new counts would differ from the page document and request a region refresh. The refreshed page would then differ from `state.doc` and reconnect the stream, whose first frame differs from the page again. That is a refresh-and-reconnect cycle driven by ordinary work changes, not by database structure. As written, B-a and B-i assert desk state and `scene_builds` but not "no new SSE connection and no region request". No row covers the Rust reduction either.
  - **Contract impact predates r2.** The "Contract impact (planned)" table still says "emission now diff-based", which `resync` no longer is. It has no rows for:
    - the structure key, implemented once in Rust and once in JavaScript;
    - the `dw:building-structure` event between `building-view.js` and `workspace.js`, with `dw.structureRefresh`;
    - the state attribute's new `live` and `scene_builds`, which browser tests read;
    - the D2.5 reconnect and backoff, and `connectStream`'s handling of a `CLOSED` source;
    - the stream's `mirror`/`FloorAccessKey`, and `BuildingStreamState` gaining `monitoring`.
- **Required change:** add these mapping rows and update Contract impact. No decision text needs to change.
  - (a) A browser row for "live, same floor, page key differs":
    - with a newer page: exactly one new SSE connection, and the pushed first frame equal to the page rebuilds with no region request;
    - with an older page: exactly one new SSE connection, and the first frame equal to `state.doc` gives no rebuild and exactly one region request.
  - (b) Extend B-a and B-i. Assert no new SSE connection and no region request over ≥ 35 s of page clock. The work change must touch every field D1.2 reduces: desk `work` including `origin_desks`, `seat.active`, the open floor's counts, another floor's counts, and the building totals.
  - (c) A Rust unit test of the D1.2 reduction: a change in work alone gives an equal key, and one change from each structure class (office people/lead/props/inspects, desk readable/name, seats, floor index, a floor's structural counts) gives a different key.
  - (d) Optional: a stream DB test in which the building shrinks below the open floor. The access key changes and a `floor` event arrives with the clamped index.
- **Instruction lesson:** candidate (gate scope, `references/verification-contracts.md` style). When a decision duplicates one rule across languages (here, a re-render key in Rust and JavaScript) and a no-loop or idempotence argument depends on it, the mapping needs a check that the copies agree on the cases that must not trigger. Evidence: this finding.
- **Resolution history:**
  - 2026-12-05 — open (raised against r2).
  - 2026-12-05 — **recheck `B3D-P05-G1-R3` against r3** (`logs/B3D-P05-G1-r3.decisions.md`, sha256 `35aca845…`; artifact `c699a50b…` unchanged): **fixed in the decision and mapping.**
    - (a) Row B-j covers the reconnect branch with an older and a newer page, each asserting one region request and one reconnect.
    - (b) B-a and B-i now assert no new SSE connection and no region request, and B-i changes every field the key reduces.
    - (c) Row K-1 is the Rust key-reduction test.
    - Row K-2 adds Rust/JavaScript byte parity, which I asked for as a premise.
    - The Contract impact table now has rows for the mirror, the two-language key, `dw:building-structure`, `live`/`scene_builds`, and D2.5 recovery.
    - The no-loop argument is now structural (the `refreshedFor`/`reconnectedFor` memos), and I verified it (note `B3D-P05-G1-R3`).
    - Remaining gap: K-2 as mapped runs in a step that comes before the fixture export, so it cannot exercise the parity check. That is tracked as [B3D-P05-G1-R3-F2](#b3d-p05-g1-r3-f2--k-2-is-mapped-to-a-test-step-that-runs-before-its-fixture-is-exported).
    - (d) is optional and not adopted; that is acceptable.

---

## B3D-P05-G1-R2-S1 — Optional: a permanently refused stream could trigger one region refresh, so a 404 or logout is handled

- **Context:** as B3D-P05-G1-R2-F1.
- **Classification:** optional suggestion · Low · UX / operability.
- **Evidence:**
  - An `EventSource` cannot see the HTTP status, so D2.5 handles a 404 (access lost), a 401 or login redirect (session ended) and a 503 the same way: it retries every 30 s indefinitely.
  - In p04 the 30 s page poll reached `workspace.js`'s `beforeOnLoad` handling (`workspace.js:188-203`), which redirects to `/login` or shows "Department unavailable". With D2.3 nothing on Building takes that path until the user acts. A logged-out or revoked tab keeps the stale view and the "Reconnecting…" notice while retrying forever.
  - No data leaks, and the load is bounded (one cheap request every 30 s per tab), so this is not a defect.
- **Suggestion:** when D2.5 sees `CLOSED`, also dispatch one region refresh with the `poll` kind, which is skipped while busy. The workspace's existing 401/403/404 handling then runs. If the page is fine, it is adopted (not live) and `connectStream` replaces the `CLOSED` source at once.
- **Resolution history:**
  - 2026-12-05 — open (optional).
  - 2026-12-05 — **recheck `B3D-P05-G1-R3`**: adopted in D2.5. On the first `CLOSED` after the stream was live, the view requests one region refresh through D2.4. This happens once per outage, and the next first frame resets it, so it cannot loop. Row B-k: a 503 closes the stream, the refresh is answered 404, exactly one region request follows, and the unavailable state is shown. Closed.

---

## B3D-P05-G1-R3-F1 — D2.2's two "key differs" page branches do not apply the page's selection or re-sync the list and lift

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: correction recheck of architecture gate `B3D-P05-G1`, decision revision **r3** (`logs/B3D-P05-G1-r3.decisions.md`, sha256 `35aca8454e65c084d764aa1d30d8d92eb1f506e149ce3c1c1eacf710940b09c7`) · round note `B3D-P05-G1-R3` · reviewer Opus 5.5 / xhigh · phase `p05` · worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1` · HEAD `afdbc381…` · artifact `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`.
- **Classification:** actionable defect · **Low** · requirements / correctness. Originates in the gated decision (r3 D2.2 page-update branches).
- **Evidence:**
  - r3 D2.2 lists three branches for a page update while live on the same floor:
    - key equal: keep `state.doc`, "apply only the page's selection, and re-sync the list and lift DOM from `state.doc`";
    - key differs and ≠ `reconnectedFor`: "keep `state.doc`, set `reconnectedFor`, and reconnect";
    - key differs and = `reconnectedFor`: "keep `state.doc`".
  - The last two never apply the selection or re-sync the DOM.
  - 05B.1 requires both for every page update while live on the same floor: "a page update for the same floor changes only the selection. The view then re-applies its state to the floor list and lift badges, because the page swap has just replaced them with server HTML."
  - Effect if implemented as written:
    - **Selection.** When the page's structure differs from the stream's (a structural change the recheck has not yet sent, or a lasting disagreement), a user's department selection on that floor is ignored by the scene.
    - **DOM in the "= `reconnectedFor`" branch.** No frame follows, so the list's work badges and the lift counts keep the page's work values. The stream owns that work while live.
  - In the reconnect branch the next first frame re-syncs the DOM, but not the selection, unless the selection was already applied.
- **Required change:** state in D2.2 that every page update while live on the same floor applies the page's selection and re-syncs the list and lift DOM from `state.doc`. The two "key differs" branches add only the reconnect decision. Add to B-j: a department selection made in the page update that triggers the reconnect is applied (`selection.department_id`), and in the "= `reconnectedFor`" case the list's work badges match `state.doc`.
- **Instruction lesson:** cause: branch-by-branch enumeration copied the shared action into only one branch. Candidate (gate scope): when a decision enumerates branches, list the actions common to all of them once, above the branches. Evidence: this finding.
- **Resolution history:**
  - 2026-12-05 — open (raised against r3).
  - 2026-12-05 — **recheck `B3D-P05-G1-R4` against r4** (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`; artifact `c699a50b…` unchanged): **fixed in the decision.**
    - D2.2 now states once, for the whole "live and same floor" page branch, that the view keeps `state.doc`, applies the page's selection (`data-dw-selected`, with the usual desk/agent reset when the department changes), and re-syncs the list and lift DOM. The three sub-branches differ only in the stream action.
    - B-j now asserts that the selection the page update carries is applied in both of its cases.
    - I also asked for an assertion on the list and lift DOM. It was not added. Because the re-sync is now a single step shared by all sub-branches, its absence is minor; I have logged it as optional [B3D-P05-G1-R4-S1](#b3d-p05-g1-r4-s1--optional-assert-the-re-synced-list-and-lift-dom-not-only-the-state-attribute) for the batch review. Closed.

---

## B3D-P05-G1-R3-F2 — K-2 is mapped to a test step that runs before its fixture is exported

- **Context:** as B3D-P05-G1-R3-F1.
- **Classification:** actionable defect · **Low** · verification (mapping row K-2). The premise check for the no-loop argument would be NOT EXERCISED.
- **Evidence:**
  - K-2 reads a `{projection, key}` fixture written by the Rust browser-fixture export. Its mapped command is `node --test scripts/tests/building-pathfinding.test.mjs`.
  - That test runs before the export everywhere:
    - **CI:** `.github/workflows/ci.yml:115` (job `verify`, step "SSE navigation lifecycle") runs it, and the export `department_workspace_export_browser_fixtures` comes only later, in the step "Departments workspace browser protocol" (`ci.yml:271-276`).
    - **Local gate:** `scripts/check.sh` runs it in the "Frontend protocols" gate (lines 156–159), before the "Ignored browser fixture producers" gate (line 194, `check_browser_fixtures` in `scripts/check-support.sh:49-66`).
  - So K-2 would either fail every time or, if written to skip when the fixture is absent, never run in CI or in `scripts/check.sh`.
  - D2.4 says the memos "are only sound if work never changes a key. K-1 and K-2 test that". K-2 is the only check that the JavaScript copy matches the Rust copy.
- **Required change:** run K-2 after the export, in the same CI step and check.sh gate. For example, put it in `scripts/tests/departments-browser.mjs`, or in a new node test listed next to it in "Departments workspace browser protocol" and in check.sh's "Browser protocols using native markup" gate. Make it fail, not skip, when the fixture is missing. Update K-2's check column.
- **Instruction lesson:** candidate (`references/verification-contracts.md` style): a check that consumes an exported fixture names the CI step and local gate that run after the producer, and fails when the fixture is absent. Evidence: this finding.
- **Resolution history:**
  - 2026-12-05 — open (raised against r3).
  - 2026-12-05 — **recheck `B3D-P05-G1-R4` against r4**: **fixed in the mapping.**
    - K-2 is now a node-level test inside `scripts/tests/departments-browser.mjs`. It reads `building-structure-key.json`, written by `department_workspace_export_browser_fixtures`, and fails when that file is missing.
    - Both runners call it after the export:
      - CI step "Departments workspace browser protocol" (`ci.yml:271-276`) runs the export, then `node --test scripts/tests/departments-browser.mjs`.
      - `scripts/check.sh` runs the "Ignored browser fixture producers" gate (line 194, which includes `department_workspace_export_browser_fixtures`) before "Browser protocols using native markup" (line 195, which includes `departments-browser.mjs`).
    - The file already asserts that `DEPARTMENT_BROWSER_FIXTURES` is set (`departments-browser.mjs:13-14`), so it cannot skip silently. Closed.

---

## B3D-P05-G1-R3-S1 — Optional: clear `refreshedFor` when a reconnect is issued, so a quick back-and-forth structure change cannot leave the region stale

- **Context:** as B3D-P05-G1-R3-F1.
- **Classification:** optional suggestion · Low · correctness (corner case).
- **Evidence:** with r3's memos, this sequence leaves the region permanently stale:
  1. A frame K arrives and a refresh is requested (`refreshedFor = K`).
  2. The database changes to P before that refresh reads, so the page comes back P and the view reconnects (`reconnectedFor = P`).
  3. The database changes back to K before the new first frame, which is K.
  4. K ≠ `pageKey` (P), but K = `refreshedFor`, so no refresh is requested.
  5. The scene shows K while the list, lift names and inspector show P until the user acts (there is no poll).

  This needs two structural changes within one round trip, so it is rare.
- **Suggestion:** clear `refreshedFor` whenever D2.2 issues a reconnect. A lasting disagreement is still bounded, at two region requests and one reconnect: frame → refresh → page → reconnect → frame → refresh → page equals `reconnectedFor` → stop. The trade-off is that B-j(1)'s expected count becomes two region requests. Leaving r3 as it is remains acceptable.
- **Resolution history:**
  - 2026-12-05 — open (optional).
  - 2026-12-05 — **recheck `B3D-P05-G1-R4`**: **declined by the author; I accept the disposition.**
    - The reason is in TASK.md's Decisions log (last entry): the case needs a structure that reverts within one round trip; adopting the change would add a second region refresh to every lasting disagreement; and the user's next Refresh or selection restores the HTML.
    - I verified that last point against the rules. In the stale state (scene K, region P, `refreshedFor = K`, `reconnectedFor = P`), a Refresh reads K, which equals `state.doc`, and the morph replaces the region with K.
    - The staleness is confined to page-rendered HTML; the scene and its work stay correct, and nothing leaks.
    - B-j(1) keeps the simpler bound of one refresh per stream key. Closed (declined).

---

## B3D-P05-G1-R4-S1 — Optional: assert the re-synced list and lift DOM, not only the state attribute

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: correction recheck of architecture gate `B3D-P05-G1`, decision revision **r4** (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce5c106cadc7bef6298d0e792db88814e9d378dde4e7650d4a968130cb`) · round note `B3D-P05-G1-R4` · reviewer Opus 5.5 / xhigh · phase `p05` · HEAD `afdbc381…` · artifact `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263`.
- **Classification:** optional suggestion · Low · verification. It is for the batch review and does not block the gate.
- **Evidence:**
  - 05B.1 and r4 D2.2 require the view to re-sync the list and lift DOM from `state.doc` after every live page update on the same floor, because the morph has just replaced that DOM with the server's HTML.
  - B-a asserts "desk/seat keep event state". B-j asserts selection and counts.
  - If those assertions read only `data-dw-building-state`, which is built from `state.doc`, they pass even when the list's `.dw-building-work` badges and the lift's `[data-dw-lift-work]` still show the page's older work.
  - The existing p03/p04 test already uses DOM locators for exactly these elements (`departments-browser.mjs:985-989`).
- **Suggestion:** in B-a, after the page update with older work, assert the desk item's `.dw-building-work` text, the `.dw-building-seat.active` count, and the lift's `[data-dw-lift-work]` against the desk event's values. Optionally do the same in one B-j case.
- **Resolution history:**
  - 2026-12-05 — open (optional).
  - 2026-12-05 — **batch review `B3D-P05-B1-R1`** (artifact `6bb990ad…`): **adopted, verified.**
    - B-a asserts the desk item's `.dw-building-work.working` text, the `.dw-building-seat.active` count, and `[data-dw-lift-work="1"]` after the older page update (`departments-browser.mjs:1120-1122`).
    - B-j's stream-newer case asserts the same after settling (`:1363-1365`).
    - Both pass in my run (`logs/B3D-P05-B1-R1.review-browser.txt`). Closed.

---

## B3D-P05-B1-R1-F1 — The D2.5 reconnect backoff bound is asserted by no test

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: batch review · round note `B3D-P05-B1-R1` · reviewer Opus 5.5 / xhigh · phase `p05` · HEAD `afdbc381…` · artifact `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7` · gate r4 (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`).
- **Classification:** actionable · Low · verification.
- **Requirement:** r4 D2.5 requires "bounded backoff: 1 s, doubling to 30 s, reset by the first frame". Mapping row B-h maps D2.5.
- **Evidence:**
  - The code implements the backoff (`assets/building/building-view.js:291-292`, `:1032-1040`) and resets it on the first frame (`:1071`).
  - No test checks a delay:
    - B-h only waits until enough reconnects have happened: `expect.poll(() => f.state.sseUrls.length, {timeout: 15000}).toBeGreaterThanOrEqual(urls + 2)` and then `urls + 3` (`scripts/tests/departments-browser.mjs:1276`, `:1279`).
    - The fixture records request URLs without times (`:73-76`).
    - B-k checks only one region request per outage and no reconnect after `stop()` (`:1381-1396`).
  - If `scheduleReconnect` retried at once, never doubled, ignored the 30 s cap or skipped the reset, B-h and B-k would still pass. Only the run time would grow or shrink: B-h took 12.1 s and B-k 8.9 s in both the author's run and mine.
  - An immediate retry against a stream that answers 503 is a tight request loop from every open Building tab. This is the failure the bound exists to prevent, and the AGENTS.md rule "A raised limit must leave something that fails when it is approached again" calls for a test that catches it.
- **Required fix:** make D2.5's numbers fail a test when they change. Either option works:
  - Expose the next delay in the state attribute (for example `reconnect_delay_ms`). In B-h, assert it reads 1000 → 2000 → 4000 across refused retries and is back to 1000 after the recovery frame. Optionally drive enough refusals with `page.clock` to see it stop at 30000.
  - Or record a timestamp for each SSE request in the fixture server, and assert the first two retry gaps have lower bounds of about 1 s and about 2 s. Lower bounds only, so the test is not flaky.
- **Resolution history:**
  - 2026-12-05 — open.
  - 2026-12-05 — **recheck `B3D-P05-B1-R2`** (artifact `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`): **fixed.**
    - The fixture server records a time for each SSE request (`state.sseTimes`, `departments-browser.mjs:74`).
    - B-h asserts that the view's own retries are at least 950 ms and then at least 1950 ms apart. After the first frame, it asserts the next outage's first view retry lands in [950, 3000) ms; an unreset delay would be 4 s.
    - `stream_reconnect_backoff_doubles_from_one_second_to_a_thirty_second_cap` (`building-pathfinding.test.mjs`, already run in CI and `check.sh`) pins the sequence through the exported `RECONNECT_MIN_MS` and `nextReconnectDelay`: [1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000].
    - Measuring the gaps exposed a real defect: the 1 s step never ran after a live outage. The outage refresh's reconnect cancelled the 1 s timer after the delay had already been doubled.
    - The fix doubles the delay only when the view's own timer fires (`building-view.js:1038-1047`), and the first frame still resets it (`:1078`).
    - I checked that this cannot loop. A page update that reconnects first leaves the delay as it was. Page updates come only from the user, from the once-per-outage refresh (`:1095-1098`), or from `reconnectedFor` (which needs a live stream). Building has no poll.
    - `logs/p05-r2-backoff-mutations.txt` shows that removing the doubling, removing the reset, or retrying immediately each fail B-h.
    - My rerun passes; see the R2 note. Closed.

---

## B3D-P05-B1-R1-F2 — The new count rows are positional tuples with same-typed counts

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: batch review · round note `B3D-P05-B1-R1` · reviewer Opus 5.5 / xhigh · phase `p05` · HEAD `afdbc381…` · artifact `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7` · gate r4 (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`).
- **Classification:** actionable · Low · rule compliance (`src/AGENTS.md` "Name your tuples").
- **Requirement:**
  - `src/AGENTS.md:121-128`: "Any tuple with **3+ elements**, or with two same-typed elements … becomes a struct with named fields."
  - `src/adapters/persistence/AGENTS.md:254` restates the rule at the persistence boundary.
  - r4 D3: "Named result types are used throughout (`src/AGENTS.md`, 'Name your tuples')."
- **Evidence:** the three statements added in 05C decode into positional tuples. Each has four or three elements and two same-typed `i64` counts that are bound by column position:
  - `src/adapters/persistence/building.rs:243`: `Vec<(Option<i64>, bool, i64, i64)>` for `BUILDING_SEAT_COUNTS_SQL`, destructured as `(floor, total, agents, seats)` at `:260`;
  - `:250`: `Vec<(Option<i64>, bool, i64)>` for `BUILDING_PEOPLE_COUNTS_SQL`;
  - `:386`: `Vec<(Option<i64>, bool, i64, i64)>` for `BUILDING_OPEN_WORK_BY_FLOOR_SQL`, destructured as `(floor, total, open_runs, working_agents)` at `:394`.

  Swapping `agents`/`seats` or `open_runs`/`working_agents` in the SQL select list or in the pattern would still compile. Today C-1 (1 agent, 2 seats) and C-2 (3 runs, 2 agents) would catch such a swap, so there is no runtime defect. The rule targets exactly this shape, though, and D3 promised it. The older tuples in this file (`:327`, `:420`, `:558`, `:606`) predate p05 and are out of scope.
- **Required fix:** decode each row into a `#[derive(sqlx::FromRow)]` struct with named columns (for example `FloorSeatCountRow { floor, total, agents, seats }`, `FloorPeopleCountRow { floor, total, people }`, `FloorOpenWorkRow { floor, total, open_runs, working_agents }`) through `query_as::<_, Row>`. Then rerun C-1, C-2 and the query-plan dump.
- **Resolution history:**
  - 2026-12-05 — open.
  - 2026-12-05 — **recheck `B3D-P05-B1-R2`** (artifact `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`): **fixed.**
    - `#[derive(sqlx::FromRow)]` `SeatCountRow {floor, total, agents, seats}`, `PeopleCountRow {floor, total, people}` and `OpenWorkCountRow {floor, total, open_runs, working_agents}` (`persistence/building.rs:228-253`).
    - The three statements decode into them (`:270`, `:276`, `:412`), and the loops read named fields (`:286-301`, `:419-430`).
    - The SQL aliases match the fields: `floor` from `seat.floor`, `placement.floor` and `COALESCE(...) AS floor`; `total`; `agents`/`seats` (`:156-157`); `people` (`:169`); `open_runs`/`working_agents` (`:102-104`). The SQL text is unchanged.
    - C-1 and C-2 pass in my rerun. Closed.

---

## B3D-P05-B1-R1-F3 — The new 04 Limits rows for spacing and recheck name tests that do not pin the production values

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: batch review · round note `B3D-P05-B1-R1` · reviewer Opus 5.5 / xhigh · phase `p05` · HEAD `afdbc381…` · artifact `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7` · gate r4 (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`).
- **Classification:** actionable · Low · verification (the 04 limits rule; AGENTS.md "A raised limit must leave something that fails").
- **Requirement:**
  - 05D's "Limits added to 04", now `plan/building-3d/04-integration-and-verification.md:87-88`:
    - "Spacing between stream reads | 250 ms | Scheduler unit test";
    - "Stream recheck | 30 s | Stream test with an injected interval".
  - 04:90: "Raising any of these needs the reason recorded and its test updated in the same change."
- **Evidence:**
  - The production timing is the private `BUILDING_REFRESH` (`src/adapters/http/routes/building_events.rs:50-54`).
  - The scheduler unit tests use their own copy, `BUILDING_LIKE` (`src/adapters/http/routes/live_updates.rs:387`, used at `:410`, `:484`).
  - The recheck stream tests use another copy, `FAST_RECHECK` (`building_events_tests.rs:107-112`). Its comment says "the debounce and spacing are production's", but the values are only duplicated.
  - A-1, A-2, A-5 and the over-20 test pass `BUILDING_REFRESH` but assert no timing.
  - Changing `BUILDING_REFRESH` to, say, a 5 s spacing or a 300 s recheck therefore fails no test, and the rows' "test updated in the same change" has nothing to update.
  - By contrast, the run-count tests use `RUN_COUNTS_TIMING` directly, and the over-20 row's test asserts `desks.len() > FLOOR_RESYNC_AFTER`, so both are pinned.
- **Required fix:** tie the tests to the production constant. Either:
  - make `BUILDING_REFRESH` `pub(super)` and use it in place of `BUILDING_LIKE` in the scheduler tests, adding `assert_eq!(BUILDING_REFRESH, RefreshTiming { debounce: 250 ms, spacing: 250 ms, recheck: 30 s })` so the 04 numbers are written in one test; and build `FAST_RECHECK` as `RefreshTiming { recheck: …, ..BUILDING_REFRESH }`;
  - or change the 04 rows to name a test that does reference the constant.
- **Resolution history:**
  - 2026-12-05 — open.
  - 2026-12-05 — **recheck `B3D-P05-B1-R2`** (artifact `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`): **fixed.**
    - `BUILDING_REFRESH` is `pub(super)` (`building_events.rs:50`). `the_building_stream_timing_is_the_one_its_limits_list` asserts it equals {250 ms, 250 ms, 30 s}.
    - The debounce test runs on `BUILDING_REFRESH` and asserts the burst pass at exactly 250 ms and the recheck pass at exactly 30 s + 250 ms after construction. I traced the paused-clock arithmetic (pass at 1.25 s, eligible 1.5 s, lag pass at 1.5 s, tick at 30 s, then `max(30.25, 1.75)`), so both are exact.
    - The spacing test uses `{spacing: 1 s, ..BUILDING_REFRESH}` and asserts gap == spacing.
      - I accept the reason. A wake that arrives during a read is marked pending only when `next()` runs after `finished()` (`mark_pending` uses `Instant::now()`), so with debounce == spacing both bounds give 250 ms.
      - A spacing longer than the debounce is what shows the spacing mechanism, and the exact equality also shows that continuous wakes do not postpone a pass.
    - `FAST_RECHECK` is `{recheck: 400 ms, ..BUILDING_REFRESH}`.
    - The 04 Limits rows name these tests (`04-integration-and-verification.md:85-87`). Changing a production value now fails `the_building_stream_timing_is_the_one_its_limits_list`. Closed.

---

## B3D-P05-B1-R1-S1 — Optional: retire the 04 Limits row for the removed coalesced window

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: batch review · round note `B3D-P05-B1-R1` · reviewer Opus 5.5 / xhigh · phase `p05` · HEAD `afdbc381…` · artifact `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7` · gate r4 (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`).
- **Classification:** optional suggestion · Low · documentation.
- **Evidence:**
  - `plan/building-3d/04-integration-and-verification.md:85` still lists "Desks per coalesced window | 20 | Stream test asserts one `floor` event above it". 05A.2 removed the `Coalescer`, and its test `coalescer_collapses_burst_and_upgrades_over_limit_or_lag_to_floor` is gone (`logs/p05-tests-diff.txt`).
  - The new row at `:86` states the same limit for the new mechanism.
  - The author followed 05D.1 ("Add the rows below") literally, so this is the plan's omission, not a deviation.
- **Suggestion:** strike the old row, or mark it "superseded by `05`" in the same style as the 03 amendments, so the table names only limits that have a live test.
- **Resolution history:**
  - 2026-12-05 — open (optional).
  - 2026-12-05 — **recheck `B3D-P05-B1-R2`** (artifact `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`): **adopted.** The row is removed, with an "Amended by `05-review-fixes.md` 05A.2" note under the table that points to the changed-desks row. The docs check passes (`logs/p05-r2-docs-check.txt`). Closed.

---

## B3D-P05-B1-R1-S2 — Optional: give the K-2 fixture a document with non-zero work

- **Context:** 2026-12-05 · `implement-opus-reviewed-2_4` · batch B1 · stage: batch review · round note `B3D-P05-B1-R1` · reviewer Opus 5.5 / xhigh · phase `p05` · HEAD `afdbc381…` · artifact `6bb990adfd0edde5f9261738ba9bd6f7756897f842e1346926bd2316c977eef7` · gate r4 (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`).
- **Classification:** optional suggestion · Low · verification.
- **Evidence:**
  - I read the exported `building-structure-key.json` read-only. Both documents, "restricted lead" and "owner", have:
    - every `DeskWork` at its default;
    - no seat `active: true`;
    - every `open_work`/`working_agents` equal to `0` or `null`.
  - So K-2 (`departments-browser.mjs:1047-1054`) proves byte parity for presence handling and field order, but sends no non-zero value through either reduction.
  - Parity for real work holds only transitively: K-1 shows the Rust key ignores work, and B-i shows the JS key ignores the fields B-i changes. `origin_desks` is never non-empty in any JS test. The JS reduction replaces the whole `work` object, so the risk is small.
- **Suggestion:** before the export writes the fixture (`department_workspace_tests.rs:1289-1328`), seed one open run whose version includes the drawn seat's agent, with a parent run on another inspectable desk of the floor. One document then carries non-zero `DeskWork` counts, an `active: true` seat, a non-empty `origin_desks` and non-zero floor and building counts.
- **Resolution history:**
  - 2026-12-05 — open (optional).
  - 2026-12-05 — **recheck `B3D-P05-B1-R2`** (artifact `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882`): **adopted, using the K-1 document** instead of seeded runs. The export adds `keyed_projection()` as a third case, "every work value".
    - `building_tests` is `pub(crate)` under `#[cfg(test)]` (`building.rs:1003-1005`).
    - I read the re-exported `building-structure-key.json` (three cases). The third case has `queued 1`, `working 2`, `open_total 3`, one `origin_desks` entry, and seats `[true, false]`.
    - K-2 now requires at least 3 cases and a document with non-zero work, an origin desk and an active seat (`departments-browser.mjs` K-2).
    - Parity depends only on the document, so a synthetic source is sufficient. Closed.

---

## B3D-P05-B1-R3-S1 — Optional: close the browser test server when the browser fails to launch

- **Context:** 2026-12-06 · `implement-opus-reviewed-2_4` · batch B1 · stage: affected recheck (concurrent-writer delta and final gate) · round note `B3D-P05-B1-R3` · reviewer Opus 5.5 / xhigh · phase `p05` · HEAD `afdbc381…` · artifact `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`.
- **Classification:** optional suggestion · Low · test-harness robustness. It is **pre-existing** and not a p05 regression; it does not block.
- **Evidence:**
  - In the final gate, 10 `departments-browser.mjs` tests failed at `browserType.launch: ENOSPC` (`logs/p05-final-check.txt`, from 6697). The stage then ran for 22644 s (about 6 h) until it was stopped.
  - `setup()` starts the fixture HTTP server, then calls `chromium.launch()` (`scripts/tests/departments-browser.mjs:104-105`). When the launch throws, `close` is never built, so the listening server keeps the node test process alive.
  - HEAD has the same order (`git show HEAD:scripts/tests/departments-browser.mjs`, lines 75-76).
  - p05's `liveBuilding()` closes `f` on its own failures but cannot reach a failure inside `setup()`.
- **Suggestion:** wrap `chromium.launch()` so that a throw closes the server first (`try {…} catch (error) {await new Promise(r => server.close(r)); throw error;}`). An environment failure then fails fast instead of hanging the gate. This could be done in p05 since the file is in its diff, or left to the file's owner.
- **Resolution history:**
  - 2026-12-06 — open (optional).
  - 2026-12-06 — **recheck `B3D-P05-B1-R4`** (artifact `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`): **adopted at the user's request, verified.**
    - `setup()` now closes its server when `chromium.launch()` rejects, then re-throws (`scripts/tests/departments-browser.mjs:105-110`). It is the file's only server and only launch.
    - With launches forced to fail, the file exits 1 after 1 s (31 launch failures; K-2 passes), where the author's reverted control hung until killed at 180 s (`logs/p05-r4-launch-failure.txt`).
    - The normal suite passes 32/32 (`logs/B3D-P05-B1-R4.review-browser.txt`).
    - The same pattern in nine suites outside p05 was reported to the user and is out of scope. Closed.

