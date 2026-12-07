# Phase p04 Review Record (`plan/building-3d/04-integration-and-verification.md`)

- **Reviewer (B)**: Independent Reviewer (B), Gemini 4 Neon (High)
- **Plan / Phase**: `plan/building-3d` / `p04` (Integration and verification + combined `p01`–`p04` final integration review)
- **Base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Preserved untracked files**: `.claude/skills/new-test-server/SKILL.md` (verified present and untouched; HEAD unchanged at `afdbc381658ca21548440fafa55c839aef8a59a0`)

---

## Round `B3D-P04-B1-R1`

### Snapshot & Evidence Verification
- **Snapshot command** (`LC_ALL=C`):
  `LC_ALL=C bash "/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh" plan/building-3d/COORDINATION.md plan/building-3d/phases/p01/docs plan/building-3d/phases/p02/docs plan/building-3d/phases/p03/docs plan/building-3d/phases/p04/docs`
- **Computed base**: `afdbc381658ca21548440fafa55c839aef8a59a0` (MATCH)
- **Computed digest**: `dc6a95eb1466fe0fc6c4333edf567ff46b2b889ed584bc038c632b94fce18f9a` (MATCH)
- **All retained manifests** (`p01`–`p04`, 7 files): `check-evidence.py` PASS (`p01` R1/R2, `p02` R1/R2, `p03` R1/R2, `p04` R1 valid; `p04` R1 matched `--expect-artifact dc6a95eb1466fe0fc6c4333edf567ff46b2b889ed584bc038c632b94fce18f9a` with `{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 3}`).
- **Independent reviewer spot-checks**:
  - `PYTHONDONTWRITEBYTECODE=1 python3 scripts/tests/check-runner.py`: PASS (10/10)
  - `python3 scripts/check-integration-docs.py`: PASS (`3 link sets, 220 startup reset notices, configuration and CI inventory PASS`)
  - `node --test scripts/tests/building-pathfinding.test.mjs`: PASS (4/4)
  - `assets/building/models/*.glb` inventory: verified `32` files, `6,778,820` bytes (`6.46 MiB`), 1-to-1 with `SCENE_MODELS` and bounded by `MODEL_FILE_LIMIT = 64` / `MODEL_BYTES_LIMIT = 16 MiB`.
  - Visual inspection of `building-far.png`, `building-middle.png`, `building-near.png`: all 3 are valid non-empty PNGs showing distinct Far (`Tower`), Middle (`Floor` cutaway), and Near (`Office`) zoom ranges.

### Verdict
**`FAIL`** — One blocking documentation accuracy finding (`B3D-P04-B1-R1-F1`) in `docs/departments.md`. All code, tests, browser proofs, CI wiring, clippy refactors, final-gate runs, and `04B` handling are otherwise solid; resolving `F1` is a doc-only edit requiring only fast documentation/whitespace verification.

### Blocking Findings

#### `B3D-P04-B1-R1-F1`: `docs/departments.md` inaccurately describes failed-run desk marks and archived-office behavior compared to the shipped Building view
- **Locations**:
  - `docs/departments.md:404-405`
  - `docs/departments.md:413-415`
- **Root cause**:
  1. `docs/departments.md:413-415` states:
     > **Desk lights (`ThreadActivity`):** lit screen for queued or working runs; paper stack with an amber light for awaiting review; red light for needs attention; dark screen with a mark for failed runs. Runs waiting on something else show no special light.
     However, `BUILDING_OPEN_RUN_COUNTS_SQL` (`src/adapters/persistence/building.rs:32-38`) strictly filters `WHERE run.state IN ('queued', 'running', 'waiting')` under the partial open-runs index (`workflow_runs_open_by_channel`). Terminal `'failed'` runs are never queried from Postgres into `DeskWork` (`DeskWork.failed` is always `0` in production), so a desk never displays a failed-run mark from database state. The Building view's own on-page legend (`src/adapters/http/pages/department_workspace/building.rs:243`) already reflects reality by omitting failed runs (`Lit screen: queued or working · Amber light & papers: awaiting review · Red light: needs attention · Seat light: at work on this desk`).
  2. `docs/departments.md:404-405` states:
     > Archived departments stay visible in the Building view as muted offices so historical work remains reachable without leaving empty gaps.
     In reality, archived departments keep their muted office **so archiving a department does not shift other offices on the floor** (`src/application/department_workspace/building.rs:3`, whereas hidden departments are omitted so they leave no gap). Selecting an archived office renders `"This department is archived and admits no new work."` (`src/adapters/http/pages/department_workspace/inspector.rs:106-109`) and omits the `Open …` / `View all members →` / `View all desks →` detail links (`inspector.rs:75-83`, `214-216`, `257-259`), keeping only read-only charter, lead, member, and desk previews.
- **Required fix**:
  - Update `docs/departments.md:404-405` to state accurately that archived departments keep their muted offices so archiving does not move other offices (while hidden departments are omitted so they leave no gap), and that archived offices admit no new work and show read-only structure previews without a department detail link.
  - Update `docs/departments.md:413-415` to match shipped open-run queries and the on-page legend: Building desks reflect open runs (`queued`, `running`, `waiting`) — lit screen for queued or working, paper stack with an amber light for awaiting review, red light for needs attention, and no special light for other waiting runs (do not promise a dark screen mark for terminal failed runs).
  - Re-run `git diff HEAD --check` and `python3 scripts/check-integration-docs.py` on the updated snapshot (per `AGENTS.md`, doc-only fixes do not require re-running the full Rust/DB suite or stack budget when zero code/SQL/JS/CSS files change).

### Non-Blocking Suggestions

#### `B3D-P04-B1-R1-S1`: Align `TASK.md` final-gate summary with actually executed commands
- **Location**: `plan/building-3d/phases/p04/docs/TASK.md:45`
- **Observation**: The acceptance mapping table mentions `sqlx prepare --check`, which was not run in `p04-b1-static-guards.txt` or `p04-b1-recheck-and-budgets.txt` (and was accurately omitted from `B3D-P04-B1-R1.evidence.json`). `building.rs` uses runtime `sqlx::query_as(...)` rather than `sqlx::query!` macros, and offline compilation was proven via `SQLX_OFFLINE=true cargo check --locked --offline --all-targets`. Removing the unexecuted `sqlx prepare --check` phrase from `TASK.md` keeps the table strictly aligned with the retained evidence logs.

#### `B3D-P04-B1-R1-S2`: Optional direct assertion of initial restricted-manager `work: null` vs `work: 0` in browser test
- **Location**: `scripts/tests/departments-browser.mjs:774-804`
- **Observation**: `tower-restricted.html` (exported directly from Postgres for `tower_lead_account`) verified `work: Some(...)` on `Suite 1` / `Suite 1 Deep` and `work: None` (`readable: false`) on `Suite 1 Restricted`. The browser test checks the unreadable marker, absent link, present readable link, 3D click refusal, and live work update on `Suite 1`; optionally asserting `st.desks[ids.tower_restricted_desk].open_total === null` and `st.desks[ids.tower_suite1_desk].open_total === 0` on initial load would make the manager-scope work distinction explicit directly in JS as well.

### Evidence Assessment

| Area | Status | Assessment |
| --- | --- | --- |
| **04A Browser proof & screenshots** | **PASS** | All 9 proof rows (`Growth`, `Grouping`, `Authority`, `Seats`, `Live`, `Recovery`, `Navigation`, `Fallback`, `Motion`) are genuinely exercised and asserted in `scripts/tests/departments-browser.mjs` and passed (`19/19`) in `logs/p04-b1-browser.txt`. All 3 zoom screenshots (`building-far.png`, `building-middle.png`, `building-near.png`) exist, are valid PNGs, and visually distinguish Tower, Floor cutaway, and Office ranges. `scripts/tests/building-pathfinding.test.mjs` is registered in both `scripts/check.sh:159` and `.github/workflows/ci.yml:115`; `check-runner.py` passes (`10/10`). |
| **04B HTTP/2 in production** | **NOT EXERCISED** | Handled honestly. Confirmed `fly.toml` carries only placeholder `app = "openbots"` / `example.com` and `docs/deploy.md` names no real public production hostname. `fly.toml` was not blindly edited unmeasured. Explicitly recorded as `NOT EXERCISED` in `TASK.md` and `B3D-P04-B1-R1.evidence.json` with the exact operator `curl` measurement command documented in `README.md`. |
| **04C Documentation** | **FAIL** | `README.md` is accurate and verified end-to-end (`scene-kit.js`, `building-view.js`, `plan/building-3d/renders/shoot.cjs`, local HTTP/1.1 ~6-connection limit & two SSE streams, vendored `three@0.170.0` 4 files/MIT/Building-only load scope, 32 Polyfork `.glb` models ~6.46 MiB under CC BY 4.0 with credit line; no fake config keys or startup checks). `docs/departments.md` fails due to `B3D-P04-B1-R1-F1` (failed-run desk light claim + archived-office historical-work wording). `scripts/check-integration-docs.py` passed. |
| **Final Gate (1–6) & Cross-Phase Integrity** | **PASS** | Verified in `p04-b1-static-guards.txt`, `p04-b1-browser.txt`, and `p04-b1-recheck-and-budgets.txt`: formatting, `git diff --check`, offline compile, clippy `-D warnings`, zero new migrations + clean fresh-DB `sqlx migrate run` (baseline `20260817000000` only), full DB-backed Rust test suite (`5727` lib + `6` bin + `8` `source_modules` = `5741` passed, `0` failed), `scripts/stack-budget.sh --offline` (`5727` passed at 2048 KiB), `npm run check:css`, `npm run test:departments` (19/19), `npm run test:run-counts` (2/2), all 32/32 frontend protocol tests, `check-runner.py` (10/10), `check-integration-docs.py`, and CSP/shell SSE tests. All 6 plan limit guards (`OFFICES_PER_FLOOR = 8`, `OFFICE_DESK_LIMIT = 6`, `DESK_SEAT_LIMIT = 3`, `MOVING_FIGURE_LIMIT = 40`, `MODEL_FILE_LIMIT = 64` / `16 MiB`, `FLOOR_RESYNC_AFTER = 20`) are implemented and tested. Clippy refactors (`SeatRow`, `LeadRow`, `.unwrap_or`, `EmailAddress::from`) preserve exact SQL column names and behavior. `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs:336-340` lists all 5 `plan/building-3d/` documents. |

---

## Round `B3D-P04-B1-R2`

### Snapshot & Evidence Verification
- **Snapshot command** (`LC_ALL=C`):
  `LC_ALL=C bash "/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh" plan/building-3d/COORDINATION.md plan/building-3d/phases/p01/docs plan/building-3d/phases/p02/docs plan/building-3d/phases/p03/docs plan/building-3d/phases/p04/docs`
- **Computed base**: `afdbc381658ca21548440fafa55c839aef8a59a0` (MATCH; `HEAD` unchanged, `.claude/skills/new-test-server/SKILL.md` untouched)
- **Computed digest**: `78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd` (MATCH)
- **Diff scope since R1**: Verified only `docs/departments.md` changed outside excluded phase records (`src/`, `assets/`, `scripts/`, `.github/`, `README.md`, `fly.toml`, and `migrations/` are byte-identical to R1).
- **All retained manifests** (`p01`–`p04`, 8 files): `check-evidence.py` PASS; `B3D-P04-B1-R2.evidence.json` matched `--expect-artifact 78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd` with `{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 4}`.
- **Independent reviewer checks**:
  - `git diff HEAD --check`: PASS
  - `python3 scripts/check-integration-docs.py`: PASS (`integration docs: 3 link sets, 220 startup reset notices, configuration and CI inventory PASS`)

### Resolution of Prior Findings
- **`B3D-P04-B1-R1-F1`** — **RESOLVED**:
  - `docs/departments.md:404-407` now accurately documents that archived departments keep their muted office so archiving does not move other offices, that selecting an archived office shows read-only structure previews (members and desks) without admitting new work or linking to a department detail page, and that hidden departments are omitted without leaving gaps.
  - `docs/departments.md:415-418` now accurately documents open-run desk lights matching `BUILDING_OPEN_RUN_COUNTS_SQL` and the on-page status legend (lit screen for queued or working, paper stack with amber light for awaiting review, red light for needs attention, no special light for other waiting runs, and terminal runs such as succeeded, failed, or cancelled are not shown as open desk lights).
- **`B3D-P04-B1-R1-S1`** — **RESOLVED**: Removed the unexecuted `sqlx prepare --check` phrase from `plan/building-3d/phases/p04/docs/TASK.md:45`.
- **`B3D-P04-B1-R1-S2`** — **Acknowledged (optional / non-blocking)**: Left untouched as acceptable; restricted-manager `work: Some(...)` vs `work: None` isolation is already verified in the exported `tower-restricted.html` fixture and DB-backed Rust tests.

### Verdict
**`PASS`** — Phase `p04` (`plan/building-3d/04-integration-and-verification.md`) and combined cross-phase integration of `plan/building-3d` (`p01`–`p04`) pass all exercised requirements and final-gate checks on frozen artifact `78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd`. Batch `04B` (external production HTTP/2 `curl` measurement) remains explicitly recorded as **`NOT EXERCISED`** because no real public production hostname is configured in this repository/sandbox.

### Final Evidence Summary

| Area | Status | Notes |
| --- | --- | --- |
| **04A Browser proof & screenshots** | **PASS** | All 9 rows (`Growth`, `Grouping`, `Authority`, `Seats`, `Live`, `Recovery`, `Navigation`, `Fallback`, `Motion`) asserted and passed (`19/19`), 3 distinct zoom screenshots (`building-{far,middle,near}.png`) verified, `building-pathfinding.test.mjs` registered in `scripts/check.sh` and `.github/workflows/ci.yml` (`check-runner.py` 10/10 PASS). |
| **04B HTTP/2 in production** | **NOT EXERCISED** | No public production hostname in `fly.toml` / `docs/deploy.md`; `fly.toml` untouched; operator `curl` command documented in `README.md` and recorded honestly as `NOT EXERCISED` in `TASK.md` and `B3D-P04-B1-R2.evidence.json`. |
| **04C Documentation** | **PASS** | `docs/departments.md` and `README.md` accurately describe shipped Building view behavior, `scene-kit.js`, mockup re-render commands, local HTTP/1.1 connection limit, pinned `three@0.170.0` inventory, and 32 Polyfork `.glb` models under CC BY 4.0 credit; `check-integration-docs.py` PASS. |
| **Final Gate (1–6) & Cross-Phase Integrity** | **PASS** | Unchanged Rust/SQL/JS/CSS surface from R1 proven by `p04-b1-static-guards.txt`, `p04-b1-browser.txt`, and `p04-b1-recheck-and-budgets.txt` (`5727` lib + `6` bin + `8` `source_modules` = `5741` passed, `0` failed; `stack-budget.sh --offline` `5727` passed at 2048 KiB; fresh-DB migration baseline-only; `check:css`, `test:departments` 19/19, `test:run-counts` 2/2, 32/32 frontend protocols, CSP & shell SSE tests, all 6 plan limit guards) plus R2 doc checks (`p04-b1-r2-docs.txt`). |
