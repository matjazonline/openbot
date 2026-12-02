---
title: Hostile script test input in HTTP code must close its string right after the script tag
author: Mac02
date: 2026-12-02
branch: plan08_ph1
cost: { minutes: 635, tokens: 4444380 }
id: l-cabdecdf
scope: repo
status: active
src: agent
touches:
  - src/application/workflow/provisioning_blueprint.rs
  - src/application/workflow/provisioning_blueprint_tests.rs
  - src/adapters/persistence/workflow/provisioning_blueprint_tools.rs
  - src/adapters/persistence/workflow/blueprint_tool_runtime_tests.rs
  - src/adapters/persistence/workflow/action_approval_review_tests.rs
  - plan/10-blueprints/phases/p05/docs/HANDOFF.md
  - src/application/workflow/provisioning_blueprint_review.rs
  - src/infra/workflow/services.rs
  - src/adapters/http/pages/company_departments/blueprint.rs
  - src/adapters/http/routes/ui_department_blueprint.rs
---

## Decided
Write hostile `<script>` test input as `concat!("<script>", "alert(...)</script>...")`, so the tag closes a Rust
string literal. The page guard `rendered_markup_carries_no_inline_javascript` treats that form as test input.

## Watch out
The guard walks every `.rs` file under `src/adapters/http` and exempts only files named exactly `tests.rs`
(`Path::ends_with` compares whole components), not `*_tests.rs` or a `#[cfg(test)]` module. Plan 10 p06's
blueprint page tests passed their focused run and were caught only by the full suite in p07's final gate. Add
the guard test to the focused set of any batch that touches HTTP pages or routes.

In the code: src/adapters/http/pages/tests.rs (the guard), src/adapters/http/pages/company_departments/blueprint.rs
(`HOSTILE`), src/adapters/http/routes/ui_department_blueprint_tests.rs.
