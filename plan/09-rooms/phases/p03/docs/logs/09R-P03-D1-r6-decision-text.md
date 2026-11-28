## Gate 09R-P03-D1 r6 (2026-11-25) — mid-batch amendment: assumptions the B1 runtime contradicted

r1–r5 stand, with these changes. Each was found by the production-engine test
`room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion` (two agents, scripted model).

- **G1 → a reply in a room stays in the room (amends D1.8 and the message route contract).** Contradicted assumption:
  that a turn's final reply routes like a desk reply. `message.rs::reply_target_on` routes by the source's audience,
  and a product-composed room message is stored `external_conversation` with an RFC id, so the first agent's reply
  became an **email** to the asker, and the successor agent's run then failed: its source (the first agent's
  outbound reply) is neither received email nor internal (`only received email or internal messages can be
  answered`). Change: `RouteTarget::ReplyInternal` gains `conversation: bool`. When the source's target is a room,
  every reply (final reply and the explicit `message.reply` tool alike) is `ReplyInternal { conversation: true }`:
  a conversation entry in the room thread, `internal_only`, no delivery. Desks and principal inboxes are unchanged
  (`conversation: false` → note). The planner, the publish-plan matcher, `channel_reply_publication_matches`
  (`entry_kind`) and the proposal guard (`conversation` must equal "the context channel is a room") follow it.
  Email transport out of rooms stays p05's (09R-C003 item 6, `room_transport_`).
- **G2 → the final author comes from the member binding (makes D1.8's author rule concrete).** Contradicted
  assumption: that `message_author_on(Final)` yields the exchange's agent. The autonomous workflow ends on a
  `data.map` step, so the terminal execution has no exchange; on a desk target the author fell back to System and
  the fence refused the publication. Change: for a `Final` author whose run's binding has a `member_principal_id`,
  the author is that member; if the terminal execution's exchange names another agent the route is refused
  (impersonation). The SQL twin `workflow_message_sender` gets the same rule, so `workflow_message_author_matches`
  and the publication linkage check agree with the planner.
- **G3 → the successor intent's `internal` origin is proved by its published decision (amends D1.8).** Contradicted
  assumption: that origin `internal` needs nothing else. `message_internal_relay_proved` requires every `internal`
  intent's message to carry a relay delivery proof. Change: that deferred check also accepts a message that is the
  published reply of a `room_turn`-owned decision (same transaction). The origin stays `internal`, as gated.
- **G4 → room-turn owners are root runs.** `channel_reply_publish_authority::lock_run_on` and
  `agent_preparation.rs` equated "root run" with `owner_kind = 'ingress'`; both now use `owner_kind <> 'call'`.
- **G5 → dropped recipients are recorded on the decision.** D1.8's "recorded on the decision" is
  `channel_reply_decisions.dropped_recipients uuid[]` (NULL, or 1–16 ids and only when `published`).

Verification: the e2e test above (G1–G4), plus `room_reply_recipients_resolve_by_handle_then_unique_label` (unit);
the G1 desk/direct regressions are the existing reply route and publication suites, run in the focused checks.
