# 4. Enable Google Calendar availability and scheduling

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Failure to reproduce first

Add `calendar_mcp_availability_calendar_only`. With no Gmail account, connect a
Calendar read account through the same candidate composition. List two pages on
the primary calendar and request a 30-minute slot for the owner and a guest.
Assert verified times when both calendars are covered and **unknown** when the
guest is omitted. The baseline offers HTTP event permissions without a reviewed
`suggest_time` operation. Do not solve this with Gmail credentials.

## Ordered implementation

1. **Register Calendar independently.** Enable Google Calendar API
   (`calendar-json.googleapis.com`) and Calendar MCP API
   (`calendarmcp.googleapis.com`) per [setup](https://developers.google.com/workspace/calendar/api/guides/configure-mcp-server).
   Reuse the dedicated agent client, callback and identity checks in
   [batch 1](01-connector-and-oauth.md). Pin the [self-mode toolset](https://developers.google.com/workspace/calendar/api/v3/reference/mcp)
   at `https://calendarmcp.googleapis.com/mcp/v1self`. Exclude `list_calendars`,
   updates, deletes, responses and every other operation outside this table.
   Scope suffixes use `https://www.googleapis.com/auth/` plus identity defaults.

   | App and logical config | Exact product scopes | Reviewed tools |
   | --- | --- | --- |
   | `calendar_mcp-read_only` | `calendar.events.readonly`, `calendar.events.freebusy` | `list_events`, `get_event`, `suggest_time` |
   | `calendar_mcp-create_event` | `calendar.events` | same reads and protected `create_event` |

   The tool references accept `calendar.events` for all four operations. It also
   permits edits at Google. Implement the two bundles as distinct capability
   entries with alternative scope sets. Do not union the read scopes into the
   schedule request. Derive read eligibility for either bundle from policy.
   Reuse [batch 2](02-connection-and-tool-access.md) for private connect, disabled
   setup, discovery, review and enablement. Require separate selection, grant
   and account evidence for slot `calendar`. A Gmail app, URL, grant or tool
   cannot satisfy this slot even for the same subject.

2. **List and inspect.** Use explicit manual workflow `mcp.call` steps through
   the [batch 3 production path](03-read-and-draft.md). Request an explicit
   interval and IANA zone. Omit `calendarId` to select the documented primary
   default on [list_events](https://developers.google.com/workspace/calendar/api/v3/reference/mcp/tools_list/list_events),
   [get_event](https://developers.google.com/workspace/calendar/api/v3/reference/mcp/tools_list/get_event)
   and create. Refuse alternate calendars. Send local ISO `startTime`, `endTime`,
   `timeZone`, `pageSize: 10` and only the prior result's `nextPageToken` as
   `pageToken` for an unchanged query and authorization. Cap at ten pages per
   requested window. Bind the continuation to the visible committed preceding
   step as in mail selection. Show partial results on exhaustion, invalid
   continuation or repeated cursor. Never infer free time from a page.
   Fetch a selected `eventId` and match returned `id`. Keep actual instance ID,
   `recurringEventId`, `originalStartTime`, status, availability, zone and
   exclusive end. Preserve all-day date ranges as dates. A known busy overlap
   blocks the chosen slot. Unknown or incomplete data cannot certify it.

3. **Prove availability.** Use [suggest_time](https://developers.google.com/workspace/calendar/api/v3/reference/mcp/tools_list/suggest_time)
   with a confirmed interval up to seven days, duration 1–480 minutes, IANA zone
   and at most 16 distinct validated addresses including the verified owner.
   Confirm any addresses suggested in mail before sending them to Calendar.
   Use the bound address for display and freeze it with the subject reference,
   authorization and participants. Never invent a guest on an owner-only query.

   **G06** A label cannot establish who owns an accessible calendar. Extend
   `execution/mcp.rs::prepare` and `McpCall::call` with the [batch 1 proof](01-connector-and-oauth.md#ordered-implementation)
   using the actual Calendar session credential. Before each primary read,
   suggestion or creation require current verified subject and address equal
   to the frozen pair, and owner equality in every participant projection.
   Repeat after suggestion before releasing verified slots. Recheck generation,
   G05 where applicable and cancellation after network waits. No SQL locks
   span userinfo. A changed generation discards proof and session. Rebuild only
   before entry. On missing proof or drift withhold results and stop the workflow,
   including combined drafting. Reconfirm changed identity per batch 1. Apply
   G07 screening to every argument and result including both guard legs.

   Example request for a user-specified zone follows.

   ```json
   {"attendeeEmails":["owner@example.test","ben@example.test"],
    "startTime":"2027-01-12T09:00:00","endTime":"2027-01-12T12:00:00",
    "timeZone":"Europe/Berlin","durationMinutes":30}
   ```

   Use the installed `chrono-tz` database. Reject nonexistent wall times and
   require clarification of folds. Send local times without Z or generated
   offsets. If accepting an explicit user offset, verify it selects a valid
   instant in that zone. Compare intervals as instants, require positive elapsed
   duration, and present both local endpoints and zone. Validate the structured
   result against the reviewed schema and use `timeSlots[].start` and `.end`
   as `DateOrDateTime`, ignoring deprecated scalars. A returned `dateTime`
   can use a display offset different from its original IANA `timeZone`.
   Parse offset-bearing timestamps as instants, then convert to the confirmed
   zone for comparison and display. Never reinterpret their wall clock or
   reject solely on offset difference. For offsetless values require an explicit
   valid zone and a unique instant. Reject date-only timed slots, malformed,
   out-of-window or ambiguous slots and unrequested people. Apply the same
   instant conversion to timed events and creation receipts. Treat omitted
   repeated fields as empty only where established by the provider contract.

   ```text
   provider error, invalid schema, incomplete evidence → lookup failed
   nonempty omittedAttendees → unknown for listed people, no group-free claim
   complete response without qualifying slot → no matching suggestion
   otherwise → bounded verified slots, never a reservation
   ```

4. **Create only in a separate manual workflow.** Require the schedule app, a
   confirmed choice within a validated suggestion, and a fresh check for the
   exact slot including the owner. Never continue from a draft to a booking.
   A selected time from another run is only user input. Validate again on the
   schedule account. Use [create_event](https://developers.google.com/workspace/calendar/api/v3/reference/mcp/tools_list/create_event)
   with a closed request, for example

   ```json
   {"summary":"Planning","startTime":"2027-01-12T10:00:00",
    "endTime":"2027-01-12T10:30:00","timeZone":"Europe/Berlin",
    "attendees":[{"email":"ben@example.test"}],"notificationLevel":"ALL"}
   ```

   Use `attendees` for creation, never deprecated `attendeeEmails`. Require an
   explicit notification choice from `NONE`, `EXTERNAL_ONLY`, `ALL` because
   Google defaults to ALL. For the no-guest case use empty attendees and NONE.
   No recurrence, all-day write, conference, attachment, location or extra fields.
   Enforce Write, Reconcile and mandatory approval at review, publication, binding
   and dispatch. Reject an unprotected operation or forged approval even from a
   manager. Show the frozen account, primary calendar, summary, start, end,
   zone, attendees, notification setting and the conditional availability check
   on the decision page. Use the existing protected invocation, privileged reviewer
   resolution and decision submit/reopen protocol. Any change needs a fresh action
   and approval. Apply batch 3 G01 to the displayed schedule binding, G02 to
   all booking reruns and G05 to the actual privileged decider. Rejection, expiry
   and reviewer or grant revocation block creation.

5. **Close the approval delay.** A pre-approval read alone can be stale.
   Authorize a conditional create with a final read on the same connection.
   Require the explicit `suggest_time` step and approved snapshot on that slot
   in the published bundle. Include its exact tool, schemas, operation version,
   policy, arguments for the chosen interval and predecessor receipt digest in
   the frozen create evidence. Extend the typed integration invocation and its
   wire validation for that pair. The host derives this guard, never a caller
   or model. Deny missing or modified guards. Check both policies under the
   same connection lock in sorted name order on resume and at entry. Require
   both exact live schemas in MCP preparation.

   **G04 — derive both checks from the event.** In the booking workflow,
   distinguish the earlier broad search from the two required exact checks.
   Use one closed, typed projection of confirmed inputs. Validate plain addresses,
   canonicalize the domain, preserve the local part, reject duplicates or owner
   repeated as a guest, and sort for equality. Include owner in the 16-person cap.

   ```text
   guests = normalized create_event.attendees[].email set
   require guests == confirmed guest set
   participants = sorted union(frozen schedule address verified under G06, guests)
   window = confirmed (start instant, end instant, IANA zone)
   require window == parsed event window
   minutes = exact positive elapsed minutes(window) within duration bound
   expected = suggest_time(participants, window in confirmed zone, minutes)
   require initial booking read arguments == frozen final guard arguments == expected
   ```

   Reject fractional minutes, extra preferences or a different window. Empty
   `omittedAttendees` only covers people actually queried. In host
   `workflow/mcp_runtime.rs::mcp_step_request`, verify the initial read before
   dispatch and its immutable intent and receipt against the event before freeze.
   Bind the normalized projection in the operation digest. In
   `integrations/execute.rs::validate` recompute from the typed pair on both
   in-process and decoded wire paths before credential use. Compare against
   the live host's frozen invocation and vault-verified owner. Never trust an
   owner, participant list or approval supplied solely on the wire.

   Within the supervised native entry for the approved conditional action,
   execute the fixed read then at most one create on the prepared session.
   Extract the check in `GuardedCall::call` into a reusable authority check
   and invoke it again after the guard response, immediately before creation.
   Retain the single-use dispatch guard. Do not recursively dispatch
   a second job or give a generic MCP tool permission to issue arbitrary calls.

   ```text
   after approval require fresh G06 proof for the prepared schedule session
   recheck G05 decider, authority, generation and cancellation for the frozen pair
   result = call reviewed suggest_time with the exact frozen window
   require complete coverage, no omitted attendees, no known overlap
   require returned free interval contains the exact requested start and end
   repeat G06 userinfo on that same credential and match the frozen owner again
   repeat G05 decider, live authority, grant generation, lease, cancellation and deadline checks
   call reviewed create_event once with the approved arguments
   ```

   Record the guard outcome with the action evidence. A negative check issues
   zero creates. Surface the conflict or unknown availability and require a new
   selection. If normal pre-entry refusal is no longer possible, preserve the
   conservative native possible-effect state, never fabricate a provider receipt
   or retry the write. A crash between checks and settlement follows batch 3
   reconciliation. Google offers no atomic identity check and reservation.
   Directory propagation lag or changes after the last proof can still invalidate
   the result. A suggestion describes the check instant only. Validate returned
   Event `id`, status,
   time range and any echoed account/attendees against the request, allowing the
   documented automatic organizer addition. Only a verified success shows
   **Event created** with a safe HTTPS `calendar.google.com` event `htmlLink`
   or the escaped ID. Ambiguous success requires checking Calendar.

6. **Keep the combined flow read-only on Calendar.** Add
   `samples/calendar-mcp-availability.json`, `samples/calendar-mcp-create-event.json`,
   `samples/calendar-mcp-list.json` and `samples/gmail-mcp-scheduling-reply.json`.
   Use the sealed capture and effect assertions from batch 3, including the
   conditional guard in the scripted booking. For a scheduling reply enforce
   `get_message` on mail → `suggest_time` on the independent read-only calendar
   → deterministic rendering of at most three validated local intervals and
   zone → `create_draft` on the original mailbox. No calendar title, attendees,
   location, description or raw output in the draft or model context. Do not
   let the model invent times. Missing consent, partial availability, no slot
   or account drift ends with an explanation and zero writes. Neither this graph
   nor its binding can include an event-write or mail-send tool.

## Exit evidence

Use [common gates](README.md#implementation-and-proof-conventions) and repeat the
[batch 2 browsers](02-connection-and-tool-access.md#exit-evidence) for both choices.
**New** filters `calendar_mcp_availability_`, `calendar_mcp_booking_`,
`calendar_mcp_combined_`, `calendar_mcp_oauth_`. Repeat **earlier** `gmail_mcp_`
and **existing** `workflow_mcp_`, `vault_workflow_mcp_`, `integration_portability_`,
`integration_service_contract_` and `node --test scripts/tests/workflow-samples.mjs`.

Test Calendar alone, both connection orders, all four grants on one subject,
cross-product denial, renewal failures and local revocation isolation. Cover a
second page, repeated cursor, all-day and recurring instances, spring gap, fall
fold, omitted guest, empty result and malformed response. Race two decision
submissions, competing workers, grant revocation between guard and create, and a
busy interval introduced while approval is pending. Assert no create on any
denial, exactly one on approved success, no duplicate after a dropped response
and no invitations or Calendar writes from a scheduling reply.
Add these **new** selectors with real starts and reviewer submissions.

- `calendar_mcp_availability_g06_identity` and `calendar_mcp_booking_g06_identity`
  keep the same subject but change verified email after consent, while awaiting
  approval and behind a barrier after the guard response. Keep the old address
  accessible and free and the actual new primary busy. Exercise cached and
  refreshed tokens, missing proof and transient userinfo failure. Count exact
  token matches at the fixture. No verified result from a drifting check, no
  combined draft or creation. Unchanged free control yields a verified slot and
  one separately approved event. Reconnect and confirm the new busy identity
  to show a valid negative result.
- `calendar_mcp_availability_g07_screen`, `calendar_mcp_booking_g07_screen` and
  `calendar_mcp_combined_g07_screen` block valid malicious input before call and
  valid malicious read or guard output before use. Require no verified slot from
  that result or downstream write. Block a create response after one effect and
  require reconciliation. Clean controls return slots, one approved event or
  one scheduling draft respectively.
- `calendar_mcp_availability_display_offset` verifies 09:00Z displays as 10:00
  in Berlin on 12 January 2027 despite original zone Europe/Berlin. Reject an
  offsetless ambiguous local time.
- `calendar_mcp_booking_g04_guests` mutates each check independently in authored
  source and the wire pair. Omit, add or substitute a guest, change owner, zone,
  time or duration with otherwise valid approval and empty omissions. Zero
  creates. Positive owner plus Ben appears in both reads, Ben alone in the
  approved guest list, one event.
- `calendar_mcp_booking_g05_decider` demotes only a distinct approving admin
  after submission or behind a barrier after the final suggestion. Zero creates
  despite unchanged owner, actor and eligible alternate. Unchanged control creates once.
- `calendar_mcp_booking_g02_rerun` repeats both G02 rerun races with an approved
  event, attempting approval again if any sibling appears. Assert no sibling,
  no new approval and exactly one applied event with server deduplication off.

[Live checks](05-replacement-and-verification.md#separate-live-acceptance) are separate.
