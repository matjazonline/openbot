---
title: Use a fresh host transaction when the rollback reply is lost
author: Mac02
date: 2026-12-23
branch: gmail
id: l-d024c0e2
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/integrations/renewal_tests/commit_proxy.rs
---

## Decided

Treat a rollback error as a Google MCP host settlement error. The custody grant was already committed separately. Reacquire the host connection lock in a fresh transaction, then reconcile using the exact candidate grant revision.

## Tried and ruled out

Propagating `rollback().await` directly returned before custody cleanup when PostgreSQL rolled back but the host lost the reply. The existing custody COMMIT reply fault did not cover this path because the later host rollback never ran there.

## Watch out

Fault the host pool independently of custody. Refuse the first host install after the custody commit, observe PostgreSQL completing ROLLBACK and drop its reply. Direct and card attempts must leave the host and proposal unchanged, with the exact orphan revoked and a fresh winner immune to stale cleanup. Preserve the existing install versus rollback error precedence when reconciliation does not recover an installation.

In the code: `finish_google_install`, `restore_google_grant`, and `Fault::DropHostRollback`.
