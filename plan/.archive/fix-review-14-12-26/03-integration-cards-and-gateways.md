# Fix review 03 — Connect and secret cards, gateways, and change-watcher skips

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source: commit `2a208483`, phases p02 and p03 of plan `plan/.archive/fix-connections`.
Status: implemented, 2026-12-15, with the deviations and the one deferral listed under Outcome.

## Outcome

When this phase is done:

- A connect or secret card can be submitted again after any partial failure, and the retry
  succeeds.
- A card refuses a submit once its wait is no longer open.
- A card refuses a submit when its recipient pin is gone.
- A gateway action is labelled read-only only if its HTTP method is safe.
- Gateway discovery is paginated, cached and visibly bounded.
- Gateway connect leaves no orphaned credential.
- The docs say what skipping a watcher item actually does.

## Findings

### 3.1 A secret card completes once per (recipient, key), and one failed submit kills it (high, CONFIRMED (re-read))

**Where:**

- `src/adapters/http/routes/ui_vault_cards.rs:730-780`. Submit makes four separate commits:
  `create_static_account`, `confirm`, `record_event`, then resume.
- `src/adapters/persistence/integrations/accounts.rs:514`. `create_static_account` is a plain
  INSERT.
- The migration's `UNIQUE (owner_namespace, owner_subject, key)`, around line 15905.

**Scenario:**

1. A workflow pins `secret_key: "stripe-billing-key"`, as the registry example does.
2. The recipient saved that key on an earlier run. Alternatively, the first POST created the
   account and then `confirm` or the 2 s-bounded `record_event` failed.
3. Every later POST returns 409 "Vault account changed; reload before trying again".
4. The run stays parked until its 24 h deadline.

**Related gaps:**

- Neither POST checks `wait_state` before its side effects; only the GET handlers do. A submit
  against an expired or cancelled card still creates the account, still confirms a live
  proposal, and reports "saved".
- The wait sweeper (`src/adapters/persistence/workflow/waits.rs:468`, `select_due`) does not
  resume an event wait whose event was recorded but not consumed.

### 3.2 `request_connect` cannot produce a credential the workflow can use (high, CONFIRMED (traced))

**Where:**

- `src/adapters/persistence/integration_bindings.rs:182`: a proposal lives 10 minutes.
- `src/adapters/persistence/workflow/integration_cards.rs:48,154,349-369`: a card defaults to
  24 h.
- `src/adapters/http/routes/ui_vault_cards.rs:255-271,423-433`.

**Without `proposal_id`:** the step returns `{status, app, account_id, destination}` for a
personal vault account. No grant exists, and no registry step consumes `account_id`. This is
code only tests reach.

**With `proposal_id`:**

- The proposal comes from a manager's interactive POST (`ui_vault_bindings.rs:47`) or from the
  gateway bridge.
- Once the proposal is 10 minutes old, GET and POST return 403 while the wait is still
  `waiting`. The run parks until its deadline.

**Docs:** `docs/vault-integrations.md:72` lists `proposal_id` without this lifetime.

### 3.3 Recipient pinning fails open when the pin row is gone (high, PLAUSIBLE)

**Where:**

- `src/adapters/http/routes/ui_vault_cards.rs:876-886`.
- `src/adapters/persistence/workflow/integration_cards.rs:851-864`.
- The migration's cascades on `workflow_integration_card_waits`, around lines 23814-23817.

**What happens:**

- The pin cascades away when the recipient's `users` row is deleted (`user_lifecycle.rs:120`) or
  the card message is deleted. The `workflow_waits` row stays `waiting`.
- The route then sees `NoneOnRun` and falls back to `authorize_run_event_resume`.
- That fallback admits desk or thread members and company managers.
- Any of them can post their own account or secret with correlation `connect-card:<execution>`
  and resume the step.
- The app, destination and `secret_key` pins are lost along with the recipient pin.

**Unverified link:** that `resume_on` completes a card step with no pin row. This is inferred
from the `wait.event` test, which uses the same fallback.

### 3.4 A gateway's `read_only` label on a POST is trusted (high, CONFIRMED (re-read))

**Where:**

- `src/adapters/integrations/gateways/mod.rs:102-113`: only DELETE, PUT and PATCH are refused.
- `:134-140` (`effective_approval_required`).
- `:559-569`.

**Scenario:**

1. Discovery returns `{"method":"POST","read_only":true}` for a mutating action.
2. The action imports as `ActionEffect::Read` with `approval_required = false`, even though the
   admin did not tick auto-approve.

This is the unverified label that `src/AGENTS.md` ("Check a declared classification") names. It
also contradicts "writes default to Require approval" in the docs.

### 3.5 Gateway discovery fails on realistic catalogues and runs uncached on every view (medium, CONFIRMED (traced); vendor shape PLAUSIBLE)

**Where:**

- `src/adapters/integrations/gateways/mod.rs:295-353,649-651`.
- `src/adapters/guarded_http.rs:190-222`.
- `src/application/workflow/http.rs:19`, where `MAX_HTTP_RESPONSE` is 32 KiB.
- `src/application/integrations/catalog/mod.rs:294`.

**What happens:**

- Discovery is one unpaginated GET, capped at 32 KiB.
- A catalogue with more than a few dozen actions exceeds the cap. The catalog then silently
  shows nothing, and import returns 503.
- There is no cache and no memo of failures; the MCP directory has both.
- Every `/ui/integrations` load and every catalog search fragment makes a live call with the
  deployment key.
- Sources are awaited one after another, each with a 30 s client timeout
  (`src/adapters/mcp/policy.rs:135-136`).

**Unverified:** the paths `/api/v1/actions` and `/v1/connect/actions` and their response shape
carry no vendor-doc citation. They are tested only against a loopback fake.

### 3.6 Gateway connect stores the key before the connection exists, under a per-user key (medium, CONFIRMED (traced))

**Where:** `src/adapters/integrations/gateways/mod.rs:452-506`.

**Scenarios:**

- `create_http` fails because of the slug uniqueness or the cap. The vault account
  `gateway-<kind>-<slug>` keeps the key as an orphan, and a retry returns 409.
- The same admin connects the same gateway and slug in a second company: 409, because the vault
  key is unique per user, not per company.
- Reconnecting after Disable fails the same way.

### 3.7 `skipped` is documented as more than it does (low, CONFIRMED (traced))

**Where:**

- `src/application/workflow/change_diff.rs:351-376`.
- `src/adapters/persistence/workflow/change_watchers.rs:113-124`.
- `docs/workflow-operations.md:708`.

**What skipping actually does:**

- Any change to the item's fingerprint re-emits it as `updated` and clears the skip. Unchanged
  items were never re-reported anyway.
- The only effects are:
  - a suppressed `removed` event when a skipped item vanishes (with `track_removals`);
  - the Reset button re-reports the item.

The code intends this, but the docs state none of it.

### 3.8 Tests miss the competing-claimant rule and the router (medium, CONFIRMED (traced))

**Where:**

- `src/adapters/http/routes/ui_vault_cards_step_tests.rs:468,886`: tests call the handlers with a
  hand-built workspace, and the double confirm is sequential.
- `src/adapters/persistence/workflow/watch_skip_tests.rs:1126`: the steps are interleaved in
  order, not raced.
- `WRITE_ROUTES` CSRF tests use a synthetic router with stub handlers. They prove the middleware,
  not that the routes are mounted.

## Decisions

- **D3.1 — re-asked key:**
  - A secret card for a key the recipient already holds replaces the stored value, which is a
    rotation.
  - The card states this before submit.
  - The account keeps its id, and `authorization_revision` advances.
- **D3.2 — `request_connect` without `proposal_id`:**
  - Remove that mode, since nothing consumes its output.
  - Re-add it only together with a step that consumes the `account_id` it returns.
  - With `proposal_id`, the proposal's lifetime is tied to the card wait (step 3).

## Steps

1. **Reproduce through the mounted router** (`infra::app` with test state), not the handler
   functions, and record results:
   - **3.1:** a second secret card for an existing key returns 409. A POST after cancellation
     still creates the account.
   - **3.2:** a card with an 11-minute-old proposal returns 403 while the wait is `waiting`.
   - **3.3:** delete the recipient user, then submit as a desk member. Prove or drop the finding.
   - **3.4:** import a POST action labelled read-only. Check that it auto-allows.
2. **Secret and connect submits converge (3.1):**
   - Before any side effect, both POSTs check, in the same read as the pin, that the wait is
     `waiting` and its run is live. Otherwise they render the card's closed state.
   - `create_static_account` becomes create-or-replace for `(owner, key)` under D3.1, behind an
     explicit port method. It is not a silent upsert at every call site.
   - `confirm` is idempotent for the same proposal and account.
   - `record_event` is keyed by the card correlation.
   - The wait sweeper resumes an event wait whose matching event is recorded but not consumed. A
     crash between record and resume therefore heals.
3. **Proposal lifetime (3.2):**
   - When a card parks with a `proposal_id`, extend that proposal's expiry to the wait deadline in
     the park transaction.
   - Refuse parking if the proposal is already expired or consumed. Fail the step with
     `integration.proposal_unavailable`; do not park.
   - Remove the no-proposal mode (D3.2) from the registry, compiler, examples and docs.
4. **Fail closed without a pin (3.3):**
   - A wait whose correlation carries a card prefix (`connect-card:`, `secret-card:`) never falls
     back to `authorize_run_event_resume`.
   - Deleting the recipient fails the waiting card step terminally (`integration.recipient_gone`)
     in the same transaction as the pin cascade. Do this through the user-deletion path, not
     with a trigger that hides the effect.
5. **Read-only label (3.4):**
   - Accept `read_only` only for GET and HEAD, as an allowlist.
   - For any other method the label is refused at validation; import as a write with approval
     required unless the admin ticks auto-approve.
6. **Discovery (3.5):**
   - Rewrite both bridges from the vendors' current API documentation and cite the pages next to
     the code. If either one cannot be verified, remove it from `docs/vault-integrations.md` and
     the UI until it is.
   - Paginate per the docs.
   - Give discovery its own bounded response limit. Per the root `AGENTS.md` raised-limit rule,
     a test must fail when a fixture approaches the limit, and the UI must report truncation.
   - Cache results per source with a TTL and a failure memo, as the MCP directory does.
   - Fetch sources concurrently, each with its own timeout.
   - Show "catalogue unavailable" instead of an empty list.
7. **Gateway connect order (3.6):**
   - Validate the slug and cap first.
   - Create the HTTP connection and the vault account in one application operation. Include the
     company in the vault key (`gateway-<company>-<kind>-<slug>`).
   - If a later step fails, delete the account it created.
   - Reconnecting after Disable reuses the existing account.
8. **Skip docs (3.7):** describe the real effects in `docs/workflow-operations.md` and the
   workflow-language reference: suppression until the content changes, the suppressed
   `removed` event, and Reset.
9. **Tests (3.8):**
   - Mount the real router for every new POST, covering CSRF and authorization.
   - Race two concurrent submits of one card: exactly one resumes, and the other renders
     "already saved".
   - Race `watch.skip_item` against a concurrent poll with real tasks.

## Focused checks

- **Router, DB:**
  - 3.1 rotation;
  - a retry after an injected `record_event` failure succeeds;
  - a POST to a closed card has no side effects;
  - the sweeper resumes a recorded event.
- **DB:**
  - a proposal is extended at park;
  - an expired proposal at park fails the step;
  - the no-proposal mode is refused by the compiler.
- **Router:**
  - after the recipient is deleted, a desk member's submit is refused and the step fails with
    `integration.recipient_gone`.
- **Unit:**
  - a `read_only` POST is refused;
  - a GET imports as a read.
- **Unit, integration:**
  - paginated discovery against fixtures shaped like the documented responses, including a
    second page and an error response;
  - the cache absorbs repeated catalog loads;
  - truncation is reported.
- **DB:** a failed `create_http` leaves no vault account; two companies can each connect the
  same slug.
- **Gates:**
  - `scripts/integration-boundary.py`
  - `scripts/check-integration-docs.py`
  - `scripts/workflow-sample-boundary.py` (the examples change)
  - `cargo sqlx prepare --check`

## Outcome

Implemented 2026-12-14/15.

- 3.1: a closed card renders without side effects. A secret card saves by key and replaces the
  value of the recipient's existing account (D3.1), retrying a racing create up to three times.
  The card's event id is keyed by its correlation (`keyed_uuid`), so a retry is a duplicate.
  The wait sweeper resumes a recorded but unconsumed event.
- 3.2 (D3.2): `integration.request_connect` requires `proposal_id`. Parking extends the
  proposal to the wait deadline or fails with `integration.proposal_unavailable`. The proposal
  records `confirmed_by` and `confirmed_account_id`: its confirmer may replay the confirm with
  the same account, which refreshes the grant; anyone else gets a conflict.
- 3.3: a card correlation never falls back to `authorize_run_event_resume`.
- 3.4: `read_only` holds only for GET and HEAD.
- 3.5: the Composio and Pipedream bridges were **removed**, because both vendors' APIs no longer
  match them (checked 2026-12-14). Enabling either stops startup. Only the self-hosted action
  gateway remains, so its pagination and cache items do not apply.
- 3.6: the gateway's vault key is per company and kind, and a retry reuses the account.
  **Deviation:** the account is not deleted when a later step fails; reuse by key covers the
  retry that the deletion was for.
- 3.7: `docs/workflow-operations.md` says what a skip changes.
- Account deletion fails every card still waiting on the deleted user, in the same transaction.
  **Deviation in name only:** the reason is `workflow.recipient_gone`, because the schema derives
  a failed wait's reason as `'workflow.' || failure_code`.
- 3.8: concurrent secret submits resume the card once; a skip racing an unchanged poll survives.
  **Not done:** tests through the mounted router. The only `AppState` builder is production
  setup, so the card POSTs are tested through their handlers.
