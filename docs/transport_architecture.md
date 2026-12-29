# Transport Architecture Contract

- Status: accepted
- Decision date: 2026-09-02
- Scope: canonical transport, identity, access, correlation, ingress, and delivery architecture
- Applies to: email, Slack, Microsoft Teams, WhatsApp Business, and later transport adapters

> **Terminology.** "Desk" is the product word for a channel: the UI and these documents say desk,
> while the code, tables, columns, URLs, JSON fields and `X-MailAgents-Channel-*` headers keep
> `channel` (01-departments, decision 2). A channel is either a desk or a room (`ChannelKind`, fixed
> at creation): a room is a shared conversation with an explicit roster, described in
> [rooms](rooms.md). Departments, which own desks and rooms, are described in
> [departments](departments.md).

This decision record is normative. Later domain types, migrations, use cases, and adapters must
preserve the invariants in this document. A change that violates an invariant requires a new threat
model and an explicit amendment to this record before implementation.

## Glossary

| Term | Meaning |
|---|---|
| `Channel` | The company-scoped desk or room that owns policy, memory configuration, threads and access rules. A desk's workflow bindings select its agents; a room's roster names its members, and each agent member answers through its own room member binding. |
| `TransportKind` | The supported interface family: `email`, `slack`, `microsoft_teams`, or `whatsapp`. It replaces `ChannelType`; “channel” is reserved for the business object, the product’s desk. |
| `ChannelBinding` | One independently addressable transport interface on a desk or principal, identified by `AddressTarget`. |
| `Principal` | A stable actor within one company: app user/person, agent, external person, or system actor. |
| `QualifiedIdentity` | A transport-qualified name for a principal, unique by `(transport, namespace, subject)`. The persisted identity row is `participant_identities`. |
| `AddressSelector` | Adapter-parsed addressing intent, resolved through the company address namespace to a desk, room or principal. |
| `AddressTarget` | A typed channel (desk or room, `AddressTarget::Desk`) or principal ID; each thread and binding has exactly one target. |
| External key | An opaque provider event, thread, or message key interpreted only by its adapter and qualified by the appropriate installation or binding. |
| Delivery | A durable intent to expose one canonical message through one destination binding. |
| Delivery part | One frozen provider request within a logical delivery, with a stable part ID and zero-based index. |

## Normative invariants

1. Every persisted relationship is company-scoped, and tenant ownership is enforced with composite
   foreign keys rather than inferred only in application code.
2. A `Channel` is not an email mailbox or Slack conversation. Email addresses and Slack conversation
   IDs are adapter-owned routing keys for bindings or selectors.
3. A binding owns no desk policy or message history. Pausing, disabling, orphaning, or unlinking
   a binding stops new ingress and egress through it without deleting the desk, its threads, or
   its canonical messages.
4. Principals are stable actors. Transport identities name principals but are not themselves access
   grants, team memberships, or proof that two actors are the same person.
5. Canonical messages contain no mandatory email or Slack fields. Protocol headers, raw provider
   representations, and provider correlation keys live outside `messages`.
6. External thread and message keys are opaque and binding-qualified. A canonical thread may have
   mappings in multiple bindings at once.
7. Ingress authorization requires an authenticated transport request, an active exact binding, and
   an eligible sender. Provider installation or event receipt alone is not authorization.
8. Canonical message creation, semantic deduplication, thread mapping, task creation, explicit
   delivery intents, and durable inbound-event completion are one fenced transaction where the
   transport uses a durable inbox.
9. Delivery planning never derives mirroring from a database notification. It creates durable,
   idempotent intents in the transaction that creates the message or command result.
10. Source exclusion compares binding IDs, not transport kinds. A message may mirror between two
    Slack bindings, but never echoes to its source binding.
11. A logical delivery may have multiple parts. Every provider result belongs to one stable part;
    no canonical message or parent delivery has a single provider-message field standing in for all
    parts.
12. Queue idempotency prevents duplicate intent creation. It cannot make a provider API exactly
    once. Any outcome that may have been accepted by Slack is `outcome_unknown` and is never blindly
    retried.

## Business desks and bindings

`Channel` remains the policy aggregate. One desk may simultaneously have its canonical email
binding, several Slack bindings, and later bindings for other chat providers. The binding stores
only interface concerns: transport, namespace or installation, endpoint key, display label,
lifecycle state, and explicit access/delivery policy selection. A room uses the same canonical
email binding and the same address namespace as a desk.

```mermaid
flowchart LR
    C[Business Channel<br/>agents, policy, memory, ACLs, threads]
    E[Email binding<br/>company namespace + local part]
    S1[Slack binding<br/>installation A + private conversation X]
    S2[Slack binding<br/>installation A + private conversation Y]
    F[Future provider binding]

    C --> E
    C --> S1
    C --> S2
    C -.-> F
```

A binding's namespace is the immutable scope its endpoint key is unique within: the provider
workspace for an installed transport, the company id for email. Neither a company slug nor a
deployment mail domain appears in a stored endpoint key, because both are editable or configured and
a durable key built from either goes stale when it changes.

An email alias is adapter routing syntax and resolves to the desk's email binding. A Slack
conversation ID resolves only within its installation. Neither value is the desk's identity.
`AddressSelector` represents the application addressing intent and resolves to a canonical
desk ID before delivery. External destinations, such as a third-party email address, are modeled
separately and are never smuggled into `AddressSelector`.

## Principal addresses and direct threads

Desks and addressable principals share one company-local `addresses` namespace. An address
resolves to an `AddressTarget::Desk` or `AddressTarget::Principal`; bindings, threads, messages,
workflow associations, replies and history preserve that exact target. A NULL `channel_id` alone
never means company scope: principal-owned rows carry `principal_id` and the schema enforces the
mutually exclusive shape and tenant ownership.

A person or agent has one lifetime canonical email binding. Retirement orphans the binding and
releases its live endpoint, preserving history. A returning account can restore its own person
principal; a different account with a reused email address cannot inherit that history.

Direct threads group messages by conversation and reply correlation, like desk mail. A new
unrelated message may start another thread; concurrent messages sharing a conversation key converge
on the same thread. Each principal recipient receives its own admission intent. Personal mail
appears in the product and raises a durable in-app notification. Agent creation provisions the
principal address and its published default workflow binding together, with no automatic desk.
Retained direct threads or runs prevent deleting an agent.

An agent using department rules can answer a public desk through the desk's binding. Public
direct addresses also allow external submissions without granting external read access. An
agent restricted to selected users accepts only their direct messages and cannot answer a
desk. The company owner can read direct threads. Other people can read their own personal
threads and agent threads they participate in, subject to the agent's current selection.
Current policy and binding/settings revisions are revalidated at
commit and admission.

External delivery still requires company-domain MX/inbound routing to the configured SMTP listener
or provider webhook, authenticated provider ingress, and outbound sender-domain setup. The listener
reads `INCOMING_SMTP_ENABLED`, `INCOMING_SMTP_HOST` and `INCOMING_SMTP_PORT`; SendGrid ingress reads
`SENDGRID_INBOUND_ENABLED` and `SENDGRID_WEBHOOK_PUBLIC_KEY`. Outbound SMTP uses the `SMTP_*`
settings, or the configured email-provider integration. `APP_DOMAIN_NAME` supplies the application
address domain. Access settings configure admission to an entry point; they do not configure DNS
or a provider mailbox. An already routed company domain needs no per-agent DNS record or mailbox.

## Principals and qualified identities

A principal is unique only within its company and has one of four roles in the actor model:
person/app user, agent, external person, or system actor. A principal can have several qualified
identities. A qualified identity's uniqueness scope is:

```text
(company_id, transport, namespace, subject)
```

The company prefix is mandatory in persistence even though the conceptual transport name is
`(transport, namespace, subject)`:

- Email: a deployment/email namespace plus the adapter-normalized address. Email normalization is
  case-insensitive and belongs to the email adapter.
- Slack: the installation ID plus the immutable Slack user ID. Slack identifiers retain their
  provider-defined casing and are not email-normalized.

Observation may precede linking. The first observation atomically creates or reuses one
company-scoped external principal and its qualified identity. It does **not** create company
membership, a desk principal grant, or access to any other binding. Concurrent observations of
the same identity must converge through a uniqueness constraint and transactional upsert.

Slack profile email is optional display enrichment with `provider_profile_claim` provenance. It is not
a verified email identity and never causes an automatic merge. Only an authenticated app user or a
company manager can explicitly link it to a same-company person principal. Link and unlink events
write an append-only `principal_identity_audit_events` row containing the authenticated actor,
identity, prior and resulting principal association, reason, and time; collisions fail closed.

## Access and disclosure model

The company is the tenant boundary and has one root department. Company membership is root
membership; the owner is `companies.user_id` and its root owner-role mirror, and admins hold the
root admin role. Every business desk has a required owning department, root by default.

Members desks admit the owning department's materialized one-step audience (its members and
role holders, parent Lead and direct child Leads), plus explicit principal grants and the owner
exemption. Root membership does not grant every child department. Public intake accepts outside
mail and trusts granted principals/current company members. Public never grants outsider UI reads.

App UI reads require current company membership and, for Members desks, a current view grant;
the company owner is exempt from the desk grant. The access modes are `members` and `public`.
Named email entries produce additional `configured_allowlist` grants in either mode.
Authenticated account-ID membership grants remain usable when email proof is withheld; other
channel grant provenances require current email proof. Identity qualification and incarnation
fences still apply, and direct-principal policy is independent.

Authenticated internal agents need the receiving Members desk's participate grant on root and
child desks alike. Internal source proof does not replace authorization, and admission does not
itself grant history reads. Tenant, identity-incarnation, hop and cycle fences remain enforced.

An observed external identity or membership in a provider workspace satisfies neither check.

Rooms have neither access mode's audience. A room is always members-only with no allowlist, no
public intake and no third parties; its roster rows are its only grants (provenance
`room_membership`, view and participate), and department membership, Leads and management grant
no room reads. The owner exemption applies. See [rooms](rooms.md#creating-a-room-and-its-roster).

A provider conversation binding is a separate disclosure boundary. Slack v1 uses the explicit
grant `conversation_members_read_and_participate`: after a company manager confirms a binding,
every current or future human member of that private Slack conversation may read content mirrored
there and may submit eligible messages to that one business desk through Slack. This grant does
not provide app UI access or access to other desks. Conversation membership changes may widen
the audience without an app-side ACL edit; the confirmation screen must say so.

The confirmation transaction records the manager, workspace/installation, immutable conversation
identity, safe privacy/shared/threadability flags, bot membership, member count, selected business
desk, exact access policy, validation time, and confirmation time. It stores no token or message
body. A unique active-endpoint constraint, not the UI, prevents two desks from binding the same
installed conversation.

Slack v1 rejects all of the following, even if a caller attempts to override provider facts:

- public or org-wide/default conversations;
- Slack Connect, shared, externally shared, or pending-share conversations;
- archived, frozen, or non-threadable conversations;
- direct messages and multi-person direct messages;
- conversations in which the installed bot is not a member; and
- conversations for which the installation lacks required read, history, or write scope.

Provider drift to an unsupported kind pauses/orphans the binding without deleting history. Member
count drift is recorded but does not revoke the chosen conversation-membership grant.

For inbound Slack events, installation ownership proves only which company may inspect the event.
Authorization additionally requires an active exact conversation binding and an ordinary eligible
human sender who is a member of that bound private conversation. Bot/app messages, edits, deletes,
join/leave notices, broadcasts, and unknown subtypes are ignored or audited through a closed
allowlist. V1 routes an eligible human message to the desk's position-0 active agent.

## Canonical messages, threads, and correlation

`Message` contains only protocol-neutral information: company and message IDs, author principal,
optional authored identity, body, optional subject, attachments, role, direction, correlation ID,
content hash, and timestamps. It does not require an email address, RFC Message-ID, Slack user ID,
or Slack timestamp.

Email envelope/authentication data, RFC Message-ID, In-Reply-To, References, Thread-Index, and raw
MIME/text/HTML belong in `email_message_metadata` or an email projection. Adapters expose validated
external keys and email reference candidates; application code does not parse RFC syntax. Slack
raw event data remains in the short-lived inbound inbox and safe Slack rendering/provider data
remains in delivery parts and external maps.

Provider correlation is represented as follows:

| Transport | `external_thread_key` | `external_message_key` | Qualification |
|---|---|---|---|
| Email | Adapter-selected RFC/Thread-Index thread key or validated reference candidate | normalized RFC Message-ID | email binding |
| Slack | `thread_ts.unwrap_or(ts)` | `ts` | desk binding |
| Microsoft Teams | `conversation.id` (channel thread or DM conversation ID) | Bot Framework `activity.id` | desk binding |
| WhatsApp Business | normalized E.164 customer `wa_id` (`+<digits>`) | Meta Graph `wamid` | desk binding |

Both keys are opaque outside their adapter. `(binding_id, external_thread_key)` identifies at most
one canonical thread. `(binding_id, external_message_key)` identifies at most one canonical
message, while the same key text may safely occur in another binding.

A Message-ID is therefore not a company-wide identity. The case that settles it is inter-desk
delegation: when one desk's agent mails another, the same Message-ID is one *outbound* message
on the sending desk's binding and one *inbound* message on the receiving desk's, with
different bodies, directions and threads. The pre-canonical schema keyed one row on
`(company_id, message_id)` and had to demand that both writers produce byte-identical content,
which silently broke every delegation hop whose two halves disagreed. Qualifying the key by the
binding that carried it removes that coupling.

Reply-before-root is valid. The inbound transaction resolves or upserts the external thread map
before it creates the canonical message. Therefore a Slack reply received before its root creates
the canonical thread; the later root joins the same thread through the shared external thread key.
A repeated provider key with a different canonical content hash is a collision error, never an
update of previously accepted content.

## Delivery planning and provider semantics

The application computes explicit delivery intents from a versioned policy matrix. For ordinary
ingress this includes every eligible active binding except the source binding, plus direct
destinations required by the command. An agent or workflow reply answers its originating binding:
email-origin turns use `RouteTarget::ReplyEmail`, and non-room Slack, Microsoft Teams, or WhatsApp
turns use `RouteTarget::ReplyChat` (holding only immutable source-route facts so the frozen
`route_snapshot` remains stable across publication and delivery admission). Delivering chat replies
re-check the binding's live active status at publication and at every `begin_part`, fail closed to
`AccessLevel::PUBLIC` in `knowledge_message.sql`, publish in-app only when `delivery_policy` is
`in_app_only`, and enforce WhatsApp's 24-hour customer-care window before any outbound HTTP call
(dead-lettering with `WindowExpiredTemplateRequired` and zero HTTP requests when expired without an
approved template). Quiet/context-only messages, system notes, approvals, schedules, outreach,
replies, and mirrors each have an explicit policy entry; role or direction heuristics do not
silently make a new category deliverable.

Outbound chat placement is shared across agent replies, approval cards, and cross-transport mirrors
(`ExternalCorrelationStore::outbound_thread_placement` + `derive_outbound_thread_key`): Slack posts
carry `thread_ts` from the destination binding's mapped thread or first mapped message; Teams
channel posts address `{channel_id};messageid={root}` while Teams personal chats stay flat and strip
their exact `teams-personal:{conversation_id}:` prefix before setting `replyToId` or refreshing an
activity via `PUT`; WhatsApp posts address the customer's normalized E.164 `wa_id`. When no prior
mapping exists yet on a mirror destination binding (for example before a root mirror has finished
delivering), the mirror posts top-level.

For `decision.human` steps on delivering, non-room runs triggered by a bound chat message (both
synchronous and follow-role reviewers), `park_decision` enqueues one binding notification card on
the originating chat binding alongside `message_delivery_interactive_prompts`. The card links to the
decision page (`{public_base_url}/ui/workflow-decisions/{id}`) and never embeds `proposal` payload
text; runs started by email, schedules, in rooms, or under `in_app_only` emit no chat cards. Only
when part `0` is confirmed delivered (`complete_part` or `settle_unknown_part` `ConfirmedDelivered`)
does persistence write `interactive_prompt_deliveries`. Clicking a Slack `request_changes` button
(`opens_modal: true`) opens a modal via `views.open` for verified linked `person` accounts
(`modal_opened` ignore reason; terminal `views.open` codes dead-letter on attempt 1; submitted notes
and Teams `openbot_note` values burn exposed identity link codes at decode time). Unlinked or
non-person clicks never settle decisions or open modals and receive a transport-appropriate hint:
an ephemeral POST to a strictly host-validated Slack `response_url`, or a durable WhatsApp
`SendText` reply gated by `CustomerCareWindowGuard` and woken via shared `delivery_wakeups`. Teams
answers the `invoke` with neutral text saying the click was received (malformed `from.aadObjectId`
is rejected `400 Bad Request`). In a personal chat with the bot, the outcome then follows as a
durable message, since its one reader is the clicker. Teams has no message only one person in a
channel can see, so in a channel the refreshed card shows the outcome instead. Every click that
changed nothing gets this notice, not only unlinked ones. A click that arrives before its prompt is
recorded is retried once, after the inbox's first backoff, before it is answered as no longer open.

A direct message to the app in a Slack DM or Teams personal chat that no binding covers admits no
run, because no reply could reach that conversation (ignore reason `unbound_direct_message`). In
Slack, a verified member gets one reply in the DM pointing them to OpenBots or a connected
channel. In Teams the message is ignored without a reply, since the decoder holds no connector
client.

A mirror is someone else's words, so it always says whose (finding 01 #4). A verified member shows
as `Name (member, via Slack)`; anyone else shows the identity the provider authenticated, with any
name they chose quoted after it (`+14155550123 “Maya” (via WhatsApp)`), so an outsider cannot pass
as a member by choosing a member's name. Slack text from content is escaped (`&`, `<`, `>`), so
nothing in a message can broadcast, mention, or hide a link target, and a Markdown link renders as
`label (url)`. Teams mirrors are sent as plain text. An email copy of a chat message goes only to
the desk's email-mirror recipients, a list of up to ten addresses the desk's managers set on the
desk settings page; with none listed there is no email mirror. When a mirror is delivered, its
provider key is mapped to the canonical message in the destination binding, so a reply posted under
the mirrored copy joins the original thread. Anyone the bound conversation admits to the desk may
answer there, even if they were not yet on the thread: a colleague can reply in Slack under a
customer's mirrored WhatsApp message. Email keeps the stricter rule that only the thread's existing
parties may reply into it, because a Message-ID can be forwarded or guessed.

A room adds one rule: membership never fans a message out to its members' email. An agent's answer
is a room entry, and it is also emailed (`RouteTarget::RoomReplyEmail`) only when it answers the
run's own turn that a person's received email opened: one delivery, to that person alone, from the
room's address. A room's product posts are in-app only. At delivery, `room_email_refusal_on`
re-checks that recipient's live room standing, verified bound identity and reader level against
the message's `access_level`, else the delivery is `recipient_revoked` with no provider call.

Each `message_deliveries` row identifies one canonical message and one destination binding and has
a stable application idempotency key unique within that binding. Rendering freezes one or more
`message_delivery_parts` before the first provider call. Parts have stable IDs/keys and indexes,
and each successful Slack part stores its own timestamp and external-message mapping. Establishing
a new provider thread is an ordered dependency: the root delivery records the external thread map
before dependent replies become claimable.

The system guarantees durable at-least-once work processing with fenced leases and semantic
deduplication. It does not claim exactly-once provider delivery. In particular,
`chat.postMessage` has no assumed idempotency guarantee. A timeout, connection loss, malformed or
oversized success response, lease loss after the request starts, or crash across the provider/DB
commit boundary becomes `outcome_unknown`.

Unknown Slack results are reconciled by an authenticated own-bot echo or a bounded, rate-limited
history lookup using only registered non-secret metadata: installation, binding, delivery part ID,
and content digest. A match commits the normal success mapping. Bounded exhaustion dead-letters the
part for operator action; it never automatically reposts. A manual retry despite duplicate risk
requires company-manager confirmation and an audited reason.

The lookup runs in the chat reconcile sweep (`ChatReconcileWorker`, every 30 seconds). Every part
that enters `outcome_unknown` is scheduled by the `message_delivery_parts_reconcile_schedule`
trigger. The sweep leases due parts of non-workflow chat deliveries (`FOR UPDATE SKIP LOCKED`, five
minutes) and probes them, and a probe's answer settles the part only under that live lease. A
provider's own receipt (WhatsApp `statuses[]`) settles it regardless of any lease. Absence is
claimed only over a history window that covers the send: Slack pages history from a minute before
the request started, and a window with more pages than a probe reads stays unknown; Teams counts a
listing only if it reaches back past the send. An inconclusive probe backs off (30s, 60s, 120s,
...) until the probes are exhausted. WhatsApp has no history API, so it is never probed: its part
waits for a receipt and is dead-lettered only if none arrives within 24 hours of the send.

Failures before anything reached the provider are retried, never `outcome_unknown`: a refused or
failed connection, a host that does not resolve, an Entra token request that fails for any reason
but rejected credentials, a Slack `ok:false` other than `internal_error`, `fatal_error` and
`service_unavailable`, and a credential that cannot be read from storage.

## Application ports

The contracts above live in `src/application/transport`, in the layer that consumes them. Adapters
implement them; nothing under `src/adapters` declares an abstraction the application depends on,
and `the_application_layer_imports_no_adapter_framework_or_provider_type` fails the build if that
reverses. Its exception list is the remaining work, each entry naming the step that retires it.

| Contract | What it is | Who produces it | Who consumes it |
|---|---|---|---|
| `InboundDraft` | The same message before the interface that carried it is resolved: identical content, with the provider keys still unqualified. Email forces the split — one mail addressed to `support+billing@…` arrives on two bindings, so *which* is the source is a routing conclusion. `InboundDraft::bind` is the only way to qualify the keys | Protocol ingress adapter | Ingest use case |
| `InboundRouting` | What each recipient addresses: an ordered desk pipeline, a reserved platform name, or a person. The whole address grammar is applied producing this and none of it survives | Protocol ingress adapter | Address resolution phase |
| `InboundEnvelope` | One inbound provider message: qualified author, addressed identities, bounded canonical content, attachment metadata, binding-qualified event/message/thread keys, reply candidates, typed policy facts, correlation ID, protocol extension | `InboundDraft::bind` | Canonical commit, agent dispatch |
| `IngressPolicyFacts` | `Email(EmailIngressFacts)` / `TrustedApplication` / `InstalledConversation` | Protocol ingress adapter | Ingress guard phase |
| `ProtocolExtension` | Bounded, versioned email metadata, or a reference to an already-durable stored event | Protocol ingress adapter | Canonical commit |
| `InboundCommitRequest` / `InboundCommitOutcome` | Every row one accepted message makes durable together: claimed-event fence, thread associations, task, delivery intents | Ingest use case | `InboundMessageCommitter` |
| `DeliveryIntent` | Canonical message, source binding, destination binding or explicit external destination, purpose, stable key | `DeliveryPlanner` | Delivery queue |
| `DeliveryEnvelope` / `RenderedPart` | Versioned protocol-neutral content plus a typed, bounded adapter payload, produced only after destination resolution | `TransportRenderer` | `TransportSender` |
| `ProviderSendOutcome` | `Delivered` / `RetryAfter` / `Retryable` / `OutcomeUnknown` / `Terminal` | `TransportSender` | Delivery state machine |
| `ExecutionLease<Row>` | Row ID, execution UUID, owner, expiry — typed per queue | Queue claim | Every fenced transition |

Two properties are load-bearing. `TransportSender::send` returns a `ProviderSendOutcome` rather
than a `Result`, because an `Err` erases the difference between a definite refusal and an
ambiguous one, and only the second forbids an automatic retry. And a delivery's idempotency key is
derived from purpose, canonical message and destination — the destination included, because
deduplication is by `(destination_binding_id, key)` and an explicitly named external destination
has no binding id to separate it from another recipient of the same message.

Durable task payloads carry canonical identifiers only (`InboundTaskPayloadV1`: company, desk,
thread, source message, correlation). Workers reload current entities with tenant-scoped queries.
No entity snapshot, parsed email, or raw provider content enters `background_tasks.payload`.

The payload carries three non-identifier fields, and the line is deliberate: hop count, traced
desks and the reply-delivery choice are properties of the *delivery* rather than of the message,
so no stored row holds them. Guessing any of them breaks loop protection or mails out an answer a
user asked to keep in the app. Everything the commit wrote — body, author, recipients, headers,
threads — is reloaded, so a queued run can never replay a stale copy of it.

## The inbound commit

One accepted message is one transaction (`adapters/persistence/thread/inbound.rs`). In dependency
order it takes a transaction-scoped advisory lock on `(binding_id, message_key)`, recognises a
redelivery under that lock, then resolves or opens each thread, binds each interface's conversation
key, inserts the canonical payload with its participants and email extension, associates it with
every thread, writes one binding-qualified message mapping per interface, creates or reuses the
agent-dispatch task by canonical source message ID, and creates the immediate delivery fan-out.
They become visible together or not at all.

The lock is what makes the redelivery check safe: "is this already stored?" followed by an insert
is a check-then-act, and two simultaneous SMTP sessions would otherwise both pass the check. A
redelivery returns the first delivery's canonical and task IDs, opens no thread and enqueues
nothing; a repeated key carrying *different* content is a typed collision rather than a rewrite of
a message agents have already answered.

SMTP answers only after this commit returns. A message the platform decided not to route (an
auto-reply, a reserved-address answer, a thread past its turn limit) is accepted and dropped,
because a 5xx would make the sending server retry or bounce and both make the loop worse; a message
refused on its merits is a permanent 5xx; a failure of ours — a database outage above all — is a
transient 4xx, because the message is still in the sending server's queue and a 250 there would
acknowledge something nothing had stored.

## Slack representation and routing

The installed Slack bot represents the bound business desk. Agent display names may appear in
message text, but custom bot names/icons are not requested and do not create independently
mentionable Slack agents. A message in a bound conversation routes to the position-0 active agent;
later native Slack agent sessions require a separate product and threat-model decision.

Internal addressing resolves an `AddressSelector` to a same-company canonical desk, room or principal target.
Room turns are not internal relays: an `@handle` in a room addresses that room member on the room's
own thread, never the member's direct inbox.
Email may parse a platform address into that selector, but tools and use cases do not manufacture
an email address as the identity or internal routing mechanism for another desk.

## Table ownership

| Concern / owner | Tables | May contain | Must not own |
|---|---|---|---|
| Company actor directory | `principals`, `participant_identities`, `principal_identity_audit_events` | Stable actors, qualified transport identities, bounded claims/provenance, explicit link/unlink audit | Provider membership as global authorization; auto-link decisions |
| Desk authorization | `channel_principal_grants`, `thread_principals` | Principal capabilities and canonical thread participation | Mutable email-keyed authorization |
| Integration lifecycle | `integration_installations`, `integration_credentials`, `channel_bindings`, `binding_audit_events` | Provider tenant, narrow encrypted credential, endpoint, binding policy/lifecycle, audit snapshot | Desk policy/history; secrets in list projections or audit metadata |
| Canonical conversation | `threads`, `messages`, `message_participants`, `thread_messages` | Protocol-neutral content, authorship, participation, thread association | RFC headers, Slack timestamps, raw provider payloads |
| Email extension | `email_message_metadata` | RFC/envelope/authentication fields and retained raw email representation | Canonical authorization or cross-transport correlation |
| Provider correlation | `external_threads`, `external_messages` | Binding-qualified opaque keys mapped to canonical rows and delivery parts | Provider keys embedded in canonical rows |
| Durable inbound adapter boundary | `inbound_events` | Bounded authenticated raw event, safe header facts, lease/fence, classification | Credentials, signature headers, long-term canonical history |
| Generic delivery queue | `message_deliveries`, `message_delivery_parts` | Canonical destination intent or explicitly unattributed notification, frozen provider payload, lease/fence, per-part result | Secret credentials; partial canonical attribution; a single result field for multipart delivery |

The generic delivery queue is the only delivery queue. The clean-reset schema contains no legacy
email-shaped canonical message store, delivery queue, thread key, or email-keyed participant
columns.

## Tenancy and composite foreign keys

Every tenant-owned table carries `company_id`, including association and correlation tables where
it could otherwise be derived. Every referenced parent exposes a composite unique key such as
`UNIQUE (company_id, id)`, and every child uses the matching composite foreign key. Global IDs do
not substitute for tenant scoping in a query or constraint.

```mermaid
flowchart TB
    CO[companies<br/>id]
    CH[channels<br/>company_id, id]
    PR[principals<br/>company_id, id]
    ID[participant_identities<br/>company_id, id, principal_id]
    IA[principal_identity_audit_events<br/>company_id, identity_id, actor_principal_id]
    CG[channel_principal_grants<br/>company_id, channel_id, principal_id]
    IN[integration_installations<br/>company_id, id]
    IC[integration_credentials<br/>company_id, installation_id]
    CB[channel_bindings<br/>company_id, id, channel_id, installation_id]
    BA[binding_audit_events<br/>company_id, binding_id]
    TH[threads<br/>company_id, channel_id, id]
    ME[messages<br/>company_id, id, author_principal_id, authored_identity_id?]
    MP[message_participants<br/>company_id, message_id, identity_id]
    TM[thread_messages<br/>company_id, channel_id, thread_id, message_id]
    TP[thread_principals<br/>company_id, channel_id, thread_id, principal_id]
    MM[email_message_metadata<br/>company_id, message_id]
    ET[external_threads<br/>company_id, binding_id, thread_id]
    EM[external_messages<br/>company_id, binding_id, message_id, delivery_part_id?]
    IE[inbound_events<br/>company_id, installation_id, id]
    BT[background_tasks<br/>company_id, channel_id, thread_id, source_message_id]
    DE[message_deliveries<br/>company_id, channel_id, message_id, binding_id, task_id?]
    DP[message_delivery_parts<br/>company_id, delivery_id, id]

    CO -->|company_id| CH
    CO -->|company_id| PR
    PR -->|company_id + principal_id| ID
    ID -->|company_id + identity_id| IA
    PR -->|company_id + actor/prior/result principal IDs| IA
    CH -->|company_id + channel_id| CG
    PR -->|company_id + principal_id| CG
    CO -->|company_id| IN
    IN -->|company_id + installation_id| IC
    CH -->|company_id + channel_id| CB
    IN -->|company_id + installation_id| CB
    CB -->|company_id + binding_id| BA
    CH -->|company_id + channel_id| TH
    PR -->|company_id + author_principal_id| ME
    ID -.->|company_id + authored_identity_id| ME
    ME -->|company_id + message_id| MP
    ID -->|company_id + identity_id| MP
    TH -->|company_id + channel_id + thread_id| TM
    ME -->|company_id + message_id| TM
    TH -->|company_id + channel_id + thread_id| TP
    PR -->|company_id + principal_id| TP
    ME -->|company_id + message_id| MM
    CB -->|company_id + binding_id| ET
    TH -->|company_id + thread_id| ET
    CB -->|company_id + binding_id| EM
    ME -->|company_id + message_id| EM
    IN -->|company_id + installation_id| IE
    CH -->|company_id + channel_id| BT
    TH -->|company_id + thread_id| BT
    ME -->|company_id + source_message_id| BT
    CH -->|company_id + channel_id| DE
    CB -->|company_id + binding_id| DE
    ME -->|company_id + message_id| DE
    BT -.->|company_id + task_id| DE
    DE -->|company_id + delivery_id| DP
    DP -.->|company_id + delivery_part_id| EM
```

Required database proofs include, at minimum:

- a binding's desk and optional installation belong to the binding's company;
- an identity belongs to a principal in the same company;
- desk grants and thread participants cannot reference foreign principals;
- a message author, thread association, binding map, task source, delivery, and delivery part cannot
  cross company boundaries; and
- an installation/workspace cannot be silently reused by another company in Slack v1.

All persistence reads and mutations that accept an external ID predicate on the caller's
`company_id`. Cross-company IDs return not found and never create an audit event.

## Trust boundaries

```mermaid
flowchart LR
    UE[Untrusted email bytes]
    US[Untrusted Slack webhook bytes]
    EA[Email adapter<br/>envelope/authentication + normalization]
    SA[Slack raw-body authentication<br/>HMAC, replay window, app + installation]
    IB[Durable bounded inbox<br/>fast acknowledgement]
    NA[Slack adapter normalization<br/>closed event policy]
    AZ[Principal + exact active binding<br/>authorization]
    TX[Atomic canonical commit<br/>maps, message, task, delivery intents]
    Q[Generic delivery queue]
    CR[Narrow credential store]
    PV[External provider]

    UE --> EA --> AZ
    US --> SA --> IB --> NA --> AZ
    AZ --> TX --> Q
    CR -->|secret only at send time| Q
    Q --> PV
    PV -.->|authenticated echo / bounded lookup| Q
```

- Slack authenticity is established over the exact bounded raw body with timestamp replay defense,
  app ID validation, and constant-time signature comparison before trusted JSON parsing. Durable
  storage precedes a successful event callback response.
- Email authentication/envelope facts are interpreted only by the email adapter. Public SMTP or
  webhook headers, including `X-MailAgents-*`, never establish trusted internal delivery.
- Manager sessions plus CSRF/origin protection authorize installation, identity-link, and binding
  changes. Provider metadata is re-fetched and validated immediately before binding confirmation.
- Credentials are encrypted, company/installation/kind scoped, omitted from broad entities and
  logs, and loaded through the narrow sender path only after lease ownership is rechecked.
- Canonical bodies, provider payloads, profile claims, and Slack mrkdwn remain untrusted content.
  They are bounded, decoded fallibly, and never interpreted as authorization or system commands.

## Inbound-event state machine

This is the required state model for generic inbound events and Slack Events API handling. Only
`processing` owns a complete live lease `(execution_uuid, owner, locked_at, lock_expires_at)`.
Every owner transition from `processing` is fenced by the execution UUID and a live lease. The
reaper may change only an expired row and must guard against a replacement execution.

```mermaid
stateDiagram-v2
    [*] --> pending: authenticated durable insert
    pending --> processing: atomic claim / new execution fence
    retryable --> processing: available_at reached / claim
    processing --> completed: canonical commit succeeds
    processing --> ignored: closed policy says non-message
    processing --> retryable: definitely transient failure / bounded backoff
    processing --> dead_letter: poison or attempts exhausted
    processing --> retryable: lease expires before final commit / reaper
    retryable --> dead_letter: attempts exhausted
    completed --> [*]
    ignored --> [*]
    dead_letter --> [*]
```

`pending`, `retryable`, `completed`, `ignored`, and `dead_letter` have no lease fields. Slack's
`event_id` deduplicates delivery into the inbox; `(binding_id, ts)` separately deduplicates the
semantic canonical message. Completion of a handled message is part of the same transaction as
identity/thread resolution, external maps, canonical message, task, and delivery intents. A crash
before that commit leaves the event retryable; a crash after it produces a harmless duplicate.
`LISTEN/NOTIFY` may reduce latency but never chooses deliveries and is not required for recovery.

## Delivery and part state machines

Only a `sending` parent delivery owns a live lease. Parts never own independent leases; every part
mutation is joined through the parent's live execution fence.

```mermaid
stateDiagram-v2
    [*] --> pending: idempotent delivery intent + frozen parts
    pending --> sending: dependency delivered + atomic claim
    retryable --> sending: available_at reached + claim
    sending --> delivered: every part delivered / fenced commit
    sending --> retryable: acceptance definitely impossible / backoff
    sending --> outcome_unknown: provider may have accepted request
    sending --> dead_letter: terminal payload/provider error
    sending --> retryable: expired before request_started / reaper
    sending --> outcome_unknown: expired after request_started / reaper
    pending --> dead_letter: dependency terminal / causal reason
    retryable --> dead_letter: attempts exhausted
    outcome_unknown --> delivered: own-bot echo or bounded lookup finds exact part
    outcome_unknown --> dead_letter: reconciliation exhausted
    outcome_unknown --> pending: audited manager override / duplicate risk accepted
    delivered --> [*]
    dead_letter --> [*]
```

```mermaid
stateDiagram-v2
    [*] --> prepared: deterministic render frozen
    prepared --> sending: parent begins part under live fence
    retryable --> sending: parent resumes at first unfinished part
    sending --> delivered: provider key mapped in fenced transaction
    sending --> retryable: definitely not accepted
    sending --> outcome_unknown: acceptance ambiguous
    sending --> dead: terminal result
    outcome_unknown --> delivered: echo/history reconciliation
    outcome_unknown --> dead: bounded reconciliation exhausted
```

A parent is `delivered` only when every part is delivered. Any unknown part keeps the parent
`outcome_unknown`; a dead part makes the parent `dead_letter`. Reconciliation and manual override
retain the original stable part ID, index, payload, and digest. Automatic retry of an unknown Slack
part is forbidden.

### Three decisions the email implementation settled

**`pending` and `retryable` are both claimable.** A failed attempt lands in `retryable` with its
backoff on `available_at`, rather than being reset to `pending`. The two are one claim predicate --
`DeliveryStatus::is_claimable`, which the partial index `message_deliveries_claimable_idx` and a
test are both derived from -- but they are distinct rows to a reader and to the stuck-work census:
"queued and never tried" and "tried and failed" are different things for a human to look at.

**Rejection bounces are standalone notifications on the same queue.** A bounce answers a message
the application deliberately refused to store, and an unknown company address has no tenant,
desk, canonical message, or binding to borrow. The attribution columns are nullable only as one
all-or-none group: a database check permits either a complete tenant-scoped tuple or no tuple plus
an explicit external destination and `notification` purpose. A separate partial unique index
deduplicates standalone `(transport, idempotency_key)` rows. Their frozen parts use the same claim,
lease, retry, ambiguity, and worker path as canonical deliveries; no detached SMTP task remains.

Reserved `_` address replies and account confirmation codes remain direct system-mail operations:
the former is generated during address preflight, and the latter must stay atomic with registration
before it can move to this queue.

Everything else with a desk behind it *is* on the queue, including the notices that used to be
fire-and-forget: an approval request and a stop notice are now written as system-authored canonical
messages in the thread they concern, in the transaction that queues their delivery. A task parked
on an approval nobody was told about is not a state this can reach any more, and the conversation
shows that a human was asked.

**A producer says what it answers; only the email adapter writes a header.** `EmailThreading` has
three arms -- `Standalone`, `Received { in_reply_to, references }`, and
`Anchored(ConversationAnchor)` -- and `EmailRenderer` turns whichever one it is handed into
`In-Reply-To:` and `References:`. `Anchored` is the arm for a producer that answers nothing that
was ever received. The legacy scheduled dispatch was the one such producer and used to build its
own `<schedule-run-...>` id, which put a value no mail was ever sent under into a live
`In-Reply-To:`: it threads onto nothing in a recipient's client, and no inbound reply can resolve
it back here. An anchor is instead an opaque durable key, so a retry files under the first
attempt, two producers never share a conversation, and a producer that later delivers over Slack
hands the same key to a renderer with no use for it. Since p08 schedules start workflow runs, which
send through `message.send`/`message.reply`; nothing produces an anchor today.

## The abstraction gate

`scripts/transport-boundary-check.sh` runs in CI beside formatting, offline compilation,
migrations, the database suite, Clippy and the stack budget. It replaces a structural limitation
that the email-shaped spine used to provide for free: while every canonical message was an email
row, a transport type could not reach the application layer without the compiler objecting. The
canonical spine is transport-neutral now, so nothing in the type system objects -- the script does,
before the code is merged. It fails on:

- an import of `crate::adapters`, `sqlx`, `axum`, `lettre`, `mail_parser` or `slack_morphism` in
  `src/application` or `src/domain`;
- a provider type (`EmailAddress`, `MessageId`, `SlackTeamId`, ...) in `message.rs`, `thread.rs` or
  `participant.rs`, the three canonical entities every transport shares;
- SQL naming the retired `email_messages` or `email_outbox` tables;
- a retired compatibility type (`NormalizedInboundMessage`, `ParticipantIdentity`, `ChannelType`,
  `OutboxEmail`, `OutboundSend`, `parsed_email_from_normalized`);
- a synthetic `.invalid` address, or an RFC `Message-ID` literal, outside
  `src/adapters/protocols/email`;
- an `OutboundEmail` constructed outside that same directory.

Inline `#[cfg(test)]` modules and `*_tests.rs` files are exempt from the last two: simulating what
a provider sent us is what a test is for. What the gate forbids is *production* code inventing it.

## Required sequence traces

### Email inbound and reply

1. **Authentication boundary:** the email adapter accepts bounded SMTP/webhook input, evaluates
   envelope and email authentication facts, and treats all public headers as untrusted.
2. **Principal and binding:** the normalized sender email becomes or resolves a qualified identity
   in the deployment/email namespace. Recipient adapter syntax resolves a `AddressSelector`, then
   the canonical desk's active email binding. Company membership plus desk principal ACL (or
   the explicitly configured external participation policy) authorizes ingress.
3. **External thread key:** the email adapter supplies the RFC/Thread-Index key and ordered reply
   candidates. The application upserts `(email_binding_id, external_thread_key)` before message
   creation and maps the normalized RFC Message-ID as the external message key.
4. **Canonical commit:** one protocol-neutral human inbound message, thread association, principal
   participation, task for the position-0 active agent, and policy-selected delivery intents commit
   together. Email RFC/envelope fields go only to `email_message_metadata`. For a room the commit
   queues a turn for each addressed agent member instead of a task. Before that, two refusals
   reject the whole message (SMTP answers 550 with the reason; the webhook transports queue a
   bounce): mail that addresses the room together with another destination the sender may write
   to (`RoomNotAlone`), and mail that addresses more than 16 members (`TooManyAddressees`). Routing
   reads the first envelope recipient as `To` plus the header `Cc`; further `To` addresses are not
   routed.
5. **Delivery rows:** the agent answer creates one direct `reply` delivery to the source email
   binding and optional `mirror` deliveries to other eligible active bindings. Email rendering
   freezes one part with a deterministic RFC Message-ID.
6. **Recovery point:** provider acceptance known to be impossible is retryable under the fenced
   lease. A crash or transport result that may follow SMTP acceptance is recorded conservatively
   rather than claimed exactly once; provider Message-ID and durable state support reconciliation
   and operator handling.

### Email inbound and reply through a provider MX (Resend)

The same canonical path as above, entered differently. Worth its own trace because two of the
things the SMTP listener knows for free -- the connecting IP, and the mail itself -- are not
available at the moment the request arrives.

1. **Tenant, then authentication:** Resend is configured per company, so the endpoint is too:
   `POST /webhooks/email/resend_api/{token}` carries a 32-character opaque token minted when that
   company connected its account. The token selects the row -- and therefore the tenant and the
   signing secret -- and nothing more; a token this deployment never issued, or one whose
   integration is switched off, is a 404 with no query behind it.
2. **Authentication boundary:** the request is then verified against *that company's* signing
   secret: the Svix headers (`svix-id`, `svix-timestamp`, `svix-signature`) as an HMAC-SHA256 over
   `{id}.{timestamp}.{raw body}` inside a replay window, over the exact bytes and before anything
   parses them. A valid token with a wrong signature is refused exactly as an unsigned request is.
   Which desk, which ACL and whether the mail authenticates are all decided later, with the
   message in hand.
3. **Durable placement:** the exact bytes go to `inbound_events` keyed by the *Resend mail id*, not
   the Svix delivery id, so a redelivery and a duplicate webhook for one mail collapse onto one
   row. The route then answers 2xx. It makes no provider call: the `email.received` payload carries
   no body, headers or attachments, so reading the mail costs two further round trips and doing
   them inline would earn a webhook timeout and a redelivery of half-done work.
4. **Decode under lease:** the inbound worker claims the row and the email decoder fetches
   `GET /emails/receiving/{id}`, then the signed raw-MIME URL it names, bounded by the same 20 MiB
   the SMTP listener enforces. Both calls are made with the *receiving company's* API key, read
   from `company_resend_api_integrations` at that moment; a company that has disconnected or disabled
   its integration since the event was stored fails the event terminally rather than having its
   mail fetched under somebody else's authority. One representation yields body, headers and attachments, so no two
   sources can disagree.
5. **Authentication verdicts:** only the receiving MTA saw the connecting IP, so SPF cannot be
   re-derived here. The verdicts come from the *first* `Authentication-Results` header whose
   `authserv-id` equals the one stored for that company's own Resend account -- the
   trusted-upstream exception in
   `src/adapters/smtp/AGENTS.md`, whose safety rests entirely on reading that one header and no
   other. Anything else leaves every verdict `Unknown` and `guard_ingress` refuses the message.
6. **Canonical commit:** from here it is step 2 onward of the trace above, unchanged. The decoder
   hands the worker an `InboundCommitRequest` with `claimed_event` empty; the worker injects the
   live fence, so completing the event and storing the message are one transaction. The commit
   carries the event's own correlation id, which is why a correlation header on mail arriving this
   way does not continue a chain: the durable event existed before anything had read the mail.
7. **Recovery point:** a rate limit, a 5xx or a dropped connection costs an attempt with backoff; a
   404, an expired URL or a body past the bound is terminal, because asking again asks the same
   question. Outbound, the rendered `Message-ID` is replayed as the `Idempotency-Key`, so an
   ambiguous send is retryable rather than dead-lettered -- the one place a provider API can be
   less conservative than SMTP submission, which has no such key. Outbound also resolves per
   delivery: a company with an enabled integration sends through its own Resend account, and one
   without sends over the deployment's SMTP relay, as do platform notices, which belong to no
   tenant.

### Slack inbound and reply

1. **Authentication boundary:** the Slack endpoint verifies timestamp, exact raw-body HMAC, app ID,
   and installed workspace before it durably stores `event_id` and returns 2xx. It performs no
   canonical ingestion or Slack API call inline.
2. **Principal and binding:** the worker resolves the exact active binding by installation and
   conversation ID. `(installation_id, immutable_slack_user_id)` resolves or observes the principal.
   The event must be an allowlisted ordinary human message from an eligible member of the bound
   private conversation.
3. **External thread key:** `thread_ts.unwrap_or(ts)`; external message key: `ts`, both opaque and
   qualified by the source binding. The external thread mapping is upserted before the message, so
   reply-before-root is safe.
4. **Canonical commit:** the fenced final transaction inserts or reuses the canonical human
   message, thread association, maps, participant, position-0-agent task, explicit fan-out, and
   completes the inbound event. An own-bot echo confirms delivery instead and creates no human
   message or task.
5. **Delivery rows:** the agent answer gets a direct `reply` delivery to the source Slack binding;
   policy may add mirrors to other bindings. Slack rendering freezes bounded parts, each with safe
   metadata and its own external timestamp mapping.
6. **Recovery point:** a pre-request or definitely rejected send is retryable. Any ambiguous
   post-start result is `outcome_unknown` and may be reconciled only by authenticated echo or
   bounded metadata lookup; it is never blindly reposted.

### Email-to-Slack mirror

1. **Authentication boundary:** authorization is settled at email ingress as above. Mirroring is
   allowed only because a manager previously created an active Slack binding with the audited
   private-conversation disclosure grant.
2. **Principal and binding:** the email qualified identity resolves to the canonical author
   principal. Source is the email binding; destination is a distinct policy-eligible Slack binding
   on the same company/desk. Slack profile or workspace identity matching is unnecessary.
3. **External thread key:** the canonical thread already has an email mapping. If it lacks a mapping
   for the destination Slack binding, the first mirror is a root whose successful part-0 `ts`
   becomes that binding's external thread key.
4. **Canonical message:** the existing email-origin canonical message is reused; no Slack-shaped
   copy is created.
5. **Delivery rows:** one `mirror` delivery targets the Slack binding, with frozen parts. Later
   deliveries for the same canonical thread/binding depend on the root delivery and reply beneath
   its stored `ts`. The source email binding is excluded from mirror fan-out.
6. **Recovery point:** root success atomically records part `ts`, external-message map, and external-
   thread map before unblocking dependents. An ambiguous root is `outcome_unknown`; dependents wait
   while echo/history reconciliation searches by safe part metadata.

### Slack-to-email mirror

1. **Authentication boundary:** raw Slack event authentication, installed-workspace lookup, exact
   active binding, closed human-message policy, and conversation-member grant all succeed before
   canonical visibility.
2. **Principal and binding:** `(installation_id, Slack user ID)` resolves the canonical author
   principal. Source is the Slack binding; destination is the desk's distinct active email
   binding when its delivery policy permits mirroring. No profile-email auto-link is performed.
3. **External thread key:** Slack uses `thread_ts.unwrap_or(ts)`. The email renderer consults the
   destination binding's existing external-thread mapping/reply projection or establishes its own
   deterministic email thread representation; it never stores the Slack key as an email key.
4. **Canonical message:** the Slack-origin protocol-neutral message is reused. Email recipients and
   RFC headers are an adapter projection, not canonical fields.
5. **Delivery rows:** the inbound transaction creates one `mirror` delivery to the email binding
   and any other eligible binding except the source Slack binding. The email delivery has one frozen
   part and deterministic part/RFC Message-ID.
6. **Recovery point:** canonical ingress and delivery creation recover under the inbound event
   fence. Email send recovery uses the generic delivery fence and its provider classification; it
   cannot cause an echo to the source Slack binding. Any later inbound email reply resolves through
   the email binding's own external maps into the same canonical thread.

## Deferred from Slack v1

The following are intentionally unsupported, not undecided migration details:

- Slack file ingestion, upload, or mirroring (text accompanying `file_share` may carry an explicit
  omission marker under the closed ingress policy);
- message edits, deletes, reactions, broadcasts, joins/leaves, and other non-ordinary subtypes;
- public, shared/Slack Connect, externally shared, DM, and MPIM conversations;
- native Slack sessions or separately mentionable bot identities for individual agents;
- automatic identity linking from profile email, display name, or any mutable provider claim; and
- provider-specific historical backfills beyond the explicit email expand/cutover migration.

Supporting any deferred item requires an explicit product decision, access/disclosure threat model,
state transition and recovery design, and amendment to this contract before schema or adapter work.

## Workplace messaging adapters (Chat Transport Kit, Teams, and WhatsApp)

Slack, Microsoft Teams, and WhatsApp Business share the transport-neutral **Chat Transport Kit**
(`src/application/transport/chat_kit/` and `src/adapters/protocols/chat_kit/`) while keeping all
provider wire schemas, auth verification, and card layouts strictly inside `src/adapters/protocols/`:

- **Pre-parse webhook authentication (`WebhookAdmissionGuard`):** Every public webhook route
  (`/webhooks/slack/events`, `/webhooks/slack/interactions`, `/webhooks/teams/messages`,
  `/webhooks/whatsapp`) verifies its cryptographic proof (Slack `X-Slack-Signature` HMAC-SHA256 +
  replay window, Teams Bot Framework RS256 JWT against cached OIDC JWKS, or Meta
  `X-Hub-Signature-256` HMAC-SHA256) and body size limit **before** parsing untrusted JSON or
  mutating Postgres. Multi-item webhook batches (such as WhatsApp `entry[]` / `changes[]` /
  `messages[]` / `statuses[]`) fan out into normalized single-item `inbound_events` rows with
  independent deterministic deduplication keys.
- **Shared egress boundary (`ChatHttpClient`):** Every outbound Slack Web API, Teams Bot Connector,
  Entra OAuth token, and Meta Graph Cloud API / media request traverses `ChatHttpClient`, which
  builds HTTP clients exclusively through `src/adapters/guarded_http.rs` (`HttpDestinationPolicy`),
  enforcing SSRF/host allowlists, bounded streaming downloads, and sandbox-company zero-egress walls.
  A guarded client is a `PinnedClient`: it builds requests only for the origin whose addresses it
  resolved and checked, and refuses any other URL, so a destination re-read after resolution
  cannot redirect it.
- **Interactive approvals & cross-channel sync:** A `decision.human` step can publish one
  `InteractivePrompt` (rendered as Slack Block Kit, Teams Adaptive Card v1.4, or WhatsApp
  Interactive Reply Buttons) across multiple bindings simultaneously, tracked in
  `interactive_prompt_deliveries`. Only an active company member whose transport identity is
  explicitly linked to their company person principal can settle the decision through
  `InteractiveCallbackRouter`. Settlement atomically updates `workflow_decisions`, audits the
  callback in `interactive_callback_audits`, and enqueues `InteractiveCardRefreshPayload` deliveries
  so every sibling channel card updates to its settled state; late clicks record `already_settled`
  without mutating workflow state. A decision that closes anywhere else (its page, expiry,
  cancellation) is refreshed by `ChatReconcileWorker`'s sweep, and a refresh whose delivery
  dead-lettered is enqueued again under a new generation. A card is posted only where its readers
  review the decision (`card_audience_reviews_on`): a bound private or standard Slack/Teams
  channel, or a direct message whose linked person is a reviewer; never a WhatsApp number or a
  public or shared channel. A click that changes nothing gets a notice saying why (not a reviewer,
  already decided, no longer open, needs a note).
- **WhatsApp 24-hour customer-care window & media bridging:** Genuine external inbound messages
  atomically advance `external_threads.last_inbound_customer_message_at` inside `commit_inbound`
  (never extended by application-originated or relayed messages). `WhatsAppEgressClient` evaluates
  `CustomerCareWindowGuard` before issuing any HTTP call: free-form text and interactive buttons
  dispatch only inside the open 24-hour window; outside it, approved Meta templates are used when
  configured, or the delivery dead-letters immediately as `window_expired_template_required` with
  zero outbound HTTP calls. Inbound media downloads run only **after** `preflight_binding_inbound`
  accepts the message and enforce strict host allowlists, closed MIME allowlists, and streaming
  byte caps into private `FileStorage`.
- **Unified management UI:** `/ui/integrations/messaging` provides company-scoped installation
  management, desk binding creation with explicit manager access-grant confirmation, active-member
  chat identity linking, and live transport health / rate-limit diagnostics.
- **Proof before trust:** a chat identity becomes `verified` only when the member sends a one-time
  link code (shown once on the messaging page, 10-minute TTL, stored as a digest) from that
  account to the bot in a 1:1 conversation; the provider-authenticated message is the proof. The
  decoders redeem the code before any routing, and a code seen anywhere else (a shared channel, a
  sentence, an email) is burned before it is stored. A Teams installation is created only after
  Entra issues a token for the submitted app and secret from the claimed tenant's own authority
  (and, when `TEAMS_APP_ID` is set, only for that app); a WhatsApp installation only after Graph
  lists the phone number among the business account's numbers for the submitted token. A revoked
  installation releases its external account key; reconnecting creates a new installation.
  Slack and Teams identities are namespaced by workspace and tenant, so links carry over a
  reconnect; WhatsApp identities are namespaced by installation, so after a WhatsApp disconnect
  members link their numbers again and customers start new conversations.
