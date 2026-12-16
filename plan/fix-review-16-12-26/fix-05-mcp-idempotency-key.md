# Fix review 05 — MCP idempotency key

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commits: `71297006` (stable idempotency key on every MCP write), `e025cf0a` (its plan,
`plan/mcp-idempotency-key.md`, and docs).
Status: proposed, 2026-12-16.

## Outcome

When this phase is done:

- Two distinct writes never share a key: each repeat round and each child call has its own.
- A rerun of one logical write still sends the first attempt's key, and the behaviour when the
  original and the rerun overlap is defined and tested with real competing claimants.
- The key is stored with the dispatch and shown where an operator reconciles an unknown effect.
- The docs say exactly which writes are deduplicated and when.

Sound, per the review (no change needed): the wire format (`params._meta`,
`openbot-write:v1:` + 64 hex), no secret or cross-tenant identifier leaves the process, write
classification comes from the reviewed policy snapshot, the subject has no attempt, generation or
timestamp, and same-run retries recompute the same key.

## Findings

### 5.1 Repeat rounds and repeated child calls share a key (medium-high, CONFIRMED (re-read))

**Where:**
- `src/application/workflow/actions/provider_key.rs:64-81`: the derived subject is
  `{company, lineage_root, workflow, step, origin, target, operation, arguments}`; nothing names
  the run, the round or the child ordinal.
- `migrations/20260817000000_init_schema.sql`, `set_workflow_lineage_root`: a child run inherits
  its parent's lineage root.
- `src/adapters/persistence/workflow/children.rs:530-560`: each `flow.repeat` round is a new child
  run of the same child workflow under the same parent. Workflow-tool children
  (`ChildOrigin::Call`) and channel-call children behave the same.

**Scenario:** a `flow.repeat` child posts a fixed "draft ready for review" notification, or
increments a counter. Round 2 sends round 1's key; a server that honours the key returns round
1's answer and does nothing, and OpenBot records a successful receipt for a write that did not
happen. The same happens when an agent calls the same workflow tool twice in one run with
coinciding write arguments.

**Fix direction (D5.1):** add the child's position to the subject: the parent step id and the
round or child ordinal, chained up to the lineage root. That is stable across reruns and distinct
across rounds and calls.

### 5.2 Agent writes deduplicate only byte-identical arguments, and the docs do not say so (medium, CONFIRMED (traced))

**Where:** `provider_key.rs:69-81` (arguments in the subject);
`src/adapters/persistence/workflow/agent_origin.rs:133-139` (`idempotency: None` for agents);
`plan/mcp-idempotency-key.md` D5 ("agent tool calls use D2 only").

**Scenario:** an agent's MCP write times out and the run is rerun. The model regenerates the
arguments with one character changed; the key changes and the server writes twice. The plan
promised a test "agent MCP tool call … rerun sends the same key"; only the `mcp.call` path is
rerun in tests.

**Fix direction (D5.2):** `docs/workflow-language-v1.md` and `docs/rig.md` say an agent write's
rerun is deduplicated only when the model repeats its arguments exactly. Add the promised rerun
test for an agent call with identical arguments.

### 5.3 A rerun can overlap its original's write, and the competing-claimant test is one claim twice (medium, CONFIRMED (re-read))

**Where:**
- `src/adapters/http/routes/workflows/ui/runs/controls.rs:111-147`: the rerun handler checks only
  that the run is top-level; `check_workflow_rerun_original` (init migration) checks the same.
- `src/adapters/persistence/workflow/mcp_idempotency_tests.rs:141-152`:
  `tokio::join!(runtime.run(&step,&claim), runtime.run(&step,&claim))`, the same fence, worker and
  attempt.

**Scenario:** the original's `tools/call` is in flight and the operator clicks Rerun. Both calls
reach the server with one key. A check-then-act server writes twice; a strict one rejects the
second, which OpenBot parks as an unknown effect.

**Fix direction:** decide and document: either refuse a rerun while the original has a live
dispatch marker, or let it run and define what a "key in use" answer becomes. Add tests with two
real claimants (distinct workers, an expired lease) on a rerun's step, and with original and
rerun dispatching concurrently.

### 5.4 The key is not stored or shown (low-medium, CONFIRMED (traced))

**Where:** the key is computed in the reservation transaction and carried in memory to `invoke`
(`src/application/workflow/mcp_runtime.rs:385-387`, `action_receipts.rs:43-80`); no column,
marker field, log line or run-page field records it. The plan records this as a deviation.

**Scenario:** a write is parked as an unknown effect. The operator reconciling it cannot ask the
provider "did key K land?". A later change to the derivation would change keys for in-flight
lineages with nothing to compare against.

**Fix direction:** store the key on the dispatch marker in the reservation transaction (not
unique) and show it on the run page's action detail.

### 5.5 The lineage-root trigger relies on a foreign key that is deferred (low, latent, CONFIRMED (re-read))

**Where:** `set_workflow_lineage_root` falls back to the row's own id when the parent is not
visible; its comment says the immediate `workflow_parent_execution_fk` then refuses the row, but
that constraint is `DEFERRABLE INITIALLY DEFERRED` (init migration). Production inserts the parent
first, so no committed row has the fallback today.

**Fix direction:** raise in the trigger when `parent_run_id` or `rerun_of_run_id` is set and no
row is found, and correct the comment.

### 5.6 A literal author key, or a key on a read tool, passes silently (low, PLAUSIBLE)

**Where:** `provider_key.rs:47-62`, `src/application/workflow/registry/actions.rs:177-181`,
`src/adapters/persistence/workflow/mcp_runtime.rs:75-82`.

**Scenario:** an `idempotency_key: "sync"` literal sends one key for every run forever; after the
first run, an honouring server performs nothing. A key on a tool reviewed as a read is ignored.

**Fix direction:** compile diagnostics for a literal-only key and for a key on a read tool.

### 5.7 Copy describes the old rerun behaviour (low, CONFIRMED (traced))

**Where:** the rerun banner (`controls.rs:151-159`, "a new run with its own history") and
`docs/workflow-language-v1.md:369-376`, which omits the agent identity from the subject, the
child-lineage consequence (5.1) and the agent-argument caveat (5.2). The commit title says "every
MCP write"; integration-backed MCP tools (`src/adapters/integrations/execution/mcp.rs:190`) still
call without a key, as the plan scoped.

**Fix direction:** the banner says a rerun reuses the original's write keys; the language doc
states the subject and its scope (company HTTP MCP only).

## Steps

1. **Reproduce 5.1** through a real two-round `flow.repeat` with a fixed-argument `mcp.call`
   against the scripted MCP server, and through an agent calling one workflow tool twice. Assert
   two writes with distinct keys after the fix.
2. **Subject (5.1).** Parent step and ordinal in the subject; unit and database-backed tests.
3. **Reruns (5.3).** The D-decision on overlap, then the two competing-claimant tests.
4. **Store and show (5.4); trigger guard (5.5); diagnostics (5.6).**
5. **Docs and copy (5.2, 5.7).**

## Focused checks

- `cargo test --locked --offline --lib -- mcp_idempotency provider_key mcp_agent relay_level`.
- The new repeat, child and competing-claimant tests through the production worker.

## Results

Not started.
