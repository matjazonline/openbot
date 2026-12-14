# Fix review 05 — Attribution CRM findings (handoff to bizi44)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commit: `cd404ffa` (plan `plan/.archive/flexible-tracking-crm`, p01–p06).
Status: handoff, 2026-12-14. **Do not implement this in Openbot.** `plan/todo.md` ("Remove the
attribution service") removes `services/attribution/` from this repository. The service,
including the CRM, now lives in bizi44 (copied 2026-12-13, bizi44 `0bc429f0a`).

Copy this file into bizi44's plan directory and fix it there. The paths below are relative to
`services/attribution/`, and line numbers are as of Openbot HEAD `e0aa730b`. The service did not
change between `cd404ffa` and that HEAD.

## Findings

### 5.1 Erasure turns a contact's prospect links into live tracked links (high, CONFIRMED (re-read))

- **Where:**
  - `src/adapters/crm/erasure.rs:205`. Step 6 sets `profile_id=NULL` and leaves the link
    enabled.
  - `src/adapters/catalog/postgres.rs:305-336`. The untracked branch requires
    `profile.is_some() && !prospect_links`.
- **Scenario:** a store has prospect tracking off, or turns it off later. Organization X is
  erased. X then clicks the link still in its inbox. A click row is stored and `ob_click` is
  appended, feeding attribution. The link id is unique to X, so tracking of an erased contact
  continues indefinitely.
- **Promise broken:** `README.md:470` says "While the setting is off, prospect links redirect
  without `ob_click` and store nothing".
- **Fix:** erasure disables a prospect link. Mark it `erased`, and have the redirect send the
  visitor to the destination untracked. Do not convert it to an ordinary link.
- **Test:** add the setting-off case next to `erasure_tests.rs:261-292`.

### 5.2 Every CRM read takes the exclusive tenant row lock (high, CONFIRMED (re-read) for the lock; the timing is PLAUSIBLE)

- **Where:**
  - `src/adapters/identity/tenants.rs:15` (`FOR UPDATE` on `attribution_tenants`), reached from
    every `begin()` in `adapters/crm/{reports,segments,enrollments}.rs`.
  - `src/infra/config.rs:38` (`lock_timeout=2000`).
  - `adapters/crm/segments.rs:238` (2 s statement deadline).
- **Scenario:** a client fetches analytics for several campaigns in parallel (8 per company are
  admitted, `adapters/setup/admission.rs:21`), each taking 0.5–1 s. Any write queued behind them
  for more than 2 s gets a lock timeout. This affects `/r/{code}` redirects
  (`adapters/catalog/postgres.rs:285`), `POST /u/{token}` (`adapters/crm/outreach.rs:148`) and
  activity writes. The visitor or recipient sees a 503.
- **Promise broken:** `REPORTING.md:82-84` says a slow read "briefly delays" writes.
- **Fix:**
  - Reads take `FOR SHARE` or a tenant-status read without a row lock. Writes keep
    `FOR UPDATE`.
  - Re-check tenant state at commit for writes only.
  - Add a test with a write queued behind several concurrent slow reads.

### 5.3 Unsubscribes are dropped under the sender's own load (high, CONFIRMED for the drop path)

- **Where:**
  - `src/adapters/crm/http.rs:881-911`. `/u/{token}` shares the company's 8-slot admission with
    API traffic.
  - The 429 is asserted at `outreach_tests.rs:520-529`.
- **Scenario:** during a blast, the sender records `email.sent` with 8 or more workers. A
  one-click unsubscribe arriving in that window gets 429 "Not recorded", and nothing is stored.
- **Fix:**
  - Give recipient endpoints their own admission pool, separate from sender traffic.
  - On any refusal, durably queue the unsubscribe by token and apply it asynchronously.
  - Unsubscribe is a notification whose loss changes behaviour, so it must not be
    fire-and-forget.
  - Document this in the README.

### 5.4 Retention deletes the stage an enrollment currently holds (medium, CONFIRMED (re-read))

- **Where:**
  - `src/adapters/retention/prune.rs:75-94`. The entered row is deleted whenever no retained
    history row enters that stage; the current stage is not exempt.
  - `adapters/crm/enrollments.rs:741-748`.
  - `contract/attribution.openapi.json:6744` ("ever entered") and `:7027` ("first row is the
    creation").
- **Scenario:** retention is 30 days, and an enrollment has sat in `contacted` for 31 days.
  `entered_stage=contacted` then omits it, so a sender who skips already-contacted prospects
  contacts it again. The flow report counts it as `no_stage`, and `median_days_waiting` loses
  the longest waits.
- **Fix:**
  - Never prune the entered row for the enrollment's current stage, or the history row that
    entered it.
  - Change the OpenAPI and README wording from "ever" to the retention-bounded truth.

### 5.5 Suppression stop is bypassed by a finality edit or an activity (medium, CONFIRMED)

- **Where:** `adapters/crm/enrollments.rs:150-198` (`put_stages`), `:414-479` (`advance`),
  `:516-520` (the only guard).
- **Scenario:** a suppressed profile's final enrollment is made non-final. Its enrollment then
  reopens, and later activities advance it.
- **Fix:**
  - `put_stages` re-stops suppressed profiles' enrollments when finality changes.
  - `advance` refuses to advance a suppressed profile.

### 5.6 Erasing with `suppress_identifiers` on a domain identifier blocks the whole domain (medium, CONFIRMED path)

- **Where:**
  - `src/adapters/crm/erasure.rs:52-63`, `src/adapters/crm/postgres.rs:825`,
    `src/adapters/crm/enrollments.rs:629-675`.
  - Ordering: `src/adapters/retention/mod.rs:95-110`.
- **Scenario:** erasing organization "Acme" (`domain: acme.com`) suppresses every profile at
  acme.com and stops their enrollments. Separately, the domain pass can take the whole batch
  budget, which starves `erase_marked`.
- **Fix:**
  - Erasure suppresses email and phone identifiers only, unless the caller names domains
    explicitly.
  - Budget the domain pass separately from erasure.

### 5.7 Lifting a suppression after erasure orphans a plaintext unsubscribe token (medium, CONFIRMED)

- **Where:** `src/adapters/crm/postgres.rs:845-863`.
- **Promise broken:** `operations.md:73-79` ("exactly two places").
- **Fix:** `unsuppress` deletes tokens whose profile is gone in the same transaction. Store
  tokens hashed.

### 5.8 Smaller findings

- **Scanner rule bypassed by link reuse.** A reused prospect link defeats the 120 s scanner rule
  (`src/adapters/crm/outreach.rs:317-324,414`). Measure from the send, using an `issued_at` that
  is refreshed when the link is reused for a new send. Make the sibling rule look forward as
  well as back.
- **Idle-erasure of active organizations.** An organization is idle-erased while its members are
  active (`erasure.rs:255`). Either touch the organization on member activity, or document the
  behaviour.
- **"Unreachable on every route" is not yet true.** Enrollments, enrollment history and the
  activity list ignore `erasing_at` (`enrollments.rs:679-685,836`, `activities.rs:499-511`). Add
  the predicate to each.
- **Missing campaign index.** Campaign analytics have no `(company, store, campaign_id,
  occurred_at)` index (`reports.rs:52`, migration `:507-512`). Collect `EXPLAIN (ANALYZE,
  BUFFERS)` first.
- **Stage removal ignores segments.** Removing a stage does not check segments that name it
  (`enrollments.rs:178-190`). Refuse it, or mark those segments invalid.
- **Wrong store's segment.** The profile list evaluates another store's segment under the
  selected store (`pages.rs:382-394`). Bind segment loads to the store.
- **Silent truncation.** Two page tables truncate without saying so (`pages.rs:884-888,
  482-492`). Render the next link or a "showing N of more" notice.

## Checked and sound in the review

- Tenant and store scoping, and composite FKs.
- Key scopes.
- Identifier normalisation and races.
- Activity idempotency.
- Segment SQL parameterisation.
- Enrollment concurrency (history and entered rows are written in one transaction; competing
  writer tests exist).
- Erasure engine ordering.
- Retention configuration validation.
- Page escaping and CSRF.

## Openbot-side action

None, beyond the existing todo: remove `services/attribution/` and its wiring as listed in
`plan/todo.md`.
