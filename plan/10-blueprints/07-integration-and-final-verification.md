# 07 Integration and final verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Order

Implement phases 01 through 06 in order after the accepted 01–09 sequence. Integrate all phases
before deploying the feature. Use the reset schema: `blueprint_applications` is added to the init
schema and no existing row is converted. Before starting, record here the outcome of each item
under "Proposed here, confirm before implementation" in the [README](README.md); batches that
depend on an unconfirmed proposal say so. All phase check families are proposed tests, not
evidence of implementation today.

## Batch 07A Complete journeys and regressions

Use scripted providers and real database workers in isolated fixtures.

1. **Build for a goal.** A person asks the Builder in the goals office for a team. The Builder
   reads the unit, plans, and calls apply; the run parks and nothing exists. The head of the
   office approves. The goal unit, its lead agent, its sponsor, its desks, the binding on its own
   desk and its budget exist from one commit, with one application row naming the head as actor
   and the Builder as proposer. A message to the goal's desk then runs 08's plan, approve and
   dispatch procedure; the runs carry the goal and their spend counts against the unit's cap.
2. **Change.** A manager exports a unit, edits one prompt and adds one member, and previews
   exactly two operations. An edit elsewhere in the company before apply does not make the plan
   stale. An edit to the same agent does, and the new preview shows why.
3. **Recreate.** A company's root is exported with units, agents, skills, desks, rooms, carried
   procedures, bindings and schedules. In a fresh database a new company applies it and exports
   an equal document. Before its connections and people exist, the plan lists every one of them
   as an unknown reference in one answer; after, it lists none. `omitted` names what did not
   travel.
4. **Share.** A document exported in one company is applied in another under a unit its importer
   chose. The importer's edits are ordinary text edits; no parameter mechanism is involved.
5. **A builder cannot exceed its approver or its unit.** In turn: a message that tells the
   Builder to grant itself a tool; a document that targets a sibling unit; one that opens a desk
   to the public; one whose only reviewer role is held by an agent; an approver who does not
   manage the target; a plan gone stale while parked. Each ends with no write, and each is
   visible as a refusal, a disabled approval or a refused apply.
6. **Concurrency and recovery.** The competing cases of [03](03-apply.md) batch 03E and
   [05](05-builder-agent-and-approval.md) run together with two workers: one application per
   approved invocation after a worker loss, no partial setup after an injected late failure, and
   no leaked lock order between an apply and a product write.
7. **Regressions.** Creating an agent, a desk and a department in the product; the
   assistant-channel route; protected-action approval for an HTTP tool; `decision.human`; 06's
   authorization matrices; 08's archive refusals, including an apply into an archived unit; 09's
   room access; `list_company_agents`.

Use `blueprint_journey_` plus each changed interface's focused regression filters, checking
nonzero test counts and recording commands and results before the final gate.

## Batch 07B Final full-suite gate, once after integration

1. Finish init-migration edits using fresh disposable databases; never reset a shared database.
   After SQL changes, run `SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets` against the
   migrated disposable database and retain the generated `.sqlx` metadata.
2. Run `scripts/check.sh` with `DATABASE_URL` explicitly set for this task's disposable database.
   Record each gate, including failures; compare its entry points with
   `.github/workflows/ci.yml` and execute required gates it omits.
3. Evidence must include formatting, patch whitespace, locked offline all-target compilation,
   clippy, fresh migrations, SQLx metadata, source reachability, the full database-backed suite,
   network isolation, stack and lease budgets, frontend protocols and the required deployment and
   service checks.
4. Bounds. Keep every threshold unchanged. This plan adds bounds (document bytes, unit, agent,
   skill and desk counts, refusal and result sizes) and each has a test that fails at the bound.
   If an existing ceiling had to rise to admit a document, name what now fails early in CI
   instead, as the root `AGENTS.md` requires; the expected answer is that none rose
   ([01](01-document-and-export.md), batch 01B item 2). `scripts/stack-budget.sh` passes at the
   stock stack with the depth-8 document in the suite.
5. Rerun affected checks after verification fixes; repeat the full suite if the impact warrants
   it. Mark missing browser, Docker, model or other prerequisites unavailable, never passed. Do
   not claim complete verification with required gates missing or failing.
6. Run `python3 scripts/check-integration-docs.py`, check every new plan and document link, and
   verify all eight plan paths occur exactly once in `NO_BACKWARD_COMPATIBILITY_NOTES`. Run
   `trail build` after the implementation changes and `trail check` before any authorized
   publication.

## Completion record

| Evidence | Status |
| --- | --- |
| Proposals 1–5 of the README: confirmed, changed or declined | Done: 1, 2, 4 and 5 confirmed, 3 declined (README decisions 5–6, user 2026-11-28); decision 10 (reduced sample, user 2026-12-01) and the follow-ups after this plan recorded in the README |
| 01 document type, bounds, digest, export and its authorization | Accepted in p01; rerun in the final suite |
| 02 plan matrix, digest, references and preview authorization | Accepted in p02; rerun in the final suite |
| 03 apply, owners, application record, idempotency and competing writers | Accepted in p03; competing cases rerun with two workers in p07 B1 |
| 04 bindings, schedules, carried procedures and extended round trip | Accepted in p04; C005 rerun in the final suite and journey 3 |
| 05 read tools, protected apply, approver authority, lock order and competing approvals | Accepted in p05; C007 item 15 decided in p07 (a person's plan refuses a provisioning grant, compared by alias and tool) |
| 06 department page, samples, documentation and field consistency | Accepted in p06; the p07 final gate found hostile test inputs that tripped the inline-script guard, fixed in p07 B2. The department page's browser check is not exercised (no browser script covers it) |
| Complete journeys and product regressions | Done (p07 B1, `blueprint_journey_`, five tests). Journey 1 binds the goal template on the goal's second desk, so "the binding on its own desk" is not exercised by a journey (a unit created with a lead already answers on its own desk) |
| Formatting, offline compilation, clippy and reachability | Formatting, patch whitespace, offline all-target compilation, source reachability: pass. Clippy `-D warnings` fails on lints in files this plan does not change (9 `redundant_field_names` with stable 1.99.1, as CI runs; plus one boolean lint under 1.95.0), pre-existing and reported |
| Fresh migrations and SQLx metadata | Pass on the gate's fresh owned database; SQLx metadata matches the migrated schema (no SQL change needed a prepare) |
| Full database-backed suite and network isolation | Under network isolation, 5563 of 5564 pass after the p07 fix; the one failure is pre-existing (`doop_agent_current_preparation_reaches_ready_before_model_io` expects prepared version 7, the constant is 9 since `358e662a`), reported. Also pre-existing, as plan 09 recorded: the attribution browser test `attribution_sso_browser_real_openbot_password_and_existing_session` fails at "independent secure cookies" |
| Stack and lease budgets, bound tests and remaining required CI gates | Lease budget pass. Stack budget: the whole suite at 2048 KiB with no overflow (the depth-8 document test passes); the script exits red on the pre-existing failure above. Blueprint hold budget: failed once inside the full gate under load (Removals 8.40 ms against 8 ms per unit), passes alone (5.68 ms). Release figures re-measured alone: every kind under the 1.25 s last-step deadline (Removals 0.94–1.00 s at the full budget, about 2.5 ms a unit against p05's 2.0). The `blueprint.hold_cancel_unavailable` warning is not countable in tests (no tracing subscriber); the production-limit hold tests show each cancel was sent. No threshold raised. Transport boundary passes with ripgrep on `PATH`; the memory extracted suite and standalone journey pass with Python 3.13. Unavailable here, never passed: Docker images, the attribution extracted service (Python modules), the pinned Node package, `pg_stat_statements` preload and Doop's sandboxed Chrome |
| Startup plan paths, links and graph refresh | Done: the eight plan paths occur once each in `NO_BACKWARD_COMPATIBILITY_NOTES`; integration docs and links pass; `trail build` run. `trail check` runs before the commit |

Evidence: `phases/p07/docs/TASK.md` ("B2 progress (07B)") and `phases/p07/docs/logs/`.

Plan-writing checks validate these documents and their startup inventory only. They do not change
the pending implementation evidence above.
