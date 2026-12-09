# p03 — reviewer notes (Reviewer B)

## FC-P03-G1 — architecture gate, p03 B1 (D1–D3 r1; findings 03 #1, #3, #4; routine #7, #14)

- **Date:** 2026-12-08. **Reviewed:** TASK.md "Gated decisions B1 (r1, author)" through the
  routine notes, section sha256 `7ec9722a1b208ba124f30f21eccf38e2be9fdc0b1f26cfac47f55529fdbd4ea4`. Decision text and current code only; nothing executed.
  Tree as at the p02 B3 PASS. Coordination revision 4.
- **Requirements source:** `plan/fix-commits/03-8e73f7f0-external-event-triggers.md` #1, #3,
  #4, #7, read directly.
- **Code read:** `adapters/webhooks/verifiers.rs` (all five verifiers, the deferred timestamp
  check, secret decoding), `ingress.rs` `derive_idempotency_key`, `rate_limit.rs`,
  `persistence/workflow/webhook_deliveries.rs` (mint, reap, claim, `mark_ignored`, prune),
  `external_triggers.rs` (`check_quotas_on`, `record_firing_on`), `triggers_admin.rs` (create,
  rotate, toggle), `trigger_admission.rs` classification, the worker's refusal branch.
- **D1 r1 — sound.** After the change the key is built only from: a value at
  `idempotency_key_path` in the signed body; the Standard Webhooks `webhook-id` (inside
  `id.ts.body`); or `sha256(signed timestamp ":" body)`. The Stripe and Generic timestamps are
  the raw strings that were signed, and each must parse as an integer, so `ts "." body` is not
  ambiguous. GitHub, Linear and Generic-without-timestamp fall to the body hash. Linear's header
  no longer suppresses the body check, and `required: true` closes the absent-field hole. No
  unsigned input remains in the key. Notes in `FC-P03-S1` a.
- **D2 r1 — ceiling source is right; deferral needs a bound.** The firings ledger is written in
  the admission transaction under the per-company advisory lock, one row per admitted run,
  keyed by run with a cascading FK, so joining it to queued or running runs counts exactly the
  external-trigger runs; keeping rows of active runs in the prune is necessary and is stated.
  The rate window counts admitted firings only, so deferral retries do not use it. Giving the
  claim's increment back is consistent with claim (`attempt_count < max_attempts`) and with the
  reaper, which still charges an attempt when a lease is lost. The lease fence is the same
  predicate as the other settles. Gap: `FC-P03-F1`.
- **D3 r1 — port and sealing are right; activation and format are incomplete.** Import under the
  same `(company, trigger, Primary)` context with the rotation's secondary handling matches the
  existing mint. Gaps: `FC-P03-F2`.
- **Routine #7 and #14:** 2 MiB is above the 1 MiB payload maximum plus envelope and below the
  4 MiB run-input CHECK; the raised-limit statement names what still fails. `hx-history="false"`
  on secret containers is the direct fix. No objection.
- **Not verified:** real provider behaviour (Linear always sending `webhookTimestamp`, Stripe
  and Svix secret formats) beyond what the code and the findings file state.
- **Outcome:** CHANGES REQUIRED — `FC-P03-F1` (D2, medium), `FC-P03-F2` (D3, medium); optional
  `FC-P03-S1`. D1 r1 has no finding.

## FC-P03-G2 — architecture gate recheck, p03 B1 (D1 r1, D2 r2, D3 r2)

- **Date:** 2026-12-08. **Reviewed:** TASK.md "Gated decisions B1 (r2, author)" (sha256
  `7f7e92bee02a2654b71ae3acbd4e86ec51b461fd1efc63a38875b85c021f857b`), amending the r1 section (sha256 `7ec9722a…4ea4`, unchanged). Decision text only;
  coordination revision 4.
- **Recheck:** `FC-P03-F1` fixed in decision; `FC-P03-F2` fixed in decision; `FC-P03-S1`
  answered.
- **Confirmed in code:** Blueprint trigger creation inserts `paused` with NULL secrets
  (`blueprint_apply/triggers.rs:88-93`); the only other creator is `triggers_admin.rs:814`; no
  production writer of `consecutive_failures` on the webhook delivery path.
- **For the batch review:** the minted secret is 32 random bytes, inside the 24–64 byte rule, so
  minted Standard Webhooks secrets still pass the strict decode; fixtures using
  `whsec_test_stripe_secret`-style values under the Standard Webhooks verifier would stop
  matching. GitHub does not retry a 429, which the decision states.
- **Outcome:** PASS for D1 r1, D2 r2, D3 r2. No new findings.

## FC-P03-B1-R1 — batch review, p03 B1 (findings 03 #1, #3, #4, #7, #14)

- **Date:** 2026-12-09. **Artifact:** digest `4ff49c534158c29c3a0f1f3e07c760981336e083fb38bf6786f6680426291422` (exclusions `plan/fix-commits/phases`,
  `plan/fix-commits/COORDINATION.md`; recomputed before and after). Coordination revision 4.
  Decisions D1 r1, D2 r2, D3 r2.
- **Requirements source:** `plan/fix-commits/03-8e73f7f0-external-event-triggers.md` #1, #3, #4,
  #7, #14, read directly.
- **Evidence:**
  - Author manifest `logs/FC-P03-B1-R1.evidence.json` validated (PASS 7, NOT EXERCISED 3).
  - My run on `openbot_fc_p03_review` (reset and migrated): `logs/b1-r1-reviewer-focused.txt`,
    filters `webhook verifiers ingress trigger_admission external_trigger ui_triggers
    triggers_admin pages:: change_watch webhook_filter webhook_signing blueprint --skip
    cloudroom`: 726 passed, 0 failed, 10 ignored. Every test in the B1 acceptance mapping is
    `ok`.
  - Inspection: the diffs of `adapters/webhooks/verifiers.rs`, `external_triggers.rs`,
    `trigger_admission.rs`, `webhook_trigger_worker.rs`, `change_watch_worker.rs`; in
    `webhook_deliveries.rs` the `defer` statement, `store_authenticated` with the backlog count,
    `replace_primary_secret`, mint and import; `domain/workflow/webhook_signing.rs` (secret
    parse and Standard Webhooks key); `ui_triggers.rs` `set_webhook_secret` and the write-route
    list; `triggers_admin.rs` import and toggle.
- **Coordinator's points:**
  1. D1: GitHub, Linear and Generic return `delivery_id: None`; Linear returns
     `timestamp_raw: None` and always defers to the body field, whose absence is now
     `MalformedHeader`; Generic parses through `GenericVerifierConfig`. No unsigned value reaches
     either field.
  2. D2: `defer` is one statement whose target row carries the same lease predicate as the other
     settles, taken `FOR UPDATE`; it gives the attempt back only on the retryable branch, decides
     expiry on the database clock, and sets class and status together. The backlog count runs
     after the insert in the same transaction with `LIMIT bound + 1` and rolls back on overflow;
     duplicates take the other branch. The ceiling joins the ledger to queued or running,
     unexpired runs, and the prune keeps rows of active runs. `Deferred` records like a refusal,
     the webhook worker calls `defer`, and both change-watch sites treat it as `Refused`.
  3. D3: the scheme is read under the row lock in `replace_primary_secret`; mint refuses for a
     provider-issued scheme inside the closure; import validates through
     `WebhookSigningSecret::parse`. The route authorizes through the same scope as rotate, is in
     the write-route list, returns `no-store`, and re-renders a refusal without the input.
  4. #7: the cap and its raised-limit statement are as described, but the scenario is not closed
     (`FC-P03-F3`).
  5. Changed tests: the verifier assertions moved from "delivery id present" to "absent, kept as
     a fact", and rate/ceiling expectations from `Refused` to `Deferred`; both follow the
     decisions and none drops an assertion a requirement needs.
- **Not verified:** the page module and the Generic form markup beyond the passing route tests;
  where run input is checked against `max_context_bytes` (taken from TASK and the docs); real
  senders and a real browser for #14; clippy, fmt and the boundary scripts were not rerun.
- **Outcome:** CHANGES REQUIRED — `FC-P03-F3` (medium); optional `FC-P03-S2`. #1, #3, #4 and
  #14 have no finding.

## FC-P03-G3 / FC-P03-G4 — gates: B2 decisions D4–D9 r1, and B1 addendum D10 r1 (answer to FC-P03-F3)

- **Date:** 2026-12-09. **Reviewed:** TASK.md "Gated decisions B2 (r1, author)" (sha256
  `a150063d06e2125ff102568177f30282fec1865f8cc2e97c7eb7b6ff3b211104`) with its investigation notes, and "Gated decision B1 addendum (r1, author)" (sha256
  `080f1c6d3e40ba5d555ad0e7903a7ba6b73a865d9480bed7ad94537ec79bb097`). Decision text and current code only; nothing executed. Tree at digest
  `4ff49c53…1422`. Coordination revision 4. I label the addendum recheck `FC-P03-G4` to keep it
  apart from the closed `FC-P03-G1`/`G2` rows.
- **Requirements source:** findings 03 #2, #5, #6, #7, #9, #11, #13 read directly.
- **Code read:** `domain/workflow/context/mod.rs` (size, node and depth checks),
  `compiler/compile.rs` `validate_input`, `webhook_deliveries.rs` `resolve_active_endpoint`,
  `change_watchers.rs` (commit and settle fences), `guarded_http.rs` (constructors and send
  functions) and every caller, `adapters/mcp/policy.rs` client build, `chat_kit/http.rs`,
  `spec_import.rs` fetch.
- **D10 r1:** the approach (413 at ingress from the bound version's limit, default mapping
  only, always current) answers `FC-P03-F3` for the finding's scenario. The envelope bound of
  2,048 bytes is ample for the stated meta and is pinned by a test. Gaps: `FC-P03-F4`.
- **D4 r1 — sound.** The watermark advances under exactly the cursor rule, takes the pre-fetch
  time, and refusal and failure commits leave it.
- **D5 r1:** clearing the lease does make every later commit fail its fence, because each commit
  is a fenced update of the row. Gap: `FC-P03-F5` (statement order).
- **D6 r1 — sound.** One claim at a time removes the cross-tenant lease expiry; the reaper gets
  its own batch.
- **D7 r1:** right at the root for the two re-read sites. Gap: `FC-P03-F6` (eight sites, four
  direct).
- **D8 r1 — sound**, with note `FC-P03-S3` a. Component encoding of placeholders embedded in a
  raw `path` is the right rule; structured values stay raw because their consumers encode.
- **D9 r1 — sound**, with notes `FC-P03-S3` b and c. The boundary rule holds as described: the
  bound is a field of `ExecutionContext`, set by the workflow-side constructor, with no import
  into `application/integrations`.
- **Routine #8, #12, #17:** read for context; no objection.
- **Not verified:** `serde_json`'s exact float output (stated from memory, not run); the
  Blueprint `update_watcher` code itself (the decision describes what it will become).
- **Outcome:** D10 r1 CHANGES REQUIRED (`FC-P03-F4`, low). D4–D9 r1 CHANGES REQUIRED:
  `FC-P03-F5` (D5, medium), `FC-P03-F6` (D7, medium); D4, D6, D8, D9 have no finding;
  optional `FC-P03-S3`.

## FC-P03-G5 — gate recheck: D10 r2 (B1 addendum) and B2 decisions D5 r2, D7 r2, with S3

- **Date:** 2026-12-09. **Reviewed:** TASK.md "Gated decisions r2 (author): answers to
  FC-P03-F4, F5 and F6, with S3" (sha256 `729dde8d7a5f8d6ac25ee6de13d8f7513f535f43d1b4ee848fe273dfc6894453`), amending the addendum r1 (`080f1c6d…b097`) and
  the B2 r1 section (`a150063d…1104`). Decision text only; tree at `4ff49c53…1422`;
  coordination revision 4.
- **Recheck:** `FC-P03-F4`, `FC-P03-F5`, `FC-P03-F6` fixed in decision; `FC-P03-S3` adopted.
- **For the batch reviews:** D10 r2 evaluates the filter and the projection at ingress as well
  as in the worker, after verification and rate limiting; check that the meta used for the size
  check has the stored lengths (delivery id, `received_at`), and that a duplicate still gets
  202. For D7 r2, search for `build_split` and for any remaining `reqwest::Client` returned
  from `guarded_http`. For D5 r2, the competing test must show the apply queued on the row lock.
- **Outcome:** PASS for D10 r2. PASS for D4 r1, D5 r2, D6 r1, D7 r2, D8 r1 with S3, D9 r1 with
  S3. No new findings.

## FC-P03-B1-R2 — correction recheck, p03 B1 (FC-P03-F3 by D10 r2)

- **Date:** 2026-12-09. **Artifact:** digest `5d0dd829166b4525ba4b5658ed4ce04281d89064d0f00684dfdd34e13480b05e` (same exclusions; recomputed before and after).
  Coordination revision 4.
- **Evidence:**
  - Author manifest `logs/FC-P03-B1-R2.evidence.json` validated (PASS 7, NOT EXERCISED 2).
  - My run on `openbot_fc_p03_review` (reset and migrated for the new column):
    `logs/b1-r2-reviewer-focused.txt`, filters `webhook verifiers ingress trigger_admission
    external_trigger ui_triggers triggers_admin webhook_filter webhook_signing definitions
    publication department_workspace building_events native_mcp blueprint --skip cloudroom`:
    902 passed, 1 failed, 8 ignored.
  - The one failure is `…channel_reply_e2e::room_transport::room_transport_an_emailed_question_is_answered_by_email_and_resumes_the_turn`,
    a room-turn engine test my broad `ingress` filter pulled in. Its log shows a database
    statement timeout while the suite and my own polling were running; rerun alone three times
    it passed each time (4–7 s). The code it exercises is not in this delta. I treat it as a
    load timeout; that cause is inferred from the log line, not proven.
  - Inspection: `exceeds_workflow_input` and its call site, the `InputTooLarge` branch of
    `store_authenticated`, the LEFT JOINs in `resolve_active_endpoint`, and the six
    `INSERT INTO workflow_versions` sites (two production, four tests).
- **The three points I said I would check:**
  - Meta lengths: the size check uses the ingress time at nanosecond precision, a nil UUID and
    the derived key; the stored time has microseconds, so the checked string is the same length
    or up to three bytes longer. The check is therefore never looser than admission.
  - Duplicates: the refusal is inside the new-insert branch, so a duplicate still returns 202.
  - Ordering: the check runs where the idempotency key is derived, after verification, rate
    limiting, the JSON parse and the Linear timestamp check.
- **Not verified:** that the worker formats `received_at` with the same function (taken from the
  notes); clippy, fmt and the boundary scripts were not rerun by me.
- **Outcome:** PASS for batch B1 at this digest. `FC-P03-F3` fixed. No new findings.

## FC-P03-B2-R1 — batch review, p03 B2 (change watchers: #2, #5, #6, #8, #9, #11, #12, #13, #17)

- **Date:** 2026-12-09. **Artifact:** digest `56462ace9b35da2f233576a2e2a86c5d35ffceabf460ed05839d48c55ad3e09e` (same exclusions; recomputed before and after).
  Coordination revision 4. Decisions D4 r1, D5 r2, D6 r1, D7 r2, D8 r1 +S3, D9 r1 +S3.
- **Requirements source:** findings 03 #2, #5, #6, #8, #9, #11, #12, #13, #17, read directly at
  the gate. I had no retained copy of the tree at the B1 freeze, so the delta was read by the
  files TASK names, not as a diff.
- **Evidence:**
  - Author manifest `logs/FC-P03-B2-R1.evidence.json` validated (PASS 7, FAIL 1 declared as the
    superseded pre-test run, NOT EXERCISED 3).
  - My run on `openbot_fc_p03_review` (reset and migrated): `logs/b2-r1-reviewer-focused.txt`,
    filters `change_watch watcher workflow_change_watch change_diff guarded_http workflow_http
    integrations::execution blueprint triggers ui_triggers integrations:: spec_import chat_kit
    oauth_engine manifest_pack catalog --skip cloudroom`: 463 passed, 0 failed, 5 ignored. The
    tests named in the B2 acceptance mapping that I searched for are `ok` (list in the log
    check of this round).
  - Inspection: `guarded_http.rs` (`PinnedClient`, constructors), a search for
    `reqwest::Client` and `build_split` across `src/adapters`, `oauth_engine/http.rs`,
    `workflow_change_watch.rs` (`fetch_owned_http`, `same_connection`, classifiers),
    `change_watchers.rs` and `change_watch_worker.rs` watermark sites,
    `blueprint_apply/triggers.rs` `update_watcher`, `operation.rs` `redefines_source`,
    `domain/workflow/change_watch.rs` `resolve_watch_query`, `change_watch_fetch.rs` routing,
    `integrations/execution/{http,mcp}.rs` bound wiring, `triggers_admin.rs`
    `dry_run_fetch_error`.
- **Departures judged:**
  1. #17 messages: accepted. The three shown classes carry text written by the watcher adapters
     (status lines, sandbox and operation refusals, prepare-path messages); transport, database
     and cipher text reaches only `Transient`, which is replaced by a fixed line and logged. That
     meets the finding ("map only user-actionable variants"). Note `FC-P03-S4` b.
  2. D9 data bound of 2 MiB: accepted. The HTTP body bound is 1 MiB as gated; the data bound
     wraps the body in the result envelope, so it has to be larger for a body at the limit to
     pass. The action path keeps 32 KiB and 64 KiB.
  3. Stand-ins: accepted. The re-read happens inside one call with no seam, so the connection
     comparison and the pinned-origin refusal are each tested directly; the `HttpCall` wiring is
     two lines I read (`execution/http.rs:90,120-130,144`). Both remain NOT EXERCISED end to end.
- **Points checked:**
  - D7: no `reqwest::Client` leaves `guarded_http` except through the private field;
    `for_test` is test-only; `build_split` appears only in the doc comment; the OAuth scripted
    path pins through `ScriptedEndpoints::pinned`. The spec, catalog, gateways and chat sites
    I took from the search and the passing callers' tests rather than reading each.
  - D4: batched commits write the worker's pre-fetch time at the sites that also pass the
    cursor; the summary commit writes it under `records_everything` with `COALESCE`; refusal and
    failure commits do not name the column.
  - D8: spec operations compile from `values`, raw operations parse `raw_request`, and only a
    path that is exactly `{{cursor}}` stays raw.
  - D5 r2: one `UPDATE` clears state and lease under the reseed flag, then the `DELETE`; both
    reseed tests pass, including the one that waits on the row lock.
  - D6: the claim batch is 1 and the reaper has its own batch; the test passes. The
    discrimination run is the author's statement; I did not repeat it.
- **Not verified:** #8 and #12 code beyond their passing tests; the dry-run limiter code; the
  route's propagation of non-`BadRequest` errors; clippy, fmt and the boundary scripts.
- **Outcome:** PASS for batch B2 at this digest. No actionable findings; optional `FC-P03-S4`.

## FC-P03-G6 — architecture gate, p03 B3 and B4 (D11, D12, D13 r1)

- **Date:** 2026-12-09. **Reviewed:** TASK.md "Gated decisions B3 and B4 (r1, author)" (sha256
  `c923f9c5d7b043cbbc57e00d8201345d5336ae6da185e7cca7bb9e11da02928c`). Decision text and current code only; nothing executed. Tree at the B2 freeze
  `56462ace…e09e`. Coordination revision 4.
- **Requirements source:** findings 03 #10, #15, #16 read directly; #18 and #19 read at the
  first gate.
- **Code read:** `blueprint_apply/mod.rs` operation dispatch, `blueprint/plan/mod.rs` live
  state, `webhook_trigger_worker.rs` tick loop; the delivery store, claim and prune SQL and the
  admin create and toggle paths were read in earlier rounds of this phase.
- **D12 r1 — sound.** The indexed boundary is one of the finding's two directions and keeps the
  bound exact per insert; the reason given against a sweep (a flooded trigger outruns a global
  batch) holds. The loose index scan plus a bounded `LATERAL` removes the dependence on backlog
  size, keeps per-company ranking, and leaves locking unchanged. Notes `FC-P03-S5` a and b.
- **D13 r1 — sound.** The preview is the same function of the payload, computed once where the
  body is already parsed, and the list no longer selects `raw_payload`. Note `FC-P03-S5` c.
- **D11 r1:** the shared validator and its two callers answer #10 for the pure checks, and
  resume-time verification closes the UI gap. Gap: `FC-P03-F7`.
- **Routine #19, #18 plan, S4:** no objection.
- **Outcome:** PASS for D12 r1 and D13 r1. CHANGES REQUIRED for D11 r1 (`FC-P03-F7`, low).
  Optional `FC-P03-S5`.

## FC-P03-G7 — gate recheck, D11 r2 (answer to FC-P03-F7, with S5)

- **Date:** 2026-12-09. **Reviewed:** TASK.md "Gated decision D11 r2 (author)" (sha256
  `f3ff2b8467a669af915d292beea643353639ec5fad9e5001e92a81c0f389dfc6`), amending the B3/B4 r1 section (`c923f9c5…928c`). Decision text only; coordination
  revision 4.
- **Recheck:** `FC-P03-F7` fixed in decision; `FC-P03-S5` a and b adopted, c declined with a
  reason I accept.
- **For the B4 batch review:** the self-contained-document test must have the document create
  the operation the watcher reads (the text allows a raw row from the test's setup "if no
  Blueprint operation creates one", which would not exercise the final pass's position); check
  that the pass covers all three trigger steps (create enabled, enable, redefine while active)
  and reads the post-apply row.
- **Outcome:** PASS for D11 r2. With D12 r1 and D13 r1 (`FC-P03-G6`), the B3 and B4 gate is
  passed. No new findings.

## FC-P03-B3-R1 — batch review, p03 B3 (#15, #16)

- **Date:** 2026-12-09. **Artifact:** digest `2fd4dc462248f15865cba358697e4deba42bda7aa02f8ee6d22bc0f238f8e9a1` (same exclusions; recomputed before and after).
  Coordination revision 4. Decisions D12 r1, D13 r1, with S5 a and b.
- **Requirements source:** findings 03 #15 and #16, read directly at the gate.
- **Evidence:**
  - Author manifest `logs/FC-P03-B3-R1.evidence.json` validated (PASS 8, NOT EXERCISED 1).
  - My run on `openbot_fc_p03_review` (reset and migrated): `logs/b3-r1-reviewer-focused.txt`,
    filters `webhook_deliver webhook_trigger webhooks:: triggers_admin ui_triggers redaction
    external_trigger webhook_filter --skip cloudroom`: 69 passed, 0 failed. My filters were
    narrower than the author's (338 tests); the five tests in the B3 acceptance mapping are all
    `ok` in my run.
  - The author's `logs/b3-query-plans.txt`, read: see the plan lines noted in this round.
  - Inspection: `PRUNE_TO_DEDUP_BOUND_SQL` and `CLAIM_PENDING_SQL` in
    `persistence/workflow/webhook_deliveries.rs`, the claim index in the schema,
    `adapters/redaction.rs` `sanitize_json_preview`, every non-test use of `payload_preview`
    and of `raw_payload`.
- **Checked against the decisions:**
  - Prune: the boundary is the row at `OFFSET max_dedup_rows` in newest-first order; victims
    are terminal rows at or before it, oldest first, limited, `FOR UPDATE … SKIP LOCKED`; no
    retention term. With the test's numbers (136 rows, bound 100, 5 old pending) that removes
    31 terminal rows and keeps every pending one, as asserted.
  - Claim: the recursive part walks distinct companies over the partial index; the `LATERAL`
    takes each company's oldest due rows up to four batches; ranking is over that set; `locked`
    and the update are as before. The claim index is now `(company_id, available_at, id)` on
    pending and retryable rows.
  - Preview: ingress is the only production writer of a delivery row and binds the preview
    computed from the parsed body; the inspector list selects `payload_preview` and not
    `raw_payload`, whose remaining readers are the claim and the dry run. The sanitizer is the
    same sequence (redact, scrub keys, serialize, truncate on a UTF-8 boundary).
- **Not verified:** the S5 discrimination run (the author's statement); the 100,000-row plan was
  read from the author's log, not regenerated; clippy, fmt and the boundary scripts.
- **Outcome:** PASS for batch B3 at this digest. No findings.

## FC-P03-B4-R1 — batch review, p03 B4 (#10, #19, the #18 plan, S4)

- **Date:** 2026-12-09. **Artifact:** digest `d846567a06a6a55f32c8d2c9f5ba3c84418f6550fe96862b307b3b80ffcd36de` (same exclusions; recomputed before and after).
  Coordination revision 4. Decisions D11 r1 and r2, with the routine list.
- **Requirements source:** findings 03 #10, #18, #19 read directly at the gates.
- **Evidence:**
  - Author manifest `logs/FC-P03-B4-R1.evidence.json` validated (PASS 7, FAIL 1, NOT EXERCISED
    2). The FAIL is a declared earlier focused run that the notes say was superseded by the
    final run; I did not open that log.
  - My run on `openbot_fc_p03_review` (no schema change since B3, not reset):
    `logs/b4-r1-reviewer-focused.txt`, filters `trigger_specs blueprint triggers ui_triggers
    external_trigger change_watch webhook_deliver webhook_trigger webhooks:: watcher --skip
    cloudroom`: 295 passed, 0 failed, 5 ignored. The eight mapped tests I searched for are `ok`.
  - A normalised line comparison of the old admin adapter (the author's saved copy) with the
    six new modules: the same number of `sqlx::query` calls (24 and 24), and no SQL line of the
    old file missing from the new ones.
  - Inspection: `verify_started_watchers` and its call site in `blueprint_apply/mod.rs`;
    `verify_read_only_operation_on` error variants; `resume_watcher`; the validator call sites
    in `parse.rs` and the two adapter create paths; `blueprint_watcher_operation_tests.rs`
    (operation source); the e2e fixture diff; `resolve_scope`; module sizes; the plan file and
    its entry in `src/main.rs`.
- **Departures judged:** all five accepted. Named fields in one struct prevent the argument
  swap as well as two newtypes; `item_collection` with `{}` is accepted because the validator
  calls the worker's own parser, so it cannot disagree with it; splitting the routes file
  follows the same size rule; the self-contained test is the stricter form I asked for; fixtures
  that named operations which did not exist now declare them.
- **Points the author asked to have challenged:**
  - Matching a create step by slug: sound, the watcher slug is unique per company
    (`workflow_change_watchers_company_slug_key`).
  - Error mapping: a missing, writing, approval-requiring or unreachable operation is
    `BadRequest` from the check (one `return Err` in the function), so all of them become the
    refusal; only infrastructure errors propagate.
  - `resume_watcher` without an operation lock: acceptable, note `FC-P03-S6` b.
  - The #10 correction: accepted, as above.
  - The e2e fixture: each company's operation is seeded before its apply; the sandbox-wall
    assertions concern the fetch path and are untouched, and the test passes.
- **G7 note:** in `from_the_same_document_starts_the_watcher` the company has no
  `workflow_http_operations` before the apply and the document's `http_operations` creates the
  connection and operation, so the test does exercise the final pass's position.
- **Not verified:** the page and route splits line by line (passing route tests);
  `ingress.rs` and worker phase helpers beyond the passing tests; `admission_tests` (declared
  for the final gate); clippy, fmt and the boundary scripts.
- **Outcome:** PASS for batch B4 at this digest. No actionable findings; optional `FC-P03-S6`.

## FC-P03-B4-R2 — correction recheck, p03 B4 (FC-P03-S6)

- **Date:** 2026-12-09. **Artifact:** digest `14f024c3268a0dbbb539ee6c4344810b87b3d1a0371e2285e5a6540f2f9099e9` (same exclusions; recomputed before and after).
  Coordination revision 4.
- **Evidence:** author manifest `logs/FC-P03-B4-R2.evidence.json` validated (PASS 3, NOT
  EXERCISED 1). My run on `openbot_fc_p03_review`: `logs/b4-r2-reviewer-focused.txt`, filters
  `blueprint_watcher blueprint_external_triggers`: 10 passed, 0 failed. Inspection of the two
  changed places and of `load_read_only_http_op_on` (`change_watch_fetch.rs:226-247`).
- **Recheck:** `FC-P03-S6` a and b taken as described. The comment's claim holds for the HTTP
  path, which I read; the MCP loader I did not read.
- **Not verified:** that the delta is only these two files (I read the two places, not a diff
  against the R1 digest); clippy and fmt.
- **Outcome:** PASS for batch B4 at this digest. No new findings.
