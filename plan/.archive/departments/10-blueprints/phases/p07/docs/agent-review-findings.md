# Plan 10 p07 — reviewer findings

Findings are appended; originals are not edited. Resolutions and corrections are appended below them.

## 10B-P07-B1-R1-F1 — The `list_company_agents` regression has no logged run: its filter matched no test

- Kind: actionable. Severity: **low**. Inspection of `logs/10B-P07-B1-regressions.txt`.
- Evidence: 07A item 7 lists `list_company_agents`, and the batch says to check nonzero test counts. The
  regression command's filter `provisioning_directory` matched 0 tests (counted per family in the log; every
  other family is nonzero). The only `provisioning_runtime_tests` entries in that log are three that match
  `blueprint_` or `agent_address_create`. TASK says an earlier suite (`blueprint provisioning_runtime_tests
  builtin_agent_library agent_builder`) passed apart from two load timeouts, but the record directory holds no
  log of it, so neither the count nor the two timeouts can be checked.
- Suggested fix: run the tests that exercise `list_company_agents` under a filter that matches them (for
  example `provisioning_runtime_tests provisioning_lists delegated_builder`), record the count and log, and name
  the two tests that timed out with their solo reruns.

## 10B-P07-B1-R1-S1 — Optional notes

- Kind: optional. Inspection.
- Journey 1 reads the application row with `fetch_one`, which does not fail on a second row, so "one
  application row" is not asserted. A `count(*) = 1` beside it would.
- Journey 1's own-desk deviation is reasonable (a unit created with a lead already answers on its own desk, so a
  second binding there starts two runs), and the template binding itself is exercised. The spec's wording "the
  binding on its own desk" is therefore not exercised in a journey; say so in the completion record.
- Journey 5's first case is mapped to plan-tool tests (`blueprint.self_change`), not to a run started by a
  message. The outcome the item asks for (no write, a visible refusal) is covered; the "message" framing is not.
- `check_person` compares provisioning tools by name; the agent save keeps a binding only when alias and choice
  both match (`agent_authoring/choices.rs`). A document that restates a held provisioning tool under another
  alias may still pass plan and be refused at apply. Not verified; worth one test or a sentence.
- The one load failure: acceptable for B1 as recorded, not a blocker. It passes alone, passed in the author's
  rerun and in mine, and the diagnostic now names the apply's answer. It must pass in the final gate; a
  recurrence there is a failure to explain from that answer, not a second waiver.

## Resolutions at `10B-P07-B1-R2` (digest `fed9f58528bea091f1906c88e50cb314f0c52d2c82a1963c9ed65da07126b44a`)

- `10B-P07-B1-R1-F1`: **closed**. `logs/10B-P07-B1-R2-list-agents-and-provisioning.txt` shows 24 passed, among
  them the Builder runtime tests that list agents (`builder_stops_a_listing_loop_once_its_result_repeats`, the
  delegated builder's creation and listing test) and the named callers. The two earlier timeouts stay
  unnamed; none recurred, and the final gate runs the whole suite.
- `10B-P07-B1-R1-S1`: (a) journey 1 now asserts one application row. (c) `grants_provisioning` compares
  (alias, tool) pairs for both origins, with a test; an `existing` grant is not a `Builtin` and stays allowed.
  (b) kept as mapped; accepted.

## 10B-P07-B2-R1-F1 — Three gates are recorded as "unavailable" that either run here or ran and failed

- Kind: actionable. Severity: **low**. Reviewer run plus inspection of `logs/10B-P07-B2-check.txt` and plan 09's
  final-gate record. 07B item 5 reserves "unavailable" for a missing prerequisite; the completion record lists
  these under "Unavailable here, never passed".
- Transport abstraction boundary: runnable on this machine. With ripgrep 14.1.1 on PATH (a scratchpad shim to
  the ripgrep this shell already wraps) `scripts/tests/transport-boundary.sh` and
  `scripts/transport-boundary-check.sh` both pass at this artifact
  (`logs/10B-P07-B2-R1-reviewer-transport-boundary.txt`). Plan 10 adds application modules, so this is a gate
  the plan can affect; plan 09's gate ran it the same way (`plan/09-rooms/phases/p06/docs/TASK.md:298`).
- Memory extracted suite and memory standalone journey: `/opt/homebrew/bin/python3.13` exists, and plan 09
  recorded both as PASS with it (`plan/09-rooms/phases/p06/docs/TASK.md:306`). Not run here; plan 10 changes
  nothing under `services/`, so the risk is small, but "unavailable" is not accurate.
- Attribution browser integration: the fixture ran (two journeys PASS) and
  `attribution_sso_browser_real_openbot_password_and_existing_session` FAILED at "independent secure cookies"
  (`10B-P07-B2-check.txt` near line 12794). That is a failing test, not a missing prerequisite. It is
  pre-existing: plan 09 and agent-workflow-call recorded the same failure at the same stage
  (`plan/09-rooms/phases/p06/docs/TASK.md:308`, "root cause not confirmed"). TASK gives no such evidence and
  calls it "environment (browser), unavailable".
- Suggested fix: record the transport boundary as pass with its log; run the two memory gates with Python 3.13
  or say they were not run although runnable; move the attribution browser test to the pre-existing failures
  with the earlier records as evidence, in TASK and in the completion record.

## 10B-P07-B2-R1-S1 — Optional notes

- Kind: optional.
- Release figures: Removals took 0.94 to 1.00 s for a full 384 budget in the three runs (about 2.5 ms a unit),
  against p05's 2.0 ms. Headroom to the 1.25 s deadline is about 20 to 25 percent on an idle local database.
  Whether the change is from code or from the machine is not established. Put the figure in COORDINATION
  10B-C006's p07 response, and treat a further rise as the signal to raise that kind's weight, not the deadline.
- The completion record says the hold budget passes alone; it could also say it failed once inside the gate
  under load (Removals 8.40 ms against 8 ms), as TASK does.
- C006 item 12: the argument holds. The warning cannot be counted without a subscriber, and the two hold tests
  show the row free about 1 ms after the hold's end, which requires the cancel. The record should say "not
  countable in tests" where the notice says "count".

## Resolutions at `10B-P07-B2-R2` (digest `3a2f2ada0b0f2301c410ecf7e9894fa6f11f6222186e7b4372f40f8975fe45d0`)

- `10B-P07-B2-R1-F1`: **closed**. TASK and the completion record now give the transport boundary as PASS with
  ripgrep on PATH (author's log, matching my R1 run), the memory extracted suite (178 passed) and standalone
  journey (13 steps) as PASS with Python 3.13, and the attribution browser test as a pre-existing failure citing
  plan 09's record. The attribution extracted service stays unavailable for a missing Python module, with plan
  09's record as evidence.
- `10B-P07-B2-R1-S1`: the completion record states the hold budget's in-gate failure, the Removals release
  figure and "not countable in tests". The C006 p07 response is to carry the figure at acceptance.
