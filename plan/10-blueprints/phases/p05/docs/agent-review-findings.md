# 10B-P05 — reviewer findings

Reviewer B's findings for plan 10 phase p05. Originals are never edited; resolutions are appended.

## 10B-P05-D1-F1 — The apply would run inside the action transaction, which has two seconds

- Round `10B-P05-D1-R1`, decision `10B-P05-D1` r1. Kind: actionable. Severity: **medium** (costly to unwind: it
  decides where the write runs). Inspection.
- Decision under review: D1.4, "`apply_on` runs on the action transaction; its refusal rolls back its savepoint and
  dispatch commits the receipt; `locked_at` is the instant `lock_team` returned."
- Evidence:
  - `PostgresActionDispatch::local` (`src/adapters/persistence/workflow/action_dispatch.rs:213-250`) runs the local
    effect, its marker and its receipt in one transaction under `WriteBound::start("action.local", request.lease)`.
  - `LeasePolicy::attempt_bound` is `(duration / 3).min(2 s)` (`src/application/workflow/lease.rs:48-50`); the
    production lease is 30 s (`src/infra/workflow.rs:72`), so the attempt has 2 s, and `set_server_timeouts` puts
    the same figure on `lock_timeout` and `statement_timeout` (`persistence_bound.rs:452-457`).
  - The blueprint apply is bounded at 10 s from `locked_at` (`blueprint_apply/mod.rs:43`, `:275`). p03's own timing
    test takes 1.3 s alone and 7 to 10 s under load; a plan that creates several agents and responders publishes
    and compiles one workflow each.
  - On elapse the attempt is `Ambiguous`, resolves to not applied, and the job retries the same invocation with the
    same plan.
- Consequence: an approved proposal of ordinary size (a unit with a handful of agents, desks and responders) cannot
  commit: every attempt runs out of time, the retries are spent, the step fails, and the person's approval bought
  nothing. Small proposals work, so the tests of the gate would pass and the limit would be found in use. The
  existing provisioning tools fit because each makes one agent or one desk.
- What the decision needs (author's choice, but it must be chosen at the gate):
  1. A bound the agent meets before a person is asked: agent-origin plans capped (operation count, or a cost
     estimate) so `plan_blueprint` refuses `blueprint.too_large` with "split it", and
  2. a deadline inside the apply for this caller that is below the transaction's remaining time, so an overrun is
     a committed `Deadline` refusal receipt and not a timeout, measured from the transaction's start, not from
     `lock_team`; and a timing test at the cap inside a real action transaction.
  Or a different seat for the write (the approved action hands the application to the p03 path on its own
  transaction and bound), with the receipt, replay and exactly-once argument written out again.
- Related, same decision: the apply's frames now sit under the agent and tool chain. Root AGENTS.md makes the stack
  budget a stated check; the gate's verification list does not have it. `scripts/stack-budget.sh` over
  `blueprint_tool_` and `blueprint_approval_` belongs in B1's checks, with the effect boxed at the seam as
  `self.local.apply` already is.

## 10B-P05-D1-F2 — The result and argument bounds of D1.6 are larger than an action may carry

- Kind: actionable. Severity: **medium**. Inspection.
- Decision under review: D1.6, "`read_unit_blueprint` … the whole result within `MAX_DOCUMENT_BYTES`"; D1.1/05B.1,
  arguments `{target, document, plan_digest}`.
- Evidence:
  - `validate_action_result` canonicalizes every action result under `MAX_ARGUMENT_BYTES` = 65,536
    (`src/application/workflow/actions/dispatch.rs:217-218`, `freeze.rs:9`); `local` calls it on the effect's result
    (`action_dispatch.rs:241`). `workflow_action_receipts.result` is checked at 131,072 bytes of `jsonb` text.
  - `freeze` canonicalizes the arguments, and the contract's input and output schemas, under the same 65,536
    (`freeze.rs:12-21`).
  - `MAX_DOCUMENT_BYTES` is 262,144 (`blueprint/parse.rs:32`). `MAX_LISTING_BYTES` is 48 KiB for this reason.
- Consequence:
  - A unit whose export is over about 64 KiB cannot be returned as D1.6 describes; the effect's result is refused
    by the dispatch layer, not turned into the `too_large` answer the spec asks for (05A.4).
  - A document an agent plans or proposes is limited to under 64 KiB of canonical arguments, a quarter of what the
    format accepts, and less if it travels as a string with escapes. The gate does not say so, and nothing tells
    the model before it writes the call.
  - The input schema of the three tools must fit 64 KiB, which decides whether `document` is a structured object
    or a text; the gate does not say which. It also decides what the digest is taken over.
- Suggested decision: one stated bound for agent documents and tool results, derived from the action bounds
  (constants, not copies), measured as the action layer measures them; `read_unit_blueprint` returns `too_large`
  with the sub-units to read when the export plus `available` does not fit; `plan_blueprint` and `apply_blueprint`
  refuse an over-bound document with a tool error the model can act on (check what `freeze` returns today for an
  oversized argument and make sure it is not `Internal`); `document` is a text in one named encoding. The Builder's
  prompt states the bound.

## 10B-P05-D1-F3 — The agent-origin rules are stated over what a document says, and one field is not named

- Kind: actionable. Severity: **low**. Inspection.
- Decision under review: D1.3, `blueprint.public_access` for "an agent's `open_to_public`, a desk's `public`
  access, or an outside address grant stated `true`/added"; `blueprint.self_change` when "the document states an
  agent that is one of `selected_agents`".
- Evidence: the format offers four ways to open a unit to outsiders (`blueprint/document/mod.rs`):
  `AgentSpec.open_to_public`, `DeskSpec.access: public`, `DeskSpec.allowlist` (outside email addresses) and
  `DeskSpec.third_parties` (a trusted sender may pull CC'd outsiders onto the desk's threads). "Outside address
  grant" could be either of the last two.
- Consequence:
  - Undefined which fields the rule covers; `third_parties` is the likely miss.
  - "Stated" refuses a document that restates what is already so. The Builder starts from `read_unit_blueprint`,
    which writes `access: public` for a desk that is public and writes the Builder itself when it lives in the
    unit (the recommended installation, 05D.3). Its first plan is then refused for things it did not change.
- Suggested decision: both rules are over the plan, not the text: `public_access` when an operation would set
  `open_to_public`, make a desk `public`, add an allowlist address or set `third_parties` (create or update);
  `self_change` when any operation's subject is a selected agent (update, place, unplace, role, a responder
  binding of it). Restating live values plans nothing and passes. Name the four fields in the gate and in the
  refusal message. Also say whether removing an allowlist address or closing a desk is allowed (it narrows access,
  so I would allow it).

## 10B-P05-D1-F4 — Non-admin approvers are admitted "for a provisioning action", wider than the one tool that needs it

- Kind: actionable. Severity: **low**. Inspection.
- Decision under review: D1.4, "`approvers` keeps the admin/owner rule for every other protected action and admits
  any eligible member person for a provisioning action".
- Evidence: the argument for dropping the admin rule is that the approver is the actor and each owner rechecks
  them. That holds for `apply_blueprint` only. `create_agent` and `create_desk_for_agent` run on the requester's
  authority (`ProvisioningEffects::apply`, requester gate), so an approval of one of them by a non-admin would be a
  member approving a manager's write. They do not park today (`approval_required: false`), but
  `validate_current_authority` ORs the binding's own flag (`actions/authorization.rs:129`), so the rule should not
  depend on that.
- Suggested decision: the wider rule is keyed on the contract `apply_blueprint`, not the resource kind. The same
  for D1.5's reopen-on-reject and for the `Recorded` account (both written as "provisioning" or
  "`apply_blueprint`" in different sentences; make them one predicate, used in the three places).
- On the substance, which you asked me to challenge: admitting non-admin members as approvers of an apply is
  sound. The approver's account joining the union through `Recorded` is the right place, since `action_on` runs
  before the locks and the decision row already names the person; `lock_team` inside the effect then takes the
  company row and the actor's principal and membership rows, as the product prefix does after its accounts. Two
  things to write down: the approver's membership and management are read under those locks, not from the
  decision; and `start`'s other duties (bounded statements, the operation id that p03's busy recognition uses) are
  either not needed here or done by the caller.

## 10B-P05-D1-F5 — Nothing is checked before a person is asked

- Kind: actionable. Severity: **low**. Inspection.
- Decision under review: D1.1 (always parks), D1.2 ("apply uses D1.4 and never consults the requester"), D1.3
  (agent rules "enforced in `plan`").
- Evidence: dispatch parks before the effect (`action_dispatch.rs:225-230`); the plan, and so the scope rule, the
  agent rules, the parse and the digest comparison, run in the effect after approval. `lock_current` authorizes the
  run's actor on `AnyUnit` and nothing about the arguments. The read and plan tools need a requester who manages
  the unit; the apply does not.
- Consequence: any run of an agent holding the tool, including one started by outside mail, can park an apply with
  a document that cannot apply (outside the run's unit, unparsable, a digest that matches nothing). Reviewers are
  notified, and learn on the page that it is stale or refused. An outside sender can make that happen as often as
  the desk admits their mail. No write results; the cost is the reviewers' attention and trust in the notice.
- Suggested decision (either): validate in the authority step before parking what needs no approver (the document
  parses under the bound, the target is at or below the run's unit, and optionally that a requester exists and
  manages it, as for plan), returning a tool error with no decision row; or record that parking is unconditional
  and why. The spec's `blueprint_tool_scope_` check ("refused, for read, plan and apply") reads better with the
  first.

## 10B-P05-D1-F6 — D1.5 details: the audit kind, an identical re-proposal, and what exhaustion says

- Kind: actionable. Severity: **low**. Inspection.
- On the mechanism, which you asked me to check: it reaches the same invocation. Approve already depends on that
  (`reopen_job`, then `approved` by invocation and digests), and the invocation is a function of the operation
  digest (`workflow_action_intents_check`: `idempotency_key = 'workflow-action:v1:' || operation_digest`). After a
  reject and reopen, `action_on` returns `Recorded`, `authorize_on` finds no approval, and today `park` returns
  `None` through `already_recorded_on`; the new `rejected` lookup has to sit before `park` and commit the marker
  and the receipt, after which `existing` returns the saved receipt on any replay. Each park and reopen spends one
  of 63 continuations (`workflow_job_continuation_limit`), approve and reject alike. Sound.
- What to fix in the text:
  1. "audit `action_rejected`" is not a kind `workflow_approval_event_kind` admits, and D1.5 adds
     `provisioning.approval_rejected` and `provisioning.approval_expired` to that CHECK. Say which kind the reopen
     path writes; the CHECK is an equivalence with `decision_id IS NOT NULL`, so an unlisted kind fails the insert.
  2. Because the invocation follows the operation digest, a document proposed again unchanged after a rejection
     gets the saved rejection, not a new approval. That is a good bound; the Builder's prompt and the tool error
     should say it ("change the document before proposing again").
  3. When continuations or the deadline are exhausted, `park` returns `None` and D1.1 maps that to
     `provisioning.approval_required`, the same error as "no approval configured". The model cannot tell them
     apart; give exhaustion its own message or accept and record it.
  4. `validate_action_result` holds the receipt to the tool's output schema: the rejection, with feedback up to
     `MAX_TEXT`, must be a shape that schema admits.

## 10B-P05-D1-F7 — A document can grant the new tools; the gate does not say whether an agent's document may

- Kind: actionable. Severity: **low**. Inspection; not traced through a publish.
- Evidence: the format's `BuiltinName` parses any `AgentBuiltinTool` (`blueprint/document/mod.rs:438-453`), so the
  three new variants become grantable by any document the day they are added. The product's authoring catalogue
  leaves the provisioning tools out on purpose (`agent_authoring/catalog.rs:264-290`); I found no check in the save
  or publish path that refuses them (`agent_publication/tools.rs:216-235` registers whichever built-in is bound).
- Consequence: a Builder can propose an agent that itself holds `apply_blueprint`, `create_agent` or
  `create_desk_for_agent`. Every apply still needs a person, and the page calls out tool grants, so this is not a
  hole; it is a way for builders to multiply that 05D.3 does not describe (a company installs the Builder by
  copying it).
- Suggested decision: an agent-origin plan refuses a grant of a provisioning or blueprint built-in (its own code or
  `blueprint.self_change`'s sibling), or the gate says it is allowed and the page names such a grant distinctly.
  Either way the three names are a change to format v1 for p06's documentation (`10B-C001`).

## 10B-P05-D1-S1 — optional notes

- Kind: optional.
- D1.1, parking instead of refusing a lowered binding: accepted. `validate_current_authority` ORs the binding with
  the trusted authority, so the lowered flag changes nothing; parking is at least as safe as refusing. The spec's
  `blueprint_tool_trust_` wording should be amended where the spec is read, not only in TASK.md.
- The decision page should call out a chosen `run_as` beside tool grants and budgets: it is the owner-only choice
  (C5) an owner-approver can make for a unit lead's Builder.
- D1.3 does not say what the application's command key is for an agent apply. The invocation id is the natural one
  and makes "a worker lost after approval leaves exactly one application" a property of the record as well as of
  the receipt.
- D1.2's run-unit convention (`acting_principal_id IS NULL AND access='write'`) is taken from the trace; I did not
  verify it against admission.

## Resolution updates, round `10B-P05-D1-R2` (appended; originals above are unchanged)

Rechecked decision `10B-P05-D1` r2, TASK.md `d5fdc87d077741f1177b89ddb4ce856bf8ce02b11f55452868b624a62ea39a96`.

- `10B-P05-D1-F1`: **not resolved**; the r2 answer (a 10 s bound for this contract) fails for the reason in
  `10B-P05-D1-R2-F1`. The stack-budget check is added, which closes that part.
- `10B-P05-D1-F2`: **fixed as a decision** (D1.6 r2): results within the action result bound, `too_large` naming
  the child units, `document` a JSON object, agent documents under 64 KiB and recorded for p06 and the prompt.
- `10B-P05-D1-F3`: **fixed** (D1.3 r2): rules over planned operations; the four fields named, rooms included.
- `10B-P05-D1-F4`: **fixed**: one predicate, the `apply_blueprint` contract.
- `10B-P05-D1-F5`: **fixed in substance** (D1.8); one ordering gap, `10B-P05-D1-R2-F3`.
- `10B-P05-D1-F6`: **fixed** (D1.5 r2).
- `10B-P05-D1-F7`: **fixed** (`blueprint.provisioning_grant` for agent origin).
- `10B-P05-D1-S1`: taken.

## 10B-P05-D1-R2-F1 — A transaction that holds the company row past two seconds is stopped by its own heartbeat

- Round `10B-P05-D1-R2`. Kind: actionable. Severity: **medium**. Inspection. This answers the question put to me:
  the raised bound does not meet the reason `lease.rs` gives for the cap.
- Decision under review: D1.4a, `LeasePolicy::blueprint_apply_bound()` = `min(lease / 3, APPLY_DEADLINE + 1 s)`,
  10 s in production, for the `apply_blueprint` local dispatch.
- Evidence:
  - The action transaction takes `lease::lock_scope` (`adapters/persistence/workflow/lease.rs:291-339`): the company
    row `FOR NO KEY UPDATE`, then the run, execution and job rows `FOR UPDATE`, and holds them to commit.
  - While the handler runs, `supervise_io` (`application/workflow/supervise.rs:44-66`) renews the lease at each
    heartbeat (`lease / 3` = 10 s; `next_heartbeat`, `:126-135`). `renew_io` (`lease.rs:66-90`) runs under
    `WriteBound::start("lease.renew")`, 2 s, and its first act is `lock_fence` → `lock_scope`: the same company,
    run and job rows.
  - A renewal that errs or times out is `_ => break SupervisedResult::Stopped(StopReason::Persistence)`
    (`supervise.rs:63-65`). The handler future is dropped and the job released as a storage failure.
- Consequence: a heartbeat that falls inside the apply while more than about 2 s of it remain waits on locks the
  handler's own transaction holds, times out, and stops the handler, which aborts the apply. An agent step has been
  running model calls for some time before the tool call, so heartbeats arrive every 10 s without regard to the
  apply; an apply of D seconds is killed with probability near (D − 2)/10, and a retry repeats the same plan. This
  is what "persistence bounds … limit lock holding" in `lease.rs:45-47` protects: every write of a worker must
  release its fence rows well inside one renewal attempt. A 10 s hold cannot coexist with a 2 s renewal on the same
  rows.
- So the choice in r1's F1 stands, with the first option now the only one that fits the lease design: keep
  `attempt_bound()`; cap agent-origin plans so that they fit (at `plan_blueprint` and in D1.8, before a person is
  asked), with a deadline inside the apply below the transaction's remaining time so that an overrun is a
  committed refusal; and a timing test at the cap inside a real action transaction. A "separate seat" does not
  help either unless that seat holds the company row for under two seconds: see the next finding.

## 10B-P05-D1-R2-F2 — The precedent is itself a defect: p03's apply can stop the company's running steps

- Kind: actionable. Severity: **medium**. Inspection. It concerns the accepted p03 artifact, found while checking
  the argument that "the product's own blueprint apply already holds the company lock up to `APPLY_DEADLINE`". I
  accepted that bound at the p03 gate without tracing it against the lease; that was my miss.
- Evidence: `lock_team` takes `companies … FOR NO KEY UPDATE` (`company_level_authority.rs:131-133`) and p03's
  apply holds it up to 10 s. `lock_lease_company_on` takes the same row in the same mode for every lease operation
  of every run in the company (`lease.rs:297-312`, "any lease operation … must own company before run/job").
  A renewal waits at most 2 s and its failure stops the handler (previous finding).
- Consequence: while a person's blueprint apply runs for more than about 2 s, every workflow step of that company
  whose heartbeat falls in the window is stopped and released as a storage failure, and claims and completions in
  the company time out. Effects are protected by receipts, so nothing is applied twice; in-flight model work is
  lost and retried, and an attempt may be charged. p03's timing test (300 members, 1.3 s alone, 7 to 10 s under
  load) shows the window is real.
- Not p05's to fix alone, but p05 should not build on it, and it must not wait unrecorded: a coordination notice
  to p07 (and the user) now, and a decision there: lower `APPLY_DEADLINE` under the renewal bound (with a plan-size
  cap that makes it reachable), or take the company row late and briefly, or show by a test with a running step
  that the lease survives a full-length apply. A competing test belongs with it: an apply at the deadline beside a
  step in a model call.

## 10B-P05-D1-R2-F3 — D1.8's check must not run for an invocation that is already recorded

- Kind: actionable. Severity: **low**. Inspection of the decision text.
- Decision under review: D1.8, "`ProvisioningActions::call_tool` validates before dispatch can park … a plan with
  origin `Agent` … its digest equals the argument `plan_digest`. Any failure is a tool error and nothing parks."
- Evidence: the same call is executed again after every reopen and on every replay (approve and reject reopen the
  job; a worker lost after commit replays). `local` answers those from the decision and the saved receipt
  (`action_dispatch.rs:225-238`), which D1.8 would now run in front of.
- Consequence: after a successful apply, a replay plans again, finds the state changed (by the apply itself), and
  returns "stale" instead of the saved success receipt; the Builder reports a failure for a change that was made.
  After a rejection, a state change in between replaces the reviewer's feedback with "stale". After an approval,
  the pre-check can refuse what the apply would have refused with a receipt, leaving an approved decision with no
  dispatch row.
- Suggested decision: D1.8 runs only when the invocation has neither a decision nor a dispatch
  (`already_recorded_on`'s predicate); otherwise the call goes straight to dispatch. Add to the competing checks:
  the replay after commit returns the saved receipt although the plan now differs.

## Resolution updates, round `10B-P05-D1-R3` (appended; originals above are unchanged)

Rechecked decision `10B-P05-D1` r3, TASK.md `d7942a09976f139fe6438165a1840888f5b2284eb2e6506a0bb068bfad79c594`,
coordination r11 (notice `10B-C006` r1), README decision 9.

- `10B-P05-D1-R2-F1`: **fixed in direction**: the 10 s bound is withdrawn and `apply_blueprint` keeps
  `attempt_bound()`. What remains is `10B-P05-D1-R3-F1`. `10B-P05-D1-F1` closes with it.
- `10B-P05-D1-R2-F2`: **decided by the user and recorded** (`10B-C006`, README decision 9): 1.5 s and 512 for
  every apply. The same remainder, `10B-P05-D1-R3-F1`, applies to the product path.
- `10B-P05-D1-R2-F3`: **fixed** (D1.8 r3: only when neither decision nor dispatch is recorded; replay check added).

## 10B-P05-D1-R3-F1 — The deadline is checked between steps, but a step may itself wait one to two seconds

- Round `10B-P05-D1-R3`. Kind: actionable. Severity: **medium**. Inspection. This answers "does 1.5 s plus one step
  plus the commit leave enough margin": in the usual case yes, as a bound no.
- Decision under review: D1.4a r3, "checked before each step, so the hold is about the deadline plus one step plus
  the commit, under the renewal bound"; `10B-C006` contract 1, "holds the row well under 2 s".
- Evidence:
  - `run_on` (`blueprint_apply/mod.rs:274-279`) checks the deadline, then sets each step's bounds with
    `bound_statements_on`: `lock_timeout` 1000 ms, `statement_timeout` 5000 ms per statement
    (`company_level_authority.rs:98-104`). A step that starts at 1.49 s and waits on a row another writer holds
    keeps the company row to about 2.5 s; one slow statement, to 6.5 s.
  - The channel step passes `EditBudget::DEFAULT` (`blueprint_apply/channels.rs:159`): `lock_timeout` 2 s,
    `statement_timeout` 30 s (`channel_edit.rs:42-47`). Agent publication sets its own bounds as well.
  - After the last step come the record insert, the savepoint release and the commit, also unbounded by the
    deadline.
  - The renewal's tolerance is less than 2 s: it must get the company row, then the run, execution, job and
    capacity rows and its update, all before `attempt_until`, with `statement_timeout` set to what remains
    (`persistence_bound.rs:162-164`, `lease.rs:66-90`).
  - In the action path these per-step settings replace the action transaction's own server timeouts. If the
    client-side bound then abandons the transaction, the statement keeps running on the server, and keeps the row,
    until the 5 s (or 30 s) timeout.
  - In the action path the company row is taken at the start of the action transaction (`lock_scope`), not when
    `apply_on` starts. r3 does not say what `locked_at` is there.
- Consequence: the defect of `10B-P05-D1-R2-F2` remains whenever a late step meets contention, which is when the
  database is busy and steps are already slow. The new competing test, written as "held to the deadline", would
  pass while this is open.
- Suggested decision:
  1. One hard end for the hold, for example `locked_at` + 1.75 s, with the step deadline at 1.5 s inside it. In the
     action path `locked_at` is the action transaction's start.
  2. Inside an apply, every step's `lock_timeout` and `statement_timeout` are at most what remains to the hard end,
     including the owners that set their own (channel edit, agent publication); expiry is the existing busy answer.
     The record and commit run inside the same end.
  3. The competing test holds the row to the hard end, not the deadline, with the renewal started just after the
     apply takes the lock, and a second case where a late step waits on a held row and the apply gives up in time.

## 10B-P05-D1-R3-F2 — The p03 timing test cannot pass at 1.5 s, and 512 operations do not fit in 1.5 s

- Kind: actionable. Severity: **low**. Inspection and p04's records. Answers the second question.
- Tests that use the constants: `blueprint_plan_refuses_more_operations_than_the_plan_bound`
  (`plan_tests.rs:1085-1099`) builds `MAX_PLAN_OPERATIONS + 1` members and follows the constant.
  `blueprint_apply_competing_past_the_deadline_refuses_before_the_next_step` subtracts `APPLY_DEADLINE + 1 s` and
  follows it. `plan_tests.rs:846` plans 300 removals, under 512. I found no other test with a plan over 512.
- The one that breaks: `blueprint_apply_timing_a_three_hundred_member_replacement_stays_inside_the_deadline`
  (`blueprint_apply_tests.rs:847-882`) applies 300 removals and requires success under `APPLY_DEADLINE`. Recorded
  times: 1.3 s alone on a quiet server, 9.07 s alone on a shared one, and `Deadline` refusals against 10 s in suite
  runs (p04 `agent-review-findings.md:386`, p04 `TASK.md:528`). At 1.5 s it fails in the full suite, and CI runs
  the full suite.
- The same figures say what the cap means: about 4 ms a removal at best, so 512 operations need about 2.2 s. A
  plan between roughly 350 and 512 operations previews clean and can never be applied; under load the deadline
  is reached far earlier.
- Suggested decision: size the timing test from a measurement (a count whose time alone is a small fraction of
  1.5 s) and keep it out of parallel load, or assert the ratio rather than the absolute; choose the cap so that a
  plan at the cap applies alone inside the deadline (128 to 256 by these figures), and record the figure. During
  B1, run the blueprint apply tests together once to see which multi-agent applies now meet the deadline under
  suite load.

## 10B-P05-D1-R3-S1 — Two residual effects to write down

- Kind: optional. Inspection.
- A renewal that queues behind a second waiting company write (another apply, for example) waits for both holds.
  Rare; worth a sentence in `10B-C006` so that p07 does not read "under 2 s" as covering queued writers.
- A `Deadline` refusal inside an approved `apply_blueprint` is a committed receipt for that invocation, so the
  approval is spent and the Builder must propose again (in parts). Say so in the prompt and the p06 docs.

## Resolution updates, round `10B-P05-D1-R4` (appended; originals above are unchanged)

Rechecked decision `10B-P05-D1` r4, TASK.md `a71104b1855c0376d6125c748de6f7ae7a29be28db43db01cf2c04b2d9b201c0`,
coordination r12 (notice `10B-C006` r2), README decision 9 as reworded.

- `10B-P05-D1-R3-F1`: **fixed as a decision** (D1.4a r4): hard end `H = locked_at + 1.75 s`; `locked_at` defined on
  both paths (the action transaction's start there, and `H` also inside that transaction's end less 250 ms); every
  lock and statement timeout inside the apply capped at `H − now`, owners' own budgets included, the record and
  savepoint release too; the action transaction's timeouts are no longer lengthened; competing tests (a) and (b)
  as asked. With it `10B-P05-D1-F1`, `-R2-F1` and `-R2-F2` are closed at the gate; the code is B1's to show.
- `10B-P05-D1-R3-F2`: **fixed as a decision**: the cap from a B1 measurement, recorded in TASK and `10B-C006`; the
  timing test resized and timed only in a serial invocation; tests that meet the deadline under load are resized.
- `10B-P05-D1-R3-S1`: taken (`10B-C006` r2 items 5 and 6).

## 10B-P05-D1-R4-S1 — Three points for B1 (optional; none blocks the gate)

- Kind: optional. Inspection of the r4 text.
- The timing test at the cap takes about 0.75 s alone by construction, and suite load has multiplied apply times
  several times over (p04 records). "In the parallel suite it asserts only correctness" therefore has to mean it
  does not require the apply to succeed there: mark it `#[ignore]` and run it with `--ignored` in the serial step,
  or accept `Deadline` as an outcome in the parallel run. Otherwise it stays the flaky test it is today.
- Competing test (a) leaves the renewal about 250 ms after `H` for its own locks and update. Under suite load that
  may not be enough, and a failure there would be the test's load, not the design. Run (a) in the same serial
  invocation, and if it is tight even alone, that is the signal to lower `H` and the step deadline rather than to
  loosen the test.
- The cap rule takes the costliest kind. If agent creation with bindings costs tens of milliseconds, the rule
  gives a cap of 16 to 32, which would refuse ordinary member lists that apply in a fraction of the deadline. If
  the measurement lands below about 64, bring it back as a decision (for example the cap from the commonest kind,
  with the deadline as the guard for costly ones) instead of applying the rule as written.
- `10B-C006` r2 contract item 2 still reads 512 beside item 4's "provisional"; replace the figure when B1 records
  the measured one.

## Round `10B-P05-D1-R5` (decision r5: D1.9 cost budget, D1.10 hold limits for test builds)

Rechecked at TASK.md `d855e718c0cc052229271008679fba0acb9974812f9050e09c8939f54629512a`, coordination r13 (notice
`10B-C006` r3). `10B-P05-D1-R4-S1` is taken: the cap came back as a decision, the timing test is `#[ignore]`d.
The three findings below are low; none blocks the gate, and each is to be shown at the B1 batch review.

## 10B-P05-D1-R5-F1 — `HoldLimits::SUITE` must not be reachable from a production build

- Kind: actionable. Severity: **low**. Inspection. On "does a suite-only relaxation meet the raised-limit rule":
  yes, on this condition and the next finding's.
- Evidence: D1.10 puts the limits on `ProvisioningDeployment`. Production builds it in two places
  (`src/infra/workflow.rs:349`, `src/adapters/http/routes/onboarding.rs:577`); tests build it directly in at
  least seven more besides `test_support::provisioning_templates()`. r5 says which constant each side "uses", not
  what stops the 30 s one from being passed in production.
- Consequence: a 30 s hold in production is the defect of `10B-P05-D1-R2-F2` at three times its original size,
  and no test at `PRODUCTION` would notice, because those tests name the constant themselves.
- Suggested decision: `SUITE` exists only under `cfg(test)`; `ProvisioningDeployment::new` takes no limits and
  uses `PRODUCTION`, with a `cfg(test)` setter for the suite; B1 states what the direct test constructions get.

## 10B-P05-D1-R5-F2 — Hold test (a) in the parallel debug suite is not "bounds, not throughput"

- Kind: actionable. Severity: **low**. Inspection and the repository's own calibration record.
- Evidence: after a hold to `H` = 1.75 s, the renewal has about 250 ms of its 2 s attempt for its own locks and
  update. `scripts/lease-budget.sh` (header, calibrated 2026-10-10, debug, serial) records `lease.renew` work of
  up to 310 ms. p04 records show database work several times slower under suite load.
- Consequence: (a) either fails intermittently in the parallel suite, or passes only because the test's hold is
  shorter than `H`. In the first case people learn to ignore it; in the second it guards nothing. And if 250 ms
  is tight in debug alone, the production margin is thinner than `10B-C006` item 1 says.
- Suggested decision: run (a) and (b) in the serial invocation with the timing test (R4-S1 said so for (a));
  record the renewal's measured margin after `H`, debug and release; if it is under about half of what is left,
  lower the pair (for example 1.25 s / 1.5 s) rather than loosen the test.
- The same arithmetic applies to B2: an `apply_blueprint` that creates one agent with a desk takes about 0.6 s in
  debug alone, inside an action transaction that can never exceed 2 s (`attempt_bound`), and `SUITE` cannot
  lengthen that. B2's tests of an agent creating an agent need the serial step or a smaller plan; say which.

## 10B-P05-D1-R5-F3 — The user chose "apply in parts" at 512 operations; the result is about eight agents

- Kind: actionable. Severity: **low**. Inspection of the decision trail.
- Evidence: TASK "User decision" and README decision 9 record the choice against a 512-operation cap. D1.9 gives
  about 8 new agents with a desk and a responder per apply (344 of 384 units). By the release log the trio costs
  100 to 124 ms, not the 86 ms the weights give, so eight take about 0.8 to 0.9 s.
- Consequence: an exported unit with nine agents no longer applies to a new company in one step, for a person or
  for the Builder. That is a different product limit from the one the user was shown.
- Suggested decision: put the figure to the user before B1 closes, with the alternative recorded: nearly all of
  the cost is compiling inside the hold (2 ms against 90 ms per operation), so compiling before the company row
  is taken and only comparing and inserting under it would lift the limit about tenfold. That is a p07 or
  follow-up item if the user wants it, not p05 work.

## 10B-P05-D1-R5-S1 — Optional points

- Kind: optional.
- **Weights.** Three of 28 kinds were measured. Of the weight-20 class only the create path was; `UpdateAgent`,
  `CreateProcedure`, `UpdateProcedure` and `SetUpOwnDesk` were not, nor `ArchiveUnit` on a unit with contents,
  whose cost follows the contents and not the kind. Add one of each to the measurement test and record them. A
  kind whose cost depends on data stays guarded by the deadline only; say so beside the weights. The classes and
  the exhaustive match are right.
- **Release CI step.** It is a second full build of the library with tests, in release, in the `verify` job, and
  it roughly doubles what `rust-cache` stores. What it proves is an absolute time on the CI runner, which is
  neither the calibration machine nor production. The repository's precedent (`scripts/lease-budget.sh`) is a
  debug, serial gate with a calibrated share. A debug gate on the measurement test (each kind's per-operation
  time within a recorded debug figure) would catch the same regression, a kind becoming costlier, for a fraction
  of the build. Either is acceptable; if the release step stays, expect its first CI run to need calibration, and
  record now that calibration means lowering `MAX_PLAN_COST`, never the hold.
- **Wording.** README decision 9 still says "a measured operation cap"; `10B-C006` item 2 still carries 512.
  A comment in `blueprint_hold_tests.rs:67` names `MAX_PLAN_OPERATIONS`.

## Round `10B-P05-D1-R6` (decision r6: a cancel at `H`)

Rechecked at TASK.md `e3404d511b914d7f9f3b81ffa17e59d6f3fc8232eb6e5220dfbc8dd3c8e10a74`, coordination r14 (notice
`10B-C006` r4), `logs/10B-P05-B1-hold-debug.txt`. The evidence is accepted: timeouts count per statement, the
blocked step ended 147 ms past `H`, and item 2 of D1.4a r4 is not met by per-step settings. A cancel is the right
kind of remedy and the ruled-out list is right as far as it goes. Dispositions of R5: `-F1` taken (`cfg(test)`,
`10B-C006` item 8), `-F3` taken (user decision 2026-11-30, item 9), `-F2` figure recorded for debug (237 ms left),
release figure still due with B1.

## 10B-P05-D1-R6-F1 — One cancel at `H` does nothing when the backend is idle, and the apply's costliest work is done while it is idle

- Kind: actionable. Severity: **medium**. Inspection of the decision against r5's measurement.
- Decision under review: item 2a.1, "sleeps until `H`. If still armed then, it runs `pg_cancel_backend`", and
  2a.2, "a cancel that reached the backend while it was idle is discarded by Postgres".
- Evidence: both statements are true, and together they are the gap. By r5's measurement nearly all of a costly
  step is compiling in the application (about 90 ms an agent in release, 430 ms in debug) with the backend idle in
  the transaction. A watchdog that fires during that time is discarded. The step then sends its remaining
  statements after `H`, each under a cap computed when the step started, and r6's own evidence shows what those
  caps allow. The third unit test in r6 ("fires while its backend is idle … leaves the next statement
  unaffected") asserts exactly this behaviour.
- Consequence: the hard end holds only when a statement happens to be running at `H`. For the kinds that make
  applies long, it usually is not.
- Suggested decision, the simpler bound asked for: do not arm anything. Run `planned_on` under
  `tokio::time::timeout_at(H, …)`. When it elapses the apply itself, in line, sends the cancel on a second
  connection, waits for it to return, and then uses the transaction again, which first drains the cancelled
  statement's error; the outcome is `Deadline`.
  - A step that is compiling at `H` is dropped at its next await and sends nothing more, so the idle case is
    covered, which no cancel can do.
  - There is no flag, mutex or task: the cancel is sent only by the apply, only after it has stopped sending, so
    it can meet a running statement of this apply or an idle backend, and nothing else.
  - What it rests on, to be shown by the same tests: that sqlx 0.8 leaves a connection usable after a query
    future is dropped (it reads the pending response before the next command) and that the dropped savepoint is
    rolled back first; I did not verify either in sqlx's source. The author's objection to a client-side timeout
    ("the statement keeps running") is answered by the cancel that follows it.
  - If the watchdog is kept instead, it must cancel repeatedly from `H` until disarmed (every 50 ms, say), so that
    a statement started after `H` is also ended. That keeps every race below and adds a loop.
- Either way test (b) needs a second case: `H` passes while the step is in application code (a compile, or an
  injected pause between two statements), and no statement of the apply completes after `H`.

## 10B-P05-D1-R6-F2 — A watchdog outlives an apply that is dropped, and its cancel then goes to whoever has the connection

- Kind: actionable. Severity: **low** (falls away if `-R6-F1`'s inline form is taken). Inspection.
- Evidence: 2a.2 disarms "before any statement after `planned_on`". An apply future can also be dropped: the HTTP
  client goes away, or on the action path supervision drops the handler (`supervise.rs:63-66`, routine on a lost
  lease). r6 names no disarm for that. The pooled connection is rolled back and reused; the pid is the same.
- Consequence: within 1.75 s of the hold's start the watchdog cancels a statement of an unrelated request,
  possibly another company's. It is an error and not a wrong write, but it is unexplained and lands in lease code
  as a database timeout.
- Suggested decision (watchdog form only): the guard disarms on drop (flag under a `std` mutex, then abort), and
  the cancel is conditional on the transaction: `SELECT pg_cancel_backend(pid) FROM pg_stat_activity WHERE pid =
  $1 AND xact_start = $2`, with `xact_start` read when arming. A test drops an armed apply, reuses the
  connection, and sees no cancel.

## 10B-P05-D1-R6-S1 — Notes on the cancel itself (optional)

- Kind: optional.
- The arm/disarm reasoning in 2a.2 is sound as far as I can take it by argument: `pg_cancel_backend` returns after
  the signal is sent, the backend's handler runs before it can read another command, and a cancel pending while it
  reads a command is dropped. A cancel landing in the instant between the end of one statement and the start of
  the read can at worst abort the open savepoint, which fails the apply with nothing kept. Every misfire fails
  closed.
- The cancel takes its connection from the pool the apply is using, with 100 ms to get one. Under the load that
  makes applies slow, that pool is the thing most likely to be short. The warning is the right answer; count it
  in the metrics p07 looks at.
- It assumes the application's role may signal its own backends (same role: yes) and that the pid is the server's
  (true for direct connections, not behind a transaction-pooling proxy). One sentence for p06's deployment notes.

## Round `10B-P05-D1-R7` (decision r7: the apply stops itself at `H`, then cancels; archive and restore weights)

Rechecked at TASK.md `ec9b22f592f5f44ff36f…` (full value in `logs/10B-P05-D1-R7-inputs.sha256`), coordination r14.

- `10B-P05-D1-R6-F1`: **fixed as a decision** (D1.4a r7 item 2a): `timeout_at(H)`, an in-line bounded cancel,
  settle, roll back, `Deadline`; test (b2) for the application-code case and a reuse check. The sqlx statements
  hold in 0.8.6's source as I read it: `wait_until_ready` flushes and reads to each pending `ReadyForQuery`
  (`connection/mod.rs:85-99`), `ping` is a `Sync` plus that wait (`:176-185`), a dropped nested transaction queues
  its rollback and lowers the depth (`transaction.rs:73-80`, `:92-96`).
- `10B-P05-D1-R6-F2`: **closed**, nothing is armed. `10B-P05-D1-R6-S1`: taken.
- `10B-P05-D1-R5-S1` (weights): taken for archive and restore; `UpdateAgent`, `CreateProcedure`, `UpdateProcedure`
  measured at or under 20.

Two low findings, due at the B1 batch review; neither blocks the gate.

## 10B-P05-D1-R7-F1 — One cancel can miss the statement it is meant for; cancel until the connection answers

- Kind: actionable. Severity: **low**. Inspection of item 2a.3 and 2a.4 against sqlx's source.
- Evidence: two orderings leave a statement running after the single cancel.
  - The future is dropped after a statement's bytes were queued but before the flush finished. The backend is
    idle, the cancel is discarded, and `ping`'s `wait_until_ready` then flushes those bytes (`mod.rs:86-88`): the
    apply itself sends the statement after `H`.
  - The bytes are on the wire but the backend has not begun the statement when the cancel arrives. Postgres
    discards a cancel while it is reading a command, then runs the statement.
  In both the settle step waits, unbounded by `H`, for a statement that may block until its per-step cap.
- Consequence: narrow (one statement, a window of a network exchange), but it is the same overrun r6 measured,
  and item 2a's claim is that it cannot happen.
- Suggested decision: settle as a loop: cancel, then `ping` under a short timeout (50 ms, say); if the ping does
  not answer, cancel again; a few rounds, then give up to the per-step cap with the existing warning. A dropped
  `ping` is safe for the same reasons the dropped statement is.

## 10B-P05-D1-R7-F2 — What follows `H` has to fit the renewal's margin, and test (b) allows all of it

- Kind: actionable. Severity: **low**. Inspection.
- Evidence: after `H` (1.75 s) come the cancel (acquire and call "bounded at 100 ms"), the settle, the savepoint
  rollback and the caller's rollback before the company row is free. A renewal that began when the row was taken
  has 2 s in all and needs its own work after the row: 10 ms in the serial debug run, up to 310 ms in
  `scripts/lease-budget.sh`'s record. Test (b) asserts `released < 2 s`, which passes with nothing left for the
  renewal.
- On the action path the same steps, then the refusal receipt and the commit, must fit the 250 ms between `H` and
  the action transaction's own bound; if they do not, the dispatch is not applied and the job retries the same
  apply.
- Suggested decision: state the budget in D1.4a (`H` + cancel + settle + rollback + the renewal's work ≤ 2 s) and
  choose the numbers to fit it: an earlier `H` (1.5 s with the deadline at 1.25 s) or a tighter cancel bound. Test
  (b) and (b2) run a renewal as (a) does, or assert release by `H` plus a stated allowance well under 250 ms. B2
  sets the action path's `H` from what the receipt and commit need, and records the measured figure.

## 10B-P05-D1-R7-S1 — Optional points

- Kind: optional.
- **`SetUpOwnDesk` at 20.** Asked: I would not keep it. It measured about 0.8 ms per cost unit against 2, so the
  weight is two and a half times the cost, and it more than halves how many units with a desk fit one apply, in a
  budget the user already found tight (R5-F3). 12, as for restore and archive, still leaves a margin. If the
  release figures are distrusted because of the load, decide it at the final gate's re-measurement rather than
  now.
- **Archive surcharge.** It counts desks and placed agents. If descendant units are archived in the same step,
  count them too (3 each, as a unit create), or record a measurement that shows they are cheap.
- **The archive that is too large.** "Archived from the product's archive action, whose transaction has no apply
  hold" is true, and that transaction holds the same company row for as long as it runs. It is not plan 10's
  code, but it is the mechanism of `10B-P05-D1-R2-F2`. One sentence in `10B-C006` for p07: other company-row
  holders are not bounded by this plan.
- **Connection after a `Deadline`.** The reuse test should run a statement that was not prepared before on that
  connection, since the drop may have interrupted a prepare. On the product path, closing the connection instead
  of returning it to the pool would make the question moot.
- **Fastest of three under load 15 to 19** is acceptable given the re-measurement at the final gate and the rule
  that calibration only lowers the budget.

## Round `10B-P05-B1-R1` (batch B1 at gate r7; digest `84a231d6affdbc05e90c4fb432b3989daf00fd0d63f7c56d3bd43855874eec33`)

Dispositions of what was due here:

- `10B-P05-D1-R5-F1`: **fixed**. `SUITE`, `HoldLimits::new` and `with_suite_hold` are `cfg(test)`
  (`blueprint_apply/hold.rs:48-58`, `workflow/provisioning.rs:206-210`); `ProvisioningDeployment::new` sets
  `PRODUCTION` (`:201`); only `test_support.rs:830` selects the suite hold.
- `10B-P05-D1-R5-F2`: **fixed**. Timed tests are `#[ignore]`d and run serially by
  `scripts/blueprint-hold-budget.sh`; the renewal's margin is recorded (485 to 499 ms left, debug, serial). The B2
  half (agent-path tests in debug) stays due at B2.
- `10B-P05-D1-R5-S1`: taken (per-kind measurements, a debug gate instead of a release CI step, wording).
- `10B-P05-D1-R7-F1`: **fixed** as rounds of cancel and bounded settle (`hold.rs:149-162`); one remainder,
  `10B-P05-B1-R1-F1`.
- `10B-P05-D1-R7-F2`: **fixed**. 1.25 s / 1.5 s (`hold.rs:18-20`); (b) and (b2) assert the row free before
  end + 190 ms. One remainder, `10B-P05-B1-R1-F4`.
- `10B-P05-D1-R7-S1`: taken (`SetUpOwnDesk` 12, descendant units counted, `10B-C006` item 11, the reuse check
  runs a statement never prepared).

## 10B-P05-B1-R1-F1 — A cancel abandoned at 50 ms can still be delivered, later, to whatever that backend is doing

- Kind: actionable. Severity: **low**. Inspection.
- Evidence: `Backend::cancel` (`blueprint_apply/hold.rs:164-171`) runs `SELECT pg_cancel_backend($1)` on a pool
  connection under `timeout(CANCEL_BOUND)`. When the timeout wins, the future is dropped with the query already
  on the wire, or still in that pool connection's write buffer, which the connection's next user flushes
  (sqlx `wait_until_ready`, the behaviour this design relies on elsewhere). Nothing ties the cancel to the
  apply's transaction: the target is a bare pid.
- Consequence: the cancel arrives after the apply has gone on. Inside the same transaction that is the savepoint
  rollback, or on the action path the refusal receipt or the commit, each of which fails closed. After the
  transaction it is the next request that the pool gives this connection, possibly another company's, which sees
  an unexplained cancelled statement. The 50 ms timeout fires exactly when the server is slow, which is when the
  late delivery is likely. This is `10B-P05-D1-R6-F2`'s exposure in a smaller form.
- Suggested fix: read the transaction's start with the pid (`SELECT pg_backend_pid(), now()` inside the
  transaction) and send `SELECT pg_cancel_backend(pid) FROM pg_stat_activity WHERE pid = $1 AND xact_start = $2`.
  A late cancel then finds another transaction and does nothing. A test: a cancel issued for a finished
  transaction's pid and start leaves a statement on that connection alone.

## 10B-P05-B1-R1-F2 — The hold gate passes when it runs nothing

- Kind: actionable. Severity: **low**. Inspection. AGENTS.md: a raised limit must leave something that fails.
- Evidence: `scripts/blueprint-hold-budget.sh` is one `cargo test … -- --ignored --test-threads=1 blueprint_apply_hold_
  blueprint_apply_timing_`. It succeeds with "0 passed" if the names drift from the filters. Each hold test begins
  `let Some(f) = Departments::new().await else { return; }` and the timing test returns when `measure` is `None`
  (`blueprint_hold_tests.rs:253-255`, `:337-339`, `:388-390`), so without a database they pass having measured
  nothing. `scripts/lease-budget.sh` guards the same risk with `REQUIRED_OPS`.
- Consequence: `HoldLimits::SUITE` is the raised limit, this script is the only thing that holds production's,
  and it can go green empty.
- Suggested fix: the script checks its own output: the four test names each `... ok` and the measured lines
  present (the `blueprint_apply hold:` and `blueprint_apply timing:` prints), else it fails. In this script a
  missing database should fail, not skip.

## 10B-P05-B1-R1-F3 — Two operations change the run's own agents without `blueprint.self_change`

- Kind: actionable. Severity: **low**. Inspection against D1.3 r2 ("role assign/clear naming a frozen agent",
  "Place/Unplace, unit membership").
- Evidence, `plan/agent_rules.rs:61-86`:
  - `CreateUnit` carries `lead: Option<PrincipalId>`, an existing principal resolved from the document
    (`plan/units.rs:192-229`), and the product's create-with-lead assigns the role. A selected agent named as the
    lead of a new unit is a role assignment, and `changes_selected` has no arm for it; the separate `AssignRole`
    is suppressed for that case (`plan/roles.rs:76`).
  - `ArchiveUnit` removes the placements and desks of everything in its subtree (it is why the cost counts
    "placed principals"). An agent's document may archive its own target (`plan/units.rs:115`, only the company
    root is excluded), which can be the run's unit or a unit that holds a selected agent. No arm.
- Consequence: the rule's purpose, that an approved plan cannot rearrange the agents the running step froze, has
  two ways round it. Both still need a person's approval and the approver's authority.
- Suggested fix: `CreateUnit` with `lead` in the selected principals is `self_change`. For `ArchiveUnit`, refuse
  for agent origin when the unit is the run's unit or an ancestor of it; if the plan inputs already list the
  subtree's placed agents, also when one is selected, otherwise say in TASK that this part is left to the
  approver. A rule test for each.

## 10B-P05-B1-R1-F4 — Test (a) proves a shorter hold than tests (b) and (b2) allow

- Kind: actionable. Severity: **low**. Inspection of the tests.
- Evidence: (b) and (b2) accept a row freed up to `end + after_end()` = 1.69 s
  (`blueprint_hold_tests.rs:279-281`, `:371-374`). (a) holds only to `end` = 1.5 s
  (`workflow/blueprint_hold_renewal_tests.rs:62-68`). The 190 ms between them rests on the constant
  `RENEWAL_WORK` = 310 ms copied from `lease-budget.sh`'s header, not on a run.
- Also: gate r7 said (b2) "checks that no statement of the apply ran after `H`". It asserts the refusal, the
  times and that nothing was kept, which the rollback gives in any case. TASK's mapping does not claim more, so
  this is a stated-versus-built difference to record, not a false claim.
- Suggested fix: (a) holds to `end + after_end()`, the worst that (b) permits, and asserts the renewal still
  renews; then the three tests are coupled by a run. Record the (b2) difference in TASK "Not proved".

## 10B-P05-B1-R1-S1 — For B2 (optional here)

- Kind: optional.
- `bound_statements_on` sets `lock_timeout` and `statement_timeout` with `set_config(…, true)` inside the
  savepoint. A rollback restores the caller's values; a release keeps the last ones, which may be a few
  milliseconds. On the product path that is the operation reset and the commit (`mod.rs:128-131`, `:77`): a
  success at the very end then fails with a database timeout, closed. On the action path it is the receipt and
  its commit. B2 should reset the bounds after a successful `apply_on`.
- `proposer_label` has a 255-byte CHECK; B2 supplies it and must bound it, or an approved apply fails at the
  record.
- A `Deadline` on the action path returns after cancel and settle rounds of up to about 200 ms; B2's `H` there
  must leave that plus the receipt and commit inside the action transaction's bound (`10B-P05-D1-R7-F2`, second
  half).

## Resolution updates, round `10B-P05-B1-R2` (digest `14c266e0c16d9158bbf1c17da7546e52909f351af8c903bd73d0dcb9a396f2f1`)

- `10B-P05-B1-R1-F1`: **fixed**. `Backend {pid, transaction_start}` is read from `pg_stat_activity`
  (`blueprint_apply/hold.rs`, `Backend::of`) and the cancel filters on `pid` and `xact_start` (`Backend::cancel`).
  `blueprint_apply_hold_a_late_cancel_spares_the_next_transaction` shows both halves; it passes in my run.
- `10B-P05-B1-R1-F2`: **fixed**. The script requires the four named tests, 12 timing lines and 3 hold figures;
  the negative run with 13 required exits 1 (`logs/10B-P05-B1-R2-hold-budget-negative.txt`); the real run has
  4 passed, 12 timing lines (`logs/10B-P05-B1-R2-hold-budget.txt`).
- `10B-P05-B1-R1-F3`: **fixed**. `CreateUnit` with a selected lead is `self_change`; `archives_own_unit` refuses
  the run's own unit. The new rule test passes in my run.
- `10B-P05-B1-R1-F4`: **fixed**. `HoldLimits::after_end()` is the one allowance; (a) holds to `end + after_end()`
  and renews; the (b2) difference is recorded under "Not proved".
- `10B-P05-B1-R1-S1`: taken in part (bounds restored after a successful `apply_on`, `mod.rs`); the rest is listed
  for B2.

## 10B-P05-B1-R2-S1 — Two small points (optional)

- Kind: optional.
- An agent's plan may still archive a child unit that holds one of the run's selected agents; only the run's own
  unit is refused. I offered that as acceptable if TASK says it is left to the approver; TASK says a child's
  archive is accepted but not why. One sentence, or carry it to B2's prompt text.
- The second half of the late-cancel test depends on a cancel landing inside `CANCEL_BOUND` (50 ms) in the
  parallel suite. If it ever flakes under load, that is the test's bound, not the design; move it to the serial
  gate then.

## Round `10B-P05-B2-R1` (batch B2; digest `d77d3c2a4209b0e5c6863e03d8fcdaa9752f6dedde8ab4beda19bd3830515bac`)

Carried items: `10B-P05-D1-R5-F2` closed for the parallel suite (action-path tests apply one `UpdateUnit`);
`10B-P05-D1-R7-F2` second half and `10B-P05-B1-R1-S1` implemented (`Hold::within`, `ACTION_TAIL`, the label cut,
`set_server_timeouts` after `apply_on`), with the remainder in `-B2-R1-F1`. Trace items T2, T4, T8, T9 are now
covered by code I read and tests I ran; T10–T12 are B3's.

## 10B-P05-B2-R1-F1 — The hold's end on the action path is built but never run

- Kind: actionable. Severity: **low**. Inspection; TASK lists it under "Not proved".
- Evidence: an approved apply that reaches `H` inside the action transaction goes through code no test executes
  together: `Backend::stop_on` on the dispatch's connection, the savepoint rollback, `set_server_timeouts(until −
  now)` (`provisioning_blueprint_tools.rs`, end of `apply_blueprint_on`), the `Deadline` receipt, `live_window`
  and the commit inside what `ACTION_TAIL` (450 ms) leaves (`action_dispatch.rs`, `local`). B1's serial tests run
  `apply_on` on a plain transaction. `ACTION_TAIL` is an estimate (`hold.rs:31-33`), not a measured figure.
- Why it matters: if the tail does not fit, the attempt is ambiguous or fails, no receipt is kept, and the job
  retries the same apply, each time holding the company row to the end. It is also the only path on which the row
  stays held after `H` for a receipt and a commit, so B1's "free before end + 190 ms" is not shown for it; by the
  constants it can reach about 1.72 s.
- Suggested fix: one serial test in the hold gate: an approved `apply_blueprint` whose hold ends in a step (a
  blocked row, as test (b), or `HoldLimits::new` with a short end) returns a committed
  `blueprint.deadline` receipt, the dispatch result is `Committed`, a replay returns the saved receipt, nothing
  is kept, and the company row is free before `end + after_end()`. If that last assertion fails, shorten the
  action path's end rather than the allowance.

## 10B-P05-B2-R1-F2 — An apply that only waited spends its approval

- Kind: actionable. Severity: **low**. Inspection.
- Evidence: the action path's hold counts from the dispatch's start (`EffectWindow.started`,
  `Hold::within(window.started, …)`), which is before the transaction waits for its account and company locks in
  `authorize_on`. `planned_on` begins with `if !hold.bound_statements_on(tx) { return Deadline }`
  (`blueprint_apply/mod.rs`), and the first step is refused the same way once the deadline has passed. The
  refusal is committed as the invocation's receipt.
- Consequence: an approved apply queued behind another company write for about a second (a second apply, a
  person's edit) finds its hold used up, does no work, and commits `blueprint.deadline`. By `10B-C006` item 6 the
  approval is then spent and a person must approve the same proposal again. The message tells the Builder to
  apply in parts, which is the wrong advice.
- Suggested fix: when the deadline has passed before the first step starts, return the busy error instead of a
  refusal on the action path, so nothing is committed and the job's retry runs the same approved invocation
  again. Keep the committed `Deadline` for an apply that ran steps. A test: an approved apply behind a holder of
  the company row for 1.3 s leaves no receipt and applies on the retry.

## 10B-P05-B2-R1-S1 — Smaller points (optional)

- Kind: optional.
- The D1.8 refusal is returned as the tool's result with no receipt. A replay of the same step after a lost
  worker runs the check again and may answer differently (park instead of `blueprint.stale`). Harmless, since
  the same intent is evaluated again; worth a sentence in TASK.
- A rejection needs a continuation (`reopen_job`); at the limit (63) the reviewer's reject fails with the closed
  error instead of ending the step. Say what the reviewer sees, or let the reject fall back to the failing path
  there.
- `read_unit_blueprint` and `plan_blueprint` read at READ COMMITTED; TASK says so. `10B-C007` should carry the
  sentence too, since p06 documents the tools.
- `10B-C007` matches the code I read (names and arguments, the two reach codes, 63 KiB, `{bytes: n}`, the apply
  codes, key `agent:{invocation}`). Two additions: `blueprint.deadline` and `blueprint.operation_refused` are
  results the Builder will see and are not listed; and an agent whose binding of `apply_blueprint` is frozen
  without approval is refused as revoked at run time, which p06 should state for hand-written agents.

## Resolution updates, round `10B-P05-B2-R2` (digest `976594aa27f2bff2ccda72fda09d580f7c848b87f88ca2a30e55c2f2f54e892f`)

- `10B-P05-B2-R1-F1`: **fixed**. `blueprint_apply_hold_an_approved_call_ends_in_a_step_and_commits_its_receipt`
  runs park, approve and the re-executed call to the hold's end, asserts one committed receipt, nothing kept, and
  the company row free before `end + after_end()` (846 ms of 0.8 s + 190 ms in the author's serial run); it is in
  the gate script's required tests (`REQUIRED_HOLDS=4`). The receipt code is `blueprint.too_large`, not
  `blueprint.deadline` as I wrote in R1; that was my error about the name. The saved-receipt replay is left to the
  existing dispatch tests, which is acceptable.
- `10B-P05-B2-R1-F2`: **fixed**. The hold counts from `EffectWindow.locked`, set after `authorize_on` returns
  (`action_dispatch.rs:247-249`), still ending `ACTION_TAIL` before the attempt; `apply_blueprint_on` returns
  `busy()` when the deadline has passed before the first step, so nothing commits. Test
  `blueprint_tool_apply_that_only_waited_answers_busy_and_keeps_its_approval` passes in my run.
- `10B-P05-B2-R1-S1`: taken as records; `10B-C007` r2 items 7 to 9.

## 10B-P05-B2-R2-S1 — Notes (optional)

- Kind: optional.
- The measured action-path release used a test hold of 0.6 s / 0.8 s. At production limits the same tail follows
  a 1.5 s end; the tail measured (about 46 to 77 ms) fits the 190 ms allowance, but the production figure itself
  is inferred, not run. p07's re-measurement can include it.
- The renewal behind a whole hold had 303 ms left at load 9 against 485 to 499 ms at load 5 to 7: the gate is
  load-sensitive as its header says, so CI needs it on a quiet runner step.
- p03's `blueprint_apply_competing_a_holder_past_the_lock_bound_answers_busy_then_the_retry_applies` failed once
  under load and passes alone; it joins the timing-sensitive tests p07 should make serial.

## Round `10B-P05-D1-R8` (decision r8: D1.7 for B3; TASK.md `a7b206090a57b6c1b3e630f164a748f5c1573c940f4340d2c8c51c3dc14d0816`)

## 10B-P05-D1-R8-F1 — A literal role that does not resolve refuses the whole run at admission, not the one call

- Kind: actionable. Severity: **medium**. Inspection. It contradicts r8's stated failure mode and the premise
  the user was given.
- Decision under review: "An empty role, or one held by an agent, means no reviewer: the call answers
  `provisioning.approval_unavailable`"; item 2, "`lead` otherwise, including an unplaced agent (root …)"; the
  verification line "with an agent-held or empty lead it answers `approval_unavailable`, and nothing parks".
- Evidence:
  - Admission resolves every recorded role reference before the run exists:
    `agent_manifest/roles.rs` `role_edges_on`, `resolve_role(&facts.chain, reference.role, need).map_err(|kind|
    role_error(reference, kind))?`. `resolve_role` (`application/workflow/roles.rs:121-182`) returns `NoHolder`
    when no unit in the chain has the role, `WrongKind` when a holder is an agent and people are needed, and
    `NoDecider` or `Ambiguous` for a sponsor without exactly one decider. Each is a refusal of the run
    (`workflow.role_no_holder` and the like, recorded in `workflow_admission_refusals`).
  - The unit is not "root" for an unplaced agent: `role_binding::context_on` (`role_binding.rs:143-166`) takes
    `workflow_target_departments`, the agent principal's memberships and roles in live units. None gives
    `MissingDepartment`; two gives `Ambiguous`. Both refuse the run.
  - The role is looked for up the chain: the nearest ancestor that has any holder answers. So the approver may be
    a parent unit's lead, and an agent lead in the Builder's own unit is `WrongKind`, not "look higher".
  - `reviewer_resolution::resolve_on` (`:58-61`) also returns the `NoHolder` error, not "no reviewers", if it
    were reached.
- Consequence: an approving Builder in a unit whose chain has no human lead (a new unit before staffing, a unit
  led by an agent, including the Builder itself made lead by `create_agent`'s `role`), a Builder left unplaced,
  one placed in two units, or one in a goal unit without a single deciding sponsor does not answer at all: no
  read, no plan, no reply saying why. The person sees a refused message, not the tool error r8 promises.
- This needs a decision, and the user chose "unit role" on the description above. Options:
  1. Keep the literal role and say what really happens: every run of an approving agent needs a resolvable human
     holder. Then the copy action must refuse or warn when the role does not resolve, the refusal text must
     reach the person, C007 and p06 say so, and the r8 tests change to "the run is refused with
     `workflow.role_…`". Cheapest; the Builder is unusable until the unit is staffed.
  2. An optional role reference on an `approval` input: admission captures holders when the role resolves and
     records none otherwise, and `park` finds no reviewer and answers `approval_unavailable`. This gives the
     behaviour r8 describes. It changes the compiler's role facts and admission, shared code, and wants its own
     tests (an unresolved optional role admits; a resolved one is captured as today).
  3. The named-people parameter the user set aside.
  Put 1 and 2 to the user with the consequence of each.

## 10B-P05-D1-R8-F2 — Coverage the spec's focused checks name that neither B2 nor r8's B3 list has

- Kind: actionable. Severity: **low**. Inspection of `05-builder-agent-and-approval.md` "Focused checks"
  against TASK's B2 mapping and r8's list.
- Missing: the requester matrix with a mail-origin root run and a child run (`blueprint_tool_read_`); a plan gone
  stale after approval gives a refusal receipt and no effect (B2 tests staleness only before parking); a worker
  lost after approval and before commit leaves exactly one application; the agent-origin rules through the tool,
  one per rule (B1 has them at plan level; B2 has one through `plan_blueprint`).
- Suggested decision: add them to B3's list, or record for each why the existing test stands in for it.

## 10B-P05-D1-R8-S1 — Answers and smaller points (optional)

- Kind: optional.
- Callers: `provision_agent_workflow_on` is called only from `create_company_agent_on`
  (`company_agent.rs:91`), whose callers are the four listed plus none other (`:342` library copy,
  `onboarding.rs:231`, `provisioning_builder.rs:87`, `blueprint_apply/agents.rs:41`). I found no path that
  recomposes an agent's own workflow; `ReplyMode::agent_workflow` (`application/workflow/provisioning.rs:203`)
  is the desk composer.
- The `create_agent` tool cannot hand out the power: `agent_write` (`workflow/provisioning.rs:654-663`) refuses
  any name `ProvisioningKind::parse` knows, which now includes the three blueprint tools, and the plan's
  `provisioning_grant` rule uses `is_provisioning`, which lists all six. So an approving agent comes only from a
  person: the library copy, a person's blueprint, or onboarding.
- Item 2 keys on "created holding" the built-in. A person's blueprint that creates an agent with
  `apply_blueprint` therefore makes a second approving agent, with the role of its placement. Intended, but say
  so in C007.
- Item 3's "moving the agent … the role is looked up in the new unit" is true only through the chain walk; a
  `lead` literal in a goal unit, or `sponsor` in a standing one, usually ends as `NoHolder` and, by F1, a
  refused run.
- Item 5: the page computes a plan for the viewer on each view. Bound it as the product preview is bounded, and
  compute it with origin `Agent` from the recorded run so that the page and the apply agree on refusals.

## Resolution updates, round `10B-P05-D1-R9` (decision r9; TASK.md `dbbe5e856bf5d0c7705cf7006a89d232c6ca115cae2aa96a59bdc54f5cb75559`)

- `10B-P05-D1-R8-F1`: **fixed as a decision** (user's second choice: named people). Reviewers come from
  `/params/approvers`, principals only. The compiler collects role references only from literal reviewers
  (`compiler/roles.rs:48-66`, `collect_people` returns without a reference for a non-literal binding), so no role
  reference is recorded and admission cannot refuse the run over approvers. At park, any resolution failure and
  any listed person who is not an eligible member give `None` (`decision_approvals.rs:82-86`, `:141-148`),
  which B2 turns into `provisioning.approval_unavailable`; the run goes on.
- `10B-P05-D1-R8-F2`: **fixed as a plan**: each focused check has a test or a named stand-in. The child-run
  stand-in is acceptable because read, plan and the pre-check all take the requester from the same
  `requester_on`; the mail-origin case gets its own DB-backed test.
- `10B-P05-D1-R8-S1`: taken.

## 10B-P05-D1-R9-S1 — Points for B3 (optional; none blocks the gate)

- Kind: optional.
- `approvers_by` fails the whole list when one listed person is not eligible (`decision_approvals.rs:140-148`).
  With several approvers, one departure disables the apply for all until someone edits the list. That is today's
  rule for every approval; say it in C007 and p06, and have the unavailable message name the cause.
- `approvers` is a required parameter of the approving workflow. Any code that configures or reconfigures an
  agent's direct binding without going through the person's form (a lead change that re-points a binding, a
  blueprint's binding update, republication) must carry the existing value, or the binding stops validating.
  B3 should list those writers as B1 listed the timeout setters.
- The schema can say "principal with a uuid", not "a person of this company". A wrong id is caught at park
  (unavailable), not at configuration. If the binding command can check membership when it validates, the person
  editing the list learns at once; otherwise document it.
- The default approver is the creating person. For onboarding's insert, say who that is, or that onboarding
  creates no approving agent.

## Round `10B-P05-B3-R1` (batch B3; digest `c4858512b95f675a70c48650c8d430e0d0700ab197a274b41da7b1df123c5e14`)

Due items: the binding command validates params against the version's schema
(`application/workflow/binding/mod.rs:57`, `validate_params`), so `approvers` cannot be dropped or emptied;
the writer trace for an agent's direct binding is accepted as stated (I confirmed the creation side, not each
desk writer). `10B-P05-D1-R9-S1` items are taken. The stand-in for "copier removed" is sound: the copier is the
run-as, so the member-approver removal is the nearest case that can run.

## 10B-P05-B3-R1-F1 — The decision page shows live state of a unit to a reviewer who does not manage it

- Kind: actionable. Severity: **low**. Inspection.
- Evidence: `review_on` (`workflow/provisioning_blueprint_tools.rs`) builds `Reach { requester: viewer, … }`
  directly and calls `plan_on`; it never runs the management check that `reach_on` and `apply_on` run before
  anything about the target is read (p03 S2, D1.2). `blueprint_review::review`
  (`application/workflow/provisioning_blueprint_review.rs:117-128`) then puts each operation's whole JSON in
  `detail`, with only long texts cut to lengths. That JSON carries the current values: `from` of budgets,
  allowlists, run-as, short texts, and the principals of members and role holders the plan removes; the archive
  note lists agents by name. `blueprint_review_plans_the_proposal_for_its_viewer` shows a member with no
  management getting this plan, marked not permitted.
- Why it matters: with member approvers (D1.4 r2), a listed approver need not manage the unit, and every other
  path to this state requires it. The spec asks the page to show "the operations this reviewer could not
  perform", not the unit's current contents.
- Suggested fix: for an operation the viewer is not permitted to perform, show its kind and the names the frozen
  document already states, without `from` values and without the archive's agent list; or, if being listed as an
  approver is meant to grant this read, say so in TASK and C007 as a decision. A test for the member view
  either way.

## 10B-P05-B3-R1-F2 — The route's gate is the privacy boundary and has no test

- Kind: actionable. Severity: **low**. Inspection; TASK lists it as unproved.
- Evidence: `routes/workflows/decisions.rs:193-209` computes the review only when the view is not
  `payload_restricted`, is a `ProtectedAction` and is `waiting`. The adapter trusts that ("the caller has read the
  decision as `viewer`, which authorized them"). Nothing tests the route: a restricted viewer, or a settled
  decision, getting no plan.
- Suggested fix: one route-level test: a viewer whose payload is restricted receives the page with no "Proposed
  changes"; the listed reviewer receives it. Add the `omitted` case (a plan over `MAX_LISTING_BYTES` disables
  Approve) as a unit test of `review`, since `approvable()` depends on it.

## 10B-P05-B3-R1-S1 — Smaller points (optional)

- Kind: optional.
- `review_on` recognises the proposal by `operation_key == apply_blueprint` alone; `approves_as_actor` also
  checks the `Local`/`provisioning` target. Reserved tool names make the two agree today; using the one
  predicate would keep them agreeing.
- Approve is disabled for: stale, a refused plan, unavailable, any operation not permitted, anything omitted.
  That covers r8 item 5. It is a disabled button; a posted approval is still accepted and the apply then
  refuses, as the decision says. One sentence on the page for the not-permitted case helps a member who is told
  to approve something they cannot.
- The page plans as the viewer; the apply plans as the approver. They are the same person only for the one who
  approves, which is the case that matters; the digest shown is viewer-independent, so "stale" is the same for
  all viewers.
- Each page view and each form re-render runs a full plan read. Fine for a decision page; note it for p07 if
  the page is polled.

## Round `10B-P05-B3-R2` (digest `3234c6079575229b5e4967a092777bb1a60ded2f375ce9348cb0e095ebfd3986`)

Resolution updates:

- `10B-P05-B3-R1-F1`: **fixed**. A not-permitted operation has `detail = null` and no notes
  (`provisioning_blueprint_review.rs`, the loop in `review`); only its kind and its unit group remain.
- `10B-P05-B3-R1-F2`: **fixed**, with the stated remainder. `pages::shows_blueprint_review` is the one gate, used
  by the route and by the renderer; the gate test and the `group` bound test pass in my run. No HTTP request goes
  through `decisions::page`; accepted, since both callees and the predicate are tested.
- `10B-P05-B3-R1-S1`: taken (`approves_as_actor` in `review_on`).

## 10B-P05-B3-R2-F1 — An agent a blueprint creates with `apply_blueprint` is not approving

- Kind: actionable. Severity: **low** (it fails closed). Inspection, second pass. It contradicts r9 item 2 and
  `10B-C007` items 10 and 11.
- Evidence: `holds_an_approved_builtin` reads `write.tool_bindings` at creation (`company_agent.rs:125-132`).
  The blueprint's create passes a write with `tool_bindings: None` (`blueprint_apply/agents.rs:110`, `new_write`),
  calls `create_company_agent_on`, and only afterwards gives the agent its tools through `save_and_publish_on`
  (`agents.rs:53-66`). So `approving` is false for every agent a blueprint creates, whatever tools the document
  grants. r9 says "for a person's blueprint that creates such an agent, [the approver] is the applying person";
  C007 says "a person's blueprint can create a second approving agent". No test covers the case.
- Consequence: a Builder exported from one unit and applied elsewhere, or any agent a person's document gives
  `apply_blueprint`, holds the tool and can never use it: every call answers `provisioning.approval_unavailable`,
  and the message tells the person to name approvers on a binding that has no such parameter.
- Suggested fix: either the blueprint create decides `approving` from the document's tools (pass the resolved
  bindings, or the flag, into the creation so the own workflow is composed approving with the applying person as
  approver), with a test; or state that blueprints do not create approving agents, correct r9's record and C007
  items 10 and 11, and give the unavailable message that cause. The first matches the decision.

## 10B-P05-B3-R2-S1 — Second-pass notes (optional)

- Kind: optional.
- Prompt: "If it returns `blueprint.too_large`, the approval is spent" is true for the apply's deadline receipt
  but not for `too_large` from `plan_blueprint` or from the check before anyone is asked, where nothing was
  approved. "If apply_blueprint returns `blueprint.too_large` after an approval" would be exact.
- `archived_agents_on` runs one query per archive step; a plan is bounded by its cost, so this is bounded too.
  It is only shown for operations the viewer is permitted, after F1.
- `WorkflowServices::blueprint_review` builds a `PostgresBlueprintProposals` per call; cheap, and consistent with
  the read-only use.
- The `approvers` schema accepts upper-case hex in ids; selectors compare parsed uuids, so no effect.

## Resolution updates, round `10B-P05-B3-R3` (digest `735ed572dd864c78669e1b6428418b4c6841ac6e811d98bef6b008e245c5b7c4`)

- `10B-P05-B3-R2-F1`: **resolved as a record correction**, which the code supports. The agent draft save refuses
  to add a provisioning built-in (`agent_authoring/choices.rs:40`, "may only be kept or removed; they cannot be
  added"), so a person's blueprint that states `apply_blueprint` on a new agent is refused at `create_agent` and
  creates nothing; `blueprint_apply_by_a_person_cannot_grant_apply_blueprint` shows it and passes in my run. My
  suggested first option rested on a false premise (that such an agent could be created at all). The doc comment
  of `holds_an_approved_builtin` and `10B-C007` r5 items 10 and 11 now say that a library copy is the only way to
  an approving agent; TASK records the correction to r9 item 2. No diff remains in `blueprint_apply/agents.rs`,
  `onboarding.rs` or `provisioning_builder.rs` from the reverted attempt.
- `10B-P05-B3-R2-S1`: taken in part (the prompt's `too_large` wording).

## 10B-P05-B3-R3-S1 — Carried to p07 (optional here)

- Kind: optional.
- Plan and preview accept a document that grants a provisioning built-in to a new agent; apply refuses it at the
  step. For a person that is a clean preview followed by a refusal. The plan should refuse it with a code of its
  own (the agent-origin rule `blueprint.provisioning_grant` already exists; a person-origin refusal for a *new*
  grant would close the gap). Recorded by the author for p07.
- A consequence worth a line in p06's docs: a unit that holds a Builder copy exports with `apply_blueprint` on
  that agent; the export re-applies to the same unit (the grant is kept) but not to another company (the grant
  would be new). Removing the three blueprint tools from the document makes it portable.
- With this rule, `10B-C007` item 11's first sentence ("granting `apply_blueprint` to an existing agent …") can
  only describe a kept grant on an agent created before this plan; harmless, could be dropped.

## Round `10B-P05-PH-R1` (phase p05 combined check; digest `e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f`)

No actionable finding.

## 10B-P05-PH-R1-S1 — Notes for p07 (optional)

- Kind: optional.
- `agent_address_create_builder_places_the_agent_in_a_department`: I see no B3 path that could cause it. The
  `Conflict` text is the workflow adapter's general `conflict()` (`workflow/mod.rs:155`), which `local` returns
  when the fence is lost or `live_window` has closed, the same family as the `DatabaseTimeout` of the 2 s action
  bound. Each `create_agent` dispatch compiles and publishes an agent workflow inside that bound (about 0.4 s
  alone in debug by B1's measurement), so seven in a row under load 8 to 13 fit the pattern. B3 adds a constant
  `false` to that creation; B2 adds the `EffectWindow` and, only for a recorded invocation, one hint read. The
  disposition "unproven-green, carried to p07, not claimed unrelated" is the right one. The decisive check for
  p07 is the same test at base `964626c3` under the same load: if it fails there too, it is the bound and the
  test's size, and the fix is fewer dispatches per test or the serial step, not a higher bound.
- The decision page's plan is plain reads: `blueprint_plan.rs`, `blueprint_bindings.rs` and `blueprint.rs` hold
  no row-lock clause, and the review runs in `begin_http` (5 s bounds) and rolls back. It neither waits on nor
  delays a hold. A reviewer who opens the page while an apply holds the company row sees the state before that
  apply commits, and "stale" on the next view; the apply's own digest check is what protects the write.
