# 09R-P06 agent review notes

Reviewer B notes for phase p06 (plan 09 rooms, "integration and final verification"), workflow
`implement-opus-reviewed-2_4`. Findings: `agent-review-findings.md`. Round index: `REVIEW.md`.

## 09R-P06-B1-R1-N1 — batch review of p06 B1 (coordination items C005 2–4, C006 r2, C007 r1)

- **Identity:** 2026-11-28. Reviewer B (substitute): Opus 5.5 (`claude-opus-5-5`), effort high, the agent that
  reviewed p05 B2 R2–R3 and B3; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I
  created these three p06 records and wrote reviewer logs under `logs/`. Phase p06, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d`; base p05 accepted
  `ff5ea581…31c2`; digest `7a97a4268ff6ae0cfc45c240c136a429ef85779e70157fdb91d27ba5ba8b890f` with the TASK
  exclusions, at start and end (a first computation passed the exclusions as one shell word and gave a different
  digest; recomputed with literal arguments). No gate (agreed: no schema, ownership or protocol change). Manifest
  `logs/09R-P06-B1-R1.evidence.json`, sha256 `c9ae519d…d7ca`, validates (PASS 4, FAIL 3 = two counterfactuals and
  the pre-existing clippy errors, NOT EXERCISED 1). Coordination sha256 `d29562bb…ffef`: log at r26, header
  "Revision: 25" (`-S1` item 2); notices 09R-C005 r1 items 2–4, 09R-C006 r2, 09R-C007 r1 read in full.
- **Read:** `plan/09-rooms/06-integration-and-final-verification.md`; TASK "B1 decisions", "B1 implementation", "B1
  mapping", "B1 checks"; the B1 production files and tests named in the request.
- **Executed:** `cargo +1.95.0 test --locked --offline --lib -- room_integration_ room_archive_competing_post_by_the_archiving_owner
  room_transport_a_second_to room_transport_smtp_a_room_and_another room_api_routes_follow room_api_a_repeated_line
  room_transport_a_requesters_email_reply test_quote_stripping_rules` — PASS 9/9 (`logs/b1-r1-reviewer-focused-run.txt`,
  `6f823ac8…39eb`). Load probe of the owner race, 20 runs beside a parallel room-family run: 3 FAIL, both sides
  failed (`logs/b1-r1-reviewer-owner-race-under-load{,-2,-3}.txt`, `14406332…2789`, `09ff059f…7185`, `f872a9b1…06bf`).
  Read the author's logs: focused 1079 passed, both counterfactuals fail at the decisive assertion, branching cycle
  117.6 s alone.
- **Asked points:**
  1. C006 marker vs origin — agreed. Every production `ingest_canonical` caller is product (`routes/ui.rs:1114`,
     `:1288`, `room_api.rs:184`); every other ingest entry sets `is_composed = false` (SMTP, Resend, SendGrid via the
     email adapter `protocols/email/ingress.rs:410`; relays `ingest/relay.rs:115`; the simulator through `ingest`);
     the field is not serialized, so no transport can set it. No other composed path found. Email's strip stays pinned
     by `test_quote_stripping_rules_for_first_in_thread_and_forwarded_emails` (passes); the simulator's is not (`-S1`).
  2. C005.2 accepted, not reordered — the disposition is one the notice offered and the reasoning about `KEY SHARE`
     reads sound, but the competing test is not decisive under load and the protocol can fail both sides:
     `09R-P06-B1-R1-F1`. The archive-timeout-only order is cited, never observed and not recorded.
  3. C005.3 — the per-window lease expiry of an orphaned claim is the right fix for the test; load proof deferred to
     the final gate, as recorded.
  4. C007.1 recorded, not routed — acceptable: the notice offered "record the limit … test it either way"; docs
     state it; the new SMTP/Resend test pins room-first and desk-first; residual risk (a second envelope recipient
     accepted and silently not delivered, for every desk) is recorded for the user.
  5. Drift matrix — covers the facts the SQL reads (owner via `companies.user_id`, membership role through the shared
     `membership_from_db`, roster row vs grant through real roster changes, company removal) and both kinds of
     membership the enum has; the counterfactual fails at "admin, listed false". Identity verification is the
     receiver lookup, not admission, and is outside the rule. Adequate.
  6. C007.2 without tests — each disposition reads true from code: replay returns before ingest
     (`room_api.rs:141-160`); a successor turn's source is an agent message, which `reply_target_on` and the schema arm
     never email; a relay cannot cycle through a room (send opens no turn, `channel.call` denied); SMTP display name
     never read. SendGrid and `begin_part` remain unproved and say so (`-S1` item 1).
- **Coverage:** the B1 delta paths listed in the request. Not re-reviewed: the p01–p05 diff; the branching-cycle test
  beyond its window change; C005 item 4 (deferred to B3).
- **Outcome:** CHANGES REQUIRED (medium) for digest `7a97a426…890f`. Actionable `09R-P06-B1-R1-F1` (medium). Optional
  `09R-P06-B1-R1-S1`.
- **Process feedback:** the author's "passes alone" evidence for a competing test was the gap, as in C005 items 3–4;
  a short repeated run under parallel load is cheap and found it in minutes (candidate in `-F1`).

## 09R-P06-B1-R2-N1 — correction recheck of p06 B1

- **Identity:** 2026-11-28. Reviewer B (substitute): Opus 5.5 (`claude-opus-5-5`), effort high, same agent as
  `09R-P06-B1-R1-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote these
  records and one reviewer log. HEAD `a2884c8d`; R1 digest `7a97a426…890f`; this digest
  `7c64f408e1de0fc3d14e9a9f338b3d50c66fb7f1765a78678a5d675ded709d09` (TASK exclusions) at start and end. Manifest
  `logs/09R-P06-B1-R2.evidence.json`, sha256 `37c6df0e9fa5f33cc6c10d0d329034c312db8201802594c8bedf77472b432da8`,
  validates (PASS 4, FAIL 1 pre-existing clippy, NOT EXERCISED 1). Coordination header "Revision: 26", sha256
  `15f060fe…7617`.
- **Delta check:** only `room_lifecycle_e2e_tests.rs` and `protocols/email/ingress.rs` under `src/`, `migrations/`,
  `scripts/`, `docs/`, `README.md` are newer than the R1 manifest, as claimed; both test-only.
- **Executed:** the renamed race test 15 times beside a parallel `room_budget_ room_lifecycle room_audience_ room_goal_`
  run: 15/15 PASS, two runs with a "both failed" round (`logs/b1-r2-reviewer-owner-race-under-load.txt`,
  `b16081a2…6002`); the load process stopped afterwards. Read the author's 20-run log (outcome line printed after all
  assertions in each).
- **Inspected:** `waiting_on` (cluster-wide `pg_stat_activity`, scoped by `pg_blocking_pids` to the test's own blocker
  and archive backends, 10 s bound); the forced-round ordering; every outcome's whole-state assertions; decision 2's
  corrected text; the S1.3 assertion.
- **Outcome:** **PASS** for digest `7c64f408e1de0fc3d14e9a9f338b3d50c66fb7f1765a78678a5d675ded709d09`.
  `09R-P06-B1-R1-F1` fixed; `-S1` closed (item 1 is a commitment to check in the final record). Coverage: the
  correction delta; the rest of B1 reused from R1 (unchanged files).
- **Process feedback:** ordering on observed waits plus a repeated loaded run made the outcome set explicit and stable;
  no further instruction change beyond the candidate in `-F1`.

## 09R-P06-B2-R1-N1 — batch review of p06 B2 (06A complete journeys, test-only)

- **Identity:** 2026-11-28. Reviewer B (substitute for Fable): Opus 5.5 (`claude-opus-5-5`), effort high, same agent
  as `09R-P06-B1-R2-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote
  these records and two reviewer logs. HEAD `a2884c8d`; base B1 `7c64f408…9d09`; this digest
  `af2a6a1915450588aca41868d2ea4f732d2165acbbce299afb6217f45652e8ea` (TASK exclusions) at start and end. Manifest
  `logs/09R-P06-B2-R1.evidence.json`, sha256 `32466eb0f22197809ce4b4a5c6a4af6635113fe46386a2c9fae8bcf318a33fdd`,
  validates (PASS 3, NOT EXERCISED 1: journey 7 / final gate). Coordination header "Revision: 26", sha256
  `15f060fe…7617`.
- **Requirements read:** `plan/09-rooms/06-integration-and-final-verification.md` 06A journeys 1–7 and its closing
  paragraph; for the clauses' meaning, `02-mentions-and-addressed-messages.md` 02A.3 / 02B.2, `03-…` 03B.3,
  `04-scopes-budgets-and-lifecycle.md` 04A–04C, README principle 4. TASK "B2 plan / implementation / mapping / checks".
- **Delta check:** only `room_journey_e2e_tests.rs` (new), `room_turn_e2e_tests.rs` (module line) and
  `room_integration_e2e_tests.rs` (`verified_person` → `pub(super)`) under `src/`, `migrations/`, `scripts/`, `docs/`,
  `README.md` are newer than the B1-R2 manifest, as claimed; test-only.
- **Executed:** `room_journey_`: 2 passed (`logs/b2-r1-reviewer-journeys.txt`, `48c9a35f…8c92`);
  `room_scopes_ room_resources_ room_ui_refusals_pause_and_the_discussions_panel room_goal_`: 7 passed
  (`logs/b2-r1-reviewer-unmapped.txt`, `43c97761…1760`). Read the author's `room_` family log: 333 passed, 6 ignored
  (all browser-fixture dumps or native-provider acceptance, none mapped). Every mapped name exists (`grep` of `fn` over
  `src/`; 13 domain + 2 email `room_mention_parse_`, 7 `room_origin_`, 5 `room_pause_competing_`, 8
  `room_membership_competing_`, 8 `room_retirement_`, 3 `room_turn_recovery_`, 4 `room_archive_competing_`, 8
  `room_audience_`, 3 `room_goal_` as stated). No counterfactual edits (project files are off-limits); decisiveness
  judged by reading which bug each assertion would catch.
- **Journey 1 (`room_journey_two_people_and_two_agents_share_one_thread`): decisive.** Exact author/role sequence
  (owner, Researcher, Writer, colleague, Writer) over the thread's `thread_messages`; Researcher's structured
  `mentions: ["agent writer"]` (label) rendered as `@writer…` and followed by a Writer turn; the colleague's
  mention-free reply stores addressees exactly `[(Writer, "reply")]`; turns exactly R, W, W completed; Writer's two
  requests carry the findings and the reply; the bystander's scripted model saw 0 calls. It is also the decisive proof
  of "ordinary agent reply provenance starts no extra turn": Writer's first reply responds to Researcher's message
  (`room_reply.rs:276-279`), so a provenance-addresses-author bug would add a Researcher turn and break the exact turn
  list. Weakness: "no direct copies" is checked as the same message ids filed in another channel only (`-S1` item 4).
- **Journey 2 (`room_journey_one_message_mentioning_two_agents_runs_them_in_order`): decisive** for one turn each, in
  mention order, sequential (Writer's request contains Researcher's reply, so Writer ran after it committed), one
  discussion, no copies. Its "provenance opens no extra turn" is not discriminating here (both replies respond to the
  owner's message; a human parent starts no agent turn either way) — covered by journey 1. Competing workers and
  delivery retries compose from `room_turn_competing_workers_admit_each_turn_once` (4 parallel passes, one active per
  thread, head first, 4 runs) and the redelivery/competing-delivery tests (one stored message); acceptable. "Another
  thread runs while this one waits for review": exercised for a human-input (question) wait in
  `room_reply_wait_…` (`room_turn_e2e_tests.rs:741-763`), not a review wait (`-S1` item 3).
- **Journeys 3–6 mapping:** accurate for quoted/email/code mentions, tool-call prose (`room_origin_tool_call_send_…`),
  notice dedupe, the consumed wait (winner admits no turn: refused `room.wait_answered` or queued with no run), the
  pause/removal/retirement/recovery/poison/deadline families, lower-level audience, room-run goal rollup, archive with
  competing enqueue/admission, branching cycle and deadline/allowance successors, the last-allowance race, and every
  provider/native path (`room_budget_model_only_steps…`, `…local_agent_step_is_refused…`, `…channel_call_child…`,
  `…workflow_call_child…`, `…jev_desk_child…`). Gaps: attachment mentions have no test (`-F1`); goal caps on room
  turns have no test and the unit-cap coverage is mis-cited (`-F2`); delegated work in the goal rollup for a room root
  has no test (`-F3`). Unlisted but existing and passing: `room_scopes_`, `room_resources_` (cross-unit work,
  unavailable resources) and the model-prose case in `room_turn_e2e_tests.rs:243` (`-S1` item 1).
- **Journey 7 deferral:** acceptable. B2 changes no production code, and B1's changed interfaces had their own focused
  regressions at B1; the full suite runs every journey-7 family. Condition: B3's record names each journey-7 family
  with its filter and nonzero count, not only the full-suite total (`-S1` item 5).
- **Outcome:** CHANGES REQUIRED (low) for digest `af2a6a19…e8ea`. Actionable `09R-P06-B2-R1-F1`, `-F2`, `-F3` (all low;
  each closes with a focused test or an explicit NOT EXERCISED record with its reason). Optional `09R-P06-B2-R1-S1`.
- **Process feedback:** a clause-to-test mapping table is efficient, but its "decisive assertion" column said
  "(existing)" for journeys 3–6; filling it per clause would have exposed the three gaps at authoring time.

## 09R-P06-B2-R2-N1 — correction recheck of p06 B2

- **Identity:** 2026-11-28. Reviewer B (substitute for Fable): Opus 5.5 (`claude-opus-5-5`), effort high, same agent
  as `09R-P06-B2-R1-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote
  these records and one reviewer log (resumed after a transient API error; no R2 entries existed before this one).
  HEAD `a2884c8d`; R1 digest `af2a6a19…e8ea`; this digest
  `2fa4d9bb09ee5d83dbc622bf3e233d177172ad2651995c190d2ceb04178ff7b1` (TASK exclusions) at start and end. Manifest
  `logs/09R-P06-B2-R2.evidence.json`, sha256 `312bb4d49feda0f2bd0f24d8d65872cb861e21158ec66d7b7bbe99f6cd09ce17`,
  validates (PASS 2, NOT EXERCISED 1: journey 7 / final gate). Coordination header "Revision: 26".
- **Delta check:** only `room_transport_e2e_tests.rs`, `room_journey_e2e_tests.rs` and `room_budget_steps_e2e_tests.rs`
  under `src/`, `migrations/`, `scripts/`, `docs/`, `README.md` are newer than the R1 manifest, as claimed; test-only.
- **Executed:** `room_journey_` plus the three new tests: 5 passed (`logs/b2-r2-reviewer-focused-run.txt`,
  `39c54642…b5c9`). Read the author's `room_` family log: 336 passed, 6 ignored (R1's 333 + 3 new).
- **Inspected:** each new test against the R1 finding's evidence and "Needed" (resolution histories in the findings
  file); the widened `filed_elsewhere` (same-message copies outside the room, or any message in another thread created
  at or after the journey's first message); TASK "Corrections for 09R-P06-B2-R1" names against `src/`; the three
  production inbound adapters call `parse_raw_mime_to_payload`.
- **Observations (no finding):** the goal-cap test's doc says the discussion's allowance is untouched but does not
  assert it; the rollup test does not assert absence of destination text. Neither is a 06A clause the test is cited for.
- **Outcome:** **PASS** for digest `2fa4d9bb09ee5d83dbc622bf3e233d177172ad2651995c190d2ceb04178ff7b1`.
  `09R-P06-B2-R1-F1`, `-F2`, `-F3` fixed; `-S1` closed (item 3 argued, not exercised; item 5 is a B3 commitment).
  Coverage: the correction delta; the rest of B2 reused from R1 (unchanged).
- **Process feedback:** none new.

## 09R-P06-B3-R1-N1 — batch review of p06 B3 (06B final full-suite gate)

- **Identity:** 2026-11-28. Reviewer B (substitute for Fable): Opus 5.5 (`claude-opus-5-5`), effort high, same agent
  as `09R-P06-B2-R2-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote
  these records and one reviewer log. HEAD `a2884c8d`; base B2-R2 `2fa4d9bb…f7b1`; this digest
  `9f656e95f494017d7f69ca2c80aaa103a4a4d07c3928106d65b89c8453efff62` (TASK exclusions) at start and end. Manifest
  `logs/09R-P06-B3-R1.evidence.json`, sha256 `db9ce4a2dfb122bc0216e5cc1faa13e97bedf200d7d729f1b2338dee069b865c`,
  validates (PASS 4, FAIL 5, NOT EXERCISED 1 — FAIL entries are honest gate results, not claimed passes).
  Coordination header "Revision: 26".
- **Requirements read:** 06B items 1–5 and the filled Completion record; AGENTS.md (full-suite gate, raised-limit rule,
  unavailable checks reported); COORDINATION 09R-C005 r1 item 4.
- **Executed (final code):** `cargo +1.95.0 fmt --check` PASS; `git diff --check` PASS; `cargo +1.95.0 clippy --offline
  --locked --all-targets -- -D warnings`: exactly 10 errors (9 `redundant field names`, 1 boolean simplification in
  `http/attribution/mod.rs`), all in 9 files `git status` shows untouched by plan 09 (`logs/b3-r1-reviewer-clippy.txt`,
  `45888319…abef`); `python3 scripts/check-integration-docs.py` PASS; each of the 7 plan-09 paths occurs exactly once
  in `src/main.rs`.
- **Inspected:** `scripts/check.sh` (DATABASE_URL is maintenance access; migrations/tests use a fresh
  `openbot_check_<suffix>` dropped on exit, so no shared database was reset; SQLx gate is `prepare --check` and passed;
  B3 made no SQL change); plan 09's gate/bound diff (`ci.yml`, `check.sh`, `check-support.sh` only add the room
  composer protocol and its fixture producer; no stack/lease/timeout bound raised); the check.sh failure dump of the
  room-history test; the three pre-plan-09 logs cited for C005 item 4; the doop failure; the SSO stage; the composer
  script and browser protocol.
- **Dispositions:**
  - Doop `…reaches_ready_before_model_io`: pre-existing — confirmed (HEAD `PREPARED_AGENT_VERSION = 9`, test unchanged
    since `a2884c8d`, asserts 7).
  - C005 item 4 (`cloudroom_e2e_cut_points_…`): pre-existing load timeout — supported. All three cited logs are
    committed before plan 09 and fail at the same wait (`local_agent_e2e_tests.rs:282`, `Elapsed`). The coordination
    item asked to isolate the cause or fix the waits; neither was done, which the completion record should say
    (`-F1`). Note that `room_` matches `cloudroom_` (`-S1` item 4).
  - Room-history `token_limit`: honestly recorded as unresolved in TASK, but not in the completion record (`-F1`),
    and the failure dump cannot explain it (`-F2`). The dump confirms turn 7 `cancelled` `room.token_limit` with its
    run failed and rounds ~8 s apart (heavy load).
  - Attribution SSO: "not plan 09" is inference, but reasonable — plan 09's diff touches no session, cookie, login or
    attribution file; the failing stage asserts cookie separation between two `127.0.0.1` origins. Recorded as cause
    unconfirmed; acceptable (`-S1` item 2 for turning it into evidence).
  - `knowledge-browser.mjs` hang: flagged per the user's instruction; supported (hung with both the stale and the
    rebuilt stylesheet, passes alone 6/6 and in the last 14-file run; plan 09's knowledge edits are message-release
    SQL, not the page). `-S1` item 3.
  - Unavailable gates (Docker images, `pg_stat_statements` preload, Doop Chrome, pinned Node, `jsonschema`) are
    NOT EXERCISED, never claimed. The `rg`-missing and Python 3.9 gates were rerun with the tool present and passed.
- **Composer fix:** correct by reading. `cancelLookup` resets `loading`/`activateFirst` and bumps `seq`; `loadMore`
  applies `moveInto` only for its own `seq` and resets state only when the lookup is still its own (a newer lookup has
  already reset it); failure resets both when current; `activateFirst` can only attach to the current lookup's load,
  since every cancel clears `loading`. No activation is carried across lookups. Testing is not deterministic (`-F3`).
  One within-lookup nit (`-S1` item 1).
- **DB suite after the composer fix:** no further full run needed. The change is inside `ROOM_COMPOSER_SCRIPT`
  (used only at `mailbox.rs:895`), no CSP hash or test pins its text, and no Rust test executes it; compile is covered
  by my clippy run on final code, rendering by the 5 page tests, behaviour by the 14-file browser set (20/20) on fresh
  fixtures. The completion record should say the DB-suite figure is from the code before that fix (`-F1`).
- **Omitted gates:** none found. 06B.5's `trail check` is owed before publication (none authorized yet).
- **Outcome:** CHANGES REQUIRED (medium) for digest `9f656e95…ff62`. Actionable `09R-P06-B3-R1-F1` (medium),
  `-F2` (low), `-F3` (low). Optional `-S1`.
- **Process feedback:** TASK's gate table is a good, honest record; the summary table written from it lost the open
  items. When a completion record is filled, carry every "unresolved", "flagged" and "not exercised" line into it.

## 09R-P06-B3-R2-N1 — correction recheck of p06 B3

- **Identity:** 2026-11-28. Reviewer B (substitute for Fable): Opus 5.5 (`claude-opus-5-5`), effort high, same agent
  as `09R-P06-B3-R1-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote
  these records and one reviewer log (browser fixtures dumped into my scratchpad only). HEAD `a2884c8d`; R1 digest
  `9f656e95…ff62`; this digest `356f6c9ba75723dc2395ca8f7683d570a564392b8cceb7b50807b6cb349c46b3` (TASK exclusions) at
  start and end. Manifest `logs/09R-P06-B3-R2.evidence.json`, sha256
  `33f35f6a12978d80f07c7ee68d38f68354177f830f57edb892168bb274fa0ccb`, validates (PASS 5, FAIL 1 = the expected
  pre-fix counterfactual). Coordination header "Revision: 26".
- **Delta check:** only `06-integration-and-final-verification.md`, `scripts/tests/room-composer-browser.mjs`,
  `pages/room_composer.rs` and `message_ingress_tests.rs` (outside the exclusions) are newer than the R1 manifest, as
  claimed.
- **Executed:** `EXPLAIN` of the new `model_usage_calls` diagnostics aggregate on a migrated database (plans; read-only);
  `dump_room_browser_fixtures` into my scratchpad, then `room-composer-browser.mjs` 5 times: 5/5 PASS
  (`logs/b3-r2-reviewer-composer-runs.txt`, `d28a1402…0bde`). Read the author's pre-fix failure (fails at the kept
  ArrowDown, `:308`) and the 14-file run (20/20). The author's composer log holds one run, not the three the table
  says; my five runs cover that.
- **Inspected:** the completion record against R1-F1's five points; the diagnostics query against the
  `model_usage_calls` columns; the hold/release stub and the three cases; `move()`'s backward-move reset.
- **Outcome:** **PASS** for digest `356f6c9ba75723dc2395ca8f7683d570a564392b8cceb7b50807b6cb349c46b3`.
  `09R-P06-B3-R1-F1`, `-F2` (gap carried forward), `-F3` fixed; `-S1` closed (item 1 taken). No new findings.
  Remaining, recorded: the room-history flake (open gap), the failed-page-load reset path untested in the browser, the
  attribution SSO cause unconfirmed, the knowledge-browser hang for a separate session.
- **Process feedback:** none new.
