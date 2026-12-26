---
title: Settle definitive Sheets rejections via structured receipts while keeping lost writes in reconciliation
author: Mac02
date: 2026-12-26
branch: gmail
id: l-8517c1c3
scope: repo
status: active
src: agent
touches:
  - src/adapters/http/pages/workflow_decision.rs
---

## Decided
- For Google Sheets post-entry definitive rejections that prove Google did not apply the call (`-32021` `MissingRequiredClientCapability`, `429`/`-32029` quota refusal, and read-only retry exhaustion), commit a structured `isError: true` receipt carrying `_meta["openbot/sheetsError"]["kind"]` in `NativeCall::invoke`, and reject any provider-supplied `_meta["openbot/sheetsError"]` in `McpCall`. Because a receipt row is committed, `workflow_action_retry_safe` returns `true` and `McpActions::run` settles the run to terminal `failed` (`mcp.interaction_required`, `mcp.quota_exceeded`, `mcp.unavailable`) with zero reissues on replay, without breaking `doop_connection_authentication_after_entry_stays_unknown_and_never_reissues` or write reconciliation for lost responses.
- Guard custom approval reviewer cards in `workflow_decision_section` (such as `data-sheets-approval-review`) on `view.subject == DecisionSubject::ProtectedAction` so untrusted `DecisionSubject::Business` (`decision.human`) proposals cannot spoof system-trusted action approval cards.

## Tried and ruled out
- Returning post-entry `Err(...)` for `-32021` or `429` without a receipt: `workflow_action_dispatches` already has an entry marker, so `workflow_action_retry_safe` returns `false` and parks non-write/definitive rejections in `waiting (reconciliation)` as uncertain writes.
- Retrying read-only Sheets calls on the same `OpenedCatalog` session after a transport drop: `rmcp` closes the transport on drop and leaves `pending_call` stale; transient read retry must close the old session, recheck authority on a fresh `McpPreparation::fresh_latch()`, open a fresh session, and re-verify tool schema match.
- Reading `action.request().context.approval_required` inside `decision_approvals::proposal`: `context.approval_required` starts `false` during preparation because approval is evaluated dynamically against live `workflow_mcp_operations.approval_required`; every `decision_approvals::proposal` call is for a `ProtectedAction` approval decision.

## Watch out
- Keep `workflow_sheets_picker_loader` from emitting `hx-trigger="load"` on drafts without `google-sheets-v1`, or unrelated workflow editor pages and `scripts/tests/workflow-agent-picker-browser.mjs` will receive unexpected POSTs to `/sheets-picker`.

## In the code
- `src/adapters/integrations/workflow_dispatch.rs`
- `src/adapters/integrations/execution/mcp.rs`
- `src/application/workflow/mcp_runtime.rs`
- `src/application/workflow/actions/failure.rs`
- `src/adapters/http/pages/workflow_decision.rs`
