---
title: Let SQLx metadata generation finish before offline builds
author: Mac02
date: 2026-12-09
branch: main
id: l-187d972d
scope: repo
status: active
replaces: l-7fe1b409
src: agent
touches:
  - src/AGENTS.md
---

## Decided
Serialize `cargo sqlx prepare` with offline Cargo builds, and let it finish. If preparation is interrupted, regenerate the offline cache against the owned schema database before retrying an offline build.

## Tried and ruled out
Interrupting a prepare command while its cargo check waited for the test-build lock appeared harmless, but SQLx had already removed the offline query files. The next offline build failed with missing cached-query errors unrelated to the source query change. A complete prepare restored identical metadata.

## Watch out
A command waiting for Cargo's build lock may already have changed .sqlx. Do not diagnose the resulting missing-cache errors as new application defects, or restore an unknown stale cache. Keep the schema fixture and generation evidence explicit.

In the code: `src/AGENTS.md` requires metadata generation after SQL changes; use an owned migrated `DATABASE_URL` for `cargo sqlx prepare -- --all-targets` and only then run `SQLX_OFFLINE=true` checks. See `plan/ui-department/phases/workspace/docs/TASK.md` B3 and its retained generation/build logs.
