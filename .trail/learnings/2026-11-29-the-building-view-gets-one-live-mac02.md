---
title: "The building view gets one live stream of its own, filtered on the server, and the existing streams stay as they are"
author: Mac02
date: 2026-11-29
branch: ui-departments-2
cost: { minutes: 28, tokens: 217600 }
id: l-1a63b0af
scope: repo
status: active
src: agent
touches:
  - plan/ui-department/phases/ws2/docs/HANDOFF.md
  - plan/ui-department/phases/ws2/docs/REVIEW.md
  - plan/ui-department/phases/ws2/docs/TASK.md
  - plan/ui-department/phases/ws2/docs/agent-review-findings.md
  - plan/ui-department/phases/ws2/docs/agent-review-notes.md
  - plan/ui-department/phases/ws2/docs/logs/UI-DEP-WS2-B7-R1.evidence.json
  - plan/ui-department/phases/ws2/docs/logs/b7-r1-reviewer-targeted-rebuilt.txt
  - plan/ui-department/phases/ws2/docs/logs/b7-r1-reviewer-targeted.txt
  - plan/ui-department/phases/ws2/docs/logs/b7-r1-targeted.txt
  - plan/ui-department/phases/ws2/docs/logs/b7-r1-without-change.txt
---

## Decided
User decisions, 29 Nov 2026, for live updates in the planned building view:
- Reuse the existing pipeline: database notifications, one listener, in-process broadcast, server-sent event routes.
- The building page opens one stream for everything it needs, as named events. The view's topics and floor go in the stream URL, and the page reconnects when the view changes.
- Do not merge or refactor the streams other pages already open. Rely on HTTP/2 in production so the per-site connection limit does not matter.
- Agents are drawn as one seat per desk-and-agent pair, and the floor shows distinct agents and seats as two separate counts.

## Tried and ruled out
- Sending every event to the browser and filtering there by view: the browser would see ids and timing of work on desks the viewer cannot read, and every tab would carry the whole company's traffic. The browser only routes named events.

## Watch out
- The HTTP/2 choice depends on production serving browsers over HTTP/2, which was assumed, not measured. The app name in the deploy config does not resolve as a public host, so a check needs the real hostname.
- Local development is HTTP/1.1, where about six connections per site are allowed across all tabs.

In the code: `wake_ups` in src/adapters/http/routes/live_updates.rs filters after authorization; `run_mailbox_event_listener` in src/infra/events.rs is the single listener. Check a host with `curl -sI -o /dev/null -w '%{http_version}\n' https://<host>/` (prints 2 for HTTP/2).
