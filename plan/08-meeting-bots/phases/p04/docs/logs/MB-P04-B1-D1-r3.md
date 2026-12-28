### MB-P04-B1-D1 r3 • Exact provider calendar aliases

2026-12-27. Coordination r5, MB-I01 r1, MB-C001 r1 and MB-C002 r1 apply. This
addendum narrows the provider operation needed for F14. Other D1 r1–2 decisions
retain their accepted scope. The R1 source digest was
`ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b`.

Before saving a rule that supplies a named calendar, use the authenticated
connection's read-only primary-calendar metadata endpoint to obtain its provider
ID. Google Calendar uses `GET /calendar/v3/calendars/primary?fields=id`. Outlook
uses `GET /v1.0/me/calendar?$select=id`. Only the bounded ID leaves the gateway
adapter. Preserve the OAuth account and authorization revision, owner, current
target authority, and configuration revision through save, including a final check
after the provider response. A matching provider ID uses the same canonical rule
scope and event paths as `primary`. Distinct named IDs retain their separate
scopes. Missing, invalid, stale or revoked metadata cannot install a named rule.

The existing Microsoft delegated `Calendars.Read` grant covers the ID lookup.
Google's current event-only scope does not authorize metadata. Add Google's narrow
`calendar.calendars.readonly` scope to the existing calendar integration
capability. Restrict its use to the exact primary ID metadata GET with a fixed
origin, path and field projection. Update OAuth and deployment documentation.
Event reads keep their existing scope, and there is no calendar write operation.
The existing provider account proof and canonical rule scope feed the unchanged
HMAC domain and occurrence suppression owner. A persisted `primary` rule and its
erasure need no added provider request. Schema remains reset-only.

Exercise both native provider gateways with a held prejoin and authenticated ID
metadata, erase an occurrence created under `primary`, and configure the same
occurrence through the provider ID. Assert one suppression, no replacement
meeting or dispatch, and normal admission for a distinct calendar or occurrence.
Race grant loss with the held metadata and prejoin responses, verify refusal
without a persisted replacement, and retain an unrelated authorized rule.
Run integration boundaries, docs checks and the exact native selection tests.
[Google metadata endpoint and scopes](https://developers.google.com/workspace/calendar/api/v3/reference/calendars/get),
[Microsoft default calendar endpoint and scopes](https://learn.microsoft.com/en-us/graph/api/calendar-get?view=graph-rest-1.0).
