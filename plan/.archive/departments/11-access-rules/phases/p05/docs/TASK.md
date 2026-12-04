# Phase `11A-P05`: Integration, Documentation, and Final Verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Identity & Scope

- **Phase ID:** `11A-P05` (`plan/11-access-rules/05-integration-and-final-verification.md`, Batches `05A` & `05B`, plus items carried from `p03/docs/HANDOFF.md`)
- **Workflow:** `implement-neon-reviewed-2-4`
- **Roles:** Root Author (A) = Gemini 4 Neon (High) (`6a21cbca-1662-469c-b4a4-8c64e563e096`); Independent Reviewer (B) = Gemini 4 Neon (High) (`b2193af6-0aec-4cc2-b353-6ca09a6b8569`, continued from `11A-P04`)
- **Worktree / branch / base commit:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, base `2e68653fa10596c9ed36bde81dce037d60a0610a` (builds directly on accepted `11A-P04` digest `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1`)
- **Coordination pinned:** `plan/11-access-rules/COORDINATION.md` revision 8 → 9
  - Notice `11A-C001` (r1, targets `p03` and `p05`): request rules in blueprints (`docs/blueprints.md` `requests` field, export, plan, apply, `blueprint_docs_fields_` and `blueprint_plan_roundtrip_carries_request_rules`) — **verified PASS** in `logs/11A-P05-B1-R1-all-targets-complement.txt`.
- **Preserved untracked file (untouched, do NOT commit):** `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`

---

## Batch `05A`: Documentation & Startup Registration

1. **`docs/departments.md`:**
   - Added `## Access rules at a glance` near the top with the README summary table as the single authoritative statement of who reaches what (accurately reflecting live code, including the 2026-12-03 ruling that `channel.call` requests carry the lowest of caller's ceiling, rule level [0 on a public desk without a rule], and asked desk's `run_as` level, while relayed messages between agents stay at level 0).
   - Updated sections below to refer back to `[Access rules at a glance](#access-rules-at-a-glance)` and removed stale pre-p01/p04 restatements (`lead` -> `head` for managers/archive/visibility; company-wide run/binding/delivery lists clarified; "Requests between departments" and agent home already present and verified against live code).
2. **`docs/agent-authoring.md`:**
   - Updated direct-address participation wording for 04F (persons write via request rules; agent direct threads readable only by participants and company owner).
   - Added `### Asking another department` describing `channel.call`, `message.send`, and relays across departments, the request ceiling rule, and the exact refusal codes from code.
3. **`docs/inter_channel_agent_communication.md`:**
   - Updated direct-address rules for 04F (persons write via request rules, no owner bypass on private sub-unit agents; both person and agent direct threads are read only by participants and company owner).
   - Added `### Asking another department: refusal codes and ceiling` covering relay, `message.send`, and `channel.call` refusal codes and ceiling rules.
4. **`docs/workflow-operations.md`:**
   - Updated `## Channel calls` (`**Levels.**`) to state the ceiling of a `channel.call` request beside the other three sources of a run's read ceiling (manual starter, `run_as` person, least-cleared thread person / level 0 with external or no person, and `channel.call` request ceiling).
   - Updated Safe operator actions (Retry/Cancel run control authority), Desk responses (`binding.run_as_cannot_see_desk`), and Agent history inspect authority to match live p04 behavior.
5. **`src/main.rs` (`NO_BACKWARD_COMPATIBILITY_NOTES`):** Verified all six Plan 11 files (`README.md`, `01`..`05`) are registered at `src/main.rs:322-327`.
6. **`plan/11-access-rules/05-integration-and-final-verification.md`:** Updated Completion record table and recorded unavailable local CI-only prerequisites explicitly.

---

## Carried Items from `p03/docs/HANDOFF.md` & Full-Suite Integration Fixes

1. **Notice `11A-C001` (request rules in blueprints):** Verified `docs/blueprints.md` `requests` field, `blueprint_docs_fields_match_the_parser_both_ways`, `blueprint_docs_fields_list_every_omission_kind`, and `blueprint_plan_roundtrip_carries_request_rules` — all PASS (`logs/11A-P05-B1-R1-all-targets-complement.txt`).
2. **Declared proof gap #1 (worker retry after a superseded relay commit end-to-end):** Added `request_competing_worker_retries_after_superseded_relay_commit_and_refuses` (`src/adapters/persistence/workflow/request_relay_tests.rs:493`). Uses `lock_provider_keys` advisory lock so the first delivery worker attempt passes both routing and `validate_targets_on` under an active rule, removes the rule before `COMMIT`, triggers `message_internal_relay_target_guard` → `AppError::Superseded` → delivery marked `retryable` (0 hops, 0 SMTP), then runs the second delivery pass which re-routes under the removed rule and refuses permanently (`dead_letter`, 0 hops, 0 SMTP) — **PASS**.
3. **Declared proof gap #2 (publication recheck through approval end-to-end):** Added `request_relay_system_send_approval_rechecks_removed_rule_at_publication` (`src/adapters/persistence/workflow/request_send_tests.rs:126`). Parks a protected `message.send` to another unit's members-only desk for approval while a rule stands, removes the rule, submits reviewer approval, resumes execution, and confirms `publish_on` → `recheck_routes_on` refuses with `message.rejected` and 0 destinations written — **PASS**.
4. **Unit page in a browser:** Exercised via Playwright Chromium in `scripts/check.sh` (`Browser protocols using native markup` — **34/34 PASS**, including all 8 `department_workspace_*` browser tests walking map, directory, and detail tabs).
5. **Blueprint icon follow-up (from `p03/docs/HANDOFF.md` merge notes):** Outside Plan 11 scope (department `icon` was added on `main` independently); explicitly retained as a follow-up item in `p05/docs/HANDOFF.md`.
6. **Integration bugs caught and fixed by the full-suite gate (`05B`):**
   - **Production fix (`src/adapters/persistence/workflow/channel_reply.rs:413-438`):** `selected_on` checked `binding.run_as_cannot_see_desk` on every `AddressTarget::Desk(id)`, which also matched rooms (`channels.kind = 'room'`), breaking 3 room tests (`room_management_audits_every_change`, `room_membership_competing_add_and_remove_leave_roster_and_grants_agreeing`, `room_binding_actor_is_inherited_and_chosen_only_under_the_run_as_rule`). Scoped strictly to `channels.kind = 'desk'` (matching `bindings.rs:250`).
   - **Sample boundary gate (`scripts/workflow-sample-boundary.py:89-92`):** Allowlisted inert domain value type `crate::entities::access_level::AccessLevel` (added by p03 to `FrozenCallTarget::allowances` in `src/application/workflow/sample/types.rs:44`); both boundary self-tests (6/6) and the boundary gate now PASS.
   - **Clippy lints:** Fixed 2 `clippy::explicit_auto_deref` in `src/adapters/persistence/workflow/schedules.rs:544,577` and 3 `clippy::needless_borrows_for_generic_args` in `src/adapters/persistence/workflow/run_control_authority_tests.rs:264,283,327` → `cargo clippy --locked --all-targets -- -D warnings` now passes with **0 warnings**.
   - **3 pre-04D desk-binding tests updated for `binding.run_as_cannot_see_desk`:**
     - `src/adapters/http/routes/workflows/ui/authoring/bindings_tests.rs:341-347`
     - `src/adapters/persistence/department_lead_desk_tests.rs:673-685`
     - `src/adapters/persistence/workflow/binding_association_tests.rs:340-353`

---

## Batch `05B`: Final Verification & CI Parity (`11A-P05-B1-R1`)

- **Frozen artifact digest:** `93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19` (base `2e68653fa10596c9ed36bde81dce037d60a0610a`; exclusions `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/phases/p05/docs`, `plan/11-access-rules/COORDINATION.md`)
- **Evidence manifest:** `logs/11A-P05-B1-R1.evidence.json`

### Passed gates (from `logs/11A-P05-B1-R1-check-sh.txt`, `logs/11A-P05-B1-R1-all-targets-complement.txt`, `logs/11A-P05-B1-R1-trail.txt`)
- Formatting (`cargo fmt --all -- --check`) & Patch whitespace (`git diff HEAD --check`): **PASS**
- Generated CSS (`assets/app.css` matches sources): **PASS**
- Local-agent plugin tests and guards, Frontend protocols, Deployment script tests, Knowledge artifact preparation tests, Doop runner boundaries & probe protocols, Runner test coverage: **PASS**
- Transport abstraction boundary (real arm64 `rg` 15.0.0): **PASS**
- Workflow sample boundary self-tests (6/6) & gate (after `AccessLevel` allowlist fix): **PASS**
- Integration boundary self-tests & gate, Integration documentation (`check-integration-docs.py`), Workflow evidence validator fixtures: **PASS**
- Fetch locked Rust dependencies, Offline compilation (`cargo check --locked --offline --all-targets`), Clippy (`cargo clippy --locked --all-targets -- -D warnings`, 0 warnings): **PASS**
- Fresh disposable Postgres migrations (`cargo sqlx migrate run`) & SQLx metadata (`SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`): **PASS**
- Integration conformance inventory: **PASS**
- Full database-backed test suite under network isolation:
  - `open_bots` lib: **5,691/5,691 PASS** in `Stack budget` (2048 KiB stock stack); in `Database-backed test suite` 5,690/5,691 passed with 1 contention load timeout (`agent_history_storage_ambiguous_enqueue_aborted_keeps_counter_available_for_recovery`, `resolution_ms=1002`), which passed cleanly on rerun (`logs/11A-P05-B1-R1-all-targets-complement.txt`, 6/6 in 5.32s) and inside `Stack budget`.
  - `tests/source_modules.rs`: **8/8 PASS** under network isolation.
  - `open_bots` bin: **6/6 PASS** under network isolation.
- Ignored browser fixture producers & Browser protocols using native markup (Playwright Chromium): **34/34 PASS** (including all 8 `department_workspace_*` browser tests).
- Budgets: **Stack budget (2048 KiB) PASS**, **Lease budget PASS**, **Blueprint hold budget PASS**.
- Memory service gates (all 5: model preparation, extracted build/suite, backup & restore, standalone journey, OpenBot & memory live integration): **5/5 PASS**.
- `trail build` graph refresh: **PASS** (`trail check` reviewed: all 14 matches are lexical false positives on plan/comment wording).

### Unavailable local prerequisites & pre-existing external failures (explicitly `NOT EXERCISED` — never claimed as passed)
1. **Linux network-isolation supervisor scope (`scripts/tests/network-isolation-scope.py`):** Linux CI only (macOS host).
2. **Docker production image gates (`check_knowledge_image`, `check_memory_image`, `check_attribution_image`):** Docker daemon not running locally.
3. **PostgreSQL query statistics (`check_query_statistics`):** Local PostgreSQL server does not preload `pg_stat_statements` in `shared_preload_libraries`.
4. **Plugin reproducible package (`check_plugin_package`):** Host Node `v26.13.1` vs pinned `v24.21.0`.
5. **Attribution extracted contracts (`check_attribution_service`) & attribution SSO browser (`check_attribution_browser`):** Attribution Rust tests passed, then `check-contracts.sh` failed on missing Python `jsonschema` package; `attribution_sso_browser_real_openbot_password_and_existing_session` failed locally on `independent secure cookies` (outside Plan 11 scope).
6. **Managed Doop service (`scripts/check-doop.py`):** `DOOP_TEST_UI_CHROME` unset locally.
7. **Pre-existing historical evidence mismatch in `Retained workflow evidence`:** Committed `plan/11-access-rules/phases/p02/docs/logs/11A-P02-B1-R1.evidence.json` (`b517cdad`) references `logs/11A-P02-mutation.txt` whose file was overwritten by p02 R2 (`ec70bbc3…` vs `fb47d7d1…`). All three p04 manifests (`R1`, `R2`, `R3`) and this p05 manifest validate cleanly; historical p02 evidence was intentionally left unaltered and flagged for the user.

---

## Acceptance (`11A-P05`)

- Independent Reviewer B (`b2193af6-0aec-4cc2-b353-6ca09a6b8569`, Gemini 4 Neon (High)) returned **PASS** on `11A-P05-B1-R1` at frozen digest `93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19` (0 open findings, 0 optional suggestions; notice `11A-C001` satisfied).
- Root recomputed the snapshot digest and confirmed exact match (`93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19`).
- Phase `11A-P05` is **ACCEPTED in phase** (uncommitted; awaiting explicit user confirmation before committing/pushing or starting Plan 12). Note that locally unavailable CI-only prerequisites (Docker daemon, `pg_stat_statements` preload, Node v24 pin, Python `jsonschema`, `DOOP_TEST_UI_CHROME`, Linux net-ns, attribution SSO cookie fixture) and the pre-existing `b517cdad` p02 R1 evidence hash mismatch remain explicitly documented as `NOT EXERCISED` / open for CI rather than claimed passed.
