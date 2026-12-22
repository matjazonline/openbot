# REVIEW — company-workflow-templates, phase `cwt`

Owner: reviewer B. Workflow `implement-opus-reviewed-2_4`. Notes:
[agent-review-notes.md](agent-review-notes.md); findings:
[agent-review-findings.md](agent-review-findings.md); task: [TASK.md](TASK.md).

## Rounds

| Round | Date | Stage | Reviewer | Input identity | Outcome | Findings |
| --- | --- | --- | --- | --- | --- | --- |
| CWT-B1-G-R1 | 2026-12-21 | Batch 1 architecture gate | Opus 5.5 / xhigh (user-authorized substitution for Fable / medium) | decisions `CWT-B1-G r1` (`logs/CWT-B1-G-r1-decisions.md`, sha256 f5af78c4…057eb7); HEAD `a87acfa4`; digest `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15`; coordination r1 (`logs/CWT-B1-G-r1-coordination-r1.md`), no notices | **Changes required** | F1–F5 actionable, F6 optional |
| CWT-B1-G-R2 | 2026-12-21 | Batch 1 architecture gate, correction recheck by finding ID | Opus 5.5 / xhigh (user-authorized substitution) | decisions `CWT-B1-G r2` (`logs/CWT-B1-G-r2-decisions.md`, sha256 5573d284…eb58); HEAD `a87acfa4`; digest `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15` (unchanged); coordination r1, no notices | **Changes required (narrow)** | F1–F3 residuals open (low); F4, F5 fixed; F6 closed |
| CWT-B1-G-R3 | 2026-12-21 | Batch 1 architecture gate, correction recheck by finding ID | Opus 5.5 / xhigh (user-authorized substitution) | decisions `CWT-B1-G r3` (`logs/CWT-B1-G-r3-decisions.md`, sha256 adf65e95…5809); HEAD `a87acfa4`; digest `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15` (unchanged); coordination r1, no notices | **PASS** | F1–F3 closed; none open |
| CWT-B1-R1 | 2026-12-21 | Batch 1 batch review | Opus 5.5 / xhigh (user-authorized substitution) | HEAD `a87acfa4` + uncommitted batch delta; digest `18adefbc34bdd3630322d1bb56699a373cb511b36f1c34da49dadf39387120f7`; gate `CWT-B1-G r3`; author manifest `logs/CWT-B1-R1.evidence.json`; reviewer reruns `logs/CWT-B1-R1-reviewer-*.txt`; coordination r1, no notices | **Changes required (records only)** | F7 actionable (low); F8 optional (low) |
| CWT-B1-R2 | 2026-12-21 | Batch 1 correction recheck (F7, F8, copy path) | Opus 5.5 / xhigh (user-authorized substitution) | HEAD `a87acfa4` + batch delta; digest `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f`; author manifest `logs/CWT-B1-R2.evidence.json`; reviewer `logs/CWT-B1-R2-reviewer-*.txt`; coordination r1, no notices | **PASS** | F7 closed; F8 adopted, closed |
| CWT-B2-R1 | 2026-12-21 | Batch 2 (JSON API) batch review | Opus 5.5 / xhigh (user-authorized substitution) | HEAD `a87acfa4` + uncommitted batches 1–2; digest `7c4dc9898a40cc853b7cb199d7a27bb823f4b0cd82aaa0a2dfcf775b958daf06`; no gate (route patterns); author manifest `logs/CWT-B2-R1.evidence.json` (validated); reviewer `logs/CWT-B2-R1-reviewer-*.txt`; coordination r1, no notices | **Changes required (test only)** | CWT-B2-F1 actionable (low); CWT-B2-F2 optional (low) |
| CWT-B2-R2 | 2026-12-21 | Batch 2 correction recheck (CWT-B2-F1, F2) | Opus 5.5 / xhigh (user-authorized substitution) | HEAD `a87acfa4` + batches 1–2; digest `6b219e7d033450c6e031d9458d72c17f189dfe96bf3403a3eac64be5af019706`; author manifest `logs/CWT-B2-R2.evidence.json` (validated); reviewer `logs/CWT-B2-R2-reviewer-*.txt`; coordination r1, no notices | **PASS** | CWT-B2-F1 closed; CWT-B2-F2 declined with reason, closed |
| CWT-B3-R1 | 2026-12-21 | Batch 3 (UI) batch review | Opus 5.5 / xhigh (user-authorized substitution) | HEAD `a87acfa4` + uncommitted batches 1–3; digest `ab05bb8e2c8e79bcf6d839473b23e795618a3f29d46ed18503ef67b92e5e8f18`; no gate; author manifest `logs/CWT-B3-R1.evidence.json` (validated); reviewer `logs/CWT-B3-R1-reviewer-*.txt`; coordination r1, no notices | **Changes required (test only)** | CWT-B3-F1 actionable (low); CWT-B3-F2 optional (low) |
| CWT-B3-R2 | 2026-12-21 | Batch 3 correction recheck (CWT-B3-F1, F2) | Opus 5.5 / xhigh (user-authorized substitution) | HEAD `a87acfa4` + batches 1–3; digest `11a2f6c32e2af6c8f62238b37113a26c28fee0b9c074a358668d5d6e9d4b94d6`; author manifest `logs/CWT-B3-R2.evidence.json` (validated); reviewer `logs/CWT-B3-R2-reviewer-*.txt`; coordination r1, no notices | **PASS** | CWT-B3-F1 closed; CWT-B3-F2 adopted, closed |
| CWT-B4-R1 | 2026-12-21 | Batch 4 (docs, e2e replay) batch review | `reviewer-cwt` (Opus 5.5 High → switched mid-turn to Gemini 4 Neon High) | HEAD `a87acfa4` + uncommitted batches 1–4; digest `2ac2916f4252f0ef843d35c88b5d18ff561d2af69c81f58d79ad0bd82063d7a2`; no gate; author manifest `logs/CWT-B4-R1.evidence.json` (validated); reviewer `logs/CWT-B4-R1-reviewer-*.txt`; coordination r2, no notices | **Changes required (doc only)** | CWT-B4-F1 actionable (low); CWT-B4-F2 optional (low) |
| CWT-B4-R2 | 2026-12-21 | Batch 4 correction recheck (CWT-B4-F1, F2) | `reviewer-cwt` (Gemini 4 Neon High) | HEAD `a87acfa4` + batches 1–4; digest `f467a722b04826c0a2895fcbba0cc4a05323c5f9ad558bc8d2864bcbae7c9a13`; author manifest `logs/CWT-B4-R2.evidence.json` (validated); reviewer `logs/CWT-B4-R2-reviewer-*.txt` + R1 executable reruns; coordination r2, no notices | **PASS** | CWT-B4-F1 closed; CWT-B4-F2 adopted, closed |
| CWT-FINAL-R1 | 2026-12-22 | Final integration / post-final-gate delta review | `reviewer-cwt` (Gemini 4 Neon High) | HEAD `a87acfa4` + final-gate fixes + README implementation record; digest `6df015a47903838cc9875fa5306dcea7a6e673d00215fa78af860a643976fedc`; author manifest `logs/CWT-FINAL-R1.evidence.json` (validated); reviewer `logs/CWT-FINAL-R1-reviewer-*.txt`; coordination r2, no notices | **PASS** | none |

## Findings as of CWT-B1-G-R1 (original classification)

| ID | Severity | Kind | Summary |
| --- | --- | --- | --- |
| [CWT-B1-F1](agent-review-findings.md#cwt-b1-f1--managementtargetroot-admits-root-unit-leads-g2s-root--owners-and-admins-is-false) | high | actionable | `ManagementTarget::Root` admits root-unit leads/deciding sponsors; G2's "Root = owners and admins" is false and the plan's owner/admin rule and UI copy would not be enforced |
| [CWT-B1-F2](agent-review-findings.md#cwt-b1-f2--copy-replay-exactly-as-copy_template_draft-misses-a-retry-after-the-template-is-deleted) | medium | actionable | Route-level copy replay only on `Conflict`; a retry after the template is deleted gets 404 although the keyed draft exists (D6) |
| [CWT-B1-F3](agent-review-findings.md#cwt-b1-f3--competing-claimant-and-revoke-tests-do-not-force-an-interleaving-ac114s-eitheror-assertion-cannot-fail) | medium | actionable | AC1.9/AC1.12–14 do not force the overlap (use `competing_writes`/`WriteBarrier`); AC1.14's either/or cannot fail |
| [CWT-B1-F4](agent-review-findings.md#cwt-b1-f4--verification-mapping-omits-parts-of-d5-d9-and-d10-that-the-inventories-claim-are-proved) | low | actionable | Missing rows: company copy's binding export form, edit/archive/publish carry, provenance after delete, `list` in AC1.2, conditional SQLx gate |
| [CWT-B1-F5](agent-review-findings.md#cwt-b1-f5--templates-outlive-the-rows-they-name-g1s-rationale-is-wrong-and-the-summarys-source-workflow-has-no-stated-source) | low | actionable | Users and (agent-owned) source versions can be deleted; G1's rationale is wrong and the summary's "source workflow" has no stated source or absence handling |
| [CWT-B1-F6](agent-review-findings.md#cwt-b1-f6--optional-hard-delete-frees-the-keyed-id-create-retry-resurrects-copy-check-is-aba-prone) | low | optional | Hard delete frees the keyed id: create retry resurrects; copy's revision-only check is ABA-prone |

No PASS is given for `CWT-B1-G r1`. Dependent edits must wait for a revised decision set and
B's explicit pass on it.

## Finding status after CWT-B1-G-R2

| ID | Status | Severity now | What remains |
| --- | --- | --- | --- |
| CWT-B1-F1 | open (residual) | low, actionable | G3 preamble, G3 create/update/delete rows and the Trust risk prompt still state the commit-time check as `Root`/`authorize_target_on`; align with G2 r2 (`authorize_company_admin`) |
| CWT-B1-F2 | open (residual) | low, actionable | no AC row (or disposition) for the concurrent double-submit of one copy key (insert Conflict → re-check branch) |
| CWT-B1-F3 | open (residual) | low, actionable | AC1.9 drops delete without a disposition |
| CWT-B1-F4 | fixed (decision level) | — | execution in the batch review |
| CWT-B1-F5 | fixed (decision level) | — | — |
| CWT-B1-F6 | closed (adopted for copies; create-after-delete accepted with reason) | — | — |

No PASS for `CWT-B1-G r2`. An r3 limited to the three residual edits can be rechecked by
finding ID.

## Finding status after CWT-B1-G-R3

| ID | Status |
| --- | --- |
| CWT-B1-F1 | closed (R3) |
| CWT-B1-F2 | closed (R3) |
| CWT-B1-F3 | closed (R3) |
| CWT-B1-F4 | fixed at decision level (R2); execution checked in the batch review |
| CWT-B1-F5 | fixed at decision level (R2) |
| CWT-B1-F6 | closed (R2) |

**PASS for decision revision `CWT-B1-G r3`** (round CWT-B1-G-R3), against HEAD `a87acfa4`,
digest `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15`. It accepts the
decisions and the verification plan AC1.1–AC1.22, not their execution. Dependent batch-1 edits may
proceed; a change to a gated decision reopens the gate.

## Batch 1 review CWT-B1-R1 findings

| ID | Severity | Kind | Summary |
| --- | --- | --- | --- |
| CWT-B1-F7 | low | actionable (records) | Manifest's main AC log (13:09:51) predates the 13:10:44–47 edits to production and test files; add evidence from the frozen tree (reviewer rerun `logs/CWT-B1-R1-reviewer-company-templates.txt` passes 19/19) |
| CWT-B1-F8 | low | optional | Copy does not retry the replay when its insert finds the template deleted (concurrent submits + delete) |

No code defect against D1–D10 or gate r3. No PASS for digest `18adefbc…20f7` until F7's
evidence record is corrected; the recheck needs no new code review.

## Batch 1 status after CWT-B1-R2

| ID | Status |
| --- | --- |
| CWT-B1-F7 | closed (R2): fresh AC evidence on the final tree |
| CWT-B1-F8 | closed (R2): adopted, new test |

**PASS for batch 1, digest `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f`**
(round CWT-B1-R2). Evidence relied on: reviewer reruns `logs/CWT-B1-R2-reviewer-company-templates.txt`
(22/22), `logs/CWT-B1-R2-reviewer-fmt-check.txt`, `logs/CWT-B1-R1-reviewer-schema-wide.txt`
(18/18, unaffected by the delta); author `logs/B1-R2-author-company-templates.txt` (20/20),
`logs/B1-R2-gate-check.txt`, regression logs g1–g4, `source_modules` and fresh-migrate logs
(inspected). SQLx metadata gate not exercised (no `query!` macro). No open findings.

## Batch 2 review CWT-B2-R1 findings

Details in [agent-review-findings.md](agent-review-findings.md); round entry in
[agent-review-notes.md](agent-review-notes.md) (`CWT-B2-R1`).

| ID | Severity | Class | One line |
| --- | --- | --- | --- |
| CWT-B2-F1 | low | actionable (test) | The update route's foreign-tenant probe also sends a foreign `version_id`, so its 404 comes from the version lookup and the foreign template id on the update path is never exercised; probe it with `version_id: null` |
| CWT-B2-F2 | low | optional | Definition summary emits `company_template: {template_id, revision}`; plan text says `{id, revision}` — keep (consistent with the routes) and record, or rename |

Production code: no defect found. Route set, bodies, statuses, key domains, list/read fields,
authorization through the service and the 2 MiB body limit match the plan's batch 2 table and D6.

## Batch 2 status after CWT-B2-R2

| ID | Status |
| --- | --- |
| CWT-B2-F1 | closed (R2): update probe sends `version_id: null`; its 404 can only come from the company-scoped template lookup |
| CWT-B2-F2 | closed (R2): declined with reason (`template_id` kept; batch 4 docs name it) |

**PASS** for batch 2 at digest `6b219e7d033450c6e031d9458d72c17f189dfe96bf3403a3eac64be5af019706`
(round CWT-B2-R2). Evidence relied on: reviewer reruns `logs/CWT-B2-R2-reviewer-routes-tenancy.txt`
(6/6), `logs/CWT-B2-R2-reviewer-fmt-check.txt` (exit 0), and for the unchanged production code
`logs/CWT-B2-R1-reviewer-workflow-routes.txt` (53 passed) and
`logs/CWT-B2-R1-reviewer-transport-boundary.txt`; author `logs/B2-R2-author-routes.txt` (7/7),
`logs/B2-R2-gate-check.txt`, earlier UI regression logs g2–g4 (UI untouched). No open findings.

## Batch 3 review CWT-B3-R1 findings

Details in [agent-review-findings.md](agent-review-findings.md); round entry in
[agent-review-notes.md](agent-review-notes.md) (`CWT-B3-R1`).

| ID | Severity | Class | One line |
| --- | --- | --- | --- |
| CWT-B3-F1 | low | actionable (test) | None of the five new workspace routes (update, delete, copy, save incl. replace target, form GET) is probed with another tenant's template or version id, as `src/adapters/http/AGENTS.md` requires; extend `an_admin_of_another_company_reaches_no_write_or_version_of_this_one` |
| CWT-B3-F2 | low | optional | The hostile-markup test leaves the new "saved from <version title>" and description sinks untested (they are escaped, checked by reading the code) |

Production code: no defect found. The copy text, controls and header match the plan's batch 3. The owner/admin hints and `ManageTemplates` agree, and forged lead requests are refused before any read. All new interpolations are escaped. The batch 1 `saved_from` change keeps D2/D3 and the JSON contract.

## Batch 3 status after CWT-B3-R2

| ID | Status |
| --- | --- |
| CWT-B3-F1 | closed (R2): `company_templates_ui_foreign_ids_reach_nothing` probes each new route with one foreign id under the other company's owner |
| CWT-B3-F2 | closed (R2): adopted; hostile source title and description asserted escaped in every new sink |

**PASS** for batch 3 at digest `11a2f6c32e2af6c8f62238b37113a26c28fee0b9c074a358668d5d6e9d4b94d6`
(round CWT-B3-R2).

Evidence relied on:
- Reviewer reruns: `logs/CWT-B3-R2-reviewer-ui-company-templates.txt` (11/11, company-template UI
  and access tests), `logs/CWT-B3-R2-reviewer-fmt-check.txt` (exit 0).
- Production code unchanged since R1, so its reruns still apply:
  `logs/CWT-B3-R1-reviewer-workflow-ui-routes-pages.txt` (431 passed) and
  `logs/CWT-B3-R1-reviewer-transport-boundary.txt`.
- Author `logs/B3-R2-author-run1.txt` (31/31) and `logs/B3-R2-gate-check.txt`.

Not exercised: a browser run of the htmx swaps (batch 4). No open findings.

## Batch 4 review CWT-B4-R1 findings

Details in [agent-review-findings.md](agent-review-findings.md); round entry in
[agent-review-notes.md](agent-review-notes.md) (`CWT-B4-R1`).

| ID | Severity | Class | One line |
| --- | --- | --- | --- |
| [CWT-B4-F1](agent-review-findings.md#cwt-b4-f1--batch-4-docsworkflow-operationsmd-overstates-who-can-copy-company-templates) | low | actionable (doc) | `docs/workflow-operations.md` states "Anyone who may list or create workflows in the company (owners, admins, and unit managers) can view and copy company templates", conflating `ListManaged` (`AnyUnit`, view) with `CopyTemplate` (`DefinitionCreation`, copy — requires a default unit, so a multi-unit head can view but cannot copy) |
| [CWT-B4-F2](agent-review-findings.md#cwt-b4-f2--optional-batch-4-e2e-test-comments-say-finish-and-reply-for-a-workflow-with-no-reply-step) | low | optional | Doc comments in `company_template_e2e_tests.rs` (lines 11, 494) say "finish and reply" / "finishes and replies", whereas `answering_source` ends after `agent.run` with no `message.reply` step (matches plan's "see the run finish") |

All other Batch 4 docs (`docs/workflow-language-v1.md`, `docs/agent-builder-context.md`,
`docs/blueprints.md`) and both end-to-end replay tests (UI and JSON API through production
handlers, `ThreadUseCases` email ingress, and `WorkflowEngine`) match the plan and enforced code.
No PASS for digest `2ac2916f…3d7a2` until CWT-B4-F1 is corrected; recheck by finding ID only.

## Batch 4 status after CWT-B4-R2

| ID | Status |
| --- | --- |
| CWT-B4-F1 | closed (R2): `docs/workflow-operations.md` now separates `ListManaged` (any unit manager, view) from `CopyTemplate` (owners, admins, and managers of their default unit, copy) |
| CWT-B4-F2 | closed (R2): adopted; both e2e test doc comments (`lines 11, 447`) trimmed to match `answering_source` |

**PASS** for batch 4 at digest `f467a722b04826c0a2895fcbba0cc4a05323c5f9ad558bc8d2864bcbae7c9a13`
(round CWT-B4-R2).

Evidence relied on:
- Reviewer reruns (R2): `logs/CWT-B4-R2-reviewer-fmt-check.txt` (exit 0),
  `logs/CWT-B4-R2-reviewer-diff-check.txt` (exit 0).
- Executable code unchanged since R1 (only `docs/workflow-operations.md` and two comment lines in
  `company_template_e2e_tests.rs` changed), so R1 reviewer reruns apply:
  `logs/CWT-B4-R1-reviewer-e2e-and-cwt.txt` (34/34 passed),
  `logs/CWT-B4-R1-reviewer-transport-boundary.txt` (exit 0),
  `logs/CWT-B4-R1-reviewer-source-modules.txt` (8/8 passed).
- Author `logs/B4-R2-gate-fmt.txt`, `logs/B4-R2-gate-diff-check.txt`, `logs/B4-R2-gate-check.txt`
  (all postdating the 22:17:22 edits), plus R1 test logs (`B4-author-e2e-run4.txt`,
  `B4-author-all-cwt-run4.txt`).

Not exercised: `scripts/check.sh` (scheduled to run once after Batch 4 acceptance, per plan README)
and live browser htmx swaps. No open findings.

## Final integration / post-final-gate status (`CWT-FINAL-R1`)

**PASS** for final integration delta at digest
`6df015a47903838cc9875fa5306dcea7a6e673d00215fa78af860a643976fedc` (round `CWT-FINAL-R1`).

Delta verified (only 3 files changed since accepted Batch 4 digest `f467a722…9a13`):
1. `src/application/workflow/templates/company.rs`: `#[allow(clippy::manual_non_exhaustive)]`
   on the 4 module-sealed `PreparedTemplate*` structs (`_prepared: ()`), fixing the 4 Clippy
   `-D warnings` errors without altering runtime behavior or module sealing.
2. `assets/app.css`: rebuilt via `npm run build:css` to match `assets/app.css.in`.
3. `plan/company-workflow-templates/README.md`: updated Status and added `## Implementation record`
   with every Batch 1 `template_origin` reader decision and every `./scripts/check.sh` gate
   outcome accurately matching `logs/B4-final-check-sh-run2.txt` and `logs/B4-post-final-*.txt`,
   explicitly noting machine-limited/unrelated failures without claiming full local CI verification.

Evidence relied on:
- Reviewer reruns: `logs/CWT-FINAL-R1-reviewer-css.txt` (`tailwindcss` + `cmp -s`, exit 0),
  `logs/CWT-FINAL-R1-reviewer-clippy.txt` (`cargo clippy --locked --offline --all-targets -- -D warnings`,
  exit 0), `logs/CWT-FINAL-R1-reviewer-fmt.txt` (exit 0), `logs/CWT-FINAL-R1-reviewer-diff.txt`
  (exit 0), `logs/CWT-FINAL-R1-reviewer-evidence-all.txt` (`scripts/check-workflow-evidence.py` on
  all 9 `CWT-*.evidence.json`, exit 0).
- Author retained logs: `logs/B4-final-check-sh-run2.txt` (inspected summary and failure excerpts;
  `Stack budget` PASS 6,258/6,258 at 2 MiB, `Lease budget` PASS, `Blueprint hold budget` PASS,
  `Migrations` PASS, `SQLx metadata` PASS), `logs/B4-post-final-{css,clippy,fmt,diff-check,check,cwt-tests}.txt`
  (all postdating the 00:47:52–53 code/CSS edits; 33/33 CWT + CSRF tests PASS).

Not exercised / machine-limited locally (recorded accurately in `README.md`): Linux
network-isolation scope (macOS host), Playwright browser gates (Chromium headless shell absent),
Docker image builds (Docker daemon not running), Python 3.11+ `tomllib` service gates (system
Python 3.9), `pg_stat_statements` prerequisites, Node `v24.21.0` exact-version plugin check
(host `v24.22.3`), `DOOP_TEST_UI_CHROME`, and pre-existing archived `11-access-rules` manifest
mismatch. No open findings.
