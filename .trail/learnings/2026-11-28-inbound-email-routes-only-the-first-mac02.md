---
title: "Inbound email routes only the first envelope recipient plus Cc, so a second To address is never delivered"
author: Mac02
date: 2026-11-28
branch: plan08_ph1
cost: { minutes: 373, tokens: 2275172 }
id: l-eaffa96e
scope: repo
status: active
src: agent
touches:
  - plan/09-rooms/phases/p05/docs/logs/09R-P05-D2-r1-decision-text.md
  - plan/09-rooms/phases/p05/docs/logs/09R-P05-D2-r2-decision-text.md
  - src/application/use_cases/thread/room_api.rs
  - src/adapters/http/routes/rooms_api.rs
  - src/adapters/persistence/workflow/room_transport_e2e_tests.rs
  - src/adapters/persistence/workflow/room_api_e2e_tests.rs
  - src/adapters/smtp/server.rs
  - src/adapters/smtp/transport.rs
  - src/adapters/persistence/workflow/message.rs
  - src/application/workflow/message_planner.rs
---

## Decided
Left as is in plan 09 p05 and handed to p06 (COORDINATION 09R-C007 item 1): SMTP, Resend and SendGrid route a mail
to its first envelope recipient as `To` plus the header `Cc` addresses. Any further `To`/RCPT platform address is
ignored, so a desk listed second in `To` silently gets nothing. Room rules that refuse "room + another destination"
(`RoomNotAlone`) only see that other destination when it is in `Cc`.

## Tried and ruled out
Testing room + desk over SMTP/Resend with the desk as a second `To`/RCPT: the mail was accepted into the room and
the desk was never a candidate. That was not a room bug; routing never saw the desk.

## Watch out
Transport tests that want a second destination must put it in `Cc`. Separately, the ingest strips a body line that
repeats an earlier message in the same thread as quoted history, so a counterfactual that "un-quotes" a repeated
line proves nothing; use fresh text.

In the code: `parse_raw_mime_to_payload` (`src/adapters/protocols/email/authentication.rs`, `_all_rcpts` unused),
`resend_api/inbound.rs` (`received_for.first()`), `EmailIngress::route` reads `recipients_to` + `recipients_cc`;
`strip_quoted_history` in thread ingest routing.
