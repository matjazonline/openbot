# p03 — fix-commits 03 (8e73f7f0 external event triggers)

## Identity

- Phase ID: p03. Workflow: implement-opus-reviewed-2_4.
- Record root: plan/fix-commits/phases/p03/docs/.
- Agents:
  - root and author A: this session (Opus 5.5 / xhigh);
  - reviewer B: a08067a50b4290c41 (Fable / medium), shared with p01 and p02.
- Worktree: /Users/mac02/dev/openbot (main). No commits without the user (FC-I4).
- Starting state: p01, p02 B1 and p02 B2 accepted in phase. p02 B3 is under review at
  1be0cddc…. p03 builds on that uncommitted tree.
- Snapshot exclusions: `plan/fix-commits/phases plan/fix-commits/COORDINATION.md`.
- Test databases: `openbot_fc_p03_author` (A) and `openbot_fc_p03_review` (B).
- Coordination: plan/fix-commits/COORDINATION.md r4. FC-I1 to FC-I7 apply; FC-I2 and FC-I6
  mean #18 becomes a plan under plan/fix-connections.

## Requirements

plan/fix-commits/03-8e73f7f0-external-event-triggers.md, findings #1–#17 and #19. #18 becomes
the plan `plan/fix-connections/03-…`, registered in `NO_BACKWARD_COMPATIBILITY_NOTES`.

## Batches

| Batch | Findings | Gate | Status |
| --- | --- | --- | --- |
| B1 webhook ingress, secrets and delivery | #1, #3, #4, #7, #14 | D1 r1, D2 r2, D3 r2 (FC-P03-G2); D10 r2 (FC-P03-G5) | **accepted in phase** 2026-12-09: FC-P03-B1-R2 PASS at 5d0dd829166b4525ba4b5658ed4ce04281d89064d0f00684dfdd34e13480b05e (root recomputed; evidence validated). B saw one load timeout in `room_transport_an_emailed_question_is_answered_by_email_and_resumes_the_turn` (passed when rerun alone three times; passed in the author run b1r2-focused.txt; code not in the delta). S2 not taken (reason recorded). Not committed. |
| B2 change watchers | #2, #5, #6, #8, #9, #11, #12, #13, #17 | D4 r1, D5 r2, D6 r1, D7 r2, D8 r1+S3, D9 r1+S3: **gate PASS** (FC-P03-G5) | **accepted in phase** 2026-12-09: FC-P03-B2-R1 PASS at 56462ace9b35da2f233576a2e2a86c5d35ffceabf460ed05839d48c55ad3e09e (root recomputed; evidence validated; three departures accepted). S4 (optional) folded into B3. Not committed. |
| B3 delivery queries and inspector storage | #15, #16 | D12 r1, D13 r1: **gate PASS** (FC-P03-G6) | **accepted in phase** 2026-12-09: FC-P03-B3-R1 PASS at 2fd4dc462248f15865cba358697e4deba42bda7aa02f8ee6d22bc0f238f8e9a1 (root recomputed; evidence validated). B noted the company walk uses `unsettled_idx`, not the claim index; bounded, no objection. Not committed. |
| B4 trigger validation and structure | #10, #19; #18 plan; S4 | D11 r2: **gate PASS** (FC-P03-G7) | **accepted in phase** 2026-12-09: FC-P03-B4-R1 PASS at d846567a…, then optional S6 taken and FC-P03-B4-R2 PASS at 14f024c3268a0dbbb539ee6c4344810b87b3d1a0371e2285e5a6540f2f9099e9 (root recomputed; evidence validated). Not committed. |

## Investigation notes (author, B1)

- **#1:**
  - Signed delivery ids: Standard Webhooks `webhook-id` is signed (`id.ts.body`). Stripe has
    no delivery-id header. The GitHub `x-github-delivery`, Linear `linear-delivery` and
    Generic `delivery_id_header` headers are unsigned.
  - `derive_idempotency_key` (adapters/webhooks/ingress.rs) prefers the verifier's delivery id
    over the hash.
  - Linear's header `linear-timestamp` replaces the signed body `webhookTimestamp` check, and
    `validate_deferred_json_timestamp` returns Ok when the field is absent.
  - Plan:
    - `VerifiedSignature` separates a signed delivery id (dedup) from display facts.
    - Unsigned schemes dedup on the hash of the signed content plus the signed timestamp.
    - Linear always requires the body timestamp; the header is never trusted.
    - Generic's delivery id is display-only, so no config refusal is needed. This is stricter
      than the finding's "require a timestamp header" suggestion.
- **#3:** `trigger_admission.rs` `classify_external_result` maps `TriggerRateLimited`,
  `TriggerConcurrencyLimit` and `BudgetExhausted` to `Refused`, and the worker then calls
  `mark_ignored`. The company ceiling count is in `persistence/workflow/external_triggers.rs`
  (≈273).
- **#3 (continued):**
  - The firings ledger `workflow_external_trigger_firings` holds exactly the
    external-trigger runs (`trigger_kind` is `webhook` or `change_watch`; the key is
    `(company_id, run_id)`; the FK to the run cascades). It is pruned per trigger after 1 hour
    when that trigger fires again.
  - The company ceiling counts every queued or running run instead (`external_triggers.rs`
    `check_quotas_on`).
- **#7:**
  - Run input is capped at 4 MiB (`workflow_runs_input_check`). `max_payload_bytes` is
    1 KiB–1 MiB with a 256 KiB default. The projection is capped at 64 KiB
    (`MAX_PROJECTION_OUTPUT_BYTES`).
  - Plan: raise the projection cap to 2 MiB, which is at least the 1 MiB maximum payload plus
    envelope and within the run-input bound.
  - Raised limit: a test pins that a body at `max_payload_bytes` projects, and that the
    2 MiB-plus case is still refused.
- **#4:**
  - `WebhookSecretManager` offers only `mint_or_rotate_secret` and `expire_secondary_secret`.
  - The UI create path passes `verifier_config: json!({})` (ui_triggers.rs ≈466).
  - The Generic verifier requires `signature_header`.

## Gated decisions B1 (r1, author) — gate FC-P03-G1

### D1 (#1) — Only signed values deduplicate a delivery

- **Facts:** see the investigation notes. The idempotency key prefers the verifier's
  `delivery_id`, which for GitHub, Linear and Generic comes from an unsigned header.
- **Decision:**
  - `VerifiedSignature` splits what the signature covers from display facts:
    - `delivery_id: Option<String>` holds only a signed id. Standard Webhooks `webhook-id` is
      part of `id.ts.body`. GitHub `x-github-delivery`, Linear `linear-delivery` and the Generic
      `delivery_id_header` move into `safe_header_facts` only.
    - `timestamp_raw` holds only a signed timestamp (Standard Webhooks, Stripe, Generic with
      `timestamp_header`).
  - `derive_idempotency_key` is unchanged in shape: path in the body, then signed id, then
    `sha256(signed timestamp ":" body)`. So GitHub, Linear and Generic without a signed
    timestamp deduplicate on their signed content.
  - Linear always checks the signed body `webhookTimestamp`.
    `DeferredJsonTimestampCheck { required: true }` refuses a body without it as
    `MalformedHeader`. The `linear-timestamp` header is display-only.
  - Generic keeps `delivery_id_header` as a display fact; no config refusal is needed, since
    it can no longer affect dedup.
- **Invariant:** nothing an attacker can change without the signing secret changes a delivery's
  idempotency key.
- **Failure modes:**
  - Two genuinely distinct GitHub deliveries with byte-identical bodies within the retention
    window deduplicate. That is accepted: GitHub bodies carry the event's own ids.
  - A Linear sender that omits `webhookTimestamp` is refused. Linear documents that field as
    always present.
- **Contract impact:** `VerifiedSignature` (adapter-internal) and the ingress key. No schema
  change.
- **Verification:**
  - GitHub: the same body and signature with a different `X-GitHub-Delivery` is a duplicate
    (one row, one run).
  - Linear: a stale body with a fresh `Linear-Timestamp` header is refused; a body without
    `webhookTimestamp` is refused; a fresh signed body is accepted.
  - Generic: changing `delivery_id_header` does not create a second delivery.
  - Standard Webhooks keeps deduplicating on `webhook-id`.

### D2 (#3) — Rate and ceiling refusals defer; the ceiling counts external-trigger runs only

- **Decision:**
  - **Ceiling scope.** `check_quotas_on` counts queued or running, unexpired runs joined to
    `workflow_external_trigger_firings` (the ledger of exactly the runs admitted by webhooks
    and watchers). The ledger prune keeps rows whose run is still queued or running, so a
    long run stays counted. The doc comment then holds as written.
  - **Deferral.** New `ExternalAdmissionOutcome::Deferred(reason)` for `TriggerRateLimited`,
    `TriggerConcurrencyLimit` and `BudgetExhausted`; `classify_external_result` produces it.
  - The webhook worker settles a deferral with a new queue method `defer`, fenced on the lease
    like every settle:
    - `status = 'retryable'`, `attempt_count = attempt_count - 1` (the claim's increment is
      given back, so a deferral never uses an attempt);
    - `available_at = now + backoff`, where the backoff is clamp(the delivery's age / 4,
      15 s, 5 min);
    - lease cleared; `last_error_class = 'deferred'` with the reason code.
  - A delivery deferred past `MAX_WEBHOOK_DEFERRAL` (24 h since `received_at`) is
    dead-lettered as `budget_exhausted` instead.
  - The change-watch worker maps `Deferred` exactly as it maps `Refused` today; B2 (#5)
    revisits watcher refusals.
  - Ingress keeps its 4× burst allowance, because deferral now absorbs bursts.
- **Invariants:** a delivery acknowledged with 202 is never settled `ignored` for capacity
  reasons, and no deferral consumes `max_attempts`. Ordinary chat, schedule and manual runs
  never block webhook admission.
- **Concurrency:** a deferral is fenced on worker, lease and generation exactly like
  `mark_retryable_or_dead_letter`.
- **Verification:**
  - DB, ceiling scope: with `company_concurrency_limit` runs of other sources queued, a
    webhook is still admitted.
  - DB, deferral: with the ceiling full of external-trigger runs, the delivery is deferred
    (`retryable`, attempt count unchanged, `available_at` in the future). After one run
    finishes, the next claim admits it.
  - DB: a delivery older than 24 h is dead-lettered as `budget_exhausted`.
  - DB, competing claimants: two workers claim at the ceiling; neither ignores a delivery, and
    the lease fence holds.
  - Worker unit test: `Deferred` calls `defer`, not `mark_ignored`.

### D3 (#4) — Provider-issued secrets can be imported; Generic config is authored and checked

- **Decision:**
  - **Port.** `WebhookSecretManager::import_secret(company, trigger, secret: SecretString,
    grace_window)` seals the provided secret as the primary under the same
    `(company, trigger, Primary)` context. Like rotation, the previous primary becomes the
    secondary when `grace_window > 0`.
  - **Format.** Every scheme takes 16–256 printable ASCII characters. Standard Webhooks and
    Stripe additionally require the `whsec_` prefix. The secret is never echoed.
  - **Provider-issued schemes** (`StripeV1`): creation mints no secret, and the reveal step
    instead shows the import form. Resuming a trigger with no primary secret is refused
    (BadRequest "Set the signing secret first"). Other schemes keep minting on create, and
    can also import.
  - **UI.** The trigger detail page has a "Set signing secret" form: a password input,
    POSTed, `Cache-Control: no-store`, `hx-history="false"` (with #14). Same desk-manager
    authorization as rotate.
  - **Generic config.** The create form gains:
    - `signature_header` (required for Generic);
    - `signature_prefix`;
    - `encoding` (`hex` or `base64`);
    - `timestamp_header`;
    - `delivery_id_header`;
    - `tolerance_seconds`.

    A domain parser `GenericVerifierConfig::parse(&Value)` validates them: header names are
    RFC 7230 tokens of at most 64 bytes; the prefix is at most 32 printable characters;
    tolerance is the existing bound. The UI create path and the verifier both use it, so a
    config the UI accepts is one the verifier accepts; B3 (#10) reuses it for Blueprint.
- **Invariants:** no path stores a secret it did not seal under its own context. A
  provider-issued scheme is never active without a secret. A Generic trigger created in the UI
  verifies with the config it was created with.
- **Verification:**
  - DB: import seals and verifies. A Stripe-signed request with the imported secret is
    accepted and fails with the old one after the grace window; the secondary works within
    it.
  - Route: a Stripe trigger can't be resumed before a secret is imported; the import form never
    reflects the secret.
  - Route: a Generic trigger created in the UI with a `signature_header` verifies a matching
    request; a create without a `signature_header` is refused.

### Routine for B1 (not gated)

- **#7:** raise `MAX_PROJECTION_OUTPUT_BYTES` from 64 KiB to 2 MiB (at least the 1 MiB maximum
  payload plus envelope, and below the 4 MiB run-input CHECK).
  - Raised-limit statement: the existing oversized-blob test still asserts refusal above the
    cap. A new test asserts that a body at the 1 MiB `max_payload_bytes` projects with an
    empty mapping. Raising the cap again would leave that test passing, but the run-input CHECK
    still fails a projection over 4 MiB at insert.
- **#14:** `hx-history="false"` on every container that renders a secret (the reveal and the
  import form). A page test asserts the attribute.

## Focused checks (B1)

- Tests: `cargo test --lib --` with filters `webhook`, `verifiers`, `ingress`, `trigger_admission`,
  `external_trigger`, `webhook_deliveries`, `ui_triggers`, `triggers_admin`, `pages::`,
  `change_watch_worker`, `webhook_filter`.
- Then: fmt, clippy, `source_modules`, the integration boundary and the transport boundary,
  plus a grep of the log for every new test name.

## Gated decisions B1 (r2, author): answers to FC-P03-G1

D1 r1 stands, with no finding. D2 and D3 are revised as below; r1 text above is retained for
the record.

### D2 r2 (#3): the deferred backlog is bounded (FC-P03-F1)

Everything in D2 r1 stands. In addition:

- **Backlog cap at ingress.**
  - Ingress refuses a verified delivery with **429** while its trigger holds
    `MAX_UNSETTLED_WEBHOOK_DELIVERIES` (1,000) or more unsettled deliveries
    (`pending`, `retryable` or `processing`).
  - The check runs in the store's insert transaction, after the dedup lookup, so a duplicate of
    a stored delivery still gets its usual 202.
  - The count is bounded by the cap: `count(*)` over a `LIMIT 1000` subquery.
  - A new partial index `(company_id, trigger_id) WHERE status IN ('pending', 'retryable',
    'processing')` keeps the count from scanning settled history.
  - The provider sees 429 and retries on its own schedule. Stripe and Svix retry for days;
    GitHub does not retry, but its delivery log shows the failure.
- **Stated bound on deferred work:**
  - Per trigger, at most 1,000 unsettled deliveries.
  - Each delivery is claimed at most once per backoff: clamp(age/4, 15 s, 5 min). The backoff
    reaches 5 min within an hour.
  - Each is dead-lettered 24 h after `received_at`.
  - So one trigger costs at most about 4 claims a second at the start of a burst and about 3.3
    a second once the backlog has aged.
  - The soft overrun is the number of concurrent ingress requests for that trigger, which the
    ingress rate limiter already bounds. No lock is taken on the ingress path.
- **S1, adopted:**
  - The `defer` statement computes the 24-hour cut-off on the database clock:
    `CASE WHEN received_at <= clock_timestamp() - interval '24 hours' THEN 'dead_letter' ELSE
    'retryable' END`. One fenced statement, no read-then-write.
  - The dead-letter class is a new `deferral_expired` and the detail names the last refusal
    (`rate_limited` or `budget_exceeded`). The retryable class is a new `deferred`.
  - Both are added to `WebhookDeliveryErrorClass`, the `error_class_valid` CHECK and every
    reader. Per the learning, everywhere an existing class is stored or rendered gets the same
    sweep.
  - Webhook triggers have no failure counter or auto-pause on the delivery path (no writer of
    `consecutive_failures` or `backoff_until` there), so a deferral touches none.
- **Added verification:**
  - DB: with 1,000 unsettled deliveries on a trigger, the next new verified delivery gets 429
    and nothing is stored, while a duplicate of a stored one still gets 202. Once one settles,
    a new delivery is accepted.
  - DB: `defer` on a delivery older than 24 h dead-letters it as `deferral_expired`.

### D3 r2 (#4): activation and secret format (FC-P03-F2)

Everything in D3 r1 stands, with these rules made explicit:

- **Created status, for every creator:**
  - **UI create:**
    - provider-issued scheme (`StripeV1`): no secret is minted and the trigger is inserted
      `paused`;
    - other schemes: mint and insert `active`, as today.
  - **Blueprint import:** unchanged; every scheme is inserted `paused` with no secret.
  - **Resume:** already refused without a primary secret (`toggle_webhook`, and the `UPDATE`
    itself has `AND encrypted_primary_secret IS NOT NULL`). The message changes to "Set or
    generate a signing secret before activating this webhook".
- **Mint refused for provider-issued schemes:**
  - `mint_or_rotate_secret` refuses with BadRequest ("Stripe issues this trigger's signing
    secret; set it instead"). The check is in the adapter statement's own read of
    `verifier_kind`, so no caller can bypass it.
  - The UI hides "Rotate" on such triggers and shows only "Set signing secret".
- **Secret format** (domain `WebhookSigningSecret::parse(kind, raw)`):
  1. Trimming: leading and trailing ASCII whitespace (space, tab, CR, LF) is removed. Any
     remaining byte outside visible ASCII 0x21–0x7E is refused.
  2. Length: 16–256 bytes after trimming.
  3. Standard Webhooks: `whsec_` followed by standard base64 that decodes to 24–64 bytes.
  4. Stripe: `whsec_` followed by at least 16 characters.
  5. GitHub, Linear and Generic: no further rule.

  The error never echoes the input.
- **Verifier, strict:** `decode_standard_webhook_secret` no longer falls back to the raw
  string. It strips `whsec_` and decodes, and an undecodable secret matches nothing. Every
  stored Standard Webhooks secret decodes: minted ones always have, imports are validated, and
  there is no backward compatibility.
- **Added verification:**
  - Unit: the format table:
    - trimmed paste accepted;
    - interior space refused;
    - 15 bytes refused;
    - `whsec_` with non-base64 refused for Standard Webhooks;
    - base64 decoding to 16 bytes refused;
    - Stripe without the prefix refused.
  - DB and route:
    - a Stripe trigger created in the UI is `paused` with no secret;
    - rotate on it is refused;
    - resume is refused until a secret is set;
    - after setting it, resume works and a Stripe-signed request verifies.
  - The minting schemes keep their current tests.

### S1 notes (accepted consequences of D1)

- Within the retention window, a GitHub "Redeliver" of a stored delivery is a duplicate (202,
  no second run), because the body and signature are identical.
- After a delivery row is pruned, a captured GitHub delivery can be replayed once more. That
  costs one delivery per pruned row and is limited by the ingress rate.
- Neither can be closed without a signed timestamp, which GitHub does not send.

## B1 implementation notes (author)

- **Domain** — new `domain/workflow/webhook_signing.rs`:
  - `WebhookVerifierKind::provider_issues_secret` (StripeV1);
  - `WebhookSigningSecret::parse` (trim, then 16–256 visible ASCII plus the per-scheme rules);
  - `standard_webhooks_key` (strict `whsec_` plus base64 of 24–64 bytes);
  - `GenericVerifierConfig::parse` and `to_json` (header tokens of at most 64 characters stored
    lower-case, prefix of at most 32 visible characters, hex or base64, unknown fields refused);
  - `tolerance_seconds`; the tolerance constants moved here from the verifier adapter.
- **D1** — `adapters/webhooks/verifiers.rs`:
  - GitHub, Linear and Generic return `delivery_id: None` and keep their headers as display facts.
  - Linear always defers to the signed body `webhookTimestamp`, and
    `validate_deferred_json_timestamp` refuses a body without it. The `linear-timestamp` header
    is a display fact only.
  - Standard Webhooks uses the strict key, so an undecodable secret matches nothing.
  - Generic parses its configuration through `GenericVerifierConfig`.
  - `derive_idempotency_key` is unchanged.
- **D2:**
  - `ExternalAdmissionOutcome::Deferred(reason)`: `classify_external_result` maps
    `TriggerRateLimited`, `TriggerConcurrencyLimit` and `BudgetExhausted` to it. `note_refusal`
    records and counts it like a refusal, and the change-watch worker handles it as `Refused`.
  - `WebhookDeliveryQueue::defer` is one fenced CTE statement on the database clock. The new
    classes `deferred` and `deferral_expired` are added to the enum and the CHECK.
  - Constants: `MAX_UNSETTLED_WEBHOOK_DELIVERIES` (1,000), `MAX_WEBHOOK_DEFERRAL` (24 h) and the
    deferral backoff bounds (15 s to 5 min).
  - `store_authenticated` counts unsettled rows after a new insert (LIMIT bound + 1) and rolls back
    to `BacklogFull`, which ingress answers 429. A new partial index
    `workflow_webhook_deliveries_unsettled_idx` covers the count.
  - The ceiling query joins the firings ledger, and the ledger prune keeps rows of queued and
    running runs.
  - The worker settles `Deferred` through `defer` and emits `webhook_triggers_deferred_total`.
- **D3:**
  - `WebhookSecretManager::import_secret` and `mint_or_rotate_secret` share
    `replace_primary_secret`, which reads the scheme under the row lock and lets a closure choose
    or refuse the secret. Mint refuses for provider-issued schemes.
  - `ExternalTriggersAdminStore::import_webhook_secret`.
  - `create_webhook`:
    - a provider-issued scheme mints nothing and is inserted `paused`;
    - a Generic config is checked and canonicalized through `GenericVerifierConfig`;
    - `CreatedWebhookTrigger.plaintext_secret` is now an `Option`.
  - The schema already refuses an active trigger without a secret
    (`workflow_webhook_triggers_active_secret_check`), which backs the invariant.
  - Route `POST /ui/triggers/webhooks/{id}/secret` (`set_webhook_secret`, `no-store`; a refused
    secret is re-rendered with its reason and never echoed).
  - The create form has Generic fields (`generic_verifier_config`).
  - New page module `pages/trigger_webhook_signing.rs` holds the status badge, the rotate form
    (hidden for Stripe), the set-secret form (`hx-history="false"`, password input) and the
    Generic fieldset. It is a separate module because `pages/triggers.rs` is already over 1,000
    lines; B3 (#19) splits that file.
- **#7:** `MAX_PROJECTION_OUTPUT_BYTES` is 2 MiB, and the test pins both edges.
  - Residual: the bound workflow's own `max_context_bytes` (author-set) still limits run input;
    an input over it settles `ignored(schema_mismatch)`. This is a per-workflow choice and is
    documented.
  - The existing dead-letter test now reaches `ProjectedOutputTooLarge` with an amplifying mapping
    (32 copies of a 70 KB field).
- **#14:** `hx-history="false"` on the reveal and on the set-secret form, with test assertions.
- **Existing tests changed to the new contracts:**
  - Stripe secrets are set through `set_provider_secret` or `import_secret` instead of minted;
  - rate and ceiling outcomes are expected as `Deferred`;
  - the GitHub projection key is the content hash;
  - the UI reveal test uses GitHub;
  - the e2e Company B test asserts that rotate is refused, then sets the secret.
- **Docs:** `docs/workflow-operations.md` (verifier table, dedup rule, projection, backlog,
  provider-issued secrets, deferral, metrics) and the `docs/deploy.md` metric list.
- **Noticed, outside scope:** Stripe retries an event with a new `t=` timestamp. Without
  `idempotency_key_path` (for example `$.id`), each retry is a new delivery. The docs already
  recommend the path; this was the same before.

## Acceptance mapping (B1, actual)

| Criterion | Test (decisive assertion) | Evidence |
| --- | --- | --- |
| #1 an unsigned delivery header never splits a delivery | `webhook_delivery_fixes_tests::unsigned_delivery_headers_never_split_a_delivery` (GitHub and Generic count 1 with a second `duplicate:true`; Standard Webhooks with signed ids counts 2); `verifiers::tests::webhook_trigger_verifier_stripe_github_linear_and_generic` (`delivery_id` None, header kept as a fact) | b1-focused.txt |
| #1 Linear freshness only from the signed body | `verifiers::tests::linear_freshness_is_the_signed_body_timestamp` (a stale body with a fresh header gives `TimestampExpired`; no field gives `MalformedHeader`) | b1-focused.txt |
| #3 the ceiling counts only external-trigger runs; the ledger keeps active runs | `webhook_delivery_fixes_tests::the_company_ceiling_counts_only_external_trigger_runs` | b1-focused.txt |
| #3 a deferral is fenced, gives the attempt back, waits at least 15 s, and dead-letters after 24 h | `webhook_delivery_fixes_tests::deferred_deliveries_keep_their_attempts_and_expire_after_a_day` | b1-focused.txt |
| #3 competing claimants: nothing ignored, deferred with the attempt given back | `webhook_delivery_fixes_tests::competing_workers_defer_what_the_rate_limit_refuses` (2 completed, 3 retryable `deferred` with attempt 0); `external_triggers_tests::trigger_admission_spine_*` (5 concurrent callers give 2 admitted and 3 `Deferred(RateLimited)`) | b1-focused.txt |
| #3 the worker defers and never ignores | `webhook_trigger_worker::tests::rate_and_capacity_refusals_defer_and_never_ignore`; `trigger_admission::tests::*maps_rate_limit_concurrency*` | b1-focused.txt |
| F1 backlog bound | `webhook_delivery_fixes_tests::a_full_backlog_is_answered_429_while_duplicates_still_get_202` | b1-focused.txt |
| #4 secret format | `webhook_signing::tests::entered_secrets_are_trimmed_and_checked_for_their_scheme`; `verifiers::tests::undecodable_standard_webhooks_secrets_verify_nothing` | b1-focused.txt |
| #4 Stripe: never minted, set, verifies | `webhook_delivery_fixes_tests::stripe_secrets_are_set_never_minted` (DB plus ingress 202); `ui_triggers::tests::signing::stripe_triggers_wait_for_their_secret_and_generic_config_is_checked` (created paused, no reveal or rotate; rotate and activate give 400; a refused secret is not echoed; the trimmed paste is set with `no-store`; then active) | b1-focused.txt |
| #4 the UI authors the Generic config and it is checked | same route test (missing header refused with no row; stored config canonical); `webhook_signing::tests::generic_config_round_trips_and_refuses_what_cannot_verify` | b1-focused.txt |
| #7 the default projection fits the largest payload | `webhook_filter::tests::webhook_trigger_verifier_filter_bounds_and_projection` (1 MiB projects; over 2 MiB refused) | b1-focused.txt |
| #14 secret containers stay out of htmx history | `ui_triggers::tests::ui_triggers_authoring_*` (reveal attribute); route signing test (form attribute) | b1-focused.txt |
| Not exercised | Behaviour in a real browser for #14 (htmx history snapshot); real Stripe, GitHub and Linear senders | n/a |

## Focused checks (B1, actual)

- Migration: author DB reset and migrated after the schema change (`logs/b1-migrate.txt`).
- Focused tests: 541 passed, 0 failed (`logs/b1-focused.txt`). The first run had 7 expected
  contract failures, which were fixed as above (`logs/b1-first.txt`).
- fmt, clippy (`-D warnings`), integration boundary, `source_modules` and transport boundary all
  pass (`logs/b1-*.txt`).

## Investigation notes (author, B2), in progress

- **#5:**
  - `{{last_checked_iso}}` reads `ClaimedChangeWatcher.last_checked_at`
    (`domain/workflow/change_watch.rs` `resolve_expr`). Every commit sets
    `last_checked_at = clock_timestamp()`; in `change_watchers.rs` that is `settle_admitted_on`
    ≈258, `settle_role_refusal_on` ≈360, and the no-change, summary, refusal and failure commits.
  - The cursor advances only through `COALESCE(next_cursor, cursor_value)`:
    - batched: in `settle_admitted_on` (applied only on admission) and in
      `commit_no_change_or_seed`;
    - per item: in `commit_poll_summary`, with
      `advance_cursor = !overflow && no refusal && !had_transient` (worker ≈1047).
  - The worker's `now` is taken at the start of `process_watcher`, before the fetch.
- **#13:**
  - `resolve_query_template` substitutes raw `to_rfc3339()` values (with `+00:00`) and the raw
    cursor.
  - Spec operations pass the resolved object to `compile_operation_request`, which encodes query
    values. Raw HTTP operations use `HttpRequest::parse(resolved_query)` with `path` as written,
    so the raw request path is the only URL string a placeholder can land in.
- **#2:**
  - `fetch_owned_http` (`adapters/workflow_change_watch.rs` ≈74) builds the guarded client for
    `initial.origin`, re-reads (`fresh`), then sends to `fresh.origin`.
  - `PreparedWatcherHttp {origin, secret, request}` has no connection id.
- **#2 (continued):**
  - The workflow HTTP tool has the same pattern: `adapters/workflow_http/mod.rs` `invoke` ≈134
    builds the client for the first `connection.origin`, re-reads, and sends to the second.
  - The integration executor (`adapters/integrations/execution/http.rs`) keeps one origin with
    its client (`HttpCall`).
  - Six `guarded_http::client` callers in total.
  - Plan: the client carries its pinned origin, and every send refuses any other origin. That
    fixes the pattern at its root for every caller.
- **#6:**
  - `HttpCall::call` maps every send error to `Unavailable` (so the watcher treats it as
    transient) and passes `MAX_HTTP_RESPONSE` (32 KiB). `ProviderData::from_redacted` caps data at
    64 KiB.
  - `ExecutionContext` is constructed in two production places
    (`integration_authority.rs` ≈384 and `change_watch_fetch.rs` ≈919, `watcher_execution_context`).
- **#9:** `blueprint_apply/triggers.rs` `update_watcher` (≈241) rewrites every field and touches
  neither the baseline, digest, cursor, seen items nor the lease. The plan diff
  (`application/blueprint/plan/triggers.rs` ≈203) builds `ChangeWatcherChanges` with
  `Change::of` (`Some` only when a value differs).
- **#11:** `CHANGE_WATCH_BATCH = 8`; `run_once` processes the claimed watchers in sequence, and
  each `process_watcher` heartbeats only its own lease. `batch_limit` also bounds the reaper.
- **#12:**
  - `watcher_backoff_seconds` = max(30·2ⁿ capped at 1 h, Retry-After); the reaper uses the same
    formula in SQL.
  - `classify_http_status` treats 401 and 403 as `AuthExpired`.
  - Retry-After is parsed in `guarded_http.rs` ≈230.
- **#8:** CHECK `max_seen_items` 100–100,000; Blueprint parse ≈1231 uses the same range. The UI
  create path leaves it at the default (10,000).
- **#17:**
  - The route `dry_run_watcher` renders any non-NotFound error's text.
  - `dry_run_watcher_with_fetcher` maps fetch errors to `BadRequest("Dry-run fetch failed:
    {err}")`, which can carry raw internal text.
  - `WorkflowServices::dry_run_watcher` (`infra/workflow/services.rs` ≈88) has no limiter.

## Gated decisions B2 (r1, author)

### D4 (#5): a source watermark separate from `last_checked_at`

- **Schema.** New column `workflow_change_watchers.source_watermark_at timestamptz NULL`.
  `last_checked_at` keeps recording every poll, for display only.
- **Port.**
  - `BatchedWatchPollCommit.source_watermark: DateTime<Utc>`. A batched commit is applied only
    when the poll was recorded (admitted, no change, or seeded), so it always advances.
  - `WatchPollSummaryCommit.source_watermark: Option<DateTime<Utc>>`, which is `Some` under
    exactly the rule that advances the cursor (no overflow, no refusal, no transient error).
  - The commits write `source_watermark_at = COALESCE($w, source_watermark_at)`. Refusal and
    failure commits never touch it.
- **Value:** the worker's `now`, taken before the fetch, so changes made between the upstream
  read and the commit are read again next time and never skipped.
- **Template:** `{{last_checked_iso}}` reads `source_watermark_at`
  (`WatchTemplateContext.last_checked_at` is renamed `source_watermark`). Until the first
  recorded poll it is `now`, as before.
- **Invariant:** the watermark never passes a poll whose items were not all recorded.
- **Verification:**
  - worker unit (mock queue): a transient failure, a refusal and an overflow leave the watermark
    unchanged; a recorded poll sets it to the pre-fetch time;
  - DB: a failure commit leaves `source_watermark_at` while `last_checked_at` advances;
  - domain: the template renders the watermark.

### D5 (#9): redefining what a watcher watches reseeds it, fenced against an in-flight poll

- **Decision:** `ChangeWatcherChanges::redefines_source()` is true when the source kind,
  connection, operation, query template, diff mode or diff config changes. When it is,
  `update_watcher` does the following in the same transaction:
  - clears `baseline_seeded_at`, `last_snapshot_digest`, `cursor_value` and
    `source_watermark_at`;
  - deletes the watcher's `watch_seen_items`;
  - clears `lease_owner_worker_id`, `lease_generation` and `lease_expires_at`. Every commit is
    fenced on worker, generation and expiry, so an in-flight poll's commit then fails closed and
    cannot write old-source state;
  - sets `next_check_at = clock_timestamp()`, so the next poll reseeds promptly.
- **Behaviour after a reseed:** the watcher behaves exactly as if newly created with the new
  definition. `seed_without_firing` decides whether the first poll fires.
- **Preview:** the update operation's preview carries the callout "Redefines the source: the
  baseline, cursor and seen items are reset, and the next poll seeds again".
- **Verification:**
  - DB: an update that changes `operation_name` clears all four fields and the seen items;
  - DB: a lease-held commit after the update returns `false` (fenced) and writes nothing;
  - DB: an update that changes only `max_runs_per_poll` keeps the baseline;
  - plan unit: the callout is present only for redefining changes.

### D6 (#11): claim one watcher at a time

- **Decision:**
  - `CHANGE_WATCH_BATCH` becomes 1, so a worker holds a lease only on the watcher it is working
    on, and that lease is heartbeated through the fetch.
  - The reaper gets its own `CHANGE_WATCH_REAP_BATCH` (64) instead of sharing `batch_limit`.
  - Throughput is unchanged: claims were already processed in sequence. A full batch that made
    progress still returns `MoreWaiting`, so the next watcher is claimed immediately.
- **Invariant:** no claimed watcher waits behind another watcher's fetch, so one tenant's slow
  endpoint can never expire another tenant's lease.
- **Verification:** worker unit test. Two due watchers; the first fetch outlasts the lease
  duration (short lease, live heartbeat). The second is claimed only after the first commits,
  and neither is charged a failure.

### D7 (#2): the guarded client is pinned to the origin it resolved, and refuses any other

- **Decision:**
  - `guarded_http::client` returns `PinnedClient { client, origin }`. Every send function takes a
    `PinnedClient` and refuses with `AppError::Forbidden("HTTP destination changed after
    resolution")` when the request's origin differs from the pinned one.
  - All six callers move to the new type.
  - The two re-read sites (the watcher's `fetch_owned_http` and the workflow HTTP tool's
    `invoke`) then fail closed when the re-read connection has another origin: as a permanent
    config error for the watcher, and as a failed action for the tool.
  - The watcher's re-read also requires the same connection id (`PreparedWatcherHttp` gains
    `connection_id`).
- **Invariant:** no request leaves through a guarded client to a host other than the one whose
  addresses it resolved and checked.
- **Verification:**
  - unit: sending through a pinned client to another origin is `Forbidden` and makes no request;
  - DB: the watcher re-read with a renamed or swapped connection gives `PermanentConfig` and no
    request reaches the other origin's local listener;
  - the workflow HTTP tool's existing tests still pass.

### D8 (#13): timestamp format and placeholder encoding

- **Decision:**
  - `{{now_iso}}` and `{{last_checked_iso}}` render as second-precision UTC with `Z`
    (`2026-12-09T09:00:00Z`). Before this they used the watcher's timezone with sub-second
    precision; `{{today}}` and its offsets keep the timezone.
  - `resolve_query_template` gains a placeholder mode:
    - `Values` (structured arguments: spec operations, MCP and integration watchers) substitutes
      raw values. A spec operation's `compile_operation_request` encodes them.
    - `RawRequest` (raw HTTP operations) percent-encodes, as an RFC 3986 component (only
      unreserved characters kept), every placeholder embedded in the top-level `path` string. A
      `path` that is exactly one placeholder (for example a next-page cursor path) is left raw.
  - The worker resolves both forms. `ChangeWatchFetchRequest` carries `resolved_query` and
    `resolved_raw_request`, and the fetch adapter uses the latter only for raw (non-spec) HTTP
    operations. The dry run does the same.
- **Verification:**
  - domain unit: the timestamp format; an embedded cursor with `+/=` and a timestamp in `path`
    are encoded; a whole-placeholder `path` is not; `Values` mode is unchanged;
  - DB: a raw GET watcher's request reaches a local listener with a correctly encoded query.

### D9 (#6): integration watchers get their own response bound, and a size failure is permanent

- **Decision:**
  - `ExecutionContext` gains `pub(crate) response_bound: ResponseBound`:
    - `Action`: 32 KiB HTTP and 64 KiB data, as today;
    - `Watcher`: 1 MiB, the documented watcher bound.
  - `watcher_execution_context` sets `Watcher`, and the action path sets `Action`.
  - `HttpCall` passes the bound to the guarded send. An oversized response maps to
    `IntegrationError::Limit` (the watcher already maps that to `PermanentConfig`); other send
    failures stay `Unavailable`.
  - MCP results and `ProviderData` take the same bound through
    `ProviderData::from_redacted_within(value, bound)`.
- **Invariant:** an action's model-facing result stays at 64 KiB; only the watcher path, whose
  data never reaches a model directly (the diff engine bounds what runs receive), reads up to
  1 MiB.
- **Verification:**
  - unit or DB: a 150 KiB integration list reaches the watcher whole;
  - a response over 1 MiB gives `PermanentConfig` (`config_error`), not a transient error;
  - the action path still refuses over 32 KiB.

### Routine for B2 (not gated)

- **#8:** CHECK `max_seen_items` 500–100,000, with the same range in the Blueprint parse. The
  existing prune test is extended: the next poll reports no change.
- **#12:**
  - `watcher_backoff_seconds(n, retry_after, check_interval)` = max(check_interval,
    min(30·2ⁿ, 1 h), min(Retry-After, 1 h)), with the same formula in the reaper SQL.
  - A 403 that carries a Retry-After counts as rate limited, not auth expiry.
  - `guarded_http` derives Retry-After from `x-ratelimit-remaining: 0` plus
    `x-ratelimit-reset` (Unix seconds, at most 1 h ahead) when the header is absent.
- **#17:**
  - The dry-run fragment shows only user-actionable errors: config, auth, upstream status and
    rate limit, each with a fixed message.
  - Transient and internal failures are logged with the watcher id; transient ones are shown as
    "The upstream could not be reached", and database or cipher errors propagate as the
    sanitized 500.
  - An in-memory limiter in `WorkflowServices` allows one dry run per watcher per 10 s and two
    concurrent per company. It is per process and bounded to 4,096 keys, like the ingress
    limiter.

## Focused checks (B2, planned)

- Tests with filters `change_watch watcher workflow_change_watch change_diff guarded_http
  workflow_http integrations::execution blueprint triggers ui_triggers`, plus the full lint set.

## Gated decision B1 addendum (r1, author): answer to FC-P03-F3

### D10 (#7): ingress refuses, with 413, a payload the bound workflow cannot take as input

- **Facts:**
  - A run's input is checked against the bound workflow's `max_context_bytes`
    (`compiler/compile.rs` `validate_input`, from `definition.limits`). A refusal at admission
    is `BadRequest`, which settles as `ignored(schema_mismatch)` after the 202.
  - The limit belongs to the immutable workflow version; a binding's current
    `configuration_revision` names the version through `workflow_binding_revisions.version_id`.
  - The starter template sets 64 KiB, while the trigger payload default is 256 KiB.
- **Decision:**
  - New column `workflow_versions.max_context_bytes integer NOT NULL`, CHECK 1–1,048,576 (the
    run CHECK's range). It is written at every version insert (`definitions.rs` publish,
    `native_mcp/registry.rs` and the four raw test inserts) from the compiled definition's
    limit. Versions are immutable, so it never goes stale.
  - `resolve_active_endpoint` joins the trigger's binding, its current revision and the version,
    and returns `effective_payload_bytes`:
    - with the default input mapping (`{}`):
      `LEAST(max_payload_bytes, max_context_bytes - DEFAULT_PROJECTION_ENVELOPE_BYTES)`;
    - otherwise `max_payload_bytes`.
  - Ingress answers a payload over the effective limit with **413** ("Webhook payload exceeds
    the workflow's input limit") and stores nothing, so the sender sees the failure.
  - `DEFAULT_PROJECTION_ENVELOPE_BYTES = 2,048` (domain `webhook_filter`) bounds the default
    projection's `meta` and wrapper. A unit test pins it against the largest meta (64-character
    slug, 256-byte idempotency key, timestamp and id).
  - The raw-byte check is conservative: serializing parsed JSON never produces more bytes than
    the valid JSON it came from.
  - Always current: a rebinding or a new version takes effect on the next request, with no
    write-path coupling and no cache.
- **Residual (stated):** with a custom `input_mapping`, the projected size depends on the
  mapping. A projection over the workflow's limit still settles `ignored(schema_mismatch)` after
  the 202. The webhook **Test trigger** dry run already reports it (`schema_valid: false`); it
  is documented as the author's responsibility.
- **Verification (the finding's scenario, end to end in the DB):**
  - starter-like workflow (`max_context_bytes` 65,536), default trigger (256 KiB), default
    mapping: an 80 KiB body gets 413 and no delivery row; a 60 KiB body gets 202 and is admitted
    (completed with a run);
  - unit: the envelope bound;
  - publishing writes the column (existing publish tests plus an assertion).

## Gated decisions r2 (author): answers to FC-P03-F4, F5 and F6, with S3

### D10 r2 (#7, FC-P03-F4): ingress runs the same input check admission runs

- **Decision (replaces the raw-byte rule of r1):**
  - `resolve_active_endpoint` also returns the trigger's `filter_rules`, `input_mapping` and the
    bound version's `max_context_bytes`. These come from a LEFT JOIN to the binding, its current
    configuration revision and the version, through the new immutable column
    `workflow_versions.max_context_bytes` (NOT NULL, CHECK 1–1,048,576, written at every version
    insert).
  - After the JSON parse and the idempotency key, and only when the filter rules match, ingress
    builds the projection exactly as the worker will:
    - `project_webhook_input` with the trigger's mapping;
    - meta with the slug, `received_at` (the same value later stored), a delivery id of
      identical length (a nil UUID; the real one is assigned at insert) and the derived
      idempotency key.
  - It then runs `domain::workflow::context::validate_context_value` with
    `ContextLimits { output_bytes: max_context_bytes, work_nodes: MAX_WORK_NODES }`. That is the
    same function, with the same limits, that admission's `validate_input` runs: bytes of the
    serialized value, nodes and depth.
  - A projection or context size failure (`ProjectedOutputTooLarge` or a context `Limit`) is
    answered **413** ("Webhook payload exceeds the workflow's input limit") and nothing is
    stored. Any other projection error is left to the worker as today (dead-letter as
    `invalid_payload`).
  - This covers custom mappings as well as the default.
  - The amplifying-mapping dead-letter test becomes a 413 test. `ProjectedOutputTooLarge` can
    still reach the worker only if the trigger's mapping changes between ingress and the claim.
- **Stated cases:**
  - **No current revision or version** (LEFT JOIN gives NULL): ingress skips the context check,
    and admission refuses as it does today. Bindings always carry a current revision, so this
    occurs only while one is being torn down.
  - **Rebinding window:** the limit is read at ingress and enforced again at admission, up to 24
    hours later with deferral. A delivery whose binding is reconfigured to a smaller limit in
    between settles `ignored(schema_mismatch)` and is visible in the inspector.
  - **Input schema mismatches** (the workflow's own `input_schema`) still settle after the 202.
    They are the author's contract, outside #7, and the webhook Test trigger reports them.
- **Verification:**
  - DB, the finding's scenario end to end: a starter-like 64 KiB workflow, a default trigger,
    an 80 KiB body gets 413 and no row; a 60 KiB body gets 202 and a completed run;
  - DB: a body of 70,000 one-character array elements under the byte limit gets 413 for nodes;
  - DB: a filtered-out large body is stored and ignored, not refused;
  - the amplifying-mapping case gets 413.

### D5 r2 (#9, FC-P03-F5): row first, then seen items

- **Statement order** in `update_watcher` when the update redefines the source:
  1. the watcher `UPDATE` (clearing the baseline, digest, cursor, watermark and lease, and
     setting `next_check_at`), which takes the row lock;
  2. then `DELETE FROM watch_seen_items`.
- **Why this order is sufficient:** every commit runs its fenced watcher `UPDATE` first and
  rolls back on zero rows (for example `commit_no_change_or_seed` ≈766–797).
  - If the commit holds the row: the redefining update waits. Its later `DELETE` sees the
    commit's seen items and removes them (READ COMMITTED; a new statement snapshot after the
    wait).
  - If the update holds the row: the commit's fenced update fails after the wait, and the commit
    rolls back.
- **Competing test (DB), both orders:**
  - a transaction performs the fenced watcher update and a seen-item insert, holds them, and
    the Blueprint apply that redefines the watcher queues on the row (`pg_stat_activity`
    lock wait); after the hold commits, no seen item remains and the baseline is cleared;
  - after a redefining apply, a commit with the old lease returns `false` and writes no seen
    items.

### D7 r2 (#2, FC-P03-F6): `PinnedClient` is the only way to send

- **Correct count, eight construction sites:**
  - seven callers of `guarded_http::client`: `workflow_change_watch.rs`, `workflow_http/mod.rs`,
    `integrations/spec_import.rs`, `integrations/catalog.rs`, `integrations/oauth_engine/http.rs`,
    `integrations/execution/http.rs` and `integrations/gateways/mod.rs`;
  - one caller of `resolve_client`: `protocols/chat_kit/http.rs`.

  Four of them (spec fetch, directory, OAuth and chat delivery) build requests on the raw client
  with their own URL.
- **Decision:**
  - `guarded_http::client` and `resolve_client` return
    `PinnedClient { client: reqwest::Client (private), origin }`. There is no accessor for the
    inner client.
  - `PinnedClient::request(method, url)` parses the URL and returns the `reqwest::RequestBuilder`
    only when the URL's origin (scheme, host and effective port, compared as `url::Origin`)
    equals the pinned origin. Otherwise it is `AppError::Forbidden("HTTP destination changed
    after resolution")`, and the per-module callers map that to their own refusal.
  - `get` and `post` are shorthands.
  - `send`, `send_authenticated` and `send_authenticated_for_watcher` take `&PinnedClient` plus
    the request's origin, and build the URL through `request`. The re-read sites therefore fail
    closed when the fresh origin differs, and the watcher also compares connection ids.
  - All eight sites migrate.
  - Redirects are already disabled (`policy.rs` `Policy::none()`).
  - The one remaining escape is `RequestBuilder::build_split`, a deliberate act. It is noted in
    the type's documentation and searched for in the review.
- **Verification:**
  - unit: `request` to another host, scheme or port is refused (no request leaves the process);
    the same origin with another path is accepted; a default port given explicitly is treated as
    equal;
  - DB: the watcher re-read with a swapped connection is a permanent config error;
  - the existing callers' tests pass.

### S3 adopted

- **D8:** only `{{cursor}}` as the whole `path` stays raw. Any other placeholder in `path`,
  including a whole-string one, is component-encoded.
- **D9:**
  - the bounded send reports an oversized response as a typed `GuardedSendError::TooLarge`
    (other failures `GuardedSendError::Failed(AppError)`), not as error text;
  - `ResponseBound` variants are named by size: `Standard` (32 KiB HTTP / 64 KiB data) and
    `Extended` (1 MiB), so the integrations module carries no workflow word;
  - `scripts/integration-boundary.py` runs right after D9's edits.

## B1 correction round R2 (author): FC-P03-F3 resolved by D10 r2

- **Schema:** `workflow_versions.max_context_bytes integer NOT NULL` with CHECK 1–1,048,576.
- **Written at every insert:**
  - publish (`definitions.rs` `insert_version`) and the native MCP broker
    (`native_mcp/registry.rs`), both through
    `application::workflow::publication::version_context_limit(bundle)`
    (`compiled().graph().context_limits().output_bytes`);
  - the four raw test inserts (`department_workspace_tests`, `building_events_tests`,
    `department_workspace_building_tests`, `tests.rs` cross-company copy).
- **Endpoint lookup:** `resolve_active_endpoint` LEFT JOINs the binding, its current
  `configuration_revision` row and the version, and returns `filter_rules`, `input_mapping` and
  `max_context_bytes: Option<usize>` on `ResolvedWebhookEndpoint`.
- **Ingress:** `exceeds_workflow_input` (`adapters/webhooks/ingress.rs`) runs after
  verification, rate limiting, the JSON parse and the idempotency key. When the filter matches,
  it builds the worker's projection and runs `validate_context_value` with
  `ContextLimits { output_bytes: limit, ..default }`.
  - On `ContextError::Limit` or `ProjectedOutputTooLarge` it sets
    `AuthenticatedWebhookDelivery.over_input_limit`.
  - `store_authenticated` rolls back only a new insert to `InputTooLarge` (413). A duplicate
    never reaches that branch, so it keeps its 202.
- **Meta lengths:**
  - `received_at` at ingress keeps nanoseconds while the stored value keeps microseconds, so
    chrono's automatic precision makes the ingress string at least as long;
  - the delivery id is a nil UUID of the same length;
  - the idempotency key is the same.
- **Tests:**
  - `webhook_delivery_fixes_tests::a_payload_the_workflow_cannot_take_is_refused_at_ingress`
    (the finding's scenario: 64 KiB workflow, 256 KiB trigger; an 80 KiB body gets 413 and no
    row; a 60 KiB body gets 202 and a completed run);
  - `ingress_checks_nodes_and_leaves_filtered_deliveries_to_the_filter` (70,000 elements under
    the byte limit give 413; a filtered-out one is stored and `ignored(filter_not_matched)`);
  - `publishing_records_the_version_input_limit`;
  - the existing amplifying-mapping dead-letter test now changes the mapping after ingress.
- **Docs:** the projection paragraph in `docs/workflow-operations.md`.
- **Checks:** author DB reset and migrated (`logs/b1r2-migrate.txt`). Focused tests with the
  extra filters `definitions publication department_workspace building_events native_mcp`:
  949 passed, 0 failed (`logs/b1r2-focused.txt`). fmt, clippy, integration boundary,
  `source_modules` and transport boundary all pass (`logs/b1r2-*.txt`).

## B2 implementation notes (author)

Decisions as gated (G5): D4 r1, D5 r2, D6 r1, D7 r2, D8 r1+S3, D9 r1+S3, and routine #8, #12 and
#17. Departures from the gate text are listed at the end.

- **D7 (#2):**
  - `adapters/guarded_http.rs`: `PinnedClient { client (private), origin: url::Origin }` with
    `request`, `get` and `post`. A URL whose origin differs gets `AppError::Forbidden("HTTP
    destination changed after resolution")`.
  - `client` and `resolve_client` return it. `send`, `send_authenticated` and `send_bounded`
    take `&PinnedClient`; `PinnedClient::for_test` exists for loopback fixtures.
  - The eight sites migrated:
    - `workflow_change_watch.rs`;
    - `workflow_http/mod.rs`;
    - `integrations/{spec_import, catalog, oauth_engine/http, execution/http, gateways/mod}.rs`;
    - `protocols/chat_kit/http.rs`.

    The OAuth scripted test client is pinned through `ScriptedEndpoints::pinned`.
  - The watcher re-read: `PreparedWatcherHttp.connection_id`, compared in
    `same_connection(initial, refetched)` (`adapters/workflow_change_watch.rs`).
  - `rg build_split src`: only the doc comment mentions it.
- **D9 (#6) + S3:**
  - `application/integrations/execution.rs`:
    - `ExecutionContext.response_bound: ResponseBound::{Standard, Extended}`;
    - `http_body_bytes` is 32 KiB or 1 MiB; `data_bytes` is 64 KiB or 2 MiB;
    - `ProviderData::from_redacted_within`.
  - Integration authority sets `Standard`; `watcher_execution_context` sets `Extended`.
  - `HttpCall` and `McpCall` carry the bound. `guarded_http::send_bounded` (renamed from
    `send_authenticated_for_watcher`) returns `GuardedSendError::{TooLarge, Failed(AppError)}`.
    `HttpCall` maps `TooLarge` to `IntegrationError::Limit`, which the watcher already maps to
    `PermanentConfig`.
  - `scripts/integration-boundary.py` passed right after the edit.
- **D6 (#11):** `CHANGE_WATCH_BATCH = 1`; `CHANGE_WATCH_REAP_BATCH = 64` is passed to the reaper.
- **D4 (#5):**
  - schema: `workflow_change_watchers.source_watermark_at timestamptz NULL`;
  - `BatchedWatchPollCommit.source_watermark` is the worker's `now` at every batched site
    (8 sites);
  - `WatchPollSummaryCommit.source_watermark = records_everything.then_some(now)`, with the
    same condition as the cursor advance;
  - writes: `settle_admitted_on` and `commit_no_change_or_seed` set it, and
    `commit_poll_summary` uses `COALESCE`. The refusal and failure commits do not touch it.
  - The claim returns it, and `WatchTemplateContext.source_watermark` replaces
    `last_checked_at`. The dry run reads it too.
- **D8 (#13) + S3:**
  - `domain/workflow/change_watch.rs`: `{{now_iso}}` and `{{last_checked_iso}}` are formatted
    `%Y-%m-%dT%H:%M:%SZ`;
  - `ResolvedWatchQuery { values, raw_request }` comes from `resolve_watch_query`. In
    `raw_request`, every placeholder in the top-level `path` is RFC 3986 component-encoded,
    except a path that is exactly `{{cursor}}`.
  - `ChangeWatchFetchRequest.resolved_query` and the dry-run mode carry `ResolvedWatchQuery`.
    `load_read_only_http_op_on` validates the schema on `values`, compiles spec operations from
    `values` and parses raw operations from `raw_request`. MCP, integration and owned MCP calls
    get `values`.
- **D5 (#9) r2:**
  - `ChangeWatcherChanges::redefines_source()`;
  - `blueprint_apply/triggers.rs` `update_watcher`: one `UPDATE` (taking the row lock) clears the
    baseline, digest, cursor, watermark and lease, and sets `next_check_at = now` under `$17`;
    then `DELETE FROM watch_seen_items`;
  - preview callout: "Redefines the source: the baseline, cursor and seen items are reset, and
    the next poll seeds again". The imported-webhook callout now says "set the provider's
    signing secret or generate one" (D3 wording).
- **#8:**
  - `MIN_WATCHER_SEEN_ITEMS = 500` in the domain, with a const assert that it equals
    `MAX_WATCHER_ITEMS_PER_POLL`;
  - the Blueprint parse uses it; schema CHECK 500–100,000;
  - the tests' 100 caps are raised to 500.
- **#12:**
  - `watcher_backoff_seconds(n, retry_after, check_interval)`, and the reaper SQL takes
    `GREATEST(check_interval_seconds, …)` at both sites;
  - `classify_http_status`: a 403 with a retry hint is `RateLimited`;
  - `guarded_http::retry_after_secs(headers, now)` falls back to `x-ratelimit-remaining: 0` plus
    `x-ratelimit-reset`.
- **#17:**
  - `application/workflow/watcher_dry_run_limit.rs` `WatcherDryRunLimiter`: 10 s per watcher,
    2 concurrent per company, 4,096 watcher keys, and an RAII permit;
  - it lives in `WorkflowServices.dry_run_limiter`, checked in `dry_run_watcher`; a refusal is
    a `BadRequest` with a fixed message;
  - `dry_run_fetch_error` logs every failure with the watcher id;
  - the route renders only `BadRequest`; everything else propagates as the sanitized error.

### Departures from the gate text (for review)

- **#17, messages:** the gate said "a fixed message" for the config, auth and rate-limit
  classes. The implementation shows `Dry-run fetch failed: {error}` for those three and a fixed
  line only for `Transient` and `Cancelled`.
  - **Why:** every `PermanentConfig`, `AuthExpired` and `RateLimited` text is written by our own
    adapters. Checked sources: `workflow_change_watch.rs` classifiers, `map_prepare_error` and
    `map_mcp_error` (the MCP adapter's `failed(&str)` texts are fixed strings), and the fetch
    prepare path's own `AppError` messages.
  - The finding's fix direction is "map only user-actionable variants". The sandbox and
    operation refusals are the action the author needs; two existing tests assert "sandbox".
  - Internal text (database, cipher, transport) reaches only `Transient`, which is hidden.
- **D9, data bound:** the gate named `Extended` as 1 MiB. The HTTP body is 1 MiB, as gated. The
  `ProviderData` bound is 2 MiB, because the body travels inside `{status, headers, body}` and
  a JSON string body's escaping can grow it. With 1 MiB here, a body near 1 MiB that the
  owned-connection watcher accepts would be refused for a connected app.
- **D7, DB test:** the gate asked for "DB: the watcher re-read with a swapped connection is a
  permanent config error". There is no seam between the first read and the re-read (both happen
  inside one `fetch_owned_http` call, with DNS resolution between them), so a database test
  cannot swap the row in that window. Stand-ins:
  - the comparison is extracted (`same_connection`) and unit-tested;
  - `send_bounded` through a client pinned to origin A, with a request for origin B, is refused
    with no connection reaching B's listener;
  - `PinnedClient::request` is refused for another host, scheme and port.
- **D9, integration path:** there is no light seam to drive `HttpCall` (it needs a full
  `AuthorizedInvocation`). Stand-ins:
  - `send_bounded` returns a 150 KiB body whole under the 1 MiB bound and `TooLarge` under
    32 KiB;
  - `ProviderData` bounds by context.

  The `HttpCall` wiring (`self.bound` into both) is checked by reading the code.

## Acceptance mapping (B2, actual)

| Item | Decisive test (assertions) | What a stand-in leaves unproved |
| --- | --- | --- |
| #5 / D4 | `workflow::tests::change_watch_fixes_tests::the_source_watermark_moves_only_with_recorded_polls` (real worker, queue, fetcher, admission):<br>- the seeding poll sets `source_watermark_at`;<br>- a 503 poll keeps it while `last_checked_at` advances;<br>- an overflow poll (5 items, 1 run allowed) keeps it;<br>- a poll with room for every change moves it;<br>- each request's `since=` equals the stored watermark;<br>- a no-change poll moves it;<br>- a refused poll (binding paused) keeps it while `last_checked_at` advances. | Mid-poll per-item refusal (a rate limit on a later item) is not exercised separately; it shares `records_everything` with overflow. |
| #13 / D8 | `domain::workflow::change_watch::template_tests::*` (Z format at second precision regardless of timezone; watermark or now; `path` placeholders encoded, `+/=` and `:` included; headers and `values` raw; a whole `{{cursor}}` path raw; a whole `{{now_iso}}` path encoded). DB: the watermark test above asserts the query the listener received (`since=…%3A…Z`). | |
| #2 / D7 | `adapters::guarded_http::tests::a_pinned_client_requests_only_its_own_origin` (other host, scheme, port and metadata IP refused; explicit default port accepted); `…::bounded_sends_stay_on_the_pinned_origin_and_type_an_oversized_body` (origin B's listener sees 0 connections); `adapters::workflow_change_watch::tests::the_re_read_must_be_the_resolved_connection`. The callers' existing tests (workflow_http, oauth, catalog, spec_import, gateways, chat_kit, slack, teams, whatsapp, manifest_pack) pass. | No DB test swaps the connection between the first read and the re-read (no seam; see departures). |
| #6 / D9 | `application::integrations::execution::tests::provider_data_is_bounded_by_the_context` (150 KiB refused under `Standard`, accepted under `Extended`; a 1 MiB body fits, 2 MiB does not); `guarded_http` bounded-send test (150 KiB whole under 1 MiB; `TooLarge` under 32 KiB). | `HttpCall` end to end through the gateway (no seam; wiring checked by reading the code). |
| #11 / D6 | `change_watch_fixes_tests::a_slow_watcher_never_holds_another_watchers_lease`: a 1.5 s fetch against a 1 s lease with a 200 ms heartbeat. After tick 1, exactly one watcher is polled and neither holds a lease; after tick 2, both are seeded with 0 failures. Run with `with_batch_limit(2)`, the test fails (`!one.1 && !two.1`): the unclaimed-but-leased watcher is left behind. | |
| #9 / D5 r2 | `department_tests::blueprint_watcher_reseed::blueprint_watcher_reseed_on_a_new_source_and_keep_state_otherwise`:<br>- a `max_runs_per_poll` change keeps everything and has no callout;<br>- an operation change shows the callout and clears baseline, digest, cursor, watermark, lease and seen items, and makes the watcher due;<br>- `commit_no_change_or_seed` with the old lease returns `false` and writes nothing.<br>`…::blueprint_watcher_reseed_waits_for_a_commit_holding_the_row_and_clears_its_items` (competing order: a held fenced update plus a seen-item insert; the apply is observed waiting on a lock in `pg_stat_activity`; after the release, state is reseeded with 0 seen items). | |
| #8 | `change_watchers_tests::change_watch_worker_http_baseline_no_change_diff_skipped_removed_and_lru_prune` (a 500-item page leaves 500 seen items, and the next poll of the same page is `no_change`). The Blueprint parse and CHECK use the same floor. | |
| #12 | `application::workflow::change_watch::tests::a_failing_watcher_is_never_polled_faster_than_its_interval`; `workflow_change_watch::tests::a_403_with_a_retry_hint_is_a_rate_limit_not_an_expired_credential`; `guarded_http::tests::the_retry_hint_falls_back_to_the_rate_limit_reset`. | The reaper SQL's `GREATEST(check_interval_seconds, …)` is not separately asserted. |
| #17 | `change_watch_fixes_tests::dry_runs_hide_transient_detail_and_are_rate_limited` (a 502 gives exactly "The upstream could not be reached"; through `WorkflowServices`, a second dry run within 10 s is refused with no upstream request); `watcher_dry_run_limit::tests::*` (cooldown, per-company cap, permit release, 4,096-key bound). The existing sandbox tests still see the sandbox reason. | The route's propagation of non-`BadRequest` errors is not driven by a test (no way to inject a database error into the dry run). |

## Focused checks (B2, actual)

- **Fixture:** author DB `openbot_fc_p03_author`, reset and migrated (`logs/b2-migrate.txt`).
- **Focused tests:**
  `cargo test --lib -- change_watch watcher change_diff guarded_http workflow_http integrations blueprint triggers chat_kit oauth spec_import catalog gateways manifest_pack slack teams whatsapp messaging --skip cloudroom`
  gave 519 passed, 0 failed, 5 ignored (`logs/b2-focused.txt`).
  - The extra filters cover every `PinnedClient` caller (D7) and the Blueprint plan and apply
    (D5).
  - The first run (`logs/b2-first.txt`, before the new tests) failed four tests on old
    contracts, all fixed:
    - two dry-run sandbox assertions, fixed by the #17 mapping, which keeps adapter-written
      refusal text;
    - one watcher fixture with `max_seen_items` 100 (#8), with two more such fixtures found in
      the next run;
    - the e2e `Drained` asserts, which are now `MoreWaiting` (D6: a full batch of one).
- **Lints:** fmt, clippy `-D warnings`, integration boundary, `source_modules` and transport
  boundary all pass (`logs/b2-*.txt`).
- **Discrimination check (not retained as a test):** the D6 test run with `with_batch_limit(2)`
  fails as expected; the file was restored.

## Gated decisions B3 and B4 (r1, author)

B3 = #15 and #16 (delivery queries and inspector storage). B4 = #10 and #19, the #18 plan, and
S4. They are split because B3 changes two query protocols and a column (a small review), and B4
moves code across layers (a wide review). One gate round covers both.

### D12 (#15): no ranking over unbounded row sets on ingress or claim

- **Ingress prune.** The count bound uses an indexed boundary instead of `ROW_NUMBER()` over
  every retained row:
  - `boundary` = the trigger's row at `OFFSET max_dedup_rows` in
    `ORDER BY received_at DESC, id DESC` (the existing
    `workflow_webhook_deliveries_trigger_history_idx`, `LIMIT 1`);
  - victims = terminal rows (`completed`, `ignored`, `dead_letter`) at or before that boundary,
    `ORDER BY received_at ASC, id ASC LIMIT WEBHOOK_PRUNE_BATCH_LIMIT` (64);
  - the retention-age term leaves ingress. The periodic `prune_expired_deliveries` sweep (every
    5 min, `SKIP LOCKED`) already deletes by age.

  The ingress cost becomes one walk of at most `max_dedup_rows` index entries (default 10,000,
  at most 100,000), with no sort and no per-row window, plus at most 64 deletes. When fewer than
  `max_dedup_rows` rows exist the boundary is empty and nothing is deleted.
- **Not taken: moving the count bound into the periodic sweep.** Between sweeps a flooded
  trigger would grow past its bound at its ingress rate (up to 2,400 a minute). A global
  512-row batch every 5 minutes cannot keep up, so the sweep would need catch-up looping and a
  trigger-selection protocol. The indexed boundary keeps the bound exact with no new protocol.
- **Claim.** A new partial index
  `workflow_webhook_deliveries_company_claim_idx ON (company_id, available_at, id) WHERE status
  IN ('pending','retryable')`. The claim becomes:
  1. `due_companies`: a recursive loose index scan over that index, giving each `company_id`
     with pending or retryable rows (one index probe per such company);
  2. `candidates`: per company, a `LATERAL (… available_at <= clock_timestamp() AND
     attempt_count < max_attempts ORDER BY available_at, id LIMIT $3)`, ranked
     `ROW_NUMBER() OVER (PARTITION BY company_id …)` within that bounded set (at most
     companies × 64 rows);
  3. `locked`: as today, joining the delivery rows,
     `ORDER BY company_rank, available_at, id FOR UPDATE OF delivery SKIP LOCKED LIMIT $3`;
  4. `claimed` and the select: unchanged.
- **Cost.** Claim cost no longer depends on the backlog size B: it is O(C·log B + C·k) for C
  companies with pending rows and k = 64. Fairness is unchanged: each company's oldest due row
  is ranked first.
- **Invariants.**
  - No delivery is claimed twice (row locks and `SKIP LOCKED`, unchanged).
  - Ingress never deletes an unsettled row (terminal statuses only, unchanged).
  - A trigger's terminal rows beyond `max_dedup_rows` are removed at most 64 per insert, as
    today.
- **Verification (DB).**
  - The prune keeps exactly `max_dedup_rows` (set to 100) after 130 settled rows plus one
    insert, removes nothing below the bound, and never removes `pending` rows past the boundary.
  - Claim fairness: company A with 300 due rows and company B with 1 → one claim of 8 includes
    B's row first-ranked.
  - Competing claimants: two workers claim concurrently over 200 rows in 3 companies; the
    union has no duplicates and the counts add up. The existing competing test stays.
  - `EXPLAIN` of the claim on the test DB shows `workflow_webhook_deliveries_company_claim_idx`
    and no `WindowAgg` over the full due set. This is recorded in the logs as evidence, not as
    a test.

### D13 (#16): the inspector reads a preview stored at ingest

- **Schema.** `workflow_webhook_deliveries.payload_preview text NOT NULL`, CHECK
  `octet_length(payload_preview) <= 2048`.
- **Write.** Ingress computes it from the already parsed JSON with the inspector's existing
  sanitizer: `redact_json` with no secret, then `scrub_sensitive_keys`, then serialize and
  truncate to 512 bytes on a UTF-8 boundary. A body that is not valid JSON never reaches storage
  today (refused 400). The sanitizer moves from the admin adapter to `adapters/redaction.rs`
  (`sanitized_json_preview(value, max_bytes)`), shared by ingress, the inspector and the dry
  run. `AuthenticatedWebhookDelivery` gains `payload_preview: String`, inserted with the row.
- **Read.** The inspector's list query selects `payload_preview` and never `raw_payload`. The
  webhook dry run still reads one delivery's `raw_payload`, which is bounded by the per-trigger
  cap.
- **Cost.** Each delivery is redacted and serialized once, at ingress, where it is already
  parsed (bounded by the per-trigger `max_payload_bytes`), instead of on every inspector render.
  A render reads at most 50 × 512 bytes.
- **Invariant.** The preview is the same function of the payload as before, so no sensitive
  value the inspector previously hid can appear.
- **Verification (DB).**
  - A stored delivery's `payload_preview` equals `sanitized_json_preview(payload)`, with a
    `token`-named key and a bearer-looking value redacted.
  - The inspector shows the preview after `raw_payload` has been overwritten with a 1 MiB
    blob, which shows the list does not read `raw_payload`.
  - The existing inspector and ui_triggers tests pass.

### D11 (#10, with #19's adapter size): one trigger-spec validator, used by the UI and by Blueprint

- **Module.** New `application/workflow/trigger_specs.rs` with pure functions over the effective
  values:
  - `validate_webhook_spec(WebhookSpec<'_>) -> Result<Value /* canonical verifier config */,
    TriggerSpecError>`. It checks:
    - `max_runs_per_minute` 1–600 and `max_payload_bytes` 1,024–1,048,576;
    - the verifier config (Generic is parsed and canonicalized; others must be an object);
    - `parse_filter_rules`;
    - the input mapping is an object, and `project_webhook_input` against `{}` with
      maximum-length meta;
    - `idempotency_key_path`.
  - `validate_watcher_spec(WatcherSpec<'_>) -> Result<(), TriggerSpecError>`. It checks:
    - interval 300–86,400; `max_runs_per_poll` 1–100; `max_runs_per_minute` 1–600;
    - retention 1–365; `max_seen_items` 500–100,000;
    - the query template is an object, and `resolve_query_template` with a synthetic context;
    - `parse_watch_diff_config(diff_mode, diff_config, template)`.
  - `TriggerSpecError { field: &'static str, message: String }`.
- **UI.** The admin adapter's `create_webhook` and `create_watcher` call the validators instead
  of their inline checks (same messages, prefixed by the field).
- **Blueprint.** `parse.rs` `validate_webhooks` and `validate_watchers` call the validators on
  the effective values, using the same defaults `plan/triggers.rs` uses (`{}`, `[]`,
  `DEFAULT_*`, moved to one place and shared by both). A failure is
  `blueprint.invalid` at `{at}.{field}`, so preview and apply refuse invalid specs before
  anything is written.
- **Operation check (needs the database).** `verify_read_only_operation_on` (the operation
  exists, is read-only, needs no approval and is reachable from the desk's unit) becomes
  `pub(crate)` and runs:
  - in Blueprint apply, inside the apply transaction, for every watcher the apply creates
    enabled, enables, or redefines (D5) while enabled. A failure aborts the apply with
    `BadRequest` naming the watcher slug and the reason, so nothing is written;
  - in the UI on resume (B4 splits `toggle_watcher` into `pause_watcher` and `resume_watcher`,
    and resume verifies), not only on create.

  The fetch path keeps its own checks, so this check is about early, visible refusal, not
  enforcement.
- **Invariant.** No Blueprint or UI path stores a trigger spec that the worker would refuse as
  configuration, and no path activates a watcher whose operation is not a reachable read-only
  operation.
- **Verification.**
  - Unit: each validator rejects its field's invalid values with the right field name and
    accepts the defaults.
  - Blueprint preview refuses `diff_mode: item_collection` with no `diff_config` at
    `….watchers[0].diff_config`, and an invalid `filter_rules` entry at
    `….webhooks[0].filter_rules`.
  - DB: an apply that enables a watcher on a write operation is refused and writes nothing; the
    same document with `enabled: false` applies.
  - DB: a UI resume of a watcher whose operation became approval-required is refused.

### Routine for B3 and B4 (not gated)

- **#19 (B4):**
  - The external-trigger `status` in admission (`admission_source.rs`, `admission.rs:70`,
    `external_triggers.rs:61`) is parsed into `ExternalTriggerStatus` at the row boundary.
  - `resolve_active_endpoint` takes a `WebhookEndpointKey` newtype and a `CompanySlugRef`, or
    the existing company slug type if one is found while implementing, so the two arguments
    cannot be swapped.
  - `mark_ignored` takes `WebhookDeliveryIgnoreReason` (an enum with `as_str`) instead of
    `&'static str`.
  - `ingress.rs` `handle_delivery` and `webhook_trigger_worker.rs` `process_delivery` are split
    into phase helpers under 80 lines. The worker gets one `dead_letter(...) ->
    WebhookWorkerOutcome` helper in place of the four repeated blocks.
  - `ui_triggers.rs` `resolve_scope` propagates non-denial authorization errors (`Forbidden` and
    `NotFound` skip the desk; anything else is `Err`).
  - `triggers_admin.rs` (adapter) is split into a directory module (webhooks, watchers,
    inspector and dry run) under 1,000 lines each, after D11 removes the validation.
  - `pages/triggers.rs` is split under 1,000 lines.
  - `toggle_webhook` and `toggle_watcher` become pause and resume operations.
- **#18 (B4):** the plan `plan/fix-connections/03-change-watcher-skip-items.md` wires the
  `skipped` state:
  - a workflow-side "skip item" action;
  - `content_digest` in per-item and batched inputs;
  - the no-backward-compat note, and an entry in `NO_BACKWARD_COMPATIBILITY_NOTES`.

  The plan only; no code.
- **S4 (B4):**
  - a DB assertion that the reaper's recovery waits at least the check interval;
  - a comment in `map_mcp_error` that only the adapter's own text may be forwarded;
  - an operations-doc line saying that an origin edit during a poll ends that poll as a config
    error and the next poll proceeds normally (no manual resume).

## Gated decision D11 r2 (author): answer to FC-P03-F7, with S5

### D11 r2: where the operation check runs, and what the preview says

- **Position.** The apply does not verify watchers as it applies them. It runs one final pass
  after the last operation of the plan and before commit, in the same transaction:
  - The pass looks up every watcher of the plan whose post-apply state is `active` and whose
    source the apply created, enabled (`SetChangeWatcherEnabled { enabled: true }`) or
    redefined (`UpdateChangeWatcher` with `redefines_source()`). The watcher ids come from the
    plan's steps, and the current row is re-read after the loop, so the check sees the
    document's own connections and operations (`EnsureUnboundHttpConnection`,
    `UpsertHttpConnectionOperation`, or any created earlier in the plan).
  - For each, it runs `verify_read_only_operation_on(tx, company, channel, source_kind,
    connection_slug, operation_name)`.
  - The first failure returns `BadRequest("Change-watcher `{slug}` cannot start: {reason}")`,
    and the transaction rolls back, so nothing of the apply is written.
- **Preview.**
  - The pure checks refuse at plan time (D11 r1).
  - The operation check cannot be shown as a refusal at plan time. The plan's inputs carry spec
    operations (`http_connection_operations`, loaded only for names the document's
    `http_operations` lists) and MCP operation names. They do not carry what
    `verify_read_only_operation_on` reads: the registered `workflow_http_operations` snapshot
    (effect, `approval_required`), the MCP operation's reviewed effect, or a connected app's
    grant and reach. Loading those for every watcher-named operation would duplicate the
    adapter's check in the plan, for three source kinds.
  - Instead, the preview carries a callout on every step the final pass will verify: "Applying
    checks that `{connection}`.`{operation}` is a read-only operation this desk can reach; the
    apply is refused if it is not". So a preview never implies that an unverified watcher will
    start.
- **Tests (DB):**
  - **Self-contained document applies.** A document creates an unbound HTTP connection and the
    registered read-only operation the watcher reads, plus an enabled watcher, in one apply. The
    watcher is `active`. The registered operation comes from the test's setup, in the same way
    `blueprint_apply` writes it; a raw `workflow_http_operations` row is used if no Blueprint
    operation creates one.
  - An enabled watcher on a write operation is refused, nothing of the apply is written, and
    the same document with `enabled: false` applies.
  - The preview of the enabled watcher shows the callout.

### S5 dispositions

- **Claim under contention: adopted.** The `LATERAL` takes `4 × $3` candidates per company, so
  a competing claimer that skips the first worker's locked rows still finds due rows. The D12
  competing test asserts that the second of two simultaneous claims over one company's
  200 rows returns a non-empty batch.
- **Prune `EXPLAIN` at 100,000: adopted** as logged evidence.
- **Capped preview writer: not taken.** The preview needs the payload redacted before
  truncation, because a sensitive key may sit anywhere in the document and is decided by the
  structure, not by position. Ingress already walks the whole payload three times (parse,
  content hash, and D10's projection and input check), so one more bounded walk keeps ingress
  linear. Recorded as a known cost, bounded by the trigger's `max_payload_bytes`.

## B3 implementation notes (author)

- **D13 (#16):**
  - Schema: `workflow_webhook_deliveries.payload_preview text NOT NULL`, with CHECK
    `octet_length <= 2048`.
  - The sanitizer (`is_sensitive_key`, `scrub_sensitive_keys`, `truncate_utf8`,
    `sanitize_json_preview`) and its test moved from the admin adapter to `adapters/redaction.rs`,
    with `PAYLOAD_PREVIEW_BYTES = 512`. The name `sanitize_json_preview` is kept; the gate text
    said `sanitized_json_preview`.
  - `AuthenticatedWebhookDelivery.payload_preview` is computed in `ingress.rs` from `parsed_json`
    and inserted as `$12`. This is the only production write of a delivery row (`rg raw_payload`
    sweep).
  - The inspector list selects `payload_preview`; `sanitize_raw_payload_preview` is gone.
  - Two test inserts got the column.
- **D12 (#15):**
  - `webhook_deliveries.rs`: the constants `PRUNE_TO_DEDUP_BOUND_SQL` and `CLAIM_PENDING_SQL`
    (`pub(super)`, also used by the plan test).
  - Prune: `boundary` = `OFFSET (SELECT max_dedup_rows …) LIMIT 1` on the history order.
    Victims are terminal rows `(received_at, id) <= boundary`, ascending,
    `LIMIT $3 FOR UPDATE OF delivery SKIP LOCKED`. The retention term moved out of ingress.
  - Claim: `WITH RECURSIVE due_companies` (a loose index scan), then `ranked` over
    `CROSS JOIN LATERAL (… LIMIT $3 * 4)`. `locked` and `claimed` are unchanged.
  - The index `workflow_webhook_deliveries_claim_idx` is now
    `(company_id, available_at, id) WHERE status IN ('pending','retryable')`. It replaced the
    `(available_at, id)` definition, which nothing else used.
- **Docs:** `docs/workflow-operations.md` gained the history bound, claim fairness and the
  stored-preview note.

## Acceptance mapping and checks (B3, actual)

| Item | Decisive test | Notes |
| --- | --- | --- |
| #16 / D13 | `webhook_delivery_fixes_tests::the_inspector_reads_the_preview_stored_at_ingest` (real ingress) | The stored preview equals `sanitize_json_preview(body, 512)`, is ≤ 512 bytes, keeps `ORD-7`, and hides `api_key` and the nested `access_token`. After `raw_payload` is replaced with 1 MiB of `0xff`, the inspector list returns the same preview. The `adapters::redaction` preview test (moved) still passes. |
| #15 / D12 prune | `webhook_delivery_fixes_tests::ingress_prunes_settled_rows_past_the_dedup_bound_and_nothing_else` (real ingress) | With a bound of 100 and 130 settled plus 5 older pending rows, one insert leaves (99 completed, 6 pending). With 50 settled rows, an insert leaves (50, 1). |
| #15 / D12 claim | `webhook_delivery_queue_tests::webhook_claims_rank_each_companys_oldest_row_first` (own DB) | 300 older rows in company A and 1 newer in B: the first claim of 8 includes B's row. |
| #15 / D12 + S5 | `webhook_delivery_queue_tests::webhook_competing_claims_share_one_companys_backlog` (own DB) | A claim held open in a transaction locks 8 rows. A second claim meanwhile gets 8 other rows. Then concurrent claims drain 200 rows with no duplicates. Discrimination check: the same test with `LIMIT $3` instead of `$3 * 4` fails at the second-claim assertion; the file was restored. |
| Plans (evidence) | `webhook_delivery_queue_tests::webhook_queue_query_plans_over_a_large_history` (own DB, 100,000 completed and 2,000 pending rows, `ANALYZE`; `logs/b3-query-plans.txt`) | Claim: a recursive union (loose scan), a `LATERAL` limit of 32 via `workflow_webhook_deliveries_claim_idx`, and `WindowAgg` over 32 rows. Prune: an index-only scan of `trigger_history_idx` for 100,001 entries (the boundary), then 64 victims by a backward index scan. The test asserts only that the claim index is used. |

- **Focused tests:** `cargo test --lib -- webhook ingress triggers redaction external_trigger change_watch guarded_http --skip cloudroom`
  gave 338 passed, 0 failed, 1 ignored (`logs/b3-focused.txt`).
- **First run:** two seed fixtures broke `processed_at_check`; the seeds were fixed and no code
  changed.
- **Lints:** fmt, clippy, integration boundary, `source_modules` and transport boundary all pass
  (`logs/b3-*.txt`). The DB was reset and migrated (`logs/b3-migrate.txt`).

## B4 implementation notes (author)

- **D11 (#10), the validator:**
  - `src/application/workflow/trigger_specs.rs` (new): `validate_webhook_spec` and
    `validate_watcher_spec` over effective values (`WebhookSpec`, `WatcherSpec`). Errors name the
    field (`TriggerSpecError { field, message }`). The trigger `DEFAULT_*` constants moved here;
    `document/bindings.rs` re-exports them.
  - Callers: the admin adapter's `create_webhook` and `create_watcher` (the UI path), and
    `parse.rs` `validate_webhooks` and `validate_watchers` (Blueprint preview, plan and apply).
    Parse maps an error to `{at}.{field}`. Parse keeps its own byte-size bounds,
    `retention_days` and `max_dedup_rows` (webhook), and the slug checks; the duplicated range
    checks are gone.
- **D11 r2, the apply's final pass:** `blueprint_apply/triggers.rs` `verify_started_watchers`,
  called from `run_on` after the step loop, in the apply transaction.
  - It selects the steps that start a watcher: `CreateChangeWatcher` with `enabled`,
    `SetChangeWatcherEnabled { enabled: true }`, and `UpdateChangeWatcher` with
    `redefines_source()`.
  - It re-reads each row: by id, or by the company-unique slug for a create, whose id the plan
    does not know. It checks only rows whose status is `active` at that point, with
    `PostgresPersistence::verify_read_only_operation_on`, now `pub(crate)`.
  - A `BadRequest` or `Forbidden` from the check becomes
    `ApplyRefusal::Operation { index of the starting step, error: BadRequest("Change-watcher `{slug}` cannot start: {reason}") }`.
    The refusal rolls the whole apply back. Other errors propagate.
- **D11 r2, the preview callout:** `preview.rs` `watcher_check_callout` on a create with
  `enabled`, an enable of a live watcher, and a redefine of an enabled live watcher (using the new
  connection and operation when they change).
- **#19:**
  - Status: `LockedExternalTrigger.status` is `ExternalTriggerStatus`, parsed in
    `admission_source.rs`. `admission.rs` and `external_triggers.rs` compare against
    `ExternalTriggerStatus::Active`, and an unknown string is a `Database` error.
  - Endpoint lookup: `resolve_active_endpoint(WebhookEndpointAddress { company_slug, endpoint_key })`.
  - `mark_ignored` takes `WebhookDeliveryIgnoreReason { FilterNotMatched, Refused(TriggerRefusalReason) }`
    with `as_str`. `WEBHOOK_IGNORE_FILTER_NOT_MATCHED` is removed. The stored codes and counter
    labels are unchanged.
  - `ingress.rs`: `handle_delivery` delegates to `accept_delivery` (≤ 30 lines). Its phases
    return `Result<_, WebhookIngressOutcome>`: `check_address`, `resolve_endpoint`, `verify`,
    `check_limits`, `parse_body` and `store`, plus the free `bounded_payload` and
    `authenticated_delivery`. Every function is under 80 lines; the statuses, bodies, counters and
    logs are unchanged.
  - `webhook_trigger_worker.rs`: `process_delivery` is `projected_input` (free; `Unadmittable`),
    then `admission_request` (free), then `settle_admission`. It uses one `dead_letter`, one
    `ignore` and one `retry` helper in place of four, two and two repeated blocks.
  - `ui_triggers` `resolve_scope`: `Forbidden` and `NotFound` skip the desk; any other error is
    returned.
  - Pause and resume: `toggle_webhook` and `toggle_watcher` (with their `activate: bool`) become
    `pause_webhook` and `resume_webhook`, and `pause_watcher` and `resume_watcher`, in the port,
    the adapter, the routes and the tests. `resume_watcher` runs `verify_read_only_operation_on` in
    the same transaction as its update, as create does. The form's `action` values are unchanged.
  - Splits:
    - The admin adapter is now `persistence/workflow/triggers_admin/`:
      - `mod.rs` (434 lines): authority checks and a forwarding trait impl;
      - `rows.rs` (230), `webhooks.rs` (215), `watchers.rs` (225), `inspector.rs` (308) and
        `dry_run.rs` (370).
      - The bodies moved unchanged except `self`→`p` and `Self::`→`PostgresPersistence::`. A
        check found no non-receiver `self` in the old file except one method-chain head.
    - `pages/triggers/` is `mod.rs` (371), `webhooks.rs` (379) and `watchers.rs` (470).
    - `routes/ui_triggers/` is `mod.rs` (477), `webhooks.rs` (345) and `watchers.rs` (244).
      `ui_triggers_tests.rs` moved to `ui_triggers/tests.rs`, and the signing tests to
      `ui_triggers/signing_tests.rs`.
- **#18:** `plan/fix-connections/03-change-watcher-skip-items.md`, with the no-backward-compat
  note, is listed in `NO_BACKWARD_COMPATIBILITY_NOTES` (`src/main.rs`). It is a plan only; there is
  no code.
- **S4:**
  - `change_watchers_tests.rs` (the reaper step of the lease and competing-claimants test)
    asserts that after a reap, `next_check_at` and `backoff_until` are both at least
    `check_interval_seconds` away.
  - `map_mcp_error` has a doc comment: only adapter-written text may become `PermanentConfig`.
  - `docs/workflow-operations.md` has two new watcher bullets: "Checked before it runs" (D11) and
    "Origin edits during a poll" (S4). `docs/blueprints.md` states the preview refusals and the
    apply's start check under both trigger tables.

### Departures from the gate and routine text (for review)

- **The endpoint lookup takes named fields, not two newtypes.** No company-slug type exists
  (`rg 'struct CompanySlug'` finds nothing). A struct with two required named fields makes the
  swap impossible at the call site, as newtypes would, without adding two single-use types.
- **Finding #10's watcher scenario is valid configuration.** `item_collection` with no
  `diff_config` parses: `items_path` defaults to `$` and `item_id_path` to `$.id`, in the
  worker's own parser. The validator therefore accepts it, and a unit test now says so. A response
  with no array at `$` is a data error that the dry run shows; it is not configuration. The
  refusal tests use what the worker refuses as configuration: `track_removals` together with
  `cursor_path`.
- **The routes were split too.** `routes/ui_triggers.rs` grew from 920 to 1,061 lines in this
  plan, past the `src/AGENTS.md` ~1,000-line split rule. `ui_triggers/tests.rs` (1,506 lines) was
  1,491 at HEAD; its size is pre-existing.
- **The D11 r2 self-contained test is stricter than the gate text.** The gate allowed the
  operation to come from test setup. In the test, the document's own `http_operations` creates
  both the connection and the operation (the reviewer's note on FC-P03-G7).
- **Existing fixtures now declare their operations.** `blueprint_watcher_reseed_tests` and the
  `blueprint_external_triggers` round trip applied enabled watchers on a `hubspot` operation that
  did not exist. D11 refuses that, so their documents gain `http_operations` (`list_deals`, and
  `list_deals_v2` for the reseed). Export carries them, so the round trip's byte-equal re-export
  still holds.

### Residuals (not in B4's scope)

- These functions over ~80 lines remain in the trigger code from 8e73f7f0; #19 named only
  `handle_delivery` and `process_delivery`:
  - `dry_run_watcher_with_fetcher` (244 lines);
  - `ui_triggers::triggers_page` (117);
  - `blueprint_apply::triggers::update_watcher` (124);
  - `list_read_only_operations` (107);
  - the create handlers and adapters (85–95);
  - `dry_run_webhook` (93);
  - `verify_read_only_operation_on` (90).
- `src/application/blueprint/document_tests.rs` grew from 929 to 1,006 lines in p02 (accepted),
  just past the split rule. It is p02's file and is left as is.
- `pages/triggers/` renderers are long markup functions, unchanged.

## Acceptance mapping and checks (B4, actual)

| Item | Decisive test | Notes |
| --- | --- | --- |
| #10 / D11 validator | `trigger_specs::tests::webhook_defaults_pass_and_each_field_is_named_when_it_fails`, `…::watcher_defaults_pass_and_each_field_is_named_when_it_fails` | Defaults pass. Each failure names its field: `filter_rules`, `input_mapping` (a bad `$` path, and a non-object), `verifier_config` (Generic with `{}`), `max_runs_per_minute`, `idempotency_key_path`, `diff_config` (`track_removals` with `cursor_path`), `query_template` (an unknown placeholder), `max_seen_items` and `check_interval_seconds`. `item_collection` with `{}` passes, as in the worker. |
| #10 / D11 at preview | `blueprint_watcher_operation_specs_are_refused_at_their_path` (DB) | Preview returns `BadRequest` naming `desks[0].bindings[0].watchers[0].diff_config` and `desks[0].bindings[0].webhooks[0].filter_rules`. |
| D11 r2 position | `blueprint_watcher_operation_from_the_same_document_starts_the_watcher` (DB) | Before the apply, the company has 0 `workflow_http_operations`. One apply creates `crm` and `list_deals` from the document's own `http_operations` and an enabled watcher on it. The watcher is `active`. The preview shows the callout. |
| D11 r2 create and enable | `blueprint_watcher_operation_that_writes_is_refused_on_create_and_enable` (DB) | An enabled watcher on `create_deal` (POST) is refused with "cannot start". Afterwards there is no watcher, 0 connections and 0 operations: the whole apply rolled back. With `enabled: false` the document applies and the watcher is `paused`. Enabling it later is refused and it stays `paused`. |
| D11 r2 redefine | `blueprint_watcher_operation_redefined_while_active_is_checked` (DB) | An active watcher redefined onto `create_deal` is refused. It keeps `active` and `list_deals`. The preview shows the callout with the new operation. |
| #10 / #19 resume | `blueprint_watcher_operation_resume_refuses_an_operation_that_needs_approval` (DB, the admin store the UI route calls) | Paused, then `approval_required = true`: `resume_watcher` is `BadRequest` and the watcher stays `paused`. With approval cleared, it resumes to `active`. |
| #19 pause and resume (routes) | `ui_triggers` route tests and `external_triggers_e2e` (renamed calls) | The `action` values are unchanged. The e2e calls `resume_webhook` without a secret and gets `Err`. |
| #19 splits and refactors | the whole focused set below | Behaviour is unchanged: same statuses, counters and stored codes. `source_modules` passes for the new directory modules. |
| S4 reaper | the reaper step in `change_watchers_tests` (the lease and competing-claimants test) | After a reap, `next_check_at` and `backoff_until` are both at least `check_interval_seconds - 5s` away. |
| #18 | `plan/fix-connections/03-change-watcher-skip-items.md` | Listed in `NO_BACKWARD_COMPATIBILITY_NOTES`. |

- **Fixture:** author DB `openbot_fc_p03_author`. B4 has no schema change, so there was no reset.
  The queue and e2e tests use their own databases.
- **First focused run (stopped):** `-- blueprint trigger webhook watch ingress admission` also
  matched the whole `admission_tests` suite (thousands of slow tests outside B4), so I stopped it.
  Its partial log, `logs/b4-focused-1-stopped.txt`, shows 1,565 passing and three expected
  fixture failures (watchers on operations that do not exist).
- **Focused run:**
  `cargo test --lib -- blueprint trigger webhook watch ingress external_trigger redaction guarded_http --skip cloudroom --skip admission_tests`
  gave 552 passed, 1 failed, 5 ignored (`logs/b4-focused.txt`). The failure was
  `external_triggers_e2e_blueprint_portability_sandbox_wall_and_cross_unit_rbac`: the same
  fixture pattern (`crm-api.list_deals` did not exist at apply). The test now seeds the read-only
  operation in each company before that company's apply. Company B's seed (the scripted server)
  only moved earlier, so the sandbox-wall assertions are unchanged.
  - The external-trigger admission path (`admission_source.rs`) is exercised by the webhook and
    watcher e2e and queue tests in this set. `admission_source_tests` cover message and schedule
    sources only.
- **Rerun of the changed tests:**
  `-- external_triggers_e2e blueprint_watcher blueprint_external_triggers change_watchers_tests`
  gave 18 passed (`logs/b4-focused-rerun.txt`).
- **Lints:** `cargo fmt --check`, integration boundary (22 tests), transport boundary and
  `source_modules` (8) pass. The first clippy run flagged `type_complexity` on a row tuple that
  moved out of the trait impl into `inspector.rs`; it now uses `EligibleBindingRow`.
- **Final focused run (frozen code):** the same filters gave 553 passed, 0 failed, 5 ignored
  (`logs/b4-focused-final.txt`). Clippy `-D warnings` passes after the type alias
  (`logs/b4-clippy.txt`).
- **Not exercised in B4:** the `admission_tests` suite, which runs at the final gate, and the
  cloudroom tests, which are unrelated.

## B4 round R1 result and S6 (root and author)

- **FC-P03-B4-R1: PASS** at d846567a06a6a55f32c8d2c9f5ba3c84418f6550fe96862b307b3b80ffcd36de.
  Root recomputed the digest and it matches. The evidence validates (the one FAIL is the
  superseded first focused run, `logs/b4-focused.txt`). Coordination is still r4. B4 is
  **accepted in phase** at that digest.
- **FC-P03-S6 (optional) was taken**, so the artifact changes and needs an affected recheck
  (FC-P03-B4-R2):
  - (a) `verify_started_watchers` parses the re-read status into `ExternalTriggerStatus`
    (unknown values are a `Database` error) and compares with `Active`.
  - (b) `resume_watcher`'s comment says the operation row is not locked on purpose. That
    holds because each poll reloads the operation and refuses one that needs approval or is not
    read-only (`change_watch_fetch.rs` `load_read_only_http_op_on`, lines 213–253).
- **Checks:** `-- blueprint_watcher blueprint_external_triggers` gave 10 passed
  (`logs/b4-s6.txt`). fmt and clippy pass (`logs/b4-r2-*.txt`).
- New digest: 14f024c3268a0dbbb539ee6c4344810b87b3d1a0371e2285e5a6540f2f9099e9. Evidence:
  `logs/FC-P03-B4-R2.evidence.json`, validated.
- **FC-P03-B4-R2: PASS** at 14f024c3268a0dbbb539ee6c4344810b87b3d1a0371e2285e5a6540f2f9099e9.
  Root recomputed the digest and it matches; the evidence validates; coordination is still r4.
  The reviewer did not diff the delta against R1. Root confirms that since R1 only the two
  S6 source files were edited, and `cargo fmt --check` passed before and after. B4 is
  **accepted in phase** at 14f024c3….

## Plan-wide final gate (root, 2026-12-09), after p01, p02 and p03 were accepted in phase

The run was at the accepted p03 artifact 14f024c3… on the shared worktree, which also holds p01
and p02. The script is
`/private/tmp/claude-501/-Users-mac02-dev-openbot/7dcc85ef-2916-486b-9ade-38f927e11b22/scratchpad/final-gate.sh`.
The summary is in `logs/gate-summary.txt`, with one log per step in `logs/gate-*.txt`.

| Step | Command | Result |
| --- | --- | --- |
| Fresh migrations | drop and create `openbot_fc_p03_author`; `cargo sqlx migrate run` | PASS (init schema applied) |
| SQLx metadata | `cargo sqlx prepare --check -- --all-targets` | PASS |
| Formatting | `cargo fmt --all -- --check`; `git diff --check` | PASS |
| Offline compilation | `SQLX_OFFLINE=true cargo check --locked --offline --all-targets` | PASS |
| Clippy | `cargo clippy --locked --offline --all-targets -- -D warnings` | PASS |
| Boundaries | transport (self-tests and check), workflow sample (self-tests and check), integration (self-tests and check), integration docs | PASS |
| Full DB suite | `cargo test --locked --offline --all-targets -- --skip cloudroom` on the fresh DB | PASS: lib 5,834 passed, 0 failed, 34 ignored, 146 filtered (cloudroom); `source_modules` 8 passed; main 6 passed. 2,895 s. |

- **Not run:**
  - The cloudroom tests, which need prebuilt Node artifacts and are unrelated (as in every
    batch).
  - `scripts/stack-budget.sh`, the 2 MiB stack re-run of the suite.
  - CI's browser and Node protocol steps, the knowledge image build, and the network-isolation
    wrapper (Linux).
  - `check-workflow-evidence.py --require-tracked`, which applies to committed manifests;
    nothing is committed yet.
