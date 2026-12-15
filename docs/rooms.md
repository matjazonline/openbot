# Rooms

A room is a shared conversation among a chosen group of people and agents. It is the second kind
of channel, beside the desk: a desk receives work and its bindings decide who handles it; a room
holds conversations, and an agent speaks in it only when someone addresses it. Both use the same
threads, canonical messages, identities and workflow runtime. In code a room is a channel whose
`ChannelKind` is `Room` (`kind = 'room'`); identifiers keep the word channel. Direct messages to a
person or an agent are unchanged and described in [principal addresses](system_addresses.md).

## A conversation

A Product launch room holds two people and two agents, Researcher and Writer:

> Ana: @researcher check competitors' pricing.
>
> Researcher: Here is the comparison. @writer draft our positioning from these findings.
>
> Writer: Here is a draft.
>
> Ben, replying to Writer: Focus on small businesses.

Each agent answers under its own identity in the same thread. Ana's mention starts Researcher's
turn. Researcher's reply names Writer, so Writer's turn follows. Ben's reply names nobody, so it
addresses the author of the message he replied to, Writer, who takes the next turn. A message that
addresses no agent starts no agent work. A mention of a person notifies them.

## Creating a room and its roster

A room belongs to one department, the **owning unit**, and is created by someone who manages that
unit: on **Rooms** (`/ui/rooms/new`) or with `POST /api/companies/{company_id}/rooms`. The unit is
fixed: a room never moves to another department, and its kind never changes. A room has no email
allowlist, no public intake and no third parties; those desk settings do not exist for it.

The **roster** is the room's explicit member list. Any current person or agent of the company may be
a member, from any department; joining a room does not add them to the owning unit. A room holds
at most 64 members (`MAX_ROOM_MEMBERS`), of which at most 8 are agents
(`MAX_MESSAGE_BINDINGS_PER_CHANNEL`). The unit's managers add and remove members on the room's
settings page (`/ui/rooms/{room}`) or with `POST …/rooms/{room}/members` and
`DELETE …/rooms/{room}/members/{principal_id}`.

Membership is the room's only access:

- A roster row grants its member **view** and **participate** on the room, and deleting the row
  revokes both. A room accepts no other grants.
- Department membership, a parent or child lead, and managing the unit grant no reading. A manager
  who is not on the roster sees the room as **Configuration only**: its settings and roster, but not
  its conversation or discussions.
- The company owner may always read and post, on the roster or not.

Removing a member takes effect at once:

- **An agent:** its room binding is deactivated, and its queued and running turns are cancelled
  with `room.member_removed`.
- **A person:** the discussions they started are cancelled (`room.initiator_removed`), together with
  their turns.

Adding someone again starts a new membership; nothing from an earlier one is revived.

### What a member can read

A member reads every thread of the room, including messages written before they joined; the
roster form says so when you add someone. Content levels still apply to each reader: a message
above the viewer's level keeps its place, author and time, but shows as **Restricted message**
without subject, body, attachments or a Reply action. An agent reply in a room is stored at its
run's content level, capped by the lowest level among the thread's readers: the people who took
part in the thread and the room's current person members. A reply to a turn that a person's email
opened is also an external conversation entry, emailed to that person (see [Email](#email)).

## Addressing

Who a message addresses decides who speaks next.

- **Mentions.** In the product the composer's `@` picker stores the member it names, not the text:
  a rename never retargets a saved mention, and a mention must spell the member's current handle.
  In email, an `@handle` in the part you wrote addresses the member with that handle. Quoted
  history (`>` lines, "On … wrote:", forwarded header blocks), a signature after `-- ` and code
  are not read; an unknown handle stays plain text.
- **Precedence.** Explicit mentions come first. A person's reply with no resolved mention addresses
  the author of the message replied to, if that author is still a member. In the product that is
  the message you chose to reply to; in email, the message your mail's `In-Reply-To` names.
- **Never implicit for agents.** An agent's reply addresses no one unless it names them (see
  [Agent handoffs](#agent-handoffs)), and nobody is ever their own addressee.
- **Bounds.** One message addresses at most 16 members (`MAX_ROOM_ADDRESSEES`); more is refused,
  never truncated. In email, more than 64 `@` candidates (`MAX_MENTION_CANDIDATES`) means no
  mention is read.

A message that addresses only people opens no agent turn.

## Agent turns

A person's message that addresses an agent member opens a **discussion**: the agent turns that
follow from that message. In a discussion:

- A published agent reply continues it, by naming further members.
- Turns run one at a time per thread, in order. An agent reply's successors queue after every turn
  already queued.
- A transient failure is retried, up to 5 attempts (`MAX_TURN_ATTEMPTS`), before the turn ends
  `room.admission_failed`.

Each turn is an ordinary authorized workflow run of that agent. The thread view shows each turn
as it queues, runs, waits or ends, and its discussions panel shows each discussion's state, turns
and remaining allowance.

An agent member answers through the room with its own autonomous workflow: the roster write gives
it a room member binding at the version its direct binding runs, and every later write to the
direct binding rewrites it, so approvers, resources and activation never stay behind in the room
(see [agent authoring](agent-authoring.md#joining-a-room)). That workflow's output must be
able to carry the room's `mentions` (see [agent authoring](agent-authoring.md#joining-a-room)).
Otherwise the agent joins without a member binding, and its turns are refused `room.unavailable`.
A local agent's turn is refused `room.step_unsupported`.

### Agent handoffs

An agent hands work to another member by naming it in its result's `mentions` list. The room
reply contract reads recipients only from there (`recipients: /input/mentions`), never from the
prose.

- **Bounds:** at most 16 names (`MAX_REPLY_RECIPIENTS`), each at most 160 characters
  (`MAX_RECIPIENT_NAME_CHARS`).
- **Matching:** a name matches a member's handle, case-insensitively and with or without `@`.
  Failing that, it matches a display name that exactly one member has.
- **Dropped names:** the agent itself is dropped. A name that matches nobody is shown but addresses
  no one. A member who left before the reply was published is dropped.
- **Rendering:** the published reply starts with an `@handle` for each recipient.

Handing work to another desk under that desk's own scopes is a different mechanism, `channel.call`,
and a room is never its target (see [Rooms and agent tools](#rooms-and-agent-tools)).

### Limits

| Limit | Value | When it is reached |
| --- | --- | --- |
| Turns per discussion (`MAX_DISCUSSION_TURNS`) | 16 | Further targets are refused `room.turn_limit`. |
| Tokens per discussion (`DISCUSSION_TOKEN_ALLOWANCE`) | 128,000, input plus output, settled and reserved | The discussion becomes `exhausted` (`room.token_limit`) and its open turns are cancelled. |
| Discussion deadline (`DISCUSSION_DEADLINE`) | 15 minutes | Later targets are refused `room.deadline`; the discussion becomes `expired` and its open turns are cancelled. |
| Pending turns per thread (`MAX_PENDING_TURNS`) | 64 | A batch that would exceed it is refused whole, `room.busy`. |
| Turn lease (`ROOM_TURN_LEASE`) | 60 seconds | A turn whose worker stops is reclaimed and retried. |

A single model call reserves up to the model's maximum output, so a small remaining allowance can
stop the next call. A room turn's history is the newest exchanges that fit both the model's context
and what the discussion has left; it never drops the step's mandatory input. A discussion ends
`closed` when its last turn settles, and `cancelled` when it is paused, archived or its initiator
leaves.

## Pause and resume

A person member with participation, or the company owner, can pause a room thread from the thread
view (`POST /ui/rooms/{room}/threads/{thread}/pause`, or the API's
`POST …/rooms/{room}/threads/{thread}/pause`).

Pausing:

- cancels the thread's queued and running turns and its open discussions (`room.paused`);
- refuses new agent targets with `room.paused`;
- leaves reading and people's posts unchanged.

Resuming lets later messages start turns again. It never restarts what the pause cancelled. A
thread in an archived department can be neither paused nor resumed.

## Scopes, billing and goals

A room run is admitted as a run on the room. It reads and writes with the **room's unit**: memory
and knowledge resolve from the room's department and its ancestors, plus the acting agent's
personal memory, exactly as for a desk of that department ([departments](departments.md#memory-and-knowledge)).
A room owns history, not a memory namespace. Model usage is charged to the room's unit and rolls up
its ancestors' spend caps ([resources](departments.md#resources)).

**An agent invited from a sibling department.** Sales owns a Launch room and invites Writer, an
agent of the sibling Marketing department. When Writer takes a turn in the Launch room:

- It reads Sales' memory and knowledge and their ancestors to the root, plus its own personal
  memory. It does not read Marketing's.
- Its model usage is charged to Sales and counts against the spend caps of Sales and its ancestors,
  not Marketing's.
- Its tools, skills and model must be reachable from Sales. A resource only Marketing reaches
  refuses the turn with `admission.resource_outside_unit`; move the resource up to a common
  ancestor to share it.
- The invitation does not make Writer a member of Sales.

**Goals.** A discussion records the goal its first goal-bearing turn served, and keeps it. A room
turn serves, in order: the goal of the run it reruns, its parent run's, its discussion's, its
thread's, then the nearest goal at or above the room's unit ([goals](departments.md#goals)).

**Archive.** Open room discussions count as open work when their department or goal is archived.
Cancel-and-archive ends their queued and running turns and open discussions (`unit.archived`), and
an archived department's rooms accept no new turns.

## Email

A room has an address like a desk, `{slug}@{company}.{application-domain}`, and members may take
part by email.

- **Who may write.** The owner and the room's current members. Their mail must authenticate as
  their account address. A sender who is not a member is refused without a bounce, and learns
  nothing about the room; over SMTP the answer is a plain 550. A member may reply by email into
  any thread of the room. A member who has been removed cannot.
- **The room alone.** A room takes mail addressed to it alone. Mail to a room and another address
  the sender may write to is refused whole: "a room takes mail addressed to it alone". An address
  the sender may not write to is passed over as usual, and the room takes the message; an address
  that does not exist refuses the mail as undeliverable, as it does for a desk. Mail that addresses
  more than 16 members gets "a room message can address at most 16 members". The webhook
  transports queue a bounce with that reason; SMTP answers 550 with it. Inbound mail is routed by its
  first envelope recipient and its `Cc` header: another address in `Cc` beside the room is refused
  as above, and a second `To` address is not routed at all.
- **Quiet.** The `.quiet` suffix (`{slug}.quiet@…`) files the message without starting any turn.
- **Email follows the turn.** An agent's answer is emailed only for a turn that a person's received
  email opened. It goes to that person alone, from the room's address, under the name
  "{agent} ({room})", in reply to their message. Room membership never fans an answer out by
  email, and a message posted in the product is never emailed. At delivery the recipient is checked
  again: they must still be a member (or the company owner) with a verified address whose level may read the answer,
  otherwise the delivery is refused `recipient_revoked` and nothing is sent. The answer stays in
  the room either way. A question an agent asks during that turn is emailed the same way, and the
  person's emailed answer resumes the turn.

`_help@{company}.{application-domain}` lists the rooms you are a member of under their own heading
([system addresses](system_addresses.md#_help)).

## Rooms and agent tools

| Tool | In a room |
| --- | --- |
| The final reply | Posted as the agent member's conversation entry in the thread, addressing the members its result names. |
| `message.send` to a room | Only from an agent on the room's roster: posts an in-app conversation entry on a new thread of that room. It addresses nobody, even if its text names a member, and opens no turns. An agent not on the roster, and a workflow step's own send (no agent author), are refused before anything is written; a request rule never opens a room ([requests between departments](departments.md#requests-between-departments)). |
| `message.send` to a person, from a room run | Refused with "A room's agents answer in the room; email follows the turn." The agent run ends `agent.rejected` and the turn fails. |
| `channel.call` to a room | Denied `channel_call.room_target` ("A room is not a desk"). Only a caller whose department may ask the room's department learns that the target is a room. |
| A relayed message into a room | Accepted only from an agent on the roster, whatever request rules allow. |
| Questions (`message.ask`) | The thread shows "Waiting for an answer" while the turn waits. A member's message that answers the wait resumes the waiting turn; the turn that message would have opened is settled `room.wait_answered` with no run. |

## JSON API

All routes are under `/api/companies/{company_id}/rooms`. A room the caller may not see is answered
`404`, not `403`.

| Route | Who | What |
| --- | --- | --- |
| `GET /rooms` | Any signed-in caller | Rooms the caller reads or manages, each marked `managed` and `readable`; empty for anyone else, as for a company that does not exist. |
| `POST /rooms` | A manager of the owning unit | Create: `name`, `slug`, `department_id`, `members`. |
| `GET /rooms/{room}/members` | Readers and managers | The roster. |
| `POST /rooms/{room}/members`, `DELETE /rooms/{room}/members/{principal_id}` | Managers | Add and remove a member. |
| `POST /rooms/{room}/threads/{thread}/pause`, `…/resume` | Person members, the owner | See [Pause and resume](#pause-and-resume). |
| `GET /rooms/{room}/threads/{thread}/discussions?limit=1..50` | Readers | Discussions, open ones first; the default limit is 20. |
| `POST /rooms/{room}/messages` | Members | Post a message, in the product's name. |

Posting a message:

- **Body:** `text_body`, plus optionally `subject`, `thread_id`, `reply_to_message_id` and `mentions`
  (`{start, end, principal}` byte spans of `text_body`).
- **Idempotency:** the `Idempotency-Key` header is required, 1 to 128 visible ASCII characters. The first
  acceptance answers `201` with `message_id` and `thread_id`. A repeat of the same request answers
  `200` with the same ids. The same key with a different message answers `409`. Two identical
  requests sent at the same moment may both answer `201`; they carry the same ids.
- **Bounds:** `text_body` is at most 65,536 bytes, `subject` at most 998 bytes, at most 16 mentions,
  and the request body at most 256 KiB.
- **Delivery:** posts are in-app only and are never emailed.

The generic channel endpoints work on rooms where they apply. `PUT /channels/{room}` keeps a room
closed to third parties. Listing a room's threads requires reading it. `POST /channels` creates
desks only.

## Configuration

Rooms have no configuration keys or environment variables of their own. Every limit above is a
compile-time constant. The database also enforces the roster size, the addressees per message and
the pending turns per thread with the same numbers; the turn lease, the JSON API bounds and the 64
mention candidates are enforced by the application only.
