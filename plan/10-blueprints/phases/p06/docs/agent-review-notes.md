# Plan 10 p06 — reviewer notes

## `10B-P06-B1-R1-N1` — batch review, B1 (06A + 06B) (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium requested, not controllable).
- Artifact: base `964626c3`, digest `ab4604193b9eacbdf71f44a1cfea6363518347e7839b8dcdefbd8f32a44983d0`
  (recomputed at start and at return). Inputs: [logs/10B-P06-B1-R1-inputs.sha256](logs/10B-P06-B1-R1-inputs.sha256), 4 OK.
- Requirements read: `06-ui-samples-and-docs.md` batches 06A and 06B; TASK decisions 1 to 8, implementation,
  mapping and checks.
- Code read: `routes/ui_department_blueprint.rs` in full; in `pages/company_departments/blueprint.rs` the apply
  form, the history panel and every `escape_html_*` site by listing (38 sites; no document-derived value found
  outside one); `preview.rs` `view` (the `group` and `callouts` insertion); the review's use of
  `preview::callouts` and `unit_label` (still none for a not-permitted operation); `blueprint/mod.rs`
  `export_for_page`, `exported`, `history`; `blueprint_apply/record.rs` `applications`; the sample fixture.
- Checked as asked: every panel route ends in a management-checked use case (export, download, history, preview,
  apply) or calls `history` first (import, and preview's refused-before-parse path), and a stranger's `NotFound`
  is not in `shown`, so it stays `404`; the document is bounded at `MAX_DOCUMENT_BYTES` before parse, after the
  body limit; the apply form escapes the document and the previewed lines as text and the digest as an
  attribute, with a fresh UUID key per render; stale re-renders through `preview_panel` with a new digest and
  key; success sets `HX-Retarget` and `HX-Reswap` on the existing `saved` response.
- Run by me, shared target, 4 threads: 13 passed
  ([logs/10B-P06-B1-R1-reviewer-focused.txt](logs/10B-P06-B1-R1-reviewer-focused.txt)): `blueprint_ui_`,
  `blueprint_page_`, `blueprint_samples_`, `blueprint_tool_results…`, `blueprint_review_`.
- Not done: the rest of the page file (export, import and preview renderers read only through their escape
  sites and tests); `company_departments.rs` and `ui_departments.rs` changes (`Workspace.blueprints`, the
  router merge, the card's placement under `section.manages`); `samples.rs`; the test files' bodies;
  `callouts` and `unit_label` bodies after the move; browser behaviour (not exercised by anyone, TASK decision
  4); fmt, clippy and the 185-test focused run (author's logs); the evidence manifest's contents.

### Outcome

**Changes requested**, two low actionable findings: `10B-P06-B1-R1-F1` (the reduced sample needs the user's
word), `10B-P06-B1-R1-F2` (management check before reading the body). Optional: `10B-P06-B1-R1-S1`. Coverage is
partial as listed. Freshness at return: digest, HEAD and inputs unchanged.
- Addendum to `10B-P06-B1-R1-N1` (artifact unchanged): `10B-P06-B1-R1-F3` logged at the author's report and
  confirmed by a rebuild into my scratch directory (no project file written) and a per-class check of
  `company_departments/blueprint.rs`, `workflow_decision.rs` and `workflow_decision/forms.rs` against both
  bundles. Outcome unchanged: changes requested, now three low findings. Digest and inputs rechecked.
- Second addendum: `10B-P06-B1-R1-F4` logged (forbidden daisyUI 4 names in the import panel; the guard test is
  not recursive). It corrects `-F3`'s last paragraph. Four low findings in all.

## 10B-P06-B1-R2-N1 — Recheck of B1 corrections (2026-12-01)

- Digest `9554a83e5b063e5a202eb1ea9d86d71fda41f1b9063dacf467d1c85aa5de5d5c`, HEAD `964626c3`, five pinned inputs OK.
- Read: `ui_department_blueprint.rs` in full, `require_management` in `application/blueprint/mod.rs`, the
  `StalePreview` and `hx-sync` sites in `company_departments/blueprint.rs`, the guard test, the member-oversized
  and foreign-unit tests, README decision 10 and follow-ups, the 06B.1 note.
- Ran: CSS rebuild and `cmp` (same); 86 tests, all passed, including the five `blueprint_ui_`/`blueprint_page_`
  families and the guard test (`logs/10B-P06-B1-R2-reviewer-focused.txt`; the `stale` filter also matched
  unrelated tests). Load average was about 19 at the start; nothing timing-sensitive was run.
- Not covered: fmt, clippy and the 187-test run (author's logs only); browser behaviour of `hx-sync` and the
  retarget; the rest of the page renderer; `samples.rs`.
- Outcome: **PASS**. F1 to F4 closed; one optional note `10B-P06-B1-R2-S1`.
- Model as run: Fable 5.2 (`claude-fable-5-2`), low reasoning effort.

## 10B-P06-B2-R1-N1 — Batch B2 (06C documentation), 2026-12-01

- Digest `6edc11b477ef5d89634eba142c8d30edf82664f5923b1d24240089023463c2d4`, HEAD `964626c3`, five pinned inputs OK.
- Requirements read: 06C items 1 to 5 and focused checks; TASK "B2 implementation" as a claim.
- Read in full: `docs/blueprints.md`, `docs_fields_tests.rs`; the diffs of `docs/departments.md`,
  `docs/agent-authoring.md`, `docs/deploy.md`, `docs/agent-builder-context.md`.
- Field test method: sound for names. Derived `Deserialize` with `deny_unknown_fields` lists every accepted
  field; `ToolGrant` goes through `RawGrant`, which the refusal reflects; the keyword-or-object types
  (`escalation`, `model`) are checked through their inner structs. All 19 object types are in the list. Limits
  are in `-S1`; the one real miss is `-F1`.
- Claims compared with code and found to match: refusal code list against `RefusalCode` (17 codes) and the
  apply route's statuses and bodies; parser bounds (256 KiB via `MAX_SOURCE_BYTES` as accepted earlier, 48, 32,
  64, 64, 64, 64); cost 384 and weights 20/12/3/1 with the archive surcharge 3; enum values; plan response
  fields; YAML by `Accept` and `Content-Type`; `ManagementRole` (owner, admin, lead, deciding sponsor); the
  63 KiB read bound and `too_large` children; `blueprint.hold_cancel_unavailable` logged in `hold.rs`; the CI
  step name; linked paths exist.
- Ran: `blueprint_docs_fields_` 2 passed (`logs/10B-P06-B2-R1-reviewer-focused.txt`);
  `python3 scripts/check-integration-docs.py` PASS. Link check, fmt, clippy, CSS: author's logs only.
- Not covered: the Builder's 64 KiB document bound and approver semantics were not re-read in code this round
  (accepted in p05 reviews); "runs already admitted keep theirs" in `agent-authoring.md`; the session-pooler
  claim in `deploy.md` beyond the log event; the pre-existing three-tool descriptions; no browser check.
- Outcome: **changes requested** (one low finding). Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.

## 10B-P06-B2-R2-N1 — Recheck of B2 corrections (2026-12-01)

- Digest `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469`, HEAD `964626c3`, five pinned inputs OK.
- Compared every **Required** mark in `docs/blueprints.md` with my R1 list of fields without a serde default;
  read the changed cost, JSON API and Builder-context passages against `operation.rs`, `export.rs` and
  `plan/agent_rules.rs`. Ran `blueprint_docs_fields_`: 2 passed (`logs/10B-P06-B2-R2-reviewer-focused.txt`).
- Not covered: the author's required-field scan script itself, the link check and integration-docs check
  (author's logs only this round).
- Outcome: **PASS**. No new findings. Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.

## 10B-P06-PH-R1-N1 — Phase review of p06 (2026-12-01)

- Digest `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469`, HEAD `964626c3`, five pinned inputs OK.
- Scope: what B1 and B2 affect together. Compared the docs' description of the card with the page as built:
  Copy and Download YAML on export, paste or upload up to 256 KiB with JSON chosen by a leading `{`, samples,
  the stale re-render, the last ten in History (`record.rs` `LIMIT $3`, not traced to the constant), managers
  only with the stranger's 404. Read COORDINATION 10B-C007 items 1 to 15 against both docs; item 15 is
  described consistently (plan accepts, apply refuses) and is left to p07, as are C006's release figures and
  warning count. The Builder's shipped prompt (`builtin_agent_library.rs`) already names the blueprint tools.
- Combined check: author's log, 204 passed, 0 failed, 5 ignored. Not rerun by me this round.
- Not covered: no browser check (TASK marks it not exercised, carried to p07); C001, C004 and C005 were
  checked through the B2 doc review, not item by item again.
- Outcome: **PASS**. Optional `10B-P06-PH-R1-S1`. Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.
