# 10B-P01 — Document and export

## Identity

- Plan `plan/10-blueprints/`, phase p01 (`01-document-and-export.md`), workflow implement-opus-reviewed-2_4, record
  root `plan/10-blueprints/phases/p01/docs/`.
- Root = author A: Opus 5.5 (`claude-opus-5-5`), as in plan 09. Reviewer B: Fable/medium on first review
  (substitute Opus 5.5/high `a097961f26e553a4b` was used in plan 09 while Fable was rate-limited).
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, starting commit `964626c3`
  (plan 09 commit). No preserved pre-existing changes (clean tree at start).
- Authorizations: user "when this plan is complete, commit and start with next plan" (plan 09); plan 10 started
  2026-11-28. User decisions 2026-11-28 (README): design 1–10 adopted; proposals 1, 2, 4, 5 confirmed; proposal 3
  declined. No commit of plan 10 without the user's word.
- IDs: `10B-P01-…`.

## Coordination

- Authority `plan/10-blueprints/COORDINATION.md`, last checked r2. Notice `10B-C001` r1 originates here (targets
  p02–p06); none targets p01.

## Requirements

`plan/10-blueprints/README.md` (intended behavior, decisions, design, what does not change, out of scope),
`01-document-and-export.md` batches 01A–01D and focused checks; root/src/http/pages/persistence AGENTS.md.

## Batches

- **B1 — 01A–01D as one batch**: document type, bounds and encodings, the subtree read and pure export, the export
  route and its authorization.

## Status

- Gate 10B-P01-D1 **r3 PASSED** (Review R3). B1 implementation in progress (author A = root).

## B1 architecture gate 10B-P01-D1 (r1, 2026-11-28)

Why a gate: the document format (field names, reference kinds, digest) is a contract consumed by p02–p06 and by
every exported file; changing it after dependent code exists is costly. Facts below come from a read-only sweep of
the code (schema lines in `migrations/20260817000000_init_schema.sql`); the plan's assumptions that do not hold are
corrected in place and marked **(correction)**.

### D1.1 Placement
- `src/application/blueprint/` owns the type: `document.rs` (types, newtypes use), `parse.rs` (bounds, JSON and YAML
  input), `canonical.rs` (normalization and `document_digest`), `export.rs` (pure `export(&UnitState) -> Blueprint`).
- Port `BlueprintReads` in `src/application/ports/blueprint.rs`: `unit_state(company, unit) -> AppResult<UnitState>`.
  Adapter `src/adapters/persistence/blueprint.rs`: one `REPEATABLE READ, READ ONLY` transaction, batch reads by
  `= ANY($ids)` per table, never one query per unit.
- Route in `src/adapters/http/routes/department.rs` beside the department routes.

### D1.2 Format version 1 — fields
Every field except `slug` is optional (`Option`, serialized only when stated); unknown fields are refused at every
level (`deny_unknown_fields`).

- **Blueprint** `{format_version: 1, unit: UnitSpec, omitted: [Omission]}`; `omitted` is informational, excluded from
  the digest, ignored by plan and apply.
- **UnitSpec** `slug` (unit slug), `name`, `description`, `kind` (`standing`|`goal`), `target_date` (date, goal
  only), `charter` (≤ 4,096 bytes), `archived` (bool; export never writes `true` for a descendant, see D1.6),
  `escalation` (the existing policy shape `{notify, hops}` validated as `workflow_escalation_policy_valid` does),
  `default_model` `{provider, model}` (**correction**: not a unit column — it is the unit's `default_for_unit`
  model connection and its `models[1]`; the document carries the reference only, never the connection or key),
  `budgets` `[{period: day|month|total, cap_micros}]`, `roles` `{lead, reviewers: [], sponsors: {decider,
  informed: []}}` (**correction**: "informed" is a sponsor row with `decider = false`), `members` `[principal]`,
  `skills`, `agents`, `desks`, `rooms`, `units`. `procedures` is not a v1 field until p04 adds it (refused as
  unknown in p01).
- **AgentSpec** — every `AgentWrite` field (`use_cases/agent.rs:42`) carried or excluded:
  carried `slug`, `name`, `description`, `prompt` (= `system_prompt`), `model` `{provider, model}` (absent = unit
  default), `tools` (ordered `[ToolGrant]`), `skills` (ordered skill slugs), `open_to_public` (**correction**: stored
  on `principals`), `native_permissions` (`full`|`auto`|`accept_edits`).
  excluded with reasons: `confirm_spam_disabled` (a write-time confirmation, not state), `avatar_url` (an uploaded
  asset, not configuration text), `created_by` (provenance), `tool_bindings`' internal ids and MCP
  `reviewed_version` (bound to the current reviewed version at apply, as the editor does).
- **ToolGrant** (**correction**: four binding kinds plus an alias) `{builtin: <tool>}` | `{mcp: {connection:
  <connection slug>, operation: <operation name>}}` | `{http: {connection: <origin>, operation: <name>}}`, each
  with optional `alias`. Workflow-kind bindings are not expressible in v1 and are listed in `omitted` (p04 owns
  procedures).
- **SkillSpec** `slug` (skill slug, own namespace), `name` (≤ 120 chars), `description` (≤ 500 chars),
  `instructions` (≤ 16,384 bytes), `required_tools` (set). Excluded: `files` (**correction**: a jsonb column, not a
  table; counted in `omitted`), `created_by`.
- **DeskSpec** — every `ChannelWrite` field (**correction**: it is in `ports/channel.rs:19`) carried or excluded:
  carried `slug`, `aliases` (set), `name`, `description`, `access` (`members`|`public`; **correction**: encoded
  today as the `@public` token in `participant_emails`), `allowlist` (set of addresses: the remaining
  `participant_emails`), `enabled`, `third_parties` (= `add_3rd_party`), `own` (bool, see D1.5). Excluded:
  `department_id` (the enclosing unit states it), `created_by`.
- **RoomSpec** `slug`, `aliases`, `name`, `description`, `enabled`, `roster` (set of principals). Rooms are
  members-only without third parties by schema, so they state no access fields (**correction**: `ChannelWrite` has no
  `kind`; a room is created through `create_room` with its roster).
- The exhaustiveness rule of 01A item 8 is implemented as a test that destructures `AgentWrite`, `ChannelWrite`,
  `SkillWrite`, `DepartmentWrite`, `DepartmentEdit` and `GoalWrite` without `..`, mapping each field to its
  document field or to the exclusion list (in p01, for export; p03 extends it to apply).

### D1.3 References are newtypes
`DepartmentSlug` (units) and `ChannelSlug` (desks and rooms) exist; add `PrincipalSlug` (a person's or an agent's
address: agent `slug`, `members`, roles, roster) and `SkillSlug`, with `string_newtype!`. Connection references reuse
`McpConnectionSlug`; HTTP origins and model provider/model reuse existing types where present. (**correction**: unit
slugs are not in `addresses`; desks, rooms, aliases, agents and people are. The parser checks that no slug is stated
twice for two entities of the address namespace, and unit slugs unique among units, skill slugs among skills.)

### D1.4 Bounds (checked at parse, before any read)
≤ 262,144 bytes input (`MAX_SOURCE_BYTES`); unit depth ≤ `MAX_DEPARTMENT_DEPTH` (8); ≤ 32 units, 64 agents, 64
skills, 64 desks and rooms together, 128 members per unit; per field the column/constant bound: charter 4,096,
skill name/description/instructions 120/500/16,384, agent prompt `MAX_AGENT_TEXT_BYTES`, tools ≤ `MAX_AGENT_BINDINGS`
(32), agent skills ≤ `MAX_AGENT_SKILLS` (16), roster ≤ `MAX_ROOM_MEMBERS` (64), sponsors ≤ 16; slug shapes as their
validators (`validate_slug`/address shape for address slugs). Errors: `blueprint.invalid` naming the JSON path of
the first violation. The root restriction (no `members`, `owner`, `admin` on a root document) needs the target, so it
is enforced where the target is known: export never writes members on the root; p02's plan refuses them
(**correction** of 01 focused checks: "root restrictions" moves from the parser to export here and plan in p02).

### D1.5 Own desk (**correction**)
A unit's own desk is identified by its provisioning record (`workflow_provisioning_commands`, `department:{id}`),
not by sharing the slug (a slug edit does not move it; the root has none). Export marks it `own: true`; at most one
desk per unit may state `own: true` (parse refuses more). p02/p03 map `own: true` to the provisioning record.

### D1.6 Export content
As 01C item 4: active descendants in full; archived descendants listed in `omitted`; an agent written once, under
the first unit in tree order (depth-first, siblings by slug) it belongs to, named in `members` of the others; a skill
owned in the subtree in full, an ancestor's by slug; people, outside agents, connections and models by name.
`omitted` entries: `{kind: archived_unit, unit}`, `{kind: connection, unit, connection: mcp slug | http origin |
model provider}`, `{kind: knowledge_documents, unit, count}`, `{kind: skill_files, skill, count}`, `{kind:
workflow_tool, agent, alias}`. Agents are exported from the state the editor writes (agents row, principal settings,
draft bindings and skills). Root export states no `members`. Over-bound subtree → `blueprint.too_large` naming the
count; never truncated.

### D1.7 Encodings and digest
JSON is canonical; YAML renders the same value. Normalization: set-valued lists sorted (members, reviewers, informed,
aliases, allowlist, roster, required_tools, budgets by period); entity lists (units, agents, skills, desks, rooms)
sorted by slug; ordered lists kept (agent tools, agent skills). `document_digest` = hex SHA-256 over
`serde_json::to_vec` of the normalized value without `omitted` (serde_json's map is ordered by key: the crate does
not enable `preserve_order`). Never over YAML bytes.
YAML input: bytes bounded first; anchors and aliases refused by a pre-scan of the libyaml event stream
(`unsafe-libyaml` 0.2.11, already locked as `serde_yaml`'s backend, added as a direct dependency; a small module
with the only unsafe calls, refusing any alias event or anchored node) before `serde_yaml` deserializes. Rejected
alternatives: a lexical scan (wrong inside quoted and block scalars); relying on `serde_yaml`'s repetition limit
(expansion is bounded at 100× events but not refused).

### D1.8 Route and authorization
`GET /api/companies/{company_id}/departments/{department_id}/blueprint`; JSON default, YAML for `Accept:
application/yaml`. `require_management(actor, ManagementTarget::Unit(id))` (`ports/administration.rs:120`) —
**correction**: no existing read route checks management (`visible_department` admits members), so the route calls
it itself; non-managers, plain members, strangers, other tenants and agents get the stranger's `404`. No credential
field exists in the type; a test exports a unit whose MCP, HTTP and model connections hold secrets and asserts none
of their bytes appear.

### D1.9 Failure behavior
Parse errors are `blueprint.invalid` (path), bound errors name the bound, export subtree overflow
`blueprint.too_large`; all are client errors (no partial output). Export is read-only (no locks beyond the snapshot).

### D1.10 Verification plan
- `blueprint_document_` (pure): unknown field and wrong version refused with path; each bound; YAML and JSON parse to
  equal values; digest stable under key and set order, changed by any stated value and by entity-list content, not
  by `omitted`; YAML anchors/aliases refused; duplicate slugs refused; at most one `own` desk; exhaustiveness
  destructuring test.
- `blueprint_export_` (database, `own_database` where whole-table): a unit holding every carried kind exports each
  stated field; two exports byte-equal (JSON and YAML); an agent in two units written once; ancestor skill by slug;
  `omitted` lists connections, knowledge counts, skill files, archived units, workflow tools; over-bound subtree
  refused, not truncated; root export has no members; own desk marked.
- `blueprint_export_authorization_`: owner, root admin and the unit's lead (and deciding sponsor) succeed; a
  sibling's lead, a plain member, a stranger, another tenant's owner and an agent actor get `404`; no secret bytes.
- Stack budget: `scripts/stack-budget.sh` with a depth-8 document in the focused set; `STACK_BUDGET_KIB` unchanged.

## Review 10B-P01-D1-R1 (2026-11-28)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), agent `a3953935b8f2e5cc0`, reported effort **low**, not the workflow's
  medium (disclosed to the user; review was thorough, all twelve corrections verified against the code).
- Result: CHANGES REQUIRED, `10B-P01-D1-R1-F1`…`F6` + `S1` (note `10B-P01-D1-R1`).

## Gate 10B-P01-D1 r2 (2026-11-28) — changes from r1

Everything in r1 stands except as changed here.

- **D1.2 / F1 — no HTTP grants in v1.** HTTP connections have no name and their origin is not unique in a company
  (`workflow_http_connections` keys on `id` only), so a reference cannot be resolved safely. `ToolGrant` is
  `{builtin}` | `{mcp: {connection, operation}}` with optional `alias`. An agent's HTTP and workflow bindings are
  listed in `omitted` (`{kind: http_tool | workflow_tool, agent, alias}`); a person adds them in the product.
- **D1.2 / F2 — no unit `default_model` in v1.** A unit's default is a setting of a credential-bearing model
  connection (one per `(company, provider)`, owned by one unit; default = `default_for_unit` and `models[1]`), which
  the document cannot create or own. It is excluded with that reason; export lists the unit's model connections in
  `omitted` (`{kind: connection, unit, connection: model provider, default: bool}`). Agent `model` (F5) is
  `default` (follow the unit default chain, `resolve_model_on`) or `{provider, model}`.
- **D1.4 / F3 — export obeys the input bound.** The bound is on canonical compact JSON bytes (the digest's bytes):
  parse checks raw input bytes first (either encoding), then the canonical JSON of the parsed value; export checks
  the canonical JSON of what it built and refuses `blueprint.too_large` naming bytes (or the count it exceeded), never
  truncating. D1.10 `blueprint_export_` adds a byte-overflow case (counts within bounds, bytes over).
- **D1.4 / F4 — nesting is bounded before any recursive parse.** A structural pre-scan, iterative, runs first: for
  JSON a byte scanner aware of strings and escapes; for YAML the libyaml event pre-scan of D1.7. It refuses nesting
  deeper than `MAX_DOCUMENT_NESTING` = 48 (a depth-8 unit tree needs at most 8 × 2 + 8 levels; 48 leaves headroom
  and stays far under serde's 128 recursion limit). Then the typed parse, then the unit-depth check
  (`MAX_DEPARTMENT_DEPTH`). Stack budget: the focused `scripts/stack-budget.sh` run parses a document at exactly
  `MAX_DOCUMENT_NESTING` and a depth-8 unit tree; one over the limit is refused by the pre-scan.
- **D1.2 / F5 — explicit `null` is refused** (`blueprint.invalid`) at every level, so "absent" is the only way to
  say "leave as is". Clearing is stated with values: a text field `""` states "none" (as the write normalizers turn
  blank into none); `escalation: inherit` | `{notify, hops}`; `target_date: none` | date; agent `model: default` |
  `{provider, model}`. Parse trims text as the write normalizers do. r1's "absent = unit default" is withdrawn.
- **D1.5 / F6 — the own desk is `unit.desk`, not a flag.** `UnitSpec.desk` (a `DeskSpec` without `own`) states the
  unit's own desk (the provisioning record of D1.5); `desks` lists only other desks. `desk.slug` is optional: for a
  unit the document creates, creation already makes the desk at the unit's slug; export always writes the live slug.
  p02 refuses: `desk` on a root (it has none), and a `desks` entry whose slug is the own desk's address (with the
  reason "state it under `desk`"). `own` is removed. This supersedes 04A.2's "the desk that shares its slug" wording;
  p04 follows `unit.desk`.
- **S1 taken:** a literal-digest test pins one document's digest; the YAML pre-scan accepts `&`/`*` inside scalars
  and refuses aliases, anchors, explicit non-core tags and multi-document streams (merge keys `<<` are an unknown
  field); duplicates in set lists are refused (not merged); export of an archived target is refused
  (`blueprint.unit_archived`); a member principal without an address is not written and is counted in `omitted`
  (`{kind: unaddressed_member, unit, count}`); a skill an exported agent uses that is not owned in the subtree is a
  slug reference whoever owns it.
- **S1 not taken as stated — agent actor case:** the export route authenticates a person (`AuthenticatedUser`); an
  agent has no HTTP session, so there is no agent-actor request to make. Agents are excluded by `management_role`'s
  person-only rule (agents never manage); p05's builder tools carry the agent-actor tests.

## Review 10B-P01-D1-R2 (2026-11-28)

- Reviewer B Fable 5.2, reported effort low (cannot set medium). R1-F1…F6 fixed as decisions; CHANGES REQUIRED,
  `10B-P01-D1-R2-F1` (medium), `F2` (low), `S1`.

## Gate 10B-P01-D1 r3 (2026-11-28) — changes from r2

- **R2-F1 — bindings v1 cannot express stay in place, by alias.** `ToolGrant` gains `{existing: <alias>}`: "the
  agent's live binding with this alias, unchanged, at this position". An alias is required and unique per agent
  (`AgentToolAlias`; `UNIQUE(agent_id, alias)`, schema 12562; validation at `agent_capability.rs` ~216). Export
  writes every binding in its live order: built-ins and MCP as their v1 kinds, HTTP and workflow bindings as
  `{existing: alias}` (and still lists them in `omitted` so a reader knows they do not travel). A stated `tools`
  list stays authoritative (02B.2): plan resolves each `existing` against the target agent's live bindings and
  refuses with one listing of every unresolved alias (an agent the document creates, another company, a removed
  binding). So an unedited export re-applied to its own unit plans no change, and the same document in another
  company is refused until the importer removes or replaces those entries. Agent-authored documents (p05) may state
  `existing` only for the target agent's live bindings, which plan's resolution enforces. Bound: the whole list ≤
  `MAX_AGENT_BINDINGS`. `blueprint_export_` gains an agent holding all four kinds (order and `existing` entries
  asserted); p02's `blueprint_plan_roundtrip_` covers the no-change re-plan.
- **R2-F2 — the bound applies to the bytes returned, too.** Export checks the canonical JSON and the bytes of the
  encoding it returns (YAML when requested), refusing `blueprint.too_large` if either exceeds 262,144 bytes. So
  anything export returns re-imports within the raw-byte bound. `blueprint_export_` adds a YAML parse-back case
  (export as YAML, parse, equal value and digest) and a case whose YAML exceeds the bound while its JSON fits.
- **R1-F5 note:** YAML's empty value (`charter:`) and `~` are null and are refused by the same rule.
- **Agent-actor export case:** NOT EXERCISED at p01 (the route authenticates a person); owner p05.
- **R2-S1 taken:** coordination notice `10B-C001` (r2 of COORDINATION) tells p02–p06 that `default_model` is not a
  v1 field and that the own desk is `unit.desk` (04A.2 superseded); the user is told the default model does not
  travel. `omitted` is bounded on input at 256 entries.

## Review 10B-P01-D1-R3 (2026-11-28)

- **PASS** for `10B-P01-D1 r3` (note `10B-P01-D1-R3`; Fable 5.2, reported effort low). Optional `R3-S1` taken as an
  implementation refinement: export aggregates `omitted` HTTP/workflow tool entries to one entry per agent and kind
  (`{kind, agent, aliases: [...]}`), and refuses `blueprint.too_large` if `omitted` would still exceed its input
  bound (256 entries), so every export re-imports.
- B1 implementation starts on this decision revision.

## B1 implementation (2026-11-28) — on gate 10B-P01-D1 r3

### Files
- New: `src/application/blueprint/{mod.rs, document.rs, parse.rs, yaml_scan.rs, canonical.rs, export.rs,
  document_tests.rs, export_tests.rs}`, `src/application/ports/blueprint.rs`, `src/adapters/persistence/blueprint.rs`,
  `src/adapters/persistence/blueprint_tests.rs` (nested in `department_tests` for the `Departments` fixture),
  `src/adapters/http/routes/blueprint_route_tests.rs` (nested in the route `department_tests`).
- Changed: `value_objects.rs` (`PrincipalSlug`; `SkillSlug` already existed with `parse`), `Cargo.toml`/`Cargo.lock`
  (`unsafe-libyaml = "=0.2.11"`, the version `serde_yaml` already locks), `routes/department.rs` (route
  `GET …/departments/{id}/blueprint`, `Accept: application/yaml` → YAML), `app_state.rs` + `infra/setup.rs`
  (`BlueprintUseCases` in state), `persistence/{channel,department}.rs` (`CHANNEL_SELECT`, `DEPARTMENT_COLUMNS`,
  `DepartmentDb` made `pub(super)` for reuse; no behavior change), module registrations.
- Export use case: `BlueprintUseCases::export_unit` = `require_management(Unit)` → `BlueprintReads::unit_state` →
  pure `export` → `encode` (bytes of the requested encoding, bounded).

### Implementation refinements of the gate (for review)
1. `omitted` connection entries are three kinds — `mcp_connection {unit, connection}`, `http_connection {unit, origin}`,
   `model_connection {unit, provider, default}` — instead of one `connection` kind with a union field.
2. A single role holder (`roles.lead`, `sponsors.decider`) is a `Holder`: a principal slug, or `""` stating none
   (the gate's text-field rule applied to holders). Role holders without an address are counted in
   `unaddressed_member` with members and roster entries.
3. YAML pre-scan refuses **every** explicit tag (stricter than "non-core") and also YAML's null plain scalars (empty,
   `~`, `null`/`Null`/`NULL`): found while testing — `serde_yaml` deserializes them into a `String` field as text, so
   the null rule needed the event scan. The refusal names the line, not a JSON path. libyaml's problem text is
   crate-private, so on a syntax error the parser lets `serde_yaml` report it (everything before the error is scanned).
4. Bounds without an existing constant: desk/room aliases ≤ 16, allowlist ≤ 128, reviewers ≤ 128; the 64 desks+rooms
   count includes own desks. Export refuses a live state the format cannot hold (e.g. 17 aliases) as
   `blueprint.too_large` naming the parser's violation, so every export re-imports (R2-F2's goal).
5. Export states optional text/values only when set, sets only when non-empty, booleans and enums always; absent means
   "leave", so this is lossless for re-apply. Built-in grants state `alias` only when it differs from the tool name;
   MCP grants always state it.
6. Tidy lowercases slugs and allowlist emails, as the write normalizers do; skill instructions are never trimmed.
7. The adapter reads a root's members as its agents only (people are company membership, never written); the subtree
   recursion stops at archived units (their subtrees are archived with them); each collection is read one past its
   bound.
8. Address namespace in parse: agent slugs, desk/room slugs and aliases, and each unit's own-desk address
   (`desk.slug`, else the unit slug for a unit the document creates) must be distinct across the document.

### Criterion → test mapping (decisive assertions)
- 01A.1 unknown fields/version, path: `blueprint_document_refuses_unknown_fields_and_other_versions_with_the_path`
  (paths `unit.agents[0]…`, `procedures`, `unit.default_model`, HTTP grant refused, versions 2/0/"1").
- 01A.2 newtypes: compile-time (`DepartmentSlug`, `ChannelSlug`, `PrincipalSlug`, `SkillSlug`, `McpConnectionSlug`);
  address namespace: `blueprint_document_refuses_duplicates_and_shared_addresses`.
- 01A.3–7 fields, clearing values, nulls: `…_yaml_and_json_parse_to_equal_values_and_one_digest`,
  `…_states_clearing_with_values`, `…_refuses_explicit_null_including_yaml_empty_and_tilde`,
  `…_grants_state_one_kind_and_reserved_aliases_stay_built_in`, `…_refuses_bad_shapes_with_the_path`,
  `…_trims_text_as_the_write_normalizers_do`.
- 01A.8 exhaustiveness: `blueprint_document_classifies_every_write_field` (destructures `AgentWrite`, `ChannelWrite`,
  `SkillWrite`, `DepartmentWrite`, `GoalWrite`, `DepartmentEdit` without `..`).
- 01B.1 bounds: `…_enforces_each_count_and_text_bound` (depth 8 ok / 9 refused, 32 units, 64 agents/skills/channels,
  128 members, 16 sponsors, 64 roster, charter/instructions/name/description/prompt, 32 tools, 16 skills, 256
  omitted), `…_bounds_raw_and_canonical_bytes` (raw over; YAML within raw but canonical JSON over).
- 01B.3 digest: `…_digest_is_stable_under_order_and_changes_with_any_stated_value` (key/set order stable; ordered
  lists, every stated value and a newly stated field change it; `omitted` does not), `…_digest_of_a_fixed_document_is_pinned`
  (literal hex).
- 01B.4 YAML: `…_yaml_refuses_aliases_anchors_tags_and_streams` (anchors, aliases, alias bomb, `!!str`, custom tag,
  multi-doc, merge key as unknown field, syntax error; `&`/`*`/`!` inside scalars accepted).
- 01B.5 nesting/stack: `…_bounds_nesting_before_the_typed_parse` (49 refused by pre-scan, 48 passes it, 100,000-deep
  JSON and YAML refused without recursion), `…_deepest_tree_parses_in_both_encodings`; the stack-budget run below.
- 01C pure export: `blueprint_export_writes_each_stated_field_and_places_agents_once`,
  `…_keeps_every_binding_in_order_and_lists_what_does_not_travel` (builtin/mcp/http/workflow in live order, `existing`
  for http/workflow, all omission kinds, aggregated per agent and kind), `…_is_deterministic_and_reimports_in_both_encodings`
  (shuffled state → identical bytes; JSON and YAML parse back equal with equal digest), `…_of_a_root_states_no_members`,
  `…_refuses_an_archived_target_and_over_bound_state_without_truncating` (units, agents, members, aliases, bytes),
  `…_refuses_yaml_over_the_bound_while_its_json_fits`.
- 01C database: `blueprint_export_writes_every_carried_kind_and_lists_what_it_leaves_out` (goal unit with
  lead/sponsors/budget/escalation, skill with file, agent in two units written once with builtin/MCP/HTTP grants and an
  ancestor skill by slug, own desk, public desk with allowlist and alias, room roster, MCP/HTTP/model connections,
  knowledge count, archived child), `…_is_byte_stable_in_both_encodings_and_holds_no_secret` (MCP endpoint token,
  model API key and knowledge content absent; YAML parses to the JSON value; root export has no members),
  `…_refuses_an_over_bound_subtree_and_an_archived_unit` (33 units → too_large; archived → unit_archived; foreign → 404).
- 01D route: `blueprint_export_authorization_admits_managers_and_hides_the_unit_from_everyone_else` (owner, root admin,
  lead → 200 JSON; `Accept` with YAML → `application/yaml`; deciding sponsor → 200 on the goal; sibling lead, plain
  member, stranger, owner of another company, lead on a sibling unit → 404 without the company name).
- NOT EXERCISED: a workflow-kind binding in the database test (fixture needs a published workflow registration; the
  pure export test covers the mapping); the agent-actor export (no HTTP session for agents; owner p05).

### Checks (B1, author)
Environment: rustc 1.95.0, `DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02` (tests derive
`openbot_p09p01_mac02_test`), `CARGO_TARGET_DIR` = scratchpad `target-b3`.
- `cargo test --locked --offline --lib -- blueprint_ --list` → 26 tests (`logs/b1-blueprint-list.txt`).
- `cargo test --locked --offline --lib -- blueprint_` → 26 passed (`logs/b1-blueprint-tests.txt`); database rows of the
  fixtures confirmed present in the test database (tests did not skip).
- `scripts/stack-budget.sh --offline -- blueprint_` at 2048 KiB → 26 passed, `STACK_BUDGET_KIB` unchanged
  (`logs/b1-stack-budget.txt`).
- `cargo test --locked --offline --lib -- adapters::http::routes::department::tests` → 8 passed (neighbor routes,
  `logs/b1-department-routes.txt`).
- `cargo fmt --check` clean (`logs/b1-fmt.txt`); `cargo clippy --locked --offline --lib --tests`: no warning in a B1 file,
  the ten pre-existing ones unchanged (`logs/b1-clippy.txt`); `cargo check --locked --offline --bins` ok.
- Full suite: not run (final gate at p07).

### Freeze for review 10B-P01-B1-R1
- Artifact `e77f4dc970818922a66b8c51721bfac04ddcb06617ac9072eec61fc1444dd000` on base `964626c3` (= phase start =
  HEAD; everything is uncommitted working-tree change), snapshot `logs/10B-P01-B1-R1-snapshot.txt`, exclusion
  `plan/10-blueprints/phases/p01/docs` (phase records only). Manifest `logs/10B-P01-B1-R1.evidence.json` (valid:
  8 PASS, 3 NOT EXERCISED). Coordination r2, notice `10B-C001` r1.
- Review requested from B (`a3953935b8f2e5cc0`).

## Review 10B-P01-B1-R1 (2026-11-28)
- B (Fable 5.2, reported effort low): CHANGES REQUIRED — F1 (low–medium, stack-budget set never drives the deepest
  typed recursion the pre-scan admits), F2 (low, no-secret test stored a secret on one connection kind only), F3 (low,
  `validate_unit` and `Context::unit` over the ~80-line rule); S1 optional. No production defect found.

## B1 corrections for 10B-P01-B1-R2
- **F1:** `blueprint_document_deepest_admitted_unit_tree_reaches_the_depth_rule_in_both_encodings` — a 24-unit tree
  (unit k at nesting 2k, the deepest the pre-scan admits) goes through the typed parse in JSON and YAML and is refused
  by the depth rule ("at most 8 deep"); 25 units are refused by the pre-scan. Passes in the 2 MiB stack-budget run, so
  `MAX_DOCUMENT_NESTING` stays 48.
- **F2:** the database fixture now stores the marker in `company_mcp_credentials`, `workflow_http_credentials` (both
  connections `bearer`) and the model connection key; the test asserts those three rows exist (non-vacuous) and that
  neither the unit's nor the root's export, JSON or YAML, contains the marker.
- **F3:** `validate_unit` split into `validate_budgets`, `validate_roles`, `validate_contents` (59 lines left);
  `Context::unit` split into `skills_of` and `omissions` (71 lines). No behavior change.
- **S1 taken:** notice `10B-C001` r2 (COORDINATION r3) publishes refinements 1, 2, 4 and the YAML rule; alias and
  allowlist bounds raised to 64 and 512 (the product has neither bound, so the tighter ones made real units
  unexportable; the byte bound still limits the whole) — refinement 4 above is superseded accordingly; company
  predicates added to the `skills` and `agent_capability_bindings` joins.
- **S1 not taken, with reasons:** `too_large` for non-size misfits — kept (each is a count or size the format bounds;
  the message says "does not fit the document format"); route-registration request — the router needs a full
  `AppState`, and the one-line registration is covered by `cargo check --bins` and the handler test; port returning
  whole `Department`/`Channel` — reuses the existing loaders (`DEPARTMENT_COLUMNS`, `CHANNEL_SELECT`) rather than a
  second projection that could drift; a binding to a soft-deleted MCP connection — exports the slug the binding still
  names, and plan (p02) resolves connections by slug and refuses a missing one; agent slug sources — `agents.slug` is
  the agent's address, kept equal by `sync_agent_address_on`.
- Checks: `blueprint_` 27 listed / 27 passed (`logs/b1-R2-blueprint-list.txt`, `logs/b1-R2-blueprint-tests.txt`);
  stack budget 2048 KiB 27 passed (`logs/b1-R2-stack-budget.txt`); fmt clean; clippy none in B1 files
  (`logs/b1-R2-clippy.txt`); `check --bins` ok.
- Frozen 10B-P01-B1-R2: artifact `398eb855dde32effe9086c15ccb2eda97c33b880cb407748971b8bc2cb9e5a82` on `964626c3`, same exclusion; manifest `logs/10B-P01-B1-R2.evidence.json` (valid). Coordination r3 (notice 10B-C001 r2). Recheck requested from B.

## Acceptance (root, 2026-11-28)
- B: **PASS** for `398eb855dde32effe9086c15ccb2eda97c33b880cb407748971b8bc2cb9e5a82` (note `10B-P01-B1-R2`), no new
  findings; root recomputed the same digest on `964626c3`. Manifest R2 valid. Coordination r3: notice `10B-C001` r2
  originates here and targets p02–p06 (no p01 obligation).
- **p01 accepted in phase** (not integrated, not committed). Carried to later phases: route path covered by
  compilation only (p06/p07 may exercise it through the router); an MCP binding to a soft-deleted connection exports
  its slug and p02 plan must refuse an unresolvable connection; workflow-binding DB read and agent-actor export NOT
  EXERCISED (p04/p05 owners).
