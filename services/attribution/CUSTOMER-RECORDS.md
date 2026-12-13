# Customer records

How the service keeps track of the people and businesses a store talks to, what it does
with that record, and what it does not do. Exact request and response shapes are in the
[OpenAPI contract](contract/attribution.openapi.json); permissions, limits and focused tests
are in the [README](README.md#customer-records); report semantics are in
[REPORTING.md](REPORTING.md).

**The service records outreach; it does not send it.** No route sends an email, a message or
a call. A sender (a person, a script or an Openbot automation) sends through its own
channel and then tells the service what happened by recording an activity. Everything here
is built so that the sender can check before sending and record afterwards.

## The model

- A **profile** is a person or an organization in one store. A person may belong to one
  organization of the same store (`organization_id`). A profile has a display name, up to
  16 KiB of attributes, up to 64 tags and up to 32 identifiers.
- An **identifier** is an email address, a phone number, a domain or an external
  reference (`namespace:value`). It is normalized on write and names at most one profile.
  `POST /v1/profiles/resolve` finds the profile behind any of the given identifiers,
  creates one when none matches, and adds new identifiers to a match. It never merges two
  profiles: identifiers owned by different profiles are 409 `identifier_conflict`.
- A **do-not-contact entry** covers one identifier, or with kind `domain` every email
  address at exactly that domain. Entries are not linked to a profile and outlive it.
- An **activity type** is a store's own declaration of something it tracks (`email.sent`,
  `call.made`): a channel, a direction (`outbound`, `inbound`, `internal`), typed properties
  and optionally a stage. No types are built in; the contract example
  `activity-types-starter.json` is a starter set.
- An **activity** is one recorded happening of a declared type on one profile, at its
  `occurred_at`, optionally naming a campaign and an ad. Activities are never edited.
- A **campaign** has an ordered list of stages, some of them final, plus the implicit final
  stage `stopped`. An **enrollment** places one profile in one campaign once, optionally
  with a variant (one of the campaign's ads, which never changes afterwards). Every stage
  change of an enrollment writes one history row.
- A **segment** is a saved rule over a store's profiles, evaluated whenever it is read.

## Safe retries with `activity_key`

Every activity carries a caller-chosen `activity_key`, unique per store. Send the same key
with the same request as often as needed: the first call stores the activity (201), and
every repeat returns the stored one (200) without storing or moving anything again. The
same key with a different request is 409, which points at a bug in the caller. Competing
deliveries of one key, and a retry after a commit whose acknowledgement was lost, store
exactly one row. Choose a key that identifies the real event, such as the message id your
mail system assigned, never a random value per attempt.

The other customer-record writes need no key: repeating one reproduces its outcome from
the stored state (a resolve matches, a tag is set membership, a repeated enrollment returns
the existing one, an erasure repeats as 202).

## Contactability: check before sending

`POST /v1/contactability` takes up to 32 identifiers and answers, for each, whether it may
be contacted. It does not reveal whether a profile exists. A profile also shows its
`contact_status`. An entry applies at once: the check is correct the moment the entry
commits.

The service does not stop a sender from sending. If an outbound activity is recorded for a
suppressed profile anyway, it is stored with `suppressed_at_write=true` and counted as
`suppressed_outbound` in activity analytics: it is a violation to investigate, not a
request to refuse.

A do-not-contact entry also stops the profile's enrollments that are not in a final stage
(moving them to `stopped`). An exact entry does so in the same transaction; a domain entry
does so through the maintenance worker shortly after. Lifting an entry reopens nothing.

## Unsubscribe links and their email headers

`POST /v1/unsubscribe-links` returns one link per store and address for one of a profile's
email or phone identifiers, together with the two header values the message should carry:

```text
List-Unsubscribe: <https://attribution.example/u/{token}>
List-Unsubscribe-Post: List-Unsubscribe=One-Click
```

Asking again returns the same link; an address that is already suppressed is refused (409
`suppressed`), because there is nobody left to send to.

`GET /u/{token}` only shows an Unsubscribe button: mail security filters open links when a
message arrives, so opening the link must change nothing. `POST /u/{token}`, from that
button or from a mailbox provider's one-click request, adds a do-not-contact entry (reason
`asked`) and stops the address's enrollments in the same transaction. It needs no session
or cookie, a repeat changes nothing, and the page never shows the address, the profile or
the company. While the company is suspended or deleted the unsubscribe is not recorded and
the page says so, so the person can retry or reply to the message.

## Prospect links and the scanner rule

A prospect link is a tracked link made for one organization (never a person), so that a
click can be recorded on that organization's timeline. They are off by default; an
integration administrator turns them on per store, acknowledging that the store has a legal
basis for per-recipient tracking.

`POST /v1/prospect-links` takes the organization, an ad, a destination and a placement. It
enrolls the organization in the ad's campaign with that ad as its variant. While the
setting is on, a click is stored like any click and, in the same transaction, a
`link.clicked` activity is recorded on the organization. Bot and prefetch clicks get no
activity. While the setting is off, prospect links redirect and store nothing.

Mail security scanners also follow links, usually right after delivery and often all the
links of a message at once. **Scanner rule 1** therefore marks a click `scanner_suspected`
when it comes within 120 seconds of the link's creation, or within 5 seconds of a click on
another prospect link of the same organization. Create the link just before sending, so
the first window covers the delivery scan. A suspected click is stored but never moves a
stage, is left out of the `activities` and `profiles` counts of activity analytics (shown
as `suspected_clicks`), and does not count in a segment's `link.clicked` leaf.

## The rule language

A segment rule is a tree of at most depth 4 and at most 32 leaves:

- `{"all": [...]}`, `{"any": [...]}` and `{"not": rule}` combine rules;
- `{"tag": "vip"}`, `{"kind": "organization"}` and `{"contact_status": "allowed"}`;
- `{"attribute": {"key": "city", "op": "eq", "value": "Ljubljana"}}` with operators `eq`,
  `neq`, `lt`, `lte`, `gt`, `gte`, `in`, `contains` and `exists`;
- `{"activity": {"type": "email.sent", "min_count": 2, "within_days": 30}}`, optionally in one
  campaign;
- `{"enrollment": {"campaign_id": "…", "stage": "replied"}}`, optionally with a variant.

Comparisons are typed: an operator first checks the stored type, and a different type, an
array or a missing key is simply false. So `neq "x"` matches only other strings, while
`not {eq "x"}` also matches numbers, arrays and profiles without the key. Numbers compare
numerically (`1` equals `1.0`); an array attribute matches only `contains` and `exists`.
A rule compiles to one parameterized statement; no text from the caller becomes SQL.
Campaigns, ads, stages and activity types named in a rule must exist in the segment's store
when it is written. Membership is never stored: each read evaluates the rule now.

## Stages and the campaign flow

A stage moves in two ways. An activity whose type carries a stage that the activity's
campaign lists moves the enrollment forward by list position, enrolling the profile if it
was not enrolled; it never moves backward, out of a final stage or out of `stopped`. A
user with `links:manage` or a key with `profiles:write` can set any stage with
`PATCH /v1/enrollments/{id}`, except that a
suppressed profile can only be stopped or set to a final stage.

`GET /v1/campaigns/{id}/flow` is a cohort view: the enrollments that entered the campaign in
the chosen interval, optionally of one variant or within a segment. It counts from the
retained stage history:

- `entered` counts each enrollment that ever entered a stage once, however often it came
  back; `now` counts those there now;
- a move between two stages counts the enrollments that made it at least once, and its
  `share` is that number over the stage it left, so it lies between 0 and 1;
- the median days of finished stays and of stays still waiting show how long a stage holds
  people;
- stages come in list order, then the final stages, `stopped`, and stages no longer listed.

Stage history is kept as long as activities (`ATTRIBUTION_ACTIVITY_RETENTION_DAYS`), so the
flow of an old cohort shrinks as its history expires, while each enrollment keeps its
current stage. See [REPORTING.md](REPORTING.md#customer-record-reports) for the exact
definitions and the activity analytics.

## Retention and erasure

Activities and stage history expire after `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`. A profile
that shows no sign of life for `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` is erased. A sign
of life is a resolve, update, tag, activity, enrollment change, unsubscribe link or
prospect link for it; reads, exports, do-not-contact entries and a recipient's unsubscribe
are not (the README lists them exactly). An integration administrator can erase
a profile at once with `DELETE /v1/profiles/{id}`, optionally adding do-not-contact entries
for all its identifiers first, and can export everything stored about it with
`GET /v1/profiles/{id}/export`. After erasure the contact's identifiers remain only in
do-not-contact entries and, for a suppressed address, in its unsubscribe token, so that
the person stays unsubscribed. Details are in the
[README](README.md#retention-erasure-and-export) and [operations.md](operations.md).
