---
title: Customer and prospect records need a store that agents outside Openbot can also read and write
author: Mac02
date: 2026-11-24
branch: main
cost: { minutes: 14, tokens: 161331 }
id: l-d4a0e235
scope: repo
status: active
src: agent
touches:
  - migrations/20260817000000_init_schema.sql
  - services/memory/README.md
  - src/application/memory/settings.rs
  - plan/outreach_allowlist_plan.md
  - services/attribution/migrations/202611150001_foundation.sql
---

## Decided
- Requirement stated by the user on 2026-11-24: information about potential and existing customers must be readable and writable by agents outside Openbot as well as Openbot's own agents, and it must cover prospects who have never been in an Openbot conversation (for example cold-email targets).
- Consequence: the record cannot be only an extension of Openbot's external contacts, and it needs a network API with scoped machine credentials.
- Proposed, not yet confirmed by the user: a standalone service of its own, built on the memory service's pattern (tenants, scoped credentials, one operation registry serving HTTP and MCP). Treat this as a proposal until a plan for it exists.

## Tried and ruled out
- Expanding the attribution service: it has no concept of a person (no customer or email columns), no credential class for agents (only SSO user sessions and merchant keys), and it serves public tracking endpoints, so personal profiles would sit in an internet-facing service.
- Keeping customer records only in Openbot tables attached to external principals: recommended first, withdrawn once the requirement above was stated.

## Watch out
- Openbot's outreach is planned to send only to addresses known to the system before the model ran. A contact written by an outside agent must not automatically become a permitted outreach recipient, or the store becomes a way around that rule.
- Memory-service subject tags are Openbot principal UUIDs. A prospect with no Openbot principal has none, so who mints the contact ID has to be settled before notes can be linked to contacts.
- Cold outreach needs a do-not-contact record that outlives deletion of the contact.

In the code:
- Openbot external contacts: `principals` (kind = 'external') and `participant_identities` in `migrations/20260817000000_init_schema.sql`
- Memory namespaces and subject tags: `services/memory/README.md` ("OpenBot integration"), `NamespaceOwner` in `src/application/memory/settings.rs`
- Outreach rule: `plan/outreach_allowlist_plan.md`
- Attribution schema (on origin/main, commit e61d384e): `services/attribution/migrations/202611150001_foundation.sql`
