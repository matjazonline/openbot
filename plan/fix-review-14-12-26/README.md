# Fix review 2026-12-14 — commits of 12–14 December

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Why

This plan comes from a static review, on 2026-12-14, of the commits made between 2026-12-12 and
2026-12-14. Nothing was built or run. Each of the three large commits recorded independent
phase reviews as PASS. The defects that got through anyway share four shapes:

- **New readers skip an existing visibility rule.** A new reader of existing data applies tenant
  scope, unit reach and knowledge level, but not the conversation visibility a person has in the
  UI.
- **Parked or unknown states have no owner.** Some of these states have no reconciler, and some
  have no recovery after a partial failure.
- **Labels are trusted.** A `read_only` flag, or a "this conversation is internal" assumption, is
  accepted without being checked.
- **Docs and copy over-promise.** They promise something the code does not enforce, such as card
  refresh, "unreachable on every route", or "ever entered".

The same shapes are now rules in the `AGENTS.md` files. See "Rules added" below.

## Commits reviewed

| Commit | Subject | Phase here |
| --- | --- | --- |
| `20b3a61a` | Implement agent-builder-debugging (p01–p04) | [01](01-run-diagnostics-and-failure-note.md) |
| `2a208483` | Implement plan/fix-connections (p01–p03): chat cards, replies, delivery wakeups | [02](02-chat-approval-cards-and-replies.md) |
| `2a208483` | Same commit (p02–p03): connect/secret cards, gateways, MCP directory, `watch.skip_item` | [03](03-integration-cards-and-gateways.md) |
| `babaaa39`, `7d95b48b`, `2a7ff528` | Room member binding params; internal note in composer; room-turn preamble | [04](04-rooms-and-thread-composer.md) |
| `cd404ffa` | Implement plan/flexible-tracking-crm (attribution service CRM) | [05](05-attribution-crm-for-bizi44.md), handoff only |
| `e0aa730b` | Add BYO-VM runner and multi-tenant isolation guard to plan 06 | [06](06-sandbox-plan-06-gaps.md), plan edits only |
| `9fd8c6dc`, `219eaca0`, archive moves | AGENTS rules, todo, plan archiving | no findings |

Each finding has a verification status:

- **CONFIRMED (re-read):** the plan author re-read the code path.
- **CONFIRMED (traced):** a reviewer traced it end to end, and the cited lines were
  spot-checked.
- **PLAUSIBLE:** one link is unverified. The phase's first step either proves the finding or
  drops it, and records which.

## Phases

| # | File | Outcome | Severity |
| --- | --- | --- | --- |
| 01 | [01-run-diagnostics-and-failure-note.md](01-run-diagnostics-and-failure-note.md) | `read_run_diagnostics` reads only runs the asking person may see, and only humans can grant it. Its reads leave the company lock, and its window keeps the failing end. The failure note renders as a system entry and names the real cause. | high |
| 02 | [02-chat-approval-cards-and-replies.md](02-chat-approval-cards-and-replies.md) | Approval cards go only where reviewers read. Ambiguous chat replies have a reconciler. Cards refresh on every settlement. Clickers get truthful feedback. | high |
| 03 | [03-integration-cards-and-gateways.md](03-integration-cards-and-gateways.md) | Connect and secret cards converge on retry and fail closed. Gateway labels and discovery are verified, and gateway connect is ordered. Skip semantics are documented. | high |
| 04 | [04-rooms-and-thread-composer.md](04-rooms-and-thread-composer.md) | Room member bindings follow their direct binding. The composer cannot post a note as a reply. | medium |
| 05 | [05-attribution-crm-for-bizi44.md](05-attribution-crm-for-bizi44.md) | CRM findings handed to bizi44, which now owns the service. Nothing is changed here. | high (in bizi44) |
| 06 | [06-sandbox-plan-06-gaps.md](06-sandbox-plan-06-gaps.md) | Plan 06 states instance routing, protocol versioning, the BYO egress boundary and the runner credential. | plan only |

Order: 01 → 02 → 03 → 04. 01 and 02 are the security fixes and go first. 03 and 04 are
independent of each other. 05 and 06 are documents and can be done at any time. 06 has to land
before plan 06 is implemented.

## Decisions to confirm before implementing

Each decision has a recommended default. Implement the default unless the user overrides it, and
record the decision in the phase file's results.

| Id | Decision | Recommended default |
| --- | --- | --- |
| D1.1 | Whose visibility governs `read_run_diagnostics` | The person whose message admitted the calling run. With no person (schedule, webhook, agent call), only the calling run's own conversation. |
| D1.2 | Who may grant `read_run_diagnostics` | A human, in authoring UI or an approved Blueprint. `create_agent` refuses it. |
| D2.1 | Which chat conversations get approval cards | Slack/Teams `private_channel` and `standard_channel` bound to the desk, and a `direct_message` whose linked person is an eligible reviewer. Never `whatsapp_number` or `public_channel`. |
| D2.2 | What a non-settling clicker sees | Slack: an ephemeral message naming the outcome. Teams: a neutral invoke response, then the outcome as a reply to that person. |
| D3.1 | A secret card for a key the recipient already holds | Replace the stored value (rotation). The card says so before submit. |
| D3.2 | `integration.request_connect` without `proposal_id` | Remove that mode until a step consumes the returned `account_id` ("code only tests reach is not shipped"). |
| D4.1 | Room member bindings vs. their direct binding | Every write to the direct binding rewrites its room member bindings in the same transaction. |
| D6.1 | BYO runner credential | A per-runner bearer credential over TLS, stored hashed. The plan stops saying mTLS. |

## Out of scope

- **Raising limits** (diagnostics 50 executions, 63 KiB, gateway 32 KiB) without saying what then
  fails early. See "A raised limit must leave something that fails" in `AGENTS.md`.
- **Changing the attribution service in this repository.** `plan/todo.md` removes it, and bizi44
  owns the copy (phase 05).
- **The p01 refresh-in-settle-transaction rollback concern.** A refresh enqueue error inside the
  settle transaction is a database error, which already fails the whole transaction. Nothing
  else was found that could trigger it, so there is nothing to change.

## Coordination

- **Phase databases.** Each phase uses its own test databases on the local server:
  `openbot_fr_<phase>_author` and `openbot_fr_<phase>_review`. Never run tests against the shared
  `DATABASE_URL` database or another phase's database, because test support truncates tables.
- **Commits.** Commit only after the user confirms, with one commit per accepted phase or for the
  whole plan, as the user chooses. No pushes.
- **Reset notice.** Every `.md` here carries the reset notice and is listed in
  `NO_BACKWARD_COMPATIBILITY_NOTES` (`src/main.rs`).

## Verification

Each phase lists its focused checks. For each one, record:

- the command and its result in the phase file's "Results" section;
- any check that could not run, by name.

A defect fix is proven by replaying the reported scenario through the production entry point
(the real tool dispatch, webhook route, or mounted router), not by a narrower case.

After the last code phase, run the full gate once:

```sh
cargo fmt --check
./scripts/check.sh
./scripts/stack-budget.sh
python3 scripts/check-integration-docs.py
```

### Full gate result (2026-12-15)

`cargo fmt --check && ./scripts/check.sh` ran once with every phase in place. `check.sh` runs
the stack budget and the integration-docs check itself. Clippy then failed on two redundant field
names in `interactive.rs` (`prompt_id: prompt_id`, `company_id: company_id`). They were fixed, and
`cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings` were run again; both
passed.

**Passed:** Formatting, patch whitespace, transport boundary, workflow-sample boundary,
integration boundary and docs, evidence-validator fixtures, offline compilation, migrations, SQLx
metadata, test compilation, conformance families, ignored browser fixture producers, lease budget,
blueprint hold budget, memory model preparation, memory backup/restore, OpenBot+memory
integration, deployment scripts and runner coverage.

**Database-backed suite: 6041 passed, 10 failed.** The stack-budget run at 2 MiB gave the same
result and printed "tests failed for a reason unrelated to the stack budget". No stack overflow
occurred.

- Eight failures are environmental, not caused by this change:
  - Six `cloudroom_*` e2e tests: "build the counted Node e2e peer before Rust tests".
  - Two `cloudroom_*_rust_node_*` wire tests: Node cannot resolve `zod`, because `node_modules`
    is not installed in this worktree.
- `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` predates this
  change. It also fails on `cf34f69f` in a clean worktree; see phase 04 Results.
- `room_transport_an_emailed_question_is_answered_by_email_and_resumes_the_turn` failed in both
  full runs. At the time of the timeout:
  - the run had succeeded and the room turn had completed;
  - the second `workflow_reply` delivery had not finished within the 30 s engine window.

  Outside the full suite it passes alone and in `cargo test --lib channel_reply_e2e` (45 tests,
  3 of 3 runs). The test uses a database of its own (pool of 5), so the new closed-card sweep has
  no prompts to touch there. It was not rerun on `cf34f69f` under full-suite load, which takes
  about 75 minutes, so whether it predates this change is **not proven**. The likely cause is load
  on the test's timing.

**Could not run in this environment:**
- Local-agent plugin typecheck and package: `tsc` is missing, and the pinned Node is v24 while
  v26 is installed.
- Generated CSS: `node_modules/.bin/tailwindcss` is missing.
- Frontend protocols and browser protocols: `@playwright/test` is missing. This covers
  `room-composer-browser.mjs`, which phase 04 changed, so that browser step has **not run**.
- Query statistics: `pg_stat_statements.track` is not configured.
- Knowledge, memory and attribution production images: no Docker daemon.
- Memory service suite and standalone journey, attribution service and browser integration, and
  managed Doop: they need Docker, Chrome (`DOOP_TEST_UI_CHROME`) and `node_modules`.
- Retained workflow evidence: an evidence hash mismatch on
  `plan/.archive/departments/11-access-rules/.../11A-P02-mutation.txt`. This change does not
  touch that file.

## Rules added

Each rule is one short addition to an `AGENTS.md`:

- **`src/AGENTS.md`:**
  - New readers apply the UI's visibility rule for the person served.
  - A `read_only` label is accepted only for safe methods.
  - Copies of authority-bearing configuration are kept in sync or not made.
  - Bounded history windows keep the end the reader needs.
- **`src/application/AGENTS.md`:**
  - Multi-port submits converge on retry and check the parked state first.
  - Every excluded `outcome_unknown` variant has a named owner.
  - Reviewer output goes only to reviewer audiences.
  - Tools that read other runs are granted by humans.
- **`src/adapters/persistence/AGENTS.md`:** hold the company fence only to recheck and write.
- **`src/adapters/http/pages/AGENTS.md`:** a control that decides where content goes is read
  at submit time and is not restored by the browser.
