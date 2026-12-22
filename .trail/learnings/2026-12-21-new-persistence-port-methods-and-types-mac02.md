---
title: "New persistence port methods and types need names specific to their feature, because one Postgres type implements every port and modules glob-import each other"
author: Mac02
date: 2026-12-21
branch: review-code
cost: { minutes: 50, tokens: 266106 }
id: l-4bf3ccd9
scope: repo
status: active
src: agent
touches:
  - src/application/workflow/templates/company.rs
  - src/adapters/persistence/workflow/company_templates.rs
  - src/application/workflow/templates/company_tests.rs
  - src/adapters/persistence/workflow/company_templates_tests.rs
  - src/adapters/persistence/workflow/mod.rs
  - src/adapters/persistence/workflow/authoring_reads.rs
---

## Decided
The company-template port (plan company-workflow-templates, batch 1) names its methods after the feature (`list_company_templates`, `company_template`, `published_version_content`, `keyed_copy_draft`, `insert_company_template`, `update_company_template`, `delete_company_template`, `insert_company_template_copy`) and its version-content type `PublishedVersionContent`.

## Tried and ruled out
Short names (`list`, `get`, `insert`, `update`, `delete`, `VersionSource`). The first `cargo check` failed:
- `delete` was ambiguous at an existing call site (`p.delete(...)` in a vault test), because `PostgresPersistence` now had two traits in scope with a `delete` method;
- `VersionSource` collided with an existing authoring-reads type of the same name, pulled in through the workflow module's glob imports (`templates::*`, `lifecycle::*`).

## Watch out
Adding a trait impl for `PostgresPersistence` can break call sites far from the change wherever both traits are in scope. Pick feature-specific names up front, and grep for the type name before adding a `pub` type under `application::workflow::templates` or `lifecycle`.

In the code:
- src/application/workflow/templates/company.rs (port `CompanyTemplates`)
- src/adapters/persistence/workflow/mod.rs (`use crate::application::workflow::{lifecycle::*, publication::*, templates::*, *}`)
- src/adapters/persistence/workflow/authoring_reads.rs (existing `VersionSource`)
