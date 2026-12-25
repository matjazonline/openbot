---
title: Wait for the custody writer before checking an uncertain grant commit
author: Mac02
date: 2026-12-23
branch: gmail
id: l-39d6e316
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/integrations/grants.rs
---

## Decided

Return the exact grant candidate alongside a custody commit error to the Google host coordinator. The host still holds the connection lock and has done no installation. Reconcile under that lock by taking custody owner and account locks before comparing the candidate grant ID and revision. Then return the original failure so a new confirmation starts with current authority.

## Tried and ruled out

Returning only the commit error lost the identity of an enabled orphan when PostgreSQL committed but the client did not receive the reply. A grant lookup before taking the writer's locks is also insufficient: an in-flight first insert can still be invisible. Releasing the host lock before cleanup allows a new retry to reuse a rolled-back revision on an existing row.

## Watch out

Use the exact revision in custody's conditional revocation. Test both a real committed transaction whose reply is discarded and a connection lost before forwarding COMMIT. The first leaves a revoked orphan and the second leaves no orphan. The winner of a fresh confirmation must survive stale cleanup, and the original attempt must leave no host installation or card continuation.

In the code: `create_confirmed_with_commit`, `revoke_confirmed_candidate`, and `create_google_grant`. The PostgreSQL proxy supplies `DropGrantCommit` and `AbortGrantCommit` in the direct/card consent fixtures.
