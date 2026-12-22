# TASK — company-workflow-templates, phase `cwt`

> **No backward compatibility.** Schema changes edit the init migration in place and the database
> is reset; no backfills, dual reads/writes, legacy decoders or staged rollouts.

## Identity

| Field | Value |
| --- | --- |
| Plan / phase | `plan/company-workflow-templates/README.md` (all four batches) / phase `cwt`, ID prefix `CWT` |
| Workflow | `implement-opus-reviewed-2_4` (skill dir `/Users/mac02/orca/workspaces/openbot/review-code/.claude/skills/implement-opus-reviewed-2_4`) |
| Record root | `/Users/mac02/orca/workspaces/openbot/review-code/plan/company-workflow-templates/phases/cwt/docs/` |
| Coordination | `/Users/mac02/orca/workspaces/openbot/review-code/plan/company-workflow-templates/COORDINATION.md`, revision 1 (created by this root at startup; no notices, no plan-wide instructions) |
| Root | Claude Code main session, Opus 5.5 (`claude-opus-5-5`), effort `xhigh` confirmed by the user 2026-12-21; root acts as author **A** |
| Reviewer B | **Opus 5.5 / `xhigh`**, general-purpose subagent, agent ID `a193af2368ecf98cb` — user-authorized substitution (2026-12-21 12:2x CET) for the workflow's Fable / `medium`: the first B (`a6f5149c5fd307a27`, Fable/medium) stopped with HTTP 429 "Fable limit, resets 21:00 Europe/Berlin" before writing any record |
| Worktree / branch | `/Users/mac02/orca/workspaces/openbot/review-code`, branch `review-code` |
| Starting commit | `a87acfa44776aa14bf8bc5633b7079997f317ec9` (`docs(plans): plan company workflow templates`, level with origin/main at start) |
| Preserved pre-existing work | untracked `.trail/learnings/2026-12-21-archiving-a-finished-fix-review-plan-mac02.md` (another session's learning; not ours, never edited or committed by this phase) |
| Snapshot exclusions | `plan/company-workflow-templates/phases/cwt/docs` and `plan/company-workflow-templates/COORDINATION.md` (workflow records only) |
| Context | `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` unset; user chose to leave it unset, so host default auto-compaction applies and the 75 % target is **not** in effect |
| Authorizations | Implementation in this worktree. No commit, push or deploy authorized yet (per memory: one commit of the accepted plan after the user confirms). |

### Resources

| Resource | Owner | Value |
| --- | --- | --- |
| Shared test DB (A) | A | `TEST_DATABASE_URL=postgres://mac02@localhost:5432/openbot_cwt_author` (fresh; recreated after each init-schema edit) |
| Shared test DB (B) | B | `TEST_DATABASE_URL=postgres://mac02@localhost:5432/openbot_cwt_review` |
| Per-test DBs | tests | `open_bots_own_<uuid>`, created and dropped by `own_database()` on the same server |
| Build cache | A and B, serialized | worktree `target/` (B builds only while the worktree is frozen and A is idle) |

## Original requirements

`plan/company-workflow-templates/README.md` (decisions D1–D10, data model, batches 1–4, final
gate, watch-outs), root `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`,
`src/adapters/persistence/AGENTS.md`, and the HTTP guides under `src/adapters/http/` for batches
2–3.

## Status

| Batch | Implementation | Review | Accepted in phase |
| --- | --- | --- | --- |
| 1 schema, domain, service, storage | not started — gate r1 changes required (CWT-B1-G-R1, F1–F6); r2 rechecked (CWT-B1-G-R2: F1–F3 open, low); r3 awaiting B | — | no |
| 2 JSON API | not started | — | no |
| 3 UI | not started | — | no |
| 4 docs, e2e replay, release | not started | — | no |

Next action: B rechecks gate CWT-B1-G r3 (below) against findings F1–F6. No dependent edits before B passes it.

---

## Batch 1 — architecture gate CWT-B1-G, revision r3 (2026-12-21)

r3 answers recheck round `CWT-B1-G-R2` (F1, F2, F3 still open, low): G3's opening and its
create/update/delete rows and the Trust prompt now name `authority::authorize_company_admin`
instead of Root / `authorize_target_on` (F1); new row AC1.22 for two simultaneous submits of one
copy key, the insert-conflict replay branch (F2); AC1.9 states its coverage, including delete
(F3). r2 is kept unchanged in `logs/CWT-B1-G-r2-decisions.md`.

### r2 (retained heading; the r2 changes below still apply)

r1 (immutable copy `logs/CWT-B1-G-r1-decisions.md`) was reviewed in round `CWT-B1-G-R1`: changes
required, findings CWT-B1-F1…F6. r2 changes, by finding:

| Finding | r2 change |
| --- | --- |
| F1 (high) | `ManageTemplates` is owners and admins by company membership, not `ManagementTarget::Root` (which also admits root-unit leads and sponsors). Service: membership check in `LifecycleAuthorizer`; commit: `authority::authorize_company_admin`. New AC1.16 (root lead refused). |
| F2 | Copy replay moves from the route into the service: after authorization and **before** the template read, and again when the insert reports a conflict. A retry after the template was updated or deleted returns the draft. New AC1.19. |
| F3 | Race and revocation tests use `competing_writes` with a write barrier on `own_database` (new barrier `WorkflowTemplates`), copy-vs-delete and revoke-vs-write in both orders, with a per-order assertion. |
| F4 | New rows AC1.17 (edit/archive/publish keep provenance; version stores none), AC1.18 (copy provenance after the template is deleted), AC1.20 (bound company copy exports as a procedure, unedited shipped copy as a template); `list` in AC1.2; SQLx metadata gate in AC1.15 (conditional). |
| F5 | G1 rationale corrected (accounts are deleted; no reader joins `users` for these ids). The summary's source workflow comes from a `LEFT JOIN` on `workflow_versions` and is `Option`; list and read tolerate a missing source version. |
| F6 (optional) | Adopted for copies: the commit-time check compares the template's `revision` **and** `created_at` (the row's incarnation), so a delete-and-recreate under one key fails the copy. Create-after-delete with a reused key is accepted: with no tombstone a key cannot remember a delete, and creating is then what the request asks for. |

The batch carries a schema change, a per-company concurrency protocol (limit and revision checks)
and a new authorization operation, so it is gated. The plan's D1–D10 stand; the decisions below
are the concrete forms found by tracing the code, plus the choices the plan left open.

### G1 — Schema (init migration, edited in place)

- New `public.workflow_templates` exactly as the plan's data model, with `PRIMARY KEY (company_id,
  id)` and `FOREIGN KEY (company_id) REFERENCES companies(id) ON DELETE CASCADE`.
  `created_by`/`updated_by` are `uuid NOT NULL` with no foreign key, the convention
  `workflow_versions.actor_id` follows. Accounts can be deleted (`user_lifecycle.rs:122`), so these
  are informational ids: no reader joins `users` on them (r2, F5).
- `workflow_definitions` gains `company_template_id uuid` and `company_template_revision bigint`
  inside its `CREATE TABLE` block, plus `workflow_definitions_company_template_check` (both null or
  both set; revision > 0; never together with `template_origin`). No foreign key (D5, D10).
- Late guards on `workflow_definitions` (inventory I1) do not reference column lists that would
  reject the new columns: `workflow_definition_owner_immutable` (UPDATE OF company_id,
  owner_agent_id), `workflow_definition_managing_department_default` (BEFORE INSERT, sets
  managing_department_id only), `workflow_definition_managing_department_immutable`,
  `native_mcp_private_definition` (BEFORE UPDATE OR DELETE on broker rows). No index beyond the PK:
  the per-company count and lookups use the `(company_id, id)` prefix.

### G2 — Authorization (r2)

- New `WorkflowOperation::ManageTemplates`: **company owners and admins only** (D1), decided by
  company membership (`CompanyMembership::administers_company`), not by a management target —
  `ManagementTarget::Root` resolves through `unit_management_role(.., NULL)` and also admits
  root-unit leads and sponsors (F1). In `LifecycleAuthorizer::authorize`, after the access context
  is loaded: `ManageTemplates` with a non-company association, or by a non-admin, is `NotFound`.
- List and read: `ListManaged` (`AnyUnit`, any unit manager), as the shipped list. Copy:
  `CopyTemplate(workflow)` → `DefinitionCreation(workflow)`. Saving a version (create; update with
  a new version) additionally requires `ManageDefinition(source workflow)` (D3).
- **Order in the service:** authorize the operation before any template or version read. For a
  save, `ManageTemplates` is checked first, then the version is read (it names the source
  workflow), then `ManageDefinition(source)` is checked. An outsider is refused at the first check
  before anything is read, so a missing and a forbidden template look the same.
- **Recheck at commit:** every persistence write opens `management::begin` (actor account lock),
  then rechecks inside the transaction: template create/update/delete call
  `authority::authorize_company_admin` (company row `FOR NO KEY UPDATE`, then owner/admin
  membership — the helper workflow tools already use) and, when saving a version,
  `management::authorize_target_on(Definition(source))`; a copy calls
  `management::authorize_target_on(DefinitionCreation(workflow))`. A member who loses the role
  while a write runs gets `NotFound` and nothing is written.

### G3 — Transaction and concurrency protocol

Both commit-time checks take `companies FOR NO KEY UPDATE` through `authorize_person_with_locks`:
`authority::authorize_company_admin` (template create, update and delete) and
`management::authorize_target_on` (a copy's `DefinitionCreation(workflow)`, and a saved version's
`Definition(source)` after the admin check). Every template write and every company-template copy
goes through one of them first, so they run one after another per company. Lock order is the existing `users FOR SHARE` (begin) → `companies` → membership rows →
template/definition rows. After the lock, each write reads and decides:

| Write | Order inside the transaction |
| --- | --- |
| create | `authorize_company_admin` + `authorize_target_on(Definition(source))` → existing row with the keyed id? same `created_from_version_id` → return it (`created: false`), else Conflict → count ≥ 64 → Conflict (limit text) → INSERT → commit |
| update | `authorize_company_admin` (+ `authorize_target_on(Definition(new source))` when the source is replaced) → `UPDATE … WHERE company_id, id, revision = expected RETURNING` → no row: row exists → Conflict ("The template changed; reload it."), else NotFound → commit |
| delete | `authorize_company_admin` → `DELETE … WHERE company_id, id, revision = expected` → no row: same Conflict/NotFound split → commit |
| copy | authorize DefinitionCreation(workflow) → read the template's `revision` and `created_at`: none → NotFound, either different from what the service read → Conflict → `creating_department_on` → `insert_copy_on` (same managing department and `copied` event as a shipped copy) → commit |

The replay check for create runs before the count, so a retry at the limit returns the stored
template. Create-after-delete with the same key creates again (F6 disposition above).

**Copy replay (r2, F2)** lives in `CompanyTemplateService::copy`, not the route: after
`CopyTemplate(workflow)` is authorized — which, when the keyed definition exists, is already a
check that the actor manages it (`DefinitionCreation` resolves through
`workflow_definition_management_role` for an existing definition) — the service reads the keyed
draft (`CompanyTemplates::existing_draft`, over `definitions::read_draft`). A draft whose origin is
`DraftOrigin::Company` naming the requested template is returned as a replay (`created: false`,
its current revision); any other draft under the key is a Conflict. Only then is the template
read. If the insert reports a Conflict (a concurrent retry won the primary key), the same check
runs again and returns the draft, or the original Conflict. So a retry after the template was
updated or deleted returns the copy it made (D6).

### G4 — Model and provenance

- Domain: `uuid_type!(CompanyTemplateId)` in `src/domain/workflow/ids.rs`, exported with the
  other ids.
- Application, new `src/application/workflow/templates/company.rs` (declared from
  `templates.rs`): `CompanyTemplateOrigin { template, revision }`,
  `DraftOrigin { Shipped(TemplateOrigin), Company(CompanyTemplateOrigin) }`,
  `CompanyTemplateSummary` (id, revision, title, description, source version, source workflow as
  `Option<WorkflowId>` from a `LEFT JOIN` on `workflow_versions` — `None` once that version is
  gone, e.g. an agent-owned workflow deleted with its agent (F5) — created at, updated at; **no
  source**, so a list never loads up to 64 × 256 KiB), `CompanyTemplate` (summary + source), the
  port `CompanyTemplates` (`list`, `get`, `version_source`, `existing_draft`, `insert`, `update`,
  `delete`, `insert_copy`; every method required, no defaults), prepared commands whose
  constructors only the service can call (as `PreparedTemplateCopy`), and
  `CompanyTemplateService` (`list`, `read`, `create`, `update`, `delete`, `copy`). `list`/`read`
  are added beyond the plan's four so the JSON route and the UI share one authorize-then-read path.
- `CompanyWorkflowDraft.origin: Option<DraftOrigin>`. Every construction site keeps its meaning
  (inventory I3); edits carry the origin unchanged.
- Persistence: `DraftRow` reads `company_template_id`/`company_template_revision` with
  `template_origin` (both present → invalid row error); `insert_draft` binds all three;
  `workflow_versions` stores only the shipped JSON, as today, and gets nothing for company copies
  (D5). `VersionRow::restore` restores no company origin: its consumers use the bundle or the
  publication request only (inventory I4).
- Bounds: the template's title/description/source are a `lifecycle::DraftContent` and are checked
  with `DraftContent::check` — the same bounds and the same function as a definition draft (D7);
  `rebase_workflow_id` re-checks the source bound after rebasing.
- Source: never recompiled on save (D2). `rebase_workflow_id` (decode + parse, root scalar only)
  rebases a version's source to the template id on save and the template source to the new
  workflow id on copy.
- A version of an archived workflow may be saved: versions are immutable and
  `workflow_definition_management_role` does not depend on `archived`. A native-MCP broker's
  version is `NotFound` (`version_source` excludes `native_mcp_brokers` by workflow and by
  version).

### G5 — Errors (reusing `TemplateError`, no new variant)

| Case | Error | Status |
| --- | --- | --- |
| absent template | `TemplateError::Missing` ("Workflow template not found") | 404 |
| absent or broker-owned version | `Application(NotFound("Workflow version not found"))` | 404 |
| stale `expected_revision` / copy revision | `Application(Conflict("The template changed; reload it."))` — D4's text; `StaleRevision`'s text names the shipped catalogue | 409 |
| 65th template | `Application(Conflict("This company already has 64 workflow templates. Delete one first."))` — `Limit` maps to 400, D7 requires a conflict | 409 |
| create key reused for another version | `Application(Conflict(…))` | 409 |
| copy key already names a draft that is not a copy of this template | `Application(Conflict(…))` | 409 |
| non-admin (incl. root lead) on create/update/delete | `Application(NotFound(…))` from authorization | 404 |
| bounds | `DraftContent::check` → `BadRequest` | 400 |
| rebase failure | `TemplateError::Validation` | 422 |

### G6 — Readers of `template_origin` (plan batch 1 step 5)

See inventory I2. Intended result holds: the definition read model gains
`company_template: Option<CompanyTemplateOrigin>`; `unit_procedures`, `available_on` and
`unedited_template` stay unchanged and are proved by DB tests; `workflow_versions` gets nothing.

### Inventories

| ID | Claim | Search | Hits | Disposition |
| --- | --- | --- | --- | --- |
| I1 | No late schema guard rejects the new definition columns | `grep -n workflow_definitions` over the init schema; read every trigger/ALTER on it | owner FK/key + `workflow_definition_owner_immutable`; managing-department FK, default and immutable triggers; `native_mcp_private_definition`; FK references from events, versions, learning tables | none references the new columns; unchanged |
| I2 | Every reader of `template_origin` is decided | `grep -rn template_origin src migrations` (non-test) | `routes/workflows/definitions.rs:35` summary JSON; `:519` shipped copy replay; `ui/authoring/mod.rs:339` header; `blueprint_bindings.rs:45,75,285` (`unedited_template`); `blueprint_bindings.rs:1020` (`unit_procedures`); `provisioning_blueprint_tools.rs:479` (`available_on`); `workflow/reads.rs:50,419,443`; `rows.rs` (Draft/Version rows); `application/workflow/reads.rs:60`; `definitions.rs:80,490` (writes) | summary JSON gains `company_template` (batch 2); shipped replay unchanged; company copy replay is in the service and compares the draft's `DraftOrigin::Company` template (r2); header shows company provenance (batch 3); `unedited_template`, `unit_procedures`, `available_on` unchanged (DB tests); read model gains `company_template` (batch 1); rows map both; definition insert binds both; version insert keeps shipped JSON only |
| I3 | Every `CompanyWorkflowDraft` origin construction keeps its meaning | `grep -rn "::saved(\|from_template(\|\.origin()"` | `contracts.rs` copied/from_template (Shipped); `lifecycle/definitions.rs:26,183` (carry); `rows.rs:63` (restore); `provisioning_blueprint.rs:263` (from_template), `:531` (None), `:551-552` (carry), `:1360` (None); `provisioning_native.rs:245`, `learning/pass.rs:759` (from_template); tests | type changes to `Option<DraftOrigin>`; carried values pass through unchanged; shipped constructors wrap `DraftOrigin::Shipped` |
| I4 | Nothing reads a version's origin to decide behaviour | callers of `VersionRow`/`VERSION_COLUMNS`/`read_publication` | `definitions.rs` `read_publication` (replay: request equivalence + bundle), `selectable_version_on` (bundle), `binding_rows.rs:101` `read_version` (bundle); one test compares a shipped publication's origin | company copies' versions restore without origin; no behaviour reads it |
| I5 | Every writer of `workflow_definitions` sets the new columns correctly | `grep -rn "INSERT INTO workflow_definitions\|UPDATE workflow_definitions"` | production: `definitions.rs:79` `insert_draft` (all copies and drafts), `:307` `save_draft_on` UPDATE (does not touch origin columns), `native_mcp/registry.rs:133` (broker definition, no origin); tests: direct INSERT/UPDATE fixtures | `insert_draft` binds both columns; UPDATE leaves provenance as stored; broker and test fixtures leave NULL |
| I6 | One surface owns template writes | design | `CompanyTemplateService` (JSON batch 2, UI batch 3); blueprints and the Agent Builder name shipped templates only (D9) | no other writer |
| I7 | Owner/admin-only checks have one app-layer and one commit-time form | `trail grep authorize_company_admin`, `grep administers_company src/application` | commit: `authority::authorize_company_admin` (workflow tools, memory tenants, local agents); app: `membership.administers_company()` (attention, company use cases) | template writes reuse both; no new helper |

### Risk prompts (batch 1)

- **Production reach:** batch 1 adds `WorkflowServices::company_templates()` (production
  construction with `ProductionAuthorizer` over `PostgresPersistence`); routes reach it in batch 2
  and the UI in batch 3. Batch 1 DB tests enter through `CompanyTemplateService` over
  `PostgresPersistence` with the production `LifecycleAuthorizer`.
- **Trust:** a caller proves company owner/admin membership (and management of the source workflow
  when saving) at the service (`LifecycleAuthorizer`) and again at commit
  (`authorize_company_admin`, `authorize_target_on(Definition(source))`). Template text is company-authored and is rendered only in
  batch 3 (escaped).
- **Provider contract:** n/a.
- **State:** no non-terminal states; a template is one row; delete is final; copies are
  independent.
- **Bounds:** 64 templates per company (new, D7) with the competing-creators test as its failing
  signal; title/description/source bounds shared with definitions; list ≤ 64 rows without source.
- **Concurrency:** claimants are concurrent creates at 63, concurrent updates with one
  `expected_revision`, copy vs delete, copy vs update, a write vs the writer's demotion, and two
  retries of one copy key; all serialize on the company row and decide after the lock (G3). Tests
  force the interleaving with `competing_writes` (F3).
- **Secrets:** none.
- **Copy:** the module comment in `templates.rs` claiming no production storage is corrected;
  docs are batch 4.

### Verification plan (batch 1, r2)

Race and revocation rows use `competing_writes(pool, WriteBarrier::…, first, second)` on
`own_database` (`src/adapters/persistence/managed_desk_test_support.rs`): the first writer is held
after its company lock on a table barrier, the second is observed waiting on that backend, then
the first is released. A new barrier `WriteBarrier::WorkflowTemplates` (`LOCK TABLE
workflow_templates IN SHARE MODE`) holds a template write; `DefinitionEvents` holds a copy.

| Criterion (plan batch 1 / finding) | Production path and case | Decisive assertion | Planned check |
| --- | --- | --- | --- |
| AC1.1 schema | init migration on a fresh DB | table, columns and CHECK exist; a row with both `template_origin` and `company_template_id`, or only one of id/revision, is rejected | `SQLX_OFFLINE=false cargo sqlx migrate run` on fresh DB; DB test `company_templates_schema_rejects_mixed_provenance` |
| AC1.2 authorization first | `CompanyTemplateService` with a store that counts reads | outsider and member get NotFound with zero template/version/draft reads, for list, read, create, update, delete and copy | unit test `company_templates_authorize_before_any_lookup` |
| AC1.3 missing / stale | service over fake store; DB | missing → NotFound; stale revision on update/delete/copy → Conflict with D4 text | unit test `company_templates_missing_is_not_found_and_stale_is_conflict`; DB round trip |
| AC1.4 bounds at edges | service create/update | title 256 ok / 257 refused; blank refused; description 4096 ok / 4097 refused | unit test `company_templates_bounds_at_the_edges` |
| AC1.5 root ids | create and copy | saved source's root `workflow_id` is the template id; copy's root id is the new workflow id; copy origin is `Company{id, revision}` | unit test `company_templates_rebase_root_ids`; DB round trip |
| AC1.6 round trip | `PostgresPersistence` | create, list/read, update (metadata; then source from another version), copy (draft row has the company columns and no `template_origin`, a `copied` event, the creating department), delete; read model `company_template` | DB test `company_templates_create_update_copy_delete_round_trip` |
| AC1.7 create replay | keyed id reused | same version → same template, `created: false`; another version → Conflict; replay at the limit returns the template | DB test `company_templates_create_replays_by_key` |
| AC1.8 limit | 64 rows | 65th create → Conflict with D7 text, no row written | DB test `company_templates_refuse_the_65th` |
| AC1.9 revoke at commit | admin demoted (owner clears the admin role, a real writer) vs the admin's template write, both orders | demotion first: the write (service preflight already passed) → NotFound, no template row/change; write first: write commits, then demotion | DB test `company_templates_demotion_and_write_in_both_orders`: create in both orders; then, demotion first, update, delete and copy each → NotFound with the template row (revision, title) and the definitions table unchanged. Copy is included although copy authority is `DefinitionCreation`, not admin: a demoted admin holding no unit role manages no unit, so `DefinitionCreation` (`unit_management_role` on the actor's default unit) is NULL at commit and refuses it too |
| AC1.10 native MCP | broker's version | create → NotFound; no row; `version_source` → None | DB test `company_templates_refuse_native_mcp_broker_versions` (native MCP fixture) |
| AC1.11 D9 readers | `unit_procedures`, `available_on` | company copy listed in both; shipped copy in neither | DB test `company_templates_copies_are_procedures_and_shipped_copies_are_not` |
| AC1.12 competing creates | two creates at 63, barrier on the first's INSERT | first succeeds, second gets the limit Conflict; exactly 64 rows | DB test `company_templates_competing_creates_at_63` |
| AC1.13 competing updates | two updates with one `expected_revision`, barrier on the first's UPDATE | first succeeds (revision 2), second gets the stale Conflict; stored title is the first's | DB test `company_templates_competing_updates` |
| AC1.14 copy vs delete | both orders | copy first: copy Ok (draft with company columns at the old revision and a `copied` event), then delete Ok; delete first: delete Ok, copy NotFound, no definition row and no event under the copy's id | DB test `company_templates_copy_and_delete_in_both_orders` |
| AC1.15 gates | — | fmt, offline check, `source_modules`, migrate on fresh DB; SQLx metadata gate from `scripts/check.sh` only if a `query!` macro is added (none planned) | commands in Check results |
| AC1.16 root lead (F1) | a lead of the root unit | create/update/delete → NotFound, nothing written; the same lead may list, read and copy | DB test `company_templates_root_lead_cannot_manage_but_can_copy` |
| AC1.17 copy edits (F4, D5) | save a new revision, publish, archive a company copy | `company_template` unchanged after each; the published `workflow_versions.template_origin` is NULL | DB test `company_templates_copy_provenance_survives_edit_publish_archive` |
| AC1.18 delete keeps copies (F4, D10) | delete the template | copy's `company_template` still names the deleted id and revision | part of `company_templates_create_update_copy_delete_round_trip` |
| AC1.19 copy replay (F2, D6) | retry the copy key after the template was updated, and after it was deleted; key naming another draft | both retries return the same draft, `created: false`; other draft → Conflict | DB test `company_templates_copy_replays_after_update_and_delete` |
| AC1.20 bound copy export (F4, D9) | bind a published company copy on a desk; export the unit | binding exports as a procedure; an unedited shipped copy still exports as `template: <name>` | DB test `blueprint_binding_company_template_copy_exports_as_a_procedure` in `blueprint_binding_tests.rs` |
| AC1.22 simultaneous copy submits (F2, D6) | two copies with one key, barrier `DefinitionEvents` holding the first after its definition insert | first → created; second's insert hits the primary key → Conflict → service replay check → the same draft, `created: false`; exactly one definition row and one `copied` event | DB test `company_templates_simultaneous_copy_submits_return_one_draft` |
| AC1.21 copy ABA (F6) | template deleted and re-created under the same key between the copy's read and its commit | copy → Conflict, no draft | DB test `company_templates_copy_refuses_a_recreated_template` (prepared copy reaches persistence after the recreate) |

Stand-ins: unit tests use the template `Store` double for authorization ordering and bounds; they
do not prove the SQL recheck, which the DB tests cover.

## Check results

(none yet)
