---
title: Customer records and the visitor cookie are planned as two separate areas inside the attribution service
author: Mac02
date: 2026-11-25
branch: main
cost: { minutes: 55, tokens: 536151 }
id: l-5dbbf7bd
scope: repo
status: active
replaces: l-cd637d2a
src: agent
touches:
  - plan/flexible-tracking-crm/README.md
  - plan/flexible-tracking-crm/01-profiles-identifiers-and-tags.md
  - plan/flexible-tracking-crm/02-activity-types-and-activities.md
  - plan/flexible-tracking-crm/03-stages-and-enrollments.md
  - plan/flexible-tracking-crm/04-segments-and-activity-analytics.md
  - plan/flexible-tracking-crm/05-retention-erasure-and-final-verification.md
  - plan/attribution-cookie/README.md
  - plan/attribution-cookie/01-tracking-host-and-consent-settings.md
  - plan/attribution-cookie/02-visitor-cookie-and-consent.md
  - plan/attribution-cookie/03-reports-retention-and-final-verification.md
---

## Decided
- Owner, 2026-11-25: prospect and customer records (profiles, activities, tags, segments) go into the attribution service as their own area, so outside agents can read and write them with store keys and reports can join records with actions. Plans are written; nothing is implemented.
- The visitor cookie is a separate plan: consent first, cookie only afterwards, except in countries a store lists as not needing prior consent. Mixed audiences are decided per visitor from the IP address, looked up at the reverse proxy, which passes only a country code.

## Tried and ruled out
- Records in Openbot, or in a third service: outside agents and unseen prospects rule out the first; state split from actions drifts.
- A cookie on the shared attribution address: browsers treat it as third-party from the shop's pages, so it needs a per-store host one label below the shop's own domain.
- Linking a browser or click to a named profile: left out of both plans; it needs its own consent.

## Watch out
- Both plans edit the service's one migration; implement them one after the other.
- `/v1/events` already means browser observations, so the generic log is called activities.

In the code: `plan/flexible-tracking-crm/README.md`, `plan/attribution-cookie/README.md`, `services/attribution/migrations/202611150001_foundation.sql`.
