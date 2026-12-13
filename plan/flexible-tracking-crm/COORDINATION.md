# Plan coordination: flexible-tracking-crm

- Authority: /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead/plan/flexible-tracking-crm/COORDINATION.md
- Writer: root session (implement-neon-reviewed-2-4, conversation `ab46be1f-6121-442e-9021-33f1fce49a7a`, root = author; handed off from prior implement-opus-reviewed-2_4 root), worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead, branch `resume-interrupted-task`
- Revision: 18 (r18: p06 accepted in phase after 06C + S3/S4 final integration review FTC-P06-B3-R1 PASS; r17: p06 B2 accepted in phase; r16: p06 B1 accepted in phase; r15: p06 row added; p06 acknowledges FTC-N001–N004)

## Plan-wide instructions

### FTC-I001 / r1 — sequential phases in one worktree
Phases p01–p06 run in order in the same worktree and branch. Each phase starts only after the
previous phase is accepted in phase. No phase runs concurrently, so there are no shared fixtures
across phases; every database test creates its own `as_test_*` database.

### FTC-I002 / r1 — local build environment
On this machine every attribution cargo command runs with
`CARGO_PROFILE_DEV_STRIP=false CARGO_PROFILE_TEST_STRIP=false` (Rust 1.95.0 stripped dylibs fail
to load on Darwin 27) and `ATTRIBUTION_TEST_ADMIN_URL=postgres://mac03@127.0.0.1/postgres`.
These are environment variables only; no repository file changes.

### FTC-I003 / r1 — decisions
D1, D2 and D5 were approved as the plan defaults on 2026-12-08 (README). D3, D4 and D6 stay open;
retention values used in tests are not policy.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | root (author) | /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead | plan/flexible-tracking-crm/phases/p01/docs/TASK.md, HANDOFF.md — accepted in phase 2026-12-08 (digest 9bb2802c…349a) |
| p02 | root (author) | /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead | plan/flexible-tracking-crm/phases/p02/docs/TASK.md, HANDOFF.md — accepted in phase 2026-12-09 (digest bcbbcbf3…f8cee6) |
| p03 | root (author) | /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead | plan/flexible-tracking-crm/phases/p03/docs/TASK.md, HANDOFF.md — accepted in phase 2026-12-09 (digest 24527d86…7634) |
| p04 | root (author) | /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead | plan/flexible-tracking-crm/phases/p04/docs/TASK.md, HANDOFF.md — accepted in phase 2026-12-09 (digest 5d91a7d4…7d49) |
| p05 | root (author) | /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead | plan/flexible-tracking-crm/phases/p05/docs/TASK.md, HANDOFF.md — accepted in phase (B1 `d0009c09…ae02`, B2 `1b44ddd8…f4b3`; optional FTC-P05-B2-S1 carried to p06: CRM pages look up the first 100 campaigns/ads/stores per store) |
| p06 | root (author) | /Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead | plan/flexible-tracking-crm/phases/p06/docs/TASK.md, HANDOFF.md — **accepted in phase** 2026-12-13 (B1 `9e515d20…`, B2 `eba405ca…`, B3/06C `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`, FTC-P06-B3-R1 PASS; Docker/Linux-only checks remain CI-only; not committed) |

## Cross-phase notices

### FTC-N001 / r2 — from p02 to p06: activity retention key moved forward
p02 adds the required `ATTRIBUTION_ACTIVITY_RETENTION_DAYS` (1–10000, `RetentionPolicy.activities`) and sets it in every
launcher: `services/attribution/{src/test_support.rs, src/infra/config.rs, scripts/browser-sso.py,
scripts/container-smoke.py, config.env.example, README.md}` and `scripts/attribution/topology.py`. p06 must not add it
again. p02 enforces the period only when an activity is written and prunes nothing. p06 still adds activity pruning (by
`occurred_at`, which needs its own serving index or plan evidence), `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` and the
startup rule idle ≥ activity retention, and must set the idle key in the same launchers. The container/browser/topology
launchers are not run in p02 here; p06's full gate runs them. Status: **acknowledged by p06 (r15)**; closed.

### FTC-N002 / r1 — from p03 to p05 and p06: the derived entered-stages table
p03 adds `attribution_enrollment_stages_entered(company_id, store_id, campaign_id, enrollment_id, stage, entered_at)`. Its primary key is `(company_id, store_id, enrollment_id, stage)`. It has a foreign key to the enrollment and an index `(company_id, store_id, campaign_id, stage, entered_at DESC, enrollment_id DESC)`. `entered_at` is the enrollment's entry time, not the time the stage was entered.

- **Invariant:** for each enrollment, its rows are exactly the distinct non-null `to_stage` values among its retained rows in `attribution_enrollment_stage_changes`. Every writer of a history row with a `to_stage` also inserts `(enrollment, stage)` `ON CONFLICT DO NOTHING`, in the same transaction. In p03 those writers are `history()` and `stop_profiles` in `src/adapters/crm/enrollments.rs`. The p03 test helper `chains_are_unbroken` asserts the invariant after every enrollment test.
- **Decision (semantics):** "ever entered" means "entered according to retained history". It expires with history; it does not outlive it.
- **p06:**
  - Deletion order is entered stages, then stage history, then enrollments. The purge order in `prune.rs` already follows it.
  - Pruning history by `changed_at`: in the same transaction, delete the entered rows of each affected enrollment whose stage no longer appears as a `to_stage` among its retained history rows.
  - Profile erasure deletes the profile's entered rows before its history and enrollments.
  - p06 keeps the invariant check in its retention and erasure tests.
- **p05:** reads "ever entered" from this table (the `entered_stage` filter does). The campaign flow reads stage history by campaign (FTC-N004). Both see the same retained history. **Acknowledged by p05 (r12).**
- **Status:** acknowledged by p05 (r12) and p06 (r15); closed.

### FTC-N003 / r2 — from p04 to p05, p06 and the attribution-cookie plan: unsubscribe tokens, prospect links and new actor kinds
p04 adds `attribution_unsubscribe_tokens(id, company_id, store_id, kind, value, token, created_at)`. It is unique on `(company_id, store_id, kind, value)` and on `token`, and its only foreign key is to the store. `attribution_links` gains a nullable `profile_id`, with a foreign key to profiles, and `created_at`. A link with a `profile_id` is a prospect link. The gate is p04 TASK G1–G9, decision revision r2.

- **p06 (erasure, per plan 06 item 3):**
  - **Unsubscribe tokens.** A profile's tokens are deleted unless the address is suppressed; an exact or a domain entry counts. Tokens have no profile foreign key, so find them by (store, kind, value) from the profile's identifiers **before** those identifiers are deleted.
  - **Prospect links.** Set their `profile_id = NULL` before the profile row is deleted; the foreign key refuses the delete otherwise.
  - **Purge order.** Company purge deletes `attribution_unsubscribe_tokens` before `attribution_stores`, and links and clicks before profiles.
- **Actor kinds:**
  - `recipient` (suppressions, audit) and `service` (activities, enrollments, stage changes) are new values.
  - Erasure and reports must not assume user or merchant.
  - The p03 chain helper's creation row may carry `service`.
- **p06 (r2, test gap from review FTC-P04-B1-S2):** p04 proved `POST /u/{token}` refused (503 "not recorded", no entry) for a deleted company only. If p06 adds a suspended-company fixture, include `POST /u/{token}` in it.
- **p05:** `link.clicked` activities carry `scanner_suspected` and `scanner_rule`. Reports should be able to exclude suspected clicks.
- **Cookie plan:**
  - Prospect redirects must neither read nor set `ob_visitor`, and a prospect click never gets a visitor.
  - Orders attributed to a prospect-link click are not shown on the profile.
- **Status:** acknowledged by p06 (r15; p06 TASK G3, G4, G6, G10). Open until p05 and the cookie plan acknowledge.

### FTC-N004 / r1 — from p05 to p06: stage history carries its enrollment's campaign by foreign key
p05 gate B1 r3 changed the migration in place, based on G7 measurements:
- `attribution_enrollments` gains `UNIQUE(company_id, store_id, campaign_id, id)`;
- `attribution_enrollments_campaign_time` now `INCLUDE (profile_id, ad_id, stage)`;
- the history foreign key is now `(company_id, store_id, campaign_id, enrollment_id) → attribution_enrollments(company_id, store_id, campaign_id, id)`;
- new index `attribution_stage_changes_campaign_enrollment (company_id, store_id, campaign_id, enrollment_id, seq) INCLUDE (to_stage, changed_at)`.

The campaign flow reads history through that index with `campaign_id = $campaign`.

- **p06:**
  - Deletion order is unchanged: entered stages, then history, then enrollments.
  - Any new history writer must copy the enrollment's campaign; a mismatch now fails by foreign key.
  - History pruning by `changed_at` may use either history index.
- **Status:** acknowledged by p06 (r15); closed.
