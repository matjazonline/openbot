---
title: Let SQLx metadata generation finish before offline builds
author: Mac02
date: 2026-11-16
branch: ui-departments
id: l-7fe1b409
scope: repo
status: active
src: agent
touches:
  - assets/app.css
  - assets/app.css.in
  - migrations/20260817000000_init_schema.sql
  - scripts/tests/sse-navigation.mjs
  - src/adapters/http/app_state.rs
  - src/adapters/http/pages/attention.rs
  - src/adapters/http/pages/company_departments.rs
  - src/adapters/http/pages/dashboard.rs
  - src/adapters/http/pages/department_ui_tests.rs
  - src/adapters/http/pages/icon.rs
---

## Decided
Serialize `cargo sqlx prepare` with offline Cargo builds, and let it finish. If preparation is interrupted, regenerate the offline cache against the owned schema database before retrying an offline build.

## Tried and ruled out
Interrupting a prepare command while its cargo check waited for the test-build lock appeared harmless, but SQLx had already removed the offline query files. The next offline build failed with missing cached-query errors unrelated to the source query change. A complete prepare restored identical metadata.

## Watch out
A command waiting for Cargo's build lock may already have changed .sqlx. Do not diagnose the resulting missing-cache errors as new application defects, or restore an unknown stale cache. Keep the schema fixture and generation evidence explicit.

In the code: `src/AGENTS.md` requires metadata generation after SQL changes; use an owned migrated `DATABASE_URL` for `cargo sqlx prepare -- --all-targets` and only then run `SQLX_OFFLINE=true` checks. See `plan/ui-department/phases/workspace/docs/TASK.md` B3 and its retained generation/build logs.
