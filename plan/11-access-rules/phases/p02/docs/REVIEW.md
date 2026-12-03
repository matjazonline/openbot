# Plan 11 p02 — review index

Notes: [agent-review-notes.md](agent-review-notes.md). Findings: [agent-review-findings.md](agent-review-findings.md).

## Round `11A-P02-D1-R1` (architecture gate, revision 1)

- Note entry `11A-P02-D1-R1-N1`. Outcome: changes requested.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P02-D1-R1-F1` | actionable | medium | D1.4: removal moves an agent to the root without root management, against 02A.2; the agent gains root desk grants | closed at R2 |
| `11A-P02-D1-R1-F2` | actionable | medium | D1.2: home written under a shared company lock on the message path; with D1.3(a) a unit lead's own creation is refused | closed at R2 |
| `11A-P02-D1-R1-S1` | optional | - | D1.9's role refusal is stricter than 02A.2; two sentences for the docs | open (optional) |

## Round `11A-P02-D1-R2` (architecture gate, revision 2)

- Note entry `11A-P02-D1-R2-N1`. Outcome: **PASS** on revision 2. `-R1-F1` and `-R1-F2` closed.
- Optional: `11A-P02-D1-R2-S1` (controls that remove an agent can no longer succeed).

## Round `11A-P02-B1-R1` (batch review, 02A–02B)

- Note entry `11A-P02-B1-R1-N1`. Reviewer: Fable 5.2, fresh agent. Artifact
  `b5c6721caf5798316aabf2f1fa9244643a6c68607e77dc647c67d206c47ff76f` at HEAD `a5c98fb3` (exclusion
  `plan/11-access-rules/phases/p02/docs`); COORDINATION r2; gate `11A-P02-D1` r2.
- Outcome: **changes required**. Reviewer checks: `logs/11A-P02-B1-R1-reviewer-focused.txt`,
  `logs/11A-P02-B1-R1-reviewer-focused-2.txt`, `logs/11A-P02-B1-R1-reviewer-crash-isolated.txt`.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P02-B1-R1-F1` | actionable | medium | The room create and settings pickers share `principal_choices`; 02B narrowed them without a decision, doc or test | resolved at `11A-P02-B1-R2` |
| `11A-P02-B1-R1-F2` | actionable | medium | Unplaced agents now save and capture memory to the root namespace by default, and an unplaced Builder reaches the whole managed tree; docs say the opposite; no recorded disposition | resolved at `11A-P02-B1-R2` (Builder answer open, recorded) |
| `11A-P02-B1-R1-F3` | actionable | low | Stale docs: unplaced Builder, reach, archive/restore, desk-less run | resolved at `11A-P02-B1-R2` |
| `11A-P02-B1-R1-F4` | actionable | low | Blueprint `CreateUnit` with an existing agent lead carries no agent authority; role-step authority has no assertion | resolved at `11A-P02-B1-R2` |
| `11A-P02-B1-R1-F5` | actionable | low | No assertion that a move or re-home re-derives desk grants | resolved at `11A-P02-B1-R2` |
| `11A-P02-B1-R1-S1` | optional | - | Onboarding lock order, re-home history, refusal order, picker cue, weak assertions, stale inputs pin | open (optional) |

## Round `11A-P02-D2-R1` (architecture gate `11A-P02-D2`, revision 1: private memory per agent)

- Note entry `11A-P02-D2-R1-N1`. Decision text as reviewed: `logs/11A-P02-D2-r1-decision-as-reviewed.md`
  (`ac9ddeeb…`). Inspection only. Outcome: **changes requested** on revision 1.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P02-D2-R1-F1` | actionable | medium | "Every run, desk runs included" moves desk and room captures into the agent's personal memory, which it reads in every unit; scope it to desk-less runs or state and confirm the consequence | resolved by revision 2 (`11A-P02-D2-R2`) |
| `11A-P02-D2-R1-F2` | actionable | low | Consumer list incomplete: a workflow `memory.save` step on `unit: own` reads the base rows and does not follow; the base-row invariant is unstated | resolved by revision 2 (`11A-P02-D2-R2`) |
| `11A-P02-D2-R1-F3` | actionable | low | Missing from the decision: inheritance by children and native calls, the company-row serialization and a competing test, existing content, the private-session case, docs, three D2.6 cases | resolved by revision 2 (`11A-P02-D2-R2`) |
| `11A-P02-D2-R1-S1` | optional | - | 100-agent list bound, no setting before a tenant exists, who sets it, wording, the Builder disposition | open (optional) |

## Round `11A-P02-D2-R2` (architecture gate `11A-P02-D2`, revision 2, recheck)

- Note entry `11A-P02-D2-R2-N1`. Decision text as reviewed: `logs/11A-P02-D2-r2-decision-as-reviewed.md`
  (`280f44ff…`). Inspection only. `11A-P02-D2-R1-F1`, `-F2`, `-F3` resolved. Outcome: **one low finding open**;
  revision 2 passes once D2.2 states the lock order as agent before tenant.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P02-D2-R2-F1` | actionable | low | D2.2 gives the setter's lock order as company → tenant → agent; the cited shared order and `set_capture_on` are agent → tenant | resolved by revision 3, confirmed at `11A-P02-B1-R2` |
| `11A-P02-D2-R2-S1` | optional | - | Private-session default goes to the person's memory; what the agent's own memory reaches; concurrency wording; say on the page that nothing moves | open (optional) |

## Round `11A-P02-B1-R2` (recheck of 02A–02B corrections; gate `11A-P02-D2` r3 and its implementation)

- Note entry `11A-P02-B1-R2-N1`. Artifact `a7dd49487461e150542b331982043114a8e9ac4a8e2c61ea6cf1f1e8b7f430d4` (base
  `a5c98fb3`), recomputed before and after the review. Inputs `logs/11A-P02-B1-R2-inputs.sha256` verified; evidence
  `logs/11A-P02-B1-R2.evidence.json` valid for that artifact (5 PASS, 1 FAIL superseded, 1 NOT EXERCISED).
- Reviewer checks: `logs/11A-P02-B1-R2-reviewer-focused.txt` (144 passed, 0 failed, 1 ignored),
  `logs/11A-P02-B1-R2-reviewer-focused-2.txt` (337 passed, 0 failed, 5 ignored).
- Gate `11A-P02-D2` revision 3: **confirmed**. `11A-P02-B1-R1-F1` to `-F5` and `11A-P02-D2-R2-F1`: resolved.
- Outcome: **changes required**, one low finding.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P02-B1-R2-F1` | actionable | low | `THREAD_CAPTURE_TEXT` on the memory page still says thread captures go to the agent's own memory and are recalled in any channel the agent serves; it contradicts the new privacy text beside it and the corrected doc | resolved at `11A-P02-B1-R3` |
| `11A-P02-B1-R2-S1` | optional | - | Declared gaps accepted (captured exchange and child copy for a private agent); full lib suite still to run; company-row ordering unverified on two admission paths | open (optional) |

## Round `11A-P02-B1-R3` (correction of `11A-P02-B1-R2-F1`)

- Note entry `11A-P02-B1-R3-N1`. Artifact `ef7d0ba0f24f4cd74176cc701c2333fc4a825f37a48d52c50a472f777c78a7a8` (base
  `a5c98fb3`), recomputed before and after. Inputs `logs/11A-P02-B1-R3-inputs.sha256` verified; evidence
  `logs/11A-P02-B1-R3.evidence.json` valid for that artifact (4 PASS, 1 NOT EXERCISED: the full lib suite).
- Delta since `a7dd4948…`: five files (page text, its pinned test, one doc sentence, two comments), all read.
- Reviewer check: `logs/11A-P02-B1-R3-reviewer-focused.txt` (27 passed, 0 failed, 1 ignored).
- Outcome: **PASS**. No actionable finding of p02 is open. Carried, not findings: the full lib suite after the
  corrections (the plan's final gate), the two declared proof gaps, and the user's open answer on the Builder.

