# Review: 8e73f7f0 — plan/07-external-event-triggers

Commit: `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` — "Implement plan/07-external-event-triggers (p01-p05):
unified trigger spine, signed inbound webhooks, diff-gated change-watchers, authoring UI/observability,
and E2E verification".

Reviewed 2026-12-08 against HEAD (`8e73f7f0`); line numbers refer to HEAD. Static review only (no build
or test run). The review covered the trigger spine and webhook ingress, the change-watcher polling
worker, and the authoring UI plus Blueprint import. The headline findings were re-checked by hand
against the code.

No backward compatibility: any fix that changes schema or stored payloads resets the database instead
of migrating (see `AGENTS.md`).

## Summary

| # | Severity | Category | Finding |
|---|----------|----------|---------|
| 1 | high | security | Webhook replay protection depends on unsigned headers (GitHub, Linear, Generic) |
| 2 | high | security | Change-watcher SSRF: the connection is re-read after DNS pinning and the new origin is never checked |
| 3 | high | reliability | Deliveries already acknowledged with 202 are dropped for good when rate or capacity limits refuse them; the company ceiling counts every run |
| 4 | high | correctness | Provider-issued signing secrets cannot be entered, so Stripe (and most Standard Webhooks senders) can never verify; the Generic preset fails from the UI |
| 5 | high | correctness | `last_checked_at` advances on failures and refusals, so `{{last_checked_iso}}` watchers silently skip changes |
| 6 | high | correctness | Watchers on integration connections are capped at 32 KiB; oversized responses retry as "transient" forever |
| 7 | medium | correctness | The default input projection (64 KiB cap) is smaller than the default payload cap (256 KiB), so large events dead-letter after a 202 |
| 8 | medium | correctness | `max_seen_items` may be below the 500-item page size, so the same items are re-reported on every poll |
| 9 | medium | correctness | Blueprint watcher updates keep the old baseline, digest, cursor and seen items |
| 10 | medium | architecture | Blueprint import skips the semantic validation the UI performs, because that validation lives inside the persistence adapter |
| 11 | medium | concurrency | A claimed batch of 8 watchers runs sequentially, so later leases expire and other tenants are charged failures |
| 12 | medium | reliability | Failure backoff (30s) is shorter than the poll interval, and a 403 counts as auth expiry, so watchers auto-pause within about 90s |
| 13 | medium | correctness | Template placeholders are inserted into the URL without percent-encoding; timestamps render as `+00:00` |
| 14 | medium | security | The plaintext signing secret is saved into the htmx history cache in localStorage |
| 15 | medium | reliability | Window-function scans over all rows on the ingress insert path and on every claim |
| 16 | low | reliability | The delivery inspector loads up to 50 full raw payloads (up to 1 MiB each) on every render |
| 17 | low | security | "Poll now (dry run)" renders raw internal errors, logs nothing, and has no rate limit |
| 18 | low | architecture | The `skipped` item state can never be set in production |
| 19 | low | bad-practice | Breaches of the repository rules: string statuses, `&str` parameters that can be swapped, 230-line functions, `.is_ok()` on authorization, a 1,662-line adapter |

---

## 1. Webhook replay protection depends on unsigned headers (GitHub, Linear, Generic)

- **Severity:** high
- **Category:** security
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/webhooks/verifiers.rs:257-294`: GitHub. There is no timestamp, and the delivery id comes from the unsigned `x-github-delivery` header.
  - `src/adapters/webhooks/verifiers.rs:296-350`: Linear. An unsigned `linear-timestamp` header, when present, replaces the check of the signed body `webhookTimestamp`.
  - `src/adapters/webhooks/verifiers.rs:104-118`: the deferred body-timestamp check returns `Ok` when the field is absent.
  - `src/adapters/webhooks/verifiers.rs:428-429`: the Generic `delivery_id_header` is unsigned.
  - `src/adapters/webhooks/ingress.rs:391-420`: `derive_idempotency_key` prefers the verifier's delivery id over a content hash.
  - `src/adapters/persistence/workflow/webhook_deliveries.rs:258-265`: dedup is only `ON CONFLICT (company_id, trigger_id, idempotency_key)`.

**Problem:** The GitHub and Linear HMACs cover only the body. The dedup key is taken from headers the signature does not cover, so an attacker can change it freely. On the Linear path an attacker-supplied `Linear-Timestamp` header also skips the signed-body freshness check entirely. Plan 07 invariant 1 ("provider delivery IDs prevent replay floods") does not hold for these schemes.

**Failure scenario:**
- Someone captures one genuine GitHub delivery: the body plus `X-Hub-Signature-256`. They are visible in GitHub's "Recent deliveries" to any repository admin, and in any logging proxy.
- Re-posting it in a loop with a fresh `X-GitHub-Delivery: <random>` gives a new idempotency key, a new delivery row and a new workflow run each time, limited only by the per-trigger rate.
- The same works for Linear: take a stale body and add `Linear-Timestamp: <now>` plus a new `Linear-Delivery`.
- Combined with #3, the flood also uses up the trigger and company budgets, so genuine deliveries are then dropped.

**Fix direction:**
- When a scheme has no signed unique id and no signed timestamp, dedup on the signed content: a hash of the body, or a unique index on `(company_id, trigger_id, content_hash)`.
- For Linear, always require and check the signed body `webhookTimestamp` and never trust the header.
- For Generic, refuse `delivery_id_header` unless a signed `timestamp_header` is also configured.

## 2. Change-watcher SSRF: the connection is re-read after DNS pinning and the new origin is never checked

- **Severity:** high
- **Category:** security
- **Verdict:** CONFIRMED (needs an authenticated unit manager and a race window)
- **Locations:**
  - `src/adapters/workflow_change_watch.rs:74-120` (`fetch_owned_http`)
  - `src/adapters/guarded_http.rs:32-38`
  - `src/adapters/mcp/policy.rs:128-138` (`resolve_to_addrs(host, …)` pins only the initial host)
  - `src/adapters/persistence/workflow/change_watch_fetch.rs:163-184`

**Problem:** The guarded client is built for `initial.origin`; building it resolves the host, applies the private/metadata IP block, and pins DNS for that host only. The code then re-reads the connection by slug (`fresh`, the "F3" re-check) and sends to `fresh.origin` without checking that it is the same connection or origin. Any other host goes through reqwest's normal resolver, or connects directly when it is an IP literal, so the block never applies.

**Failure scenario:**
1. A unit manager creates connection P (`slug=feed`, `https://attacker.example`) and connection Q (`http://169.254.169.254`), each with a same-named read-only GET operation, plus a watcher on `feed`.
2. Their DNS server stalls the lookup for `attacker.example` for about 4.5s.
3. During the stall they rename P away and rename Q to `feed`.
4. The fetch goes to cloud metadata, and the body comes back in the run input or directly in the on-demand "Poll now (dry run)" preview.

**Fix direction:** Resolve the connection by id once and keep that id. After the re-read, require the same connection id and origin and fail closed otherwise, or rebuild the guarded client for `fresh.origin`. The same "re-read after resolve" pattern exists in `src/adapters/persistence/workflow/http.rs:406-428`; audit it as well.

## 3. Deliveries already acknowledged with 202 are dropped for good when rate or capacity limits refuse them; the company ceiling counts every run

- **Severity:** high
- **Category:** reliability / correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/persistence/workflow/external_triggers.rs:273-282`: counts every queued or running company run.
  - `src/application/workflow/trigger_admission.rs:30-33`: the doc says the ceiling counts only runs "admitted through external triggers".
  - `src/application/workflow/trigger_admission.rs:531-536`: `TriggerRateLimited` and `TriggerConcurrencyLimit` map to `Refused`.
  - `src/application/workflow/webhook_trigger_worker.rs:348-368`: a refusal becomes a terminal `mark_ignored`.
  - `src/adapters/webhooks/rate_limit.rs:51-56`: ingress allows four times `max_runs_per_minute`.

**Problem:**
- The per-company ceiling (default 32) counts all of the company's queued or running runs, including message, schedule, manual and child runs. That contradicts its own documented contract.
- Rate-limit and ceiling refusals are recorded as permanent `ignored`. The provider was already sent 202, so it will not retry, and any later retry would be deduplicated anyway.
- Ingress accepts four times the admission budget, so most of a sustained burst is acknowledged and then dropped.

**Failure scenario:** With the default 2 worker slots, a company's ordinary chat traffic leaves more than 32 runs queued. Every webhook in that window (for example Stripe `invoice.payment_failed`) is settled as `ignored(budget_exceeded)`, with no run and no retry. A month-end burst of 50 Stripe events loses everything after roughly the first 32.

**Fix direction:**
- Treat `rate_limited` and `budget_exceeded` as deferrals: put them back with backoff, don't count them as attempts, and dead-letter only after a bounded time.
- Alternatively, refuse at ingress with 429/503 so the provider retries.
- Restrict the ceiling count to runs whose source is a webhook or change-watch, or correct the documentation.

## 4. Provider-issued signing secrets cannot be entered, so Stripe (and most Standard Webhooks senders) can never verify; the Generic preset fails from the UI

- **Severity:** high
- **Category:** correctness / architecture
- **Verdict:** CONFIRMED for Stripe and Generic. PLAUSIBLE for Svix-backed Standard Webhooks senders and for Linear's UI-issued secrets.
- **Locations:**
  - `src/adapters/persistence/workflow/webhook_deliveries.rs:29-118`: `generate_webhook_secret` and `mint_or_rotate_secret` are the only production writers of the secret.
  - `src/adapters/persistence/workflow/triggers_admin.rs:798-806`: create mints a random `whsec_…`.
  - `src/application/workflow/webhook_trigger.rs:171-195`: the `WebhookSecretManager` port offers only mint and expire.
  - `src/adapters/http/routes/ui_triggers.rs:466`: `verifier_config: json!({})`.
  - `src/adapters/webhooks/verifiers.rs:365-371`: Generic requires `signature_header` and otherwise returns `InvalidConfig`.
  - `src/adapters/http/pages/triggers.rs:355`: the UI offers "Generic HMAC-SHA256".

**Problem:**
- The server always generates the signing secret itself, and no path lets an operator import one issued by the provider.
- Stripe issues each endpoint's signing secret, and it cannot be set. A `StripeV1` trigger therefore never verifies a real Stripe delivery.
- Separately, the UI create path hard-codes an empty `verifier_config`, and nothing in the UI edits it. Every Generic trigger created in the UI returns 401 forever.
- The tests mask both problems because they sign requests with the server-minted secret.

**Failure scenario:** An admin creates a Stripe trigger and has nowhere to paste Stripe's `whsec_…`. Every delivery gets 401, and Stripe eventually disables the endpoint. The plan's headline integration cannot work.

**Fix direction:** Add a "set/import secret" operation, sealed under the same `(company, trigger, slot)` context and supporting the same dual-slot rotation. Require it for schemes where the provider issues the secret. Let the UI author the Generic verifier config, and validate it at create time.

## 5. `last_checked_at` advances on failures and refusals, so `{{last_checked_iso}}` watchers silently skip changes

- **Severity:** high
- **Category:** correctness (lost events)
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/persistence/workflow/change_watchers.rs:258,360,770,849,937,997,1026`: every commit sets `last_checked_at = clock_timestamp()`.
  - `src/domain/workflow/change_watch.rs:567-576`
  - `src/application/workflow/change_watch_worker.rs:1044-1049`

**Problem:**
- Every commit path sets `last_checked_at = clock_timestamp()`. That includes transient, auth and config failures (nothing fetched), refusals (nothing reported), and per-item overflow. The code deliberately holds the cursor back in those cases, but not this watermark.
- On success the watermark is the commit time rather than the fetch-start time, so changes made between the upstream read and the commit are also skipped.

**Failure scenario:** The template is `?updated_after={{last_checked_iso}}`. The poll at T1 succeeds. Record X changes at T1+60s. The poll at T2 gets a 503, and T2 is stored anyway. The next poll asks for changes after T2, so X is never reported.

**Fix direction:** Keep a separate source watermark taken at fetch start, and advance it only in commits that actually recorded the items. Use `last_checked_at` purely for display.

## 6. Watchers on integration connections are capped at 32 KiB; oversized responses retry as "transient" forever

- **Severity:** high
- **Category:** correctness / reliability
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/integrations/execution/http.rs:118-126`: passes `MAX_HTTP_RESPONSE` (32 KiB).
  - `src/application/integrations/execution.rs:140-149`
  - `src/adapters/workflow_change_watch.rs:232-238`: `Unavailable` is treated as transient.
  - `docs/workflow-operations.md:640`: promises 1 MiB.

**Problem:** The integration HTTP executor shared with ordinary actions caps responses at 32 KiB, and the result envelope at 64 KiB. Every send error, including "response too large", becomes `IntegrationError::Unavailable`, which the watcher treats as a transient upstream failure. The documented 1 MiB limit applies only to connections that hold their own credentials.

**Failure scenario:** A GitHub or CRM list watcher returns about 150 KiB (30 issues). Every poll records `transient_error`, backoff grows to an hour, and nothing ever fires. Operators see "upstream unavailable" rather than a size or config error.

**Fix direction:** Give the watcher path its own size limit through the executor (up to 1 MiB). Map size-limit failures to a permanent config error. Otherwise, document and enforce 32 KiB for these watchers at create time.

## 7. The default input projection (64 KiB cap) is smaller than the default payload cap (256 KiB), so large events dead-letter after a 202

- **Severity:** medium
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/domain/workflow/webhook_filter.rs:23` (`MAX_PROJECTION_OUTPUT_BYTES = 64 KiB`) and `:440-468`
  - `migrations/20260817000000_init_schema.sql:23234` (`max_payload_bytes DEFAULT 262144`)
  - `src/adapters/http/routes/ui_triggers.rs:449-450`: an empty mapping becomes `{}`.
  - `src/application/workflow/webhook_trigger_worker.rs:279-299`: `InvalidPayload` goes straight to `dead_letter`.

**Problem:** An empty `input_mapping` projects `{"payload": <whole body>, "meta": …}` and caps the result at 64 KiB, while ingress accepts bodies up to 256 KiB by default (1 MiB at most).

**Failure scenario:** An 80 KiB GitHub `push` or `workflow_run` payload hits a trigger created in the UI. Ingress returns 202, the worker dead-letters it on the first attempt, no run happens, and the provider does not retry.

**Fix direction:** Make the defaults consistent: raise the projection bound to the `workflow_runs.input` limit, or validate at create time that `max_payload_bytes` fits the projection. Alternatively, refuse at ingress with 413 so the provider records the failure.

## 8. `max_seen_items` may be below the 500-item page size, so the same items are re-reported on every poll

- **Severity:** medium
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `migrations/20260817000000_init_schema.sql:23339`: allows `max_seen_items` from 100 to 100,000.
  - `src/domain/workflow/change_watch.rs:17`: `MAX_WATCHER_ITEMS_PER_POLL = 500`.
  - `src/adapters/persistence/workflow/change_watchers.rs:140-174`: the prune ranks the current page's rows together with older ones.
  - `src/adapters/persistence/workflow/change_watchers_tests.rs:606-625`: this test sets up exactly this case but asserts only a row count.

**Problem:** After each commit, the prune deletes every seen item ranked beyond `max_seen_items`, including items stored from the poll just committed.

**Failure scenario:** With `max_seen_items=100` and a 300-item page, 200 current items are deleted on commit. Every later poll classifies them as "added" again and fires batched runs with about 200 fake additions (or up to `max_runs_per_poll` per-item runs) on every interval, forever.

**Fix direction:** Require `max_seen_items >= MAX_WATCHER_ITEMS_PER_POLL` in both the CHECK and the parser, or exclude this poll's keys from pruning. Extend the test to assert that the next poll reports no change.

## 9. Blueprint watcher updates keep the old baseline, digest, cursor and seen items

- **Severity:** medium
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/persistence/blueprint_apply/triggers.rs:241-342` (`update_watcher`)
  - `src/application/blueprint/plan/triggers.rs:203-245`
  - `src/adapters/persistence/workflow/change_watchers.rs:559-569`: the worker reads `baseline_seeded_at`, `last_snapshot_digest` and `cursor_value`.

**Problem:** `update_watcher` can rewrite `source_kind`, `connection_slug`, `operation_name`, `query_template_json`, `diff_mode` and `diff_config` in place. It leaves `baseline_seeded_at`, `last_snapshot_digest`, `cursor_value` and the `watch_seen_items` rows untouched, and does not fence an in-flight lease. The UI has no edit path, so Blueprint is the only way these fields change.

**Failure scenario:**
- Changing `operation_name`, `items_path`, `item_id_path` or `fingerprint_paths` makes the next poll treat every item from the new source as "added" or "updated". With `track_removals`, every old key is also reported as "removed".
- That fires up to `max_runs_per_poll` spurious runs, despite `seed_without_firing`.
- The old cursor is also substituted into the new query, which can skip items.
- A worker already mid-poll can commit old-source state after the new config is written.

**Fix direction:** When any field that defines what is watched changes, clear the baseline, digest and cursor, delete the seen items, and drop the lease in the same transaction. Show the reseed as a callout in the preview.

## 10. Blueprint import skips the semantic validation the UI performs, because that validation lives inside the persistence adapter

- **Severity:** medium
- **Category:** architecture / correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/blueprint/parse.rs:1062-1210` (`validate_webhooks` and `validate_watchers`): size and range checks only.
  - `src/application/blueprint/plan/triggers.rs:86-88,178-182`: config fields default to `{}`.
  - `src/adapters/persistence/blueprint_apply/triggers.rs:76-114,197-239`: plain inserts; watchers start `active`.
  - The UI path validates, but only inside the adapter: `src/adapters/persistence/workflow/triggers_admin.rs:770-791` (`parse_filter_rules`, `project_webhook_input`) and `:1119-1149` (`parse_watch_diff_config`, `resolve_query_template`, `verify_read_only_operation_on`).

**Problem:**
- The checks on filter rules, input projection, diff config, the query template, and "operation is read-only and reachable from the unit" are implemented inside the Postgres adapter's `create_*` methods.
- The Blueprint path cannot reuse them and does none of them.
- Preview and apply report success.

**Failure scenario:**
- A Blueprint webhook with an invalid `filter_rules` entry is activated. Every delivery gets 202 and is then dead-lettered by the worker (`webhook_trigger_worker.rs:207-227`), while the provider believes it was delivered.
- A Blueprint watcher with `diff_mode: item_collection` and no `diff_config` is inserted `active`. It loops in `config_error` with backoff forever.

**Fix direction:** Move trigger validation into an application or domain validator, shared by the UI create path and Blueprint plan/apply, and refuse invalid specs at plan time with a path-specific error. This also addresses #19's adapter-size problem.

## 11. A claimed batch of 8 watchers runs sequentially, so later leases expire and other tenants are charged failures

- **Severity:** medium
- **Category:** concurrency / reliability
- **Verdict:** CONFIRMED (code path; no test covers it)
- **Locations:**
  - `src/application/workflow/change_watch_worker.rs:208-233,343-385`
  - `src/application/workflow/change_watch.rs:26-30`
  - `src/adapters/persistence/workflow/change_watch_fetch.rs:105-136,603`
  - `src/adapters/persistence/workflow/change_watchers.rs:436-470`

**Problem:** `claim_due` gives all 8 claimed watchers a 60s lease up front, but the single worker in each process handles them one at a time. The heartbeat renews only the watcher currently being fetched. One HTTP fetch can take 30s; an MCP fetch can take 30s plus up to about 38s to close.

**Failure scenario:** Two slow (or deliberately tarpitting) watchers from tenant A sit at the front of a batch. By the time the worker reaches the rest, including other tenants' watchers, their leases have expired. Their preparation fails, and the reaper charges them a failure, backoff and a "lease expired" error. One tenant's slow endpoints penalise every other tenant, which `src/application/AGENTS.md` forbids.

**Fix direction:** Claim one watcher at a time, or renew every claimed lease in the heartbeat, or process the batch concurrently with a bounded pool. Add a test where a slow watcher precedes others in the same batch.

## 12. Failure backoff (30s) is shorter than the poll interval, and a 403 counts as auth expiry, so watchers auto-pause within about 90s

- **Severity:** medium
- **Category:** reliability
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/workflow/change_watch.rs:33-35,422-435`
  - `src/application/workflow/change_watch_worker.rs:390-476`
  - `src/adapters/persistence/workflow/change_watchers.rs:452-456`
  - `src/adapters/workflow_change_watch.rs:430`

**Problem:**
- Retry backoff runs 30s, 60s, 120s, 240s regardless of `check_interval_seconds`, so a failing upstream is polled up to 10× faster than its configured cadence.
- A 429 without `Retry-After` retries after 30s.
- A 403 is classified as auth expiry, and the auth-failure counter is reset only by a success.

**Failure scenario:** A 300s watcher hits GitHub's primary rate limit, which returns 403. Polls at t0, t0+30s and t0+90s count three auth failures, and the watcher is paused until someone resumes it by hand.

**Fix direction:** Use `max(check_interval, exponential backoff)` in both the worker and the reaper. Treat a 403 as auth expiry only when no rate-limit headers are present, or count only 401s and revoked grants.

## 13. Template placeholders are inserted into the URL without percent-encoding; timestamps render as `+00:00`

- **Severity:** medium
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/domain/workflow/change_watch.rs:567-576`
  - `src/adapters/persistence/workflow/change_watch_fetch.rs:262-270`
  - `src/adapters/guarded_http.rs:39-54` (`url.set_query` keeps `+`, `&`, `=` as written)
  - `src/adapters/http/pages/triggers.rs:790` (the UI default template)

**Problem:** `{{now_iso}}` and `{{last_checked_iso}}` render via `to_rfc3339()`, producing `…123456789+00:00`. `{{cursor}}` is inserted verbatim. Raw HTTP operations place the resolved string straight into `path?query`.

**Failure scenario:**
- `?since={{last_checked_iso}}` reaches the upstream as `since=…T09:00:00.123456789 00:00`, because form decoding turns `+` into a space. The upstream returns 400, which loops as a config error.
- An opaque base64 cursor containing `+` or `/` is corrupted.

**Fix direction:** Percent-encode placeholder values when substituting them into a path or query (or resolve them only into structured parameters). Emit second-precision UTC timestamps ending in `Z`.

## 14. The plaintext signing secret is saved into the htmx history cache in localStorage

- **Severity:** medium
- **Category:** security
- **Verdict:** CONFIRMED (follows from htmx 2 defaults; not exercised in a browser)
- **Locations:**
  - `src/adapters/http/pages/triggers.rs:409-421`: the reveal renders `<input value="{secret}">`.
  - `src/adapters/http/pages/triggers.rs:117,122,201,250`: sidebar and create buttons use `hx-push-url`.
  - `src/adapters/http/routes/ui_triggers.rs:489-509,546-578`: the reveal is swapped into `#trigger-detail-pane`.
  - `assets/htmx-2.0.4.min.js`: `historyEnabled:true`, `historyCacheSize:10`.

**Problem:** On the next history-pushing htmx navigation, htmx 2 snapshots the current DOM, including the `value` attribute holding the secret, into `localStorage['htmx-history-cache']`. Nothing sets `hx-history="false"` or scrubs the snapshot. `Cache-Control: no-store` covers only the HTTP response.

**Failure scenario:** An operator creates or rotates a webhook secret, then clicks another trigger. The `whsec_…` plaintext is written to localStorage and survives logout. Back/Forward shows it again, despite the "never shown again" promise. Any script on the origin, or anyone with the browser profile, can read it.

**Fix direction:** Put `hx-history="false"` on the reveal container, or serve the reveal as a full non-htmx page. Add a test asserting the attribute is present.

## 15. Window-function scans over all rows on the ingress insert path and on every claim

- **Severity:** medium
- **Category:** reliability (performance)
- **Verdict:** PLAUSIBLE; confirm with `EXPLAIN ANALYZE` on a backlog of 10k–100k rows
- **Locations:** `src/adapters/persistence/workflow/webhook_deliveries.rs:283-312` (prune during insert) and `:419-440` (`claim_pending`)

**Problem:**
- Every stored delivery prunes using `ROW_NUMBER() OVER (ORDER BY received_at DESC)` across all of the trigger's retained rows (up to `max_dedup_rows`, at most 100k). This runs inside the request transaction while the provider waits.
- `claim_pending` ranks the entire due backlog per company in order to take 8 rows, so draining a backlog of B rows costs roughly O(B² log B).

**Failure scenario:** A flood of verified deliveries builds a large backlog. Each claim sorts the whole backlog, so worker throughput collapses, ingress latency grows with each trigger's retained history, and the provider starts timing out.

**Fix direction:** Prune in a periodic batched sweep, or use an indexed `OFFSET max_dedup_rows` boundary. In the claim, bound the candidate set first (for example a per-company `LIMIT k` via `LATERAL`) and rank afterwards.

## 16. The delivery inspector loads up to 50 full raw payloads (up to 1 MiB each) on every render

- **Severity:** low
- **Category:** reliability
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/persistence/workflow/triggers_admin.rs:925-971`: selects `raw_payload`.
  - `src/adapters/persistence/workflow/triggers_admin.rs:142-162`: parses, redacts and re-serializes each payload before truncating.
  - Callers: `src/adapters/http/routes/ui_triggers.rs:329-331,365-367,522-524,549-551,597-599`

**Problem:** The page shows only a preview of at most 512 bytes, yet every render of `/ui/triggers` fetches up to about 50 MiB of `bytea` and runs full JSON parse/serialize work on each payload. This breaks the "bound work at every external boundary" rule in `src/AGENTS.md`.

**Fix direction:** Compute and store a redacted, bounded preview at ingest time (or in the worker), and have the inspector select only that column.

## 17. "Poll now (dry run)" renders raw internal errors, logs nothing, and has no rate limit

- **Severity:** low
- **Category:** security / bad-practice
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/http/routes/ui_triggers.rs:866-884`
  - `src/adapters/persistence/workflow/triggers_admin.rs:1425-1428`
  - `src/adapters/workflow_change_watch.rs:113-116,329-352,448-456`
  - Compare `src/adapters/http/app_error_impl.rs:110-112`, which sanitizes database errors.

**Problem:**
- Every non-`NotFound` error, including `AppError::Database`, `Internal` and cipher failures, is returned as a 200 fragment containing `err.to_string()`. Nothing is traced, so database and KEK failures show raw driver text to a desk manager and leave no log line.
- Each click makes a live outbound call with stored credentials (up to 30s and 1 MiB), with no per-user, per-watcher or per-company limit. That breaks the `src/adapters/http/AGENTS.md` rule to rate-limit before provider calls.

**Fix direction:** Map only user-actionable variants into the fragment, and propagate and log the rest. Add a per-watcher cooldown and a per-company concurrency cap.

## 18. The `skipped` item state can never be set in production

- **Severity:** low
- **Category:** architecture
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/workflow/change_watch.rs:248-256`: `mark_item_skipped` is called only from tests.
  - `src/adapters/persistence/workflow/change_watchers.rs:730-755`
  - `src/adapters/persistence/workflow/triggers_admin.rs:1343-1380`: the UI shows skipped counts and a reset button.

**Problem:** No workflow action or output marks an item skipped. Run inputs also don't carry the `content_digest` that the skip guard requires. The UI exposes state and controls for a feature that does not exist.

**Fix direction:** Add the workflow-side "skip item" action and include `content_digest` in per-item and batched inputs, or remove the port and its UI.

## 19. Breaches of the repository rules: string statuses, `&str` parameters that can be swapped, 230-line functions, `.is_ok()` on authorization, a 1,662-line adapter

- **Severity:** low
- **Category:** bad-practice (`src/AGENTS.md` rules)
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/persistence/workflow/admission_source.rs:9`, `admission.rs:70`, `external_triggers.rs:61`: trigger status stays a `String` compared with `!= "active"`, even though `ExternalTriggerStatus` exists.
  - `src/application/workflow/webhook_trigger.rs:200-204`: `resolve_active_endpoint(company_slug: &str, endpoint_key: &str)` is the argument-swap case; `CompanySlug` already exists.
  - `src/adapters/webhooks/ingress.rs:151-383` (`handle_delivery`, about 230 lines with numbered section comments). `src/application/workflow/webhook_trigger_worker.rs:180-410` (`process_delivery`, about 230 lines) repeats the "mark_dead_letter → Progressed/DeferredOrLost" block four times.
  - `mark_ignored` takes a `&'static str` reason; the typed `WebhookDeliveryIgnoreReason` required by the p02 review was never added.
  - `src/adapters/http/routes/ui_triggers.rs:247-264`: `resolve_scope` uses `authz.authorize(...).await.is_ok()`, so a database error looks like "not authorized" (an explicit `src/AGENTS.md` rule). It also runs several queries per desk on every request.
  - `src/adapters/persistence/workflow/triggers_admin.rs` (1,662 lines) holds validation, scope enforcement and dry-run diff orchestration, with only a port in `src/application/workflow/triggers_admin.rs`. `toggle_webhook` and `toggle_watcher` take `activate: bool` flag parameters.

**Fix direction:**
- Parse statuses into enums at the boundary, and use newtypes for the endpoint lookup.
- Extract phase helpers and a single "settle outcome" helper.
- Propagate non-denial authorization errors.
- Move trigger rules into an application use case (see #10), and split each toggle into separate pause and resume operations.

---

## Reviewed and found sound

- **HMAC verifiers:** all five use constant-time `ring::hmac::verify` over the exact raw bytes, with no algorithm confusion. Header length and candidate count are bounded. Stripe and Standard Webhooks check signed timestamps against the tolerance. Primary and unexpired secondary secrets are both tried.
- **Ingress body and enumeration:** the body is capped before buffering (`to_bytes(1 MiB + 1)`), and empty bodies get 400 before any lookup. Unknown, paused and invalid endpoints all return the same 401. The in-memory limiter is bounded to 4096 entries.
- **Delivery queue:**
  - Claims use `FOR UPDATE SKIP LOCKED` with fair per-company ordering.
  - Lease fencing is applied on every settle path, and settlement is atomic with admission.
  - The reaper and the poison-message path to `dead_letter` work.
  - Competing-claimant tests exist (`webhook_deliveries_tests.rs:891`, `external_triggers_e2e_tests.rs:1104`).
- **Change-watcher claiming:** a single `UPDATE … FOR UPDATE SKIP LOCKED` with per-company ranking. Every commit is fenced on worker, generation, status and expiry. A competing-claimants test exists (`change_watchers_tests.rs:1082`). Batched, whole-snapshot and per-item commits are crash-safe (deterministic firing ids, single transaction).
- **Diff engine:** the first poll seeds the baseline without firing. Hashing is canonical (sorted keys). Duplicate keys and pages over 500 items fail closed. Removal tracking is bounded.
- **Company scoping and IDOR:** every admin handler and query binds `company_id` and re-checks `scope.allows_channel`. Composite foreign keys enforce tenancy. Same-origin CSRF covers POST and DELETE. Page output is escaped everywhere.
- **Secret custody at rest:** secrets are stored as `enc:v2` with per-slot context. Read DTOs expose only booleans. Blueprint export omits secrets and endpoint keys. Imported webhooks start paused with no secret.
- **Config keys:** every key named in `docs/deploy.md` for this subsystem is actually read at startup.
