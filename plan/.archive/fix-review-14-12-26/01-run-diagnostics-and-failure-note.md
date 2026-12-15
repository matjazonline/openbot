# Fix review 01 — Run diagnostics reach and the failure note

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commit: `20b3a61a` (plan `plan/.archive/agent-builder-debugging`, phases 03 and 04).
Status: implemented, 2026-12-15, with the deviations listed under Outcome.

## Outcome

When this phase is done:

- **Reach.** `read_run_diagnostics` returns a run only if the person the calling run serves may
  open that run's conversation in the UI.
- **Granting.** No agent can grant the tool.
- **Locking.** Its reads no longer run under the company row lock.
- **Window.** Its bounded window always contains the failing step.
- **Failure note.** The note renders as a system entry, not as an agent reply, and its "last
  tool error" line comes from the step that actually failed.

## Findings

### 1.1 Diagnostics ignore conversation visibility (high, CONFIRMED (re-read))

**Where:**

- `src/adapters/persistence/workflow/run_diagnostics.rs:282-344` (`resolve_target_on`)
- `src/adapters/persistence/workflow/run_diagnostics.rs:347-381`, the constants
  `LATEST_FAILED_IN_THREAD_SQL` and `LATEST_FAILED_ON_DESK_SQL`

**What happens:**

- `latest_failed` first looks in the calling run's thread. If that thread has no failed run, it
  takes the newest failed run on the same `channel_id`/`principal_id`, with no thread predicate.
- On an agent's direct address, that run is another person's private conversation. The SQL rule
  `direct_thread_can_view` (migration, around line 17799) admits only participants and the owner,
  so a person could never open it in the UI.
- `ById` reaches any run in the caller's unit subtree, with no visibility check.
- The knowledge-level check does not help. Provisioning results are accounted at level 0
  (`src/application/workflow/exactness.rs:121-123`), so a Builder run is normally public.

**Scenario:**

1. Person A asks the Agent Builder on its direct address "why did that fail?".
2. A's thread has no failed run.
3. A receives person B's Builder run: `plan_blueprint` documents, `read_unit_blueprint` results
   and `create_agent` arguments.

**Test gap:** the only direct-address test (`run_diagnostics_tests.rs:1165`) uses an association
with no thread.

### 1.2 Agents can grant the tool, and nothing reviews the grant (high, CONFIRMED (traced))

**Where:**

- `src/adapters/persistence/workflow/provisioning.rs:668-683`: `create_agent` refuses only
  `is_builtin_provisioning_tool` names.
- `src/application/workflow/provisioning.rs:136`
- `src/domain/entities/agent_capability.rs:150-160`
- `src/adapters/persistence/workflow/agent_binding_selection.rs:43-44`
- The authoring catalog entry, `agent_authoring/catalog.rs:284`

**What happens:**

- `read_run_diagnostics` parses as a built-in and binds.
- `create_agent` never parks for approval. Only `apply_blueprint` does.
- The Builder now reads untrusted run text, framed by one sentence in the tool description
  (`src/application/workflow/run_diagnostics.rs:39`).

**Scenario:**

1. Injected text in a failed run's tool result leads the Builder to create an agent with
   `tools: ["read_run_diagnostics", …]`.
2. Anyone who can message that agent gets finding 1.1's reach over its unit subtree.

The injection step needs the model to obey the injected text, which is why the chain is
plausible. The grant path itself is confirmed.

### 1.3 The whole read runs under the company row lock (medium, CONFIRMED (traced))

**Where:**

- `run_diagnostics.rs:140` and `:172` (the fenced transaction)
- `run_diagnostics.rs:455-481` (a per-execution loop of 2 statements, up to 50 executions)
- `src/adapters/persistence/workflow/lease.rs:298-320` (`lock_fence` takes `companies … FOR NO KEY
  UPDATE`)
- `src/application/workflow/lease.rs:48-50` (2 s attempt bound)

**What happens:**

- Each trail statement expands a checkpoint of up to 2 MiB.
- While the read runs, every lease claim, renewal and completion in the company waits.
- Past 2 s the tool returns `DatabaseTimeout`, so it fails on exactly the large runs people want
  diagnosed.
- The sibling knowledge tool shows the right pattern: it reads outside the lock and only records
  under it (`src/adapters/persistence/workflow/knowledge_checkpoint.rs:35-170`).

### 1.4 The window keeps the oldest 50 executions (medium, CONFIRMED (traced))

**Where:**

- `run_diagnostics.rs:383-389`: `EXECUTIONS_SQL` orders `created_at ASC` with `LIMIT 51`.
- `run_diagnostics.rs:445-451`
- `src/application/workflow/run_diagnostics.rs:293-312`: the byte trimmer drops the oldest
  entries first.

**What happens:** `max_steps` may be up to 100,000. A looping run that fails at execution 80
returns steps 1–50 with `truncated: true`, so the failing step and its tool trail are missing.
The two cuts also disagree about which end they keep.

### 1.5 The failure note renders as an agent reply, with Markdown (medium, CONFIRMED (traced))

**Where:**

- `src/domain/entities/message_view.rs:126-128`: `is_agent()` is true for every outbound message.
- `src/adapters/http/pages/mailbox.rs:2764`, `:2788-2792`, `:2845`, `:2860`: agent bubbles get
  `render_markdown(body)` and `data-role="agent"`, and the only entry-kind branch is `Note`.
- `src/adapters/persistence/workflow/run_failure_note.rs:176-185`

**What happens:**

- The note embeds up to 512 characters of `result.error.message`.
- Ammonia keeps links and remote images, so remote text can appear as clickable links under the
  Platform author.
- On a customer desk the note looks like a reply that was sent, but it never is.

### 1.6 "Last tool error" is not tied to the failure (low, CONFIRMED (re-read))

**Where:** `run_failure_note.rs:96-124`. The query returns the newest call with any error in the
latest checkpoint (`ORDER BY call.turn DESC, call.ordinal DESC LIMIT 1`).

**Scenario:**

1. At turn 2, `plan_blueprint` refuses a document, and the model recovers.
2. The run later dies of `workflow.run_deadline`.
3. The note blames the turn-2 refusal.
4. That line also enters the next run's `context.history`.

## Decisions

- **D1.1 — viewer:**
  - The person whose message admitted the calling run is the viewer. Resolve them as
    `run.trigger_id` → `workflow_message_intents.message_id` → the message's author principal,
    which must be of `kind = 'person'`.
  - Runs with no person (schedule, webhook, change-watcher, an agent-to-agent call) see only runs
    of their own conversation (same `thread_id` and association).
- **D1.2 — granting:**
  - `read_run_diagnostics` is a privileged grant. `create_agent` refuses it with the same refusal
    as provisioning tools.
  - Human authoring UI and Blueprints may grant it. The Blueprint approval summary lists it under
    privileged grants, so the approver sees it.

## Steps

1. **Reproduce through production entry points**, and record the results:
   - Two persons, A and B, on the Builder's direct address. B's run fails. A's thread has none.
     A's Builder turn calls `read_run_diagnostics` through the real tool dispatch with a
     scripted model. It must return B's run today.
   - A `create_agent` call with `tools: ["read_run_diagnostics"]` binds today.
2. **One visibility predicate:**
   - Extract the conversation clause of `workflow_follow_reviewer_eligible` (migration, around
     line 18197) into `workflow_run_person_can_view(company, run, person)`, and have
     `workflow_follow_reviewer_eligible` call it. This is one rule in one place.
   - The clause already covers `direct_thread_can_view`, `notification_principal_can_view` and
     the owner. Edit the init migration in place.
3. **Diagnostics reach:**
   - In `resolve_target_on`, resolve the viewer (D1.1). Require
     `workflow_run_person_can_view(target, viewer)` in addition to `unit_reaches` and the level
     checks, both for `ById` and inside both `latest_failed` queries.
   - With no viewer, restrict both modes to the caller's own `thread_id` and association.
   - Return the same uniform refusal for every "not readable" reason.
4. **Granting:**
   - `create_agent` refuses `read_run_diagnostics`.
   - The Blueprint plan marks it as privileged in the approval summary
     (`blueprint/plan/agent_rules.rs:287` area).
   - Wrap every text field the tool returns in a delimited `untrusted_run_content` envelope, as
     `src/application/AGENTS.md` ("Treat prompt input as untrusted data") requires.
5. **Lock scope:**
   - Restructure as: pre-check → read the executions, attempts and trails outside `lock_fence` →
     under the fence, re-check visibility and level and absorb.
   - This matches `knowledge_checkpoint.rs`.
   - Replace the per-execution loop with two batched statements: attempts for all selected
     executions, and trails for all selected executions.
6. **Window:**
   - Select the newest 50 executions. Always include `terminal_execution_id` and its step.
   - Return `omitted_before: <count>`.
   - Make the byte trimmer drop from the same (oldest) end, and test that the terminal step
     survives both cuts.
7. **Failure note rendering:**
   - Add a `system_event` branch in the thread view: muted system style, plain escaped text (no
     Markdown), and an "Internal — not sent" label.
   - Make `is_agent()` exclude `ThreadEntryKind::SystemEvent`, so stream updates and filters
     agree.
8. **Failure note cause:** take the error only from the final model turn of the terminal
   execution's last attempt, and only when that turn's last call errored. Otherwise omit the
   line.
9. **Docs:**
   - Update the tool's description and the archived plan's statement of reach
     (`plan/.archive/agent-builder-debugging/03-run-diagnostics-tool.md`) to say "runs the asking
     person may see".
   - Update `docs/` wherever the Builder's debugging is described.

## Focused checks

- **DB:**
  - The two-person direct-address scenario from step 1: A gets nothing, or only their own run.
  - `ById` on B's run from A is refused.
  - The owner can read it.
  - A schedule-admitted caller reads only its own thread.
  - All of the above go through real tool dispatch with a scripted model
    (`run_diagnostics_tests.rs`).
- **DB:** `create_agent` with the tool is refused, and the Blueprint summary lists the grant.
- **DB concurrency:** while a diagnostics read of a large run is in progress, a lease renewal in
  the same company completes without waiting. Run both concurrently, and assert the renewal
  finishes before the read.
- **DB:** a run that fails at execution 80 returns the terminal step, with `omitted_before` > 0.
- **Unit and pages:**
  - A `system_event` entry renders escaped plain text, with no `data-role="agent"` and no `<a>`
    from note text.
  - The failure note names the terminal call's error, or no error line.
- **Gates:**
  - `cargo test --locked --offline --test source_modules` if files move.
  - `scripts/stack-budget.sh`, because the agent chain is touched.
  - `cargo sqlx prepare --check`.

## Outcome

Implemented 2026-12-14/15.

- 1.1: `read_run_diagnostics` reads only runs that `workflow_run_person_can_view` lets its person
  open; the follow-reviewer rule uses the same function. **Deviation from D1.1:** a run admitted
  by a message works for that message's author; a run not admitted by a message (manual, schedule,
  webhook) works for its actor's person. Without either, only the caller's own thread is
  readable. Proven through the real `WorkflowAgentRuntime` with a scripted model:
  `run_diagnostics_tool_reads_only_conversations_its_person_may_open`.
- 1.2: agents cannot grant the tool (`create_agent` and an agent's Blueprint plan refuse it).
- 1.3: reads run outside the company lock; the fenced write re-checks the target. **Deviation:**
  step trails are still one bounded query per step, because a batched read would rewrite
  `STEP_TOOL_CALLS_SQL`, which the run page shares.
- 1.4: the window keeps the newest 50 executions and the terminal one, and counts the rest in
  `omitted_before`. **Deviation:** untrusted content is flagged by one `content_notice` field,
  not an envelope around every text field.
- 1.5, 1.6: a failure note renders as an escaped "System" entry, and its cause comes only from
  the final model turn.
