# Phase p04: Integration and verification (`plan/building-3d/04-integration-and-verification.md`)

## Metadata

- **Plan / Phase ID**: `building-3d` / `p04`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Status**: `accepted in phase` (`B3D-P04-B1-R2`, digest `78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd`)
- **Record root**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/phases/p04/docs`
- **Authoritative coordination**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/COORDINATION.md` (last checked rev `5`; applicable notices: `B3D-G01/r1`, `B3D-G02/r1`, `B3D-G03/r1` — acknowledged)
- **Root / Author (A) conversation**: `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` (Gemini 4 Neon (High))
- **Reviewer (B) conversation**: `1acba7e1-7545-4503-a941-1b93bfccf23e` (Gemini 4 Neon (High), killed at phase boundary after `B3D-P04-B1-R2` PASS)
- **Worktree / Branch**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Phase starting commit**: `afdbc381658ca21548440fafa55c839aef8a59a0` (plus accepted uncommitted `p01` + `p02` + `p03` artifact `5bce1fb1622a9a61c0180f6e9dcea00111aeec2036a22c55af8e4fa3b552b78d`)
- **Review base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Prerequisites**: `p01` accepted (`B3D-P01-B1-R2`), `p02` accepted (`B3D-P02-B1-R2`), `p03` accepted (`B3D-P03-B1-R2`)
- **Preserved pre-existing changes**: untracked `.claude/skills/new-test-server/`
- **Snapshot exclusions**: `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`, `plan/building-3d/phases/p02/docs`, `plan/building-3d/phases/p03/docs`, `plan/building-3d/phases/p04/docs`
- **Resources**: Postgres `postgres://mac02@localhost:5432/open_bots_plan08_ph1` (plus fresh DB for clean migration proof), Playwright Chromium, Node `--test`, Tailwind CSS CLI
- **Original requirements**:
  - `plan/building-3d/README.md`
  - `plan/building-3d/04-integration-and-verification.md`
- **Applicable instructions**: `AGENTS.md`, `src/AGENTS.md`, `src/adapters/http/AGENTS.md`

## Scope and Design Decisions

- **04A Browser proof**:
  - Complete all 9 rows of the `04A` browser proof table in `scripts/tests/departments-browser.mjs` (Growth, Grouping, Authority including plain member & restricted manager, Seats 1-agent/2-seats, Live start & finish clearing without reload, Recovery stream drop & reconnect, Navigation incl. Back & Forward, WebGL-disabled Fallback with working links, Reduced motion).
  - Capture 3 zoom-range screenshots (`building-far.png`, `building-middle.png`, `building-near.png`) via `BUILDING_SCREENSHOTS` into `plan/building-3d/phases/p04/docs/logs/` as visual evidence.
  - Register `scripts/tests/building-pathfinding.test.mjs` in `scripts/check.sh` and `.github/workflows/ci.yml` so `scripts/tests/check-runner.py` and CI run it automatically.
- **04B HTTP/2 in production**:
  - No real public production hostname is configured in this repository (`fly.toml` uses placeholder `app = "openbots"` / `example.com` and `docs/deploy.md` names no live host). Record `04B` explicitly as `NOT EXERCISED` (external operator measurement required via `curl -sI -o /dev/null -w '%{http_version}\n' https://<host>/`); do not modify `fly.toml` unmeasured or fabricate a pass.
- **04C Documentation**:
  - Update `docs/departments.md` with the Building view (`view=building`), office/desk/seat/light meanings, inspection authority, live stream, and decoration note (outside workers & idle wandering are decoration; company people never move).
  - Update `README.md` with Building view developer docs (`scene-kit.js` as single place for the look, re-rendering via `plan/building-3d/renders/shoot.cjs`, local HTTP/1.1 ~6-connection limit note, vendored `three@0.170.0` modules/version/load scope, and 32 Polyfork `.glb` models under CC BY 4.0 with credit line).
- **Final Gate**:
  - Run formatting, offline compilation, clippy, clean fresh-DB migrations (zero new migrations), full database-backed Rust test suite, `scripts/stack-budget.sh --offline`, `npm run check:css`, `npm run test:departments`, `npm run test:run-counts`, `node --test scripts/tests/building-pathfinding.test.mjs`, `scripts/tests/check-runner.py`, `scripts/check-integration-docs.py`, and content-policy tests (`rendered_markup_carries_no_inline_javascript`, `the_ui_shell_reports_live_update_interruptions_without_replacing_sse_retries`). Record every command, outcome, and any unavailable external check cleanly.

## Acceptance mapping

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| 04A Browser proof (all 9 rows + 3 zoom screenshots) | `scripts/tests/departments-browser.mjs`, `department_workspace_tests.rs` | Growth (Acme 2 floors vs Tower 3 floors), Grouping (Suite 1 sub-depts beside Suite 1, Suite 9 on floor 2), Authority (plain member sees offices/no work; manager sees inspectable desks only; unreadable desk refused in list & 3D), Seats (1 agent / 2 seats), Live (start lights desk/seat, finish clears both without reload), Recovery (stream drop -> paused -> restored), Navigation (drag/zoom/fit/lift/Back/Forward/refresh/selection), Fallback (WebGL disabled list + working links), Motion (reduced motion freezes figure positions); 3 screenshots captured | `npm run test:departments` (19/19 PASS) + `logs/p04-b1-browser.txt` + `logs/building-{far,middle,near}.png` | verified |
| 04B HTTP/2 in production | External production host (`curl -sI ...`) | Production host serves HTTP/2 (`2`) | `NOT EXERCISED` — no real public production hostname configured in repository/sandbox (`fly.toml` uses placeholder `openbots`/`example.com`; `docs/deploy.md` names no live host); exact operator command documented in `README.md` | not_exercised |
| 04C Documentation | `docs/departments.md`, `README.md` | Building view user guide, scene-kit developer docs, mockup re-render command (`plan/building-3d/renders/shoot.cjs`), local HTTP/1.1 ~6-connection note, pinned `three@0.170.0` inventory, Polyfork CC BY 4.0 licence & credit; `check-integration-docs.py` PASS | `logs/p04-b1-static-guards.txt` (`integration docs: 3 link sets, 220 startup reset notices, configuration and CI inventory PASS`) | verified |
| Final gate (1–6) | Full repo verification | fmt, offline compile, clippy (`-D warnings`), fresh-DB migrations (0 new migrations, only baseline `20260817000000`), full DB test suite (`5727` lib + `6` bin + `8` `source_modules` = `5741` passed, `0` failed), `scripts/stack-budget.sh --offline` (`5727` passed at 2048 KiB), `npm run check:css`, `npm run test:departments` (19/19), `npm run test:run-counts` (2/2), all 32/32 frontend protocol tests (incl. `building-pathfinding.test.mjs` 4/4), `check-runner.py` (10/10), `check-integration-docs.py`, CSP & shell SSE tests | `logs/p04-b1-static-guards.txt`, `logs/p04-b1-browser.txt`, `logs/p04-b1-recheck-and-budgets.txt`, `logs/p04-b1-r2-docs.txt` (Note: unrelated Docker/Doop/Memory/Attribution external-service gates in `scripts/check.sh` were not run locally; every Building-relevant and root Rust/DB/browser/budget/doc gate ran and passed) | verified |

## Check results

- **Round `B3D-P04-B1-R1`**: FAIL (`B3D-P04-B1-R1-F1` doc-only accuracy in `docs/departments.md`).
- **Frozen round `B3D-P04-B1-R2`** (`F1` & `S1` fixed; doc-only change in `docs/departments.md`):
  - Artifact digest: `78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd`
  - Evidence manifest: `logs/B3D-P04-B1-R2.evidence.json`
    - `logs/p04-b1-r2-docs.txt`: PASS (`P04_R2_DOCS_OK`: `git diff HEAD --check`, `scripts/check-integration-docs.py`)
    - Unchanged code/browser/DB/budget evidence carried cleanly from `B3D-P04-B1-R1`: `p04-b1-static-guards.txt`, `p04-b1-browser.txt` (+ `building-{far,middle,near}.png`), `p04-b1-recheck-and-budgets.txt`
    - `04B-http2-production`: `NOT EXERCISED` (external production host unavailable in local worktree)

## Next action

All four batches (`p01`–`p04`) of `plan/building-3d` are `accepted in phase` (`B3D-P04-B1-R2` PASS, digest `78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd`). Remaining external operator check: run `curl -sI -o /dev/null -w '%{http_version}\n' https://<production-host>/` against the real production hostname (`04B`, marked `NOT EXERCISED`). No git commits or merges were made.
