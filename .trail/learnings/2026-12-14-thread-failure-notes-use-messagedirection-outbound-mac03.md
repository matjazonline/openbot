---
title: "Thread failure notes use MessageDirection::Outbound and hook both escalations::run_failed_on and recovery::route_failure"
author: Mac03
date: 2026-12-14
branch: main
id: l-b53a5357
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/escalations.rs
  - src/adapters/persistence/workflow/recovery.rs
---

Decided: Write thread failure notes as MessageDirection::Outbound + MessageRole::System (ThreadEntryKind::SystemEvent) via insert_message_on from both escalations::run_failed_on (unrouted failures) and recovery::route_failure (authored final_error: $end), using the caller's authoritative FailureCode and the 1:1 execution checkpoint row in task_harness_runs.

Ruled out:
- Using MessageDirection::Inbound: trips private_agent_notice_message_guard on private agent direct threads (open_to_public = false) without a workflow_escalation_agent_receipts row and rolls back failure settlement.
- Hooking only escalations::run_failed_on: authored final_error: $end routes intentionally bypass escalations::run_failed_on to suppress escalation ladders, so they wrote zero thread failure notes.
- Preferring task_attempts.workflow_failure_code over the caller's FailureCode: when a job fails while pending after an earlier retryable attempt, MAX(attempt_number) still points at the retryable attempt and shadows the true terminal code (e.g. workflow.run_deadline).
- Filtering task_harness_runs by workflow_attempt = MAX(attempt_number): task_harness_runs is 1:1 per workflow_execution_id and open_workflow_checkpoint leaves workflow_attempt unchanged until persist_on, so resumed attempts failing before persist_on dropped the checkpoint's last tool error.

Watch out: Whenever adding a new insert_message_on writer on thread_messages, check all AFTER INSERT ON thread_messages triggers and test both desk threads and private-agent direct threads.
