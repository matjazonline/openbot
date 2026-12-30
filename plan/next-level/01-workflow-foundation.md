# 01 · Workflow foundation

> **No backward compatibility.** Edit the init migration in place when needed. Reset incompatible databases. No backfills, dual paths or compatibility shims.

[Sequence](README.md) · [Previous 00](../../../bizi44/plans/next-level/00-contracts-and-local-chat.md) · [Next 02](../../../bizi44/plans/next-level/02-customer-evidence.md)

**First result** — A manual run finds or prepares one winter-kit campaign, loses the response and returns the original draft on recovery. Count committed drafts per intended action. Gate on 00 and [C1](../../../bizi44/plans/campaign-automation/mcp.md). Reuse [M08](../../../bizi44/plans/mkt-aut-implementation/08-openbot.md), [W1–W6](../../../bizi44/plans/meta-ads/08-openbot-rollout-and-final-gate.md) and C5 coordination where implemented.

## A · Compile a read-only pilot

Install the [fixture organization](19-runtime-setup.md). On the Growth planning desk define `campaign-check` with a literal read connection and `mcp.call` for capabilities and one campaign. Use company MCP discovery, approved schemas, run-as visibility and binding resources. Inspect `src/application/workflow/{compiler,mcp_runtime.rs}` and `src/adapters/mcp` against the actual manifest. Validate structured content and business status before continuing. Surface an empty page, unavailable grant or unsupported schema without a model call.

**Check A** — Publish and run manually against Business with Meta off. Change store, schema and credential separately. No writes or fallback connection. Verify run diagnostics contain no secrets. Test exact and oversize responses.

## B · Bind a single draft and recover it

Build `campaign-prepare` and a separate `operation-recovery` workflow. Use `agent.run` only for bounded reasoning with an output schema. Validate suggestions against the allowed set. Use deterministic steps to bind trusted references, scope, versions and approved operations. Leave tools off model revisions. Precommit the intended normalized input or an authorized immutable reference, stable UUID business key, operation, connection and workflow revision before dispatch. Reuse an upstream persisted intent if present. If the engine cannot persist or derive a required binding, add the smallest typed capability with tests here before enabling the write.

For each logical write use the same business value in `arguments.client_key` and the author `idempotency_key` binding. OpenBot derives separate wire metadata. A new run for the same business slot must resolve the original key, even after restart. A changed intent after definitive resolution gets a new identity. Read `get_operation` with original authority after a lost response. Verify fingerprint, object and current head. Preserve unknown actions and [reconciliation history](../../docs/workflow-reconciliation-safety.md). End on missing or conflicting evidence.

**Check B** — Competing manual and scheduled starts, duplicate schedule slot, new slot, crash before dispatch, lost reply after commit, changed payload, revoked recovery grant. Inspect both receipt and draft counts and keep the original uncertain run visible.

## C · Standardize later handoffs

Use one bounded item per run. Pass a server reference to a pinned `workflow.call` child only when the child is authorized. Otherwise start a separate scoped run against stored work. Keep cursors and reference selection out of prompts. End at human review, budget limit, expired lease or unavailable coverage. Re-read state on a new authorized run. Internal `decision.human` may prioritize work. Only a native decision enables a business effect.

Set finite calls, tokens, cost, step, payload, time and retry budgets on each path. Reject excess work before dispatch. Track run, step, business reference, age, blocker and next owner. Avoid customer data in workflow history, memory and diagnostics. Do not introduce a generic tool proxy.

**Check C** — Supply malicious campaign text, an invented ID, pending approval across two runs, disconnected child and exhausted budget. Prove a safe stop with no additional writes. Hand later workflows the reviewed bindings, recovery fixture and redacted example outputs.
