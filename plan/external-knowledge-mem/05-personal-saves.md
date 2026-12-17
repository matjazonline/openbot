# 05 — Explicit personal saves and reliable delivery

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Requires [04](04-memory-and-context.md). Apply the [common checks](README.md).
A model may request a save only after a person grants `memory.personal.write`. It cannot
choose the person, label or a shared destination. Never capture the desktop transcript.

## A. Define the write contract and classification

Expose `save_memory({text, request_id})`. Require personal read and write scopes, one
nonblank UTF-8 fact up to 4,096 bytes and a UUID request ID generated once per logical save.
Keep line breaks, normalize only documented outer whitespace and reject unsupported control
characters. Return `{operation_id, status, access_level}`. The first success means `queued`.
Repeat the same call with the same ID and body to obtain the current status. Show status
in Connected apps without retaining an extra copy of the fact.

The server cannot prove which tools, local files or model history supplied a desktop fact.
Use this rule for personal saves and the shared proposals in 06.

```text
write_level = grant.approved_ceiling             // immutable for the grant
require current_effective == write_level         // including every retry that can send
ProducingContext {
    producing_ceiling: write_level,
    consumed: ConsumedEvidence::Unknown,
    external_sources: []                         // no verifiable source claims from the desktop
}
```

This uses the existing ceiling fallback in `services/memory/src/domain/access_level.rs::derive_label`.
Every read through this grant was bounded by the same approved ceiling. Token rotation leaves
it intact. A level-6 connection lowered to 3 can read at 3 and cannot save at 3. Require
restored authority for a new save on that grant. A newly connected client may have retained
other context. Show this limitation at consent. Never describe a new grant as clearing history.

**Check A** — `external_mcp_save_label_`. Table-test 0 and 9, no prior reads, high then low
reads, refresh, member and company demotion, attempted caller-supplied classification,
scope substitution and a different personal principal. Validate the actual serialized
`ProducingContext`. A lower level in a model-supplied string has no effect on the label.

## B. Persist and deduplicate one operation

Use a company-qualified `external_mcp_operations` row for each accepted write. It owns
operation ID, grant ID, actor witnesses, kind, request ID, target, fixed level, creation,
expiry, typed payload digest and delivery link. Extend it for proposals in 06.
Enforce unique `(company_id, grant_id, request_id)` across write kinds. Generate a server
operation UUID and internal service key `ob.ext.<operation_uuid>`. The application computes
a versioned digest of canonical typed kind, target, normalized text and grant binding.
Never use JSON-RPC IDs, server timestamps or raw JSON key order for retry identity.

In one transaction recheck 01, the write rule and target, then insert or resolve the unique
operation. The same key and payload returns the existing authorized receipt. A changed
payload or kind conflicts. Enforce at most 100 open writes per grant under the grant lock.
Resolve retries before counting new work. Retain the deduplication witness while the grant
can issue retries and until associated delivery retention permits removal. If the receipt has
already aged out, return a terminal retained status. Never recreate the effect.

Reuse `memory_deliveries` and `MemoryDeliveryWorker`. Today's `SaveIntent` and the database
save constraint require a workflow run and execution. Make the origin explicit.

1. Add a nullable external operation ID with company-qualified uniqueness. Define exclusive
   shapes for an ordinary workflow save, an external save and an existing generation.
   Keep `kind='save'` for both saves. External rows require the operation and null run,
   execution, invocation, exchange and wait IDs. Retain existing generation behavior.
   Avoid circular mandatory FKs. Use the delivery's unique operation reference as the link.
2. Extract common request construction and insertion from `memory/deliveries.rs::freeze_save_on`.
   Keep workflow-specific evidence and lock handling in its caller. For the external branch
   require the checked personal owner, tenant epoch and ready namespace. Use the person's
   principal as producer. Leave the optional subject unset for these explicit facts.
   Never infer a subject from free text. Freeze the title,
   one fact, server time, expiry, context and service key once. Respect `SAVE_INTENT_LIFETIME`,
   grant expiry and the service's acceptance window. Validate stored JSON bounds using
   `octet_length(($1::jsonb)::text)` where the DB checks that representation.
3. Insert the operation, frozen delivery and audit event atomically. Use a single status
   mapping from delivery state to UI and MCP. Preserve a minimal terminal receipt when
   delivery rows are swept. Never persist full text in the operation, event or diagnostic
   fields for personal saves. The delivery clears its request at settlement.

Keep the operation's grant and actor witnesses as historical IDs if the grant disappears.
Removal must neither cascade-delete a claimed delivery nor leave a sendable orphan. Keep
the operation until its associated delivery has settled and been swept. Before a terminal
delivery is removed, preserve its public outcome on the operation in the same transaction.
Review the namespace cascade and cancellation paths as well as the normal retention sweep.
The cleanup transaction must respect the same operation-before-delivery lock order as dispatch.

**Check B** — `external_mcp_save_enqueue_` plus `memory_integration_delivery_`.
Race identical submissions, conflicting bodies, and the last open slot. Test rollback after
operation insertion, a lost HTTP response, input at and over the bound, and DB constraints
against mixed origins. Inspect the frozen row and one stable service key.

## C. Authorize every dispatch and settle truthfully

The existing worker claims a delivery under a lease. Its claim reads tenant epoch and
namespace readiness. Add a separate short **pre-send** transaction after claim commit for
external deliveries. Load candidate IDs without locks, then take 01's authority locks,
tenant/namespace locks, operation and finally the claimed delivery. Check current grant,
source session, policy, fixed level, target, epoch, current credential, frozen request binding,
lease owner, fence and expiry. For 06 include reviewer evidence. The commit of this check
authorizes one attempt. A later revoke blocks future attempts and may race this network call.
No network call under locks.
The existing claim must never acquire grant locks while holding the delivery row.

A definitive refusal before first dispatch settles without sending. On transient DB failure
use existing retry/lease rules. Mark a dispatch attempt durably before I/O. If a response is
lost, retry only the same frozen request and service key while still authorized. If further
sends are prohibited after an ambiguous attempt, expose `outcome_unknown` and retain that
evidence through expiry, disable, cancellation, namespace retirement and cleanup. Never claim
a prior remote effect was undone. Extend the existing outcome mapping and settlement queries
as necessary, preserving stale-fence rejection. A response confirming remote success can
settle even after revocation. Verify returned count and classified receipt before success.
Keep the worker's existing lease, retry budgets and shutdown. Update retention and privacy
paths and the startup inventory alongside any new columns.

**Check C** — `external_mcp_save_delivery_` plus existing `memory_integration_` tests.
Use an owned DB, two real claimants, reclaimed lease, stale completion and a service fake
that commits then drops the response. Prove a single remote observation. Revoke before
dispatch, after an ambiguous send and during an acknowledged send. Check redaction and
retry after receipt cleanup. Verify workflow saves, captures and effect waits still settle.
