# Phase p04 Handoff — Integration and verification (`04-integration-and-verification.md`)

- **Status**: `accepted in phase` (final combined plan acceptance for `plan/building-3d` batches `p01`–`p04`)
- **Accepted round**: `B3D-P04-B1-R2` (PASS from independent Reviewer B `1acba7e1-7545-4503-a941-1b93bfccf23e`, killed at phase boundary)
- **Accepted artifact digest (`LC_ALL=C`)**: `78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd`
- **Base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Exclusions**: `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`, `plan/building-3d/phases/p02/docs`, `plan/building-3d/phases/p03/docs`, `plan/building-3d/phases/p04/docs`
- **Evidence**:
  - `plan/building-3d/phases/p04/docs/logs/B3D-P04-B1-R2.evidence.json`
  - `plan/building-3d/phases/p04/docs/logs/p04-b1-r2-docs.txt`
  - `plan/building-3d/phases/p04/docs/logs/p04-b1-static-guards.txt`
  - `plan/building-3d/phases/p04/docs/logs/p04-b1-browser.txt`
  - `plan/building-3d/phases/p04/docs/logs/p04-b1-recheck-and-budgets.txt`
  - `plan/building-3d/phases/p04/docs/logs/building-{far,middle,near}.png`

## Delivered in `p04`
- **04A Browser proof**: Extended `scripts/tests/departments-browser.mjs` and `src/adapters/http/routes/department_workspace_tests.rs` (`member-building.html`) to assert every row of the `04A` proof table (Growth, Grouping, Authority, Seats, Live start & finish clearing, Recovery, Navigation incl. Back & Forward, WebGL-disabled Fallback with working links, Reduced motion) — 19/19 PASS under exact unchanged `CSP` with 3 zoom-range screenshots (`building-far.png`, `building-middle.png`, `building-near.png`).
- **Runner & CI integration**: Registered `scripts/tests/building-pathfinding.test.mjs` in `scripts/check.sh` and `.github/workflows/ci.yml` (`scripts/tests/check-runner.py` 10/10 PASS; 32/32 frontend protocol tests PASS).
- **04C Documentation**: Documented the Building view in `docs/departments.md` and developer architecture, `shoot.cjs` re-rendering, local HTTP/1.1 connection limit, pinned `three@0.170.0` inventory, and Polyfork CC BY 4.0 credit in `README.md` (`scripts/check-integration-docs.py` PASS).
- **Final Gate**: Passed `cargo fmt --all -- --check`, `git diff HEAD --check`, `npm run check:css`, `cargo check --locked --offline --all-targets`, `cargo clippy --locked --offline --all-targets -- -D warnings`, clean fresh-DB `sqlx migrate run` (zero new migrations), full DB-backed Rust test suite (`5727` lib + `6` bin + `8` `source_modules` = `5741` passed, `0` failed), `scripts/stack-budget.sh --offline` (`5727` passed at 2048 KiB), and content-policy / shell SSE tests.

## Open External Checks (`NOT EXERCISED`)
- **04B HTTP/2 in production**: No real public production hostname is configured in this repository (`fly.toml` uses placeholder `openbots`/`example.com`; `docs/deploy.md` names no live host). An operator with the real production hostname should run `curl -sI -o /dev/null -w '%{http_version}\n' https://<host>/` and verify it prints `2`.
- **Unrelated external-service gates in `scripts/check.sh`**: Docker/Cloudroom/Doop/Memory/Attribution external-service gates were not run locally; all Building-relevant and root Rust/DB/browser/budget/doc gates ran and passed.
