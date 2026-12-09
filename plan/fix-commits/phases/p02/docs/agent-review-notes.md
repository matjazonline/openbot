# p02 reviewer notes (B)

## FC-P02-G1 — architecture gate, D1–D4 r1

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; stage architecture gate (batches B1/B2 of p02); reviewer Fable 5.2 / medium; phase
  `p02`; worktree `/Users/mac02/dev/openbot`, branch `main`, HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` with the uncommitted p01 work as the starting tree; no
  p02 artifact. Decisions D1–D4 r1, TASK.md span sha256
  `f580126d83c0d3ca8efbe3687ffeac7c06d43dae938128620c9e040ca0756263`. Coordination
  `/Users/mac02/dev/openbot/plan/fix-commits/COORDINATION.md` revision 4 (FC-I1..FC-I5 apply;
  FC-I2 keeps #7 as a plan); freshness re-checked before returning.
- **Coverage and evidence (inspection only; nothing executed; reviewer DB
  `openbot_fc_p02_review` unused; no manifest):**
  - Requirements: `plan/fix-commits/02-4db92462-saas-integration-catalog.md` #2, #3, #4, #8 read
    in full; the other findings by title only; routine decisions read for context.
  - D1: `workflow/actions/dispatch.rs::result_schema`; `registry/actions.rs` http and tool
    contracts; `persistence/workflow/http_runtime.rs` (step and tool requests, target choice);
    `persistence/workflow/http.rs` (`policy_on`, `http_target`); `workflow/http.rs`
    (generated operation snapshot); `agent_contract.rs::agent_action_target`; callers of
    `validate_action_result`; shipped schemas in `docs/` and `samples/` (the Gmail HTTP operation
    uses `output_schema: true`). → F1.
  - D2: all users of `decode_in_app_card`, `action_url` and the two card producers; renderer
    construction sites (`infra/setup/mail.rs:13-14` in production, tests elsewhere). The facts
    hold; the mailbox is the only body-to-card reader. No defect found.
  - D3: `connect.rs::begin_connect` (the equality check is as described); `execute.rs` rule
    evaluation; `manifests/mod.rs::with_capability_subset`; `oauth_engine.rs` requested scopes,
    `validate_use`, identity/authorization key; `integration_accounts` and grant keys;
    `destinations.rs` rule matching (percent-encoded and dot segments are already refused, so a
    one-segment wildcard is sound); GitHub and Linear manifests. → F2.
  - D4: decision text against finding #8 only; the route and persistence code were not opened.
    No defect found by reading.
  - Not examined: the consent page and catalog listing code, the other six manifests, routine
    decisions' code.
- **Outcome:** CHANGES REQUIRED for D1 r1 and D3 r1 (FC-P02-F1 high, FC-P02-F2 medium-high).
  D2 r1 and D4 r1 have no actionable finding; optional items in FC-P02-S1. Since the four are one
  revision, the gate as a whole is not passed.
- **Process and instruction feedback:** four decisions across two batches in one gate was
  reviewable but uneven: D1 and D3 got the code reading, D4 the least. The decision records list
  "facts" with file references, which made them checkable; both findings come from a fact that
  was true but incomplete (one more target variant; one more storage key). Candidates are noted
  under the findings; no instruction change proposed from one gate.

## FC-P02-G2 — architecture gate recheck (D1 r2, D2 r1, D3 r2, D4 r1)

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; stage architecture gate recheck (correction of `FC-P02-G1`); reviewer Fable 5.2 /
  medium; phase `p02`; worktree `/Users/mac02/dev/openbot`, branch `main`, HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus working tree (p01 work and the routine #1/#5
  changes written ahead of the gate, not reviewed here). Decision revision: r1 section (sha256
  `2627c41b089217e25ebd78ad77f3578e943ae8a27fc43ddabaa65d54719fe3d4` for "## Gated decisions (r1"
  up to the r2 heading) as amended by the r2 section (sha256
  `e91c78a18caf2e8420c413df3fef26278d24be587b342943ef3f1568804f41be`). The r1 hash differs from
  the one pinned in FC-P02-G1 (`f580126d…`) only because that span then ran to
  "## Routine decisions" and the r2 section now sits in between; I did not diff the r1 text
  itself. Coordination revision 4, unchanged; re-checked before returning.
- **Coverage and evidence (inspection only; nothing executed):** D1 r2 — searched every
  construction of `HttpOperation` and every insert into `workflow_http_operations`; read the JSON
  API `register` handler and the gateway site; confirmed Blueprint reaches the generated path
  (`blueprint/document/mod.rs` uses `GeneratedConnectionOperation`) by file search only. → F3.
  D3 r2 — re-read the scope and key derivation read in G1 against the new rules; checked the
  HubSpot manifest for bundles; the claim about GitHub merging scopes was not verified against
  the provider. → F4. D2 and D4 notes read; no change to their decisions.
- **Outcome:** CHANGES REQUIRED. FC-P02-F2 fixed at decision level; FC-P02-F1's original gap is
  closed but its replacement premise fails (FC-P02-F3, medium); FC-P02-F4 (low) on D3 r2.
  D2 r1 and D4 r1: no actionable finding.
- **Process and instruction feedback:** the coordinator's explicit "please verify there is no
  other construction site" turned the recheck into a targeted search and is worth keeping as
  practice. r2 again amends r1 in a separate section; a consolidated text would be easier to pin.

## FC-P02-G3 — architecture gate recheck (D1 r3, D2 r1, D3 r3, D4 r1)

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; stage architecture gate recheck (correction of `FC-P02-G2`); reviewer Fable 5.2 /
  medium; phase `p02`; worktree `/Users/mac02/dev/openbot`, branch `main`, HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus working tree. Decision revision = r1 section as
  amended by the r2 section (sha256 `e91c78a18caf2e8420c413df3fef26278d24be587b342943ef3f1568804f41be`,
  unchanged since G2) and the r3 section (sha256
  `bb7273a440063ccfc14b4813f62f31c54a2893d77fda1a689f0a82354ab6473f`). Coordination revision 4,
  unchanged; re-checked before returning.
- **Coverage and evidence (inspection only; nothing executed):** the r3 text for F3 and F4;
  `HttpOperation::validate` and its call sites on both insert paths and the reload; the HubSpot
  path rules. Reused from G1/G2: everything else. Not verified: which vendors echo `scope`
  (taken from the author's statement and routine #1's fixtures).
- **Outcome:** PASS for D1 r3, D2 r1, D3 r3, D4 r1. FC-P02-F1, F2, F3, F4 fixed at decision
  level; no new findings. The pass accepts the decisions and the tests they name, not execution.
  For the batch reviews: existing fixtures that register operations with a bare `true` output
  (`http_test_support.rs`, `vault_gmail_journey.rs`, browser fixtures) must move to the
  constructor; and the decisions now live in three layered sections, so the batch records should
  state the consolidated rule they implement.
- **Process and instruction feedback:** three rounds for one gate. Rounds two and three each
  came from a premise about "the only place" (target variant; construction site) that a search
  for writers would have settled before the gate. Candidate (scope: skill, gate preparation):
  "before gating a rule keyed on a value or a stored row, list its constructors and writers from
  an exhaustive search". Evidence: FC-P02-F1, F3; also FC-P01-B2-F2. Recorded as a candidate
  only.


## FC-P02-B1-R1 — batch review, p02 B1 (findings 02 #1–#5, p01 daisyUI escape)

- **Date:** 2026-12-08. **Artifact:** digest `8272663dbf3cc693d495923a58bc54473eef5896dd9c9c8aafab107ce8c629fb`
  (exclusions `plan/fix-commits/phases`, `plan/fix-commits/COORDINATION.md`; recomputed before and
  after). Coordination revision 4. Decisions D1 r3, D2 r1, D3 r3.
- **Requirements source:** `plan/fix-commits/02-4db92462-saas-integration-catalog.md` #1–#5, read
  directly; TASK.md consolidated rules and acceptance mapping used as the author's claim.
- **Evidence:**
  - Author manifest `logs/FC-P02-B1-R1.evidence.json` validated with `check-evidence.py
    --expect-artifact` (PASS 7, NOT EXERCISED 4, FAIL 0).
  - My run on `openbot_fc_p02_review` (reset and migrated): `logs/b1-r1-reviewer-focused.txt`,
    761 passed, 0 failed, 7 ignored. Every test named in the acceptance mapping appears as `ok`.
  - Inspection of the diffs for `oauth_engine.rs`, `manifests/mod.rs` and the seven manifest
    definitions, `destinations.rs`, `registry.rs`, `infra/integrations.rs`, `resolve/mod.rs`,
    `workflow/http.rs`, `registry/{actions,schemas}.rs`, `connection_levels/authoring.rs`,
    `gateways/mod.rs`, `interactive.rs`, Slack/Teams `egress.rs` and card renderers,
    `infra/setup/mail.rs`, `pages/mailbox.rs`, `ui_vault_cards.rs`, `graphql_document.rs`, and
    the rewritten tests.
- **Coordinator's questions:**
  1. `withheld_capability_scopes`: not a gate change. `capability_scopes ∪ withheld` is the
     manifest's full capability-scope set, which is the vocabulary D3 gated; only where it is
     stored changed. But the split introduced `FC-P02-F5` (canonicalisation skips the withheld
     half).
  2. Rewritten tests: none drops a property D3 still needs. Renewal fixtures now share an
     account between apps with equal capabilities, which D3 allows. The lifecycle test replaces
     "widening invalidates grants" (no longer reachable) with "separate account, read grant
     intact, no in-place widening"; its last assertion is loose (`FC-P02-S2` c). Counts 14 and 16
     are correct (six bundled connectors × 2, Notion, Stripe, 2 directory entries).
  3. D1 runtime test: yes, it would have failed before D1. The stored schema was the body schema
     with top-level `required: [id]`, and `validate_action_result` checked the
     `{status, headers, body}` envelope against it (`dispatch.rs:225-242`). Non-2xx never
     reaches the envelope (`guarded_http.rs:143`).
  4. D2: the validator, the renderer refusal and the mailbox removal are as decided. The origin
     comes from `AppConfig::public_base_url` (not the storage one). Remaining codec/render
     callers are tests only. Encoded dot segments noted as optional (`FC-P02-S2` a).
  5. `NoRenewal` expiry branch: not acceptance-blocking; remains NOT EXERCISED (`FC-P02-S2` b).
  6. daisyUI escape: fixed; no removed class left in non-test sources, and the guard test passes.
- **Also checked:** D1 — no production writer builds an operation `ToolSnapshot` outside
  `HttpOperation::new`; the other readers of `contract.output_schema` (sample tools, publication
  dependency check, freeze) read the same stored envelope. #1 — a missing `scope` means the
  requested set, only capability scopes are required back, Linear delimiter and rotation, Entra
  prefix. Refresh still requires the echoed scope set to equal the stored one
  (`validate_cache_update`), unchanged by this batch.
- **Not verified:** real vendor token responses (fixtures only); Teams refusal without origin
  (same shape as Slack, inspection); JSON API `register` route (inspection); `scope` as a list;
  clippy, fmt and the boundary script were not rerun by me.
- **Outcome:** CHANGES REQUIRED — `FC-P02-F5` (medium), `FC-P02-F6` (low); optional `FC-P02-S2`.

## FC-P02-B1-R2 — correction recheck, p02 B1

- **Date:** 2026-12-08. **Artifact:** digest `24771502031f5572540a02c31dcb93f66aaff4cbd053b79aed358389f14abc15` (same exclusions; recomputed before and after).
  Coordination revision 4.
- **Evidence:** author manifest `logs/FC-P02-B1-R2.evidence.json` validated (PASS 5, NOT
  EXERCISED 2, FAIL 0). My run on `openbot_fc_p02_review`: `logs/b1-r2-reviewer-focused.txt`
  (filters `manifest_pack graphql_document interactive connect_tests oauth_engine bundle_tests
  spec_import`), 77 passed, 0 failed. Inspection of `oauth_engine.rs` (`capability_vocabulary`,
  `canonical_scope`, `capability_scopes_in`), `graphql_document.rs` and
  `interactive.rs::validate_safe_action_url`.
- **Recheck:** `FC-P02-F5` fixed; `FC-P02-F6` fixed; `FC-P02-S2` a, c, d taken, b deferred to B2.
- **Not verified:** the author's wider vault run (244 passed), clippy and fmt were not rerun by
  me; the NoRenewal expiry branch remains NOT EXERCISED at the DB level; real vendor responses.
- **Outcome:** PASS for batch B1 at this digest. No new findings.

## FC-P02-B2-R1 — batch review, p02 B2 (findings 02 #6, #8–#11, #7 plan and docs, NoRenewal DB test)

- **Date:** 2026-12-08. **Artifact:** digest `c255aec3ee02bf1f08eed853d49aca90c247702df7193feb4d2915917ccb3f49` (same exclusions; recomputed before and
  after). Coordination revision 4. Decision D4 r1.
- **Requirements source:** `plan/fix-commits/02-4db92462-saas-integration-catalog.md` #6–#11,
  read directly. I had no retained copy of the tree at the B1-R2 digest, so the delta was read
  by area (the files TASK names), not as a diff against that digest.
- **Evidence:**
  - Author manifest `logs/FC-P02-B2-R1.evidence.json` validated (PASS 6, NOT EXERCISED 3).
  - My run on `openbot_fc_p02_review` (reset, migrated): `logs/b2-r1-reviewer-focused.txt`,
    filters `spec_import ui_integrations blueprint mcp_directory catalog config ui_vault
    connection_creation_tests integrations:: vault_ connection_levels workflow::http renewal
    resolve --skip cloudroom`: 651 passed, 1 failed, 5 ignored. The failure is `FC-P02-F7`.
    Every test named in the B2 acceptance mapping is `ok`.
  - `python3 scripts/integration-boundary.py .` run directly: exit 1.
  - Inspection: `persistence/workflow/http.rs` (create, capacity, with-operations),
    `blueprint_apply/{mod,http_operations}.rs`, `department.rs` (`begin_department_write`),
    `connection_creation_tests.rs`, `spec_import/{mod,openapi}.rs`, `import_tests.rs`
    (outline), `catalog/mcp_directory.rs`, `blueprint/parse.rs`, `ui_integrations.rs` commit
    route, `pages/integrations.rs` skip rendering, `src/main.rs`, the docs diffs, the plan file.
- **Coordinator's points:**
  1. #11 locking: lock order is unchanged for both callers. `create_http_on` takes the company
     row in `authorize_person_with_locks` before anything else; Blueprint apply opens with
     `begin_department_write_with_accounts` (`blueprint_apply/mod.rs:115`), which takes it in
     `lock_team`. The re-take is a no-op for the holder. The competing test does not
     discriminate this batch's change (`FC-P02-F8`).
  2. #6: the alias-cycle rule (node-depth delta equals ref-depth delta) refuses pure `$ref`
     loops and accepts structural recursion as `{}`; budgets are per `RefResolver`, one per
     operation; `pinned_server` re-verifies the substituted URL against the approved origin, and
     an operation or path `servers` list with none on the pinned origin skips that operation;
     `merged_parameters` replaces by (in, name); query names are percent-encoded with the strict
     encoder at request build; an all-skipped spec is refused. The raised-limit statement names a
     test that fails if the budget is raised. Optional notes in `FC-P02-S3`.
  3. #8: preview and commit now share the name rule, at the cost of `FC-P02-F7`.
     `create_http_with_operations` is one transaction; the route uses it for a new connection.
  4. #9: single-flight, deadline, negative TTL and the paused clock are as described;
     `FC-P02-F9` for wrong-shaped entries.
  5. #10: tidy canonicalises before validation; an unparseable value is left for validation to
     refuse.
  6. #7: the plan carries the no-backward-compatibility note and is in
     `NO_BACKWARD_COMPATIBILITY_NOTES`; the doc claims now match the code.
- **Not verified:** the GraphQL per-field compile changes beyond the passing tests; clippy, fmt,
  `source_modules` and the transport boundary were not rerun; real directory or vendor inputs.
- **Outcome:** CHANGES REQUIRED — `FC-P02-F7` (medium), `FC-P02-F8` (low), `FC-P02-F9` (low);
  optional `FC-P02-S3`.

## FC-P02-B2-R2 — correction recheck, p02 B2

- **Date:** 2026-12-08. **Artifact:** digest `1c5a53a4495a2104daaa77a64bf7f076cf4677448d61923c0a95ba83fcea5220` (same exclusions; recomputed before and after).
  Coordination revision 4.
- **Evidence:** author manifest `logs/FC-P02-B2-R2.evidence.json` validated (PASS 6, NOT
  EXERCISED 4, FAIL 0). My run on `openbot_fc_p02_review`: `logs/b2-r2-reviewer-focused.txt`
  (filters `spec_import mcp_directory connection_creation_tests integrations:: workflow::http
  ui_integrations blueprint catalog --skip cloudroom`), 367 passed, 0 failed, 5 ignored.
  `python3 scripts/integration-boundary.py .` run directly: exit 0; `git diff -- scripts` empty.
  Inspection of `refuse_names`, `parse_spec_for_connection` and its two callers,
  `parse_mcp_directory_index`, `query_argument_name`, the `query_names` validation and request
  build, and the new apply-cap test.
- **Recheck:** `FC-P02-F7`, `FC-P02-F8`, `FC-P02-F9` fixed; `FC-P02-S3` a and b taken.
- **Not verified:** model-provider property-key rules (the reason for S3 b); clippy, fmt,
  `source_modules`, the boundary script's own tests and the transport boundary were not rerun by
  me; the GraphQL per-field compile beyond passing tests.
- **Outcome:** PASS for batch B2 at this digest. No new findings.

## FC-P02-B3-R1 — batch review, p02 B3 (finding 02 #12)

- **Date:** 2026-12-08. **Artifact:** digest `1be0cddcdede7c35d3647f50103e7c7c59e3fe51c97ebd794b10e5ecf57d61ba` (same exclusions; recomputed before and after).
  Coordination revision 4.
- **Requirements source:** `plan/fix-commits/02-4db92462-saas-integration-catalog.md` #12.
- **Evidence:**
  - Author manifest `logs/FC-P02-B3-R1.evidence.json` validated (PASS 7, NOT EXERCISED 2).
  - My run on `openbot_fc_p02_review` (reset and migrated for the schema change):
    `logs/b3-r1-reviewer-focused.txt`, filters `integrations:: oauth_engine manifest_pack
    ui_vault ui_integrations connect_card config catalog_e2e connect_tests renewal workflow_waits
    waits pages::tests infra:: --skip cloudroom`: 503 passed, 0 failed, 3 ignored. Every test in
    the B3 acceptance mapping is `ok`, as is the integration custody boundary test.
  - Inspection: `oauth_engine/provider.rs` (`exchange`, `request_token`, `token_expiry`,
    `granted_scopes`) compared with `exchange` at HEAD; `connect_card_sessions` port and
    Postgres store; the schema table and indexes; `ui_vault_cards.rs` (`check_bounds`,
    `record_and_resume_event_wait`, no `sqlx` or `PgPool` left); `infra/integrations.rs:51`.
- **Checked against #12:**
  - Split: `oauth_engine` files are 170–465 lines, `pages/integrations` 84–428; `exchange` is
    about 25 lines. The phases keep the original order and results: `started` is taken before
    the request, the 61..=86400 lifetime bound and its statuses are unchanged, the no-`scope`
    default and the exact-fit mapping are the B1 code moved.
  - SQL behind ports: the handlers reach sessions through `ConnectCardSessions` and the wait
    through `WorkflowWaits::event_wait`; the event is recorded only after an open wait is found.
  - GET: idempotent per context (unique `(user_id, session_key)`, upsert renews expiry).
  - Config: `from_env` returns a result, propagated with `?`.
  - Bounds: checked first in both GET handlers.
- **Not verified:** the page-module split line by line (covered by passing page and route
  tests); clippy, fmt, `source_modules` and the boundary scripts were not rerun by me; the
  other `panic!`s in `infra/config.rs` are outside #12 and I did not review them.
- **Outcome:** PASS for batch B3 at this digest. No actionable findings; optional `FC-P02-S4`.
