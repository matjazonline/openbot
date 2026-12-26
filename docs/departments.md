# Departments

A department is a named group inside one company. It owns desks and rooms, has people and agents as members,
gives one of them the `lead` role, carries a charter, and may sit under a parent department. Desks
are what the code calls channels: an address where work arrives, with workflow bindings deciding
who handles it. A room is the other kind of channel: a shared conversation among a chosen roster
of people and agents ([rooms](rooms.md)). Departments nest; desks and rooms do not.

Every company has exactly one root department, created in the company's transaction. Company
membership is membership of that root. Company access levels live on root member rows; admin
status comes from the root `admin` role. The company owner remains `companies.user_id`, mirrored
by the root's single `owner` role. The company remains the tenant boundary: the root is inside
that boundary and cannot be deleted or re-parented.

Departments are managed on the company's **Departments** tab
(`/ui/companies?company_id={company}&tab=departments`) or through the JSON API below by the
owner, a root admin, or a department's head (see [Access rules at a glance](#access-rules-at-a-glance)
and [Administration](#administration)), each within the part of the tree they manage: a head looks
after what is inside their department, while the department's own name, deletion, spend caps and
roles belong to whoever manages its parent. A plain member sees, read-only, the departments they
belong to or head; a write from them is answered `404`, as for someone outside the company.

## Access rules at a glance

Each access question has one answer across the app, the API, workflows and the database; the
sections below refer back to this table.

| Question | Answer |
| --- | --- |
| Who heads a unit | Its `lead`, or its deciding `sponsor` when that decider is a person |
| Who manages a unit | The owner, a root `admin`, or a person who heads the unit or an ancestor |
| Who sees a unit's desk | Its members and role holders, the heads of its parent and of its direct children, and the owner |
| What a run reads | The unit of the desk (or room) it runs on and that unit's ancestors (or, outside a desk or room, the acting agent's home and its ancestors); plus the direct children of a unit the acting agent leads |
| Which tools a run may use | Resources of the run's unit and its ancestors |
| Who manages an agent | The manager of the agent's home unit (the root's managers if its home is archived) |
| Who may ask a unit for work | Its members and role holders, a head one step up or down, and the units named in its request rules (public desks and public agent addresses also accept requests without a rule) |
| How high a run may read | The level of the person who started it, of its `run_as` person, or of the least-cleared person on the thread (level 0 with an external correspondent or no person on thread); for a `channel.call` request or an internal relay between agents, the lowest of the sender's ceiling, the rule's level (0 for a public desk or public agent address without a rule), the asked binding's `run_as` level, and any person on the thread |

## What a department holds

| Field | Meaning |
| --- | --- |
| `name` | What people call it. |
| `slug` | Unique in the company; the address its own desk is created at (`slug@{company}.{application-domain}`). Desk address rules apply. Editing it later does not move the desk. |
| `description` | One line, optional. |
| `charter` | What the department is for, at most 4096 bytes. Agents answering on its desks read it (see "Leads"). |
| `icon` | The picture it is shown with: one of `building`, `team`, `chart`, `headset`, `coins`, `gear`. The root starts as `building`, every other department as `team`. It is changed with the name and charter, and anything else is refused. |
| `parent_id` | The parent department; only the root has none. Omitting it for a new department selects the root. Departments nest at most 8 levels; a change that would form a cycle is refused. |

**Members** are principals: the company's people and agents. A person may be in several
departments. An agent is a member of exactly one, its **home**: an agent created with no department
chosen lives at the root, adding it to another department moves it there, and it cannot be removed
from its home, only moved (`BadRequest` otherwise; delete the agent instead). Deleting a department
moves the agents homed there to its parent. Roles in other departments stay possible: a planning
agent homed in the goals office can lead a goal. Membership materializes access to the owning department's desks according to the one-step rule below; root membership alone does not give membership of every child department.

**Roles** are held by principals. On ordinary departments, `lead` has at most one holder: assigning a new
lead replaces the old one, and clearing it leaves none. An agent lead must be a company agent that
can be published. `reviewer` may have several holders. `sponsor` may also have several people or
agents, with one marked **decides** and the others informed. The first sponsor decides; assigning
another with `decider: true` moves that flag atomically. Removing a deciding sponsor while others
remain requires an existing sponsor as successor (`department.sponsor_needs_decider`); removing the
last is allowed. At most 16 sponsors may be assigned. A holder need not be a member. Workflows can
name a role instead of a fixed person or agent (see [Roles](workflow-language-v1.md#roles)), and a
desk's workflow binding can escalate to a role's holders (see "Escalation"). The root also has
`owner` and `admin`: they cannot be placed on child departments. The owner mirror cannot be
cleared or edited independently. The root's roles, and its people, are changed by the owner only;
every other department follows [Administration](#administration).

Deleting an agent, or removing a person from the company, clears every role they hold in the same
transaction and records each cleared role as a department administration event. Nobody is
appointed in their place. Sponsors left without a decider refuse with `workflow.role_no_decider`
at that unit; no ancestor replaces its missing decider. A manager must choose one. For other roles,
until someone is appointed, a workflow role step and an escalation's first hop
fall back to the nearest ancestor department with a holder of that role; when there is none, the
step is refused with `workflow.role_no_holder` and the escalation moves on as "Escalation"
describes.

## Desks and ownership

Every desk belongs to one department (`department_id`), the root by default. The **Department**
select is required. The JSON create API may omit the owner to select root; a PUT may omit it to
preserve the current owner. Explicit `null`, a missing stored owner or an owner from another
company is refused. Reassign a desk to another department instead of clearing its owner.

A room also belongs to one department, chosen when a manager of that department creates it, and it
never moves. Its roster may include people and agents from any department; joining a room does not
make them members of the owning department, and none of the grants below applies to a room. See
[rooms](rooms.md#creating-a-room-and-its-roster).

### Members and Public

Every desk carries department-derived `participate` and `view` grants for (a room carries none;
only its roster grants access):

- the department's members and all its role holders;
- the heads of its parent department; and
- the heads of each direct child department.

A **head** is defined under [Administration](#administration): an agent that is deciding sponsor
and a sponsor who is only informed head nothing, so they get no grants beyond their own
department's desks.

Nothing further up or down is granted: one step of the hierarchy each way. Membership, role,
tree and ownership changes update these grants in the same transaction, including on root and
Public desks. Unchanged grants and explicit grants retain their identity and provenance.

A **Members** desk admits this audience plus the named addresses under **Also allow these
addresses**, with the company owner exempted. A root desk therefore admits root members; a
child desk does not admit every company member. Adding addresses adds access and never narrows
the department audience. A signed-in member keeps department grants when their email is
unverified; additional email-based permissions require proof of their current address.

**Open to anyone** selects **Public** intake (`@public` in the JSON email list). Anyone may send
mail to it, while explicitly granted senders and current company members are trusted. Public
intake does not grant outsiders UI reads: reading still requires current company membership.
Members desks additionally require a view grant, with the company owner exempted.

Internal relays obey the receiving Members desk's grants, including on root desks. The actual
authenticated sending agent must hold a receiving `participate` grant through membership, a
qualifying role or explicit permission, or its department must be allowed to ask the desk's
department (see [Requests between departments](#requests-between-departments)). A desk's address
alone is not agent proof. Tenant,
source-identity, incarnation, hop-budget and loop checks remain enforced (see
[internal communication](inter_channel_agent_communication.md)). This admission does not itself
grant access to the desk's history.

### Agents' direct addresses

Every company agent gets a principal address at its slug and an active published workflow binding
when created through the agents page, JSON API, library copy, onboarding or Agent Builder. This
creates no desk. A keyed model connection is required and a taken address refuses the whole
transaction. Agent settings show the direct address and departments. **Create additional desk**
creates an optional shared desk answered by that agent. Library agents receive company addresses
when copied into a company.

The agent's direct address has its own **Allow external messages** setting. A private agent can
answer a public department desk without making its direct address public. Department membership
and role-derived desk grants apply to an authenticated agent's relay identity. Another agent or a
person of the company may write to the direct address when the address allows external messages, or
when the request rules admit them (for an agent, from its asking department; for a person, from any
active department they belong to — see [Requests between departments](#requests-between-departments)).
An agent's direct threads are read only by their participants and the company owner, as a person's
direct threads are.

### The department's desk

Creating a department creates its desk at the department's slug, in the same transaction; a taken
address refuses the creation. With an agent lead the desk is answered by that agent through the
autonomous workflow; with a person lead, or none, it is a plain Members desk.

Changing the lead re-points the department-owned binding on the desk to the new agent lead, or
pauses it for a person lead or none; the binding then runs as the person who changed the lead. A
plain desk that gets an agent lead is given the autonomous workflow, so it starts answering. A desk
whose responder someone chose on its settings is left as they set it. The change is refused, and
nothing moves, when the desk asks reviewers to approve replies, when that person cannot see the desk,
or when its workflow uses resources, has edits the desk does not run, or has no agent reply step to
hand over. Reassign the desk, or fix its workflow, first.

## Requests between departments

A request is an agent asking another department for something: a `channel.call` to one of its
desks, a relayed message to one of its agents' direct addresses or to one of its members-only
desks, or a workflow `message.send` to one of its members-only desks. Unless the target is open
to anyone (a public desk, or a direct address that allows external messages), each is admitted
only when the **asking department** may ask the **asked department**.

- **The asking department** is the department of the desk or room the sending run runs on. A run
  with no desk asks from the acting agent's home. A workflow step's own send asks from the run's
  desk alone, so a run with no desk sends such a step only to public desks.
- **Without a rule.** A department may always ask itself. So may an agent that is a member or role
  holder of the asked department, or heads its parent or one of its direct children.
- **Request rules.** Otherwise the asked department's request rules decide. A rule names a
  department that may ask and the highest level its requests may read. A rule for a department
  also covers every department below it; when several rules apply, the highest level wins.
- **Otherwise refused.** An archived department on either side allows nothing, and neither does an
  asking department that no longer exists. A refused request returns a reason code, never the
  name of a person, an agent or a department the caller could not already see.

What a rule does not change:

- A relay, a send or a `channel.call` to a **public** desk needs no rule; without one it is capped
  at level 0, and a rule raises that level. On a members-only desk a call needs a rule:
  a `participate` grant or the company owner's own run is not enough on its own.
- A **room** takes only its roster, with or without a rule. A workflow step's own send (a system
  author) never enters a room.
- A rule grants no desk access: it adds no grant and no view, and the asking side reads nothing on
  the asked desk beyond its own request's thread. An agent's `channel.call` help lists public
  desks; members-only desks are called by id.

**Levels.** A `channel.call` child reads no higher than the lowest of the calling run's ceiling,
the rule's level (0 for a public desk without a rule) and the level of the desk's run-as person. A request whose content is above that
is refused before anything is stored, with `request.above_level` naming both levels: raise the
rule, or ask from a run that has read less. The answer raises the caller's content level, as any
child result does. An internal relay between agents (or a `message.send` to another unit's desk)
applies the same allowance: the message carries its run's content level up to the lowest of the
sending run's ceiling and the request allowance (`0` for a public desk or public agent address
without a rule; `9` within the same unit or on a one-step default arm), stamps the relayed copy
at that level so viewers below it see only a restricted placeholder, and gives the asked run a
ceiling of the lowest of the sender's ceiling, the recorded allowance, the binding's `run_as`
level and any person on the thread. Relays stay one-way (replies on the asked desk remain internal
notes, and relaying back is a cycle); use `channel.call` when the caller needs an answer back.

**Removing or lowering a rule** refuses new requests at once.
- A relay stored earlier to an agent's direct address starts no run afterwards. A relay already
  stored on a members-only desk starts its run, because the request was judged when it was made.
- A planned send is checked again when it is published.
- A waiting `channel.call` answers `channel_call.revoked` when its rule is removed, or lowered
  below the level its child reads at. A rule lowered but still at or above that level leaves the
  call alone, and so does a removed rule on a public desk whose child reads at level 0. Making the
  desk members-only revokes a waiting call that has no rule.

**Managing rules.** The department page's **Requests from other units** card, shown to the
department's managers, lists its rules. It adds or changes one for a department other than this
one, at a level up to the manager's own (the owner's is unbounded), and removes one. An archived
department's card is read-only. A department has at most 64 rules. Each change appears under
**Recent administration**, and a [blueprint](blueprints.md) carries the rules as `requests`.

## Leads

An `agent.run` on a desk a department owns gets the department's context as system text after
the agent's own instructions: the department's name and charter, that the agent answers as the
department's lead when it holds the `lead` role, and — on a desk that is not public — the desks
around the department: its own desk, its parent's, its direct children's and its agents' principal addresses,
each by address (at most 20 children and 50 agents, with a note when there are more). People are
not listed. The context is frozen with the run's prepared request, so a retry sees what the first
attempt saw.

The Agent Builder's `list_company_agents` tool names each agent's departments, roles and direct
address and can list one department (`department` slug). It answers whoever manages a department,
for the agents and departments they manage. The
directory carries no intake schema. An agent granted the `channel.call` built-in finds callable
desks, with their declared intake, in that tool's description
([Channel calls](workflow-operations.md#channel-calls)).

## Dispatch and escalation

A lead hands work to a member, or escalates to the parent department, by sending a message to that
desk's address. Such a message is delivered as an outbound message on the target desk; it does not
start the target desk's workflow, and a reply that comes back along the same trace is refused as a
loop. To start the member's work and receive its answer in the same step, the lead's agent uses
`channel.call` ([Channel calls](workflow-operations.md#channel-calls)).

## Escalation

A workflow binding on a department-owned desk can opt into escalation in its configuration:

```json
"escalation": {"notify": "lead", "hops": 2}
```

`notify` is `lead`, `reviewer` or `sponsor`; `hops` is 1 or 2. A binding policy wins over the
unit default. With none on the binding, the live default of the desk's unit, then the nearest
ancestor within eight levels, applies when escalation triggers; no default means no ladder.
The department page edits this under **When work stalls, tell** and names an inherited source.
`notify: sponsor` sends to its decider; a missing decider skips to the parent lead when hop 2
is enabled. The case retains the policy it selected. Activating a
binding that escalates on a desk without a department, or detaching the department from a desk
with such a binding active, is refused with `binding.escalation_needs_department`.

A binding's work escalates when it fails and no authored error route handles the failure:

- a role refusal at admission (no run is created);
- a run failed by a guard, the wait sweeper, its deadline or recovery;
- a `decision.human` past its deadline, or a rejected or expired action approval or token
  allowance;
- a refused delivery, final response or local agent call;
- a child failure that no parent route consumes, escalated once from the root parent, never from
  the child;
- a parked decision that follows its role and is left with no reviewers.

Each run, or refused admission, opens at most one case, and the case keeps its first reason. A
user cancelling a run does not escalate, and work started by an escalation notice never opens
another case.

- **Hop 1** notifies every holder of the `notify` role in the desk's department or, when it has
  none, in the nearest ancestor that has holders. More than 16 holders is refused as a recipient
  limit rather than notifying some of them.
- If hop 1 reaches nobody who can receive it, or nobody settles it within `ESCALATION_ACK_HOURS`
  (default 24), and `hops` is 2, **hop 2** notifies the parent department's lead.
- After the last hop the case waits for the company owner in **Waiting on a person**. Nothing is
  sent a third time.

People get an in-app notification, and email unless they opted out of it. Agents get an internal
message on their exact principal binding and act through the `read_escalation` and `respond_to_escalation` tools
when their published tools include them; a successful run is not an acknowledgement. A person's
notice only says that something needs attention and links to the escalation decision, which shows
the run, the step and the reason. An agent's notice also names the reason code and the step.

The escalation decision (`/ui/workflow-decisions/escalations/{decision_id}`) offers
**Acknowledge**, **Reassign** to another person or agent of the company, and **Cancel** the run.
The current recipients and the company's owners and admins can acknowledge or reassign;
cancelling also needs permission to control that run and is unavailable for a refused admission.
Reassigning stops the automatic ladder and notifies the new assignee, who can acknowledge or
reassign again, up to 32 assignments per case. A role grants no other access: a holder still
needs to be able to see the run to act on it.

## Where departments show up

- **Desk lists** group desks under their department, root departments first, "No department"
  last, and badge each owned desk.
- **Run board** (`/ui/workflow-runs`): a department filter beside the workflow and agent filters
  (runs on the desks the department owns now), and a **Waiting on a person** view listing the
  open decisions and the run problems escalated to a person, grouped by department.
- **Work queue** (`/ui/work`) and the **dashboard**'s outstanding jobs: grouped by department,
  with a department filter. On the dashboard the filter narrows the outstanding jobs; the counts and
  charts stay the whole company's.
- **Model usage**: "Group by Department" shows spend by the department that owns each run's desk
  now. Archived usage keeps no run and counts under "No department".
- **Rooms**: the department page lists the department's rooms under their own heading, apart from
  its desks, and **Rooms** (`/ui/rooms`) lists the rooms a person reads or manages.
- **`_help` replies and undeliverable-address bounces** list writable desks under their department
  headings, then **Rooms you are a member of**, then **Direct addresses (people and agents)**
  ([system addresses](system_addresses.md#_help)).
- **JSON**: desk responses carry required `department_id`, `kind` (`desk` or `room`) and `access_mode` (`members` or `public`); agent responses carry
  `departments` (`id`, `name`, `slug`, `roles`) and `more_departments`.

Owners and admins see every department in these filters and headings. Anyone else sees the
departments they belong to or head, every department they manage, and the department of each desk
they can read, so the department of a desk in front of them is always named; any other department
is not found as a filter.

## The Departments workspace

The **Departments** rail entry (`/ui/departments?company_id={company}`) opens a read-only view of
the company's departments for its team members. Changes still happen on the company's Departments
tab and the desk settings, and every link to them goes to the existing form.

| Page | Shows |
| --- | --- |
| `/ui/departments` | The tree as a **map** (the default), a **directory** (`view=directory`), or a **3D building** (`view=building`, optional `floor`), with `q` search (at most 200 characters), `sort`, `branch` for one subtree, and `department_id` for the selected department in the side panel (its Work, Members and Desks previews). |
| `/ui/departments/{department}` | One department's page with tabs `overview`, `work`, `members`, `desks` and `activity`. Work takes `filter`: `open`, `running`, `waiting`, `queued`, `succeeded`, `failed`, `cancelled` or `attention`. |

Both pages take `window` (`today`, `week` or `month`) and are `no-store`. An unknown parameter,
tab or filter is `400`. Another company's department, or one the reader cannot see, is `404`, as
is a `department_id` that differs from the path. Returning from a department page keeps the view,
search and selection it was opened from.

**What the numbers count.** Each department counts the work on the desks it owns now, not its
sub-departments'. Moving a desk moves its history with it, so these are operational views, not
accounts. Runs on an agent's direct address or associated with the company are on no desk and
count nowhere. The company summary adds up the desks the reader can inspect; its caption says
when that is fewer than all of them. A goal's card follows the same rule: it counts its own
desks, and a run for the goal on another department's desk counts under that department. So a
goal's card can show nothing while the goal has work; the goal's status (see
[Goals](#goals)) counts every run for it.

- **Running** and **Waiting** are top-level runs in that state now. A child run counts only
  through its parent.
- **Need attention** counts actionable items, not runs: a waiting run can own a decision, and
  one run can own several items. The four indicators overlap and are never added up.
- **Done today** counts top-level runs that succeeded since UTC midnight. **Last 7 days** and
  **Last 30 days** count rolling UTC windows instead. Only this indicator follows the period;
  the Work tab's Succeeded list holds exactly the runs it counts.
- A department's indicators link to its Work tab: Running, Waiting, Needs attention, and
  Succeeded in the same period. Queued, Failed and Cancelled are Work filters of their own.

**Who sees what.** The tree shows the departments the reader can see (see
[Where departments show up](#where-departments-show-up)), and a parent they cannot see is
"unavailable", never named.

- Work, attention and activity cover only the desks the reader may **inspect**, desk by desk,
  as the desk's own page decides: the owner reads every desk, anyone else a public desk or one
  they hold a grant on. Someone who inspects none of a department's desks sees the restricted
  state instead of numbers.
- A manager (see [Access rules at a glance](#access-rules-at-a-glance)) sees the
  attention items on the desks they inspect in every department they manage. Owners and admins
  get a link on every item. Other managers get one on decisions and escalations only: those
  pages open for anyone who can read the desk, and acting on them stays with the reviewers or
  recipients. Company-wide run, binding and delivery lists stay with company administration.
- Desk lists show every desk the department owns. Only a readable desk opens; the
  department's managers get **Configure** on every desk, readable or not.
- Managers also get the **settings** menu, with only the entries their role allows (edit,
  members, desks, spend caps). Department pages add the **Spend** panel: the caps on the
  department and everything below it, read-only. The Activity tab adds the department's recent
  administration for them.

**Refresh.** The Map and Directory reload their content every 30 seconds while the tab is
visible, and right away when it becomes visible again. The Building view does not poll: it stays
live through its stream (below). **Refresh** reloads any view on demand.

- A newer request replaces an older one, and a search waits 250 ms after typing stops.
- Focus and typed text survive a reload.
- A failed reload keeps the last content, says when it was last updated and offers **Retry**.
  Losing access removes the content and stops reloading.

**Limits.**

- The map shows at most 100 departments per page. The directory and the department tabs page
  50 rows by default (`limit`, at most 100), through cursors tied to the page, reader, period
  and filter.
- The side panel previews 3 attention items, 3 runs, 5 members and 5 desks. The Overview shows
  6 members and 3 desks. Totals never come from a preview's length.
- A read slower than 500 ms is logged as "Department workspace read is slow".

### The Building view (`view=building`)

The **Building** tab (`/ui/departments?company_id={company}&view=building&floor={n}`) renders the
company's visible departments as offices arranged across storeys of one building, with a semantic
floor list below the 3D viewport that stays usable when WebGL is unavailable.

- **Layout and grouping.** Floor `0` (**Lobby**) holds the company's root department. Each storey
  above it holds up to 8 offices (`OFFICES_PER_FLOOR`), ordered with each top-level department and
  its sub-departments grouped together; adding a sub-department places it beside its parent and
  shifts later offices up. Archived departments keep their muted office so archiving does not move
  other offices; selecting an archived office shows read-only structure previews (members and
  desks) without admitting new work or linking to a department detail page. Departments the viewer
  cannot see are omitted without leaving gaps.
- **Offices, desks, and seats.** One **office** is one department (up to 6 directly owned desks
  drawn, with a link to the department's Desks tab when there are more). One **desk** is one
  channel owned by that department, and each **seat** at a desk is one agent bound to an active
  workflow on that desk (up to 3 seats drawn per desk). An agent bound to two desks appears as two
  seats and is counted as one agent and two seats; selecting an agent highlights every seat it
  holds on the open floor.
- **What the lights mean.**
  - **Desk lights (open runs):** lit screen for queued or working runs; paper stack with an amber
    light for awaiting review; red light for needs attention. Runs waiting on something else show
    no special light, and terminal runs (such as succeeded, failed, or cancelled) are not shown as
    open desk lights.
  - **Seat lights:** a seat lights whenever an open run on its desk uses a workflow version that
    includes that agent. This is per open run rather than per step, and the legend labels it
    **"at work on this desk"**.
  - **Far zoom (Tower):** zooming out to the whole tower shows all storeys with windows lit in
    proportion to open work / working agents on each floor.
- **Who sees work.** Authority follows the exact same inspection rules as Map and Directory. A
  plain member sees their visible offices and desks with no open-work lights or counts. A manager
  sees work only on the desks they may inspect; an unreadable desk is drawn in the office and
  listed in plain text without a link and cannot be opened.
- **Live updates.** The Building view holds one server-sent event stream
  (`/ui/departments/building/events?company_id={company}&floor={n}`) alongside the shell's
  run-counts stream, and does not poll. Events are hints re-read under the viewer's current
  authority. A run change on a drawn desk re-reads the open floor's work, at most every 250 ms, and
  sends a `desk` event for every drawn desk whose work changed. The stream also re-reads the whole
  floor every 30 seconds without any event, so new members, desks and seats, runs on desks that are
  not drawn, other floors' counts and lost access appear within that time. The first frame after
  a connect, a lag, more than 20 changed desks, and any change of structure or access send a
  `floor` event. While the stream is live it owns the open floor: a page reload for the same floor
  keeps the stream's work and only applies the selection. A change of structure refreshes the
  floor list and inspector once. The inspector otherwise refreshes on a selection, a floor change,
  **Refresh** and the tab's return. Losing the stream shows the shell's **Live updates paused**
  notice; the view reconnects after 1 s, doubling to 30 s, and asks the page once per outage
  whether access was lost.
- **Movement and decoration.**
  - **Errands** mean real work: when an inspectable desk gains work started by another desk on the
    floor (or off-floor / lifts), a robot carries a parcel along hallway and door cells without
    crossing walls.
  - **Outside workers** (cleaners, couriers, maintenance workers in the hallway only) and **idle
    wandering** (an inactive agent visiting the tea point, plant, or lounge and returning) are pure
    decoration: they never carry parcels and never light desks or seats.
  - **Company people** never move; they stand in their office in an idle pose.
  - Moving figures are capped at 40 (with errands taking priority over decoration). When
    `prefers-reduced-motion: reduce` is active, no figure moves and errands appear as a brief pulse
    on the receiving desk.

## Memory and knowledge

Each department, including the root, owns a memory namespace. Each company person and agent
owns a principal namespace. These identities follow their owners through renames and department
moves; deleting an owner retires its namespace through the memory lifecycle worker. Desks and
roles own no namespace, and an external correspondent gets none. Changing a lead moves no facts.
Memory must be enabled in company Settings before the service can be used.

A run captures its readable units when admitted, separately for each acting agent. It reads the
desk's department and its ancestors to the root. An agent holding a department's `lead` role also
reads that department's direct children; the entitlement follows that agent, even on another desk.
It grants no grandchildren or sibling units. Memory adds the agent's personal namespace; knowledge
has no personal namespace. A person’s personal memory requires their actual authenticated own
session. [Agent authoring](agent-authoring.md#memory-and-knowledge-scopes) describes the selectors
and deskless runs.

The default memory write goes to the local unit, or to personal memory when no local unit is
resolved. A personal save selects the acting principal's namespace. A run cannot write an ancestor
or another readable report unit merely because it can read it. Read levels and consumed-watermark
rules remain independent: belonging to a department never raises a reader's level.

The captured placement survives retries, children, renames and later tree or lead changes; later
admissions use the new topology. Current account, tenant, incarnation, audience, credential,
source and lease checks still apply. A deleted knowledge owner can stop a cached continuation;
retaining a historical result does not authorize sending it to another model request.

### The knowledge library

Documents belong to a department, with every access-level layer of the same file in that unit.
The library at `/ui/knowledge?company_id={company}` groups them by department, root first. Its
filter selects a department; a department's Knowledge card links to that filtered library.
Only layers within the viewer's current level are shown.

Manual library reads and search use the person's current memberships and roles, their ancestor
units, and every unit they manage (the departments they head and everything below them). Owners
and admins can read every unit, still within their own level. A run's knowledge search uses its captured agent unit set instead.
Both unit and level filtering happen before search ranking. A resolved knowledge read set is
bounded to 256 units; exceeding it makes that knowledge scope unavailable rather than searching
a partial set. The department's separately authorized roster and desks remain available.

Choose a department when uploading. Upload authority requires membership or a role in that unit,
managing it (heading it or any ancestor), or company owner/admin authority, and each
file's level must fit the uploader's level. Moving and deleting follow the same unit authority. Level-prefixed names such as `3_handbook.md` keep their existing meaning.
The native form supplies its selected department. A multipart API upload must put the required
`unit_id` field before the file fields; omitting it does not implicitly select the root.

**Move to** changes ownership of the whole file, with all level layers and chunks together.
The mover needs current write authority in the source and destination and authority for the
whole file. The destination picker pages through larger writable-unit lists. A stale revision
or refused move leaves the file unchanged. Moving a document to a common ancestor makes it
available to future eligible readers in both branches; there is no separate sideways grant.
Existing consumption proofs keep the unit recorded when the content was read.

The knowledge JSON routes are under `/api/companies/{company_id}/knowledge`:

| Method and path | Input |
| --- | --- |
| `GET /documents` | Optional `unit_id` filter. |
| `POST /documents` | Multipart: first `unit_id`, then file fields. |
| `POST /search` | JSON `query`, optional `unit_id` and `exact_terms`. |
| `POST /documents/{document_id}/move` | JSON `expected_revision` and `target_unit_id`. |
| `DELETE /documents/{document_id}` | JSON `expected_revision`. |

These routes recheck current company, unit and level authority. A filtered search refuses an
unreadable unit before embedding and checks authority again when reading the results.

A room turn reads and writes like a run on a desk of the room's department, whichever department
the answering agent comes from; a room owns no namespace of its own
([rooms](rooms.md#scopes-billing-and-goals)).

## Learnings and layer skills

A department and each of its desks carry learnings: short rules, and for classifier steps corrected
examples, that model steps on those desks follow. A desk follows the learnings of its own
department and of every department above it, from the root down, then its own, then those of the
workflow step being prepared. Skills can also be attached to a department, a desk or a workflow
step; they reach `agent.run` steps on the layer's desks and never grant tools.
[Feedback learning](learning.md) describes modes, the analysis pass, caps, folding and levels.

| Layer | Learnings and layer skills managed by | Where |
| --- | --- | --- |
| Department (including the root) | Whoever manages that department | The department's Learning section in the Departments workspace |
| Desk | Whoever manages the desk's department | The Learning card in the desk's settings |
| Workflow step | Whoever manages the workflow definition | The workflow's Learnings panel |

The learning mode (`off`, `review` or `auto`) is set per department, and a desk's managers may
override it for that desk; public desks cannot be set to `auto`. The department's analysis pass
runs on the department's own desk as the manager who last turned it on or changed a learning
mode or the pass settings, and its review decisions go to
the department's lead and reviewer role holders. Pass runs count against the department's spend
cap. Rooms have no learnings, and feedback given in a room writes no signal.

## Administration

A department's **head** is the holder of its `lead` role, or its deciding sponsor when that
sponsor is a person. A person **manages** a department when they are the company owner, hold
`admin` on the root, or head that department or any of its ancestors (a head's role on an archived
department manages nothing). Managing a department includes everything below it. An agent holding
`lead` heads its department for the desk grants above and coordinates work, but administers
nothing: configuration is done by people. Who answers a department's desk, the second escalation
hop and the lead shown in rosters stay with the `lead` alone. Managing a department grants no conversation access: a manager reads a members-only
desk only through its own desk grants.

| What | Who may change it |
| --- | --- |
| A department's name, slug, description, charter, deletion | Whoever manages its parent. The root's name, description and charter: the owner, a root admin or a root lead; its slug and parent never change and it cannot be deleted. |
| Moving a department | Whoever manages both its current and its new parent. |
| A child department | Whoever manages the department it is created under. |
| Members of a department | Whoever manages the department. Removing a person from the root removes them from the company and is the owner's. An agent moves into a department only by a person who manages both the agent and the department, and is never removed from its home. The member picker offers every person and only the agents you manage. |
| Roles held by an agent | The rule for the role below, and managing the agent. Anyone else is told the agent is not found. |
| Roles (`lead`, `reviewer`) | Whoever manages the department's parent. The root's roles are the owner's. |
| A desk, its settings, bindings and schedules | Whoever manages the desk's department (both departments when moving it). Saving a desk binding, responder or schedule also requires the binding's run-as person to see the desk (`binding.run_as_cannot_see_desk`; company-wide bindings are exempt, and the saving manager's own view is not required). Desk pickers list only desks of departments you manage. |
| Request rules (which departments may ask it) | Whoever manages the department being asked, up to their own level; the owner without bound. See [Requests between departments](#requests-between-departments). |
| A room, its settings and roster | Whoever manages the room's department. A room never moves. Managing it grants no reading: only the roster (and the owner) reads a room. |
| An agent: authoring, publication, tools, skills, deletion | Whoever manages the agent's home. A role it holds elsewhere gives that department's manager nothing; an agent whose home is archived is the root's. |
| A workflow definition | Whoever manages a department of one of its active bindings; an unbound definition belongs to its creator's default unit (the root for a root manager, else the single active department they head — never falling back to the root for anyone else, and a person heading several departments without managing the root cannot create an unbound definition directly). |
| Run control (cancel, retry, action reconciliation, run history) | Whoever manages the run's department and can see its desk or direct thread (a deskless run belongs to the root). |
| Knowledge documents | See "The knowledge library". |
| Skills, MCP and HTTP connections, and model connections | Whoever manages that department; the root's belong to the owner, root admins and root leads. Moving one takes managing both departments. See [Resources](#resources). |
| Spend caps of a department | Written by whoever manages the department's parent; the root's caps by the owner or a root admin. A department's own manager still reads its caps and spend. |
| Model pricing | Root managers (the owner, root admins, and root heads), matching full-company usage reads. |
| The company itself (edit, delete) and onboarding | The owner. |
| Team access levels, invitations, company TypeSafe connections, workflow tool registry, assistant provisioning, memory settings, local agents, company-wide run lists/boards, deliveries and the dashboard | Company administration: the owner and root admins, as described on those pages. A person who leads the root manages every department but is not a company administrator. |

Root admins may invite people as members; an invitation carrying the admin role, or addressed to
a current admin, is the owner's. Lists and pickers show what the viewer manages: desks a manager
can only read appear read-only and link to the conversation. A refusal of anything the viewer does
not manage is `404`, as for a stranger; a refusal inside their authority (an access level above
their own, an admin-role invitation) is `403` with a reason.

Each department's **Recent administration** card, shown to its managers, lists its last ten
events: who created, edited or moved it, added or removed members, assigned or cleared roles, and
set or removed request rules,
each with the role that allowed it (`owner`, `admin` or the lead of a department), beside the
system's own removals of role holders who lost their standing. The history is append-only and is
written in the same transaction as the change it records; a deletion is recorded too, though a
deleted department has no card to show it. Desk email
bindings, workflow bindings and workflow definitions record the acting role on their own audit
rows the same way.

## Resources

Skills, MCP connections, HTTP connections and model connections each belong to one department.
A new one goes to the department named when it is created; with none named it uses the shared
default-unit rule (the root for a root manager, else the single active department the person heads,
else — when they head none — their single active placement below the root, else none and the form
asks; creating a resource still requires managing that department). Knowledge uploads and new
workflow definitions share the same default-unit rule. Library skills and agents have no
department.

A resource is usable at its department and everything below it; a sibling never shares it, and
sharing means moving it up:

- **Agents.** An agent's tools, skills and model must belong to its home, to a department where it
  holds a role, or to an ancestor of either. This is checked when the agent is published and when a
  run that uses it is admitted; a native session also checks its tools and skills whenever it
  selects its bundle. Moving a resource out of reach refuses the next publication or run
  (`publication.resource_outside_unit`, `admission.resource_outside_unit`) until it moves back up
  or the agent is placed below it; published revisions are not rewritten. Editing an agent offers
  only the tools, skills and models it can reach; the new-agent form lists every model connection
  with its department and refuses one out of reach when submitted.
- **Workflows.** A connection a workflow selects must be in reach of its managing department when
  it is published, and a binding's connections in reach of its desk's department when it is saved
  (`binding.resource_outside_unit`) and when each run is admitted. An unslotted HTTP operation
  resolves only among the connections the run's desk reaches, so another department's identical
  operation neither substitutes nor makes it ambiguous. Any run whose desk reaches a connection may
  use it, provided the person it runs as is still a company member.
- **Google Sheets MCP connections.** A `sheets_mcp` connection belongs to one department and grants
  an explicit list of `(spreadsheet_id, tool)` pairs (at most 32 files and 128 pairs per connection)
  to that department and its descendants. Sibling departments never share a connection unless a
  shared ancestor holds it; separate sibling connections can hold disjoint files and tool rights
  (for example, Sales appending to Leads while Finance reads Leads and appends to Reports) and
  revoking one sibling's grant leaves the other intact. Moving a `sheets_mcp` connection or moving a
  desk rechecks live department reach before dispatch and requires re-review when connection
  ownership changes. Direct agent or non-workflow calls to `sheets_mcp` are refused; only compiled
  `google-sheets-v1` workflow steps may invoke granted Sheets tools.
- **Models.** Each provider is configured once per company, by the department that owns it. A
  department may mark one of its own model connections as its default; an agent created without a
  model pins the nearest default from its department up to the root (the root's for an agent in
  no department). Changing a default affects later creations only. The company keeps at least one
  model connection once it has one, and the root exactly one default while it has any; the company
  settings page edits the root's model connections and a department's page edits its own.

A room turn is admitted under the room's department, so an agent invited from another department
must reach its tools, skills and model from there, and its usage counts against the room's
department and its ancestors; [rooms](rooms.md#scopes-billing-and-goals) has a worked example.

Moving a resource takes managing both departments and lists the agents and bindings that use it.
Skills, MCP connections and HTTP connections have a move form on their pages; every kind moves
with `POST /api/companies/{company_id}/{skills|mcp-connections|http-connections|model-connections}/{id}/move`
and `{"unit_id": …}`. A moved model connection
stops being a default, unless the root had none, and the root's default cannot move away while the
root keeps another connection.

### Spend caps

A department may cap its model spend per UTC day and per UTC month. Each settled model call adds
its priced cost (the price configured when it settled) to the department its run was admitted
under and to every department above it, so a cap bounds the department's whole subtree.
Models with no price count zero and are shown as unpriced tokens. Once counted spend reaches a cap,
a new run on that department or below is refused with `budget.unit_exhausted`, naming the nearest
exhausted department; runs already started finish and may go past it. A cap is set by whoever
manages the department's parent (the owner or a root admin for the root), on its page or with
`PUT` / `DELETE
/api/companies/{company_id}/departments/{department_id}/budgets/{day|month}` (`{"cap_micros": …}`,
micro-USD); a department's own manager still reads its caps and spend. A goal also has a `total` cap; see "Goals". Deleting a department deletes its caps and keeps what it counted in the departments
above it.

The usage page groups spend by the department each call was attributed to and drills down to its
desks; a department's manager sees the departments they manage, root managers all of them, and
only root managers change prices. Its "Spend counted toward caps" section and the dashboard's
"Spend by department" panel show each cap, the counted spend and what remains.

## Goals

A goal is a department with an end: a launch, a migration, a churn push. Choose **Goal** as the
kind when creating it (or change the kind later, as the parent's manager). Apart from what is
listed here, a goal is a department: it has its own desk, members, roles, memory, resources and
caps. Its charter says when it is done, and an optional target date says when it should be. The
root is always standing, and only a goal has a target date. The create form names one deciding
sponsor; add more sponsors on the goal's Sponsors card. The JSON create takes the whole list.

The recommended shape is one standing department for the people and agents who plan goals, with
one goal under it per goal. The sample
`src/application/workflow/templates/goal-plan-approve-dispatch.yaml` is a starting point for a
goal's desk:
- the lead plans;
- the deciding sponsor approves with `decision.human`;
- the lead dispatches the work to department desks with `channel.call`, which its agent must hold.

Publish it once and bind it on each goal's desk.

**The trail.** Every run done for a goal records it, in whatever department it runs. It is fixed
when the run starts, and the model cannot set or change it. A run serves the first of these that
is still an active goal:
1. the goal of the run it reruns;
2. its parent run's goal, for a child run; a local-agent call started from a workflow takes that
   workflow run's goal;
3. for a room turn, the goal its discussion recorded at its first goal-bearing turn;
4. its thread's goal;
5. the nearest goal at or above its desk or room.

A `channel.call` from a goal's run records the goal on the thread it opens, so a later reply on
that thread serves the goal too. A plain `message.send` thread records none. Once the goal is
archived, or no longer a goal, new runs on its threads serve no goal and are admitted by their own
department. What was recorded stays as it was.

**Archiving a goal** counts its open runs everywhere, not only on its desks. Cancel-and-archive
cancels the goal's own run trees, including their calls into other departments. A run elsewhere
that started outside those trees can only be ended by its own department; for example, a Sales run
admitted later on a call thread. While one is open, the archive is refused and says how many such
runs there are in other departments.

**A goal with recorded work cannot be deleted**, even after it becomes standing again. The refusal
says to archive it instead. Deleting
the company removes everything as before.

**A goal's budget.** A goal may have a total spend cap, for its whole life, beside the day and month
caps any department may have. Its Budgets card offers "Goal total cap (USD)", and the JSON route is
`PUT` / `DELETE …/departments/{goal_id}/budgets/total`. The total counts every settled model call
of a run that serves the goal, in whichever department did the work; the day and month caps keep
counting the department's own desks and those below. Once the counted total reaches the cap, new
work for the goal is refused with `budget.goal_exhausted`, naming the goal: a root run on its desks
or on a thread it opened, and a `channel.call` child it would start in another department, which
the caller gets as a `denied` closure. When a department cap and the goal's cap are both reached,
the department is named. Work already admitted finishes. Only a goal has a total cap
(`budget.total_goal_only`), and a goal keeps it until it is cleared: changing such a goal to
standing is refused with `department.goal_budget_on_standing`.

**A goal's status.** A goal's page opens with its status: runs per department and state, decisions
waiting on a person (oldest first, with the reviewers' names, at most 50 listed), open escalations,
channel calls by closure (calls refused before launch count as `denied`), spend per department
against the total cap, and when work started, last finished and last moved. It counts the goal's
newest 10,000 runs and says so when there are more. It shows counts, states, department and
reviewer names and times, never run content. "Runs for this goal" opens the runs board filtered to
it (`goal_id`); the board's Waiting view filters by department only, so use the status's waiting
list for a goal's decisions.

**Who sees a goal.** Its managers (see [Access rules at a glance](#access-rules-at-a-glance)) and anyone who may view one of its desks. A member who sees
the goal through a desk sees its counts and the names of the departments working on it, but opens
only the runs they could open anyway. Anyone else is told the goal is not found.

**The Goals tab** on the company page lists the goals you may see, with lead, deciding sponsor,
target date, open, waiting and failed runs, and spend against the cap; "Archived goals" lists the
archived ones. Choosing a goal opens its status there, so someone who sees the goal only through
one of its desks can read it without opening the department. Counts per goal cover its newest 500
runs ("500+" when there are more); the list shows the newest 200 goals and says when there are
more.

**`goal.status`** is an opt-in built-in tool for a goal's planning agent. It takes no arguments and
answers the status of the goal the calling run serves, the same JSON as the API. The agent must hold
the goal's lead or sponsor role; otherwise it answers `goal.not_authorized`. A run that serves no
goal, or whose goal is no longer one, gets `goal.none`. It reads, and never acts. Its answer names
the departments working on the goal and their spend; it carries no run content.

## Archive

Archive a department that should stop working for now but whose history, knowledge and spend you
want to keep: a team on pause, a project that ended, a unit being merged into another. Delete it
when nothing it holds is worth keeping. Archiving is undone by a restore; deleting is not. To keep
its setup for recreating it elsewhere, export its [blueprint](#blueprint) first; an export is the
setup, not a backup of its conversations, memory or knowledge.

Archiving a department archives every department below it in one step. Departments below that
were archived earlier keep their own date. The root cannot be archived. The parent's manager
archives and restores; a department's own head does not. While it is archived:

- Nothing new starts on its desks: no message, schedule, retry, local-agent session or prompt to
  one, or native call admits work there. Mail and relays to its desks are refused as for a
  disabled desk, and the mail directory leaves its desks out. Each desk's own `enabled` setting is
  untouched, so a restore returns every desk exactly as it was.
- Nothing is configured there: members, roles, the charter, name, parent and escalation default,
  desk settings, bindings, schedules, responders, transport bindings, spend caps, knowledge uploads,
  and creating or moving a desk, document, skill or connection into it are refused with
  `unit.archived`. Deleting a desk, document or schedule, moving a desk, document, skill or
  connection out to an active department, disabling a schedule or binding, and deleting the
  department itself still work, so an archived department can be emptied and deleted (unless it
  has work recorded for it as a goal; see "Goals"). A skill or
  connection left in it can still be edited by its managers; nothing below can select it.
- Its threads, runs, decisions and escalations stay readable under the desk grants that existed,
  and membership and roles in it grant that reading and nothing else. Its knowledge and memory are
  kept and read from above: the parent's head and the root's managers read them, and an agent's
  results mark such hits `"archived": true`. Its own members and heads no longer read them. Its caps and counted spend are kept. An
  agent whose home is archived is managed by the root's managers and reaches only through roles it
  holds in active departments; move it to an active department to give it a working home.

Its rooms take no new turns (`unit.archived`), and their threads can be neither paused nor resumed.

A department with unfinished runs or open room discussions here or below cannot be archived. The
refusal says how many, and the department page offers to cancel them and archive ("Cancel open
work and archive"); each cancellation is recorded with who asked for it. Cancelling also ends the
rooms' queued and running turns and open discussions (`unit.archived`). More than 64 open runs must finish or be cancelled first.
An archive is also refused while an active binding addressed to an agent whose home is there has
roles to resolve, since the agent would be left with no active home. Deactivate the binding first,
or move the agent to another department.

Restoring brings back that one department, and only when its parent is active. Departments below
it stay archived until each is restored. The department list keeps archived departments under
"Show archived"; pickers and filters leave them out, the usage page shows their caps and the
calls attributed to them only when "Include archived departments" is ticked (or when you drill
into one), and desks, groups and run lists of past work name them "(archived)".

## Delete

The root cannot be deleted. A child department is deleted only when it owns no desks, knowledge
documents, skills or connections, and has no child departments. Reassign or delete its desks,
move or delete its documents and resources, and move or delete its children first. A department
with runs or threads recorded for it as a goal is never deleted, even after it stops being a goal;
archive it instead. The refusal
says it still owns desks, or names the skills and connections it still owns; one for knowledge
documents says only that the department is still referenced. Its members and role rows go with it; its memory namespace
is retired through the durable lifecycle worker. A [blueprint](#blueprint) exported first keeps its
setup, not its history.

## Blueprint

A department's managers see a **Blueprint** card on its page: **Export** shows the department's
setup as one YAML document (with what it leaves out), **Import** previews a pasted or uploaded
document, or a shipped sample, against the department and applies it, and **History** lists the
last ten documents applied to it. A plain member sees no card. An export is the setup, not a backup:
conversations, memory and knowledge documents are not in it. Applying a document from someone else
gives its agents the prompts and tool grants written in it, so read the preview first. The format,
preview, apply, samples and the Agent Builder's blueprint tools are described in
[blueprints](blueprints.md).

## JSON API

All under `/api/companies/{company_id}`. Writes follow [Administration](#administration); reads
cover the departments the caller belongs to, heads or manages. Anything else is answered `404`, as
for someone outside the company.

| Method and path | Does |
| --- | --- |
| `GET /departments` | Lists the active departments the caller can see; `?include_archived=true` adds archived ones. |
| `POST /departments` | Creates one: `name`, optional `slug` (from the name when left out), `description`, `charter`, `parent_id`, `icon`, `lead` (a principal id), `escalation` (role/hops or null), and for a goal `kind: "goal"`, `target_date` (`YYYY-MM-DD`) and `sponsors` (principal ids; the first decides). |
| `GET /departments/{department_id}` | One department with its `members` and `roles`. |
| `PATCH /departments/{department_id}` | Changes only the fields present; `null` clears an optional field, and for a child's `parent_id` selects the root. The root cannot be re-parented. `icon` cannot be cleared. `kind` (`standing` or `goal`) and `target_date` change a goal; a standing department refuses a target date, so turning a goal with a date into a standing department also sends `"target_date": null`. |
| `DELETE /departments/{department_id}` | Deletes it (see "Delete"). |
| `POST /departments/{department_id}/archive` | Archives it and every department below it (see "Archive"). Optional JSON `{ "cancel_open_runs": true }` cancels their unfinished runs first. |
| `POST /departments/{department_id}/restore` | Restores that department alone; its parent must be active. |
| `PUT` / `DELETE /departments/{department_id}/members/{principal_id}` | Adds or removes a member. |
| `GET /departments/{department_id}/rollup` | A goal's status (see "Goals"), for those who may see it; a department that is not a goal, or one the caller may not see, is `404` "Goal not found". |
| `GET /departments/{department_id}/blueprint`, `POST …/blueprint/plan`, `POST …/blueprint/apply` | Export, preview and apply a [blueprint](blueprints.md#json-api), for the department's managers. |
| `PUT` / `DELETE /departments/{department_id}/roles/{role}/{principal_id}` | Assigns or clears a role. PUT requires JSON `{ "decider": false }` (`true` selects a sponsor decider); DELETE accepts `?successor={principal_id}` for sponsor handover. Reads include `decider` for every role holder. |

Refusals: `409 Conflict` with `code` `unit.archived` for a write to an archived department, and
`unit.archive_open_work` with `count`, `elsewhere` and `cancellable` for an archive with unfinished runs
(`elsewhere` counts a goal's runs in other departments that only those departments can end);
`409 Conflict` for a taken slug or a department that still owns desks, knowledge documents, skills or connections, or has children;
`400 Bad Request` for a cycle, too deep a tree, one of the company's principals that is neither
a person nor an agent, `department.target_date_goal_only`, `department.root_is_standing` or
`department.sponsor_duplicate`, `department.goal_budget_on_standing`; `409 Conflict` for deleting a department with work recorded for it as a goal; `404 Not Found` for a principal or parent department that is not the
company's.


`PATCH` accepts `escalation: {"notify":"sponsor","hops":2}`; `escalation: null` clears the
local setting and restores inheritance. Omission preserves it. The same validated shape is used
for binding and department policies. Only the sponsor decider resolves as a reviewer or executor:
`decision.human` needs a person; `agent.run`, `decision.agent` and `ai.classify` need an agent.
Other person sponsors receive a private information notice; agents receive none, and informed
holders cannot settle a decision. Decision-email preferences apply. Parked decisions with
`reviewers_follow_role` replace both deciding and informed holders atomically; otherwise the run
keeps its admission snapshot.
