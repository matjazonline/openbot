---
title: Workflow templates are a fixed catalogue built into the server; copying one into a company draft is live even though the language doc says it is not
author: Mac02
date: 2026-12-21
branch: review-code
cost: { minutes: 1, tokens: 1097 }
id: l-f62a0b1f
scope: repo
status: active
src: agent
touches:
  - src/application/workflow/templates/catalogue.rs
  - src/application/workflow/templates.rs
  - src/adapters/persistence/workflow/definitions.rs
  - docs/workflow-language-v1.md
---

## Decided
Templates come only from the catalogue compiled into the server. Companies cannot save their own workflow as a template, and there is no operator- or config-supplied catalogue. A copy is an independent draft that records its origin as an informational snapshot, so changing a template never changes existing copies. Copying requires the exact current template revision, so bump the revision whenever a template's source changes.

## Tried and ruled out
Trusting the "Operator starters and company copies" section of the workflow language doc to see whether copying is wired. It still says copy persistence is test-only and that there is no authoring endpoint. Both exist: a production `insert_copy`, plus a UI and an API copy route.

## Watch out
The code comment "Distribution is not wired" on the catalogue is about operators distributing or editing catalogues, not about companies copying templates. The learning-review template is held out of `entries()` as the managed learning pass, so it can be looked up by id but not copied.

In the code:
- Catalogue: `TemplateCatalogue::shipped` in src/application/workflow/templates/catalogue.rs (YAML sources via include_str!, `offer(id, revision, title, description, source)`; limits: 64 templates, 256 KiB per source, 2 MiB total; a template that does not compile stops startup)
- Copy service: `TemplateCopyService::copy` in src/application/workflow/templates.rs
- Production persistence: `insert_copy` in src/adapters/persistence/workflow/definitions.rs
- Routes: GET /{company}/workflow-templates, POST /{company}/workflow-templates/{template_id}/copy (src/adapters/http/routes/workflows/mod.rs); UI POST /ui/workflows/templates/{template_id}/copy
- Outdated doc paragraph: docs/workflow-language-v1.md, "Operator starters and company copies", the paragraph on `WorkflowDraftCopies::insert_copy`
