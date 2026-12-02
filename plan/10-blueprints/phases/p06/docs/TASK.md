# 10B-P06 — UI, samples and documentation

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** p06 of plan 10 (`plan/10-blueprints/06-ui-samples-and-docs.md`), workflow implement-opus-reviewed-2_4,
  records `plan/10-blueprints/phases/p06/docs/`.
- **Roles.** Root = A: Opus 5.5 (`claude-opus-5-5`); effort xhigh as confirmed for this session. B = Fable 5.2
  agent `a3953935b8f2e5cc0` (reports low effort; medium requested, not controllable), continued via SendMessage.
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`; all plan 10
  work uncommitted (p01–p05 preserved as this phase's starting state).
- **Starting artifact.** p05 accepted in phase at `e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f`.
- **Standing authorization.** "when this plan is complete, commit and start with next plan"; the user's word is
  still asked before committing plan 10 (records rule). Don't run `scripts/reset-db.sh`.

## Coordination

`plan/10-blueprints/COORDINATION.md` r23 (checked 2026-12-01 at startup). Notices targeting p06:

- `10B-C001` r2 (format contract): docs describe the p01 format; the field reference test compares against it.
- `10B-C004` r1 (list semantics, v1 exclusions, new codes): docs say a stated list configures only what it names;
  `binding_resources`/`binding_escalation` omitted; the codes listed.
- `10B-C005` r1 (carried procedures): docs say what a carried procedure can be.
- `10B-C006` r5 (apply bounds): docs and deployment notes: cost budget 384, apply in parts, the cancel needs a
  direct or session-pooled connection and a role that may signal its own backends
  (`blueprint.hold_cancel_unavailable`).
- `10B-C007` r6 (the Builder's contract): docs and `agent-builder-context.md`: six tools (proposal 3 declined),
  reach, bounds, approval, receipts, approvers setting, library copy the only approving agent, unplaced copy,
  decision page, export portability (item 14).

## Requirements (06A–06C, focused checks) — see the plan file; summary

- 06A department page: Blueprint section for unit managers only; Export (YAML, copy, download, `omitted` in plain
  words); Import (paste/upload, bounded before parse) → preview (grouped by unit, diffs, call-outs, not-permitted,
  refusals with paths); Apply (document + digest + fresh key → apply route; stale re-renders with what changed;
  only when no refusal); History (last ten applications: who, when, person or agent, op counts); hostile text
  shown as text only; the two warnings (not a backup; foreign documents grant prompts and tools).
- 06B samples in `src/application/blueprint/fixtures/`; the goals office of 08; no person named; page names the
  seats to fill; offered on import; a test plans each without refusal on a fresh company with one ready model.
- 06C docs: `docs/blueprints.md` with a field reference checked both ways against the parser's schema;
  `departments.md` Blueprint section (linked from Archive and Delete); `agent-authoring.md` note;
  `agent-builder-context.md` rewritten.

## Batches

- **B1 = 06A + 06B** (page, routes, history read, samples). **B2 = 06C** (docs and the field-reference test),
  written after B1's behavior exists. No architecture gate: no schema, ownership, transaction, concurrency or
  authorization model changes; the section reuses `BlueprintUseCases` and its `require_management` checks.

## Decisions (A)

1. **The sample carries no Builder** (deviation from 06B.1 "holding the Builder"). A blueprint cannot grant a
   provisioning built-in (B3-R2-F1, C007 r6 item 11), so a sample stating the Builder's tools refuses its apply.
   The goals-office sample holds the planning agent and the example goal unit; the page and the docs tell the
   importer to copy the Agent Builder from the library into the unit, which makes its approver the copier.
2. **Lazy section.** The department detail shows a Blueprint card (managers only) whose panels load on demand
   (export, import, history), so a department render never runs an export.
3. **History** is a new read `BlueprintUseCases::history` (management-checked) over `blueprint_applications`
   for the target unit, newest ten.
4. **Browser checks.** No department-page browser script exists in `scripts/tests`; 06's browser item is
   recorded unavailable, not passed, unless one is added.
5. **The sample binds no workflow** (deviation from 06B.1 "whose own desk binds `goal-plan-approve-dispatch`").
   The template's roles (lead, sponsor) are unfilled on a fresh company, and plan refuses `blueprint.role_unfilled`
   for a binding whose roles have no holder, paused or not; a sample cannot name a person (06B.2). The sample's
   seats list tells the importer to fill the seats and then bind the template on the example goal's desk.
6. **Apply posts to a UI route running the same use case.** 06A.4 says the page posts "to the route of 03"; the
   page's `POST /ui/…/blueprint/apply` takes the same document, digest and key and runs the same
   `BlueprintUseCases::apply` (management check, parse, `PostgresBlueprintApply`) as the JSON route, answering HTML.
   Applied, the response redraws `#department-section` (`HX-Retarget`/`HX-Reswap`) with a notice; stale, refused,
   key conflict, deadline or a refused operation re-render the current preview with the reason.
7. **Encoding.** A pasted or uploaded document is JSON when its first non-space character is `{`, YAML otherwise;
   textarea CRLF line breaks are read as LF. Download is a UI route returning the YAML export as an attachment
   (the JSON GET answers YAML only for `Accept: application/yaml`, which a link cannot send).
8. **What changed on stale.** The apply form carries the previewed plan as one line per operation
   (`unit · op name`, ≤ 64 KiB, display only); a stale apply shows its line diff against the fresh plan.

## B1 implementation (06A + 06B)

- **Use cases** (`src/application/blueprint/mod.rs`): `history` (management-checked; newest
  `MAX_LISTED_APPLICATIONS` = 10 of `blueprint_applications` for the target, `blueprint_apply/record.rs::applications`);
  `export_for_page` → (YAML, `omitted`), sharing `exported` with `export_unit`.
- **Preview** (`src/application/blueprint/preview.rs`): each operation also carries `group` (`unit_label`) and
  `callouts`; `callouts`/`unit_label` moved here from the review so the decision page and the department page
  share them (tool grants, public access, budgets, archive, run-as, desk/room access).
- **Page** (`src/adapters/http/pages/company_departments/blueprint.rs`): `blueprint_card` (managers only, inserted in
  `department_detail` under `section.manages`), lazy panels into `#department-blueprint-panel`:
  export (escaped `<pre>`, copy, download, `omission_words` for every `Omission` variant), import (paste, upload,
  sample select with seats), preview (groups in plan order, call-outs, not-permitted badge and count, from/to texts
  with a line break as `diff_block(line_diff)`, other changes `before → after`, principal ids as addresses,
  refusals with code and path, skipped, cost; Apply form with document, encoding, digest, fresh UUID key, previewed
  lines only when there is a digest and no refusal), history (actor, person or agent origin, op counts, time).
- **Routes** (`src/adapters/http/routes/ui_department_blueprint.rs`, merged into `ui_departments::router`):
  `GET …/blueprint/{export,download,import,history}`, `POST …/blueprint/preview` (multipart, body limit
  2×`MAX_DOCUMENT_BYTES`+16 KiB, the document refused over `MAX_DOCUMENT_BYTES` before parse) and
  `POST …/blueprint/apply` (form). Every route runs a management-checked use case; anyone else gets the stranger's
  `404`. Refusals a person can act on (`BadRequest`, `Conflict`, `Forbidden`, `UnitArchived`,
  `ResourceOutsideUnit`, `WorkflowRole`) render in the panel; others propagate.
- **Samples** (`src/application/blueprint/samples.rs`, `fixtures/goals-office.yaml`): see decisions 1 and 5.

### Verification mapping (B1)

| Criterion | Test (decisive assertion) |
| --- | --- |
| 06A.1 section for managers only | `blueprint_ui_card_and_panels_answer_managers_only`: member's department render has no `department-blueprint`; export, download, history, import, preview and apply each answer the member `404` (`denied`, name hidden); owner sees the card and both warnings; no panel content until requested |
| 06A.2 export, copy, download, omitted | same test: export panel `blueprint-export-text` with `slug: ops`; download `application/yaml` with the document; `blueprint_page_export_names_omissions`: plain-word omissions, copy button, download link |
| 06A.3 import bounded before parse; preview grouped, diffs, call-outs, not-permitted, refusals with paths | `blueprint_ui_preview_apply_stale_and_history`: an upload of `MAX_DOCUMENT_BYTES`+1 is refused with the bound (not a parse error); empty input refused; parse error keeps the draft; `blueprint_page_preview_renders_operations_marks_and_apply` (group order, call-outs, one not-permitted badge and count, `- old`/`+ new` diff, `A → B`, id shown as address); `blueprint_page_preview_lists_refusals_and_offers_no_apply` (path in `<code>`, code, truncation note, no Apply) |
| 06A.4 apply with digest and fresh key; stale re-renders with what changed; apply only without refusal | route test: CRLF-pasted document previews `update_unit`; unit renamed after preview → apply answers the stale panel (`blueprint-stale`, `Other → Operations`, new digest and key, nothing recorded); applying the fresh digest redraws `#department-section` (`HX-Retarget`, `HX-Reswap`, push URL) with the applied notice and the new name; `blueprint_page_stale_apply_rerenders_with_what_changed` (line diff of previewed vs current ops; same-ops note); fresh key per render |
| 06A.5 history | route test: history panel after apply shows `data-origin="person"` and `update_unit ×1`; `blueprint_page_history_shows_person_and_agent_origins` (agent "proposed by", person, counts, empty state). The agent origin over the database is covered by p05's `blueprint_tool_*` apply receipts writing `proposer` (the read decodes the same row) — not re-asserted through the panel |
| 06A.6 hostile text as text | `blueprint_page_hostile_document_text_is_escaped` (preview group/call-out/skipped/document/previewed, import draft and error, export, history: no `<script`/`<img`); route test: a document named `<script>…` previews escaped |
| 06A.7 two warnings | `blueprint_ui_card_and_panels_answer_managers_only` |
| 06B.1–4 samples | `blueprint_samples_plan_without_refusal_apply_and_export_as_written` (plans without refusal on a fresh company with one ready model, applies, re-plans to nothing, exports every stated value); import offers it with seats (route test) |

Not proved: browser behavior (htmx swap of the retargeted section, clipboard, file input) — no department-page
browser script exists (decision 4).

### B1 checks (2026-12-01)

- `cargo +1.95.0 fmt --all -- --check` → PASS (`logs/10B-P06-B1-fmt.txt`).
- `cargo +1.95.0 clippy --locked --offline --lib --tests` → PASS; the 10 known warnings in unchanged files only
  (`logs/10B-P06-B1-clippy.txt`).
- `cargo +1.95.0 test --locked --offline --lib -- blueprint pages::workflow_decision department_ui_ ui_department`
  → 185 passed, 0 failed, 5 ignored (the hold-gate timing tests, run alone by `scripts/blueprint-hold-budget.sh`;
  B1 does not change apply) (`logs/10B-P06-B1-focused.txt`). Covers the preview/plan JSON routes and plan tool
  after the `group`/`callouts` keys, the decision page review, samples, and the new page and route tests.
- Fixture: `DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02`, tests on
  `openbot_p10p05b2c_mac02_test`; toolchain 1.95.0; target `scratchpad/target-b3`.

## Corrections after `10B-P06-B1-R1`

- **F1 (sample deviation)**: put to the user 2026-12-01. Decision: keep the reduced sample (option 1); the two
  import aids (map unknown addresses, list empty seats) are follow-ups after plan 10. Recorded as README decision
  10 and "Follow-ups after this plan"; 06B.1 carries a note. Decisions 1 and 5 are now the user's. The import
  panel's seats text adds that a person may type their own addresses into `roles` before previewing.
- **F2 (body read before the check)**: `BlueprintUseCases::require_management` (check only). `import_panel`,
  `preview` (before `submitted` reads the multipart body) and `apply` (before the form is read: the handler takes
  the request and extracts `Form` after the check) call it first. Test: a member's oversized upload answers `404`
  (`blueprint_ui_card_and_panels_answer_managers_only`).
- **F3 (stale CSS)**: `npm run build:css`; `assets/app.css` rebuilt (adds `max-w-sm`, `whitespace-normal` from p05's
  decision page, and the R1 markup's classes). The CSS gate is now in this phase's checks; p05's escape is noted
  for p07.
- **F4 (dead daisyUI classes)**: dropped `form-control`, `label-text`, `*-bordered` from the import panel;
  `no_page_reaches_for_a_class_daisyui_5_removed` walks subdirectories (only its own file exempt) and passes.
- **S1 (optional, taken)**: a stale apply whose previewed lines exceed 64 KiB now still shows the stale banner
  (`StalePreview::Uncompared`, "too many operations to compare"); a replayed apply (same key) says "This preview
  was already applied; nothing more was changed."; the history doc comment says it lists applications with this
  unit as target. `group`/`callouts` in the JSON preview and plan tool are documented in B2.
- **Also, from `src/adapters/http/AGENTS.md`**: read-only panel controls carry `hx-sync="#department-blueprint-panel:replace"`;
  new test `blueprint_ui_foreign_unit_under_the_owners_path_is_not_found` (another company's unit under the
  owner's path: export, download, history, import, preview, apply each `404`; the foreign unit unchanged).

### R2 checks (2026-12-01), digest `9554a83e5b063e5a202eb1ea9d86d71fda41f1b9063dacf467d1c85aa5de5d5c`

- fmt check PASS (`logs/10B-P06-B1-R2-fmt.txt`); CSS gate (rebuild and compare) PASS (`logs/10B-P06-B1-R2-css.txt`);
  clippy PASS, the 10 known warnings only (`logs/10B-P06-B1-R2-clippy.txt`).
- `cargo +1.95.0 test --locked --offline --lib -- blueprint pages::workflow_decision department_ui_ ui_department
  no_page_reaches_for_a_class` → 187 passed, 0 failed, 5 ignored (hold-gate timing tests)
  (`logs/10B-P06-B1-R2-focused.txt`).

## B1 acceptance

- Accepted in phase 2026-12-01 at `9554a83e5b063e5a202eb1ea9d86d71fda41f1b9063dacf467d1c85aa5de5d5c` (root recomputed;
  evidence `logs/10B-P06-B1-R2.evidence.json` validated). B's explicit PASS `10B-P06-B1-R2` (note `-R2-N1`).
- R1 findings F1–F4 closed; R1-S1 taken except `group`/`callouts` documentation, which B2 does.
- `10B-P06-B1-R2-S1` (optional): an unreadable apply form (an over-limit body included) answers `400
  blueprint.invalid` rather than axum's `413`. Disposition: kept; the limit is still enforced, and the page never
  sends such a body. Revisit only if a client relies on `413`.
- Not verified: browser behaviour (decision 4). Carried to p07: p05's CSS escape (the gate was not in p05's checks).

## B2 implementation (06C)

- `docs/blueprints.md` (new): the two warnings; the card; the format (stated/unstated, null refused, lists per
  C004 item 1, names, removal); a field reference with one table per document object, each marked
  `<!-- blueprint-fields: … -->`, and the `omitted` kinds table (`<!-- blueprint-omissions -->`); preview (grouping,
  diffs, call-outs, marks, refusals with paths, the cost budget 384 and weights per C006); apply (digest, key,
  stale, operation refusal, time bound, one savepoint); samples (decision 10); the Agent Builder (six tools, reach,
  approval as the approver, `approvers`, the whole list disabled by one non-member, receipts, spent approval,
  library copy the only approving agent, unplaced copy, export portability, bounds; C007 items 1–14); sharing a
  document; JSON API incl. `group`/`callouts` (R1-S1) and the refusal codes (C004 item 3); deployment notes (C006
  item 12). Carried workflows per C005; binding resources/escalation not in v1 (C004 item 2).
- `src/application/blueprint/docs_fields_tests.rs`: `blueprint_docs_fields_match_the_parser_both_ways` reads each
  document type's accepted fields from serde's unknown-field refusal (every document type denies unknown fields)
  and compares them with the doc's table, both ways, for 19 tables; the doc's table markers must equal the
  checked set. `blueprint_docs_fields_list_every_omission_kind` compares the omission kinds with `Omission`'s
  variants. Mutation check (`logs/10B-P06-B2-mutation.txt`): a documented `room.colour` and a removed
  `desk.third_parties` each fail the test naming the table and field.
- `docs/departments.md`: Blueprint section; Archive and Delete link it; JSON API row. `docs/agent-authoring.md`:
  a blueprint saves and publishes agent revisions (verified: `blueprint_apply/agents.rs` `save_and_publish_on`)
  and never adds a provisioning built-in. `docs/agent-builder-context.md`: title and intro (propose, a person
  approves, live after a success receipt), six tools, a new section "Propose a department's setup as a
  blueprint"; the existing tool descriptions kept (their owner/admin rule matches
  `provisioning_runtime_tests`). Spec item 06C.4 says "four tools"; C007 item 1 supersedes it with six.
- `docs/deploy.md`: "Blueprint applies" deployment note (C006 item 12).
- Claim checks made while writing: dropped "shows in the administration history" (apply writes no administration
  event of its own); the parser's 400 carries `error` starting with the code (`app_error_impl.rs`); `archived:
  false` restores (`plan_tests.rs` RestoreUnit); the root has no own desk (`plan/channels.rs:131`).

### B2 checks (2026-12-01), digest `6edc11b477ef5d89634eba142c8d30edf82664f5923b1d24240089023463c2d4`

- fmt PASS; clippy PASS (10 known); CSS gate PASS (logs `10B-P06-B2-{fmt,clippy,css}.txt`).
- `cargo +1.95.0 test --locked --offline --lib -- blueprint_docs_fields_ blueprint_samples_ blueprint_page_
  blueprint_ui_ no_page_reaches_for_a_class` → 13 passed, 0 failed (`logs/10B-P06-B2-focused.txt`).
- `python3 scripts/check-integration-docs.py` PASS (`logs/10B-P06-B2-integration-docs.txt`).
- Link and anchor check of the five new or changed docs, 0 errors (`logs/10B-P06-B2-links.txt`, script
  `logs/10B-P06-B2-linkcheck.py`).

## Corrections after `10B-P06-B2-R1`

- **F1 (required fields called optional)**: `docs/blueprints.md` "Stated and unstated" now says fields marked
  **Required** must be stated; every table marks them. Verified against the parser source (fields with no serde
  default) by `logs/10B-P06-B2-R2-required.txt`: all 19 tables match (a desk's `slug` is parser-optional and
  documented as required in `desks` only, which plan enforces). Not added to the Rust test: serde reports only the
  first missing field, so a generic required-field probe needs a valid value per field type; the source scan is
  the retained check.
- **S1 taken**: the cost paragraph names every 20-weight kind (agent, binding, carried workflow, a department
  created with a lead); the JSON API lists `409 blueprint.unit_archived` for exporting an archived department;
  the Builder-context `blueprint.public_access` wording covers any outside access. Kept: the field test's
  hand-kept type list (its marker set equals the checked set; B confirmed all 19 types covered) and unchecked
  enum values (compared by hand in R1).

### B2-R2 checks, digest `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469`

- `blueprint_docs_fields_` 2 passed (`logs/10B-P06-B2-R2-focused.txt`); required-field scan ALL MATCH; links 0
  errors (`logs/10B-P06-B2-R2-links.txt`); integration docs PASS. Docs-only change otherwise; no Rust beyond B2-R1.

## B2 acceptance

- Accepted in phase 2026-12-01 at `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469` (root recomputed). B's PASS `10B-P06-B2-R2` (note `-R2-N1`); B2-R1-F1 closed,
  S1 taken in part (kept items optional).

## Phase p06 combined check

- `cargo +1.95.0 test --locked --offline --lib -- blueprint pages::workflow_decision department_ui_ ui_department
  no_page_reaches_for_a_class provisioning_runtime_tests builtin_agent_library` → 204 passed, 0 failed, 5 ignored
  (the hold-gate timing tests) at `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469` (`logs/10B-P06-phase-combined.txt`). With B1's and B2's fmt, clippy, CSS,
  integration-docs and link checks, which no later change affects.
- Coordination r23 rechecked: C001 r2, C004 r1, C005 r1, C006 r5 (item 12), C007 r6 (items 1–14) are covered by
  B1 (the page and its review call-outs) and B2 (the docs); C007 item 15 and C006's release figures and
  `hold_cancel_unavailable` count stay with p07.
- Carried to p07: browser check of the department page not exercised (no script); p05's CSS escape (`whitespace-normal`,
  fixed here) — add the CSS gate to p07's final gate; `agent_address_create_builder_places_the_agent_in_a_department`
  intermittency (from p05); the follow-ups in README "Follow-ups after this plan" are outside plan 10.

## Phase p06 acceptance

- Accepted in phase 2026-12-01 at `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469`: B1 (`10B-P06-B1-R2`), B2 (`10B-P06-B2-R2`), phase review `10B-P06-PH-R1`
  PASS (note `-PH-R1-N1`), all at the recomputed digest; evidence manifests validated.
- Coordination: p06 responses to 10B-C001, C004, C005, C006 (item 12) and C007 (items 1–14) set to satisfied (r24).
- Carried to p07 (with the earlier list in "Phase p06 combined check"): `10B-P06-PH-R1-S1` — one sentence that a
  desk staffed by the Builder answers `provisioning.approval_unavailable` (C007 item 11) in `docs/blueprints.md` and
  `docs/agent-builder-context.md`; `10B-P06-B1-R2-S1` (unreadable apply form answers 400 for every cause, kept);
  `10B-P06-B2-R1-S1` (the docs field test's hand-kept type list and unchecked enum values, kept).

## Status

- 2026-12-01: p06 started; records created; B1 in progress.
- 2026-12-01: B1 implemented and checked; frozen for review `10B-P06-B1-R1`.
- 2026-12-01: R1 changes requested (F1–F4, S1); corrected; frozen for recheck `10B-P06-B1-R2` at `9554a83e5b06…`.
- 2026-12-01: B1 accepted in phase at `9554a83e…`; B2 in progress.
- 2026-12-01: B2 implemented and checked; frozen for review `10B-P06-B2-R1` at `6edc11b477ef…`.
- 2026-12-01: B2-R1 changes requested (F1, S1); corrected; recheck `10B-P06-B2-R2` at `67fbae0be7cb…`.
- 2026-12-01: B2 accepted in phase; combined check passed; phase review `10B-P06-PH-R1` requested.
- 2026-12-01: p06 accepted in phase at `67fbae0be7cb…`. Next: p07.
