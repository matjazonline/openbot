---
title: "Attribution CRM tests must use real-looking email domains, because reserved names like .example are rejected"
author: Mac03
date: 2026-12-09
branch: resume-interrupted-task
cost: { minutes: 64, tokens: 1309553 }
id: l-a8635652
scope: repo
status: active
src: agent
touches:
  - plan/flexible-tracking-crm/phases/p02/docs/TASK.md
  - services/attribution/src/application/crm/activities.rs
  - services/attribution/src/adapters/crm/activities.rs
  - services/attribution/src/adapters/crm/activities_tests.rs
  - services/attribution/src/application/crm/enrollments.rs
  - services/attribution/src/adapters/crm/enrollments.rs
  - services/attribution/src/adapters/crm/enrollments_tests.rs
---

## Decided
Test fixtures for profiles, identifiers and do-not-contact entries use ordinary domains such as `bulk-mail.com` or `shop.com`.

## Tried and ruled out
`.example` domains (RFC 2606) look like the safe choice for tests, but the identifier normalizer rejects them. Resolve and suppression then return 400 `identifier_invalid`, which reads like a bug in the code under test rather than bad fixture data.

## Watch out
A test that replays an activity must resend the same `occurred_at`. A fresh `now - 5 min` is a different request and returns 409 `activity_key_conflict`, not 200, and history assertions after it still pass while proving the wrong thing.

In the code: email and domain identifiers go through `canonical_host` in services/attribution/src/application/crm/profiles.rs (`email()`); the activity fingerprint includes `occurred_at` (services/attribution/src/application/crm/activities.rs `fingerprint`).
