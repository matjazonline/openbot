---
title: "Customer records and the visitor cookie are planned as separate areas inside the attribution service, with prospect links opt-in per store"
author: Mac02
date: 2026-11-25
branch: main
cost: { minutes: 17, tokens: 360536 }
id: l-3d421824
scope: repo
status: active
replaces: l-5dbbf7bd
src: agent
touches:
  - plan/flexible-tracking-crm/README.md
  - plan/flexible-tracking-crm/01-profiles-identifiers-and-tags.md
  - plan/flexible-tracking-crm/02-activity-types-and-activities.md
  - plan/flexible-tracking-crm/03-stages-and-enrollments.md
  - plan/flexible-tracking-crm/04-segments-and-activity-analytics.md
  - plan/flexible-tracking-crm/05-retention-erasure-and-final-verification.md
  - plan/attribution-cookie/README.md
  - plan/flexible-tracking-crm/04-prospect-links-and-unsubscribe.md
  - plan/attribution-cookie/01-tracking-host-and-consent-settings.md
  - src/main.rs
---

## Decided
- Owner, 2026-11-25: prospect and customer records (profiles, activities, tags, segments, stages) go into the attribution service as their own area, so outside agents can read and write them with store keys. Plans are written; nothing is implemented.
- Prospect links (one tracked link per organization profile, a click recorded on that profile) are included as a per-store setting, off by default, switched on only with a recorded legal decision. Per-recipient tracking falls under ZEKom-2 Article 225, the EU cookie rule, which is not limited to individuals, unlike the marketing-email rule in Article 226.
- Every message can carry an unsubscribe link; GET changes nothing, POST and one-click record the stop, and a stop sets open enrollments to a final `stopped` stage.
- Visitor cookie: consent first, except in countries a store lists; the country comes from the reverse proxy, never an IP in the service. A store sets it up with one CNAME; certificates are automatic.

## Tried and ruled out
- Records in Openbot, or in a third service: outside agents and unseen prospects rule out the first; state split from actions drifts.
- Email open pixels: same consent rule, and mail apps preload images.
- A cookie on the shared attribution address: browsers treat it as third-party from the shop's pages.

## Watch out
- Mail security filters click links on delivery; prospect-link clicks need the scanner rule, and replies and bookings are the reliable signals.
- A visitor cookie must never connect a browser to a profile; prospect-link redirects never read or set it.
- Both plans edit the service's one migration; implement them one after the other.

In the code: `plan/flexible-tracking-crm/README.md`, `plan/attribution-cookie/README.md`, `services/attribution/migrations/202611150001_foundation.sql`.
