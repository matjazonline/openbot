# FTC-P02-G-R2 — immutable record of architecture gate text, decision revision r2

Copied verbatim from TASK.md (sha256 44d9ff18256944321bdcb8c13d2334698c9fb342182abf26b3d541f079493df7) on 2026-12-09 by reviewer B. r2 amends r1 (logs/FTC-P02-G-R1.gate.md). Also below: FTC-N001 r2 as reviewed, from COORDINATION.md revision 3 (sha256 64180f4b94021e465bd871831c3993df19993603e19ad2e22bdb7d9309183ef0).

## Architecture gate revision r2 (2026-12-09; supersedes r1 where stated)

- **F1 → G7.** Adding the required `ATTRIBUTION_ACTIVITY_RETENTION_DAYS` changes every launcher that sets the existing
  retention keys. Updated in p02, all of them: `services/attribution/src/test_support.rs`, `src/infra/config.rs` (config
  tests: present, missing, 0 and 10001 refused), `scripts/browser-sso.py`, `scripts/container-smoke.py`,
  `config.env.example`, `README.md` (configuration table), and the repository script `scripts/attribution/topology.py`
  (run by CI). Found by `grep -rl ATTRIBUTION_AUDIT_RETENTION_DAYS` over the repository (excluding target/.git and
  archived plans). Checks: config unit tests, full service suite, `python3 -m py_compile` of the three Python launchers;
  running the container/browser/topology launchers here is not possible (Playwright/containers unavailable) → NOT
  EXERCISED, carried to the p06 full gate. FTC-N001 r2 lists these files.
- **F2 → G4/G5.** The fingerprint is declaration-independent: it hashes the submitted request — store, profile, type
  name, `occurred_at` normalized to a UTC-microsecond instant (needs no declaration), campaign, ad, and the properties
  exactly as submitted (JSON values, keys sorted). Property normalization for storage (timestamps to UTC) happens only
  after the fingerprint and only on insert. Consequence, stated in the contract: a retry must resend the same values;
  the same timestamp property written in another offset is a different request (409). Tests: an exact retry after a
  compatible type change (a new required property added) → 200 stored; an exact retry after the type is disabled → 200.
- **F3 → G3/G10.** `GET /v1/activities` requires a store: a key's own store; a user must name `store_id`
  (`store_required` otherwise). No cross-store activity list exists. The G6 in-use check is
  `EXISTS(… WHERE company_id, store_id, type_name = name)`, served by the type-and-time index. Before adding any third
  index, capture `EXPLAIN (ANALYZE, BUFFERS)` on a generated volume for: per-profile timeline, type filter, unfiltered
  store list, `channel` filter, `suppressed_at_write=true` filter, and the in-use `EXISTS`. Decision rule recorded with
  the plans: if the unfiltered store list sorts or scans more than one page's worth beyond the limit at the volume,
  add `(company_id,store_id,occurred_at DESC,id DESC)` (which then also serves channel/suppressed filters as a bounded
  index scan with filter) and record why; otherwise record why not.
- **F4 → G3.** Resolved conflict, recorded: 02A.4 lists `definitions:write` or `links:manage` for type `GET`; the plan
  README access table says `read` views everything here. For signed-in users the README governs: `GET` type routes need
  `read`. For keys, 02A.4 governs: `definitions:write`. Answer to B's question: yes, an `activities:write`-only key cannot
  read declarations; the contract says senders get declarations from the integration owner or hold a key with both
  scopes (any-of keys remain p04's decision). Tests: mode-3 reader `GET` 200; `activities:write` key `GET` 403.
- **F5 → verification plan.**
  - `NATURAL_RETRY` gains `POST /v1/activity-types` (identical definition → 200), `PATCH /v1/activity-types/{id}`
    (revision), `POST /v1/activities` (`activity_key`).
  - Cross-scope writes: an activity naming a profile of another store or company → 404; a campaign/ad of another store →
    400 `campaign_invalid`/`ad_invalid`; a type that exists only in another store → 400 `type_unknown`; a type `PATCH`
    with another store's key → 404.
  - Failed transaction: the adapter exposes `record_core(tx, company, store, actor, &Activity)`; the test runs it in a
    pool transaction (with the tenant lock taken by the same SQL as production), then rolls the transaction back — a
    failure after the insert and before commit — and asserts zero rows; the same request over HTTP then stores one row
    (201) and its retry returns 200.
  - Deleted company: the lifecycle test extends to type and activity routes (refused) and to the purge of
    `attribution_activities` and `attribution_activity_types`.
- **S1 adopted.** `POST /v1/activities` with type `link.clicked` → 400 `type_reserved` (before lookup). p04 revisits it
  when the service writes those activities itself.
- **S2 adopted.** "Identical definition" compares the normalized definitions: channel, direction, stage, and
  properties sorted by name with string `max_length` defaulted to 2000. `enabled` and `revision` are not compared; a
  matching disabled type is returned as it is (200, `enabled:false`).
- **S3 adopted.** FTC-N001 r2 adds: p02 enforces the period only at write and prunes nothing; p06 pruning by
  `occurred_at` needs its own serving index or plan evidence.


### FTC-N001 / r2 — from p02 to p06: activity retention key moved forward
p02 adds the required `ATTRIBUTION_ACTIVITY_RETENTION_DAYS` (1–10000, `RetentionPolicy.activities`) and sets it in every
launcher: `services/attribution/{src/test_support.rs, src/infra/config.rs, scripts/browser-sso.py,
scripts/container-smoke.py, config.env.example, README.md}` and `scripts/attribution/topology.py`. p06 must not add it
again. p02 enforces the period only when an activity is written and prunes nothing. p06 still adds activity pruning (by
`occurred_at`, which needs its own serving index or plan evidence), `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` and the
startup rule idle ≥ activity retention, and must set the idle key in the same launchers. The container/browser/topology
launchers are not run in p02 here; p06's full gate runs them. Status: open until p06 acknowledges.
