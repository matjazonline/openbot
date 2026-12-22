# TASK — company-workflow-templates, phase `cwt`

> **No backward compatibility.** Schema changes edit the init migration in place and the database
> is reset; no backfills, dual reads/writes, legacy decoders or staged rollouts.

## Identity

| Field | Value |
| --- | --- |
| Plan / phase | `plan/company-workflow-templates/README.md` (all four batches) / phase `cwt`, ID prefix `CWT` |
| Workflow | `implement-neon-reviewed-2-4` (skill dir `/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4`), continuing from prior Claude Code session (`implement-opus-reviewed-2_4`) after Batch 3 R2 PASS |
| Record root | `/Users/mac02/orca/workspaces/openbot/review-code/plan/company-workflow-templates/phases/cwt/docs/` |
| Coordination | `/Users/mac02/orca/workspaces/openbot/review-code/plan/company-workflow-templates/COORDINATION.md`, revision 2 (no notices, no plan-wide instructions) |
| Root | Antigravity main session, Gemini 4 Neon (High) (`gemini-4-neon-high`, conversation `2a123300-ae4b-4c86-82f0-6fd0e84ddfcc`); acts as author **A** for Batch 4 + final gate (batches 1–3 authored by prior Claude Code Opus 5.5 / `xhigh` root) |
| Reviewer B | Batches 1–3: Claude Code subagent **Opus 5.5 / `xhigh`** (`a193af2368ecf98cb`, PASS through CWT-B3-R2). Batch 4: fresh B `reviewer-cwt` via `swarm` (`5b9a5ccd-3b77-4651-9453-690b1576f055`), started on `claude-opus-5-5-high` (`3p-weekly` 2%, `3p-5h` 5%), hit HTTP 429 (`3p-weekly` 0%, resets `2026-12-28T08:52:50Z`), switched in-place via `swarm model` to **Gemini 4 Neon (High)** (`gemini-4-neon-high`; `gemini-weekly` 60%, `gemini-5h` 71%) |
| Worktree / branch | `/Users/mac02/orca/workspaces/openbot/review-code`, branch `review-code` |
| Starting commit | `a87acfa44776aa14bf8bc5633b7079997f317ec9` (`docs(plans): plan company workflow templates`, level with origin/main at start) |
| Preserved pre-existing work | untracked `.trail/learnings/2026-12-21-archiving-a-finished-fix-review-plan-mac02.md` (another session's learning; not ours, never edited or committed by this phase) |
| Snapshot exclusions | `plan/company-workflow-templates/phases/cwt/docs` and `plan/company-workflow-templates/COORDINATION.md` (workflow records only) |
| Context | Antigravity host-default auto-compaction (no 75% override exposed; prior Claude Code session also left `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` unset) |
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
| 1 schema, domain, service, storage | implemented and corrected; frozen digest `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f` (base `a87acfa4`, working tree) | B **PASS** CWT-B1-R2 (13:34 CET); findings F1–F8 closed | **accepted in phase** 2026-12-21 by root (digest recomputed and matching; coordination r1, no notices; notes CWT-B1-G-R1…R3, CWT-B1-R1, CWT-B1-R2 saved). Not integrated/committed. |
| 2 JSON API | implemented and corrected; frozen digest `6b219e7d033450c6e031d9458d72c17f189dfe96bf3403a3eac64be5af019706` | B **PASS** CWT-B2-R2; F1 fixed, F2 declined (closed) | **accepted in phase** 2026-12-21 by root (digest recomputed and matching; coordination r1, no notices; notes CWT-B2-R1, CWT-B2-R2 saved). Not committed. |
| 3 UI | implemented and corrected; frozen digest `11a2f6c32e2af6c8f62238b37113a26c28fee0b9c074a358668d5d6e9d4b94d6` | B **PASS** CWT-B3-R2; F1 fixed, F2 adopted (both closed) | **accepted in phase** 2026-12-21 by root (digest recomputed and matching; `check-evidence.py` valid; coordination r2, no notices; notes CWT-B3-R1, CWT-B3-R2 saved). Not committed. |
| 4 docs, e2e replay, release | implemented and corrected; final gate `./scripts/check.sh` run; post-gate fixes (`assets/app.css`, Clippy `manual_non_exhaustive`, `plan/company-workflow-templates/README.md` record) frozen at digest `6df015a47903838cc9875fa5306dcea7a6e673d00215fa78af860a643976fedc` | B **PASS** CWT-B4-R2 (Batch 4) and **PASS** CWT-FINAL-R1 (post-final-gate delta); all findings closed | **accepted in phase** 2026-12-21/22 by root (digest recomputed and matching; all 9 `CWT-*` manifests valid; coordination r2, no notices). Not committed; machine-limited CI gates recorded in `plan/company-workflow-templates/README.md`. |

Next action: phase `cwt` complete and accepted in worktree; awaiting user decision on commit/push (and whether to include `.trail/learnings/2026-12-21-new-persistence-port-methods-and-types-mac02.md`). `reviewer-cwt` stopped.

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

### Batch 1 (2026-12-21, author A; logs under `logs/`)

Environment: macOS, local PostgreSQL at localhost:5432; DB-backed tests with
`TEST_DATABASE_URL=postgres://mac02@localhost:5432/openbot_cwt_author[_1..4]` (fresh databases,
created after the init-schema edit); race tests take `own_database()` per test via `Fixture::new`.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Fresh migrate (AC1.1, AC1.15) | `SQLX_OFFLINE=false cargo sqlx migrate run` (`DATABASE_URL=…/openbot_cwt_author`, fresh) | PASS (first attempt failed: inline FK before `companies` PK; FK moved to the late FK section) | `B1-migrate-fresh.txt` |
| New tests (AC1.1–1.9, 1.11–1.19, 1.21, 1.22) | `cargo test --locked --offline --lib company_templates_` | PASS 17/17 | `B1-author-company-templates-run1.txt` |
| AC1.10, AC1.20 | `cargo test --locked --offline --lib -- company_templates_refuse_native_mcp blueprint_binding_company_template` | PASS 2/2 | `B1-author-native-and-export-run1.txt` |
| Regression g1 | test binary filters `application::workflow::templates::` `application::workflow::lifecycle::` `persistence::workflow::reads` `persistence::workflow::tests::workflow_sql_` `native_mcp_tests::private_tests` | PASS 48 (1 pre-existing `#[ignore]`) | `B1-regression-g1-templates-lifecycle-reads.txt` |
| Regression g2 | `blueprint_binding` `blueprint_export` | PASS 28 | `B1-regression-g2-blueprint.txt` |
| Regression g3 | `provisioning_dispatch` `delegated_definition` | PASS 45 | `B1-regression-g3-provisioning-delegated.txt` |
| Regression g4 | `routes::workflows::tests::lifecycle_tests` `routes::workflows::ui` | PASS 107 (2 pre-existing `#[ignore]`) | `B1-regression-g4-http-workflows.txt` |
| fmt | `cargo fmt --all -- --check` | PASS | `B1-gate-fmt.txt` |
| offline compile | `cargo check --locked --offline --all-targets` | PASS | `B1-gate-check.txt` |
| module roots | `cargo test --locked --offline --test source_modules` | PASS 8/8 | `B1-gate-source-modules.txt` |
| SQLx metadata gate | — | NOT EXERCISED: no `query!` macro added (runtime queries only) | — |
| transport / integration / workflow-sample boundary scripts | — | NOT EXERCISED: no transport, integration or workflow-sample paths touched | — |

### Batch 1 verification mapping — actual tests

| Row | Actual test (module) | Status |
| --- | --- | --- |
| AC1.1 | `company_templates_schema_rejects_mixed_provenance` (persistence::workflow::tests::company_templates_tests) + fresh migrate | PASS |
| AC1.2 | `company_templates_authorize_before_any_lookup` (application::workflow::templates::tests::company_cases): list, read, create, update, delete, copy for outsider and member; store read counter 0 | PASS |
| AC1.3 | `company_templates_missing_is_not_found_and_stale_is_conflict` (unit); DB: stale/missing delete in the round trip | PASS |
| AC1.4 | `company_templates_bounds_at_the_edges` (unit) | PASS |
| AC1.5 | `company_templates_rebase_root_ids` (unit); DB root ids in the round trip | PASS |
| AC1.6, AC1.18 | `company_templates_create_update_copy_delete_round_trip` | PASS |
| AC1.7 | `company_templates_create_replays_by_key`; replay at the limit in `company_templates_competing_creates_at_63_and_the_65th` | PASS |
| AC1.8, AC1.12 | `company_templates_competing_creates_at_63_and_the_65th` (barrier `WorkflowTemplates`) | PASS |
| AC1.9 | `company_templates_demotion_and_write_in_both_orders` (write first: barrier `WorkflowTemplates`; demotion first: barrier `DepartmentRoles`, owner `clear_role(Admin)` on the root unit; fresh admins via `company_person(Admin)` hold no unit role) | PASS |
| AC1.10 | `company_templates_refuse_native_mcp_broker_versions` (local_agents::management native_mcp private_tests; real broker via `McpSetup`) | PASS |
| AC1.11 | `company_templates_copies_are_procedures_and_shipped_copies_are_not` (`unit_procedures`; `available_on` through a `#[cfg(test)]` re-export, visibility widened to `pub(in crate::adapters::persistence)`) | PASS |
| AC1.13 | `company_templates_competing_updates` | PASS |
| AC1.14 | `company_templates_copy_and_delete_in_both_orders` (copy first: `DefinitionEvents`; delete first: `WorkflowTemplates`) | PASS |
| AC1.16 | `company_templates_root_lead_cannot_manage_but_can_copy` (Lead assigned on the root unit via `assign_role`) | PASS |
| AC1.17 | `company_templates_copy_provenance_survives_edit_publish_archive` | PASS |
| AC1.19 | `company_templates_copy_replays_after_update_and_delete` | PASS |
| AC1.20 | `blueprint_binding_company_template_copy_exports_as_a_procedure` (department::tests::blueprint_binding) | PASS |
| AC1.21 | `company_templates_copy_refuses_a_recreated_template` (a `CompanyTemplates` wrapper deletes and re-creates the template under the key just before delegating the copy's commit) | PASS |
| AC1.22 | `company_templates_simultaneous_copy_submits_return_one_draft` (barrier `DefinitionEvents`) | PASS |

Stand-in limits: the unit tests' `Store`/`Templates` doubles prove ordering and bounds only; the
`Recreating` wrapper (AC1.21) stands in for a concurrent delete+create between the service read
and the commit, which the company lock otherwise makes a narrow window. The JSON summary field,
routes and UI are batches 2–3; batch 1 has no production route yet (`WorkflowServices::company_templates()` is the production construction).

### Batch 1 diff notes (for review)

- `available_on` visibility widened from private to `pub(in crate::adapters::persistence)` with a
  `#[cfg(test)]` re-export in `provisioning.rs` (existing pattern: `blueprint::oversized`).
- `WriteBarrier` gains `DepartmentRoles` and `WorkflowTemplates` (test support).
- Definition summary/detail reads switched from tuples to named `FromRow` structs (src/AGENTS.md
  "Name your tuples") while adding the two columns.

### Batch 1 corrections after CWT-B1-R1 (2026-12-21)

- **F7 (evidence):** the 13:10:44–47 edits to 13 batch files were `cargo fmt --all`, run as the
  first step of the command that ran AC1.10/AC1.20 (`logs/B1-author-native-and-export-run1.txt`);
  `B1-author-company-templates-run1.txt` (13:09:51) therefore ran on pre-format source. The
  AC tests were rerun on the final tree after formatting: `logs/B1-R2-author-company-templates.txt`
  (20/20 PASS); manifest `logs/CWT-B1-R2.evidence.json` points the AC rows at it. Earlier logs are
  kept unchanged.
- **F8 (optional, adopted):** `insert_company_template_copy` now reports a draft already at the
  key as a Conflict right after the `DefinitionCreation` recheck and before the template read, so
  the service's replay check returns the draft even when the template was deleted after the first
  submit committed. Test `company_templates_copy_retry_racing_a_delete_returns_the_draft` (the
  test wrapper `Recreating` was renamed `BeforeCopyCommit` and reused).
- **Module comment:** `templates.rs` no longer claims JSON/UI routes for company-template copies
  (they arrive in batches 2–3).
- **Port names vs gate:** implemented names are feature-specific to avoid collisions on
  `PostgresPersistence` (first build failed on `delete` and `VersionSource`): `list` →
  `list_company_templates`, `get` → `company_template`, `version_source` →
  `published_version_content` (type `PublishedVersionContent`), `existing_draft` →
  `keyed_copy_draft`, `insert`/`update`/`delete`/`insert_copy` →
  `insert_company_template`/`update_company_template`/`delete_company_template`/
  `insert_company_template_copy`. Behaviour as gated.
- Frozen digest after corrections: `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f`.

### Batch 1 acceptance (root, 2026-12-21)

Accepted in phase at digest `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f`
on B's explicit PASS (round CWT-B1-R2). Evidence: `logs/CWT-B1-R2.evidence.json` (validated) plus
B's reruns `logs/CWT-B1-R1-reviewer-*.txt`, `logs/CWT-B1-R2-reviewer-*.txt`. Note: the R2
manifest's fmt entry cites the pre-correction fmt log; B's `CWT-B1-R2-reviewer-fmt-check.txt`
covers the final tree. Unexercised: SQLx metadata gate (no `query!` macro). A repo learning
(`.trail/learnings/2026-12-21-new-persistence-port-methods-and-types-mac02.md`) was held outside
the worktree during the review so the digest stayed fixed, and restored after acceptance.

### Batch 2 (JSON API) — author A, 2026-12-21

No architecture gate: routes follow the established workflow route patterns (`keyed_id`,
`revision`, `deny_unknown_fields`, handlers over a service that authorizes).

Changes: `src/adapters/http/routes/workflows/company_templates.rs` (new: list, read, create,
update, delete, copy; `save_company_template` and `copy_company_template_draft` are
`pub(in routes)` for the batch 3 UI); `mod.rs` routes `{company}/company-workflow-templates[/{id}[/copy]]`;
`definitions.rs` summary JSON gains `company_template` `{template_id, revision}` or null;
tests `company_template_tests.rs` (new), `tests.rs` (`Ids.company_template`, made by
`resources()` through the create route), `tenancy_tests.rs` (probe now 28 routes; company
template routes on foreign ids must be exactly 404).

Key derivation: create `keyed_id("workflow.company_template", company, key)` → template id;
copy `keyed_id("workflow.company_template_copy", company, key)` → draft id (distinct domain
from shipped copies). Status: create 201 / replay 200; copy 201 / replay 200; delete 204.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| New route tests + tenancy | test binary `company_template_ tenancy_tests` (final tree) | PASS 7/7 (incl. AC1.20 export test matched by the filter) | `B2-author-routes-run2.txt` (run1 before the tenancy edit: `B2-author-routes-run1.txt`, 5/5) |
| Workflow route regression | `routes::workflows::tests:: --skip company_template_ --skip tenancy_tests` (final tree) | PASS 47 (1 pre-existing ignore) | `B2-regression-g1-workflow-route-tests-run2.txt` |
| Workflow UI regression | `routes::workflows::ui::authoring`; `routes::workflows::ui::runs` `…ui::decisions` `…ui::tests`; `routes::workflows::board::tests` `…decisions::teach_form_tests` | PASS 73 (2 pre-existing ignores) / 29 / 3 — all 161 `routes::workflows::` tests covered across runs | `B2-regression-g2-workflow-ui-authoring.txt`, `B2-regression-g3-workflow-ui-other.txt`, `B2-regression-g4-workflow-rest.txt` (UI files untouched by the tenancy edit) |
| fmt | `cargo fmt --all -- --check` | PASS | `B2-gate-fmt-run2.txt` |
| offline compile | `cargo check --locked --offline --all-targets` | PASS | `B2-gate-check-run2.txt` |
| module roots | `cargo test --locked --offline --test source_modules` | PASS 8/8 (no file added after it) | `B2-gate-source-modules.txt` |
| transport boundary | `bash scripts/transport-boundary-check.sh` with `rg` on PATH via a scratchpad wrapper that execs Claude Code's bundled ripgrep 14.1.1 (system `rg` absent; first run exited 2 "ripgrep (rg) is required") | PASS | `B2-gate-transport-boundary-run2.txt` |
| integration / workflow-sample gates | — | NOT EXERCISED: no integration or workflow-sample paths touched | — |

| Row | Requirement (plan batch 2 + HTTP AGENTS.md) | Actual test | Status |
| --- | --- | --- | --- |
| AC2.1 | routes and bodies per the table; `deny_unknown_fields`; mounts without conflict | `company_template_bodies_refuse_unknown_fields`; `workflow_routes_mount_in_the_app_router` | PASS |
| AC2.2 | owner and admin do everything; unit lead lists, reads, copies and gets 404 on create/update/delete; member and outsider 404 on everything | `company_template_routes_by_role` (lead = lead of a unit under the root, made through `create_department`) | PASS |
| AC2.3 | create and copy replay (201 then 200, same id); key reused for another version/template 409; copy retry after delete 200 | `company_template_routes_replay_keys_and_refuse_stale_revisions` | PASS |
| AC2.4 | stale `expected_revision` (update, delete) and copy `revision` 409; revision 0 400 | same test | PASS |
| AC2.5 | definition summary `company_template` on list and read; null on the template's source workflow; copy's `template_origin` null | `company_template_routes_definition_summary_names_the_template` | PASS |
| AC2.6 | another tenant's valid template id and version under the caller's company: 404 and unchanged | `workflow_routes_refuse_other_tenants_and_members` | PASS |

Stand-in limits: handlers are called directly, as the existing workflow route tests do; the axum
JSON/Query extractor rejection of unknown fields is proven through serde only, and session/CSRF
is not on this JSON path (bearer/session auth via `AuthenticatedUser`, unchanged).

### Batch 2 corrections after CWT-B2-R1 (2026-12-21)

- **F1 (test):** the tenancy probe for `company_templates.update` sent the foreign `version_id`,
  so its 404 came from the version check before the template was named. The probe now sends
  `version_id: null`, so the foreign template id alone decides it (a foreign version stays
  covered by `company_templates.create`'s probe). Rerun: `logs/B2-R2-author-routes.txt` (7/7);
  fmt and all-targets check rerun on the final tree. First attempt at the edit did not apply
  (rustfmt had reflowed the line); the rerun after it was discarded and repeated after the edit.
- **F2 (optional, declined):** the definition summary keeps `company_template: {template_id,
  revision}` rather than the plan's `{id, revision}`, matching the company-template routes' own
  `template_id`; batch 4 docs will state this name.
- Frozen digest after corrections: `6b219e7d033450c6e031d9458d72c17f189dfe96bf3403a3eac64be5af019706`.

### Batch 2 acceptance (root, 2026-12-21)

Accepted in phase at digest `6b219e7d033450c6e031d9458d72c17f189dfe96bf3403a3eac64be5af019706`
on B's explicit PASS (CWT-B2-R2). Evidence: `logs/CWT-B2-R2.evidence.json` (validated) plus B's
reruns `logs/CWT-B2-R1-reviewer-*.txt`, `logs/CWT-B2-R2-reviewer-*.txt`. Process note from B
adopted: from batch 3 on, each run gets a new log name; superseded logs are kept.

### Batch 3 (UI) — author A, 2026-12-21

No architecture gate (established workspace patterns: keyed forms, `FormFields`, htmx re-render
in place, `WRITE_ROUTES`).

Changes:
- **Read model (touches accepted batch 1):** `CompanyTemplateSummary.source_workflow:
  Option<WorkflowId>` became `saved_from: Option<SavedFrom {workflow, title, draft_revision}>`
  (the source version's own, immutable title and draft revision, joined from `workflow_versions`;
  all-or-none, a half row is `invalid()`), for the row's "saved from <title> version <id> (draft
  revision n)". JSON unchanged (`source_workflow_id` from `saved_from.workflow`). Batch 1 test
  `company_templates_create_update_copy_delete_round_trip` now asserts the three fields.
- **Service:** `CompanyTemplateService::saveable_version` (ManageTemplates, then the existing
  `saved_version`: ManageDefinition of the version's workflow; broker versions not found) for the
  form's prefill.
- **Pages:** new `pages/workflow_authoring/company_templates.rs` (`company_templates_section`,
  `company_template_form`, `COMPANY_TEMPLATE_NOTE`); `WorkflowNewPane` gains the rendered
  section and a success banner; `WorkflowHeader.company_template: Option<CompanyTemplateOrigin>`
  (`Present(title)` / `Deleted`); `VersionsView.save_template` adds a per-version "Save as
  company template" button (hx-get into `#company-template-form`) for owners and admins.
- **Routes** (`ui/authoring/mod.rs`, handlers in new `ui/authoring/company_templates.rs`):
  POST `/ui/workflows/company-templates` (save: `target=new` keyed through the JSON route's
  `save_company_template`; `target=<id>@<rev>` replaces the source via service `update` with a
  version), POST `…/{template_id}/update` (details), POST `…/{template_id}/delete`, POST
  `…/{template_id}/copy` (via `copy_company_template_draft`), GET `…/form`. The four POSTs are
  in `WRITE_ROUTES` (16 → 20). Refusals (Conflict, NotFound, BadRequest, diagnostics) re-render
  the region with the command's message: the "New" pane for copy/update/delete, the form for save.
- `Ui::unit_access` (CompanyAccess) backs the owner/admin hint on the "New" pane; the Versions
  tab uses the existing `managed_company` check that already gates the tool form (same rule:
  owner or admin). `render_pane` now returns `AppResult` (it reads the template for the header);
  its four callers propagate.
- **Copy check (plan):** the save form's note now reads: "{COMPANY_TEMPLATE_NOTE}" =
  "The template keeps this version's title, description and source. Bindings, schedules and the
  connections chosen for its tools are not included: a copy chooses its own connections in the
  editor before it is published." Verified by
  `company_templates_ui_copy_of_an_mcp_workflow_chooses_its_connection_in_the_editor`: a fresh copy
  of an MCP workflow opens with "Connections for the draft's tools" and the connection's option.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| New + affected tests | test binary `company_templates_ every_workspace_write_refuses_a_cross_origin_cookie_post company_template_` | PASS 30/30 (final tree) | `B3-author-run3.txt` (run1 before the busy label, run2 before the lead assertion; kept) |
| Workflow UI regression | `routes::workflows::ui::` | PASS 107 (2 pre-existing ignores) | `B3-regression-g1-workflow-ui-run2.txt` (after the busy-label edit; run1 kept) |
| Workflow JSON routes | `routes::workflows::tests::` + board + teach form | PASS 56 (1 pre-existing ignore) | `B3-regression-g2-workflow-routes-run1.txt` (before the busy-label markup edit only) |
| Page rendering | `adapters::http::pages::` | PASS 248 (4 pre-existing ignores) | `B3-regression-g3-pages-run2.txt` |
| fmt / all-targets / module roots / transport boundary | as in batch 2 | PASS | `B3-gate-fmt-run2.txt`, `B3-gate-check-run2.txt`, `B3-gate-source-modules-run1.txt`, `B3-gate-transport-boundary-run1.txt` |

| Row | Requirement (plan batch 3 + pages/http AGENTS.md) | Actual test | Status |
| --- | --- | --- | --- |
| AC3.1 | "New" pane section: heading, subtitle, rows (title, description, revision, saved from), Copy; empty-state text | `company_templates_ui_section_and_controls_follow_the_role` | PASS |
| AC3.2 | Edit details / Delete only for owners and admins; a unit lead lists and copies; a plain member has no pane | same | PASS |
| AC3.3 | forged posts from a lead (update, delete, save) re-render with the refusal and store nothing; the form GET is not found | same | PASS |
| AC3.4 | Versions tab offers the save to owners and admins (not to a lead on their own workflow), prefilled from the version; new vs replace; note; a retried key saves once | same; `company_templates_ui_refusals_rerender_in_place` (replace) | PASS |
| AC3.5 | header names the current title (after rename) and "copied from a deleted company template" | `company_templates_ui_header_names_the_template_or_its_deletion` | PASS |
| AC3.6 | conflicts and not-found re-render in place (stale replace keeps the choice; stale update/copy/delete; missing copy; blank title) | `company_templates_ui_refusals_rerender_in_place` | PASS |
| AC3.7 | hostile titles escaped in the pane, the header and the replace choice | `company_templates_ui_escape_hostile_titles` (`concat!` markup) | PASS |
| AC3.8 | every new write in `WRITE_ROUTES` and the CSRF test | `every_workspace_write_refuses_a_cross_origin_cookie_post` | PASS |
| AC3.9 | copy-text check against the editor's connection chooser | `company_templates_ui_copy_of_an_mcp_workflow_chooses_its_connection_in_the_editor` | PASS |

Stand-in limits: handlers are called directly (as the workspace tests do); no browser runs the
htmx swaps, `hx-confirm` or the busy labels (batch 4's end-to-end replay is the browser check).

### Batch 3 corrections after CWT-B3-R1 (2026-12-21) — tests only

- **F1:** new test `company_templates_ui_foreign_ids_reach_nothing` (AC3.10, HTTP AGENTS.md):
  the owner of the other company, under their own company, posts update, delete and copy with
  this company's template id, save with this company's version (`target=new`), save replacing
  this company's template with their own published version (`target=<ours>@1`), and GETs the form
  for this company's version. Each post re-renders the refusal, the GET is `NotFound`, this
  company's template stays at revision 1, and the other company has no template and only its own
  workflow.
- **F2 (optional, adopted):** `company_templates_ui_escape_hostile_titles` now also publishes the
  source workflow under a hostile title and saves a hostile description; it asserts the escaped
  heading, row description, "saved from <title>" and the edit form's textarea.
- No production code changed. Rerun: `logs/B3-R2-author-run1.txt` (31/31); fmt and all-targets
  check on the final tree. Frozen digest: `11a2f6c32e2af6c8f62238b37113a26c28fee0b9c074a358668d5d6e9d4b94d6`.

### Batch 3 acceptance (root, 2026-12-21)

Accepted in phase at digest `11a2f6c32e2af6c8f62238b37113a26c28fee0b9c074a358668d5d6e9d4b94d6`
on B's explicit PASS (CWT-B3-R2). Digest recomputed on session continuation and matched;
`logs/CWT-B3-R2.evidence.json` validated (`PASS: 8`, `NOT EXERCISED: 1` for browser htmx swaps
deferred to batch 4 / final gate); coordination revision 2 checked (no notices). B's reruns:
`logs/CWT-B3-R2-reviewer-ui-company-templates.txt` (11/11), `logs/CWT-B3-R2-reviewer-fmt-check.txt`,
plus unchanged production reruns from R1. Not committed.

### Batch 4 (docs, end-to-end replay) — author A, 2026-12-21

No architecture gate (docs + test-only end-to-end replay over already-accepted Batches 1–3).

Changes:
- **`docs/workflow-language-v1.md`:** rewrote `## Operator starters and company copies` into
  `### Shipped starter catalogue` (correcting outdated claims so it states that
  `WorkflowDraftCopies::insert_copy` is backed by `PostgresPersistence` in production and
  shipped templates are routed at JSON and UI endpoints, with `CopyTemplate` ->
  `DefinitionCreation` authorization) and `### Company workflow templates` covering D1–D10
  (owner/admin `ManageTemplates` by company membership, `ListManaged`, `CopyTemplate`,
  published-version snapshot with rebased `workflow_id`, broker workflow refusal, positive
  revisions & `expected_revision`/`revision` conflicts, 64-template limit, hard delete,
  dedicated `company_template_id`/`company_template_revision` columns mutually exclusive with
  `template_origin`, `company_template: {template_id, revision} | null` per CWT-B2-F2,
  separate JSON routes with keyed replays, and workspace UI).
- **`docs/workflow-operations.md`:** added `## Company workflow templates` covering owner/admin
  management vs unit-manager view/copy, the 64-template limit and revision concurrency, and
  copy independence.
- **`docs/agent-builder-context.md`:** updated line 137 Workflows walkthrough to "start from a
  shipped template, a company template, or a blank draft".
- **`docs/blueprints.md`:** documented under `Template binding` that template bindings and the
  Agent Builder's `templates` list name shipped catalogue templates only, and under
  `Procedure binding` that a workflow copied from a company template is carried in `procedures`
  and bound as a procedure.
- **`src/adapters/http/routes/workflows/ui/authoring/company_template_e2e_tests.rs`** (wired
  from `company_template_tests.rs`): two end-to-end replay tests over PostgreSQL
  (`own_database`), `WorkflowEngine::new`, `ThreadUseCases` email ingress, and `ScriptedLlm`:
  - `company_templates_end_to_end_ui_replay_runs_on_a_desk`: owner creates, validates and
    publishes a workflow through UI routes → saves as a company template through UI route →
    unit lead copies it through UI route (verifying `company_template` provenance and null
    `template_origin`) → unit lead validates and publishes the copy through UI routes →
    unit lead binds on their department desk (`message_trigger=direct`) and activates through
    UI routes → inbound email admitted to the desk → production engine executes `context.history`
    and `agent.run` and finishes with `workflow_runs.state = 'succeeded'` and committed output.
  - `company_templates_end_to_end_json_replay_runs_on_a_desk`: same full flow through the JSON
    API routes (`definitions::{save,validate,publish}`, `company_templates::{create,copy}`
    including keyed replays returning `200 OK`, `definitions::read` asserting
    `company_template: {template_id, revision}`, `bindings::{configure,activate}`), followed by
    inbound email ingress and finished engine run.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Batch 4 e2e + blueprint docs | `cargo test --locked --offline --lib -- company_templates_end_to_end_ blueprint_docs_fields_match_the_parser_both_ways` | PASS 3/3 (3.51s) | `B4-author-e2e-run4.txt` |
| All CWT + CSRF regression | `cargo test --locked --offline --lib -- company_templates_ company_template_ every_workspace_write_refuses_a_cross_origin_cookie_post` | PASS 33/33 (18.36s) | `B4-author-all-cwt-run4.txt` |
| fmt / diff-check / transport-boundary / all-targets / source_modules | gates | PASS | `B4-gate-fmt-run4.txt`, `B4-gate-diff-check-run4.txt`, `B4-gate-transport-boundary-run4.txt`, `B4-gate-check-run4.txt`, `B4-gate-source-modules-run4.txt` |

| Row | Requirement (plan batch 4) | Production path / check | Actual check | Status |
| --- | --- | --- | --- | --- |
| AC4.1 | `docs/workflow-language-v1.md` rewritten for production shipped copies + company templates D1–D10 (and `template_id` per CWT-B2-F2) | doc inspection against code | inspected vs `templates.rs`, `company.rs`, `routes/workflows/company_templates.rs`, `definitions.rs` | PASS |
| AC4.2 | `docs/workflow-operations.md` adds who manages templates, 64 limit, copy independence | doc inspection against code | inspected vs `company.rs`, `authorization.rs` | PASS |
| AC4.3 | `docs/agent-builder-context.md:137` gains "or a company template" | doc inspection | inspected line 137 | PASS |
| AC4.4 | `docs/blueprints.md` states template bindings are shipped-only and company-template copy is bound as procedure without breaking parser field tables | `blueprint_docs_fields_match_the_parser_both_ways` | `B4-author-e2e-run4.txt` (PASS) | PASS |
| AC4.5 | End-to-end UI replay: publish → UI save template → UI copy as unit lead → validate & publish copy → bind on desk → admit message & run finishes | `company_templates_end_to_end_ui_replay_runs_on_a_desk` | `B4-author-e2e-run4.txt` (PASS) | PASS |
| AC4.6 | Same create & copy (plus full run) through JSON API | `company_templates_end_to_end_json_replay_runs_on_a_desk` | `B4-author-e2e-run4.txt` (PASS) | PASS |

Risk prompts (Batch 4):
- **Production reach:** Both e2e tests call the production HTTP handlers (UI and JSON),
  production `WorkflowEngine::new`, production `ThreadUseCases` email ingress, and real
  PostgreSQL migrations/workers; stand-in is `ScriptedLlm` (no external network) and direct
  handler invocation rather than full Axum middleware (CSRF/middleware already covered by
  `every_workspace_write_refuses_a_cross_origin_cookie_post` and `workflow_routes_mount_in_the_app_router`).
- **Copy:** Every claim in all four edited docs was checked against the enforced code
  (`ManageTemplates` = company owner/admin membership, `ListManaged` = any unit manager,
  `CopyTemplate` = `DefinitionCreation`, `MAX_COMPANY_TEMPLATES = 64`, `company_template: {template_id, revision}`).
- **Trust / State / Bounds / Concurrency / Secrets:** No production code, schema, or auth
  changed in Batch 4.

Frozen digest: `2ac2916f4252f0ef843d35c88b5d18ff561d2af69c81f58d79ad0bd82063d7a2`
(manifest: `logs/CWT-B4-R1.evidence.json`).

### Batch 4 corrections after CWT-B4-R1 (2026-12-21) — doc + test comment only

- **CWT-B4-F1 (doc):** Updated `docs/workflow-operations.md` under `## Company workflow templates`
  to separate viewing (`ListManaged`, any unit manager) from copying (`CopyTemplate`, owners,
  admins, and managers of their default unit), matching `docs/workflow-language-v1.md` and
  enforced authorization.
- **CWT-B4-F2 (optional, adopted):** Updated the two doc comments in
  `src/adapters/http/routes/workflows/ui/authoring/company_template_e2e_tests.rs` (lines 11 and
  494) to say "finish" / "finishes" rather than "finish and reply" / "finishes and replies".
- No executable code changed. Gates rerun (`fmt`, `git diff HEAD --check`, `cargo check --locked --offline --all-targets`) all PASS; frozen digest:
  `f467a722b04826c0a2895fcbba0cc4a05323c5f9ad558bc8d2864bcbae7c9a13` (manifest:
  `logs/CWT-B4-R2.evidence.json`).

### Batch 4 acceptance (root, 2026-12-21)

Accepted in phase at digest `f467a722b04826c0a2895fcbba0cc4a05323c5f9ad558bc8d2864bcbae7c9a13`
on B's explicit PASS (`CWT-B4-R2`). Digest recomputed and matched; `logs/CWT-B4-R2.evidence.json`
validated (`PASS: 7`, `NOT EXERCISED: 1` for final gate `scripts/check.sh`); coordination rev 2
checked (no notices); all findings closed (`CWT-B4-F1`, `CWT-B4-F2`). B's reruns:
`logs/CWT-B4-R2-reviewer-fmt-check.txt`, `logs/CWT-B4-R2-reviewer-diff-check.txt`, plus R1 reruns
`logs/CWT-B4-R1-reviewer-e2e-and-cwt.txt` (34/34), `source_modules` (8/8), and `transport-boundary`.
Not committed. Proceeding to final gate `scripts/check.sh`.

### Final gate (`./scripts/check.sh`) and post-gate fixes — author A, 2026-12-21

Ran `./scripts/check.sh` with Node `v24.22.3` and `rg` (`logs/B4-final-check-sh-run2.txt`; earlier
run with Node `v26.13.1` hung on plugin tests, retained as `logs/B4-final-check-sh.txt`).
- Passed: `Stack budget` (3677s, all 6,258 tests passed at 2 MiB stack), `Lease budget` (376s),
  `Blueprint hold budget` (29s), `Migrations`, `SQLx metadata matches migrated schema`,
  `Offline compilation`, `Formatting`, `Patch whitespace`, `Transport abstraction boundary`,
  `Local-agent plugin tests`, `Ignored browser fixture producers` (13/13), `OpenBot and memory
  integration`, `Memory backup and restore`, and all boundary/doc scripts.
- Two real issues in our branch fixed & re-verified:
  1. `assets/app.css` rebuilt with `npm run build:css` (`logs/B4-post-final-css.txt`, PASS).
  2. `src/application/workflow/templates/company.rs`: added `#[allow(clippy::manual_non_exhaustive)]`
     on the 4 module-sealed `PreparedTemplate*` structs (`logs/B4-post-final-clippy.txt`, PASS).
- Recorded every gate outcome (including all machine-limited/unrelated failures) and every Batch 1
  `template_origin` reader decision in `plan/company-workflow-templates/README.md`.
- Post-fix reruns: `css` PASS, `fmt` PASS, `diff-check` PASS, `cargo check --all-targets` PASS,
  `clippy -D warnings` PASS, all 33 CWT + CSRF tests PASS (`logs/B4-post-final-cwt-tests.txt`).
- Unrelated failure investigated: `cloudroom_e2e_cut_points_reconstruct_server_plugin_and_workers_without_blind_native_retry`
  hit its 15s `ready()` timeout in `Database-backed test suite` and standalone (`logs/B4-post-final-cloudroom-rerun.txt`),
  but passed in `Stack budget` (`logs/B4-final-check-sh-run2.txt:12617`); unrelated to company templates.
- `trail check`: 2 false-positive lexical matches (`docs/workflow-language-v1.md:209` matching the
  learning about the old outdated section we just fixed; `migrations/20260817000000_init_schema.sql:5627`
  matching an unrelated `workflow_runs` init-migration learning).
- Frozen digest for final-delta review (`CWT-FINAL-R1`):
  `6df015a47903838cc9875fa5306dcea7a6e673d00215fa78af860a643976fedc` (manifest:
  `logs/CWT-FINAL-R1.evidence.json`).

### Final acceptance (root, 2026-12-22)

Accepted in phase at digest `6df015a47903838cc9875fa5306dcea7a6e673d00215fa78af860a643976fedc`
on B's explicit PASS (`CWT-FINAL-R1`). Digest recomputed and matched; `logs/CWT-FINAL-R1.evidence.json`
and all 9 `CWT-*` manifests valid; coordination rev 2 checked (no notices); zero open findings.
`reviewer-cwt` stopped (`swarm kill`). Not committed/pushed; machine-limited CI gates documented
in `plan/company-workflow-templates/README.md`.
