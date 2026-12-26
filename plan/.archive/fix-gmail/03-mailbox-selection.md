# 3. Match Gmail choices to the committed mailbox

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**FG03 · Mailbox eligibility.** Reuse FG01’s two-page journey and FG02’s
reviewed reply. This change governs suggestions and form construction.
The selection snapshot remains private to the server.

## Reproduce the broken selection

Use the [Gmail route journey](../../../src/adapters/http/routes/ui_integrations_gmail_reply_tests.rs)
to publish two active draft-capable connections A and B in the same company
and association. Give both the relevant tools and make both visible to the
actor. Run search and thread on A, then open
`GET /ui/workflow-runs/{run}/steps/{execution}?company_id=…`. Today
`choose_target` passes `None` for the authorization and `ChoiceTarget::link`
only compares Calendar evidence. The picker can offer B. Submitting that
choice fails the `prior.authorization == mail.google_evidence.authorization`
check in [google_selection.rs](../../../src/adapters/persistence/workflow/google_selection.rs).

Add `gmail_mcp_selection_mailbox_` tests that demonstrate the invalid link
and the existing admission refusal. Use the second install with a distinct
slug from `gmail_mcp_selection_g01_rebind_and_saved_replay`. Review the tools
needed on both connections, pin separate grants, and install the scripted
mailbox only once to preserve counters. Vary both OAuth subject and email
for different accounts. Reuse an existing connected account via
`discover_account` for the same-address case. Prove each binding independently
ready via its own evidence before comparing. Keep a working A → A control.

## Eligibility rule

Compare the complete [AuthorizationSnapshot](../../../src/domain/integrations/authority.rs)
from the committed source operation with the target's current reviewed
authorization. This includes the grant and account, app, client, host binding,
destination, policy and revision fields. Display labels can coincide. A token
refresh alone can preserve the snapshot. A different grant or reinstallation
cannot. Operation names differ across steps, so check the requested target tool
and its current review separately from snapshot equality.

| Source | Target | Additional condition |
| --- | --- | --- |
| Gmail search | `search_threads` | Offer the original binding shortcut only, with valid next token and original query |
| Gmail search | `get_thread` | At least one selectable thread |
| Gmail thread | `create_draft` | Eligible sender from that thread and a plain Gmail reply workflow |
| Calendar list | `list_events` or `get_event` | Preserve current Calendar pagination and inspection behavior |

The scheduling workflow keeps its direct start with explicit Calendar inputs.
A read-only Gmail connection cannot hand off to another draft grant. Explain in
[the guide](../../../docs/gmail-workflows.md) that a guided reply needs search,
thread, message and draft operations on the same draft-capable connection.
When none qualify, explain how to start a new selection on that connection.
Never silently switch accounts or convert a failed predecessor to direct mode.
The shortcut targets the original binding. Admission compares authorization,
query and cursor for `Page`. Preserve API starts on another binding when
its full authorization matches and it passes the other admission checks.
A workflow binding revision and a connection revision are separate. A new
workflow revision still needs its own fresh form and digest.

## Implementation order

1. **Carry trusted evidence inside the step read model.** In
   [gmail_runtime::step_result](../../../src/adapters/persistence/workflow/gmail_runtime.rs)
   use the `FrozenAction` already restored from the matching committed intent
   and receipt. Require a Gmail destination and compatible app/tool. Attach
   its boxed authorization to the internal `Search` and `Thread` variants of
   [gmail::StepResult](../../../src/application/workflow/gmail.rs), following
   `calendar::StepResult::List`. Update `runs/mod.rs::step`, `choose_target`,
   `page` and `pages/workflow_runs/step.rs::unrestricted_step_body`. Keep
   Message and Draft unchanged. Avoid exposing the snapshot through Debug.
   Keep the final `StepView` visibility projection. Only offer predecessor
   actions on a successful run to its original actor, matching `predecessor_on`.
2. **Filter before pagination.** In `WorkflowReads::list_google_binding_candidates`
   and [its SQL implementation](../../../src/adapters/persistence/workflow/reads.rs),
   pass a required source authorization for both products. Compare
   `selection.google_evidence->'authorization'` to its bound JSONB value on
   the same row as the requested tool. Keep tenant, active state, association,
   broker exclusion, keyset order and page-size-plus-one. Require a matching
   non-archived `workflow_definitions` row for the joined version's company
   and workflow **before** ORDER BY and LIMIT. Scope this predicate to the
   candidate query so ordinary management listings remain intact.
   The current `$8 IS NULL`
   branch also excludes mixed Calendar workflows for Gmail. Replace that sentinel
   with an explicit product check derived from the source destination. Retain the
   exclusion when Gmail authorization becomes non-null. Keep the existing
   bounded pagination for candidates whose live checks subsequently fail.
   Advance `gmail_after` from the last scanned item even when all are stale.
   Update [the port](../../../src/application/workflow/reads.rs) and both callers
   (`choose_target`, `calendar_choices`). No unbounded scan or new index.
3. **Recheck live target evidence.** Extend `BindingEvidence` in `google_selection.rs`
   with a server-only Gmail authorization alongside `calendar_authorization`.
   Use `#[serde(skip)]`. Derive it from the validated operations by destination
   and require agreement across mail tools. In `google_binding_evidence`
   use `matching_operations_on` with the already loaded bundle in place of
   bare `operations_on` so missing review rows cannot make a partial workflow
   look eligible. Share the active and non-archived check from
   [admission_binding::current_binding](../../../src/adapters/persistence/workflow/admission_binding.rs)
   over the already loaded state. Recheck it in `google_binding_evidence`
   after association authorization, including next-page shortcuts and
   copied GETs. Return no ready evidence for archived definitions. Keep
   saved configuration lookup independent and retain the locked archive
   check in `bindings::verify_selection` for fresh starts.
   Keep `evidence_on`'s resource, connection, selection and
   vault checks and its existing ordered reads within one transaction. In
   [runs/gmail.rs](../../../src/adapters/http/routes/workflows/ui/runs/gmail.rs)
   make `ChoiceTarget` compare the relevant product snapshot for every link,
   including the original binding's next-page shortcut. Check the revision,
   association, tool and current readiness as today. Skip stale candidates and
   propagate real database failures.
4. **Protect the selection page as well.** In `page` repeat the source/target
   comparison before building a form from `run_id` and `execution_id`. Reuse
   the same eligibility predicate for links and direct page requests. Retain
   visibility checks, recipient confirmation and the explicit combined-flow
   restriction. Return a safe stale-selection response for a visible mismatched
   target (409). Preserve the combined-flow 400 and hidden-resource 404.
   Use `visible_run`'s summary and the scoped `step_view` together. Reject a
   partial source pair. Filter message senders with `gmail::recipient` for both
   links and forms. A thread with no eligible sender offers no reply. A draft
   target needs both `get_message` and `create_draft` and no Calendar operation.
   Keep raw authorization out of HTML, URLs, API evidence and logs.
5. Keep `predecessor_on`, `verify_on`, saved-command replay and worker proofs
   authoritative. Continue verifying under existing locks even when the picker
   already applied the same comparison. Preserve explicit direct-ID starts.
   `submit` forwards the pinned form to `bindings::start_command`. The admission
   transaction authorizes association and resolves saved commands before
   locking fresh predecessor run and execution FOR SHARE. It checks actor,
   visibility, committed route and matching receipt. `verify_current` locks
   the target binding FOR SHARE. Run `verify_on`, reviewer and readiness
   checks before creating a run. Keep worker
   `check_saved_pin_on`, `gmail_runtime::prove_on` and approval and dispatch
   checks. No extra locks, provider calls or second POST authority path.

## Archived targets (GMR-04)

Add `gmail_mcp_selection_mailbox_archived_target` first. Archive updates only
the definition in [definitions.rs](../../../src/adapters/persistence/workflow/definitions.rs).
An active binding can still appear in the list and serve a form that fresh
admission refuses. Reproduce with two separately published thread definitions
on A, both linked from A’s committed search. Save the first URL and GET
it twice to obtain two rendered commands with distinct keys. Admit one and
leave the other unused. Before archive, clone more than 20 active bindings
of this target sorted before the control to catch filtering after pagination.

Use `Api::request` to POST `/workflow-definitions/{id}/archive` with the
current definition’s `expected_revision` (204). Assert the binding stays
active. On refresh only the eligible A target appears on page one. Submit
its form and drive the run to success. The archived URL returns
404 without a command. Submitting the unused form returns 404 for an
unselectable binding with no new run, job or call. Exact authorized retry
of the admitted key still redirects to its run (303), with no new job or
provider call. Repeat the archive check on the
original search binding with a valid cursor. Its shortcut disappears and
the copied next-page URL cannot yield a form. Recover by selecting another
ready workflow. Never reassign the old command.

## Acceptance and focused checks

- Exercise search → thread, next page and thread → draft with different
  accounts, two grants for the same address, and separate read-only and draft
  apps. Only exact matches appear. With more than 20 incompatible bindings
  sorting before one eligible target, the target appears on page one. Use
  `insert_earlier_bindings` with B’s binding and active rows, then clone A for
  the eligible cursor control with a disjoint range. Verify no omissions or
  repeats on the next page. Include an all-stale page with a valid next cursor,
  an empty thread list with a valid search cursor and no eligible sender.
- Rebind the original search before opening its next page. Revoke a grant
  between rendering and POST. Submit a mismatched URL and a direct API command
  carrying the wrong predecessor. Verify no new run, decision or provider call.
  Use B’s own valid digests and revision with A’s real execution so the wrong
  mailbox causes denial. Repeat after grant loss between admission and worker
  and after approval before write entry. Assert no additional effects. Reopen
  selection after restoring access. Replay an unchanged committed command while
  authorized and expect its saved run. Changed input conflicts. Revoked
  resource access denies replay. Exercise the existing concurrent rebind barrier.
- Check restricted viewers, a different actor, another company, the combined
  direct form and Calendar list/inspection. Confirm no authorization fields
  appear on the wire and the matching path still reaches one approved draft.

Use the [shared test procedure](README.md#how-to-verify-each-batch) with
new `gmail_mcp_selection_mailbox_` and its archived-target case individually,
plus existing `workflow_admission_binding_active_and_archived_selection`,
`workflow_binding_sql_archive_and_actor_revocation_after_preflight`,
`gmail_mcp_selection_g01_`,
`gmail_mcp_policy_frozen_slot_substitution_regrant_and_member_loss`,
`gmail_mcp_reply_g05_`, `vault_workflow_mcp_actual_authority_is_rechecked_after_each_preparation_wait`,
`gmail_mcp_selection_page_after_empty_first_result`,
`calendar_mcp_combined_gmail_thread_choices`,
`calendar_mcp_availability_calendar_only_worker` and
`calendar_mcp_availability_paging_caps_and_refuses_changed_queries`.
Include the shared SQL and runtime-role checks.

## Browser gate

The ignored Rust producer launches [the browser](../../../scripts/tests/gmail-batch3-browser.mjs)
against the authenticated server with Chrome, Playwright and vendored htmx
2.0.4. It loops over dark and light. Include [FG01’s scalar cases](01-search-contract.md#browser-scalar-boundary-gmr-05).
In FG03 seed the ineligible connection
and check its links are absent before choosing A. Keep the clearance-loss,
history, replay and fresh read rerun assertions. Require one Rust test and
both browser completions. Run the Node and Python checks separately.

```sh
cargo test --locked --offline --lib browser_gmail_batch3_reply_and_history_after_clearance_loss -- --ignored --list
scripts/test-network-isolation.sh cargo test --locked --offline --lib browser_gmail_batch3_reply_and_history_after_clearance_loss -- --ignored --show-output
node --test scripts/tests/workflow-runs.mjs
python3 scripts/integration-boundary.py
python3 scripts/check-integration-docs.py
```
