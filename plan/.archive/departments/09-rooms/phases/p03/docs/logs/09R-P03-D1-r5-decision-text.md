
## Gate 09R-P03-D1 r5 (2026-11-25) — amendments for review 09R-P03-D1-R4-N1

r4 stands, with these changes:

- **F13 → the proof accepts a room-turn claim.** `agent_history_sessions.rs::public_input_proven` also accepts
  `AdmissionClaim::RoomTurn` when the claim's company is the command's and the turn's `intent_id` equals the run's
  trigger id. The turn's intent is read inside the admission transaction, together with the turn's message equal
  to the trigger message. It then applies the same `input == trigger_input_on(message)` comparison. The `Message`
  branch is unchanged. Every other `AdmissionClaim::Message`-only site is listed in TASK as it is handled:
  `admission.rs::admit` (association re-authorization), `claim_holds`, `settle_claim`, `admission_refusal_claims::settle_on`,
  `admission_source::notice_participation` (escalation notices only; not applicable to rooms),
  `channel_reply::link_run` (ingress only; room turns link in `settle_claim`) and `service.rs::admit`
  (`WorkflowOperation::AdmitMessage`). `room_turn_order_` keeps its `thread_input_proven = true` assertion.
- **Wording:** `mentions` is added to the workflow's top-level `output_schema` (whose `additionalProperties: false`
  requires it) as well as to the draft and reply steps. Each entry is bounded at 160 **characters** (the YAML
  `maxLength`). The contract's `recipients()` checks characters, and an entry over the bound refuses the result
  as invalid, as any other schema violation does.
- **Suggestion (not adopted in B1):** showing `@handle` beside history author labels changes the shared history
  reader for every channel. It is recorded for p05's room UI and documentation work instead.
