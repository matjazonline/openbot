# 4. Enable Google Calendar availability and scheduling

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Depends on** [connector registration](01-connector-and-oauth.md) and
[tool approval](02-connection-and-tool-access.md). Calendar must work without Gmail.
Only the scheduling reply example also uses [the Gmail draft workflow](03-read-and-draft.md).

## Ordered work

1. **Register Calendar.** Follow [Google's setup guide](https://developers.google.com/workspace/calendar/api/guides/configure-mcp-server).
   Enable Google Calendar API (`calendar-json.googleapis.com`) and Calendar MCP API
   (`calendarmcp.googleapis.com`). Reuse the dedicated Google MCP OAuth client and callback
   from batch 1. Pin `https://calendarmcp.googleapis.com/mcp/v1self` as a separate exact
   destination. Confirm the [toolset](https://developers.google.com/workspace/calendar/api/v3/reference/mcp)
   against authenticated discovery. If Google requires an unsupported approval interaction,
   explain the block and leave the action unavailable. Never retry through REST.
2. **Offer separate consent.** Add Calendar to the vault and Integrations with its own app
   IDs, token records, company binding and operation grants. Retain the identity scopes.
   Use the following Google scope suffixes under `https://www.googleapis.com/auth/`.
   Validate the granted scopes on connection and refresh. Keep each product optional.

   | Calendar choice | Calendar scopes | Eligible tools after review |
   | --- | --- | --- |
   | Read and suggest times | `calendar.events.readonly`, `calendar.events.freebusy` | `list_events`, `get_event`, `suggest_time` |
   | Read and schedule | `calendar.events` | Same reads plus `create_event` with approval |

   The write scope also permits other edits at Google. Enforce the tool allowlist at
   discovery, authoring and dispatch. Exclude event updates, deletion and invitation
   responses. Start with the primary calendar, avoiding calendar-list permissions.
3. **Implement reads.** Use explicit `mcp.call` steps with a Calendar slot. List events
   for a requested interval with bounded pagination. Fetch a specific event by its ID.
   Preserve time zones, all-day dates and recurrence instances. A partial page or failed
   read cannot establish that a time is free.
4. **Suggest times.** Pass the confirmed participants, interval and duration to
   [suggest_time](https://developers.google.com/workspace/calendar/api/v3/reference/mcp/tools_list/suggest_time).
   Use the requested IANA time zone and the tool's local-time format. Clarify ambiguous
   daylight-saving times before booking. Surface `omittedAttendees` as unknown availability.
   A suggested time is not a reservation. Distinguish no matching slot from a failed lookup.
5. **Create one approved event.** Keep scheduling a separate write. Before
   [create_event](https://developers.google.com/workspace/calendar/api/v3/reference/mcp/tools_list/create_event),
   show the exact account, calendar, title, start, end, zone, attendees and invitation
   notification setting. Google defaults to notifying all attendees. Make the notification
   choice explicit and include it in the approved arguments. Use `attendees` for creation.
   Require fresh approval on changes and recheck authority before dispatch. Do not book if
   the chosen slot is now known to conflict. Return the confirmed event ID and a validated
   link when available. Reconcile an unknown write outcome before another attempt.
6. **Ship runnable examples.** Add `samples/calendar-mcp-availability.json` and
   `samples/calendar-mcp-create-event.json` with synthetic fixtures. Add a scheduling
   reply example that binds independent Gmail and read-only Calendar slots, reads the
   selected request, checks availability and saves suggested times in a Gmail draft.
   Include only proposed times and their time zone in the reply, never private event
   details. Treat participants and meeting requests extracted from mail as untrusted
   until confirmed. The reply workflow must have no event-write or mail-send tool.

## Focused checks

- Add `calendar_mcp_` tests through production composition, consent, binding and the worker.
  Test Calendar alone, Gmail alone and both connection orders with the same Google identity.
  Refuse cross-product credentials and mixed grants. Verify a revoked grant stops subsequent
  access and failed refresh is surfaced for each affected account.
- Exercise a daylight-saving transition, an all-day event, missing attendee availability,
  pagination, read-only write refusal, approval rejection, changed attendees and a dropped
  response after creation. Assert one event on approved success and zero writes on denial.
  Assert the combined example produces one draft, zero invitations and zero calendar writes.
- Run `cargo test --locked --offline calendar_mcp_`, `cargo test --locked --offline gmail_mcp_`,
  `cargo test --locked --offline integration_portability_`, `python3 scripts/integration-boundary.py`
  and `python3 scripts/workflow-sample-boundary.py`. Repeat the batch 2 browser checks
  for both Calendar permission levels.

## Live checks after the batch 5 switch

Use a dedicated Google test account and synthetic events. Verify an existing event and a
free interval, reject a proposed booking, then approve a single event without guests.
Compare the returned ID and local times with Google Calendar. Check that the read-only app
cannot create an event. Report any unsupported server approval flow or unavailable live
test separately from the local results.
