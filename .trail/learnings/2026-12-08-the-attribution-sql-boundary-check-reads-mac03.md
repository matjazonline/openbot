---
title: "The attribution SQL boundary check reads any name after FROM/JOIN/INTO as a table, so set-returning functions and IS DISTINCT FROM need care"
author: Mac03
date: 2026-12-08
branch: resume-interrupted-task
cost: { minutes: 7, tokens: 209234 }
id: l-6e21b2e3
scope: repo
status: active
src: agent
touches:
  - plan/flexible-tracking-crm/README.md
  - plan/flexible-tracking-crm/COORDINATION.md
  - plan/flexible-tracking-crm/phases/p01/docs/TASK.md
  - plan/flexible-tracking-crm/phases/p01/docs/HANDOFF.md
  - services/attribution/src/application/crm/mod.rs
  - services/attribution/src/application/crm/profiles.rs
  - services/attribution/src/adapters/crm/postgres.rs
  - services/attribution/src/adapters/crm/http.rs
  - services/attribution/src/adapters/crm/http_tests.rs
  - services/attribution/scripts/boundary.py
---

## Decided
The service's ownership check is a regex, not a SQL parser: any identifier after FROM, JOIN, INTO, UPDATE or TABLE must be a table created in the service's own migrations. Two harmless shapes tripped it while customer records were being built: `FROM unnest($1::text[], ...)` (a built-in set-returning function) and the CHECK text `organization_id IS DISTINCT FROM id` (the phrase "FROM id"). We exempted only `unnest` called directly after FROM/JOIN, and rewrote the CHECK as `organization_id <> id`. That is the same constraint, because a NULL result passes a CHECK.

## Tried and ruled out
- Exempting any identifier followed by "(": rejected, because `INSERT INTO foreign_table (cols)` has exactly that shape and would slip through. The first version of the exemption did let `INSERT INTO unnest (id)` through, and the new test caught it.

## Watch out
- To use another set-returning function (generate_series, jsonb_to_recordset...), add it to FUNCTIONS and add tests for both the allowed and the rejected shapes. Don't widen the rule.
- Avoid `IS DISTINCT FROM <column>` in migrations and Rust SQL strings; use `<>` where NULL semantics allow it, or reword the condition.

In the code: services/attribution/scripts/boundary.py (FUNCTIONS, SQL_REFERENCE loop), scripts/test_boundary.py test_attribution_boundary_builtin_set_function_is_not_a_table; run with Python ≥3.11 (tomllib).
