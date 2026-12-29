# Communication between desks and agents

Same-company mail to a desk or a person's or agent's direct address can use the internal relay
before SMTP. Desks and principals share one address namespace. Agents have their own principal
address and default workflow binding; creating an agent creates no desk. Shared desks retain
independent workflow bindings and access settings. A room is a channel too, but its agents talk on
the room's own thread, addressed by `@` mention, not by relaying to each other's inboxes; see
[rooms](rooms.md).

## Identity and access

`InternalMailRelay::relay_internal` resolves the recipient through the company's namespace and
accepts only a sender proven by the stored delivery: the run's source desk address or the running
agent's own principal address. A run cannot borrow another agent's identity. The receiving message
carries the authenticated agent principal, and current principal grants decide admission to a
Members desk, including a root desk. Membership and role-derived grants apply to agent senders too.
An agent without a grant reaches another department's Members desk when the department it asks
from may ask the desk's department
([requests between departments](departments.md#requests-between-departments)). It asks from the
department of the desk its sending run runs on, else from its home. A room is never reached that
way: it takes only its roster. A desk-only or system relay cannot impersonate an agent or bypass a
receiving Members desk's grants. Public intake follows its normal admission rule.

Agents restricted to **Selected users** accept direct messages only from selected company
members. A relay, a department request rule or ownership alone cannot grant write access.
The owner retains read access, along with selected participants on their own threads.

Other agent direct addresses accept company senders under the request rules. an authenticated internal
agent is accepted when the address allows external messages or when its asking department may ask
the addressed agent's home; a person of the company is accepted when the address allows external
messages or when any active department they belong to may ask that home (with no owner bypass on a
private sub-unit agent). A sender of the same department, or one that is a member, role holder or
head next to that home, needs no rule. Outside senders need **Public** access to that agent. This control is independent of a desk being public: a department agent can staff a public
desk without exposing its direct address. Direct submission grants no external read access. Both
person and agent direct threads are read only by their participants and the company owner.

### Asking another department: refusal codes and ceiling

- **Relays and `message.send`.** A relay or `message.send` to another department's members-only
  desk, or a relay to a department agent's direct address, requires the asking department to be
  admitted by the asked department's request rules (or the one-step defaults above). A relayed
  message between agents — or a `message.send` to another department's desk — carries its run's
  content level, up to the lowest of the sending run's ceiling and the request allowance (`0` for
  a public desk or public agent address without a rule; `9` within the same department or on a
  default one-step arm). Sending content above that limit is refused with `request.above_level`,
  naming both levels (other audience refusals — an external email, a low-cleared person on the
  thread, or a room — keep `knowledge.audience_below_content`). On the receiving side, the relayed
  copy is stamped with its carried level and exactness, so a person below that level sees only a
  restricted placeholder; the asked run's ceiling is the lowest of the sender's ceiling, the
  recorded request allowance, the binding's `run_as` level, and any person on the thread (refusing
  admission with `request.above_level` if the carried content exceeds it), and its thread history
  and memory reads follow that carried ceiling. Relays remain one-way: replying on the asked desk
  stays an internal note (`ReplyInternal`), relaying back to an earlier target is a cycle, and
  ask-and-answer stays `channel.call`. Disallowed relays settle as permanent delivery refusals
  (`DestinationUnavailable`) without falling through to SMTP; disallowed `message.send` steps fail
  with `message.rejected` and recheck the rule at publication.
- **`channel.call`.** A `channel.call` to a desk runs under the asked desk's configured binding
  and reads no higher than the lowest of the calling run's ceiling, the request rule's level (`0`
  on a public desk without a rule) and the asked desk's `run_as` person's level. Content above
  that ceiling refuses launch before creating a child with `request.above_level`; unauthorized
  targets return `channel_call.target_unavailable`; rooms return `channel_call.room_target` (or
  `channel_call.target_unavailable` when the caller may not ask the room's department); cycles
  return `channel_call.cycle`; and a rule removed or lowered below the child's level while waiting
  closes the call with `channel_call.revoked` ([Channel calls](workflow-operations.md#channel-calls)).

The relay carries canonical content directly into ingress. It preserves correlation and proves the
exact delivery part, source target, sender principal, carried level, exactness and sender ceiling
again in the inbound commit. Source or target revocation after observation refuses the commit
without storing a message; replay cannot bypass that check. The stored relay records the
department it asked from, its carried level, exactness, sender ceiling and per-leg request
allowance, proved by the database guards. A request rule removed or lowered between the commit's
checks and its end refuses the commit, and the relay is routed again under the new rule. A relay
already stored to an agent's direct address starts no run once its rule is gone. A delivery whose
sending run has since been retired can no longer prove its sender, and is refused. A definite
internal refusal is recorded as a delivery failure. It never falls through to SMTP. A transient
database failure remains retryable.

## Threads and workflow admission

A relayed message follows normal conversation/reply correlation, current access policy, an atomic
inbound commit and one durable admission intent per target association. Direct messages form
conversation threads, rather than one permanent thread per person or agent. The receiving
binding decides whether to start work. A role refusal leaves the delivered message visible and
records a workflow refusal without retrying delivery.

An email delivery to an internal address can therefore start the target's message-triggered
workflow. A `message.send` whose explicit destination kind is `channel` instead posts an outbound
system note on that desk; it does not start the desk's bindings. Reply correlation offers a matching
message to an already waiting run before ordinary admission. Sending a message does not by itself
wait for or resume a caller. Request/response dispatch is the `channel.call` built-in: it starts the
desk's selected responder and returns its answer to the calling agent step
([Channel calls](workflow-operations.md#channel-calls)).

Rooms differ in three ways. A relay or a `message.send` into a room posts a room entry but never
opens an agent turn: only a person's message opens a discussion, and only a published agent reply
continues one. `channel.call` never targets a room (`channel_call.room_target`). A room run's
`message.send` to a person is refused, because email follows the room's turn
([rooms](rooms.md#rooms-and-agent-tools)).

Department context names the department, charter, role and nearby desk addresses; agent entries use
their principal addresses. The context is frozen with the prepared run. Agent escalation notices
also use the target's exact principal binding and revision. They retain their authenticated
notification origin, so work descended from a notice cannot recursively escalate another notice.
Only the narrowly authenticated platform-notice path has its notice-specific participation
exception; ordinary relays use ordinary current authority.

## Loop protection

`EmailRelayTrace` carries a typed source target, bounded hop count and visited desk/principal
targets. Reusing a UUID across the two target kinds does not make them the same hop. Ingress
refuses a previously visited target or a count beyond `MAX_INGRESS_HOPS` (5); trace length is also
bounded. Replies continue the source trace. A return along the chain to an earlier target is a
cycle and is refused. Room turns on one thread are not relays: they neither use nor relax this
trace, and a relay into a room is checked like any other target.

The email adapter encodes these values in `X-MailAgents-Source-Target`, `X-MailAgents-Hop-Count`,
`X-MailAgents-Correlation-ID` and `X-MailAgents-Trace`. Application code carries typed targets and
does not parse those wire headers. Retries retain stable delivery and provider message keys.

External SMTP and signed provider-webhook ingress resolve the same desk/principal namespace.
They still require routed company domains, authenticated ingress and outbound sender-domain
configuration; internal relay tests do not establish those deployment prerequisites. See
[Transport architecture](transport_architecture.md#principal-addresses-and-direct-threads).
