# FTC p06 HANDOFF

- **Phase:** `p06`, workflow `implement-neon-reviewed-2-4` (resumed from `implement-opus-reviewed-2_4`); records in `plan/flexible-tracking-crm/phases/p06/docs/`.
- **Worktree:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`, start commit `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` + accepted p01–p05 tree. Nothing committed.
- **Roles & actual settings:**
  - Root / Author (A): Antigravity conversation `ab46be1f-6121-442e-9021-33f1fce49a7a`, **Gemini 4 Neon (Medium)** (explicitly authorized by user on 2026-12-13; skill requests Gemini 4 Neon (High), and `invoke_subagent` `Model: "inherit"` inherits root's model). Host-default auto-compaction in effect (no 75% override).
  - Independent Reviewer (B, 06C final integration): Antigravity subagent `d759960a-a1e1-43cd-aeb2-0f4ed1cdf0fa`, **Gemini 4 Neon (Medium)** (user-authorized); stopped after `FTC-P06-B3-R1` PASS.
  - Prior session reviewers (historical): B (`a6917b1357a22aaae`, Fable/medium, G1–B2-R1), B′ (`af9804e724da9e32f`, Opus 5.5/xhigh, B2-R2b).
- **Coordination:** authoritative `plan/flexible-tracking-crm/COORDINATION.md` updated to **r18** (r17 pinned in `logs/FTC-P06-B3-R1.coordination.md`, sha256 `aea71d4e…`; `FTC-I001`–`I003`, `FTC-N001`–`N004` satisfied). Snapshot exclusion: `plan/flexible-tracking-crm/phases`.
- **Environment:** FTC-I002 (`CARGO_PROFILE_DEV_STRIP=false CARGO_PROFILE_TEST_STRIP=false SQLX_OFFLINE=true ATTRIBUTION_TEST_ADMIN_URL=postgres://mac03@127.0.0.1/postgres`); PostgreSQL 18.7, Rust 1.95.0, Node v26.13.1, root `node_modules` installed via `npm ci`; scratchpad contracts venv (`jsonschema`, `tomli` + `tomllib` shim, `openapi-spec-validator`) and pinned Playwright 1.65.1 + Chromium 159.0.8154.6.
- **State (2026-12-13): p06 accepted in phase (not committed / not integrated).**
  - B1 (06A) accepted in phase: digest `9e515d204d5c5800823d8b2539d7b6fb82abd5b7fdbd63755bf0fd48ce964ab6`, `FTC-P06-B1-R2` PASS.
  - B2 (06B) accepted in phase: digest `eba405ca1f42c95bee1a837bb2d0e8d5a9da511e647f2538add2eb057ade7782`, `FTC-P06-B2-R2b` PASS.
  - B3 (06C final gate + S3/S4 refinements) accepted in phase: digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`, `FTC-P06-B3-R1` **PASS** (note `agent-review-notes.md#ftc-p06-b3-r1`, manifest `logs/FTC-P06-B3-R1.evidence.json` validated: 4 PASS, 2 NOT EXERCISED, 0 FAIL). No open findings (`FTC-P06-B2-S3` and `S4` verified adopted and closed).
- **Verification summary (on `482f6965…`):**
  - PASS: `attribution_profiles_logging_` + clippy + fmt (`logs/p06-c-s3s4-focused.txt`).
  - PASS: `services/attribution/scripts/verify.py full` — migrations, `sqlx prepare --check`, fmt, check, clippy, boundary + 13 tests, 225 passed / 4 ignored Rust tests under network isolation, 21 contract tests, 10 JS/MJS syntax checks, 4 Chromium browser journeys (`setup`, `checkout_handoff`, `dashboard`, `profiles`) (`logs/p06-c-verify-full-r2.txt`).
  - PASS: `services/attribution/scripts/extracted-build.py` — standalone service copy passed (`logs/p06-c-extracted-build-r2.txt`).
  - PASS: Root attribution gates — migrations on owned DB, `cargo fmt --all -- --check`, `git diff HEAD --check`, `scripts/check-integration-docs.py`, `check_attribution_browser` (`setup`, `checkout_handoff`, OpenBot `attribution_sso_browser_` with 8 SSO checks), OpenBot `RUST_MIN_STACK=2097152 cargo test --locked --offline --lib attribution_` (27 passed, 1 ignored) (`logs/p06-c-root-attribution-gates.txt`).
  - NOT EXERCISED (CI-only / unavailable on host): Docker image build, `services/attribution/scripts/container-smoke.py`, `scripts/attribution/topology.py`, root `check_attribution_image` (Docker not installed); Linux-only `test-network-isolation-scope.py`.
  - NOT EXERCISED (unrelated, OpenBot `src/` unchanged): full OpenBot `Stack budget`, root `Frontend protocols` / `Browser protocols` (need root Playwright 1.55.1 Chromium v1193), and 8 `cloudroom_*` tests (need unbuilt Node e2e peer).
- **Remaining / next actions:**
  1. Run CI (or a Docker-capable Linux host) to exercise `check_attribution_image`, `container-smoke.py`, `scripts/attribution/topology.py`, and `test-network-isolation-scope.py`.
  2. Open user question: whether to commit the two trail learnings `.trail/learnings/2026-12-08-the-attribution-sql-boundary-check-reads-mac03.md` and `2026-12-09-attribution-crm-tests-must-use-real-mac03.md` (commit only when asked).
  3. Production prerequisites remain open: D3 (production retention policy values; tests use verification values only), D4, and D6 (per-store prospect-link legal basis).
