---
title: Prospect records and campaign tracking belong in one store that outside agents can use
author: Mac02
date: 2026-11-24
branch: main
cost: { minutes: 2, tokens: 113031 }
id: l-cd637d2a
scope: repo
status: active
replaces: l-d4a0e235
src: agent
touches:
  - services/attribution/migrations/202611150001_foundation.sql
  - plan/outreach_allowlist_plan.md
---

## Decided
- User requirement (2026-11-24): agents inside and outside Openbot run multi-step outreach funnels (find businesses, review site, build preview, send tailored email, track open/click, record appointments, compare A/B variants, segment). They must read and write prospect records, actions and status, including prospects never seen in an Openbot conversation.
- Proposed, not yet confirmed: extend the attribution service with a separate outreach area (prospects, status, events, appointments) that reuses its campaigns, variants, links, clicks, reports and scoped keys, and leaves the order and anonymous-visitor parts untouched.

## Tried and ruled out
- Splitting actions (attribution) from state (another service): status is mostly derived from actions, segment reports need both in one query, and two stores drift.
- Records only in Openbot's external contacts: outside agents and unseen prospects rule it out.

## Watch out
- Storefront clicks are anonymous and consent-gated; a prospect-bound link is identified. Keep the two kinds distinct.
- Do-not-contact must outlive deletion of the prospect.
- A contact written by an outside agent must not automatically become a permitted Openbot outreach recipient.

In the code: attribution schema on origin/main (commit e61d384e) `services/attribution/migrations/202611150001_foundation.sql`; key scopes in `attribution_credentials`; `plan/outreach_allowlist_plan.md`.
