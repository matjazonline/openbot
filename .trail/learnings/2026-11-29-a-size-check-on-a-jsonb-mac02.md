---
title: "A size check on a jsonb column must be measured as Postgres renders it, not as compact JSON"
author: Mac02
date: 2026-11-29
branch: plan08_ph1
cost: { minutes: 591, tokens: 4326877 }
id: l-64de807f
scope: repo
status: active
src: agent
touches:
  - ".github/workflows/ci.yml"
  - README.md
  - assets/app.css
  - docs/agent-authoring.md
  - docs/agent-builder-context.md
  - docs/custom_tools.md
  - docs/departments.md
  - docs/inter_channel_agent_communication.md
  - docs/rooms.md
  - docs/system_addresses.md
---

## Decided
Before writing a jsonb value into a column whose CHECK bounds `octet_length(value::text)`, measure it the same way in the database (`SELECT octet_length(($1::jsonb)::text)`) and refuse it as a domain error when it is over. A compact-JSON byte bound at parse time is only an early check.

## Tried and ruled out
- A compact-JSON bound (3072, then 2048) sized from the record's other fields. `jsonb` text adds a space after every `:` and `,` (up to 1.5x), and it renders numbers in full: `1e300` is 7 compact bytes and 303 stored. So steps inside any compact bound could still fail the CHECK, surfacing as a rolled-back database error instead of a refusal.

## Watch out
`serde_json` keeps `1e300` as written, so any free-form JSON map that reaches a jsonb column is exposed to this. A test at the bound should have the database render the value, not compare `serde_json::to_vec` lengths.

In the code: `workflow_provisioning_commands_result_check` (4096); `provisioning_blueprint::oversized` and its two call sites; `parse::MAX_RESPONDER_STEPS_BYTES`; test `blueprint_binding_responder_steps_at_the_bound_fit_the_record`.
