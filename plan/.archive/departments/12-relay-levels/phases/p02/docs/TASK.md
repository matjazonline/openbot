# 12R-P02 — Integration and Final Verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** `12R-P02` (`plan/12-relay-levels/02-integration-and-final-verification.md`), workflow `implement-neon-reviewed-2-4`,
  records `plan/12-relay-levels/phases/p02/docs/`.
- **Roles.** Root = A (Author): Gemini 4 Neon (High). B (Independent Reviewer): Gemini 4 Neon (High) subagent (`c542b16d-41e2-4359-9be2-98dbc6bfef2b`).
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, base commit `b3904941333931387ee417a71efbdf59169188be`
  (building directly on accepted `12R-P01`, digest `0f8607192b0102e840bc6a38368f6c8339c8e6fccb8332ff4ed7d6db8ef63651`).
- **Coordination.** `plan/12-relay-levels/COORDINATION.md` r2.
- **No architecture gate needed:** `12R-P02` adds integration tests and runs the final full-suite verification gate; no new
  schema, security protocol, or persistence invariants are introduced.

## Scope & Criterion-to-Assertion Mapping

All integration tests live in a focused new test file `src/adapters/persistence/workflow/relay_level_integration_tests.rs`
(wired from `relay_level_tests.rs` as `#[path = "relay_level_integration_tests.rs"] mod integration;`, keeping every file
under 1,000 lines, verified by `source_modules`):

| Plan Criterion (`02-integration-and-final-verification.md`) | Integration Test | Concrete Assertions |
| --- | --- | --- |
| **Check 1:** Every reader of a message's level on both sides of the hop agrees: release, relay row, stamp, admission ceiling, history audience, memory ceiling, the asked desk's readers. | `relay_level_integration_every_level_reader_agrees_across_a_relayed_hop` | Real Sales -> Finance desk hop (`sender_ceiling = 5`, `rule = 4`, `content_level = 3`, `exact = true`): asserts release evaluation returns `(content = 3, destination = 4)`, delivery commits via `InternalMailRelay` (zero SMTP), `message_internal_relays` records `(content_level = 3, content_exact = true, sender_ceiling = 5, allowance = 4)`, inbound `messages` stamps `(access_level = 3, content_exact = true)`, asked run admits with `(knowledge_ceiling = 4, content_level = 3, content_exact = true)`, `agent_history::audience_on` permits level 3 and refuses level 5, `knowledge::destination_level_on` (memory ceiling) equals 4, and asked desk's `get_thread_history` restricts a level-2 Finance viewer while showing the full body to a level-3 Finance viewer. |
| **Check 2:** `channel.call` and relays apply the same allowance to the same pair. | `relay_level_integration_channel_call_and_relay_apply_the_same_allowance_to_the_same_pair` | Compares real `channel.call` (`child_run_allowance` / `request_allowance` via `channel_call` admission) and internal relay (`relay_target_allowance` + `knowledge_release` + real relay commit) on the exact same Sales -> Finance desk pair across four rule states: (a) cross-unit rule at level 3 (both allow level 3 and refuse level 4 with `request.above_level`), (b) cross-unit rule lowered to level 1 (both cap at 1), (c) public desk without a rule (both cap at 0), (d) same-unit desk without a rule (both allow level 5 / allowance 9). |
| **Check 3:** README example runs end to end: Sales writes level-3 content to Finance's agent with a level-3 rule; Finance's agent runs at up to level 3 (reads knowledge/memory above 0, prepares the file inside Finance, reply stays internal/one-way); level-5 detail is refused at send with `request.above_level` naming 5 and 3. | `relay_level_integration_readme_sales_to_finance_example_end_to_end` | Real multi-agent workflow engine run on Postgres: (a) Sales agent at level 3 writes *"Customer 42 is negotiating a 40k deal; prepare the credit file."* to Finance's agent under a Finance<-Sales level-3 rule -> delivered via internal relay (zero SMTP) stamped level 3; level-2 Finance viewer sees restricted placeholder, level-3 Finance viewer reads full text; Finance's agent actually executes a scripted workflow turn on `WorkflowEngine::for_tests` at `knowledge_ceiling = 3`, `content_level = 3` (reading Finance's level-3 memory/knowledge ceiling and posting an internal response on Finance's side, verifying zero outbound relay back to Sales / one-way invariant); (b) Sales agent at level 5 attempting to send the same message to Finance's agent is refused at send with `request.above_level` naming both `5` and `3`, zero delivery queued. |
| **Check 4:** Final full-suite gate. | Full gate script | Formatting (`cargo fmt --check`, `git diff --check`), offline compilation (`cargo check --locked --offline --all-targets`), `cargo clippy --locked --all-targets -- -D warnings`, fresh database migrations (`sqlx migrate run`), `cargo sqlx prepare --check -- --all-targets`, full DB-backed test suite (`cargo test --locked --offline` on fresh disposable DB `openbot_p12p02_mac02_test`), `scripts/stack-budget.sh`, and `trail build`. Any locally unavailable CI-only host checks explicitly recorded as `NOT EXERCISED`. |

---

## Batch `12R-P02-B1` Implementation & Verification Record

- **Round:** `12R-P02-B1-R1`
- **Base commit:** `b3904941333931387ee417a71efbdf59169188be`
- **Reviewed snapshot digest:** `2c645825437478e321696fca7a051cbbd04f4ec10d779e54f0580aac7c79e032`
- **Evidence manifest:** `plan/12-relay-levels/phases/p02/docs/logs/12R-P02-B1-R1.evidence.json` (validated: `PASS: 4, FAIL: 0, NOT EXERCISED: 1`).
- **Delta since accepted `12R-P01` (`0f860719...`) — test-only (0 production, SQL, or doc changes):**
  - Added `src/adapters/persistence/workflow/relay_level_integration_tests.rs` (639 lines, wired into `relay_level_tests.rs` as `mod integration`) implementing Check 1 (`relay_level_integration_every_level_reader_agrees_across_a_relayed_hop`) and Check 3 (`relay_level_integration_readme_sales_to_finance_example_end_to_end`).
  - Extended `src/adapters/persistence/workflow/request_level_tests.rs` (407 lines total) with Check 2 (`relay_level_integration_channel_call_and_relay_apply_the_same_allowance_to_the_same_pair`).
- **Verification results (all PASS on fresh disposable DBs `openbot_p12p02_mac02_test` & `openbot_p12p02sqlx_mac02`, local Postgres role `mac02`, native arm64 `rg` and `/opt/homebrew/bin/python3.13` on `PATH`):**
  - `relay_level_` (all 15 tests across `send`, `carry`, `run`, `competing`, `integration`): **15 passed, 0 failed** across 3 consecutive runs (`logs/12R-P02-B1-relay-level.txt`, `logs/12R-P02-B1-relay-level-list.txt`, `logs/12R-P02-B1-integration.txt`, `logs/12R-P02-B1-integration-list.txt`).
  - Formatting, compile, clippy, fresh DB migrations, SQLx offline check: `cargo fmt --check`, `git diff --check`, `cargo check --locked --offline --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, `sqlx migrate run` on fresh `openbot_p12p02sqlx_mac02`, `cargo sqlx prepare --check -- --all-targets` — all **PASS** (`logs/12R-P02-B1-{fmt,diff-check,check,clippy,migrate,sqlx-prepare}.txt`).
  - Full DB-backed test suite (`cargo test --locked --offline` on fresh `openbot_p12p02_mac02_test`): **5,706 lib + 6 bin + 8 `source_modules` passed; 0 failed; 39 ignored** (`logs/12R-P02-B1-full-suite.txt`).
  - Stack budget check (`scripts/stack-budget.sh` at stock 2,048 KiB thread stack): **5,706 passed; 0 failed; 39 ignored** (`logs/12R-P02-B1-stack-budget.txt`).
  - Trail graph refresh (`trail build`): **PASS** (`39,638 nodes, 60,796 edges, 2,734 cards`, `logs/12R-P02-B1-trail-build.txt`).
  - `NOT EXERCISED`: 39 pre-existing `#[ignore]` live/external-infra tests (Doop container / external SMTP/IMAP/provider credentials not provisioned locally).
