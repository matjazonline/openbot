# 3. Read a selected message and save a Gmail reply draft

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Failure to reproduce first

Add `gmail_mcp_reply_middle_message_through_worker`. Use a synthetic thread T
containing A, B and C with different senders and bodies. Select B from the rendered
thread, confirm `ben@example.test` and request a reply. The baseline
[vault journey](../../../src/adapters/persistence/workflow/vault_gmail_journey.rs#L137-L335)
publishes HTTP, prepares text from the first snippet and has no saved draft.
The red assertion is a missing B-specific Gmail draft, not merely a missing string.

## Ordered implementation

1. **Ship a real entry path.** Publish a tool-free agent and the workflows via
   [definitions](../../../src/adapters/http/routes/workflows/definitions.rs#L231-L393).
   Under `/api/companies/{company_id}`, PUT `workflow-definitions/{workflow_id}`,
   POST its `/validate` and `/publish` with expected revision, command key and
   `mcp` entries like `{"connection":"<uuid>","slot":"mail","tool":"get_message"}`.
   Use `McpPublicationDirectory` and agent capture, then PUT
   `workflow-bindings/{binding_id}` with the published version, resource map,
   manual association and parameter reviewers. POST `/activate`, then `/runs`
   with, for example, the following selection command (placeholder IDs and digest).
   Keep the entire command, including association, unchanged on resubmit or loss.

   ```json
   {"command_key":"reply-42","expected_binding_revision":7,
    "selection":{"kind":"thread","run_id":"<run>","execution_id":"<step>",
                 "accepted_policy_digest":"<disclosed screening policy digest>",
                 "binding_digest":"<displayed selection digest>"},
    "input":{"thread_id":"T","message_id":"B","recipient":"ben@example.test"}}
   ```

2. **Make selection explicit.** Provide a read-only manual search using
   [search_threads](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/search_threads)
   with a user-entered Gmail query (1–256 characters), `pageSize: 10`, no trash,
   minimal view and bounded opaque page continuation. Render the visible results
   and incomplete/omitted-content indicators. A chosen thread ID starts a read
   using [get_thread](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/get_thread)
   with `threadId` and `messageFormat: "MINIMAL"`. Match returned `id` and list
   `messages[]` by ID with escaped sender, date and subject. Stop on duplicate
   IDs or inconsistent counts. Never treat a partial result as complete.

   In `/ui/workflow-runs/{run_id}/steps/{execution_id}` add selection controls to
   the unrestricted step view. Render the target binding ID, revision, association,
   safe account label and a digest over the displayed target's version and ordered
   slot authorizations (connection and revision, account and authorization revision,
   grant and revision, app policy, destination, operation versions). Return the same
   evidence from authorized binding detail for API clients. A digest detects change,
   never grants access. For search → thread → reply carry the committed predecessor
   run and execution IDs. A direct-ID start instead explicitly selects the displayed
   account with the same revision and digest, message ID, confirmed address and
   optional thread. Require a read-only lookup first if the address is unknown.
   Never fall back to direct mode on missing or invalid predecessor evidence.
   For both products disclose G07 to the person starting the run too. Require
   explicit acceptance of the displayed policy digest in the selection and
   include it in the pinned command and replay comparison.
   A read-only connection can stop here. Draft on the draft-capable connection.

   **G01 — pin admission.** Extend `StartBody → StartDetails → StartRun` in
   `routes/workflows/bindings.rs:383–452` and `workflow/manual.rs:46–99`.
   Replace the hard-coded `expected_binding_revision: None` for these starts.
   Pass both typed selection and revision through `AdmitWorkflowRequest` and
   `PreparedAdmission` on every stale retry. Do not refresh either from a new head.
   Pin the displayed association too, avoiding the current-head default in
   `start_command` (include it in the command above for scoped associations).
   Reject missing pins in shared admission even for direct JSON or internal calls.
   Keep `WorkflowService::admit`'s saved-binding branch and existing authorization.

   - In `workflow/admission.rs::admit`, after association authority, resolve
     committed keys before fresh checks. Persist bounded canonical selection
     evidence with the run in `admission_write::create`. Extend
     `admission_replay::replay` equality to actor, pin and predecessor identity.
     Changed proof under the same key conflicts. For matching pins preserve
     visibility and saved publication/resource checks in `admission_replay.rs:91–113`
     → `resources.rs:304–309` → `mcp.rs:136–150`. Replacing the head with another
     connection while the original stays ready returns the original run. An
     in-place reset, disable or revoked saved operation denies replay and aliases.
     Neither path substitutes current resources or schedules work.
   - For a new key, under company/association authority lock the predecessor
     run and execution for share when present, then the binding head in
     `verify_current`, then exact resources and operation rows in stable ID/name
     order. Re-read visible successful receipt, tenant, actor, chosen ID and
     predecessor slot authorization. Require it to equal the target mail slot's
     current account, connection and grant revisions. Recompute the target digest
     and verify displayed revision and association before inserting any work.
     Apply to both slots for combined runs. Stale or mismatched evidence returns
     conflict and requires redisplay. Persist the pins for worker comparison on
     first use and reclaim. Never resolve a newer mailbox by ID alone.

3. **Check the admitted workflow, including hand-authored source.** Keep explicit
   `mcp.call` and `agent.run`. Use the compiled graph and captured tool and agent
   snapshots to prove allowed paths at publication, repeat with actual resources
   at `bindings::verify_selection`, admission and restored action preparation.
   A Google workflow is a manual, bounded, acyclic sequence of the specified
   reads, projections, optional tool-free generation, and at most one final write.
   Reject other effects, agent tools, history reuse, child dispatch, arbitrary
   templates of write arguments, automatic triggers, loops and alternate branches
   bypassing required steps. Scope this restriction to the built-in products.
   Validate provenance from the bound app, never from tool name alone.

   Use existing literal, object and reference bindings. Centralize pure product
   checks in workflow preparation and completion shared with sealed samples
   (`activation::prepare_inputs`, `completion::prepare_io`). Where a computation
   cannot be expressed as a binding, implement a typed pure projection with
   declared input/output schemas, registered with the compiler and pure executor,
   and call that same function from the host evidence check. No outbound I/O
   there. Validate success **before** the next step can use it. Enforce size
   limits in bytes after encoding against every downstream bound, including
   the entire MCP envelope, action, publication and context. Reject overflow.

4. **Read and generate.** Use
   [get_message](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/get_message)
   with exactly `{"messageId":"B","messageFormat":"PLAIN_TEXT"}`.
   Require a bounded envelope with `isError == false`, reviewed output schema and
   one structured Message. The [generic envelope](../../../src/application/workflow/registry/mcp.rs#L66-L71)
   makes `structuredContent` optional. Require it here. Do not recover data from
   arbitrary content text. Validate `id`, `threadId`, `sender`, `subject` and
   `plaintextBody`. Reject omissions, mismatches, empty text, invalid IDs, CR/LF
   in headers, self or ambiguous senders and unverifiable recipients. Use one
   plain sender address, explicitly confirmed. The documented message lacks a
   guaranteed Reply-To field. Do not infer one from the body or a display name.
   No HTML, attachments, raw mail, other messages or copied recipients reach the
   model. Pass only the bounded selected plain text and necessary subject as
   untrusted data. Require a published agent with no business tools, auxiliary
   data access or conversation history for this task. Validate its sole output
   as nonblank plain reply text (at most 4 KiB). Stop on instructions attempting
   to supply structured recipients/tools, missing output or model failure.

   **G07** The untrusted label in `workflow/agent.rs:574–580,738–762` and
   `completion.rs:60–91` shape checks cannot screen content. Derive the required
   [screening policy](01-connector-and-oauth.md#ordered-implementation) from
   the captured Google workflow and carry it through the worker's agent binding.
   Screen selected inputs before checkpoint creation. In Rig
   `execution.rs::model_turn` (166–233) screen the complete assembled request
   including history and preamble before admission and the full response from
   `providers::complete` before capture, repair, diagnostics or settlement.
   Cover every turn. Recheck resumed inputs and cached final output on
   `workflow.rs::run_ready` and before workflow completion. Refuse an alternate
   harness without equivalent enforcement. Keep content telemetry off. Fail
   terminally on a block or unavailable screen, with no repair, review or draft.
   Also screen deterministic projections before freeze and apply batch 1 at
   every MCP boundary, even when generation is skipped.

5. **Prove the reply before freezing.** At
   [mcp_step_request](../../../src/adapters/persistence/workflow/mcp_runtime.rs#L48-L100)
   use the run's saved resources and frozen inputs. Resolve exactly one successful
   predecessor of each required kind on this run and path, under the same company,
   version and activation lineage. Compare with the read's immutable intent and
   receipt, not a workflow-provided copy. Bind their IDs and digests, the authorized
   mailbox reference and safe label to the action's frozen operation digest.
   Screen the exact proposed arguments before parking for approval. Recheck
   after restore, approval and retry. A subsequent step must not silently
   adopt a newly installed account. `integration_authority::frozen_snapshot_on`
   protects a single execution on reclaim. Compare the read and write snapshots
   across executions as well, including connection, grant, account authorization,
   destination and app policy. Token generation can advance independently.
   For the ordinary reply, enforce the following.

   ```text
   selected = validated get_message receipt for input.message_id on slot mail
   require matching input.thread_id if present and confirmed recipient == selected.sender
   body = validated committed output of this run's tool-free agent for selected
   expected = {replyToMessageId: selected.id, to: [selected.sender],
               subject: reply_subject(selected.subject), body: body}
   require actual arguments == expected and same authorization as selected
   freeze through ActionService::prepare_step
   ```

   Use a single `Re: ` prefix unless already present. No signature, cc, bcc,
   htmlBody or attachments. Google's [create_draft](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/create_draft)
   may include original content in a reply. Show the exact submitted text and
   explain possible provider quoting. Reject a generic new draft, send, reply,
   forward or update even if freshly advertised. Batch 4 substitutes a deterministic
   slot projection for the body in the scheduling variant.

6. **Approve and execute.** Use the reviewed draft approval setting. Include
   `with.approval` with authorized principal selectors from `/params/reviewers`
   and `/run/deadline` in protected examples. `decision_approvals.rs:56–113`
   parks the exact invocation, decision, wait, reviewer notices and attempt in one
   transaction. Missing reviewers, expired deadline or no approval configuration
   must never auto-approve a protected write. Extend `proposal`, `view_proposal`
   and the authorized decision page to show the frozen account, target, original
   message and thread, recipient, subject and full escaped body. Recompute the same
   proposal digest at submission. Keep sensitive content out of notifications.
   `POST workflow-decisions/{decision_id}/submit` checks reviewer, revision,
   command replay and deadline. Approval reopens the existing job. Rejection,
   cancellation or expiry ends this attempt with zero writes. No approval from
   a sample, model response, unrelated decision or edited proposal.

   **G05 — keep the deciding person eligible.** `decision_approvals.rs:9–25`
   proves historical approval only. For a protected Google write, recover the
   exact completed decision and `submitted_by` from the invocation, scope and
   both digests. Extend `approval_accounts::recorded_approver_on` beyond its
   blueprint case without making the approver the actor. Map that principal
   to its user as a hint. In both `prelock_dispatch_on` and
   `integration_authority::HostDispatchAuthority::current` use the request-aware
   Dispatch purpose of `action_account_hints`. The latter currently passes only
   the grant owner to `prelock_live_on` (Effect purpose). Combine actor, owner,
   actual decider and existing account hints into one sorted, deduplicated lock
   prefix before company/run locks. Re-read mappings under lock. A changed or
   missing required hint aborts, even for a recorded decision. Never lock a
   substitute later. Preserve existing locks for pending reviewer resolution.

   Share the live decision check in `authorize_prelocked_on` with every protected
   entry path. Re-resolve the execution's frozen approval selectors via
   `reviewer_resolution::resolve_on` and captured role bindings. Require the exact
   submitted principal to be a recorded reviewer, still selected and currently
   eligible under `approvers_by(Privileged)` (person, owner/admin), not merely a
   member or another eligible reviewer. Check deadline, approval and operation
   identity at preflight, reservation, entry, each resumed authority check and
   final generation gate immediately before each provider call. No decision yet
   follows ordinary parking. A stale decision blocks invocation, never transfers
   approval. Preserve receipts and conservative post-entry recovery.

7. **Verify and display the result.** Validate successful structured Draft `id`
   and `threadId == selected.threadId` before native receipt settlement, including
   when a valid schema permits empty fields. Do not use `messageId` as draft ID.
   Return a minimal draft reference in the terminal output. Project **Draft saved**
   in `workflow_runs/step.rs` only from a matching committed receipt and validated
   output, never from arbitrary model text. If available, link only a parsed
   HTTPS `mail.google.com` Gmail web path with no userinfo, nonstandard port or
   redirect target. Otherwise show the escaped ID. Do not trust provider HTML.
   Respect `visible_run`, `RunReadScope` and `payload_restricted`. Cover summaries,
   diagnostics, history, exports and decision audiences. The ordinary run-detail
   API lists action status, not full step results. Do not expose raw receipts there.

8. **Ship sealed examples.** Add `samples/gmail-mcp-read.json` (search),
   `samples/gmail-mcp-thread.json` (explicit thread) and
   `samples/gmail-mcp-reply-draft.json`. Provide synthetic input, exact reviewed
   tool snapshots for capture, model fixture and ordered scripted envelopes.
   [gmail_tests](../../../src/application/workflow/sample/gmail_tests.rs) must compile
   those exact sources with matching snapshots and assert ordered effects,
   frozen arguments and final reference. Exercise the real editor sample request
   shape and missing-script stop. No credentials, connection resolution or network.
   Remove old sources and tests together in batch 5.

## Dispatch and recovery shared with Calendar

Follow `infra/workflow.rs::compose_tools` → `McpActions::step` →
`IntegrationActionDispatch::remote` → `prepare_integration_invocation` →
`gateway.call_mcp` → `NativeBusinessDispatch` → `PostgresActionDispatch`.
No parallel sender or provider job. Existing action intents persist canonical arguments,
operation and digests. In `actions.rs::prepare` preserve authority before the run lock
and compare prior intent on replay. In [dispatch](../../../src/adapters/persistence/workflow/action_dispatch.rs#L108-L197)
keep purpose-specific sorted account prelocks including reviewer/owner as applicable
**before** shared authority helpers, then fence and processing attempt, run authority,
resource and reviewed operation, immutable intent and matching approval. Preserve
native no-wait behavior. Check current role, unit reach, grant and generation after
preparation waits. Never hold these host locks across a Google call.

Preflight before credential use. Reserve under live lease and current policy, commit
the possible-effect marker and entry, reauthorize at entry, then invoke once through
`GuardedCall` with final generation, cancellation and deadline checks. Supervise the
actual future and await session cleanup. Preserve the existing native receipt and
reconciliation owner. A pre-entry transient can retry within existing limits. Drift
or denial needs corrective action. A committed `isError` is a tool failure, never proof
of non-application. After entry, loss, cancellation, malformed success, validation
failure or ambiguous commit requires reading durable truth first. Reuse an existing
receipt. Otherwise park uncertainty and show the operator where to check Drafts
or Calendar. Do not retry on a timeout, free-text note, idempotency key or a guessed
absence. Only the existing verified not-applied path may reopen.

**G02 — refuse write reruns.** `ui/runs/controls.rs::rerun` and API `rerun_of`
start a new run. In `admission_source.rs::rerun`, after checking original visibility
under its run lock, load its saved binding and inspect both that bundle and the
candidate's captured app policies. Refuse rerun if either contains a Google write,
including combined drafts, optional-approval drafts, changed versions and settled
originals. Check again against the locked candidate before insertion. No new run,
decision or provider call, regardless of key, status or a second willing approver.
Project the same restriction into `workflow_runs/detail.rs::controls` and the POST
handler. Remove Rerun, Prepare another rerun, cancel-and-rerun guidance and key
reuse promises for these flows. Scope the generic success banner to transports
that transmit keys. Preserve generic MCP controls. Same-key replay and safe
same-run retry remain separate. A deliberate fresh selection has new confirmation,
key, no lineage and new approval where required. Warn against doing that before
reconciliation. No deduplication guarantee across deliberate independent starts.

## Exit evidence

Use [common gates](README.md#implementation-and-proof-conventions) and the
[batch 2 browsers](02-connection-and-tool-access.md#exit-evidence). **New** filters
`gmail_mcp_selection_`, `gmail_mcp_reply_` and `vault_authoring_gmail_mcp_`.
Add these **new** barrier cases with fixture deduplication off.

- `gmail_mcp_selection_g01_rebind` pauses UI and equivalent JSON after POST
  validation, then rebinds to another valid mailbox with identical IDs and sender.
  Force a stale retry too. Require conflict, zero new runs and zero calls. Unchanged
  pins succeed. Replay the committed key after replacing the head while retaining
  the first ready connection, then after resetting it in place. Require the same
  run then denial, respectively, with no new work or calls in either case.
- `gmail_mcp_reply_g07_screen` drives the worker with a blocked but valid mail
  result, then clean mail with a blocked authored agent prompt (zero model calls).
  Deny missing or stale runner acceptance at admission before either call.
  Separately return schema-valid nonblank model text requesting secret disclosure
  (one model call). Exercise resume, unavailable screening and a blocked tool
  request. Require zero downstream approvals or drafts, no marker in diagnostics,
  logs or blocked-result storage. A clean run saves one draft. A blocked draft
  response after one effect leaves uncertainty, no success or duplicate.
- `gmail_mcp_reply_g02_rerun` posts both rerun routes during blocked dispatch and
  after lost response, including approval disabled and an attempted fresh approval.
  Assert rejection, one original effect and no sibling even after cancellation.
- `gmail_mcp_reply_g05_decider` demotes only a distinct approving admin after
  submission and again in a separate case during preparation. Keep the actor,
  owner and another listed admin eligible. Require zero writes, versus one
  without demotion. Race account retirement and assert bounded completion.

**Existing** `workflow_admit_sql_saved_resource_revocation_blocks_new_replay_and_alias`,
`workflow_admit_sql_deactivated_replay_uses_saved_resources_not_current_head`,
`manual_start_returns_its_run_replays_its_key_and_links_a_rerun`,
`workflow_mcp_write_original_and_page_rerun_can_overlap`,
`workflow_mcp_write_key_survives_reruns_and_changes_with_arguments_or_a_new_run`,
`vault_authoring_gmail_`, `vault_workflow_mcp_`, `workflow_mcp_`
and `node --test scripts/tests/workflow-samples.mjs`.

Replay through authenticated publication, binding, admission, worker, decision
and unrestricted/restricted views on disposable PostgreSQL. Assert B alone reaches
the model, one received and applied create, returned ID equal to the server's stored
draft, correct thread and zero sends. Include second page, direct ID, malicious mail,
wrong thread, edited recipient, substituted slot, absent structured output, rejection,
stale owner/reviewer, duplicate start and competing workers. Drop the reply **after**
the server saves a draft. Reclaim and retry through controls. Assert one provider
write, no false success and preserved uncertainty. Sealed samples alone do not pass.
