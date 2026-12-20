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

## Implementation notes

D5.1 and D5.2 are the plan defaults. The recommended overlap policy below keeps the current
ability to rerun and specifies the observable outcomes. Record the chosen policy and the
measured results in this phase. Paths starting in `workflow/` below are relative to
`src/adapters/persistence/`.

### 1. Prove the collision and define identity (5.1, 5.2)

Extend `workflow/mcp_test_support.rs` so the scripted server can distinguish received
`tools/call` requests from applied effects. For a test with deduplication, record arrivals
and atomically store one result per provider key. Assert both key equality and the number
of effects. Use fixed arguments and change exactly one identity dimension per case.

| Real entry point | Expected provider behavior |
| --- | --- |
| A two-round `flow.repeat` child writes identical arguments in each round | Distinct keys A, B and two effects. A rerun through the page sends A, B again and causes no additional effects on the honoring server. |
| Two calls to the same workflow tool from one agent step, and two `channel.call` launches | Separate sibling positions even when the child workflow, leaf step and arguments match. Replaying a parked call retains its child and position. |
| Same inner round under two different outer rounds, or two parent steps each launching round 1 | Keys differ. This catches solutions using only the immediate parent or only the ordinal. |
| A direct agent MCP write on an actual rerun | Same agent, path, operation, target and frozen arguments yield the same key even with a new invocation UUID. A changed argument yields a new key. Check agent identity separately. |
| A new schedule fire, read operation, authored business key | New root changes a derived key. Reads send no key. The same authored key for the same company, target and operation still deduplicates across roots. |

Start with `mcp_idempotency_tests.rs::{run_through,rerun_through_page,write_setup}`,
`mcp_agent_tests.rs` and the real child worker fixtures. The existing agent replay test
resumes an invocation. Add a new top-level rerun with a fresh harness. Save pre-fix keys
for both collision paths and prove the provider skipped an intended effect.

### 2. Carry a stable child path into reservation (5.1, 5.5)

Keep three identities separate. The workflow intent key identifies an invocation, the
provider key groups logical writes and the replay contract determines whether sending again
is permitted. A matching provider key alone grants no permission to redispatch.

1. Trace `children.rs::{child_coordinates,write_on}`, `child_waits.rs::next_round`,
   `workflow_tool_calls.rs::call_on` and `channel_call_target.rs::start_on`. A round already
   has a one-based `child_ordinal`. A tool child has a `child_tool_call_id` UUID instead.
   The wait check requires exactly one of those two fields. Keep this invariant.
2. Use a typed segment for each edge, e.g. parent workflow and **definition step ID**,
   kind (round, workflow tool or channel call) and one-based position. For tool children
   the recommended position is the sequence of committed child launches of that kind at
   the parent step. Persist the position at admission, while holding the existing parent
   fence, in the same transaction as the child and its wait. Reuse an existing immutable
   sequence only if the rerun and nested tests prove its semantics. Otherwise add a
   constrained tool position to the child wait, unique within its parent execution and
   kind. Serialize allocation with the locked parent and enforce uniqueness in SQL. A
   duplicate call is resolved by the existing call UUID **before** allocation. Failed
   admission rolls back the position. Include completed waits when finding the next one.
3. Build the ordered path from the top-level run to this leaf. One bounded recursive read
   at `action_receipts.rs::provider_on` can follow the existing company, child, parent,
   execution and wait links. Require one matching coordinate per edge, obey the existing
   nesting limit and refuse malformed or incomplete ancestry before a marker is inserted.
   Top-level originals and reruns have the empty path. A rerun inherits the lineage root
   but does not append a child segment. Test rerun of a rerun. Use UUIDs for joins only
   where a new run regenerates them. Never hash a fresh child ID, execution UUID, model
   call ID, attempt number, generation, timestamp or row arrival order.
4. Extend `ProviderKeyScope` and the **derived** canonical subject in
   `src/application/workflow/actions/provider_key.rs`. Keep company, lineage root, leaf
   workflow/step, origin (including agent identity), target, operation and the frozen
   argument digest. Encode segments structurally to avoid delimiter collisions. Preserve
   the existing authored-key branch and prefix. For empty paths, omitting the new field
   preserves the existing top-level derivation. Use the existing canonicalizer and digest.
5. In the init migration make `set_workflow_lineage_root` raise immediately for a supplied
   parent or rerun original missing in that company. Only a genuine new root uses its own
   ID. The later `ALTER CONSTRAINT workflow_parent_execution_fk` defers that FK. Exercise
   missing and cross-company references with deferred constraints, a valid child,
   an original and its rerun, and the trigger-disabled relay fixture. Check rollback.

### 3. Persist and project the exact wire key (5.4)

- Follow `action_dispatch.rs::reserve_action` → `provider_on` →
  `write_reservation` → `action_receipts.rs::marker_on` → `insert_subject`. Add a nullable,
  non-unique provider-key column to `workflow_action_dispatches`. Validate the exact
  `openbot-write:v1:` plus 64 lowercase hex format. Populate it from the prepared
  invocation for the company HTTP MCP write that actually uses `McpCall::invoke`.
  Verify the transport and reviewed effect at the boundary. The shared remote writer
  also serves other actions. Reads and unkeyed transports must have no displayed key.
- Write the marker and key atomically before network I/O. Keep prepare-only rollback,
  receipt short circuit, marker immutability and ambiguous-commit recovery. Compare the
  persisted value with the one about to be sent in marker reuse and entry verification,
  including evidence-authorized replay. A mismatch must stop dispatch. Keep
  `replay_subject`, provider proof and the intent's unique key distinct from this field.
- Extend the action query in `workflow/reads.rs` and `ActionSummary` in
  `src/application/workflow/reads.rs`. Render the stored key beside the relevant action
  in `src/adapters/http/pages/workflow_runs/detail.rs::actions` even with no receipt.
  Check the sibling JSON projection in `http/routes/workflows/bindings.rs` under adapters
  and preserve existing run access rules. Avoid displaying raw business-key text,
  arguments or credentials. Capture the server's actual `params._meta` value and compare
  it to the database field and authorized page for success and unknown-effect cases.

### 4. Specify overlap and test two different races (5.3)

**Recommended default:** allow a top-level rerun while the original is in flight. They
are distinct authorized runs with separate intents, markers and receipts. Matching writes
send the same key. Provider-side atomic deduplication determines whether only one effect
occurs. A permanent dispatch marker alone cannot identify an in-flight call.

- **Two workers, one rerun execution.** Obtain worker A's actual lease, pause at a known
  reservation or transport boundary, expire the lease and claim with worker B. Assert
  different workers, attempts and generations. Resume A. Check persisted marker, entry
  and receipt counts, stale completion refusal and actual requests. Before reservation,
  only the winner may send. After possible dispatch with no safe replay proof, preserve
  uncertainty. Where a replay is permitted it must reuse the key. Synchronize on events
  from the worker or server, without timing sleeps or sharing a claim.
- **Two executions, one logical write.** Hold the original's HTTP response at the scripted
  server, admit a page rerun and let it reach the same server before releasing the first.
  Compare both wire keys and independent marker IDs. With atomic key handling expect one
  effect and the provider's recorded result. Exercise a key-in-use answer too. A complete
  MCP `isError` envelope follows the existing recorded tool-error path. A transport loss
  after entry without a definitive receipt follows the existing uncertain-effect path.
  Assert the actual receipt, worker state, reconciliation UI and absence of an unapproved
  retry for each. Never infer that an error proves no effect occurred.

### 5. Reject unusable keys and describe the actual behavior (5.6, 5.7)

Inspect the input expression before evaluation in `registry/actions.rs::tool` under
`src/application/workflow/`. Diagnose literal-only business keys, including concatenations
of literals, at the step's `with.idempotency_key` field. Keep a dynamic reference and the
existing 1–128 visible ASCII validation. `registry/facts.rs::ToolContract` carries schemas
and slot, while the reviewed effect lives on the tool snapshot. Validate a key on a read
at the earliest policy-aware validation shared by preview and publish (trace
`publication/validation.rs::validate_tools`). Match slot **and** name. Preserve the runtime
read guard. Test two slots with the same tool name and different policies, a dynamic write,
a constant, a keyed read and an unkeyed read.

Update the rerun banner, `docs/workflow-language-v1.md` and `docs/rig.md`. Describe
company HTTP MCP coverage, the authored override, the child position and the need for
the same call sequence and frozen arguments on an agent rerun. Distinguish two child
launches from identical direct agent calls at one step, which still share the derived
subject. State what an honoring server can deduplicate and what happens on overlap.
Keep adapter-registered integrations and a new agent key template outside this change.

## Focused checks

- `cargo test --locked --offline --lib -- mcp_tests::idempotency_tests mcp_tests::agent_tests provider_key relay_level workflow_action_dispatch_ workflow_action_receipt_`.
- Run the new repeat, workflow-tool, channel-call and competing-claimant tests through
  the production worker. Include publication diagnostics, trigger failures, run detail and
  the unknown-effect path. Verify `scripts/transport-boundary-check.sh` and
  `scripts/lease-budget.sh --offline` for the shared dispatch changes.

## Results

The pre-fix test published and bound a two-round `flow.repeat`, drove its
parent and both children through the worker, and recorded the actual MCP
requests. The provider received the same key twice and applied one effect.
The managed Blueprint export and apply recheck passed in the same build.
See [repeat replay](phases/p05/docs/logs/repeat-wire-baseline.txt).

The historical workflow-tool and desk-call replays used the production source
at `1665c97a` with the scripted provider fixtures. In each replay two child
workers sent identical keys, and the provider applied one effect. Both
characterization cases passed in 6.62 seconds on
`openbot_fr16_p05_tool_baseline`.
[Child wire replays](phases/p05/docs/logs/child-wire-baseline.txt)

Tool children now get a position per call kind while the parent fence holds.
The child path requires one committed wait coordinate for each ancestor. The default
key uses that path and keeps the existing empty-path derivation for top-level
writes. The dispatch stores the exact company HTTP MCP write key before network
entry, and replay checks compare it to the prepared invocation. The run page and
action response expose the recorded key. Missing or foreign lineage references
fail at insert time. Literal-only keys fail compilation and keyed reads fail
policy-aware publication validation.
The rerun banner tells operators that matching company HTTP MCP writes reuse their
keys.

Reruns can overlap the original. The tests exercise an atomic provider and its
recorded success, a definitive key-in-use tool error, an unknown effect with a
visible key, and a distinct worker reclaiming the rerun before dispatch. The
workflow tool and channel-call fixtures each launch two children with the same
arguments and drive each child's actual MCP write. Each pair gets positions
one and two, distinct wire keys, and two provider effects.

The init migration applied on the owned UTF-8 database
`openbot_fr16_p05_author_verify`. The network-guarded detached focused run
passed 124 of 127 tests in 187 seconds. The repeat, workflow-tool, desk-call,
overlap, exact-key, lease takeover, and lineage checks passed. The direct agent
test reached both page reruns, but left the original and first rerun processing.
The second rerun then could not claim capacity. The fixture now commits the
agent output through fenced completion after checking each result. The other
two failures were the Phase 04 local-lead handoff fixtures. The primary replay
includes all three corrections and the nested repeat.

The primary checkout passed all 128 focused cases in 207 seconds on
`openbot_fr16_p05_author_verify`. The two-round nested repeat produced four wire
keys and four effects. Its page rerun sent the same four keys and applied zero
additional effects. The direct agent reruns verified key reuse for unchanged
arguments and a new key after changing the argument.

Eight representative database cases also passed in 29 seconds through the
network guard with `RUST_MIN_STACK=2097152`. This included the nested repeat,
both other child write paths, both dispatch races, direct agent reruns and both
Learning authority cases.

The broader suite also exercised a previously existing composite foreign-key
fixture. The new immediate lineage guard rejected its foreign parent first.
The FK-specific fixture disables that trigger in its transaction and rolls
back after checking that the composite FK rejects the same row. The focused
replay passed six tests at stock stack size, including both composite FK
cases and the separate insert-time lineage guard.

```sh
scripts/test-network-isolation.sh cargo test --locked --offline --lib -- \
  workflow_mcp mcp_tests::agent_tests provider_key workflow_registry_mcp_idempotency_key \
  workflow_publication_mcp_key workflow_lineage_requires same_arguments_send_distinct_mcp_write_keys \
  relay_level workflow_action_dispatch_ workflow_action_receipt_ learning_pass_authority_revocations \
  learning_pass_level_ceiling learning_pass_competing_first_enables --nocapture --test-threads=2
```
