# Persistent Review Notes — `12R-P01`

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## `12R-P01-D1-R1-N1` — Architecture Gate `12R-P01-D1` (Revision 1), 2026-12-04

### Identity
- **Review-round ID:** `12R-P01-D1-R1-N1` (round `12R-P01-D1-R1`)
- **Date:** 2026-12-04
- **Workflow:** `implement-neon-reviewed-2-4`
- **Records:** [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
- **Batch & stage:** `12R-P01-B1` · pre-implementation architecture gate (`12R-P01-D1` Revision 1)
- **Reviewer model/effort:** Gemini 4 Neon (High) (`reviewer` subagent, `Model: "inherit"`)
- **Phase ID:** `12R-P01`
- **Worktree / branch:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Review-base commit / HEAD:** `b3904941333931387ee417a71efbdf59169188be` / `b3904941333931387ee417a71efbdf59169188be`
- **Artifact digest:** `83d5cb348c2072a8be0246b3c1c12a7bc14561aff8b0a16b8aef55daef7d8312` (exclusions: `plan/12-relay-levels/COORDINATION.md`, `plan/12-relay-levels/phases/p01/docs`, `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`; verified before review and re-verified before return)
- **Gated decision ID / revision:** `12R-P01-D1` Revision 1 (verbatim snapshot retained at [logs/12R-P01-D1-r1-decision-as-reviewed.md](logs/12R-P01-D1-r1-decision-as-reviewed.md), sha256 `597ac71161f9fd0ae33363bfd2cf03a122979abeada9f3732e60bf370f7a4d64`)
- **Plan coordination:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/12-relay-levels/COORDINATION.md`, revision 1, applicable notices: none (freshness checked 2026-12-04).

### Coverage and evidence
- **Original requirements examined:**
  - `plan/12-relay-levels/README.md`
  - `plan/12-relay-levels/01-carried-level.md`
  - `plan/11-access-rules/phases/p03/docs/agent-review-findings.md` (`11A-P03-D1-R2-S1` carried notes for Plan 12, lines 331–334)
  - Applicable rules: `AGENTS.md`, `src/AGENTS.md`, `src/adapters/persistence/AGENTS.md`
- **Live schema & code inspected:**
  - `migrations/20260817000000_init_schema.sql`: `messages` (L4191–4219), `task_attempts` / `workflow_attempt_knowledge_refusal` (L4550–4580), `thread_principals` (L4667–4677), `workflow_admissions` (L5204–5210), `channel_reply_decisions` (L13455–13490), `request_allowance` (L16447–16484), `principal_direct_can_participate` (L17552–17589), `workflow_escalation_run_source_valid` (L18613–18671), `message_internal_relays`, `relay_desk_can_participate`, `run_asking_unit`, `internal_relay_source`, `guard_message_internal_relay`, `check_message_internal_relay_target` (L20031–20220).
  - Send/release & refusal propagation: `knowledge_message.sql`, `knowledge_release.rs`, `message.rs`, `message_writer.rs`, `message_publish.rs`, `application/workflow/message.rs`, `message_planner.rs`, `actions.rs`, `action_dispatch.rs`, `channel_questions.rs`, `channel_reply_completion.rs`, `channel_reply_proposals.rs`, `channel_reply_publish_authority.rs`, `channel_reply_refusal.rs`, `channel_reply_resume.rs`, `pending_recovery.rs`, `recovery.rs`, `attention.rs`, `local_agents/continuation.rs`, `application/workflow/actions/failure.rs`, `adapters/workflow_agent/mod.rs`, `adapters/harness/rig/workflow.rs`, `domain/workflow/outcome.rs`, `application/app_error.rs`, `adapters/http/app_error_impl.rs`, `infra/workflow.rs`, `adapters/persistence/mod.rs`.
  - Relay commit, routing & stamping: `adapters/persistence/thread/{relay.rs,inbound.rs,inbound_target.rs,message.rs}`, `application/use_cases/thread/ingest/{mod.rs,relay.rs,routing.rs}`, `adapters/protocols/email/egress.rs`, `application/transport/ports.rs` (all 3 `InboundMessageCommitter` impls located).
  - Asked run, history & memory: `knowledge.rs`, `admission_source.rs`, `admission_binding.rs`, `admission_write.rs`, `application/workflow/message_admission.rs`, `agent_history/{frozen.rs,selection.rs,recall.rs}`, `memory_steps.rs`, `memory_tool_checkpoint.rs`, `memory/deliveries.rs`.
  - Existing test suites & docs checked for contract alignment: `knowledge_message_tests.rs`, `knowledge_reply_tests.rs`, `message_test_support.rs`, `relay_identity_tests.rs`, `request_relay_tests.rs`, `request_send_tests.rs`, `request_level_tests.rs`, `docs/inter_channel_agent_communication.md`.
- **Assumptions challenged:**
  - Verified whether removing the synthetic `kind = NULL` row on `'thread'` in `knowledge_message.sql` is safe for direct-agent inbox threads (`channel_id IS NULL, principal_id IS NOT NULL`) — **contradicted** (`12R-P01-D1-R1-F1`).
  - Verified whether adding `StepFailure::from_request_above_level` and `ReplyPublicationFailure::RequestAboveLevel` preserves non-recoverable run failure and code identity across `fails_run()`, `PendingFailure`, `channel_reply_refusal`, `classify_final_refusal_on`, `attention.rs`, and HTTP status mapping — **contradicted** (`12R-P01-D1-R1-F2`).
  - Verified whether `workflow_admissions.source_key` can be safely cast to `jsonb` in SQL and whether `agent_request_ceiling_on`'s parent climb handles `workflow_channel_calls` boundaries and non-thread associations — **contradicted** (`12R-P01-D1-R1-F3`).
  - Verified per-leg allowance storage on `message_internal_relays` (`11A-P03-D1-R2-S1` note 1), exact `app_domain` matching (`11A-P03-D1-R2-S1` note 2), lock ordering, deferred trigger supersession/retry path (no SMTP fallthrough), and `content_exact` propagation — **confirmed sound**.
- **Checks run / inspection vs execution:**
  - Read-only architecture gate: `snapshot.sh` executed twice (start and pre-return); no build/database tests executed (not applicable at pre-implementation gate). All code and SQL claims verified by direct inspection of live files.

### Outcome
- **Verdict:** **CHANGES REQUIRED** for `12R-P01-D1` Revision 1.
- **Actionable defects:** `12R-P01-D1-R1-F1` (high), `12R-P01-D1-R1-F2` (medium), `12R-P01-D1-R1-F3` (medium).
- **Optional suggestions:** `12R-P01-D1-R1-S1` (low).
- **Unresolved questions:** None; all three defects have clear fixes grounded in live code conventions.

### Process and instruction feedback
- **Gate appropriateness:** Well-scoped and clearly necessary; holding the pre-implementation gate caught a high-severity fail-open security bug in `knowledge_message.sql` (`F1`), a recovery/code-collapse gap (`F2`), and an unsafe SQL JSON cast (`F3`) before any code or migration edits were written.
- **Candidate instruction:** Scoped to `src/adapters/persistence/AGENTS.md` (from `12R-P01-D1-R1-F1`): when editing queries joining `thread_messages` or `thread_principals` (which use dual-nullable `(channel_id, principal_id/target_principal_id)` keys), verify both columns use `IS NOT DISTINCT FROM` rather than `=`, especially whenever a fail-closed `LEFT JOIN` fallback is removed.

---

## `12R-P01-D1-R2-N1` — Architecture Gate Recheck `12R-P01-D1` (Revision 2), 2026-12-04

### Identity
- **Review-round ID:** `12R-P01-D1-R2-N1` (round `12R-P01-D1-R2`)
- **Date:** 2026-12-04
- **Workflow:** `implement-neon-reviewed-2-4`
- **Records:** [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
- **Batch & stage:** `12R-P01-B1` · pre-implementation architecture gate recheck (`12R-P01-D1` Revision 2)
- **Reviewer model/effort:** Gemini 4 Neon (High) (`reviewer` subagent, `Model: "inherit"`)
- **Phase ID:** `12R-P01`
- **Worktree / branch:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Review-base commit / HEAD:** `b3904941333931387ee417a71efbdf59169188be` / `b3904941333931387ee417a71efbdf59169188be`
- **Artifact digest:** `83d5cb348c2072a8be0246b3c1c12a7bc14561aff8b0a16b8aef55daef7d8312` (exclusions: `plan/12-relay-levels/COORDINATION.md`, `plan/12-relay-levels/phases/p01/docs`, `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`; verified before recheck and re-verified before return)
- **Gated decision ID / revision:** `12R-P01-D1` Revision 2 (verbatim snapshot retained at [logs/12R-P01-D1-r2-decision-as-reviewed.md](logs/12R-P01-D1-r2-decision-as-reviewed.md), sha256 `5914194d4d84cffae81faad8576c7aeee72ddf9bc585d7e3c6e21a8ab3f9c8a8`)
- **Plan coordination:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/12-relay-levels/COORDINATION.md`, revision 1, applicable notices: none (freshness re-verified 2026-12-04).

### Coverage and evidence
- **Recheck delta examined:** Full diff of `12R-P01-D1` Revision 2 (`TASK.md:66-423`) against Revision 1 (`logs/12R-P01-D1-r1-decision-as-reviewed.md`) and R1 findings `12R-P01-D1-R1-F1`, `F2`, `F3`, and `S1`. Reused unchanged R1 verification of D1.1 (columns, checks, `internal_relay_source`, `guard_message_internal_relay`, `check_message_internal_relay_target`, refusal-code SQL constraints), D1.3 (relay authentication, routing/commit allowance check, `MessageStampSource::Relay`, `prove_internal_relay`), and D1.5 (lock ordering & race windows).
- **Finding-by-finding verification:**
  - `12R-P01-D1-R1-F1` -> **Fixed** (`TASK.md:168-207,420`): `run`/`source`/`receivers` carry `principal_id`/`target_principal_id` and `knowledge_ceiling`, filter `source` on `run.principal_id`, join `thread_principals` with `IS NOT DISTINCT FROM` on both `channel_id` and `target_principal_id` (matching `knowledge.rs:77-78`), and plan direct-agent thread coverage in `relay_level_send_`.
  - `12R-P01-D1-R1-F2` -> **Fixed** (`TASK.md:224-252,420`): `StepFailure::fails_run()` includes `REQUEST_ABOVE_LEVEL`, `AppError::knowledge_code()` returns `Some(REQUEST_ABOVE_LEVEL)`, `http/app_error_impl.rs` maps to `StatusCode::FORBIDDEN` (403), `PendingFailure::RequestAboveLevel` and typed `ReleaseRefusal` preserve `request.above_level` through `channel_reply_refusal`, `recovery::classify_final_refusal_on`, `ReplyPublicationFailure`, and `attention.rs:243`.
  - `12R-P01-D1-R1-F3` -> **Fixed** (`TASK.md:334-361`): `admission_levels_on` explicitly fails closed to `AccessLevel::PUBLIC` on non-thread associations; `agent_request_ceiling_on` uses a bounded recursive CTE (depth 64) stopping at `workflow_channel_calls` boundaries (returning `run`'s own `knowledge_ceiling`), parses `root_source_key` in Rust with fallible `admission_binding::SourceKey::message`, and checks `message_internal_relays (sender_principal_id IS NOT NULL)`.
  - `12R-P01-D1-R1-S1` -> **Adopted** (`TASK.md:91-92,151-174,403-423`): `num_nonnulls` guard in `relay_target_allowance`, single `$6 = sender_principal_id` bind deriving `agent_id` in SQL, `identity.transport = 'email'` filter on `sender_identity`, Contract Impact Table, and Criterion-to-Assertion Mapping Table.
- **Checks run / inspection vs execution:**
  - Read-only architecture gate recheck: `snapshot.sh` executed twice (start and pre-return). All verification is by inspection of `TASK.md` Revision 2 against live code/SQL inspected in R1; execution of planned tests belongs to Batch `12R-P01-B1`.

### Outcome
- **Verdict:** **PASS** for decision revision `12R-P01-D1` Revision 2 (sha256 `5914194d4d84cffae81faad8576c7aeee72ddf9bc585d7e3c6e21a8ab3f9c8a8`) at artifact digest `83d5cb348c2072a8be0246b3c1c12a7bc14561aff8b0a16b8aef55daef7d8312`.
- **Open actionable defects:** None. All R1 findings (`F1`, `F2`, `F3`) fixed; optional suggestion `S1` adopted.
- **Note for implementation (`12R-P01-B1`):** This architecture-gate pass accepts the design and verification plan, not execution of the promised tests; ensure `agent_request_ceiling_on`'s `run_ceiling` reads the starting `run`'s own `knowledge_ceiling` (not the root ancestor's).

### Process and instruction feedback
- Single focused recheck round closed all three actionable findings cleanly without scope drift. No additional instruction change supported beyond the R1 candidate.

---

## `12R-P01-B1-R1-N1` — Batch Implementation Review `12R-P01-B1-R1`, 2026-12-04

### Identity
- **Review-round ID:** `12R-P01-B1-R1-N1` (round `12R-P01-B1-R1`)
- **Date:** 2026-12-04
- **Workflow:** `implement-neon-reviewed-2-4`
- **Records:** [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
- **Batch & stage:** `12R-P01-B1` · batch implementation review (`01A`–`01D`)
- **Reviewer model/effort:** Gemini 4 Neon (High) (`reviewer` subagent, `Model: "inherit"`)
- **Phase ID:** `12R-P01`
- **Worktree / branch:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Review-base commit / HEAD:** `b3904941333931387ee417a71efbdf59169188be` / `b3904941333931387ee417a71efbdf59169188be`
- **Artifact digest:** `b97e667f799f96e71f04770e85d9782238e94a3f01a4c59f111ce055bb8da6f5` (exclusions: `plan/12-relay-levels/COORDINATION.md`, `plan/12-relay-levels/phases/p01/docs`, `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`; verified before review and re-verified before return)
- **Gated decision ID / revision:** `12R-P01-D1` Revision 2 ([logs/12R-P01-D1-r2-decision-as-reviewed.md](logs/12R-P01-D1-r2-decision-as-reviewed.md), sha256 `5914194d4d84cffae81faad8576c7aeee72ddf9bc585d7e3c6e21a8ab3f9c8a8`)
- **Evidence manifest:** [logs/12R-P01-B1-R1.evidence.json](logs/12R-P01-B1-R1.evidence.json) (validated by `check-evidence.py --expect-artifact b97e667f…`: `PASS: 3, FAIL: 0, NOT EXERCISED: 0`)
- **Plan coordination:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/12-relay-levels/COORDINATION.md`, revision 1, applicable notices: none (freshness re-verified 2026-12-04).

### Coverage and evidence
- **Implementation diff inspected thoroughly across all 71 modified files + 1 new test file:**
  - SQL migration (`migrations/20260817000000_init_schema.sql`): `message_internal_relays` (+4 cols, 5 CHECKs), `public.relay_target_allowance(...)`, 5-col `public.internal_relay_source(...)`, `guard_message_internal_relay()`, `check_message_internal_relay_target()`, `task_attempts` (`workflow_attempt_knowledge_refusal`), `channel_reply_decisions.diagnostic_code`, `workflow_escalation_run_source_valid`. All match `12R-P01-D1` r2 exactly.
  - Send/release (`knowledge_message.sql`, `knowledge_release.rs`, `message.rs`): exact `$1..$6` single-bind sender derivation, `IS NOT DISTINCT FROM` on `channel_id` + `target_principal_id`, `identity.transport = 'email'`, strict `app_domain` matching, `'relay_thread'` row filtering, `audience_min` vs `relay_min` refusal separation.
  - Refusal propagation & recovery: `domain/workflow/{mod,outcome}.rs` (`REQUEST_ABOVE_LEVEL`, `StepFailure::from_request_above_level`, `StepFailure::fails_run()`), `application/app_error.rs` (`knowledge_code()`), `http/app_error_impl.rs` (403 `FORBIDDEN`), `attention.rs`, `pending_recovery.rs`, `channel_reply_refusal.rs` (typed `ReleaseRefusal`), `recovery.rs` (`classify_final_refusal_on`, `close_attempt`), `channel_reply/{publication,publisher}.rs`, `channel_reply_{publish_authority,resume}.rs`, `actions/failure.rs`, `rig/workflow.rs`, `workflow_agent/mod.rs`, `action_dispatch.rs`, `channel_questions.rs`, `local_agents/*`, `inbound_event_worker.rs`, `agent_publication/commands.rs`, `message_admission.rs`.
  - `app_domain` plumbing: verified across every production workflow caller (`actions.rs`, `action_dispatch.rs`, `message_publish.rs`, `delivery/queue.rs` -> `message_receipts.rs` -> `channel_reply_delivery.rs` + `channel_questions.rs`, `channel_reply_publish.rs`, `channel_reply_resume.rs`, `batch.rs`, `completion.rs`, `decisions.rs`, `waits.rs` -> `wait_commit.rs` -> `child_waits.rs`); confirmed `recovery.rs:331` (`RunState::Failed | Running`) and `local_agents/*` (`resource_kind != "messaging"`) never reach `knowledge_message.sql`.
  - Relay carry & stamp: `application/transport/ports.rs`, `application/use_cases/thread/ingest/relay.rs`, `adapters/persistence/thread/{relay,inbound,inbound_target,message}.rs`, plus both test-double `InboundMessageCommitter` impls (`test_support.rs`, `inbound_event_worker_tests.rs`).
  - Asked run, history & memory: `knowledge.rs` (`admission_levels_on`, `thread_destination_level_on`, `agent_request_ceiling_on` with depth-64 CTE stopping at `workflow_channel_calls` + starting-run `knowledge_ceiling` + Rust `SourceKey::message`), `agent_history/frozen.rs::audience_on`.
  - Docs (`docs/{inter_channel_agent_communication,custom_tools,agent-builder-context,departments}.md`): checked accurate and consistent with implementation.
  - Tests (`src/adapters/persistence/workflow/relay_level_tests.rs` lines 1–1895, `request_relay_tests.rs`, mechanical updates to existing workflow tests): inspected every test function and assertion line-by-line against `01-carried-level.md` and `TASK.md` D1.6.
- **Checks executed vs inspected:**
  - Executed by reviewer: `snapshot.sh` (twice: start and pre-return), `check-evidence.py` (passed: 3/3 PASS), `cargo test --locked --offline --test source_modules` (passed: 8/8, confirming `relay_level_tests.rs` is properly wired with zero disconnected modules).
  - Inspected from retained logs: `12R-P01-B1-relay-level-list.txt` (9 tests listed), `12R-P01-B1-relay-level.txt` (9/9 passed), `12R-P01-B1-regressions.txt` + `12R-P01-B1-channel-reply-pub.txt` (136/136 passed across 9 affected families), `12R-P01-B1-{fmt,diff-check,check,clippy,sqlx-prepare}.txt` (all clean).
- **Gaps identified:**
  - Production code, SQL, and documentation have **zero defects**.
  - One verification-contract gap (`12R-P01-B1-R1-F1`): `relay_level_competing_` does not yet assert the commit-first order ("carries the old allowance") or the lowered-but-still-permitted race outcome ("commits with the lower allowance when still >= content_level") promised in `01-carried-level.md:65` and `TASK.md:423`, and `relay_level_send_` does not yet test a mixed `[channel, user]` multi-destination `message.send` in both tie-breaking directions (`01-carried-level.md:57`).

### Outcome
- **Verdict:** **CHANGES REQUIRED** for `12R-P01-B1-R1` (test-only verification delta; zero production-code defects).
- **Actionable defects:** `12R-P01-B1-R1-F1` (low · verification).
- **Optional suggestions:** `12R-P01-B1-R1-S1` (low · maintainability / `p02` end-to-end handoff).

### Process and instruction feedback
- **Batch size & gate value:** Having passed `12R-P01-D1` r2 up front paid off dramatically: the entire 71-file production implementation landed with zero SQL, authorization, concurrency, or recovery defects. The single finding is a small test-coverage gap against two explicitly promised competing-claimant / mixed-destination assertions. No new instruction change supported.


---

## `12R-P01-B1-R2-N1` — Focused Batch Recheck `12R-P01-B1-R2` (**PASS**)

- **Metadata:** 2026-12-04 · reviewer: Gemini 4 Neon (High) · phase `12R-P01` · worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1` · branch `plan08_ph1` · base/HEAD `b3904941333931387ee417a71efbdf59169188be` · digest `0f8607192b0102e840bc6a38368f6c8339c8e6fccb8332ff4ed7d6db8ef63651` (exclusions: `plan/12-relay-levels/COORDINATION.md`, `plan/12-relay-levels/phases/p01/docs`, `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`) · stage: batch recheck (`12R-P01-B1-R2`) · coordination: `COORDINATION.md` r1 (notices: none).
- **Verdict:** **PASS** — `12R-P01-B1-R1-F1` is fixed, `12R-P01-B1-R1-S1` file split is adopted, 0 open actionable defects remain, and `12R-P01` (`01A`–`01D`) satisfies `plan/12-relay-levels/01-carried-level.md` and passed gate `12R-P01-D1` r2.
- **Scope & delta verification (reuse of R1 production-code review):**
  - Confirmed via snapshot file list (73 files vs 71 in R1; only `relay_level_carry_tests.rs` and `relay_level_competing_tests.rs` added) and filesystem mtimes (`relay_level_tests.rs`, `relay_level_carry_tests.rs`, `relay_level_competing_tests.rs` touched at `07:59:41`–`07:59:59`; all other 70 files untouched since `07:40:04` before R1) that **zero production-code, SQL, or documentation files changed since R1**. All R1 production-code, SQL, and documentation checks (`12R-P01-B1-R1-N1`) carry forward unchanged.
  - Confirmed all 9 original `R1` `relay_level_` tests were preserved intact across the split (`relay_level_tests.rs` 990 lines, `relay_level_carry_tests.rs` 818 lines, `relay_level_competing_tests.rs` 534 lines — all `< 1,000` lines).
- **Resolution review (`12R-P01-B1-R1-F1` and `12R-P01-B1-R1-S1`):**
  - `relay_level_send_mixed_relay_and_user_destinations_report_strictest_limit_code` (`src/adapters/persistence/workflow/relay_level_tests.rs:851-985`): exercises real `knowledge_release::evaluate_on` on a single multi-destination `message.send` (`[channel, user]`) across all four outcomes: `user = 1 < desk = 4` (`KnowledgeRelease(3, 1)`), `desk = 2 < user = 5` (`RequestAboveLevel(3, 2)`), tie `desk = 2 == user = 2` (`KnowledgeRelease(3, 2)`), and pass `desk = 4, user = 5` (`Ok`, `destination = 4`).
  - `relay_level_competing_commit_first_keeps_committed_allowance_after_later_rule_drop` (`src/adapters/persistence/workflow/relay_level_competing_tests.rs:243-328`): commits level-4 relay under rule `5`, then drops rule `5 -> 3`; asserts committed `message_internal_relays.allowance == Some(5)` and real inbound claim admission of `asked_run` at `(knowledge_ceiling = 5, content_level = 4)`.
  - `relay_level_competing_rule_lowered_still_above_content_retries_with_live_allowance` (`src/adapters/persistence/workflow/relay_level_competing_tests.rs:335-534`): pauses real delivery worker at `lock_provider_keys` via `pg_advisory_xact_lock`, drops rule `5 -> 4` (still `>= content_level = 3`), verifies commit records live `allowance = Some(4)` (never stale `5`) and admits `asked_run` at `(4, 3)`, and separately proves the deferred `message_internal_relay_target_guard` rejects committing stale `allowance = 4` after a `4 -> 3` drop even when `content_level == 3` (`AppError::Superseded`).
- **Evidence & independent verification:**
  - `check-evidence.py` validated `logs/12R-P01-B1-R2.evidence.json` against `--expect-artifact 0f8607192b0102e840bc6a38368f6c8339c8e6fccb8332ff4ed7d6db8ef63651`: `{"FAIL": 0, "NOT EXERCISED": 0, "PASS": 3}`.
  - Retained R2 logs inspected: `12R-P01-B1-R2-relay-level-list.txt` (12 tests), `12R-P01-B1-R2-relay-level.txt` (12/12 PASS in 14.51s), `12R-P01-B1-R2-check.txt` (PASS), `12R-P01-B1-R2-clippy.txt` (PASS, `-D warnings`), `12R-P01-B1-R2-source-modules.txt` (8/8 PASS), plus unchanged R1 logs (`12R-P01-B1-regressions.txt`, `12R-P01-B1-channel-reply-pub.txt`, `12R-P01-B1-sqlx-prepare.txt`).
  - Reviewer independently executed `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked --offline --test source_modules`: **8/8 PASS**, confirming all split test files are properly wired into Cargo targets.
- **Findings logged:** `12R-P01-B1-R1-F1` marked **Fixed**; `12R-P01-B1-R1-S1` marked **Adopted (split) / Retained (`p02` handoff)**. 0 new findings.
- **Workflow reflection:** Clean, minimal test-only recheck turnaround; reusing unaffected R1 production-code review after proving zero non-test file modifications kept verification fast and rigorous. No new instruction change supported.
