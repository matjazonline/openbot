# Configure and publish a reusable agent

Open **Agents** for the selected company. Edit the agent's model, instructions, ordered skills
and tool assignments, then save the draft. Saving does not publish or deactivate the agent.
The publication panel previews the **saved** draft; save pending edits before previewing or
publishing them. A stale save keeps submitted fields for reconciliation with the newer draft.

Assign capabilities on the agent:

- Built-ins provide message send/reply, knowledge search and, while company memory is enabled,
  memory tools. Message authority still comes from
  the workflow's actual desk or principal target and source message. A send goes to a public desk,
  a desk the agent holds a `participate` grant on, or a members-only desk of a department the run's
  department may ask ([requests between departments](departments.md#requests-between-departments));
  a room only when the agent is on its roster. A workflow step's own send, with no agent author,
  reaches a public desk or a members-only desk its run's department may ask, and never a room.
  The rule is checked when the send is planned and again when it is published. Ordinary edits cannot add Builder provisioning
  privileges; a trusted Builder copy may retain or drop its existing provisioning bindings.
- HTTP choices identify a company connection and approved operation.
- MCP choices identify a company connection, operation, reviewed version and remote tool name.
  Granting the connection, reviewing discovery, approving an operation and assigning it to an agent
  are separate actions. The selector performs no discovery or remote call.
- Workflow tools identify a registered workflow, immutable version and parameter configuration.
  Repointing a registration does not silently change an existing binding's captured version.

Each agent-visible alias appears beside its actual target. Skills may require particular aliases;
preview reports missing aliases. Renaming an alias does not change what a tool can do. A changed
target or alias receives a fresh binding identity. Keep the existing identity to retain an
unchanged assignment, including a historical workflow pin.

Publish with the draft revision, active revision and request key shown by the panel. A successful
publication updates the active agent revision independently of workflow versions. Future root
admissions select it; queued/running runs, retries and children retain their captured manifest.
Editing shared skill text or an agent draft does not replace those frozen definitions.

A [blueprint](blueprints.md) applies agent changes the same way: each created or changed agent is
saved and published as a new revision, under the applying person's authority, so the panel shows
it as the active revision afterwards and runs already admitted keep theirs. Like the agent save, a
blueprint keeps or removes a provisioning built-in but never adds one.

An explicit revoke affects the exact binding or skill-assignment identity. Publication that removes
an assignment retires its live grant too. Restoring a connection or registration does not revive
a revoked incarnation. To restore an agent tool, remove it from the draft, select it again, save
and publish a fresh binding. For a revoked skill assignment, remove and save it, then add, save
and publish it again. Deactivation stops new root admissions without changing historical runs.
Current account, model, connection, reviewed-operation and assignment authority still applies to
running work; revocation may stop the next guarded call.

In **Workflows**, choose the model step and company agent, then use **Use selected agent in source**.
This changes unsaved source only; save and validate the workflow afterward. The capability panel
shows current information, not a guaranteed revision for every future run. An agent's HTTP/MCP
tools need no duplicated workflow resource slots. Explicit `http.call` and `mcp.call` steps retain
their own resource requirements. `ai.classify` and `decision.agent` use instructions/model only,
with no tools or skills. Agents execute within workflow model steps; publication does not expose
an unrestricted standalone execution endpoint.

Run details show the immutable manifest, selected agent revisions and workflow dependency versions.
Step details show the actual revision and binding targets; tool-call provenance identifies the
saved action invocation or child call. Child rows name their actual workflow/version. These views
use captured definitions and identifiers, so later renames, publication, repinning or revocation
cannot rewrite history. Restricted run content also hides capability provenance. Dependency and
call-origin projections show at most 50 entries per list and explicitly report truncation; revision
history shows 20 entries per cursor page. Catalogs show 50 choices per page and retain selected
identities outside their page.

## Direct address and shared desks

Creating a company agent atomically gives it a principal address at its slug, a published
autonomous workflow and an active direct binding. A taken slug refuses the entire creation.
Agent and desk slugs share one namespace. A rename moves the agent's canonical address; it does
not create a forwarding alias. Creating a working agent requires an enabled model with a keyed
company connection. Library definitions get their address and binding when copied into a company.

Under **Agents → Settings → Agent access**, choose who can use the agent.

- **Department rules** is the default. Company members can write when any active department
  they belong to can ask the agent's home department. Agents use their asking department.
- **Public** also admits external messages to the direct address. External senders gain no inbox access.
- **Selected users** lets the company owner pick 1–100 current company members. They can find
  the direct inbox and message the agent regardless of department. Each member can read only
  threads they participate in. The owner can manage the agent and read its direct conversations.
  Include the owner in the selection to let them send messages too.

Removing someone from the selection revokes access to earlier threads while the restriction
applies. Leaving the company drops the grant, even if the person later rejoins. If everyone
leaves, the address stays closed until the owner selects someone or changes the mode.

A selected-users agent answers only through its own direct messages. Other agents, shared desks,
rooms, schedules, local profiles and manually started workflows cannot use it. Changing an
existing agent to this mode can therefore stop other workflows that reference it. New saves
and thread captures go to the agent's personal memory. That memory belongs to the agent and
can be recalled across its conversations. Changing access moves no existing memories. Use
separate agents for people who must never share remembered information.

The JSON API accepts an array of company user UUIDs in `selected_user_ids` with
`open_to_public` false. Omitting the list on update preserves it. Send `null` to return to
department rules, or send `null` and `open_to_public` true for public access. An empty array,
a user outside the company or simultaneous selected and public access is rejected.

For department and public access, the settings of each shared desk remain independent.
An agent's direct threads are read only by their participants and the company owner. When spam scanning is unavailable,
opening direct access requires the explicit form confirmation. Opening access does not configure
DNS, inbound provider routing or outbound sender-domain authorization; an already routed company
domain requires no extra per-agent mailbox or DNS record.

The agent settings show the direct address. **Create additional desk** adds a separately configured
shared desk; it is optional. The Builder's `create_agent` provisions the same direct endpoint,
while `create_desk_for_agent` creates a shared desk for an existing agent. Deleting an unused agent
removes its owned direct binding and workflow. Retained direct threads, runs or other publication
consumers refuse deletion, preserving history.

### Asking another department

An agent asks another department for work through `channel.call` (synchronous request/response to
a desk), `message.send`, or a relayed reply to a members-only desk or another agent's direct
address. Unless the target is public (a public desk, or a **Public** direct address), the calling run's asking department (its desk's or room's department, or the acting
agent's home when deskless) must be allowed to ask the target department — either by default
(same department, membership or role in the asked department, or heading its parent or a direct
child) or through a request rule configured on the asked department
([requests between departments](departments.md#requests-between-departments)). A room takes only
its roster; request rules do not admit rooms.

- **Ceiling of a request.** A `channel.call` child reads no higher than the lowest of the calling
  run's read ceiling, the request rule's level (`0` on a public desk without a rule) and the asked
  desk's `run_as` person's level. If the calling run has already read content above that ceiling,
  launch is refused before a child is created with `request.above_level`. Relayed messages between
  agents carry no level above `0`: a run started by an agent-to-agent relay with no person on its
  thread reads public data only.
- **Refusal codes.** `channel.call` returns typed errors (`request.above_level`,
  `channel_call.target_unavailable`, `channel_call.cycle`, `channel_call.revoked`,
  `channel_call.review_rejected`, `channel_call.review_expired`, `channel_call.response_invalid`,
  `channel_call.invalid_input`, `channel_call.deadline_invalid`) or `denied` closures
  (`channel_call.room_target`, `channel_call.desk_disabled`, `channel_call.no_responder`,
  `channel_call.destination_unavailable`, `budget.unit_exhausted`, `budget.goal_exhausted`,
  `channel.denied`). `message.send` refuses disallowed desks with `message.rejected`, and rechecks
  the rule again at publication. See [Channel calls](workflow-operations.md#channel-calls).

### Joining a room

Adding an agent to a room's roster gives it a **room member binding** in the same transaction. The
binding runs the agent's own autonomous workflow at the version its direct binding runs, as the
room's automation actor. The agent answers a room turn with that workflow's result, read through the
room reply contract:

- the reply body is the result's `body`;
- the members it addresses are the optional `mentions` list, at most 16 names, each a member's
  handle or display name.

The shipped autonomous workflow carries both: its `output_schema` declares `mentions` as an array
of at most 16 strings of at most 160 characters. A workflow whose `output_schema` cannot carry
`mentions` cannot answer in a room. The agent still
joins, without a member binding, and its turns are refused `room.unavailable`. An agent without a
direct binding of its own workflow joins the same way. A local agent's room turn is refused
`room.step_unsupported`. Removing the agent from the roster deactivates the binding; adding it
again reactivates it under a new revision. See [rooms](rooms.md#agent-turns).

The member binding follows the direct binding. Every write to the direct binding rewrites the
agent's member binding in each room it belongs to, in the same transaction, at a new revision: the
workflow version, parameters (such as `approvers`) and resources are copied again, and
deactivating or reactivating the direct binding does the same to the room's. The room keeps its
own automation actor. If a room's copy fails its own checks, the direct write is refused with an
error naming the room. An agent with two direct bindings on its own workflow cannot join a room
or answer in one until one is removed (`room.ambiguous_direct_binding`).

## Memory and knowledge scopes

Memory follows departments (`unit` namespaces) and live company people and agents (`principal`
namespaces). Desks and roles own no memory. Enable memory in company Settings before publishing
an agent that binds `search_memory`, `memory_timeline`, `memory_details` or `save_memory`.
Assignments expose the tools; each call still needs its actual scope and current authority.

Admission captures each acting agent's readable unit set separately: the desk's department,
its ancestors to root, and direct children of departments where that agent holds `lead`.
Another agent in the same workflow does not inherit those lead reads. A room turn captures the
room's department in place of a desk's, whichever department the agent belongs to
([rooms](rooms.md#scopes-billing-and-goals)). Knowledge searches exactly
that unit set; memory can also read the acting agent's personal namespace. A person's personal
memory is available only through the existing authenticated own-session rule.

A deskless run uses the agent's home: every agent has exactly one home department, the root when
it was placed nowhere ([departments](departments.md)). Its unit set is that home, its ancestors to
root and the direct children of departments it leads, and its default write is the home. An owner
or admin can keep an agent's memory private (company Settings → Memory): a deskless run of that
agent then has no unit write, so its default saves and thread captures go to personal memory,
while it still reads its home. Desks and rooms always write to their own department. The setting
is read when the run is admitted; changing it moves nothing already saved. The agent's personal
namespace is in every run of the agent, desks and rooms in other departments included.
Retries and children keep captured placement; a workflow-origin native continuation
reuses its source's captured scope and cannot replace missing historical context with freshly
widened unit access. Current account, incarnation, audience, credential, source and lease
checks continue to apply.

For agent memory search and timeline, `scopes` accepts these selectors:

| Selector | Selects within the captured scope |
| --- | --- |
| `personal` | Authorized principal memory, including a person's namespace only with own-session proof. |
| `unit` | The local write unit, when one is resolved. |
| `ancestors` | The rest of the captured local-to-root chain. |
| `reports` | Direct-child units readable through this agent's lead roles. |

Omit `scopes` to use all readable namespaces. For example, search with
`{"query":"return policy","scopes":["unit","ancestors"]}`. Results label their scope, such as
`unit:support` or `reports:returns`, and carry namespace-aware identities. Pass both identifiers
to details: `{"items":[{"namespace":"NAMESPACE_UUID","id":"OBSERVATION_UUID"}]}`.
Use the actual returned identifiers. `company` and `user` are no longer accepted selectors.

Save accepts `facts`, optional `scope` (`unit` or `personal`), and optional `subject`. An omitted
scope writes to the local unit, or to personal memory when the run has no unit write (a private
agent outside a desk or room). In a person's own private session, personal means that person's
private memory. An explicit `unit` save without a unit write is refused with
`memory.scope_unavailable`. Read permission on an ancestor or report
unit gives no write permission there. For example,
`{"facts":["Prefers email follow-up."],"scope":"unit","subject":"PRINCIPAL_UUID"}` tags a fact
about a principal the run is authorized to see; `subject` does not change its owner or level.
The [operator subject command](deploy.md#memory-about-a-person) can list or purge those tagged
unit observations.

Workflow `memory.load` and `memory.save` use strict scope literals: `{"unit":"own"}`,
`{"unit":"root"}` or `{"agent":"agent_key"}`. Reads remain within the captured set;
writes remain local or personal, so selecting root does not authorize an upward write from a
child unit. A reachable `unit: own` step needs a local unit: activating a company-wide binding
without a desk is refused with `binding.memory_scope_needs_desk`. The old `{"company":true}`
form is removed.

On a department desk the host context names the memory write unit and searchable knowledge units.
Levels remain separate from placement: consuming a higher-level fact still raises the existing
watermark and can withhold a lower-audience reply. Changing a lead or re-parenting a department
moves no stored facts; later admissions use the new placement.

## Skill directories

Company owners can import a ZIP from **Skills**. Operators have the same controls in the global
skill library. Include `SKILL.md` at the archive root or inside one enclosing directory, with its
supporting `scripts/`, reference files and binary assets. Its YAML frontmatter needs a `name`
matching the skill slug and a nonempty `description`. Preserve executable file modes when
creating the ZIP; an executable script stays executable on export.

Use **Replace directory** to replace the saved instruction text and all supporting files together.
An invalid upload leaves the existing skill intact. Ordinary metadata edits preserve supporting
files. **Download ZIP** exports public revisions. The file list shows paths, sizes and
executable flags. Portable Blueprint exports also require public revisions for skills and skill
references they include. Copying a global skill into a company creates independent files. If its slug
already exists, the copied frontmatter uses the new slug too. Published agent revisions retain
the original file bytes and executable flags even after the shared skill changes.

Archives accept at most 64 supporting regular files, 256 KiB per file and 512 KiB total decoded
assets. The ZIP itself may be at most 1 MiB and contain 130 entries, including directories.
Instruction text is limited to 16 KiB; plain text
skills receive generated frontmatter on export. Paths must be portable relative ASCII paths,
at most 240 bytes, without traversal, case collisions or file/directory collisions. Symlinks,
special files, encrypted archives and ZIP64 are rejected. Empty directories are not stored.
Importing a script does not execute it on the Openbot server.

Company JSON skill writes under `/api/companies/{company}/skills` and operator writes under
`/api/skill-library` accept `files` entries shaped like
`{"path":"scripts/check.sh","content_base64":"ZWNobyBvawo=","executable":true}`.
`instructions` remains the canonical `SKILL.md` source: do not duplicate it in `files`. Omit
`files` on update to preserve supporting files, or submit `[]` to clear them. List responses
return file counts; load an individual skill to read its file content. These asset JSON routes
allow bodies up to 2 MiB. Updates and directory replacements require the current
`expected_revision_id` for both company and library skills.

## Feedback learning tools and skills

**`propose_learning`** is an opt-in built-in tool. Bind it when an agent should turn a member's
correction ("from now on quote in EUR") into a suggestion for its desk. It is offered only during
an `agent.run` on a desk whose learning mode is not `off`; a call after the mode turned off is
refused with `learning.not_enabled`. The input is `{text, scope, reason}` with `scope` one of
`desk`, `department` or `step`; the reason is at most 500 characters. The tool only queues a
signal (`{status: "queued", signal}`) for the department's analysis pass; it never changes the
agent's or the desk's instructions. A run may queue at most 3 suggestions
(`learning.suggestion_limit`); repeating the same text returns the first suggestion without using
a slot, and a department whose pending queue is full refuses with `learning.queue_full`. See
[feedback learning](learning.md).

**Agent skills and layer skills.** A published agent pins each skill to an immutable revision.
When the same skill is attached to a layer, the agent's pin takes precedence. Among layer
attachments, the most specific eligible layer wins. Layer skills attach to departments, desks or
workflow steps and carry no `required_tools`.

A step sees only revisions at or below its read ceiling. Including a skill raises the run's
content level to cover its text. Steps render up to 8 KiB of skill instructions inline. Above that
threshold, the step lists each available revision by slug, description and revision identifier.
Pass the listed `revision_id` to the automatically supplied `read_skill` tool to read its frozen
instructions. `ai.classify` and `decision.agent` use inline step skills up to 4 KiB.

Company skill revisions record their access level. New skills default to L0 and an edit that omits
the level keeps the current value. Native agent bundles, portable blueprints, and the shared
skill library require public skill revisions.

## Company API

Use the existing authenticated company owner/admin session and browser Origin/Referer protection.
Replace illustrative UUIDs with identifiers returned by this company. Reads and writes recheck
current authority; a valid identifier from another company grants no access.

`GET /api/companies/{company}/agents/{agent}/authoring` returns the draft revision, active summary,
ordered assignments and first history page. Catalog endpoints under that agent are
`tool-connections?kind=http|mcp`, `tool-options?kind=builtin|http|mcp|workflow` (with `connection` for
HTTP/MCP operations), and `history`. Catalog responses contain `items` and `next`; pass `next` as
`after` for subsequent options/connections. History uses both `before_created_at` and `before_id`.
`GET /api/companies/{company}/agents/directory` lists scoped agent identities. Each entry carries
`departments` (the departments the agent belongs to or holds a role in: `id`, `name`, `slug`,
`charter`, `roles`) and `address`, the agent's direct endpoint as `{"principal_id", "address"}`, or
`null` when no address is available.

Update an existing draft with `PUT /api/companies/{company}/agents/{agent}`:

```json
{
  "expected_revision": 3,
  "agent": {
    "name": "Support",
    "slug": "support",
    "provider": "openai",
    "model": "your-enabled-model",
    "system_prompt": "Answer support questions using the approved tools.",
    "native_permissions": "full",
    "open_to_public": false,
    "description": "Customer support",
    "skill_ids": []
  },
  "tool_assignments": [
    {
      "binding": null,
      "alias": "knowledge.search",
      "choice": {"kind": "builtin", "tool": "search_knowledge"}
    }
  ]
}
```

`native_permissions` is required on create and update. Choose `auto`, `accept_edits` or `full`
for native execution; it does not grant hosted workflow tools.

Read the saved revision from the response's `agent.draft_revision`. Omitting `tool_assignments`
preserves them; `[]` clears the draft list. Omitting `skill_ids` preserves ordered skill assignments;
`[]` clears them. For an unchanged tool, submit its existing `binding` and exact `choice` returned
by authoring. Catalog `choice` values carry exact HTTP/MCP/workflow identifiers; use those values
rather than fabricating operation names, review versions or workflow parameter digests.
Create uses `POST /api/companies/{company}/agents` with flat agent metadata. It creates the agent,
publishes its first revision and gives its principal the direct address at its slug, an autonomous
reply workflow and an active direct binding, all in one transaction. No desk is created. The company needs a model
connection first: an omitted provider and model are pinned to the first model of the nearest
default from the agent's department up to the root (the root's default when it is in no
department), and an explicit model must belong to that department or one above it. The form's
"Default for its department" choice does the same.
A taken address, a model the company's connections lack or an unmet publication prerequisite (such
as a skill whose tool the draft does not bind) refuses the whole create. Optional `department_id`
and `role` (`"lead"`, which needs `department_id`) place the agent in a department. Library
copies follow the same rules; a library model outside the copy's department is replaced by the
nearest default from that department up to the root. Later edits are saved to the draft and published as new revisions.
The update contract requires the nested payload and expected revision.

An `agent.run` on a desk a department owns gets that department's context as system text after
the agent's own instructions and before its skills: the department's name and charter, a sentence
that the agent answers as the lead when it holds the department's `lead` role, and the desks around
it: the department's own desk, its parent's, its child departments' desks and its agents' principal addresses,
each by address (at most 20 children and 50 agents, with a note when there are more). The context
follows the desk's ownership. A principal-owned direct thread has no owning desk department, so
it does not acquire department context from the agent's memberships. A public department desk gets the name, charter and
lead sentence but no desks, since its conversations are with outsiders. The context only lists
addresses; an outbound system note posted with a channel destination does not start that desk's work. A run that is retried reuses
the context it first prepared with, even after the charter or roster changes.

`POST .../{agent}/preview` previews the saved draft and returns revision/count metadata.
`POST .../{agent}/publish` accepts:

```json
{
  "expected_draft_revision": 4,
  "expected_active_revision": null,
  "key": "support-publication-4"
}
```

Use the observed active revision UUID instead of `null` when replacing an active publication.
Retain **all three fields** when retrying the same publication. Reusing its key returns the original
receipt, even if a later publication or deactivation has occurred; it does not reactivate that old
revision. Publication receipts contain revision identity, draft revision and digest, without prompts,
skill text, schemas, raw parameters or credentials.

`POST .../{agent}/revoke` accepts exactly one of `{"binding":"UUID"}` or `{"skill":"ASSIGNMENT_UUID"}`.
`POST .../{agent}/deactivate` requires `{"expected_active_revision":"UUID"}`. On a stale revision,
read current state and reconcile before issuing a new command; do not discard submitted edits or
silently replace the request key of a retry.
