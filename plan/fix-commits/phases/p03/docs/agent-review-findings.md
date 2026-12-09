# p03 — reviewer findings (Reviewer B)

## FC-P03-F1 — D2 r1: nothing bounds the deferred backlog under a sustained over-rate sender, and "deferral absorbs bursts" does not hold for a sustained one

- **Classification:** actionable defect in the decision; severity medium; category reliability
  (work amplification). Gate `FC-P03-G1`, decision D2 r1 (TASK.md section sha256 `7ec9722a1b208ba124f30f21eccf38e2be9fdc0b1f26cfac47f55529fdbd4ea4`).
- **Evidence (inspection):**
  - Ingress allows `4 × max_runs_per_minute` per trigger in every 60-second sliding window,
    continuously, not as a one-off burst (`src/adapters/webhooks/rate_limit.rs:45-56`).
    Admission allows `max_runs_per_minute` (`external_triggers.rs` `check_quotas_on`). A sender
    at the ingress limit therefore adds three deferred deliveries per admitted one for as long
    as it sends.
  - Under D2 each deferred delivery comes due again every 15 s to 5 min, is claimed (the claim
    is the window-function scan of finding #15, fixed only in B3), takes the trigger row lock in
    an admission transaction, is refused and deferred again, for up to 24 h. The backlog for one
    trigger can reach `3 × max_runs_per_minute × 1440` rows (2.6 million at the 600 maximum),
    each re-admitted every 5 minutes.
  - Refused attempts record no firing, so they do not use the rate window (good), but nothing
    else limits them. Claim order is per-company rank, so other companies still get slots, but
    the same company's other triggers queue behind the backlog's due rows each cycle.
  - Before D2 these deliveries were settled once as `ignored`; D2 turns each into up to 288
    admission attempts.
- **Required:** state what bounds the deferred work, and test it. Options that fit the design:
  refuse at ingress (429, the finding's own alternative) while the trigger already holds more
  than a stated number of unsettled deliveries; or stop offering a trigger's deliveries to the
  claim until its rate window can admit one (defer the trigger's due set in one statement after
  the first refusal in a batch). Either way correct the "4× … because deferral absorbs bursts"
  sentence to say what happens when the excess is sustained.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P03-G2` against TASK.md "Gated decisions B1 (r2" (sha256 `7f7e92bee02a2654b71ae3acbd4e86ec51b461fd1efc63a38875b85c021f857b`; decision text only): FIXED in decision. Ingress returns 429 at 1,000 unsettled deliveries per trigger, counted in the insert transaction after dedup, with a partial index; the deferred work is bounded and stated (about 3–4 claims a second per trigger), with a soft overrun bounded by the ingress limiter. Tests named.

## FC-P03-F2 — D3 r1: the activation rule does not say what state a provider-issued trigger is created in, leaves mint/rotate available for it, and the format rule admits Standard Webhooks secrets that can never verify

- **Classification:** actionable defect in the decision; severity medium; category correctness.
  Gate `FC-P03-G1`, decision D3 r1 (same section hash).
- **Evidence (inspection):**
  - `create_webhook` inserts every trigger with `status = 'active'`
    (`src/adapters/persistence/workflow/triggers_admin.rs:818`). D3 says Stripe "mints nothing on
    create" and "cannot resume without a secret", and states the invariant "a provider-issued
    scheme is never active without a secret", but never says the create status changes. As
    written a Stripe trigger is created active with no secret. `toggle_webhook` already refuses
    activation without a primary secret (`:872-880`), so only the create path and any other
    creator (the Blueprint path, B3 #10) are open.
  - `rotate_webhook_secret` calls `mint_or_rotate_secret` (`:859`), which replaces the primary
    with a server-generated secret. D3 keeps minting for "other schemes" but does not refuse it
    for provider-issued ones, so the rotate action on a Stripe trigger would replace Stripe's
    secret with one Stripe does not have, and verification stops after the grace window.
  - `decode_standard_webhook_secret` (`src/adapters/webhooks/verifiers.rs:449-456`) uses the
    base64-decoded bytes after `whsec_`, and silently falls back to the raw string when the
    remainder does not decode. D3's format rule for Standard Webhooks is only "16–256 printable
    ASCII with the `whsec_` prefix", so an imported secret with a mistyped or truncated body is
    accepted and then keyed differently from the sender's. Stripe signs with the whole string,
    so the prefix rule alone is right there.
  - Pasted secrets commonly carry a trailing newline or space; the decision does not say whether
    input is trimmed before the printable-ASCII check.
- **Required:** in D3 state (a) the status a provider-issued trigger is created in (paused, or
  another non-accepting state) and that every creator obeys it; (b) that mint/rotate is refused
  for provider-issued schemes, where import with a grace window is the rotation; (c) that a
  Standard Webhooks import requires the part after `whsec_` to base64-decode to a stated length
  range; (d) trimming. Add tests for (a), (b) and (c).
- **Instruction lesson:** an invariant in a decision ("never active without a secret") should be
  checked against every writer of that column before the gate, not only the one being changed.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P03-G2` (same section): FIXED in decision. Stripe UI create is `paused` with no secret; Blueprint create is already `paused` with no secret (`blueprint_apply/triggers.rs:88-93`, confirmed); mint/rotate refused for Stripe in the adapter; `WebhookSigningSecret::parse` sets trimming, length and the per-scheme rules; the verifier's raw-string fallback is removed. Tests named.

## FC-P03-S1 — optional notes on D1 r1 and D2 r1 (not gate-blocking)

- **Classification:** optional. Gate `FC-P03-G1`.
- (a) D1: with GitHub deduplicating on the body, GitHub's "Redeliver" (same body, new delivery
  GUID) is now a duplicate. That follows from the fix, but an operator who redelivers a
  dead-lettered event gets a 202 and nothing else; worth a sentence in the docs or the
  inspector. Also, GitHub has no signed timestamp, so a captured delivery can be replayed once
  each time its row is pruned (`retention_days`); state it as the residual.
- (b) D2: decide the 24-hour cut-off inside the fenced `defer` statement, on the database clock
  and `received_at`, so the choice between deferral and dead-letter cannot race the lease.
- (c) D2: a deferral should not count toward any per-trigger failure counter or auto-pause.
- (d) D2: `budget_exhausted` as the dead-letter class also covers rate-limited deliveries; a
  class that names the deferral limit would read better in the inspector.
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P03-G2`: (a) stated as accepted; (b) and (d) adopted; (c) no such counter is written on the delivery path (confirmed by search).

## FC-P03-F3 — #7: the finding's own scenario still ends with no run after a 202 for a workflow made from the starter template

- **Classification:** actionable defect; severity medium; category correctness (requirement not
  fully met). Round `FC-P03-B1-R1`, digest `4ff49c534158c29c3a0f1f3e07c760981336e083fb38bf6786f6680426291422`.
- **Evidence:**
  - Finding #7's failure scenario is an 80 KiB GitHub payload reaching a trigger created in the
    UI: ingress answers 202 and no run happens.
  - The batch raises `MAX_PROJECTION_OUTPUT_BYTES` to 2 MiB, so the projection no longer
    refuses. TASK's own residual says the bound workflow's `max_context_bytes` still limits the
    run input, and a larger input settles `ignored(schema_mismatch)`
    (`docs/workflow-operations.md:600` says the same; I did not locate the check myself).
  - The authoring starter template sets `max_context_bytes: 65536`
    (`src/adapters/http/routes/workflows/ui/authoring/library.rs:88`), and the values used
    across the repository's sources and docs are 1–64 KiB. The trigger default
    `max_payload_bytes` is 256 KiB.
  - So with the defaults on both sides the 80 KiB delivery is still acknowledged and then
    dropped, now as `ignored(schema_mismatch)` instead of a dead letter. Nothing checks the two
    limits against each other, and no test runs the finding's scenario end to end: the changed
    dead-letter test exercises only the projection cap.
- **Required:** make the defaults consistent for the path the finding names, by one of the
  finding's own directions: refuse (or cap) at trigger create and resume when
  `max_payload_bytes` plus the envelope cannot fit the bound workflow's `max_context_bytes`;
  or answer 413 at ingress when a body exceeds what the bound workflow accepts, so the provider
  records the failure. Add a test of the scenario (starter-template workflow, default trigger,
  an 80 KiB body) showing either a run or a refusal the sender sees.
- **Instruction lesson:** when a fix removes one bound on a path, name the next bound on the
  same path and its default before calling the scenario closed; the residual was written down
  but its default value was not compared with the finding's numbers.
- **Resolution history:** 2026-12-09 open.
  - 2026-12-09 recheck `FC-P03-B1-R2` at digest `5d0dd829166b4525ba4b5658ed4ce04281d89064d0f00684dfdd34e13480b05e`: FIXED. `exceeds_workflow_input` (`adapters/webhooks/ingress.rs:429-464`) builds the worker's projection for a delivery the filter keeps and runs `validate_context_value` with the bound version's limit; `store_authenticated` rolls back only a new insert to `InputTooLarge` (413), before the backlog check. `a_payload_the_workflow_cannot_take_is_refused_at_ingress`, `ingress_checks_nodes_and_leaves_filtered_deliveries_to_the_filter` and `publishing_records_the_version_input_limit` pass in my run `logs/b1-r2-reviewer-focused.txt`.

## FC-P03-S2 — optional notes, batch B1 (not acceptance-blocking)

- **Classification:** optional. Round `FC-P03-B1-R1`, same digest.
- (a) `note_refusal` updates the trigger row (`last_refused_at`, `last_refusal_code`) on every
  deferral. At the stated bound that is 3–4 writes a second to one trigger row while its
  backlog is full; harmless, but a write only when the code changes or the last write is older
  than a few seconds would avoid it.
- (b) `defer`'s cut-off and backoff use `received_at`, which ingress binds from the application
  clock; `GREATEST` keeps a skewed value from producing a negative wait.
- **Resolution history:** 2026-12-09 recorded.

## FC-P03-F4 — D10 r1: the raw-byte comparison is not conservative, a second input limit is not covered, and the join's empty case is not stated

- **Classification:** actionable defect in the decision; severity low; category correctness.
  Gate `FC-P03-G4`, decision D10 r1 (TASK.md addendum sha256 `080f1c6d3e40ba5d555ad0e7903a7ba6b73a865d9480bed7ad94537ec79bb097`).
- **Evidence (inspection; nothing executed):**
  - D10 says "serializing parsed JSON never produces more bytes than the valid JSON it came
    from". The input check measures `serde_json::to_writer` output
    (`src/domain/workflow/context/mod.rs:324-331`). `serde_json` (no `arbitrary_precision` in
    `Cargo.toml`) parses `1e15` as a float and, as I understand its float formatting, writes it
    back as `1000000000000000.0`: 4 bytes become 18. A body of such numbers passes the raw-byte
    check and still exceeds the context limit.
  - The same check also refuses a value with more than 65,536 nodes or nesting deeper than 64
    (`validate_context_value`, `MAX_WORK_NODES`, `MAX_JSON_DEPTH`, same file `:13-15,369-374`),
    whatever its byte size. A 256 KiB body of short array elements exceeds the node limit. D10
    does not mention it, so such a delivery is still acknowledged and then settled
    `ignored(schema_mismatch)`.
  - `resolve_active_endpoint` today selects from the trigger and company only
    (`webhook_deliveries.rs`). D10 adds joins to the binding, its current revision and the
    version but does not say what happens when one of them is missing: an inner join would turn
    such a trigger's endpoint into "not found", a behaviour change nothing decides.
  - The limit is read at ingress and enforced at admission, which with deferral may be up to
    24 hours later; a rebinding in between is not mentioned.
- **Required:** either run the real check at ingress for the default mapping (ingress already
  parses the body: apply the same node, depth and serialized-size rule to it, with the envelope
  allowance), or keep the raw-byte rule and state both gaps as residuals, removing the "never"
  claim. State the join's behaviour when the binding has no current revision or version, and
  the rebinding window.
- **Instruction lesson:** a "conservative" claim about a size comparison should name the
  measuring function on the other side and be checked against it.
- **Resolution history:** 2026-12-09 open.
  - 2026-12-09 recheck `FC-P03-G5` against TASK.md "Gated decisions r2 (author)" (sha256 `729dde8d7a5f8d6ac25ee6de13d8f7513f535f43d1b4ee848fe273dfc6894453`; decision text only): FIXED in decision. Ingress builds the worker's own projection for a matching delivery and runs `validate_context_value` with the bound version's limit and `MAX_WORK_NODES`, the function admission runs, so bytes, nodes and depth agree; custom mappings are covered; the LEFT JOIN's empty case, the rebinding window and input-schema mismatches are stated. Tests named, including a node-count 413.

## FC-P03-F5 — D5 r1: the reseed does not fix the order of its statements, and one order leaves old-source seen items behind

- **Classification:** actionable defect in the decision; severity medium; category concurrency.
  Gate `FC-P03-G3`, decision D5 r1 (TASK.md B2 section sha256 `a150063d06e2125ff102568177f30282fec1865f8cc2e97c7eb7b6ff3b211104`).
- **Evidence (inspection):** every watcher commit is a fenced `UPDATE` of the watcher row on
  worker, generation and expiry (`persistence/workflow/change_watchers.rs`, for example
  `:757-795`, `:837-876`, and the admission settle at `:244-327` with `FOR UPDATE`), with the
  seen-item writes in the same transaction. D5 lists four actions "in the same transaction"
  without an order. If `update_watcher` deletes `watch_seen_items` before it touches the watcher
  row, an in-flight commit that already holds the row lock can commit its seen items after the
  delete's snapshot; the update then waits for the row, clears the lease and baseline, and the
  old source's seen items remain. The fence stops later commits, not one already past it.
- **Required:** state that the reseed takes the watcher row first (the lease-clearing `UPDATE`,
  or `SELECT … FOR UPDATE`) and deletes the seen items after it, and add a competing test: a
  commit and a redefining update racing on one watcher leave either the new definition with no
  seen items, or the commit refused; never old seen items under the new definition (AGENTS.md
  asks for competing claimants when a concurrency protocol changes).
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-09 open.
  - 2026-12-09 recheck `FC-P03-G5` against TASK.md "Gated decisions r2 (author)" (sha256 `729dde8d7a5f8d6ac25ee6de13d8f7513f535f43d1b4ee848fe273dfc6894453`; decision text only): FIXED in decision. The watcher `UPDATE` runs first and the seen-item `DELETE` after it; the reasoning matches the commits' fenced-update-first shape; a competing test covers both orders.

## FC-P03-F6 — D7 r1: there are eight construction sites, not six, and four of them send through the raw client, which the pinned send functions do not cover

- **Classification:** actionable defect in the decision; severity medium; category security.
  Gate `FC-P03-G3`, decision D7 r1 (same section hash).
- **Evidence (inspection):**
  - Production constructors of a guarded client: `guarded_http::client` at
    `workflow_change_watch.rs:79`, `workflow_http/mod.rs:141`,
    `integrations/spec_import.rs:105`, `integrations/catalog.rs:69`,
    `integrations/oauth_engine/http.rs:87`, `integrations/execution/http.rs:80`,
    `integrations/gateways/mod.rs:338`; and `guarded_http::resolve_client` at
    `protocols/chat_kit/http.rs:184`. That is seven plus one.
  - The spec fetcher, the directory fetcher, the OAuth client and chat delivery call the
    `reqwest::Client` directly with a URL they build (`spec_import.rs:113-117`,
    `chat_kit/http.rs:217`), not through `send`, `send_authenticated` or
    `send_authenticated_for_watcher`.
  - The client pins only the one host it resolved (`resolve_to_addrs(host, addresses)`,
    `adapters/mcp/policy.rs:138`); a request to any other host resolves through the system
    resolver with no destination check.
  - D7's rule is "every send function takes a `PinnedClient`", and its invariant is "no request
    leaves through a guarded client to a host other than the one whose addresses it resolved".
    For the four direct users the rule does nothing unless they can no longer reach the raw
    client.
- **Required:** make `PinnedClient` the only way to issue a request: no accessor for the inner
  client, and a request method that checks the URL's origin before building, used by the direct
  callers and by `resolve_client`'s caller too. Correct the caller count and list the sites.
  The unit test should cover the direct-request method as well as the send functions.
- **Instruction lesson:** count the callers of a function being re-typed with an exhaustive
  search that includes its sibling constructors.
- **Resolution history:** 2026-12-09 open.
  - 2026-12-09 recheck `FC-P03-G5` against TASK.md "Gated decisions r2 (author)" (sha256 `729dde8d7a5f8d6ac25ee6de13d8f7513f535f43d1b4ee848fe273dfc6894453`; decision text only): FIXED in decision. Eight sites listed; `PinnedClient` has no accessor for the inner client and issues requests only through an origin-checked `request`, which the send functions also use; all eight sites migrate; `build_split` is named as the one deliberate escape to search for in review.

## FC-P03-S3 — optional notes on D8 r1 and D9 r1 (not gate-blocking)

- **Classification:** optional. Gate `FC-P03-G3`.
- (a) D8: the "path that is exactly one placeholder is left raw" exception should name which
  placeholders qualify. For `{{cursor}}` it is the upstream's next-page path and has to stay
  raw; for a timestamp it has no use. Limiting it to the cursor keeps the exception as small as
  its reason.
- (b) D9: telling "response too large" from other send failures needs a typed outcome from
  `guarded_http`, not a match on error text.
- (c) D9: `ResponseBound::Watcher` names a workflow concept inside `application/integrations`.
  It imports nothing, so the boundary holds, but a neutral name (the bound itself) would keep
  the module free of its caller's vocabulary; run `scripts/integration-boundary.py` early, since
  it also checks DTO shapes.
- **Resolution history:** 2026-12-09 recorded.
  - 2026-12-09 recheck `FC-P03-G5`: (a), (b) and (c) adopted.

## FC-P03-S4 — optional notes, batch B2 (not acceptance-blocking)

- **Classification:** optional. Round `FC-P03-B2-R1`, digest `56462ace9b35da2f233576a2e2a86c5d35ffceabf460ed05839d48c55ad3e09e`.
- (a) #12: the reaper SQL's `GREATEST(check_interval_seconds, …)` has no assertion of its own;
  one DB check that a reaped watcher's `next_check_at` is not earlier than its interval would
  pin the second copy of the formula.
- (b) #17: the dry run shows `PermanentConfig` text from `map_mcp_error`, which forwards the MCP
  adapter's `BadRequest`/`Forbidden`/`NotFound` message. That is own text today; a comment at
  that mapping saying the dry run displays it would keep a later change from forwarding a remote
  server's message there.
- (c) D7: an origin edit on the same connection during a poll now ends that poll as
  `PermanentConfig`. It is the safe outcome; worth a line in the operations doc if a watcher's
  status then needs a manual resume.
- **Resolution history:** 2026-12-09 recorded.

## FC-P03-F7 — D11 r1: the apply-time operation check has no stated position relative to the document's own operations, and the preview cannot show the refusal

- **Classification:** actionable defect in the decision; severity low; category correctness.
  Gate `FC-P03-G6`, decision D11 r1 (TASK.md section sha256 `c923f9c5d7b043cbbc57e00d8201345d5336ae6da185e7cca7bb9e11da02928c`).
- **Evidence (inspection):**
  - A Blueprint can carry both a watcher and the HTTP connection and operation it reads. Apply
    runs one `Operation` at a time in plan order
    (`src/adapters/persistence/blueprint_apply/mod.rs:567-589`: `CreateChangeWatcher`,
    `UpdateChangeWatcher`, `set_watcher_enabled`, `ensure_unbound`, `upsert_operation`). D11
    says the check runs "inside the apply transaction, for every watcher the apply creates
    enabled, enables, or redefines", but not when. If it runs as each watcher operation is
    applied and that precedes the document's `upsert_operation`, a self-contained document is
    refused for an operation it is about to create.
  - Finding #10 asks to "refuse invalid specs at plan time with a path-specific error". D11
    does that for the pure checks, but the operation check is apply-only, so a preview reports
    success and the apply then fails with `BadRequest`. The plan already loads live HTTP
    operations for its own collision checks (`application/blueprint/plan/mod.rs:383-385`).
- **Required:** state where the check runs (after every connection and operation of the same
  apply is written, for example as a final pass over the watchers the apply left enabled), and
  either report the same refusal in the preview from the plan's live state plus the document's
  own operations, or state that the preview cannot show it and why. Add a test: a document that
  creates an operation and an enabled watcher on it applies.
- **On the question asked:** refusing is the right behaviour for an enabled watcher whose
  operation is missing or not read-only in the target company. Importing it paused would hide a
  document that cannot work behind a state the importer has to discover; the author who wants
  the paused form can write `enabled: false`, which D11 already accepts. The two conditions
  above are what make the refusal safe to rely on.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-09 open.
  - 2026-12-09 recheck `FC-P03-G7` against TASK.md "Gated decision D11 r2" (sha256 `f3ff2b8467a669af915d292beea643353639ec5fad9e5001e92a81c0f389dfc6`; decision text only): FIXED in decision. The check is one final pass after the plan's last operation and before commit, re-reading each affected watcher, so it sees the document's own connections and operations; the preview cannot refuse (the plan's inputs lack the registered snapshot, MCP effect and grant reach) and instead carries a callout on every step the pass will verify. Tests named. For the batch review: the self-contained test proves the position only if the document itself creates the operation; a row inserted by the test's setup would not.

## FC-P03-S5 — optional notes on D12 r1 and D13 r1 (not gate-blocking)

- **Classification:** optional. Gate `FC-P03-G6`.
- (a) D12 claim: the candidate set is each company's first `$3` due rows, and `locked` then
  skips rows another worker holds. When two workers claim at the same moment over one company,
  the second sees the same candidates, skips them all and returns an empty batch, which the
  worker treats as `Drained` and waits for a wake-up or its poll interval
  (`webhook_trigger_worker.rs:128-136`) although due rows remain. The old query had the whole
  due set to fall through to. Taking a few times `$3` per company in the `LATERAL`, or locking
  inside it, avoids the idle wait; either way say which.
- (b) D12 prune: the boundary walk is still linear in `max_dedup_rows` on every insert (an
  index-only walk of up to 100,000 entries). That is the finding's own suggestion and far
  cheaper than the window sort, so no objection; record the `EXPLAIN` for the 100,000 case too.
- (c) D13: redacting and serializing a whole 1 MiB payload at ingress to keep 512 bytes moves
  the cost onto the request path. Serializing into a capped writer that stops at the limit
  would bound it.
- **Resolution history:** 2026-12-09 recorded.
  - 2026-12-09 recheck `FC-P03-G7`: (a) adopted (four times the batch per company, with a non-empty second claim asserted); (b) adopted; (c) not taken, reason accepted (redaction must see the whole document, and ingress already walks it).

## FC-P03-S6 — optional notes, batch B4 (not acceptance-blocking)

- **Classification:** optional. Round `FC-P03-B4-R1`, digest `d846567a06a6a55f32c8d2c9f5ba3c84418f6550fe96862b307b3b80ffcd36de`.
- (a) `verify_started_watchers` (`blueprint_apply/triggers.rs:403-463`) compares the re-read
  status with the literal `"active"`; finding #19 is about string statuses, and
  `ExternalTriggerStatus` now exists for this.
- (b) `resume_watcher` checks the operation and updates the watcher in one transaction without
  locking the operation row, so an operation changed in between is caught only by the fetch
  path. That is the stated intent (early refusal, not enforcement) and matches create; a line in
  the function's comment would record it.
- **Resolution history:** 2026-12-09 recorded.
  - 2026-12-09 recheck `FC-P03-B4-R2` at digest `14f024c3268a0dbbb539ee6c4344810b87b3d1a0371e2285e5a6540f2f9099e9`: both taken. (a) `verify_started_watchers` parses the re-read status into `ExternalTriggerStatus` and compares with `Active`; an unknown value is a `Database` error. (b) `resume_watcher`'s comment records that the operation row is not locked on purpose; the fetch path's refusals it relies on are in `change_watch_fetch.rs:226-247` (missing, approval-required, non-read).
