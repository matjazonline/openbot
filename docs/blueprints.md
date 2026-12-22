# Blueprints

A blueprint is a department's setup as one document: the department, the departments below it,
their agents, skills, desks, rooms, budgets, roles, workflow bindings and schedules, and the
workflows they manage. You export one to copy a setup into another department or company, keep it
next to your own notes, or hand it to the Agent Builder; you import one to preview exactly what it
would change and then apply it.

Two things people get wrong:

- **An export is the setup, not a backup.** Conversations, threads, runs, memory and knowledge
  documents are not in it, and neither are credentials or connection definitions. Restoring a
  department from a blueprint gives you its configuration, never its history.
- **Applying someone else's document gives its agents the prompts and tool grants written in it.**
  A prompt is an instruction to an agent and a tool grant is what that agent may do. Read the
  preview before you apply, as you would read code before running it.

## Where to find it

On a department's page, the people who manage the department (its lead, the company's owner and
admins, and a goal's deciding sponsor) see a **Blueprint** card. Anyone else, a plain member
included, sees no card, and its routes answer them as they answer someone outside the company.
The card has three panels:

- **Export** shows the document as YAML with **Copy** and **Download YAML**, and above it what a
  setup recreated from the document will lack (the `omitted` list, in plain words).
- **Import** takes a pasted document or an uploaded file, YAML or JSON (a document whose first
  character is `{` is read as JSON), up to 256 KiB, and shows its preview. It also offers the
  shipped samples (see [Samples](#samples)).
- **History** lists the last ten documents applied to the department (with it as the target; a
  document applied to a department above lists there): who applied each, when,
  whether they applied their own document or approved one an agent proposed, and how many
  operations of each kind it ran.

## The format

A document is YAML or JSON with the same fields. The top level is:

```yaml
format_version: 1
unit:
  slug: support
  name: Support
  agents:
    - slug: triage
      name: Triage
      prompt: Sort incoming requests and route them to the right desk.
      model: default
      tools:
        - builtin: message.send
  desk:
    name: Support desk
    access: members
omitted: []
```

**Stated and unstated.** A field marked **Required** in the reference below must be stated
(identifying fields such as a slug, and the parts of an object that mean nothing without each
other, such as a budget's period and cap). Every other field is optional, and an unstated field
means "leave it as it is". A stated
value is the value the department ends up with. Explicit `null` is refused everywhere, and so are
YAML's other null forms (an empty value, `~`) and explicit YAML tags; a value is cleared with a
value instead: `""` for optional text and for a single role holder, `escalation: inherit`,
`target_date: none`, an agent's `model: default`. YAML aliases and anchors are refused, so a
document is exactly the text you read.

**Lists.** A stated set (`members`, a role's holders, `budgets`, `aliases`, `allowlist`, a skill's
`required_tools`, a room's `roster`) replaces the live set: someone left out is removed. An
ordered list (an agent's `tools` and `skills`) replaces the live list and its order. The lists of
things a department holds (`units`, `agents`, `skills`, `desks`, `rooms`, `procedures`) configure
the entries they name and leave the others as they are; nothing is deleted by being left out. A
desk's `bindings` and a binding's `schedules` work the same way: an entry configures the binding
or schedule it names, and a live one the list does not name is left as it is. To replace a
responder, state the old one with `active: false` and the new one beside it.

**Names.** People and agents are named by their address in the company (their slug, as in
`triage@…`), departments, desks, rooms and skills by their slug. A document never carries ids,
except a carried workflow's `id` (see `procedures`).

**Removal.** A document cannot delete. `archived: true` archives a department and everything below
it, `archived: false` restores it; a member or role holder is removed by leaving them out of a
stated set; a binding or schedule is switched off with `active: false` or `enabled: false`.

**Agents have one home.** An agent is a member of exactly one department, so a document writes it
once, under its home, and an export never names it in another department's `members`. Listing it
under another department, or naming it in that department's `members`, moves it there; the plan
then removes it from its old home without a removal step. Placing one agent in two departments, or
leaving a live agent out of a stated `members` set without placing it elsewhere, is refused with
`blueprint.conflict`: an agent leaves its home only by moving. Moving an agent or giving it a role
also takes managing the agent (its home's manager), which the preview marks; an agent run without a
desk works in its home, not in a department it leads elsewhere.

### Field reference

Each table lists every field the parser accepts for that object, and nothing else; a test compares
the two both ways.

#### Document <!-- blueprint-fields: document -->

| Field | Value |
| --- | --- |
| `format_version` | **Required.** `1`, the only version this build reads and writes. |
| `unit` | **Required.** The department the document describes (below). |
| `omitted` | What the exported setup holds that the document does not carry (see [What is left out](#what-is-left-out)). Informational: plan and apply ignore it, and it is not part of the digest. |

#### Department (`unit`, and each entry of `units`) <!-- blueprint-fields: unit -->

| Field | Value |
| --- | --- |
| `slug` | The department's slug. **Required.** The document's own `unit` is the department you apply it to, a direct child of it, or a new child of it. |
| `name` | Text. |
| `description` | Text; `""` clears it. |
| `kind` | `standing` or `goal`. |
| `target_date` | A goal's date, `YYYY-MM-DD`, or `none`. |
| `charter` | Text; `""` clears it. |
| `archived` | `true` archives the department and everything under it; `false` restores it. |
| `escalation` | `inherit`, or `{notify, hops}` (below). |
| `budgets` | A set of `{period, cap_micros}` (below), one per period. |
| `requests` | A set of `{from, max_level}` (below), one per asking department: which other departments' agents may ask this one, and up to which level. |
| `roles` | `{lead, reviewers, sponsors}` (below). |
| `members` | A set of addresses. |
| `skills` | Skills the department owns (below). |
| `agents` | Agents whose home is the department (below). |
| `desk` | The department's own desk (below), whose `slug` may be left out. Not stated on the root. |
| `desks` | The department's other desks, each with its `slug`. |
| `rooms` | Rooms (below). |
| `procedures` | Workflows the department manages, carried as source (below). |
| `http_operations` | Generated OpenAPI/GraphQL HTTP operations owned by the department (below). Carries connection slot slug, pinned origin, and compiled schemas — never secrets or vault grants. |
| `units` | The departments directly below it, each in this same shape. |

#### Escalation <!-- blueprint-fields: escalation -->

| Field | Value |
| --- | --- |
| `notify` | **Required.** The role escalations go to: `lead`, `reviewer`, `sponsor`, `owner` or `admin`. |
| `hops` | **Required.** `1` or `2`: how many departments up an escalation may climb. |

#### Budget <!-- blueprint-fields: budget -->

| Field | Value |
| --- | --- |
| `period` | **Required.** `day`, `month`, or `total` (a goal's lifetime cap). |
| `cap_micros` | **Required.** The cap in millionths of a US dollar (`5000000` is $5). |

#### Request rule <!-- blueprint-fields: request -->

A department's request rules say which other departments' agents may call its desks, write to its
agents and to its members-only desks, and the highest level of content such a request may carry
(see [Departments](departments.md)). A stated `requests` set replaces the department's rules:
a rule it leaves out is removed, as with `budgets`.

| Field | Value |
| --- | --- |
| `from` | **Required.** The slug of the department that may ask: any department of the company, or one the same document creates. Not the department itself. A rule also covers every department below `from`. |
| `max_level` | **Required.** `0` to `9`. Applying it needs management of the department being asked, and a level at most your own (the owner may set any). |

#### Roles <!-- blueprint-fields: roles -->

| Field | Value |
| --- | --- |
| `lead` | One address, or `""` for none. |
| `reviewers` | A set of addresses. |
| `sponsors` | A goal's sponsors, `{decider, informed}` (below). |

#### Sponsors <!-- blueprint-fields: sponsors -->

| Field | Value |
| --- | --- |
| `decider` | The sponsor who decides: a person's address, or `""` for none. |
| `informed` | A set of addresses told about decisions, who do not decide. |

#### Agent <!-- blueprint-fields: agent -->

| Field | Value |
| --- | --- |
| `slug` | The agent's address in the company. **Required.** An agent the document creates lives in the department that lists it; an existing agent listed under another department than its home moves there. |
| `name` | Text. |
| `description` | Text. |
| `prompt` | The agent's system prompt. |
| `model` | `default` (the department's default model, as the editor's "default" pins it) or `{provider, model}` (below). |
| `tools` | The agent's tool grants, in order (below). |
| `skills` | Skill slugs, in order. |
| `open_to_public` | `true` lets anyone reach the agent. |
| `native_permissions` | A local agent's permissions: `full`, `auto` or `accept_edits`. |

An agent change is saved and published as a new revision, as the agent editor saves one (see
[Configure and publish a reusable agent](agent-authoring.md)).

#### Pinned model <!-- blueprint-fields: model -->

| Field | Value |
| --- | --- |
| `provider` | **Required.** A model provider the company has a ready connection for. |
| `model` | **Required.** The provider's model name. |

#### Tool grant <!-- blueprint-fields: tool -->

Each grant states exactly one of `builtin`, `mcp`, `http` and `existing`.

| Field | Value |
| --- | --- |
| `builtin` | A built-in tool by the name the agent sees, such as `message.send`. |
| `mcp` | An MCP operation, `{connection, operation}` (below), at the connection's currently reviewed version. |
| `http` | An HTTP operation, `{connection, operation}` (below), on a company HTTP connection named by slug. |
| `existing` | The alias of a binding the agent already has, kept as it is at this position. It is how a document keeps a workflow tool, which v1 cannot state; plan refuses an alias the agent does not have. |
| `alias` | The name the agent knows a `builtin`, `mcp` or `http` grant by. Not stated with `existing`. |

A document cannot grant the Agent Builder's provisioning tools to an agent: the preview refuses a
new grant with `blueprint.provisioning_grant`, and so does apply. An agent that already holds them
keeps them (see [The Agent Builder](#the-agent-builder)).

#### MCP operation <!-- blueprint-fields: mcp -->

| Field | Value |
| --- | --- |
| `connection` | **Required.** The slug of an MCP connection, which must exist where the document is applied. |
| `operation` | **Required.** The operation's name. |

#### HTTP operation <!-- blueprint-fields: http -->

| Field | Value |
| --- | --- |
| `connection` | **Required.** The slug of an HTTP connection, which must exist where the document is applied. |
| `operation` | **Required.** The registered operation's name. |

#### Skill <!-- blueprint-fields: skill -->

| Field | Value |
| --- | --- |
| `slug` | The skill's slug. **Required.** |
| `name` | Text. |
| `description` | Text. |
| `instructions` | The skill's instructions (its `SKILL.md` body), kept byte for byte. |
| `required_tools` | A set of workflow tool names an agent must hold to use the skill. |

A skill's attached files are not carried.

#### Desk <!-- blueprint-fields: desk -->

| Field | Value |
| --- | --- |
| `slug` | The desk's address. Required in `desks`; optional on the department's own `desk`. |
| `aliases` | A set of extra addresses the desk answers on. |
| `name` | Text. |
| `description` | Text. |
| `access` | `members` (company members and the allowlist) or `public` (anyone may write in). |
| `allowlist` | A set of outside email addresses allowed to write in. |
| `enabled` | `false` disables the desk. |
| `third_parties` | `true` lets a trusted sender pull CC'd outsiders onto the desk's threads. |
| `bindings` | The workflows bound to the desk (below). |

#### Room <!-- blueprint-fields: room -->

A room is for members only and admits no outsiders; its roster is its access.

| Field | Value |
| --- | --- |
| `slug` | The room's address. **Required.** |
| `aliases` | A set of extra addresses. |
| `name` | Text. |
| `description` | Text. |
| `enabled` | `false` disables the room. |
| `roster` | A set of the people and agents in the room. |

#### Binding <!-- blueprint-fields: binding -->

Each binding states exactly one of `responder`, `template` and `procedure`.

| Field | Value |
| --- | --- |
| `responder` | An agent answering the desk (below). |
| `template` | A shipped workflow template (below). |
| `procedure` | A workflow of the company, by id (below). |
| `active` | `false` switches the binding off. Unstated on a new binding, it is active. |
| `run_as` | The address of the person the binding's runs act as. Unstated on a new binding, the person who applies the document. Naming another person needs the company owner, or that person themselves. |
| `schedules` | The binding's schedules (below). |
| `resources` | Runtime resource slot assignments, keyed by slot name: each value names an HTTP or MCP connection by slug (`{http}` or `{mcp}`, below). Absent leaves existing resources unchanged on update and empty on create. |
| `webhooks` | Signed inbound webhook triggers on the binding (below). Never carries signing secrets or endpoint keys; newly imported webhooks start `paused`. |
| `watchers` | Diff-gated change-watchers on the binding (below). |

A binding's opaque resources (non-HTTP/MCP kinds or deleted connections) and its escalation are not
carried: export lists them in `omitted` (`binding_resources`, `binding_escalation`).

#### Binding resource <!-- blueprint-fields: binding_resource -->

Each slot entry states exactly one of `http` and `mcp`.

| Field | Value |
| --- | --- |
| `http` | The slug of an HTTP connection reachable from the desk's department. |
| `mcp` | The slug of an MCP connection reachable from the desk's department. |

#### Responder <!-- blueprint-fields: responder -->

| Field | Value |
| --- | --- |
| `agent` | **Required.** The answering agent's address. |
| `reply` | **Required.** `autonomous` (the agent replies) or `reviewed` (a person approves each reply). |
| `steps` | Custom steps, as the desk's responder editor adds them; at most 2 KiB. Unstated means none. |

#### Template binding <!-- blueprint-fields: template -->

| Field | Value |
| --- | --- |
| `name` | **Required.** The template's catalogue id, such as `goal-plan-approve-dispatch`. |
| `parameters` | The template's parameters, as an object. |
| `trigger` | Which messages start a run: `direct`, `any`, `mentioned` or `mentioned_or_reply`. |

Template bindings name shipped catalogue templates only, never company templates (a company
template id is specific to one company and is not portable in a blueprint). Likewise, the Agent
Builder's `templates` list stays shipped-only.

A template whose workflow needs role holders (a lead, a deciding sponsor) is refused
`blueprint.role_unfilled` until the department chain has them, even for an inactive binding.

#### Procedure binding <!-- blueprint-fields: procedure_binding -->

| Field | Value |
| --- | --- |
| `id` | **Required.** The workflow's id; it is bound at its current published version. |
| `parameters` | The workflow's parameters, as an object. |
| `trigger` | As for a template binding. |

A workflow copied from a company template is carried in `procedures` and bound as a procedure,
never as a template binding.

#### Schedule <!-- blueprint-fields: schedule -->

Each schedule states exactly one of `every` and `at`.

| Field | Value |
| --- | --- |
| `name` | The schedule's name on the binding. **Required.** |
| `every` | Seconds between runs, from 60 to about ten years. |
| `at` | A one-off: the instant it runs, RFC 3339. |
| `timezone` | An IANA time zone, such as `Europe/Ljubljana`. **Required.** |
| `enabled` | `false` pauses it. Unstated on a new schedule, it is enabled. |

#### Webhook trigger (`webhooks`) <!-- blueprint-fields: webhook_trigger -->

Webhook triggers carry portable routing/filter configuration only; encrypted signing secrets and endpoint keys are never exported or imported. Newly imported webhook triggers always start `paused` until an operator mints a signing secret and activates them.

| Field | Value |
| --- | --- |
| `slug` | **Required.** Company-unique trigger slug (`a-z`, `0-9`, `-`, `_`, 1–64 bytes). |
| `verifier` | **Required.** Signature verifier: `standard_webhooks_v1`, `stripe_v1`, `github_sha256`, `linear_sha256`, or `generic_hmac_sha256`. |
| `verifier_config` | Optional verifier-specific JSON object (at most 4 KiB). |
| `filter_rules` | Optional deterministic JSON filter predicates array (at most 16 KiB). |
| `input_mapping` | Optional workflow input projection object (at most 16 KiB). |
| `idempotency_key_path` | Optional header or JSON path override for delivery deduplication (1–256 bytes). |
| `max_payload_bytes` | Optional payload cap in bytes (`1024..=1048576`, default `262144`). |
| `max_runs_per_minute` | Optional per-trigger burst cap (`1..=600`, default `60`). |
| `retention_days` | Optional receipt/dedup retention window in days (`1..=365`, default `30`). |
| `max_dedup_rows` | Optional bounded dedup table cap (`100..=100000`, default `10000`). |

Preview refuses a webhook the worker could not run, naming the field's path: a `verifier_config`
its verifier rejects, a filter rule or `input_mapping` path that does not parse, or a value out of
range. `/ui/triggers` applies the same rules.

#### Change-watcher (`watchers`) <!-- blueprint-fields: change_watcher -->

| Field | Value |
| --- | --- |
| `slug` | **Required.** Company-unique watcher slug (`a-z`, `0-9`, `-`, `_`, 1–64 bytes). |
| `source_kind` | **Required.** Approved source: `http_operation`, `mcp_tool`, or `connected_app_event`. |
| `connection_slug` | **Required.** Portable company HTTP/MCP/app connection slug (`1..=128` bytes). |
| `operation_name` | **Required.** Read-only operation, tool, or event name (`1..=256` bytes). |
| `query_template` | Optional dynamic query template JSON object (at most 16 KiB). |
| `timezone` | **Required.** IANA time zone for rolling date templates (e.g. `UTC`). |
| `check_interval_seconds` | **Required.** Polling interval in seconds (`300..=86400`). |
| `diff_mode` | **Required.** Deterministic diff mode: `whole_snapshot_hash` or `item_collection`. |
| `diff_config` | Optional diff configuration JSON object (`ignore_paths`, `items_path`, `item_id_path`, `fingerprint_paths`, at most 16 KiB). |
| `seed_without_firing` | Optional baseline seed flag on first poll (default `true`). |
| `emit_on_no_change` | Optional heartbeat flag to admit even without changes (default `false`). |
| `max_runs_per_poll` | Optional per-poll admitted run cap (`1..=100`, default `10`). |
| `max_runs_per_minute` | Optional per-watcher burst cap (`1..=600`, default `30`). |
| `retention_days` | Optional poll/item retention window in days (`1..=365`, default `30`). |
| `max_seen_items` | Optional bounded seen-item memory cap (`500..=100000`, default `10000`; never below one poll's 500-item page). |
| `enabled` | Optional active flag (`false` pauses; default `true` on create). |

Preview refuses a watcher the worker could not run, naming the field's path: a `query_template`
with an unknown placeholder, a `diff_config` the worker refuses (such as `track_removals` with
cursor pagination), or a value out of range. `/ui/triggers` applies the same rules.

A watcher the apply starts (created enabled, enabled, or redefined while enabled) must poll an
enabled, read-only operation that needs no approval and that its desk reaches. The apply checks
this after its last step, so an operation the same document creates in `http_operations` counts.
The preview says so on the step, and if the check fails the apply is refused and nothing is kept.
Import a watcher with `enabled: false` while its operation is not ready.

#### Carried workflow (`procedures`) <!-- blueprint-fields: procedure -->

| Field | Value |
| --- | --- |
| `id` | **Required.** The workflow's id. |
| `title` | **Required.** Text. |
| `description` | Text. |
| `source` | **Required.** The workflow's YAML source (see [the workflow language](workflow-language-v1.md)). |
| `operations` | Publish-time HTTP and MCP operation selections frozen into the published bundle (below). |

#### Carried workflow operation (`operations`) <!-- blueprint-fields: procedure_operation -->

Each entry states exactly one of `http` and `mcp`.

| Field | Value |
| --- | --- |
| `slot` | The workflow resource slot name; optional for `http`, required for `mcp`. |
| `http` | An HTTP operation, `{connection, operation}` (above), captured from a reachable company HTTP connection. |
| `mcp` | An MCP operation, `{connection, operation}` (above), captured from a reachable company MCP connection. |

#### Generated HTTP operation (`http_operations`) <!-- blueprint-fields: http_operation -->

Portable OpenAPI or GraphQL operation attached to an HTTP connection slot owned by the department.
Applying creates any missing HTTP connection slot unbound (with no secret or vault grant) and
upserts the compiled operation definitions cleanly across companies.

| Field | Value |
| --- | --- |
| `connection` | **Required.** The HTTP connection slot slug. |
| `origin` | **Required.** The pinned HTTPS origin (`scheme://host[:port]`) for the connection slot. |
| `operation_slug` | **Required.** Stable operation identifier on the connection. |
| `display_name` | **Required.** Human-readable label for the operation. |
| `description` | Optional text description. |
| `method` | **Required.** HTTP method policy (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, `OPTIONS`). |
| `path_template` | **Required.** Relative path template under the pinned origin. |
| `protocol` | **Required.** Compiled wire protocol metadata (`rest` or `graph_ql`). |
| `input_schema` | **Required.** Sanitized JSON Schema for operation arguments. |
| `output_schema` | **Required.** Sanitized JSON Schema for the response **body**. A call's result is `{status, headers, body}`, checked with `body` held to this schema; read fields as `output.body.<field>`. |
| `read_only` | **Required.** Whether the operation is read-only. |
| `requires_approval` | **Required.** Whether calls require human approval before execution. |

A carried workflow equal to its live publication (including its canonical `operations`) plans
nothing. A new or changed one is compiled when it is applied, publishing a new version; it may run
an agent the same document creates and capture registered HTTP and MCP operations listed in
`operations` by connection slug. It is compiled without the steps this deployment does not run
(memory steps where memory is not configured), and the child workflows it calls are pinned by
version id, which exists in one company only. Such a source is refused `blueprint.invalid` at
`unit.procedures[…].source` with the compiler's message: make it in the editor and bind it by id.
A workflow whose draft is newer than its publication is not exported (`procedure_draft`), and a
workflow whose captured operation connection was deleted or soft-deleted is omitted with
`procedure_operation`.

### What is left out

Export lists in `omitted` everything the department holds that the document does not carry, so a
setup recreated from it lacks exactly these. Each entry has a `kind`: <!-- blueprint-omissions -->

| Kind | What a recreated setup lacks |
| --- | --- |
| `archived_unit` | An archived department below, with everything under it. |
| `mcp_connection` | An MCP connection the department owns; one with that slug must exist where the document is applied. |
| `http_connection` | An HTTP connection the department owns, named by its slug and origin; one with that slug must exist where the document is applied. |
| `model_connection` | A model connection the department owns, and whether it sets the department's default model. |
| `knowledge_documents` | The department's knowledge documents (a count). |
| `skill_files` | A skill's attached files (a count). |
| `workflow_tool` | An agent's workflow tools, kept in the document as `existing` grants: they stay where they are and do not travel. |
| `unaddressed_member` | Members without an address in the company, whom a document cannot name. |
| `ambiguous_bindings` | A desk's bindings when one workflow is bound twice: none of that desk's bindings is written. |
| `binding` | A binding the format cannot state: a responder edited in the product, a responder whose agent has no address, or a binding pinned to an older version of its workflow. |
| `binding_resources` | A written binding's opaque resources (non-HTTP/MCP kinds or deleted connections). |
| `binding_escalation` | A written binding's escalation, when it is not the default. |
| `binding_run_as` | Who a written binding runs as, when they have no address. |
| `procedure_draft` | A workflow whose draft is newer than its publication, or that was never published. |
| `procedure_left_out` | A workflow that does not fit the document's bounds; its bindings still name it by id. |
| `procedure_operation` | A published workflow's captured HTTP or MCP operation whose connection was deleted or soft-deleted; the workflow is omitted while its bindings still name it by id. |
| `schedules` | The schedules of a binding that is not written. |
| `ambiguous_schedules` | A binding's schedules when two share a name. |
| `spent_schedule` | A one-off schedule that has already run. |
| `company_wide_schedule` | Schedules on the desk that run a company-wide binding. |

## Preview

Import shows the plan of the document against the department, computed in one read of the
company, and changes nothing. Its operations are grouped by the department each belongs to, in the
order apply runs them. A replaced long text (a prompt, a charter, a skill's instructions) is shown
as a line diff; every tool grant, captured procedure operation, binding resource slot, budget,
request rule, public or desk access change, archive and run-as identity is called out. An operation you could not perform yourself is marked, and applying the plan is
then refused at it. If the document cannot be applied, the preview lists every refusal with its
code and its path in the document (`units[0].agents[1].skills[0]`), and offers no Apply.

The preview also says what share of one apply the plan uses. One apply does at most 384 units of
work: a step that compiles or publishes (a new or changed agent, binding or carried workflow, or a
department created with a lead, whose own desk gets its workflow) costs 20, the
department's own desk, an archive or a restore costs 12 (an archive adds 3 for each department,
desk, room and placed agent or person below it), a created row set 3, and anything else 1. That
is about eight new agents with their desks and responders, or about 384 member changes. A larger
document is refused `blueprint.too_large`; apply it in parts, one department at a time.

## Apply

Apply runs the previewed plan: the page posts the document, the plan's digest and a fresh key.
Everything is applied in one transaction or nothing is. Each step is checked again against your
authority by the code that owns it, as if you made the change by hand.

- If the department changed after your preview, the plan's digest no longer matches and nothing is
  applied (`blueprint.stale`). The page shows the current plan and what changed; read it and apply
  again.
- If an operation's owner refuses it, nothing is applied (`blueprint.operation_refused`), and the
  page says which operation and why.
- An apply has a short time bound so it never holds up the rest of the company. If it runs past
  it, nothing is applied (`blueprint.too_large`); apply the document in smaller parts.
- The key makes a retried apply safe: the same key with the same document returns the first
  apply's result, and a key used for another document is refused (`blueprint.key_conflict`).

An applied document is recorded with who applied it, its digest and the operations it ran, and
shows in the History panel of the department it was applied to.

## Samples

Import offers shipped samples as starting points. They are documents like any other and go through
the same preview and apply.

- **Goals office**: a standing department with a goals planner agent and one example goal
  department with its own desk. A sample names no person, so after applying it fill these seats: a
  lead for the goals office; the example goal's deciding sponsor, a person; then bind the
  `goal-plan-approve-dispatch` template on the example goal's desk (it needs both seats filled).
  To let an agent propose changes there, copy the Agent Builder from the library into the goals
  office; you become its approver.

## The Agent Builder

The Agent Builder is a library agent that designs a setup with you and proposes it as a
blueprint. It holds six tools: `list_company_agents`, `create_agent` and `create_desk_for_agent`,
and the blueprint tools `read_unit_blueprint`, `plan_blueprint` and `apply_blueprint`.

- **Reach.** It works on its home department and the departments below it, and only where the
  person it works for manages the department. A Builder copy made without a department (copied
  from the library without one, or made at onboarding) lives at the root, so it works on every
  department its person manages; move it into a department to narrow it.
- **It proposes; a person approves.** `apply_blueprint` checks the proposal first (refusals, format
  errors, a digest that moved) and only then asks for approval. The proposal waits on a decision
  page for the Builder's approvers; any of them who is a current company member may approve. The
  decision page shows the plan computed for the person looking at it, with the same call-outs as
  the preview, and disables Approve when the plan is stale, refused, too large to show, or holds an
  operation that person could not perform. The apply runs as the approving person, so their own
  authority bounds it (`blueprint.approver_not_permitted` when they do not manage the department,
  `blueprint.no_approver` when no approving person is recorded).
- **Agent-authored procedures (company opt-in).** By default, the Agent Builder may bind existing
  procedures by id and configure responders or shipped templates, while any blueprint carrying
  `procedures` source is refused (`blueprint.procedure_source`). A company owner may turn on
  **Allow Agent Builder to author YAML procedures** (`companies.allow_agent_procedures`) in Company
  Settings. When enabled, `read_unit_blueprint` reports `available.capabilities.allow_agent_procedures: true`
  and includes a compact `available.workflow_grammar` reference (excluding `local_agent.run` and
  any deployment-refused step kinds). Agent-authored procedures are bounded to at most 4 created or
  updated procedures per apply (16 KiB source each), cannot use `local_agent.run` (directly or
  through transitive `workflow.call` children; humans can still compile `local_agent.run`), cannot
  select agents by unit role (`with.role`), cannot invoke the Builder itself (`blueprint.self_change`),
  any agent with a provisioning tool (`blueprint.provisioning_grant`), or any agent outside the run's
  unit subtree (`blueprint.outside_run_unit`), and cannot modify a procedure actively bound outside
  the target subtree (`blueprint.outside_target`).
- **Procedure review and paused bindings.** The blueprint decision page is the single human review
  gate for agent-authored procedures. For every carried procedure, it renders structured audit
  call-outs from the compiled graph (step kinds, HTTP and MCP operations with connection slug and
  access level `L#`, invoked agents, `channel.call` desk calls noting each runs as the called desk's
  own run-as, outbound `message.send`/`workflow.call` steps, and a warning when outbound writes lack
  a `decision.human` gate), the full YAML source expanded, and a line diff against the live
  published version on updates. Approve stays disabled if any carried procedure's source, diff, or
  audit cannot be shown in full. On an agent's plan, any new binding to a procedure the plan adds or
  changes starts paused when `active` is unstated; stating `active: true` on a new or paused binding
  to a procedure the plan adds or changes is refused (`blueprint.agent_activation`), and a desk
  manager turns the binding on after approval (or via a follow-up blueprint that leaves the
  procedure unchanged, which shows the procedure's audit call-outs next to the activation). An
  already-live binding to a procedure the plan updates remains active and is called out with the
  desk slug and version it leaves (`Live desk <slug> switches from version <n> to this change on
  approval`). Turning `allow_agent_procedures` back off leaves already-published procedures running
  while refusing new agent-authored procedure proposals.
- **Bounds.** A document the Builder sends is a JSON object under 64 KiB; a larger setup is
  proposed in parts. `read_unit_blueprint` answers within 63 KiB or returns `too_large` naming the
  child departments to read one at a time, and `plan_blueprint` returns long texts as their byte
  counts.
- **Approvers.** The person who copies the Builder from the library becomes its approver. Whoever
  manages the Builder's binding can change the list (the `approvers` parameter) in the binding's
  configuration. If anyone on the list is no longer a member of the company, the whole list is
  disabled and the Builder's proposals answer `provisioning.approval_unavailable` until the list
  is fixed; it can still read and plan. The approvers belong to the Builder's own direct address:
  a shared desk staffed by the Builder has none, so its proposals answer
  `provisioning.approval_unavailable` too.
- **Live only after a success receipt.** A rejection comes back to the Builder with the reviewer's
  feedback, and it proposes again. A design is live only when the Builder gets a success receipt
  naming what was created. An apply that ran past its time bound spends the approval; the Builder
  then proposes the setup in smaller parts, each needing its own approval.
- **Only a library copy approves.** A blueprint cannot grant the Builder's provisioning tools to an
  agent, and neither can `create_agent`: copying the Builder from the library is the only way to
  an agent that proposes changes. A department holding a Builder copy exports with the blueprint
  tools on that agent, so the document re-applies where that agent already has them but cannot
  create the agent elsewhere; remove the three blueprint tools from the document to make it
  portable.

## Sharing a document

A document carries prompts, tool grants, access settings and budgets, and no credentials. Before
you apply one you did not write:

- read every prompt in the preview's diffs: a prompt is an instruction your agent will follow;
- check the called-out tool grants, public access and allowlists, run-as identities and budgets;
- check `existing`, `mcp`, and `http` grants, procedure `operations`, and binding `resources` name
  connections and tools you expect;
- remember that people are named by address: an address that exists in your company refers to
  whoever holds it here.

## JSON API

All under `/api/companies/{company_id}/departments/{department_id}`, for the department's managers;
anyone else is answered `404`, as for someone outside the company.

| Method and path | Does |
| --- | --- |
| `GET /blueprint` | The department's document, JSON; YAML with `Accept: application/yaml`. |
| `POST /blueprint/plan` | The preview of the document in the body: JSON, or YAML with `Content-Type: application/yaml`. Returns `plan_digest` (absent when refused), `document_digest`, `operations` (each with `permitted`, `group` and `callouts`), `skipped`, `refusals`, `truncated`, `cost`, `max_cost` and `principals`. |
| `POST /blueprint/apply` | Applies `{document, encoding, plan_digest, key}` (`encoding` `json` or `yaml`). Returns `{application, operations, replayed}`. |

`GET /blueprint` on an archived department is refused `409` `blueprint.unit_archived`; restore it
to export it. Apply refusals: `409` `blueprint.stale` with the current `plan_digest`; `409` `blueprint.key_conflict`;
`422` `blueprint.refused` with `refusals`; `422` `blueprint.too_large` when the apply ran past its
time bound; `blueprint.operation_refused` with the `operation` and the owner's status and message.
A document the parser refuses is `400` with an `error` that starts with its code: `blueprint.invalid`, `blueprint.too_large`
(over 256 KiB, nested deeper than 48, or more than 32 departments, 64 agents, 64 skills, 64 desks
and rooms together, 64 carried workflows). Plan refusal codes are `blueprint.invalid`,
`blueprint.conflict`, `blueprint.outside_target`, `blueprint.move_unsupported`,
`blueprint.unknown_reference`, `blueprint.root_membership`, `blueprint.too_large`, `unit.archived`,
`blueprint.ambiguous_binding`, `blueprint.role_unfilled`, `blueprint.binding_resources`,
`blueprint.procedure_draft`, `blueprint.procedure_source` and `blueprint.provisioning_grant`; an
agent's proposal can also be refused `blueprint.outside_run_unit`, `blueprint.self_change`,
`blueprint.public_access` and `blueprint.agent_activation`.

## Deployment notes

An apply holds the company's row for well under two seconds: it stops at its own deadline and
cancels a statement it left running with `pg_cancel_backend` from a second connection. That cancel
needs a direct (or session-pooled) database connection and a database role allowed to signal its
own backends. Where it cannot be sent, the server logs `blueprint.hold_cancel_unavailable`; the
apply is still rolled back, but the row may be held until the statement ends. The CI step
"Blueprint hold budget" (`scripts/blueprint-hold-budget.sh`) runs the hold tests at production
limits and the per-kind cost budgets serially.
