# 05 Review fixes

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

A review of batches 1–4, staged on branch `plan08_ph1` and not yet committed, found these
problems:

- a bug where the live stream loses an update;
- a page poll that fights the stream;
- reads whose size grows with the company on every wake;
- a desk light that can never show;
- some duplicated code.

This batch fixes all of them. It adds no schema and no migration. It is the fifth batch; see the
[README](README.md).

## Findings

| # | Finding | Where | Batch |
| --- | --- | --- | --- |
| F1 | The stream drops a desk's change when the change is read during another desk's wake. It sends only the desks that woke it, then stores the whole read as sent. Reproduced with a database-backed test. | `routes/building_events.rs:387-401` (`current = next`) | 05A |
| F2 | The 30 s page poll rebuilds the scene, so figures and errands vanish. It can also replace newer stream state with an older page read, and the server will not resend that state. | `workspace.js:128` → `building-view.js:1217-1232` | 05B |
| F3 | Every wake runs a separate company-access query, `scope()`, and the whole `building()` read, all to send one desk. There is no completion throttle, recheck or metric, unlike the run-counts stream. | `routes/building_events.rs:274-297, 359-374` | 05A |
| F4 | The building counts fetch every seat row and every membership row in the company, then count them in Rust, in chunks of 200 departments. | `persistence/building.rs:86-160`, `department_workspace/building.rs:465-473` | 05C |
| F5 | `DeskWork.failed` is always 0, because the open-run read excludes failed runs. | `persistence/building.rs:32-38` | 05C |
| F6 | Runs on desks that are not drawn (beyond 6 per office), or on other floors, never wake the stream. The floor counts and lift badges stay stale. | `live_updates.rs` (`building_floor_wake_ups`) | 05A |
| F7 | `building_snapshot` copies the member and desk paging of `snapshot`. | `department_workspace/building.rs:513-592` | 05C |
| F8 | Duplicates and nits: `fingerprint` and `IMMUTABLE_CACHE` are copied from `assets.rs`. `MAX_BUILDING_FLOOR_DEPARTMENTS` repeats `OFFICES_PER_FLOOR`. The read-bound guards return 400. `is_inspectable_desk` scans a list. | `routes/building_assets.rs`, `ports/building.rs`, `persistence/building.rs`, `department_workspace/mod.rs` | 05C |
| F9 | `.claude/skills/new-test-server/SKILL.md` is staged, although rule B3D-G02 says to leave it untracked and untouched. | git index | 05D |

**Reviewed and kept.** `scope()` now reads archived units for every view, not only Building. That
is the same single query with a few more rows. Keeping archived units out of Map and Directory
would need a second scope type, which buys nothing measurable.

Run the batches in order. 05B removes the page poll, which needs 05A's recheck in its place. 05C
changes the reads that 05A's full read uses.

## Batch 05A The stream sends every change and reads only what it needs

1. **Compare the whole read.** After each read, compare every drawn desk on the open floor with the
   state last sent. Send a `desk` event for each desk that differs. A wake now only means "read
   again"; it does not choose what is sent. When more than `FLOOR_RESYNC_AFTER` (20) desks differ,
   send one `floor` event instead. Remove the set of desk ids that `Coalescer` collects.
2. **One scheduler for both streams.** Move `RefreshScheduler` from `ui_run_counts.rs` into
   `live_updates.rs`, give it parameters, and have it record whether any wake was `Wake::Lagged`.
   A read starts at the later of two times: `debounce` after the first wake of a batch, and
   `spacing` after the previous read finished. Continuous activity then cannot keep a stream
   reading back to back.

   | Stream | `debounce` | `spacing` | `recheck` |
   | --- | --- | --- | --- |
   | Run counts (behaviour unchanged) | 0 | 5 s | 60 s |
   | Building | 250 ms | 250 ms | 30 s |

   This replaces `Coalescer`.
3. **Two reads, chosen by what woke the stream.**
   - **Work read**, after desk wakes. Read `scope()`, then compute the floor from the pure layout
     of `building_visible()`. Read open work only for the inspectable desks owned by that floor's
     departments, including desks that are not drawn, so the floor counts are exact. Compare the
     drawn desks against the state last sent. No building-wide read happens here.
   - **Full read** (`building()`), used for:
     - the first frame;
     - a `Lagged` or `Resync` wake;
     - every recheck;
     - any work read whose scope shows that the floor's readable or inspectable desks changed,
       meaning access was granted or revoked.

     A full read sends a `floor` event when the floor's structure or the building summary changed,
     and `desk` events otherwise.
4. **Take access from the scope.** The scope already reads the viewer's company access
   (`AttentionReadContext.access`). Expose it on `WorkspaceScope`. End the stream when the
   membership is not a team membership, or when the scope read reports the company not found.
   Remove `has_team_company_access` and its `list_accessible_companies` query on every batch. The
   route's first check (404 before the stream starts) uses the same path.
5. **Recheck every 30 s without a wake.** The recheck's full read catches what no notification
   reports:
   - structure changes (03A.7 adds no trigger for them);
   - runs on desks that are not drawn;
   - other floors' lift counts;
   - access lost without any run event.

   It takes over from the page poll that 05B removes. Inject the interval through `StreamContext`
   so tests can shorten it, as they already do for the coalesce window.
6. **Measure it.** Record `building_stream_refresh_duration_seconds` with the outcome `unchanged`,
   `desk`, `floor` or `error`, as the run-counts stream does.

### Focused checks

- **Lost update** (`building_events_tests.rs`, database-backed):
  1. Use two drawn inspectable desks on floor 1.
  2. Seed a run on desk B without publishing its wake.
  3. Wake desk A, and read the body until 1.5 s pass with no frame.
  4. Wake desk B.
  5. B's `desk` event must arrive.

  The test must read the body between the two wakes. An unread body merges both wakes into one
  batch, and the test then passes even with the bug.
- **Competing writers:** two tasks commit runs on different desks of the floor at the same time
  while their wakes arrive. The state built from the received events equals a fresh `building()`
  read (AGENTS.md: concurrency protocols need a test with competing claimants).
- **Recheck**, with a short injected interval and no wakes:
  - a run on a seventh, undrawn desk and a run on floor 2 change the `floor` event's counts;
  - a manager whose lead role is removed receives a `floor` event without that desk's work, and no
    later `desk` event for it.
- **Scheduler** unit tests with paused time:
  - the debounce holds a batch together;
  - continuous wakes never start reads closer together than `spacing`;
  - `Lagged` is recorded.

  The run-counts tests pass unchanged.
- **No building-wide read on wakes:** a unit test with a recording `BuildingReads` fake proves a
  work read never calls the building-wide reads.
- **Existing stream tests still pass:** lag and `Resync` send `floor`, a burst is coalesced, a
  non-inspector receives structure only, and revocation behaves as specified.
- Commands:

  ```
  SQLX_OFFLINE=true cargo test --lib building_events
  SQLX_OFFLINE=true cargo test --lib live_updates
  SQLX_OFFLINE=true cargo test --lib ui_run_counts
  ```

  Run them with the test database variables from `.env`, plus `cargo fmt --check`.

## Batch 05B The browser has one owner for each piece of state

1. **While the stream is live, it owns the open floor.** "Live" means the stream's first `floor`
   frame has arrived and it has not errored since.
   - While live, a page update for the same floor changes only the selection. The view then
     re-applies its state to the floor list and lift badges, because the page swap has just
     replaced them with server HTML.
   - A page document is adopted when it shows a different floor, arrives before the first frame,
     or arrives when there is no stream.
2. **One way to take a document.** Page updates and `floor` events go through one function. It
   compares the floor and a structure key: offices, desks, seats, readable and inspectable. This is
   the same key the server uses in `FloorSnapshotState`.
   - When both are unchanged, it applies work and counts in place through the `desk` event path.
     Figures and errands keep moving.
   - Only a new floor or a changed structure rebuilds the scene.
3. **No 30 s poll on the Building view.** Plan 03 already says the poll "stays for Map and
   Directory". The stream and its recheck (05A.5) replace the poll here. `schedule()` does
   nothing while the region holds `[data-dw-building]`. The inspector and header refresh on:
   - a selection change;
   - a floor change;
   - **Refresh**;
   - returning to the tab.

   This is a planning choice. Keep the poll instead if the inspector must stay fresh without any
   interaction; rule 1 then keeps the poll from rolling back the floor.
4. **A changed structure refreshes the region once.** A `floor` event with a different structure
   triggers one region refresh. That re-renders the floor list, lift names and inspector, so the
   list fallback shows the same desks as the scene.

### Focused checks (`scripts/tests/departments-browser.mjs`)

- A `desk` event, followed by a page update that carries older work for the same floor, leaves
  the desk and seat as the event set them.
- A page refresh, or a `floor` event without a structure change, keeps every moving figure and
  errand. The view's state attribute gains `scene_builds`, which must not increase.
- On the Building view, no region request is made over 35 s of Playwright page clock. Map still
  polls.
- A `floor` event that adds a desk adds it to the scene, and to the list after one region request.
- Navigation, recovery, reduced motion and fallback still pass.
- Commands:

  ```
  npm run test:departments
  node --test scripts/tests/building-pathfinding.test.mjs
  ```

  Also run `npm run check:css` if markup classes change.

## Batch 05C Count in SQL; the contract carries only real data

1. **Building counts in SQL.** Pass the layout's placements as two arrays: department and floor.
   Two statements use `GROUPING SETS` to count per floor and for the whole building:
   - one counts distinct agents and seats (distinct desk-and-agent pairs);
   - one counts distinct people.

   The output is one row per floor plus one. Remove `BuildingSeatPair`,
   `BuildingPersonMembership`, the 200-department chunk loop and
   `MAX_BUILDING_STRUCTURAL_DEPARTMENTS`.
2. **Open work per floor in SQL.** For the building summary, pass the viewer's inspectable desks
   with their floors. One statement returns open runs and distinct working agents, per floor and
   for the building. Per-desk rows are read only for the open floor, through 05A's work read. Add
   the new `workflow_runs` statement to `dump_run_list_query_shapes`. It must be served by
   `workflow_runs_open_by_channel`.
3. **One definition of a seat.** The drawn-seat read requires the agent's `principals` row; the
   count read does not. Define the active-seat source once, as one SQL fragment: active binding,
   current revision, the version's agents, each agent with its principal. Use it in both reads so
   the counts match the seats drawn.
4. **Drop `failed`.** The building shows open work only, and `docs/departments.md` ("What the
   lights mean") already says terminal runs are not shown. Remove:
   - `DeskWork.failed`;
   - the `failed` badge in `pages/department_workspace/building.rs`;
   - the failed mark and colour in `scene-kit.js`.

   `DeskWork::record` adds nothing for `ThreadActivity::Failed`. Amend 03B.1 to match.
   Showing recent failures instead would need a time window and a read of its own; that is a
   separate decision.
5. **One snapshot.** Move the body of `snapshot` into a helper that takes the resolved department
   and whether it is operational.
   - `snapshot` resolves the department through `scope.department`.
   - `building_snapshot` resolves it through `scope.building_department`.
   - An archived unit is read without metrics or attention.

   The member and desk paging is then shared, not copied.
6. **Small cleanups.**
   - `building_assets.rs` uses the `fingerprint` and `IMMUTABLE_CACHE` from `assets.rs`; give
     `fingerprint` a form that takes several byte slices.
   - Keep one constant for offices per floor. Define `OFFICES_PER_FLOOR` in the port; the layout
     re-exports it, and the floor-read bound uses it.
   - A read bound that is exceeded returns `AppError::Internal`, not `BadRequest`: the caller is
     the application, not the browser.
   - `WorkspaceScope` builds its inspectable desks into a set once, and `is_inspectable_desk`
     looks the desk up instead of scanning.

### Focused checks

- Database-backed tests in `department_workspace_building_tests.rs`:
  - The counts per floor and for the building match the current expectations: one agent on two
    desks is one agent and two seats, and people are counted once across departments.
  - An agent without a principal row is neither drawn nor counted.
- `building_tests.rs` is updated for the new port shapes.
- The query plan for the per-floor open-work statement: run
  `cargo test --lib dump_run_list_query_shapes -- --ignored`, then
  `python3 scripts/tests/run-list-query-plan.py <test database URL>`.
- Page tests (`pages/department_workspace/tests.rs`): no `failed` badge, and the archived
  inspector is unchanged.
- The model-inventory and fingerprint tests in `building_assets.rs` and `assets.rs`.
- Commands:

  ```
  SQLX_OFFLINE=true cargo test --lib department_workspace
  SQLX_OFFLINE=true cargo test --lib building
  SQLX_OFFLINE=true cargo test --lib assets
  cargo fmt --check
  ```

## Batch 05D Records and the final gate

1. Amend the earlier documents where this batch changes them:

   | Document | Change |
   | --- | --- |
   | 03A.4–5 | The comparison rule, the scheduler, the recheck |
   | 03, "Where it stands" | The poll note now covers the Building view too |
   | 03B.1 | No failed light |
   | 04, "Limits" | Add the rows below |
   | `docs/departments.md` | The Building view does not poll. It stays live through its stream, rechecked every 30 s. The inspector refreshes on selection, Refresh and return to the tab. |

2. This document is listed in the README's delivery order and in `NO_BACKWARD_COMPATIBILITY_NOTES`
   in `src/main.rs`. Both were done when this plan was written.
3. Remove `.claude/skills/new-test-server/` from the index with `git rm --cached -r`, leaving it on
   disk, as rule B3D-G02 requires. Skip this only if the user decides to commit it.

### Limits added to 04

| Limit | Value | What fails first if it is outgrown |
| --- | --- | --- |
| Changed desks per read before one `floor` event | 20 | Stream test asserts one `floor` event above it |
| Spacing between stream reads | 250 ms | Scheduler unit test |
| Stream recheck | 30 s | Stream test with an injected interval |

### Final gate

Run once after 05A–05D. Record every command and result, report any check that could not run, and
do not claim full verification without it.

1. `cargo fmt --check` and offline compilation (`SQLX_OFFLINE=true cargo check --all-targets`).
2. Migrations on a fresh database. This batch adds none; the check proves it.
3. The database-backed test suite, and `scripts/stack-budget.sh`.
4. `npm run check:css`, `npm run test:departments`, `npm run test:run-counts`, and
   `node --test scripts/tests/building-pathfinding.test.mjs`.
5. The query-plan check from 05C, `scripts/check-integration-docs.py`, and the content-policy
   tests.
6. `scripts/check.sh` as the single entry point where it covers the above. A full local run takes
   about three hours.

After fixes from this gate, rerun the affected checks. Run the full suite again if a fix touches
shared code; the scheduler in `live_updates.rs` counts as shared.
