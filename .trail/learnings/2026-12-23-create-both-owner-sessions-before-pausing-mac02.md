---
title: Create both owner sessions before pausing a vault settlement race
author: Mac02
date: 2026-12-23
branch: gmail
id: l-7ee2076a
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/integrations/renewal_tests/commit_proxy.rs
---

## Decided

Set up both authenticated owner sessions before entering the host settlement transaction. Pause the custody commit acknowledgement only after PostgreSQL commits. Use the already-issued second session to POST the revocation while host settlement waits for the acknowledgement.

## Tried and ruled out

Issuing the second session after the pause returned “Session store unavailable.” Issuance takes an exclusive user-row lock that conflicts with the open host authority transaction. Session verification can read the previously issued session while that transaction is paused.

## Watch out

Check that the business grant is visible and enabled before revocation, then assert the host connection and proposal did not change after revocation. A merely concurrent request or a failure to issue a test session does not prove custody superseded host installation.

In the code: `revoke_after_vault_commit`, `CommitProxy::new` with `Fault::PauseGrantCommit`, and the session store's `create_session` and `session_is_live` paths. The regression selector is `gmail_mcp_consent_revocation_wins_after_custody_commit`.
