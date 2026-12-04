## Gate 09R-P03-D1 r7 (2026-11-25) — amendments for review 09R-P03-D1-R6-N1

r6 stands, with these changes:

- **F14 → impersonation is checked over every completed exchange of the run (amends r6 G2).** For a `Final`
  author whose run's binding has a `member_principal_id`, `message_author_on` refuses the route when **any**
  completed `agent_history_exchanges` row of the run (not only the terminal execution's) names an agent other than
  the member's. `workflow_message_sender` applies the same rule: for a member run it yields the member only when no
  completed exchange of the run names another agent; otherwise the sender is NULL, so
  `workflow_message_author_matches` fails. Child runs have their own run ids and are not included. D1.1's revision
  guard (the member's own workflow) remains the first line; this is the second.
  Verification: `room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion` ends with
  `assert_foreign_exchange_refuses_authorship`. Positive case: the SQL sender is the member. Then, in a rolled-back
  transaction with triggers off, the run's exchange is re-pointed at the second agent. The SQL sender becomes NULL,
  and `final_reply_route_on` errs.
- **S2 adopted.** The proposal guard's `reply_email` branch now also requires that the context channel is not a
  room, so the database matches G1 until p05 decides email out of rooms.
