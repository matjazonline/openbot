
## Gate 09R-P03-D1 r4 (2026-11-25) — mid-batch amendment: the turn input stays the message input

**Contradicted assumption (r1 D1.6, last bullet of "The run is an ordinary message run"):** "Input = the base input plus
`room_members`". Admission proves a run's thread input only when its input equals `trigger_input_on(message)` exactly.
`agent_history_sessions.rs::public_input_proven` makes that comparison. Its result becomes `workflow_agent_sessions.thread_input_proven`,
which `agent_history/scope.rs::boundary_on` requires before the agent may use its per-thread conversation; otherwise
the agent falls back to a private session. A roster in the input would either never match, or match only when
the roster did not move between preparation and admission. Either way the agent would lose its thread conversation
on the room thread without any error.

**Change (replaces that clause and r1 D1.8's `room_members` input):**
- A room turn's run input is exactly the message input (`message`, `source_message`, `subject`, `sender`), so the
  thread-input proof and replay equivalence are unchanged.
- `autonomous-response.yaml` gains only the optional output `mentions` (array ≤ 16 strings, each ≤ 160 bytes) on
  the draft and reply steps. No input field is added.
- Staging resolves each `mentions` entry against the current roster: by handle (an address slug, with an optional
  leading `@`), else by an exact case-insensitive display label that matches exactly one member. Anything else goes
  to `unresolved_mentions`. The agent learns names from the conversation it already sees: the request's `@handles`
  and the history items' `author` labels.
- Everything else in D1.8 stands: the field is the only recipient source, recipients are frozen on the proposal,
  and publication rechecks membership.

Verification: `room_turn_order_` asserts that the second agent's run has `thread_input_proven = true`, and that
`@handle` and display-label mentions both resolve; `room_origin_` asserts that an unknown or ambiguous name is recorded
unresolved and not addressed.
