# Plan 10 p06 — reviewer findings

Findings are appended; originals are never edited, resolutions are appended.

## Round `10B-P06-B1-R1` (batch B1; digest `ab4604193b9eacbdf71f44a1cfea6363518347e7839b8dcdefbd8f32a44983d0`)

## 10B-P06-B1-R1-F1 — The shipped sample has neither of the two things 06B.1 names, by A's decision alone

- Kind: actionable. Severity: **low**. Inspection of `fixtures/goals-office.yaml` against 06B.1 and TASK
  decisions 1 and 5.
- Evidence: 06B.1 asks for "a standing unit holding the Builder and a planning agent, with one example goal unit
  under it whose own desk binds `goal-plan-approve-dispatch`". The fixture holds a planning agent and a goal unit
  with an unbound desk. Decision 1 (no Builder) follows from a product rule accepted in p05 and recorded in
  C007. Decision 5 (no binding) follows from 06B.2 and 06B.4 contradicting 06B.1: an unfilled role refuses the
  plan. Both are reasoned; neither was put to the user, and TASK says no gate was needed.
- Why it matters: this is shipped content, and what remains is a unit, one agent and an empty desk. The sample's
  purpose in plan 08 (a goals office that works after import) is now a list of manual steps.
- Suggested disposition: record the user's word on the reduced sample before p06 closes, with the alternative
  stated: a plan-level allowance for a paused binding whose roles are unfilled would let the sample carry the
  binding, at the cost of a p02 rule change. If the user accepts the reduction, amend 06B.1 in the plan file or
  note the deviation in README.

## 10B-P06-B1-R1-F2 — The preview and apply routes read the whole body before they know the caller manages the unit

- Kind: actionable. Severity: **low**. Inspection.
- Evidence: `preview` (`routes/ui_department_blueprint.rs:215-239`) reads every multipart field in `submitted`
  (up to `IMPORT_BODY_BYTES`, two documents and 16 KiB) before any management check; the check is the use case's,
  after the read, or `history` on the error path. `apply` takes `Form<ApplyForm>` (up to four documents and
  16 KiB) the same way. `import_panel` checks first, by calling `history`.
- Consequence: any signed-in account can make the server buffer and decode these bodies for a unit it cannot
  see, and gets `404` only afterwards. The bounds keep it small; the order is the opposite of the panels'
  stated rule ("only the unit's managers are answered").
- Suggested fix: one management check at the top of `preview` and `apply` (a use-case method that only checks,
  which `import_panel` should use too in place of reading ten applications it discards), then read the body.
  A test: a member's oversized upload answers `404`, not the bound message.

## 10B-P06-B1-R1-S1 — Smaller points (optional)

- Kind: optional.
- `group` and `callouts` are now part of every preview operation, so they are in the JSON plan route's response
  and in `plan_blueprint`'s result, which the Builder reads within `MAX_LISTING_BYTES`. The schema test passes
  in my run. B2's `docs/blueprints.md` and C007 should name the two keys, or the JSON route should not carry
  them.
- History lists applications whose target is this unit. An apply to a parent that changed this unit does not
  appear here. "The unit's applications" can be read either way; say which in the docs.
- The history read decodes up to ten summaries of up to 1 MiB each to count operations; fine at ten.
- A double submit of the apply form replays the same key and shows "Applied" again; correct, and worth knowing
  that the notice does not say "already applied".
- The stale comparison is display only and bounded at 64 KiB; a larger previewed list silently shows no diff.
  One sentence in the stale panel for that case would help.

## 10B-P06-B1-R1-F3 — `assets/app.css` is stale against its sources (reported by the author after the freeze; confirmed)

- Kind: actionable. Severity: **low**. Run by me: `node_modules/.bin/tailwindcss -i assets/app.css.in -o
  <scratch>/app-rebuilt.css --minify`, then a byte compare and a per-class check.
- Evidence: the rebuilt bundle differs from the committed one (146,793 against 146,694 bytes). Of the classes in
  the new markup, two have a rule only in the rebuilt bundle: `max-w-sm` (`company_departments/blueprint.rs`,
  the import panel) and `whitespace-normal` (`pages/workflow_decision.rs`, p05's plan call-outs). The second
  shipped in p05's accepted artifact: neither the author's checks nor my B3 reviews ran the CSS gate, and
  `scripts/check.sh` "Generated CSS is current" would fail on this tree.
- Consequence: the import panel's width limit and the wrapping of long call-out badges on the decision page do
  not apply until the bundle is rebuilt.
- Fix as proposed: `npm run build:css` and the rebuilt `assets/app.css` in the corrected artifact. Add the CSS
  gate to this phase's batch checks, and to p07's list as a p05 escape.
- Per-class check of the new markup against the rebuilt bundle (63 classes in the blueprint page, 46 in the
  decision page, 22 in its forms): every other class has a rule, except five that have none in either bundle:
  `form-control`, `label-text`, `textarea-bordered`, `select-bordered`, `file-input-bordered`. They are names
  from an earlier daisyUI and do nothing here. Other pages use the same names, so this is the repository's
  existing habit, not B1's defect; in the new markup they can simply be dropped (optional). `blueprint-callout`,
  `blueprint-group` and `blueprint-not-permitted` are test and script hooks, not styles.

## 10B-P06-B1-R1-F4 — The import panel uses class names the pages guide forbids, and the test that guards them does not look there

- Kind: actionable. Severity: **low**. Inspection. This corrects the last paragraph of `-F3`, where I called
  these names "the repository's existing habit" and optional: the pages guide says otherwise.
- Evidence: `src/adapters/http/pages/AGENTS.md` ("Don't copy `input-bordered` and friends into new markup") and
  the test `no_page_reaches_for_a_class_daisyui_5_removed` (`pages/tests.rs:293-320`) forbid `select-bordered`,
  `textarea-bordered`, `file-input-bordered` and `label-text`. `company_departments/blueprint.rs:237-249` uses
  all four (and `form-control`, which has no rule either). The test passes because it reads only the files
  directly in `pages/`, not its subdirectories.
- Suggested fix: drop the five names from the import panel. Make the test walk subdirectories; if that turns up
  older uses in other subdirectory pages, record them for p07 rather than widening this batch.

## Resolutions at `10B-P06-B1-R2` (digest `9554a83e5b063e5a202eb1ea9d86d71fda41f1b9063dacf467d1c85aa5de5d5c`)

- `10B-P06-B1-R1-F1`: **closed**. README decision 10 and the note under 06B.1 record the user's decision of
  2026-12-01 to ship the reduced sample; both import aids are listed under "Follow-ups after this plan". I can
  check the record, not the conversation with the user.
- `10B-P06-B1-R1-F2`: **closed**. `require_management` runs first in `import_panel`, `preview` and `apply`
  (`ui_department_blueprint.rs:152,225,311`). `Multipart` does not read the body when extracted, and `apply`
  reads the form from the raw request after the check; the route's `DefaultBodyLimit` still applies to it. Test:
  a member's oversized upload answers 404.
- `10B-P06-B1-R1-F3`: **closed**. I rebuilt the bundle and it is byte-identical to `assets/app.css`.
- `10B-P06-B1-R1-F4`: **closed**. No forbidden name is left under `pages/` outside `tests.rs`; the test walks
  subdirectories and passes.
- `10B-P06-B1-R1-S1`: taken in part (`StalePreview::Uncompared`, replayed-apply notice, history comment);
  `group`/`callouts` documentation is due in B2.

## 10B-P06-B1-R2-S1 — An unreadable apply form now answers 400 for every cause

- Kind: optional. Inspection, `ui_department_blueprint.rs:313-317`. A form over `APPLY_BODY_BYTES` used to be
  axum's 413 and is now `blueprint.invalid` 400, outside the panel. The page's own form cannot reach it unless
  the previewed lines are very long. No change needed for this batch.

## 10B-P06-B2-R1-F1 — The format section says fields are optional that the parser requires

- Kind: actionable. Severity: **low**. Inspection (required fields read from the document types' serde
  attributes: every field without `default`).
- Evidence: `docs/blueprints.md`, "Stated and unstated": "Every field except a department's, agent's, skill's,
  room's and schedule's identifying field is optional." The parser also requires `format_version` and `unit`
  (`Blueprint`); `provider` and `model` (`PinnedModel`); `period` and `cap_micros` (`BudgetSpec`); `connection`
  and `operation` (`McpGrant`); `agent` and `reply` (`ResponderSpec`, `document/bindings.rs:77-79`); a template
  binding's `name`; a procedure binding's `id`; a schedule's `timezone`; a carried workflow's `id`, `title` and
  `source` (`ProcedureSpec`, `bindings.rs:219-224`). The tables mark "Required" only on the slugs and on a
  schedule's `name` and `timezone`, so a reader is told a responder without `reply` or a carried workflow
  without `title` is fine; the parser refuses both.
- Why the test did not catch it: `blueprint_docs_fields_` compares field names only.
- Suggested fix: correct the sentence and mark each required field in its table. Optionally have the test
  compare required fields too: serde's refusal of `{}` names the first missing field, so the set can be read
  by filling one field at a time, or the "Required" mark can be compared with a hand list per type.

## 10B-P06-B2-R1-S1 — Optional notes

- Kind: optional. Inspection.
- The test's type list is kept by hand. I checked it against every `deny_unknown_fields` struct in
  `document/mod.rs` and `document/bindings.rs` (18) plus `EscalationPolicy`: all 19 are covered today. A new
  object type shows up only through its parent's new field; its own table would then be unchecked unless
  someone adds the marker and the list entry. Enum values (`notify`, `trigger`, `access`, `period`,
  `native_permissions`, `reply`) are not checked; I compared them by hand and they match.
- Cost paragraph: a new department created with a lead, and a template or procedure binding, also cost 20
  (`operation.rs:289-295`); the doc names "an agent, a responder, a carried workflow". A changed skill costs 3.
- JSON API: `GET /blueprint` on an archived department answers `blueprint.unit_archived` (`export.rs:48-51`),
  which the refusals paragraph does not list.
- `docs/agent-builder-context.md` says `blueprint.public_access` is refused for opening "a department" to the
  public; the rule covers any operation that opens outside access (`plan/agent_rules.rs:44-49`), which the
  blueprints doc states as a code without the wording. Either wording is acceptable.

## Resolutions at `10B-P06-B2-R2` (digest `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469`)

- `10B-P06-B2-R1-F1`: **closed**. The sentence now defers to the **Required** marks, and the 23 marks in the
  tables are exactly the fields I read as required from the document types in R1, with a desk's `slug` stated
  as required in `desks` only. The check stays a source scan, not a test; accepted, since the author's reason
  (serde names only the first missing field) holds.
- `10B-P06-B2-R1-S1`: cost paragraph, `409 blueprint.unit_archived` (a `Conflict` in `export.rs:49-51`) and the
  `blueprint.public_access` wording (matches `opens_outside_access`) corrected. The hand-kept type list and
  unchecked enum values remain, as optional.

## 10B-P06-PH-R1-S1 — Optional notes from the phase review

- Kind: optional. Inspection.
- COORDINATION 10B-C007 item 11 says a desk staffed by the Builder answers `provisioning.approval_unavailable`.
  `docs/blueprints.md` and `docs/agent-builder-context.md` give only the other cause (a listed approver who
  left). One sentence in either would cover it.
- The pinned COORDINATION still shows `p06 -> pending` on C001, C004, C005, C006 and C007; TASK records the
  dispositions. Set the responses when the phase is accepted.
- For p07's list, from the batch reviews: `10B-P06-B1-R2-S1` (an unreadable apply form answers 400 for every
  cause) and the field test's hand-kept type list (`10B-P06-B2-R1-S1`). Both optional; listing them keeps them
  from being lost.
