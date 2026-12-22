# Company workflow templates

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Status: implemented 2026-12-21 across batches 1–4 (phase `cwt`, branch `review-code`, uncommitted).
Final gate `./scripts/check.sh` executed with post-gate fixes verified; several gates could not run
or failed due to local machine limits (listed under [Implementation record](#implementation-record)),
so full CI verification is not claimed locally.

Owners and admins can save a published workflow version as a company template. Anyone who may
create a workflow in the company sees those templates next to the shipped ones under
**Workflows → New**, and can copy one into a new draft. Today a company can only copy the
templates compiled into the server; it cannot keep its own.

## What exists today

- **Shipped catalogue.** `TemplateCatalogue::shipped`
  ([catalogue.rs:149](../../src/application/workflow/templates/catalogue.rs)) compiles five
  YAML templates into the binary at startup. Four are offered for copying; `learning-review` is
  held back as the managed learning pass. Bounds: 64 templates, 256 KiB per source, 2 MiB total.
- **Copy.** `TemplateCopyService::copy` ([templates.rs:44](../../src/application/workflow/templates.rs))
  authorizes `WorkflowOperation::CopyTemplate`, which maps to
  `ManagementTarget::DefinitionCreation` (owners, admins, and managers of the actor's default
  unit). It checks the exact template revision, rebases the root `workflow_id`, and inserts a
  revision-1 draft. Production storage is `insert_copy` / `insert_copy_on`
  ([persistence/workflow/definitions.rs:100](../../src/adapters/persistence/workflow/definitions.rs)),
  which re-checks authority inside the management transaction.
- **Provenance.** A shipped copy stores `workflow_definitions.template_origin`, a jsonb object
  holding format, template name, revision and source identity
  ([rows.rs](../../src/adapters/persistence/workflow/rows.rs)). Publishing copies it into
  `workflow_versions.template_origin`.
- **What `template_origin IS NOT NULL` means today.** The row is a shipped-template copy:
  - Blueprint export leaves it out of carried procedures (`unit_procedures`,
    [blueprint_bindings.rs:997](../../src/adapters/persistence/blueprint_bindings.rs)).
  - The Agent Builder's `procedures` list leaves it out (`available_on`,
    [provisioning_blueprint_tools.rs:479](../../src/adapters/persistence/workflow/provisioning_blueprint_tools.rs)).
  - A binding on an unedited copy exports as `template: <name>` (`unedited_template`,
    [blueprint_bindings.rs:284](../../src/adapters/persistence/blueprint_bindings.rs)).
- **Routes.**
  - JSON: `GET {company}/workflow-templates` and `POST {company}/workflow-templates/{template_id}/copy`
    ([routes/workflows/mod.rs:74](../../src/adapters/http/routes/workflows/mod.rs)). The copy is
    keyed by `command_key`, and `copy_template_draft` replays a retry
    ([definitions.rs:471](../../src/adapters/http/routes/workflows/definitions.rs)).
  - UI: `GET /ui/workflows/new` lists the shipped templates; `POST /ui/workflows/templates/{template_id}/copy`
    copies one ([ui/authoring/library.rs](../../src/adapters/http/routes/workflows/ui/authoring/library.rs)).
- **Serialization.** `management::begin` locks `companies FOR NO KEY UPDATE`
  ([company_level_authority.rs:153](../../src/adapters/persistence/company_level_authority.rs)),
  so two management transactions in one company run one after the other.
- **Outdated doc.** The "Operator starters and company copies" section of
  [workflow-language-v1.md](../../docs/workflow-language-v1.md) still says copy persistence is
  test-only and that there is no authoring endpoint. The module comment in `templates.rs` says the
  same. Both are wrong today.

## Decisions

**D1. One company library, managed by owners and admins.** Templates belong to the company, not to
a unit, and every unit sees them. Creating, editing and deleting use a new
`WorkflowOperation::ManageTemplates`, which maps to `ManagementTarget::Root`. Listing uses
`ListManaged` (`AnyUnit`), as the shipped list does. Copying reuses `CopyTemplate` →
`DefinitionCreation`, so the people who can copy a shipped template can also copy a company
template.

**D2. A template is a snapshot of one published version: title, description and source.** The
source's root `workflow_id` is rebased to the template's own id when it is saved, so the template
does not depend on the workflow it came from, and archiving that workflow changes nothing.
Bindings, triggers, schedules, HTTP/MCP operation selections, grants and agents are not part of a
template. Those are chosen when a copy is published and bound, as for a blank draft. Saving does
not compile the source again: the version already compiled when it was published, and a copy is
validated when it is published, against the company as it is then. The source must come from a
published version, never from a draft: a draft may be invalid or half-edited, and a version never
changes.

**D3. Saving also requires managing the source workflow.** The service checks `ManageTemplates`
and `ManageDefinition(source workflow)`. Owners and admins pass both today; the second check
keeps the rule correct if template management is ever opened to leads. Versions of internally
owned native-MCP workflows (`native_mcp_brokers`) are refused as not found, because they are
private to the broker.

**D4. One row per template, with a revision that every change bumps.** Changing the source, title
or description adds 1 to `revision`. Update and delete name `expected_revision`. A copy names the
revision the page showed. A mismatch is a conflict: "The template changed; reload it." There is no
revision history table: copies are independent and record only the template id and revision.

**D5. Copies record their origin in their own columns, not in `template_origin`.** New nullable
columns on `workflow_definitions`:
- `company_template_id uuid`
- `company_template_revision bigint`

A CHECK requires both null or both set, and forbids them together with `template_origin`. There is
no foreign key, so deleting a template leaves its copies' provenance as an informational record.
Reason: every existing reader treats `template_origin IS NOT NULL` as "a copy of a shipped
template", and a company-template copy must behave as an ordinary procedure there (see D9).

In the application, `CompanyWorkflowDraft.origin` becomes an enum,
`DraftOrigin { Shipped(TemplateOrigin), Company(CompanyTemplateOrigin) }`. Persistence maps each
variant to its own column or columns, and edits carry the origin unchanged, as they do now.

Provenance stays on definitions only; `workflow_versions` gets nothing new. Nothing reads
`workflow_versions.template_origin` to decide behaviour: `VersionRow::restore` passes it through
for display. Batch 1 confirms this with `trail callers` before relying on it.

**D6. Keyed, replay-safe writes.**
- **Create:** the template id is `keyed_id("workflow.company_template", company, command_key)`.
  A retry finds that row and returns it (`created: false`) only if its stored
  `created_from_version_id` matches the request; otherwise it is a conflict. This is the same rule
  `copy_template_draft` applies to shipped copies.
- **Copy:** the draft id is `keyed_id("workflow.company_template_copy", company, command_key)`.
  A retry returns that draft only if its `company_template_id` matches.

**D7. At most 64 templates per company.** This matches the shipped catalogue's `MAX_TEMPLATES`.
Title, description and source have the same bounds as `workflow_definitions`: title 1–256 bytes
and not blank, description at most 4096 bytes, source at most 256 KiB.

The count is checked inside the management transaction, which already serializes writers per
company (see "Serialization" above). At the limit, the error is a conflict: "This company already
has 64 workflow templates. Delete one first." This sets a new limit rather than raising an old
one, and the competing-creators test in batch 1 is what fails if the bound breaks.

**D8. Separate routes from the shipped ones.** Shipped template ids are names and company template
ids are UUIDs. A shared `{template_id}` would be ambiguous, so company templates get their own
resource. The shipped routes and their JSON shape stay as they are.

**D9. Blueprints and the Agent Builder name shipped templates only.** A blueprint is a portable
document, and a company template id means nothing in another company. So:
- blueprint `template` bindings keep naming catalogue entries;
- the Agent Builder's `templates` list stays shipped-only.

A copy of a company template has no `template_origin`, so the existing queries already list it in
the Agent Builder's `procedures`, carry it in blueprint export, and let a blueprint bind it as a
procedure. No blueprint code changes; tests prove the behaviour (batch 1).

**D10. Delete is a hard delete with `expected_revision`.** Copies keep their provenance. Their
header then reads "copied from a deleted company template".

## Out of scope

- **Operator catalogue from configuration.** No operator role or policy exists. The catalogue code
  says that operator ingress must enforce that policy before it builds a catalogue.
- **Per-unit template libraries.** A unit lead manages only their own subtree, and a company-wide
  list with unit filters would be a separate design.
- **Templates in blueprints and company clones.** Covered in D9. A sandbox company clone does not
  carry company templates.
- **Propagating template changes to copies.** Copies are independent by design.

## Data model (init migration, edited in place)

```sql
CREATE TABLE public.workflow_templates (
    company_id uuid NOT NULL,
    id uuid NOT NULL,
    revision bigint NOT NULL,
    title text NOT NULL,
    description text NOT NULL,
    source text NOT NULL,
    created_from_version_id uuid NOT NULL,  -- immutable; the create replay check
    source_version_id uuid NOT NULL,        -- the version the current source came from
    created_by uuid NOT NULL,
    updated_by uuid NOT NULL,
    created_at timestamptz DEFAULT clock_timestamp() NOT NULL,
    updated_at timestamptz DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT workflow_templates_revision_check CHECK (revision > 0),
    CONSTRAINT workflow_templates_id_check CHECK (id <> '00000000-0000-0000-0000-000000000000'::uuid),
    CONSTRAINT workflow_templates_title_check CHECK (((octet_length(title) BETWEEN 1 AND 256) AND (btrim(title) <> ''::text))),
    CONSTRAINT workflow_templates_description_check CHECK ((octet_length(description) <= 4096)),
    CONSTRAINT workflow_templates_source_check CHECK ((octet_length(source) <= 262144))
);
-- PRIMARY KEY (company_id, id); FOREIGN KEY (company_id) REFERENCES companies(id) ON DELETE CASCADE.
-- Follow workflow_versions.actor_id's convention for created_by/updated_by.

ALTER TABLE public.workflow_definitions
    ADD COLUMN company_template_id uuid,
    ADD COLUMN company_template_revision bigint,
    ADD CONSTRAINT workflow_definitions_company_template_check CHECK (
        (company_template_id IS NULL) = (company_template_revision IS NULL)
        AND (company_template_revision IS NULL OR company_template_revision > 0)
        AND (company_template_id IS NULL OR template_origin IS NULL));
```

Put the columns in the `CREATE TABLE workflow_definitions` block itself, not in a later
`ALTER`. Then grep the whole init schema for `workflow_definitions` triggers and late
`ALTER TABLE` statements. The schema adds and drops constraints far below a table's definition,
so check that no guard rejects the new columns.

## Batches

Each batch builds and passes its own focused checks. Test names use the prefix
`company_templates_`. HTTP test files that need hostile markup write it as
`concat!("<script>", "…")`: the HTTP guard rejects a literal script tag.

### Batch 1: schema, domain, service and storage

1. **Schema:** add the table and columns above. Reset the local database.
2. **Domain:** add `CompanyTemplateId` beside `WorkflowId` in `src/domain/workflow/ids.rs`.
3. **Application:** new module `src/application/workflow/templates/company.rs`, declared from
   `templates.rs`. It holds:
   - `CompanyTemplate`, `CompanyTemplateOrigin` and `DraftOrigin` (D5);
   - the port `CompanyTemplates`: `list`, `get`, `insert`, `update`, `delete`, `version_source`,
     `insert_copy`;
   - `CompanyTemplateService`, with `create`, `update`, `delete` and `copy`.

   Each service call authorizes first (D1, D3), then reads, then validates bounds, then rebases
   (D2), then writes. Reuse `TemplateError` and its `WorkflowError` mapping
   (`routes/workflows/mod.rs:194`); add a variant only when an existing one would give the wrong
   status. Correct the outdated module comment in `templates.rs`.
4. **Persistence:** new file `src/adapters/persistence/workflow/company_templates.rs`. Every write
   follows the same order:
   - open `management::begin`;
   - call `authorize_target_on(Root)` (and `Definition(source)` when saving);
   - check the count and `expected_revision`;
   - write;
   - commit.

   A copy reuses `insert_copy_on`, so the copy gets the same managing department and the same
   `copied` event as a shipped copy.
5. **Readers of `template_origin`:** go through every reader in "What exists today" and record a
   decision for each in this plan's implementation record. The intended result:
   - the definition summary gains `company_template: {id, revision} | null`;
   - `unit_procedures`, `available_on` and `unedited_template` stay unchanged;
   - `workflow_versions` gets nothing new.

Focused checks:
- `cargo fmt --all -- --check` and `cargo check --locked --offline --all-targets`.
- `cargo test --locked --offline --test source_modules`, because new Rust files are added.
- `SQLX_OFFLINE=false cargo sqlx migrate run` on a fresh database. Run the SQLx metadata gate
  from `scripts/check.sh` if any `query!` macro is added.
- Unit tests:
  - authorization runs before any lookup;
  - a missing template is not found and a stale revision is a conflict;
  - bounds are checked at the edges (256 and 257 bytes, 4096 and 4097 bytes);
  - the saved source's root id is the template id, and a copy's root id is the new workflow id.
- Database tests:
  - create, update, delete and copy round-trip;
  - a create retry with the same key returns the same template, and the key with another version
    is a conflict;
  - the 65th template is refused;
  - a member who loses their role while a write is running gets not found and nothing is written
    (mirror `revoke_at_commit`);
  - a native-MCP version is refused;
  - a company-template copy appears in `unit_procedures` and in `available_on`'s procedures, and
    a shipped copy still does not.
- Competing-claimant database tests (required by AGENTS.md for a concurrency protocol):
  - two creates racing at 63 templates: exactly one succeeds;
  - two updates with the same `expected_revision`: exactly one succeeds and the other gets a
    conflict;
  - a copy racing a delete: the copy either succeeds at the old revision or fails as not found,
    and never writes a partial row.

### Batch 2: JSON API

These routes sit beside the shipped template routes in `routes/workflows/mod.rs`, with their
handlers in a new `routes/workflows/company_templates.rs`:

| Method and path | Body | Result |
| --- | --- | --- |
| `GET {company}/company-workflow-templates` | — | id, revision, title, description, source workflow and version, updated at |
| `GET {company}/company-workflow-templates/{id}` | — | the list fields and `source` |
| `POST {company}/company-workflow-templates` | `version_id`, optional `title`/`description` (default: the version's), `command_key` | 201 created, 200 replay |
| `PUT {company}/company-workflow-templates/{id}` | `expected_revision`, `title`, `description`, optional `version_id` (replace the source) | new revision |
| `DELETE {company}/company-workflow-templates/{id}?expected_revision=n` | — | 204 |
| `POST {company}/company-workflow-templates/{id}/copy` | `revision`, `command_key` | `workflow_id`, `revision`; 201 or 200 replay |

All request bodies use `deny_unknown_fields`, like the existing bodies.

Focused checks: route tests by role. Owners and admins can do everything. A unit lead can list,
read and copy, and gets not found on create, update and delete. A member and an outsider get not
found on everything. Also test create and copy replays, stale `expected_revision` and `revision`,
and the definition summary's `company_template` field.

### Batch 3: UI

- **New pane** (`pages/workflow_authoring/mod.rs`, `WorkflowNewPane`): add a section titled
  "Start from a company template", below the shipped one. Its subtitle: "Saved by this company's
  owners and admins. A copy is a new draft; changing or deleting the template never changes it."
  - Each row shows the title, description, revision, "saved from <workflow> version n" and a
    **Copy** button.
  - Owners and admins also get **Edit details** (title and description) and **Delete**. Both are
    forms that post the expected revision.
  - When the company has no templates: "No company templates yet. Owners and admins can save a
    published version from its Versions tab."
- **Versions tab** (`pages/workflow_authoring/versions.rs`): owners and admins get
  **Save as company template** on each version. The form has:
  - title and description, prefilled from the version;
  - a choice between "New template" and "Replace <title> (revision n)" for each existing
    template;
  - this note: "The template keeps this version's title, description and source. Bindings,
    schedules and connection operations are not included."
- **Header** (`workflow_pane`): show "copied from company template <title>", or "copied from a
  deleted company template" when the template is gone.
- **Routes** (`ui/authoring/mod.rs`): the new UI writes go under `/ui/workflows/company-templates/…`
  (create, update, delete, copy). Add each one to `WRITE_ROUTES`, which the CSRF test checks.
  Conflicts and not-found errors re-render the pane with the message, as `copy_template` does.
- **Check before final copy text:** open the editor's publish form for a fresh copy whose source
  names an HTTP or MCP operation. The note must describe what that form actually asks for.

Focused checks: UI route tests. The company section and the management controls show only to
roles that may use them; the server still refuses a forged post from a lead. Hostile titles are
escaped. The tests also cover the header in both states and every new route in the CSRF test.

### Batch 4: docs, end-to-end replay, release

- **`docs/workflow-language-v1.md`:** rewrite "Operator starters and company copies" so it states
  that shipped copies are stored and routed in production, and add company templates (D1–D10).
- **`docs/workflow-operations.md`:** add who manages templates, the 64 limit, and that copies are
  independent.
- **`docs/agent-builder-context.md:137`:** the Workflows walkthrough gains "or a company template".
- **`docs/blueprints.md`:** template bindings name shipped templates only, and a company-template
  copy is bound as a procedure.
- **End-to-end test through the production entry points:**
  1. publish a workflow;
  2. save it as a template through the UI route;
  3. copy it through the UI route as a unit lead;
  4. validate and publish the copy;
  5. bind it on a desk;
  6. admit a message and see the run finish.

  Also run the same create and copy through the JSON API.

## Final gate

Run `scripts/check.sh` once, after batch 4. Record every gate's result in this README's
implementation record. List the gates that could not run and why: Docker, `vector`, the pinned
Node version and similar machine limits have stopped gates on this machine before. Do not claim
full verification if any required gate did not run. After any fix that comes out of the final
gate, re-run the affected checks.

## Watch out

- **New provenance columns.** For each place `template_origin` is stored or read, decide whether
  the new columns belong there too (batch 1, step 5). Searching only from the new code missed
  sites before.
- **Copy retries.** `copy_template_draft` treats a conflict as a possible retry. The company copy
  must compare `company_template_id`, not `template_origin`, or a retry of a company copy
  returns a conflict.
- **Ordering in the service.** Authorization runs before any template lookup, so a missing
  template and a forbidden one look the same to an outsider.

## Implementation record

Phase records: `plan/company-workflow-templates/phases/cwt/docs/` (`TASK.md`, `REVIEW.md`,
`HANDOFF.md`, `agent-review-notes.md`, `agent-review-findings.md`, `logs/`).
Note on JSON definition summary (`CWT-B2-F2`): kept `company_template: {template_id, revision} | null`
for consistency with the company-template routes (`template_id`); documented in
`docs/workflow-language-v1.md`.

### Decisions for every reader of `template_origin` (Batch 1, step 5)

Exhaustive inventory (`grep -rn template_origin src migrations`, non-test, `TASK.md` I2):

| Reader / writer site | Decision | Verification |
| --- | --- | --- |
| `src/application/workflow/reads.rs` (`DefinitionSummary`) and `src/adapters/persistence/workflow/reads.rs` | Add `company_template: Option<CompanyTemplateOrigin>` alongside `template_origin` | `company_templates_create_update_copy_delete_round_trip` |
| `src/adapters/persistence/workflow/rows.rs` (`DraftRow`, `VersionRow`) | `DraftRow` maps `DraftOrigin::Shipped` ↔ `template_origin` and `DraftOrigin::Company` ↔ `(company_template_id, company_template_revision)`; `VersionRow` keeps shipped `template_origin` only (D5) | `company_templates_copy_provenance_survives_edit_publish_archive` |
| `src/adapters/persistence/workflow/definitions.rs` (`insert_draft`, `insert_copy_on`, `save_draft_on`, `publish_draft_on`) | `insert_draft` binds both new columns; `save_draft_on` leaves provenance unchanged; `publish_draft_on` copies shipped `template_origin` only (`workflow_versions` unchanged, D5) | `company_templates_schema_rejects_mixed_provenance`, `company_templates_copy_provenance_survives_edit_publish_archive` |
| `src/adapters/http/routes/workflows/definitions.rs` (`summary_json`, `copy_template_draft`) | `summary_json` emits `company_template: {template_id, revision} \| null`; shipped `copy_template_draft` unchanged (company copy replay lives in `CompanyTemplateService` comparing `DraftOrigin::Company`) | `company_template_routes_by_role`, `company_templates_copy_replays_after_update_and_delete`, `company_templates_end_to_end_json_replay_runs_on_a_desk` |
| `src/adapters/http/routes/workflows/ui/authoring/mod.rs` (`workflow_pane` header) | Reads `company_template` to display `"copied from company template <title>"` or `"copied from a deleted company template"` (D10) | `company_templates_ui_header_names_the_template_or_its_deletion` |
| `src/adapters/persistence/blueprint_bindings.rs` (`unit_procedures`, `unedited_template`) | Unchanged (D9): company-template copies have `template_origin IS NULL`, so they are carried in `procedures` and bound as procedures rather than `template: <name>` | `company_templates_copies_are_procedures_and_shipped_copies_are_not`, `blueprint_binding_company_template_copy_exports_as_a_procedure` |
| `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs` (`available_on`) | Unchanged (D9): company-template copies appear in the Agent Builder's `procedures` list; `templates` stays shipped-only | `company_templates_copies_are_procedures_and_shipped_copies_are_not` |

### Final gate (`./scripts/check.sh`) results — 2026-12-21

Run command: `PATH="/opt/homebrew/opt/node@24/bin:/Applications/Orca.app/Contents/Resources/ripgrep/darwin-arm64:$PATH" ./scripts/check.sh`
(Node `v24.22.3`, ripgrep from Orca darwin-arm64 bundle; log:
`plan/company-workflow-templates/phases/cwt/docs/logs/B4-final-check-sh-run2.txt`).
An earlier attempt with default Node `v26.13.1` (`B4-final-check-sh.txt`) hung on
`Local-agent plugin tests and guards` and was cancelled.

| Gate | Initial `check.sh` | Post-fix rerun / reason |
| --- | --- | --- |
| Runner test coverage | PASS (0s) | — |
| Local-agent plugin tests and guards | PASS (22s) | — |
| Reproducible plugin package and runtime install | FAIL (0s) | Machine limit: script strictly asserts Node `v24.21.0`; machine has `v24.22.3` |
| Generated CSS is current | FAIL (0s) | **Fixed:** rebuilt `assets/app.css` via `npm run build:css`; rerun `tailwindcss` + `cmp -s` **PASS** (`logs/B4-post-final-css.txt`) |
| Frontend protocols | FAIL (1s) | Machine limit: Playwright `chromium_headless_shell-1193` not installed on this machine |
| Deployment script tests | PASS (0s) | — |
| Knowledge artifact preparation tests | PASS (0s) | — |
| Doop runner boundaries | PASS (7s) | — |
| Doop probe protocols | PASS (2s) | — |
| Linux network-isolation scope | NOT EXERCISED | Machine limit: macOS host (`scripts/check.sh` runs this gate on Linux/CI only) |
| Formatting | PASS (5s) | Post-fix rerun **PASS** (`logs/B4-post-final-fmt.txt`) |
| Patch whitespace | PASS (0s) | Post-fix rerun **PASS** (`logs/B4-post-final-diff-check.txt`) |
| Transport abstraction boundary | PASS (10s) | — |
| Workflow sample boundary tests | PASS (0s) | — |
| Workflow sample boundary | PASS (0s) | — |
| Integration boundary tests | PASS (0s) | — |
| Integration boundary | PASS (3s) | — |
| Integration documentation | PASS (0s) | — |
| Workflow evidence validator fixtures | PASS (1s) | — |
| Retained workflow evidence | FAIL (66s) | Unrelated pre-existing archived manifest mismatch: `plan/.archive/departments/11-access-rules/…/logs/11A-P02-clippy.txt`. All `CWT-*` manifests passed. |
| Fetch locked Rust dependencies | PASS (1s) | — |
| Offline compilation | PASS (0s) | Post-fix rerun **PASS** (`logs/B4-post-final-check.txt`) |
| Clippy | FAIL (181s) | **Fixed:** added `#[allow(clippy::manual_non_exhaustive)]` on the 4 module-sealed `PreparedTemplate*` structs in `src/application/workflow/templates/company.rs`; rerun `cargo clippy --locked --all-targets -- -D warnings` **PASS** (`logs/B4-post-final-clippy.txt`) |
| Test database for this run | PASS (0s) | — |
| Migrations | PASS (1s) | — |
| SQLx metadata matches migrated schema | PASS (32s) | — |
| Compile tests | PASS (54s) | — |
| Query statistics prerequisites | FAIL (0s) | Machine limit: local PostgreSQL lacks `pg_stat_statements` in `shared_preload_libraries` |
| Integration conformance families are registered | PASS (6s) | — |
| Database-backed test suite (isolated network) | FAIL (3316s) | 6,257 passed, 1 failed: `cloudroom_e2e_cut_points_reconstruct_server_plugin_and_workers_without_blind_native_retry` hit its 15s `ready()` timeout (`local_agent_e2e_tests.rs:282`); the same test **passed** in `Stack budget` below (all 6,258 passed) and is unrelated to company templates. Standalone rerun also hit the 15s timeout (`logs/B4-post-final-cloudroom-rerun.txt`). Post-fix CWT + CSRF suite **PASS 33/33** (`logs/B4-post-final-cwt-tests.txt`). |
| Ignored browser fixture producers | PASS (8s) | 13/13 passed |
| Browser protocols using native markup | FAIL (1s) | Machine limit: Playwright `chromium_headless_shell-1193` not installed |
| Stack budget | PASS (3677s) | Full suite at 2 MiB stack passed (including `cloudroom_e2e_cut_points_…`) |
| Lease budget | PASS (376s) | — |
| Blueprint hold budget | PASS (29s) | — |
| Knowledge production image | FAIL (0s) | Machine limit: Docker daemon not running (`unix:///var/run/docker.sock`) |
| Memory model preparation | PASS (12s) | — |
| Memory extracted service suite | FAIL (5s) | Machine limit: system `/usr/bin/python3` is Python 3.9 (lacks `tomllib`) |
| Memory backup and restore | PASS (33s) | — |
| Memory standalone journey | FAIL (4s) | Machine limit: system `/usr/bin/python3` is Python 3.9 (lacks `tomllib`) |
| OpenBot and memory integration | PASS (226s) | — |
| Memory production image | FAIL (1s) | Machine limit: Docker daemon not running |
| Attribution extracted service and contracts | FAIL (29s) | Machine limit: system `/usr/bin/python3` is Python 3.9 (lacks `tomllib`) |
| Attribution browser integration | FAIL (36s) | Machine limit: Playwright `chromium_headless_shell-1193` not installed |
| Attribution production image | FAIL (1s) | Machine limit: Docker daemon not running |
| Managed Doop service and private integration | FAIL (0s) | Machine limit: `DOOP_TEST_UI_CHROME` unset |
