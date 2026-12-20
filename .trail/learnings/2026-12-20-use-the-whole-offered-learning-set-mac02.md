---
title: Use the whole offered learning set to remember a declined fold
author: Mac02
date: 2026-12-20
branch: review-code
id: l-776aeaea
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/learning_steps/gather.rs
---

## Decided

Keep a learning scope's visible rows together when admitting gather output. Record an accepted human decline using the whole scope from the immutable gather receipt and its saved read ceiling. The receipt already establishes what the analyst had available. The decline survives pass retirement and suppresses only the corresponding managed department and unchanged set.

## Tried and ruled out

A digest of only the absorbed learning IDs cannot tell whether new active feedback has changed the fold opportunity. Taking the current set at decision time without comparing the receipt could suppress a set the reviewer never saw. Taking a digest from a partially clipped scope could yield a different identity when a later pass rotates optional scopes.

## Watch out

Reject and unchecked approval items are distinct from an expired wait or an apply refusal. Keep the candidate identity independent of permitted instruction edits and compare the current visible active set before recording. If future gather starts admitting partial learning scopes, retain a trusted full-set fingerprint independently of the excerpt.

In the code: the whole-scope admission is in gather_projection.rs, the read ceiling is saved with the gather receipt in gather.rs, and the decision/reproposal checks are in declines.rs.
