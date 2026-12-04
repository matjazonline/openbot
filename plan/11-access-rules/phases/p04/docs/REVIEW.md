# 11A-P04 Review Record

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Round `11A-P04-D1-R1` — Architecture gate (`11A-P04-D1` revision 1)

- **Date:** 2026-12-03
- **Stage:** Architecture gate (`11A-P04-D1` revision 1, covering batches 04A–04F)
- **Reviewer:** Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
- **Artifact identity:**
  - Phase start / review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a` (`plan08_ph1`)
  - Digest: `78850b85973a0b6944ea155ef4a071bb1f458cd7c14cd513e9288c2931bdae7e`
  - Exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`
  - Preserved pre-existing untracked work ignored: `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`
- **Plan coordination:** `plan/11-access-rules/COORDINATION.md` revision 7 (`logs/11A-P04-D1-r1-coordination.md`); freshness verified before and after review.
- **Review note:** `11A-P04-D1-R1` in [`agent-review-notes.md`](agent-review-notes.md#11a-p04-d1-r1)
- **Outcome:** **CHANGES REQUIRED** — revise `11A-P04-D1` to address all actionable findings below before starting implementation edits.

### Linked findings ([`agent-review-findings.md`](agent-review-findings.md))

**Actionable defects (blocking gate pass):**
- [`11A-P04-D1-F1`](agent-review-findings.md#11a-p04-d1-f1) (**High**, D1.1 / 04A): Upper gates (`controllable_run`, `ui.company` in `ui/runs/{controls,history}.rs`, `ReconciliationService::reconcile_on`, and `resources.rs:83` messaging inspection) still demand root or company admin.
- [`11A-P04-D1-F2`](agent-review-findings.md#11a-p04-d1-f2) (**High**, D1.1 #6 & D1.6 / 04A & 04F): SQL twin `public.workflow_escalation_agent_eligible` (`init_schema.sql:19256-19273`) still requires `member.role IN ('owner','admin')` and `principal_direct_can_view` on the agent's own inbox.
- [`11A-P04-D1-F3`](agent-review-findings.md#11a-p04-d1-f3) (**High**, D1.6 Part 1 / 04F): Direct-address agent execution under non-owner `run_as` breaks in `message.rs:49`, `local_agents/mod.rs:179`, `jev_authorization.rs:111` (and `channel_reply.rs:377` reviewers); SQL/Rust `principal_direct_can_view` consumers (`workflow_follow_reviewer_eligible`, `notification_target_can_view`, `run_counts`, `delivery/read`, `view_visibility`, `attention`) lack `thread_id`/dispositions; `inbox.rs:177` strips agent inboxes and `reads.rs` post-payload rechecks only check inbox-open.
- [`11A-P04-D1-F4`](agent-review-findings.md#11a-p04-d1-f4) (**Medium-High**, D1.6 Part 2 / 04F): `writable_address_directory` (`routing.rs:964-971`) filters via Rust `direct_access` (advertising unwritable private agents), owner-write standing to sub-unit agents is left as a `"wait: check"` note, and `Principal::direct_access` disposition is unspecified.
- [`11A-P04-D1-F5`](agent-review-findings.md#11a-p04-d1-f5) (**Medium-High**, D1.4 / 04D): `binding.run_as_cannot_see_desk` conflicts with existing provisioning callers (`provisioning_department.rs`, `blueprint_apply/bindings.rs`, `provisioning.rs`) when a root admin or grandparent lead lacks desk view; `set_enabled_on` is phrased as an open question and `channel_reply::selected_on` is unaddressed.
- [`11A-P04-D1-F6`](agent-review-findings.md#11a-p04-d1-f6) (**Medium**, D1.3 / 04C): Behavior when `public.default_unit` returns `NULL` for workflow definition creation (`definitions.rs`, `authoring_reads.rs`, `unit_resources.rs`, `docs/departments.md`) is unspecified.
- [`11A-P04-D1-F7`](agent-review-findings.md#11a-p04-d1-f7) (**Low**, D1.2 / 04B): `department_workspace/mod.rs:255` settings menu still gates `"Spend caps"` on `capabilities.manages(id)` instead of `capabilities.manages_budgets(department)`.

**Optional suggestions (non-blocking):**
- [`11A-P04-D1-F8`](agent-review-findings.md#11a-p04-d1-f8) (**Low**, D1.1 & D1.5): Clarify `desk.kind = 'desk'` filtering in `binding_options` and fix the `"17"` vs `"15"` caller-group count typo in D1.1.

---

## Round `11A-P04-D1-R2` — Architecture gate recheck (`11A-P04-D1` revision 2)

- **Date:** 2026-12-03
- **Stage:** Architecture gate recheck (`11A-P04-D1` revision 2, covering batches 04A–04F)
- **Reviewer:** Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
- **Artifact identity:**
  - Phase start / review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a` (`plan08_ph1`)
  - Digest: `78850b85973a0b6944ea155ef4a071bb1f458cd7c14cd513e9288c2931bdae7e`
  - Exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`
  - Preserved pre-existing untracked work ignored: `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`
- **Plan coordination:** `plan/11-access-rules/COORDINATION.md` revision 7 (`logs/11A-P04-D1-r1-coordination.md`); freshness verified before and after recheck.
- **Review note:** `11A-P04-D1-R2` in [`agent-review-notes.md`](agent-review-notes.md#11a-p04-d1-r2)
- **Outcome:** **PASS** for decision revision `11A-P04-D1` revision 2 at baseline digest `78850b85973a0b6944ea155ef4a071bb1f458cd7c14cd513e9288c2931bdae7e`. Implementation of batch `11A-P04-B1` may proceed.

### Rechecked findings ([`agent-review-findings.md`](agent-review-findings.md))

- [`11A-P04-D1-F1`](agent-review-findings.md#11a-p04-d1-f1) — **Fixed / Resolved**
- [`11A-P04-D1-F2`](agent-review-findings.md#11a-p04-d1-f2) — **Fixed / Resolved**
- [`11A-P04-D1-F3`](agent-review-findings.md#11a-p04-d1-f3) — **Fixed / Resolved** (non-blocking implementation note: use `'decision_reviewer'` and `'decision_information'` for `notifications.source_kind` in `notification_source_thread_id`)
- [`11A-P04-D1-F4`](agent-review-findings.md#11a-p04-d1-f4) — **Fixed / Resolved**
- [`11A-P04-D1-F5`](agent-review-findings.md#11a-p04-d1-f5) — **Fixed / Resolved**
- [`11A-P04-D1-F6`](agent-review-findings.md#11a-p04-d1-f6) — **Fixed / Resolved**
- [`11A-P04-D1-F7`](agent-review-findings.md#11a-p04-d1-f7) — **Fixed / Resolved**
- [`11A-P04-D1-F8`](agent-review-findings.md#11a-p04-d1-f8) — **Fixed / Resolved** (optional)


---

## Round `11A-P04-B1-R1` — Batch implementation review (`11A-P04-B1`, 04A–04F)

- **Date:** 2026-12-04
- **Stage:** Batch implementation review (`11A-P04-B1`, covering batches 04A–04F against `11A-P04-D1` revision 2)
- **Reviewer:** Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
- **Artifact identity:**
  - Review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a` (`plan08_ph1`)
  - Digest: `bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631`
  - Exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`
  - Evidence manifest: `logs/11A-P04-B1-R1.evidence.json` (`check-evidence.py`: valid, `PASS: 5, FAIL: 0, NOT EXERCISED: 0`)
- **Plan coordination:** `plan/11-access-rules/COORDINATION.md` revision 7 (`logs/11A-P04-D1-r1-coordination.md`); freshness verified before and after review.
- **Review note:** `11A-P04-B1-R1` in [`agent-review-notes.md`](agent-review-notes.md#11a-p04-b1-r1)
- **Outcome:** **CHANGES REQUIRED** — fix the two actionable High-severity defects below and submit for recheck (`11A-P04-B1-R2`).

### Linked findings ([`agent-review-findings.md`](agent-review-findings.md))

**Actionable defects (blocking batch pass):**
- [`11A-P04-B1-F1`](agent-review-findings.md#11a-p04-b1-f1) (**High**, 04F / SQL & Notifications): `public.notification_source_thread_id` (`init_schema.sql:20636-20680`) queries `workflow_decisions.id = source_id` for `'decision_reviewer'` and `'decision_information'` instead of joining `workflow_reviewer_notices` / `workflow_decision_information_notices` (returning `NULL` and hiding/withdrawing all non-owner decision notifications on agent direct threads), does not scope `'delivery'` to the delivery's own inbox/thread (`workflow_message_destinations`/`channel_reply_contexts` or matching `(channel_id, principal_id)`), and queries `thread_messages` instead of `room_message_addressees` for `'room_mention'`.
- [`11A-P04-B1-F2`](agent-review-findings.md#11a-p04-b1-f2) (**High**, 04D / Concurrency): `BindingLifecycle::save_binding` (`bindings.rs:30-40,251`), `SchedulePersistence::{create,update,set_enabled}` (`schedules.rs:449,482-532`), and `PostgresBlueprintApply::apply` (`blueprint_apply/mod.rs:71`) call `association::authorize_association(..., run_as, desk)` (`FOR SHARE OF access_grant, account` on `users(run_as)`) after acquiring `companies FOR NO KEY UPDATE` without pre-locking `run_as` in `users ORDER BY id FOR SHARE` when `run_as != actor`, creating an AB/BA deadlock risk against `user_lifecycle::lock_account_on`.

**Optional suggestions (non-blocking):** None.


---

## Round `11A-P04-B1-R2` — Batch implementation review recheck (`11A-P04-B1`)

- **Date:** 2026-12-04
- **Stage:** Batch implementation review recheck (`11A-P04-B1-F1`, `11A-P04-B1-F2`)
- **Reviewer:** Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
- **Artifact identity:**
  - Review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a` (`plan08_ph1`)
  - Digest: `08e395e805a8b2b96878f88a0bb4a19b0ded17cc9b53991449bcd930461b7c72`
  - Exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`
  - Evidence manifest: `logs/11A-P04-B1-R2.evidence.json` (`check-evidence.py`: valid, `PASS: 6, FAIL: 0, NOT EXERCISED: 0`)
- **Plan coordination:** `plan/11-access-rules/COORDINATION.md` revision 7; freshness verified before and after recheck.
- **Review note:** `11A-P04-B1-R2` in [`agent-review-notes.md`](agent-review-notes.md#11a-p04-b1-r2)
- **Outcome:** **CHANGES REQUIRED** — both R1 production defects (`F1`, `F2`) are fixed; fix the single test-only verification defect `11A-P04-B1-F3` in `follow_reviewer_tests.rs` and submit for quick recheck (`11A-P04-B1-R3`).

### Rechecked & new findings ([`agent-review-findings.md`](agent-review-findings.md))

- [`11A-P04-B1-F1`](agent-review-findings.md#11a-p04-b1-f1) — **Fixed / Resolved** (production SQL in `init_schema.sql:20635-20704` verified; test assertion bug tracked as `11A-P04-B1-F3`)
- [`11A-P04-B1-F2`](agent-review-findings.md#11a-p04-b1-f2) — **Fixed / Resolved** (`users(run_as) -> companies` pre-locking verified across `bindings.rs`, `schedules.rs`, `blueprint_apply`, and `action_account_hints.rs`, with competing-claimant test passing)

**Actionable defects (blocking pass):**
- [`11A-P04-B1-F3`](agent-review-findings.md#11a-p04-b1-f3) (**Medium**, 04F / Verification): `agent_thread_view_notification_source_thread_id_and_decision_notifications` (`follow_reviewer_tests.rs:571-618`) swaps `$3` (`thread`) and `$4` (`viewer`) in `notification_target_can_view` and uses a non-root `add_member` `INSERT` that never fires `notification_membership_recheck` (`AFTER DELETE OR UPDATE OF access_level`) on `member` or `informed_member`.

**Optional suggestions (non-blocking):** None.


---

## Round `11A-P04-B1-R3` — Batch implementation review recheck (`11A-P04-B1`)

- **Date:** 2026-12-04
- **Stage:** Batch implementation review recheck (`11A-P04-B1-F3`)
- **Reviewer:** Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
- **Artifact identity:**
  - Review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a` (`plan08_ph1`)
  - Digest: `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1`
  - Exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`
  - Evidence manifest: `logs/11A-P04-B1-R3.evidence.json` (`check-evidence.py`: valid, `PASS: 3, FAIL: 0, NOT EXERCISED: 0`)
- **Plan coordination:** `plan/11-access-rules/COORDINATION.md` revision 7; freshness verified before and after recheck.
- **Review note:** `11A-P04-B1-R3` in [`agent-review-notes.md`](agent-review-notes.md#11a-p04-b1-r3)
- **Outcome:** **PASS** for Batch `11A-P04-B1` (batches `04A`–`04F`, decision revision `11A-P04-D1` rev 2) at verified digest `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1`.

### Rechecked findings ([`agent-review-findings.md`](agent-review-findings.md))

- [`11A-P04-B1-F1`](agent-review-findings.md#11a-p04-b1-f1) — **Fixed / Resolved** (verified in `R2`)
- [`11A-P04-B1-F2`](agent-review-findings.md#11a-p04-b1-f2) — **Fixed / Resolved** (verified in `R2`)
- [`11A-P04-B1-F3`](agent-review-findings.md#11a-p04-b1-f3) — **Fixed / Resolved** (verified in `R3`)
