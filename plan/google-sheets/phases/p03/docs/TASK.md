# Phase `p03`: Compile named spreadsheets into fixed MCP calls

## Identity & Settings
- **Phase ID:** `p03` (Plan: `plan/google-sheets/README.md`, Section 3: Compile named spreadsheets into fixed MCP calls)
- **Workflow:** `implement-neon-reviewed-2-4`
- **Skill dir:** `/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/orca/workspaces/openbot/gmail/plan/google-sheets/phases/p03/docs`
- **Root / Author (A):** conversation `180696da-1dbd-4ab0-afc2-e7469e1b9f5a`, model **Gemini Neon (High)** (`gemini-4-neon-high`)
- **Reviewer (B):** fresh fallback **Gemini Neon (High)** (`gemini-4-neon-high`) via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - **Quota reading (`agy usage --json`, 2026-12-25T20:08+01:00):** `Claude and GPT models` `3p-weekly` = `0%` remaining (resets `2026-12-28T08:52:50Z`), `3p-5h` disabled; `Gemini Models` `gemini-weekly` = `95%`, `gemini-5h` = `79%`. Pre-authorized fallback applied.
  - **Reviewer conversation ID:** `9ea65ada-4761-4ae7-b2c7-e8d085c7efcb`
- **Context handling:** Antigravity host-default auto-compaction (no 75% override available).
- **Worktree / Branch:** `/Users/mac02/orca/workspaces/openbot/gmail`, branch `gmail`
- **Starting commit / Review base:** `8dcb54be4767ed6205330737b352bc53938a3f57` (working tree carries accepted Phase `p01` + `p02` artifact `b7579d4a50278c19a8225007201b6dbdd19921b2c2e1f1d108d6723bfae03540`)
- **Snapshot exclusions:** `plan/google-sheets/COORDINATION.md`, `plan/google-sheets/phases/p01/docs`, `plan/google-sheets/phases/p02/docs`, `plan/google-sheets/phases/p03/docs`
- **Prerequisites:** Phase `p01` `accepted in phase` (`GS-P01-B1-R2`), Phase `p02` `accepted in phase` (`GS-P02-B1-R2`, digest `b7579d4a50278c19a8225007201b6dbdd19921b2c2e1f1d108d6723bfae03540`)
- **Plan coordination:** `/Users/mac02/orca/workspaces/openbot/gmail/plan/google-sheets/COORDINATION.md`, last checked rev `3`, applicable plan-wide instructions `GS-PW-01/r1`, `GS-PW-02/r1`, `GS-PW-03/r1`; no pending cross-phase notices targeting `p03`.
- **Resources:** Isolated local Postgres test databases via `TEST_DATABASE_URL`, loopback scripted OAuth & Sheets MCP servers on `127.0.0.1:0`.
- **Status:** `accepted in phase` (`GS-P03-B1-R2` PASS, note `GS-P03-B1-R2-N1`, artifact digest `30467fb3fc9e8366b95eee35409c2b8279403652b181afb504e479d8b502cd1b`)

## Original Requirements
Source: `plan/google-sheets/README.md` §3 ("Compile named spreadsheets into fixed MCP calls") + both verbatim YAML examples in §"What the author writes":
1. Extend resource parsing (`src/application/workflow/compiler/wire.rs`) for `kind: mcp` with `contract: google-sheets-v1`: require non-empty `spreadsheets` mapping there and reject it on other resources. Typed names and IDs: max 32 entries per slot, names 1–80 UTF-8 bytes with no controls or surrounding whitespace compared exact & case-sensitive; IDs opaque case-sensitive strings of 1–256 ASCII `[A-Za-z0-9_-]`. Reject duplicate keys, duplicate IDs within a slot, URLs, numeric values, bindings, and unknown fields. Preserve source, node, depth, and compiled size budgets. Point diagnostics at the exact offending name, field, or reference.
2. Resolve `with.spreadsheet` during compilation against literal `with.connection` slot. Require a literal local name on every Sheets call. Require an explicit `arguments.object`. Reject user-supplied `spreadsheetId`, dynamic argument objects, extra target fields, and unsupported tools. Reject `spreadsheet` on unrelated calls. Allow normal bindings for values. Require a literal tab-qualified A1 range for value operations (`get_values` & `update_values`: finite rectangles; `append_values`: bounded column span). Parse quoted tab names correctly. Refuse named ranges, external references, and oversized payloads.
3. Before registry input checks, lower the selected name into a literal `spreadsheetId` inside the existing arguments object, and remove the author-only `spreadsheet` selector from provider inputs. Preserve `(slot, name, spreadsheet_id, step)` as immutable publication data for review and dispatch. Use one resolver for validation, preview, publication, and bundle reload. Preserve source spans through lowering. Keep generic MCP argument validation and output references working.
4. Include declarations and resolved targets in the frozen publication identity and persistence round-trip (`publication/mod.rs`, `publication/storage.rs`). A Google title change leaves the ID fixed. A YAML name or ID change requires publishing a new version. Diffs must highlight target changes even when a name stays the same. A binding selects a connection only; inputs, params, agent output, and child bindings cannot override the ID. Pinned children use their own declarations.
5. Check every declared file and every step's `(spreadsheet_id, tool)` pair against the selected connection at readiness and admission (including scheduled starts), and revalidate at publication wherever concrete operation selections exist. Drafts are checkable offline and carry no grant. Preserve declarations in authorized source copies, rebases, visual edits, and exports. Show a review warning for literal IDs before sharing source and require fresh connection selection in the destination company. Keep private IDs out of shipped examples and public catalogues.
6. Focused proof: port both verbatim YAML examples into compiler fixtures. Run `sheets_yaml_` and `sheets_publication_`, plus existing generic MCP fixture and workflow sample compile/freeze tests.

## Architecture Gate Decisions (Revision `r2` — addresses `GS-P03-AG-R1-F1..F4`, adopts `S1..S2`)

### `GS-P03-D1` / r2 — Typed `SpreadsheetName`, `ResourceRequirement.spreadsheets`, Duplicate-Slot Rejection, and Span-Exact Resource Parsing (`F3`)
- **Decision:**
  1. **Domain types (`src/domain/workflow/ids.rs`, `src/domain/workflow/definition.rs`, `src/domain/workflow/mod.rs`):**
     - Add checked `SpreadsheetName(String)` (`1..=80` UTF-8 bytes, no `char::is_control()`, `raw.trim() == raw`, exact case-sensitive `Eq`/`Ord`/`Hash`, `Serialize`/`Deserialize` rejecting invalid strings).
     - Reuse the single canonical `crate::domain::integrations::SpreadsheetId` (`1..=256` ASCII `[A-Za-z0-9_-]`) in `domain::workflow` (zero duplicate ID parsers).
     - Define `MAX_SLOT_SPREADSHEETS: usize = 32` and `GOOGLE_SHEETS_CONTRACT: &str = "google-sheets-v1"` in `domain::workflow`.
     - Extend `ResourceRequirement`:
       ```rust
       #[derive(Debug, Clone, PartialEq, Eq)]
       pub struct ResourceRequirement {
           pub slot: ResourceName,
           pub kind: TypeName,
           pub contract: Option<TypeName>,
           pub spreadsheets: BTreeMap<SpreadsheetName, SpreadsheetId>,
       }
       ```
       Add `ResourceRequirement::matches_slot_contract(&self, other: &Self) -> bool` comparing only `(slot, kind, contract)` (used by parent/child compatibility in `registry/families.rs::child_resources` and `publication/dependencies.rs::workflow_tool`, so pinned children keep and use their own `spreadsheets` declarations!).
     - Add `ResolvedSheetTarget` (`Serialize`, `Deserialize`, `Clone`, `Debug`, `PartialEq`, `Eq`):
       ```rust
       pub struct ResolvedSheetTarget {
           pub step: StepId,
           pub slot: ResourceName,
           pub spreadsheet_name: SpreadsheetName,
           pub spreadsheet_id: SpreadsheetId,
           pub tool: TypeName,
           pub range: Option<String>,
       }
       ```
  2. **Strict `wire.rs::resources` parsing (`F3`):**
     - Track seen `ResourceName` slots across `/resources` in a `BTreeSet` and reject duplicate `slot` names (`"resource.duplicate_slot"` at `/resources/{i}/slot` with exact span).
     - Allowed keys on each `/resources/{i}` item: `["slot", "kind", "contract", "spreadsheets"]`.
     - When `kind == "mcp"` and `contract == Some("google-sheets-v1")`:
       - Require `spreadsheets` field and inspect `NodeValue::Mapping(entries)` directly (NOT via `fields()`, so `key.span` is preserved for every key diagnostic!):
         - Non-mapping -> `"syntax.mapping"` at `/resources/{i}/spreadsheets` with `node.span`.
         - Empty or `> 32` entries -> `"sheets.declaration_count"` at `/resources/{i}/spreadsheets` with `node.span`.
         - For each `(key_node, val_node)` in `entries`:
           - Require string key (`scalar_string(key_node, ...)` using `key_node.span`).
           - Reject duplicate keys (`"syntax.duplicate"` at `/resources/{i}/spreadsheets/{escaped_key}` with `key_node.span`).
           - Validate `SpreadsheetName::parse(key_str)` (`"sheets.invalid_name"` at `/resources/{i}/spreadsheets/{escaped_key}` with `key_node.span`, pointing at the offending name!).
           - Require scalar JSON string (`scalar_string(val_node, &entry_path)` using `val_node.span` — rejects numeric values, booleans, null, arrays, and binding mappings `{ref: ...}` / `{literal: ...}`!).
           - Validate `SpreadsheetId::parse(raw_id)` (`"sheets.invalid_id"` at `/resources/{i}/spreadsheets/{escaped_key}` with `val_node.span` — rejects URLs, `gid=...`, whitespace, empty, >256 bytes, invalid chars).
           - Reject duplicate `SpreadsheetId` within the same slot (`"sheets.duplicate_id"` at `/resources/{i}/spreadsheets/{escaped_key}` with `val_node.span`). (Two different slots MAY declare the same local name or the same ID independently.)
     - On ANY other resource (`kind != "mcp"` or `contract != Some("google-sheets-v1")`):
       - Reject presence of `spreadsheets` (`"sheets.unexpected_declaration"` at `/resources/{i}/spreadsheets` with exact span).

### `GS-P03-D2` / r2 — Single Shared Sheets Resolver, Static + Runtime `values` Validation, Lowering Before Registry Checks, and `SEMANTIC_REVISION` Bump (`F1`, `S1`)
- **Decision:**
  1. **Single shared resolver (`src/application/workflow/compiler/sheets.rs`) called inside `parse_workflow`:**
     - Every compiler, preview, validation, publication, bundle-reload, publication-needs, diff, and capture caller flows through `parse_workflow` (`wire.rs`). Running `compiler::sheets::resolve_and_lower(&mut parsed)?` at the end of `parse_workflow` guarantees **one single resolver** across validation, preview, publication, and bundle reload.
     - Store `pub sheet_targets: Vec<ResolvedSheetTarget>` on `ParsedWorkflow` (sorted deterministically by `StepId`) and expose `pub fn sheet_targets(&self) -> &[ResolvedSheetTarget]` on `CompiledWorkflow`.
  2. **Step-level resolution, static `values` structural validation, & lowering rules in `resolve_and_lower` (`F1`, `S1`):**
     - Identify `google-sheets-v1` slots from `parsed.definition.resources` (guaranteed unique by slot name).
     - For every `(step_id, step)` in `parsed.definition.steps`:
       - Determine if `step.step_type == "mcp.call"` AND `step.inputs.get("connection")` is `Some(Binding::Literal(Value::String(slot_str)))` matching a `google-sheets-v1` slot.
       - **Unrelated steps (non-`mcp.call`, or `mcp.call` on a non-Sheets slot):**
         - If `step.inputs.contains_key("spreadsheet")`, reject with `"sheets.unexpected_selector"` at `/steps/{step_id}/with/spreadsheet` with exact span.
       - **Sheets `mcp.call` steps:**
         - Allowed `with` keys: `connection`, `spreadsheet`, `tool`, `arguments`, `idempotency_key`, `approval`. Reject any extra target field (e.g. `spreadsheetId`, `spreadsheet_id`, `file`, `range`) at `/steps/{step_id}/with/{extra_key}` with exact span.
         - `with.tool`: require `Binding::Literal(Value::String(tool_str))` in `["get_spreadsheet", "get_values", "append_values", "update_values"]` (reject dynamic bindings and unsupported tools at `/steps/{step_id}/with/tool`).
         - `with.spreadsheet`: require `Binding::Literal(Value::String(name_str))` (reject missing, non-string, or dynamic `{ref: ...}` at `/steps/{step_id}/with/spreadsheet`), parse `SpreadsheetName`, look up in the matched slot's `spreadsheets` map (reject unknown local name at `/steps/{step_id}/with/spreadsheet` with exact span).
         - `with.arguments`: require explicit `Binding::Object(args_map)` (reject missing, dynamic `{ref: ...}`, or `Binding::Literal(...)` at `/steps/{step_id}/with/arguments`).
         - Reject user-supplied `spreadsheetId` or `spreadsheet_id` inside `args_map` at `/steps/{step_id}/with/arguments/object/spreadsheetId` (or `spreadsheet_id`).
         - Tool-specific argument rules:
           - `get_spreadsheet`: allow only optional `includeGridData: Binding::Literal(Value::Bool(false))`; reject `includeGridData: true`, dynamic `includeGridData`, `commentsIncluded`, `includeComments`, `ranges`, or any other key at `/steps/{step_id}/with/arguments/object/{k}`.
           - `get_values`: require `range` as `Binding::Literal(Value::String(r))` validated with `parse_a1_range(r, false)` (finite rectangle, tab-qualified, quoted tab names supported, no named ranges/external refs); reject any other key in `args_map`.
           - `append_values`: require `range` as `Binding::Literal(Value::String(r))` validated with `parse_a1_range(r, true)` (finite rectangle OR bounded column span `Tab!A:B` / `Tab!A2:B`), require `values` key (normal bindings allowed for values); reject any other key in `args_map`.
           - `update_values`: require `range` as `Binding::Literal(Value::String(r))` validated with `parse_a1_range(r, false)` (finite rectangle only), require `values` key (normal bindings allowed); reject any other key in `args_map`.
           - **Static `values` structural & literal-cell check (`F1`):** For `append_values`/`update_values`, statically inspect `values` whether it is `Binding::Literal(v)` OR `Binding::Array(rows)` (including mixed bindings such as `{array: [{array: [{ref: /input/lead_id}, {literal: "Acme"}]}]}`):
             - Reject non-array `Binding::Literal`, empty `rows`, `rows.len() > MAX_SHEETS_ROWS`, row count mismatch with `range.height()` for `update_values`;
             - For each row that is `Binding::Array(cells)` or `Binding::Literal(Value::Array(cells))`: reject width `== 0`, width `> MAX_SHEETS_COLUMNS`, width `!= range.width()`, mismatched widths across statically known rows, `rows * width > MAX_SHEETS_CELLS`, non-scalar literal cells (objects/arrays/null/non-finite numbers), oversized literal strings (`> MAX_SHEETS_CELL_BYTES`), and formula-leading literal strings (`=`, `+`, `-`, `@`, `\t`, `\r`);
             - For fully-literal `values`, validate with `validate_values_matrix` (including encoded byte cap `MAX_SHEETS_WRITE_BYTES`).
         - **Lowering & dual span mapping (`S1`):**
           - Insert `"spreadsheetId" => Binding::Literal(Value::String(spreadsheet_id.as_str().to_owned()))` into `args_map`.
           - Remove `"spreadsheet"` from `step.inputs` (author-only selector never enters provider inputs or registry `mcp.call` schema).
           - Preserve `parsed.locations["/steps/{step_id}/with/spreadsheet"]` AND insert span aliases for BOTH `/steps/{step_id}/with/arguments/object/spreadsheetId` AND `/steps/{step_id}/with/arguments/spreadsheetId` pointing to `with.spreadsheet`'s exact `SourceSpan` so `shape.rs` and `input_span` always locate `with.spreadsheet`.
           - Push `ResolvedSheetTarget { step, slot, spreadsheet_name, spreadsheet_id, tool, range }` to `parsed.sheet_targets`.
  3. **Runtime `prepare_step_inputs` enforcement (`F1`):**
     - In `CompiledWorkflow::prepare_step_inputs` (`src/application/workflow/compiler/compile.rs`), whenever `step` has a `ResolvedSheetTarget` in `self.sheet_targets`, validate the evaluated `value` BEFORE returning `PreparedInputs`:
       - Require `value["connection"] == target.slot`, `value["tool"] == target.tool`, `value["arguments"]["spreadsheetId"] == target.spreadsheet_id`, `value["arguments"]["range"] == target.range` (when `Some`), and run `GoogleMcpTool::for_app("sheets_mcp", tool)` + `validate_arguments(&value["arguments"])` (enforcing `validate_values_matrix` on runtime-evaluated rows: rectangularity, scalar types, widths, update heights, byte bounds, and formula-leading strings). No malformed, oversized, formula-leading, or substituted payload can enter frozen action snapshots.
  4. **Compiled representation, publication identity, and `SEMANTIC_REVISION`:**
     - Bump `compiler::SEMANTIC_REVISION` from `12` to `13` (`src/application/workflow/compiler/mod.rs`) and `registry::CONTRACT_REVISION` from `"workflow-catalogue-v1.14"` to `"workflow-catalogue-v1.15"` (updating `channel_reply_terminal_contract_tests.rs`).
     - Include `"sheet_targets": sheet_targets` in `CompiledWorkflow::representation` (folded into `CompiledWorkflow::content_hash`) AND in `PublishedBundle::manifest` (folded into `PublishedBundle::content_hash` alongside `"resources"`, which carries the `spreadsheets` declarations).
     - `store_bundle` / `restore_bundle` (`publication/storage.rs`) round-trip source + `compiled` + `manifest` + `hash` and fail closed if `sheet_targets`, `resources`, or `SEMANTIC_REVISION` differ.

### `GS-P03-D3` / r2 — Shared Readiness/Admission/Publication Grant Checks, Pinned Children Slotted MCP Validation, Runtime Version+Range Proof, Diffs, and Structured Export/Share Warnings (`F2`, `F4`, `S2`)
- **Decision:**
  1. **Pinned children (`publication/mod.rs`, `registry/families.rs`, `publication/dependencies.rs`, `resources.rs`):**
     - `publication/mod.rs:148`: permit pinned children whose Google tools are `sheets_mcp` (`child.snapshots().google_tools.iter().any(|t| t.app != "sheets_mcp")`), while still forbidding Gmail/Calendar manual-only tools in children.
     - `registry/families.rs::child_resources` and `publication/dependencies.rs::workflow_tool`: check `parent.iter().any(|p| p.matches_slot_contract(slot))` so a parent binds a `google-sheets-v1` connection on `slot` and the pinned child uses its OWN `spreadsheets` declarations (parent inputs/params/bindings cannot override the child's spreadsheet IDs).
  2. **Shared Sheets grant verification & pinned-child MCP checks at publication, binding, readiness, and admission (`F2`):**
     - Extract one shared persistence helper in `src/adapters/persistence/workflow/sheets_runtime.rs`:
       - `check_slot_grants_on(tx, company, connection, declared_ids, required_pairs)`: verifies `connection` is an active, ready `sheets_mcp` connection with active `integration_binding_proposals` (`google_consent='activate'`, consumed, `connection_revision + 1 == connection.revision`, matching account/authorization/screening/unit, recomputed `google_policy_digest` == stored `google_policy_digest`), `company_mcp_sheet_grants FOR SHARE` matches `google_reviewed_sheets`, EVERY declared `spreadsheet_id` has at least one active grant in `company_mcp_sheet_grants` + `google_reviewed_sheets`, EVERY required `(spreadsheet_id, tool)` pair exists in `company_mcp_sheet_grants` + `google_reviewed_sheets`, AND custody `PostgresVault::account_has_verified_sheets_on` holds for all declared `spreadsheet_id`s!
     - **`mcp_publication::capture_on` (`src/adapters/persistence/workflow/mcp_publication.rs`):**
       - Reject multiple distinct `connection` UUIDs selected for the SAME `slot` within `selections` (fail closed on same-slot multi-connection ambiguity!).
       - Parse draft once via `parse_workflow` (running `resolve_and_lower`), extract declared `spreadsheet_id`s on `selection.slot` and `ResolvedSheetTarget` pairs for `(selection.slot, selection.tool)`, and call `sheets_runtime::check_slot_grants_on(...)`!
     - **`resources::check_readiness` (`src/adapters/persistence/workflow/resources.rs`):**
       - Walk `bundle` AND every pinned child bundle (`bundle.children()` recursively, cycle-guarded by visited `VersionId`):
         - For every slotted MCP tool in root AND every pinned child bundle's `snapshots.tools`, enforce `mcp::check_selection_on(tx, &connection, child_or_root_version_id, tool)` and `mcp::policy_on(tx, &connection, tool)`!
         - For every `google-sheets-v1` slot in root AND every pinned child bundle, collect its declared `spreadsheet_id`s and its `sheet_targets()` `(spreadsheet_id, tool)` pairs on that slot, and enforce `sheets_runtime::check_slot_grants_on(...)`!
       - Because `check_readiness` runs on binding configure/activate, binding revalidation, manual admission, AND scheduled-start admission (`schedules.rs` / `admission.rs`), every path enforces full declared files, step `(spreadsheet_id, tool)` pairs, active consent digest, owner-verified custody, and pinned-child MCP selections!
     - **`sheets_runtime::prove_on` (`src/adapters/persistence/workflow/sheets_runtime.rs`):**
       - Require `bundle.compiled().graph().definition().version_id.as_uuid() == version_id` (matching `workflow_runs.version_id`).
       - Resolve `step_id` from `workflow_executions` for `request.scope`, locate the matching `ResolvedSheetTarget` in `bundle.compiled().sheet_targets()`, and assert exact equality on `target.slot == *slot`, `target.tool.as_str() == tool_name`, `target.spreadsheet_id == spreadsheet_id`, AND `target.range.as_deref() == request.arguments.get("range").and_then(Value::as_str)`! Fail closed on any mismatch!
     - Update Phase 2 `sheets_grant_` test fixture (`sheets_workflow_source` in `ui_integrations_sheets_grant_tests.rs`) to use the real `spreadsheets:` + `with.spreadsheet` syntax so Phase 2 tests exercise Phase 3 lowering end-to-end.
  3. **Diffs highlighting target ID changes even when local name stays the same (`authoring/diff.rs`, `ui/authoring/versions.rs`, `S2`):**
     - Add `SheetTargetChange` and `sheet_target_changes(decoder, old_source, new_source) -> Vec<SheetTargetChange>` in `src/application/workflow/authoring/diff.rs` (using `parse_workflow`). If either side is an unparseable draft, return an empty `Vec` gracefully so `versions.rs::compare` still renders the line diff cleanly without failing (`S2`).
     - When both sides parse, surface every changed step target `(step, slot, old_name, new_name, old_id, new_id)` and declared-slot ID change — explicitly highlighting when a spreadsheet ID switched under an unchanged local name! Render `#workflow-compare-sheet-targets` above `diff_block` in `versions.rs::compare`.
  4. **Copies, rebases, visual/reference edits, structured export/share literal-ID warnings (`F4`, `S2`):**
     - Add `authoring::declared_spreadsheets(decoder, source) -> Vec<(ResourceName, SpreadsheetName, SpreadsheetId)>` (pure, offline, uses `parse_workflow`).
     - **Company templates (`routes/workflows/ui/authoring/company_templates.rs:241-265` & `pages/workflow_authoring/company_templates.rs:148-209`):** in the version-specific `company_template_form` (and `save_company_template_form`) routes, inspect the exact version's source via `declared_spreadsheets`, pass `declared_spreadsheet_count: usize` into `pages::company_template_form`, and render `#company-template-sheets-id-warning` whenever `> 0` (stating that the shared source carries literal Google spreadsheet IDs, carries no grants, and copies require fresh connection selection).
     - **Blueprint export (`routes/ui_department_blueprint.rs` & `pages/company_departments/blueprint.rs`):** inspect exported `UnitProcedure.source` structurally via `declared_spreadsheets` (never substring matching on serialized YAML!), and pass `has_declared_spreadsheets: bool` into `blueprint_export_panel` to render `#blueprint-sheets-id-warning` accurately without false positives from prompts/descriptions.
     - Verify `rebase_workflow_id`, `select_agent_reference`, and `select_reviewer_references` preserve `resources.*.spreadsheets` and `with.spreadsheet` verbatim (`S2`), and verify `scripts/workflow-sample-boundary.py` and shipped templates contain zero private spreadsheet IDs.

## Inventories Behind Universal Claims

| Claim | Search (command, scope) | Hits | Disposition per hit |
| --- | --- | --- | --- |
| Every `ResourceRequirement { ... }` constructor updated for `spreadsheets` | `trail grep "ResourceRequirement {"` | 4 hits (`compiler/wire.rs`, `domain/workflow/definition.rs`, `domain/workflow/graph.rs` test, `registry/runtime_tests.rs`) | Update all 4 sites (`spreadsheets: BTreeMap::new()` for non-Sheets, parsed map in `wire.rs`). |
| Every parent/child resource equality check allows child-owned `spreadsheets` | `trail grep "ResourceRequirement"` + `publication/dependencies.rs` + `registry/families.rs` | `registry/families.rs::child_resources`, `publication/dependencies.rs::workflow_tool` | Switch both from `parent.contains(slot)` to `parent.iter().any(|p| p.matches_slot_contract(slot))`. |
| Every `SEMANTIC_REVISION` / `CONTRACT_REVISION` test matches bump `12 -> 13` / `v1.14 -> v1.15` | `trail grep "SEMANTIC_REVISION"` & `trail grep "CONTRACT_REVISION"` | `compiler/mod.rs`, `registry/mod.rs`, `channel_reply_terminal_contract_tests.rs`, `storage.rs`, `storage_tests.rs`, `budget_schema_tests.rs` | Update `SEMANTIC_REVISION = 13`, `CONTRACT_REVISION = "workflow-catalogue-v1.15"`, and `channel_reply_terminal_contract_tests.rs`. |
| Every Sheets workflow test uses the new `spreadsheets:` + `with.spreadsheet` syntax | `trail grep "google-sheets-v1"` | `ui_integrations_sheets_grant_tests.rs` (`sheets_workflow_source`), `sheets_runtime.rs` | Update `sheets_workflow_source` in `ui_integrations_sheets_grant_tests.rs` to declare `spreadsheets:` + `with.spreadsheet`. |

## Risk Prompts (Phase 3)
- **Production reach:** YAML source -> `WorkflowSourceDecoder::decode` -> `compiler::parse_workflow` (single shared `resolve_and_lower`) -> `registry::compile` -> `publication::freeze` -> `store_bundle` / `restore_bundle` -> `McpPublicationDirectory::capture` -> `BindingService::configure`/`activate` -> `WorkflowService::admit` (manual + scheduled) -> `PublishedBundle::prepare_step_inputs` -> `sheets_runtime::prove_on`.
- **Trust:** YAML declarations are untrusted author text until compiled, checked against company `company_mcp_sheet_grants`, and checked against owner-verified `integration_account_sheets`. Lowering converts `with.spreadsheet` into a literal `spreadsheetId` binding inside `arguments.object` and strips `spreadsheet` so neither runtime inputs, params, agent outputs, nor child bindings can override the target ID.
- **Provider contract:** Google Sheets MCP (`get_spreadsheet`, `get_values`, `append_values`, `update_values`) receives standard `{"spreadsheetId": "...", "range": "...", "values": [...]}` arguments without any non-standard `spreadsheet` key; standard MCP output envelope (`structuredContent`, `content`, `isError`) is unchanged.
- **State:** `SEMANTIC_REVISION` bumps `12 -> 13` so stored bundles compiled under pre-Sheets semantics are cleanly rejected on restore rather than silently recompiled. Any change to a spreadsheet name or ID changes `CompiledWorkflow::content_hash` and `PublishedBundle::content_hash`, requiring a new published version.
- **Bounds:** Max 32 spreadsheets per slot; `SpreadsheetName` 1–80 UTF-8 bytes; `SpreadsheetId` 1–256 ASCII `[A-Za-z0-9_-]`; A1 range <= 256 bytes, tab <= 100 bytes; existing YAML source (256 KiB), node (8192), depth (48), fact budget, and bundle (4 MiB) limits preserved.
- **Concurrency:** Readiness, publication capture, and admission check `company_mcp_sheet_grants` `FOR SHARE` under the existing company/connection transaction locks.
- **Secrets:** Spreadsheet IDs are non-secret identifiers visible to workflow authors/viewers; zero credentials, vault tokens, or cell contents enter compiled bundles, manifests, diffs, or export warnings.
- **Copy:** Export panel and company template save UI explicitly warn about literal spreadsheet IDs and destination connection selection.

## Acceptance Mapping (Phase 3)

| Criterion | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| P3-AC1: Verbatim YAML examples & resource/step parsing rules | `WorkflowSourceDecoder`, `compiler::parse_workflow`, `registry::compile`, `PublishedBundle::prepare_step_inputs` | Both verbatim examples from `plan/google-sheets/README.md` decode, validate, compile, freeze, reload, bind, and prepare exact provider arguments (`spreadsheetId` lowered, `spreadsheet` stripped, evaluated `values` array); rejects duplicate slots, duplicate aliases, duplicate IDs in one slot, malformed names (span on key)/IDs/URLs/numbers/bindings, >32 entries, `spreadsheets` on non-Sheets resources, `spreadsheet` on unrelated calls, missing/dynamic selector, user-supplied `spreadsheetId`, dynamic `arguments`, extra target fields, unsupported tools, invalid/unbounded/named A1 ranges, quoted tab names accepted, same local name on two different slots accepted, static & runtime `values` matrix/width/height/formula-leading checks enforced in `resolve_and_lower` & `prepare_step_inputs` | `sheets_yaml_` (5/5, `logs/p03-b1-r1-sheets-yaml.txt`) | PASS |
| P3-AC2: Frozen publication identity, round-trip, diffs, and runtime substitution refusal | `publication::freeze`, `store_bundle`/`restore_bundle`, `authoring::sheet_target_changes`, `ui/authoring/versions.rs::compare`, `sheets_runtime::prove_on` | Declarations and `sheet_targets` included in compiled/publication hashes and survive `store_bundle`/`restore_bundle`; Google title change leaves ID fixed; switched ID under same local name changes content hash AND is highlighted by `sheet_target_changes` / compare UI (tolerant of unparseable drafts); inputs/params/agent output cannot override lowered `spreadsheetId` or `range`; `SEMANTIC_REVISION` bumped to 13 | `sheets_yaml_` (`logs/p03-b1-r1-sheets-yaml.txt`), `sheets_publication_` (2/2, `logs/p03-b1-r1-sheets-publication.txt`), `channel_reply_terminal_contract_roundtrip_and_identity` (`logs/p03-b1-r1-contract-rev.txt`) | PASS |
| P3-AC3: Readiness, admission (manual & scheduled), publication revalidation, and pinned children | `mcp_publication::capture_on`, `resources::check_readiness`, `sheets_runtime::check_slot_grants_on`, `BindingService`, `WorkflowService::admit`, `schedules`, pinned child `workflow.call` | Publication (with same-slot multi-connection refusal), binding, manual admission, and scheduled admission (`SchedulePersistence` + `AdmissionClaim::Schedule`) check every declared file AND every step `(spreadsheet_id, tool)` pair on selected connection + active consent digest + owner-verified custody (including stale binding after sheet grant removal); pinned child checks slotted MCP selections/policies and uses its own `spreadsheets` declarations on parent's bound connection without parent overriding child IDs; drafts checkable offline and carry no grants | `sheets_publication_` (2/2, `logs/p03-b1-r1-sheets-publication.txt`), `sheets_grant_` (5/5, `logs/p03-b1-r1-sheets-grant.txt`) | PASS |
| P3-AC4: Copies, rebases, visual/reference edits, structured export/share literal-ID warnings, and zero regressions | `rebase_workflow_id`, `select_agent_reference`, `select_reviewer_references`, `blueprint_export_panel`, `company_template_form`, `versions_body`, existing generic MCP & workflow sample tests | `rebase_workflow_id`, `select_agent_reference`, `select_reviewer_references`, & template copies preserve `spreadsheets` and `with.spreadsheet`; export panel and version-specific `company_template_form` inspect structured `declared_spreadsheets` and render literal-ID warning + destination connection note; existing generic MCP, workflow sample compile/freeze, `blueprint_page_`, `sheets_grant_`, and all boundary/module gates pass | `workflow_registry_` (29/29), `workflow_publication_` (14/14), `workflow_sample_` (1/1), `blueprint_page_` (6/6), `source_modules` (8/8), `integration-boundary.py`, `workflow-sample-boundary.py`, `transport-boundary-check.sh`, `check-integration-docs.py` | PASS |

## Verification & Evidence (`GS-P03-B1-R2`)
- **Base / HEAD:** `8dcb54be4767ed6205330737b352bc53938a3f57`
- **Frozen artifact digest:** `30467fb3fc9e8366b95eee35409c2b8279403652b181afb504e479d8b502cd1b`
- **Exclusions:** `plan/google-sheets/COORDINATION.md`, `plan/google-sheets/phases/p01/docs`, `plan/google-sheets/phases/p02/docs`, `plan/google-sheets/phases/p03/docs`
- **Evidence manifest:** `plan/google-sheets/phases/p03/docs/logs/GS-P03-B1-R2.evidence.json` (`check-evidence.py` PASS: `{"FAIL": 0, "NOT EXERCISED": 0, "PASS": 14}`)
- **Corrections in `R2` (`GS-P03-B1-R1-F1..F2`, `S1..S3`):**
  - `F1`: `mcp_publication::capture_on` enforces bidirectional matching (`is_sheets_conn == sheets_resource.is_some()`), rejecting non-Sheets MCP connections selected for `google-sheets-v1` slots; regression test added in `ui_integrations_sheets_publication_tests.rs`.
  - `F2`: Added `workflow_fixtures_` (15/15) and `application::workflow::sample::` (33/33) to `GS-P03-B1-R2.evidence.json`, plus production-path tests for `blueprint::count_unit_spreadsheets` (`sheets_yaml_tests.rs`), `versions::compare`, and `company_templates::company_template_form` (`sheets_publication_compare_and_company_template_warning_routes` in `company_template_tests.rs`).
  - `S1..S3`: Added compile-time 64 KiB static byte accumulation in `compiler/sheets.rs`, refactored `sheets_runtime::prove_on` to reuse `check_slot_grants_on -> AppResult<AppPolicyDigest>`, added ambiguous-identical-title coverage in `ui_integrations_sheets_publication_tests.rs`, and aligned `TASK.md` `GS-P03-D3/r2` item 4 wording.
- **Stand-ins / unproved scope:** Loopback OAuth and Sheets MCP test servers stand in for live Google endpoints.

## Contract Impact (Phase 3)

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `ResourceRequirement` (+ `spreadsheets`), `SpreadsheetName`, `ResolvedSheetTarget` | `domain/workflow/{ids,definition,mod}.rs`, `compiler/{wire,sheets,compile,mod}.rs`, `registry/{families,actions,mod}.rs`, `publication/{mod,dependencies,storage}.rs` | Update all 4 `ResourceRequirement` constructors; reject duplicate resource slots; use `matches_slot_contract` for parent/child slot matching | `sheets_yaml_`, `sheets_publication_`, `workflow_registry_` |
| `compiler::SEMANTIC_REVISION` (`12 -> 13`), `registry::CONTRACT_REVISION` (`v1.14 -> v1.15`) | `compiler/mod.rs`, `registry/mod.rs`, `publication/storage.rs`, `channel_reply_terminal_contract_tests.rs`, `storage_tests.rs` | Stored bundles from older revisions cleanly rejected on restore; update revision test assertion | `channel_reply_terminal_contract_roundtrip_and_identity`, `workflow_storage_` |
| `mcp_publication::capture_on`, `resources::check_readiness`, `sheets_runtime::{check_slot_grants_on, prove_on}` | `adapters/persistence/workflow/{mcp_publication,resources,sheets_runtime}.rs`, `ui_integrations_sheets_grant_tests.rs` | Shared grant + digest + custody check across publication/binding/admission/pinned children; `prove_on` verifies `version_id` + `target.range`; update Phase 2 `sheets_workflow_source` fixture to `spreadsheets:` syntax | `sheets_publication_`, `sheets_grant_` |
| `authoring::{diff, declared_spreadsheets}` + `blueprint_export_panel` + `company_template_form` + `versions.rs` | `application/workflow/authoring/{diff,mod}.rs`, `adapters/http/pages/company_departments/blueprint.rs`, `adapters/http/routes/ui_department_blueprint.rs`, `adapters/http/routes/workflows/ui/authoring/{versions,company_templates}.rs`, `adapters/http/pages/workflow_authoring/company_templates.rs` | Highlight target ID changes even when name unchanged; structured `declared_spreadsheets` literal-ID warning on export & version template save | `sheets_publication_` |
