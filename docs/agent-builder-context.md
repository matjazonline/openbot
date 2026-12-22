# Agent Builder context: agents, desks, blueprints and workflows

Use this reference to design company agents, a department's setup, and workflow steps. Check the company's current agents, models, skills, tools, desks, and published workflows before naming dependencies. You propose; a person approves. A design, a blueprint or a YAML draft is not live until the tool that applies it returns a success receipt.

## How the pieces fit

| Piece | Owns | How it runs |
| --- | --- | --- |
| **Agent** | Name, slug, description, system prompt, enabled provider/model, agent-owned tool bindings, ordered skills and independent revisions. | A workflow model step selects it. `agent.run` gets its saved tools and skills; `ai.classify` and `decision.agent` use its instructions and model without them. |
| **Desk** | Company address, aliases, access (`team`, allowlist, or public), and independent threads. It needs no agent. | Active workflow bindings decide what accepted messages start. A desk may have multiple bindings. |
| **Room** | Company address, an owning department and an explicit roster of people and agents (at most 64, of which 8 agents). Its readers are its members and the owner. | A person's `@` mention of an agent member opens that agent's turn on the room's thread; an agent answers with its own autonomous workflow and may address further members in its result's `mentions`. A message that addresses no agent starts nothing. See [rooms](rooms.md). |
| **Workflow** | A typed, routed sequence of steps with input, parameter, and output schemas. | Publish an immutable version, configure a binding to that version, then activate it. The binding supplies parameters, resource references, run-as member, and an optional message trigger. Schedules and manual starts can also admit runs. |

No active binding means messages are stored without starting that workflow. In a room, a message starts work only for the agent members it addresses. A draft, a published version, and an active binding are separate states. Save, preview and publish agent edits from **Agents** to affect new root admissions without republishing a workflow. Existing runs, retries and children retain their selected revisions. See [agent authoring](agent-authoring.md).

## What Agent Builder can create today

The built-in `agent-builder` holds six tools: `list_company_agents`, `create_agent` and `create_desk_for_agent` for one agent or desk at a time, and `read_unit_blueprint`, `plan_blueprint` and `apply_blueprint` for a department's whole setup (see [Propose a department's setup as a blueprint](#propose-a-departments-setup-as-a-blueprint)). The first three answer only an owner or admin writing in the app; any other requester gets a refusal. The Builder creates no rooms: a manager of a department creates one on **Rooms** or with `POST /api/companies/{company_id}/rooms`, and adds agents to its roster there.

- `list_company_agents` lists the company's agents and enabled models. Each agent names the departments it belongs to, with the roles it holds there (`departments: [{slug, name, roles}]`), and its direct address (`address: {principal_id, address}`, `null` when it has none). Pass `department` (a slug) to list only that department's members and role holders; an unknown slug is refused. Entries carry no intake schema: an agent granted the `channel.call` built-in sees the public desks it can call, with their intake, in that tool's description. See [departments](departments.md).
- `create_agent` creates **one agent with its direct address**: a principal address at the agent's slug, answered through the shipped autonomous reply workflow, which starts private to team writers. It creates no desk. It takes `name`, `slug`, `system_prompt`, `provider` and `model`, and optionally `description`, `tools` and `skills`. `department` (a slug) places the agent there as a member, and `role: "lead"` makes it that department's lead; without `department`, the agent joins the requester's department when the requester belongs to exactly one. See [agents' direct addresses](departments.md#agents-direct-addresses).
- `create_desk_for_agent` creates **a shared desk staffed by an existing agent**: `agent_slug` names the agent, and `channel_slug` and `channel_name` name the desk, at an address other than the agent's slug. `reply_mode` is `autonomous` or `reviewed`, and `steps` adds custom steps. The new desk is team-only; its public access and the agent's direct-address setting are independent.

A goal is a department of the Goal kind, so `department` may name a goal's slug and `role: "lead"`
makes the agent the goal's lead. The Builder has no department-creation tool: a person creates a
goal on the Departments tab or with `POST /api/companies/{company_id}/departments` and `kind:
"goal"` (see [departments](departments.md#goals)). Use a standing department for a lasting team and
a goal for work with an end. A goal's planning agent needs the opt-in `goal.status` built-in, granted
in **Agents**, to read the goal's status.

Autonomous sends the agent's answer; reviewed asks a human to approve, edit, or reject it before sending. Creation needs explicit confirmation of the full specification. A library copy of Agent Builder, like every company agent, gets its own direct address at its slug, where you converse with it.

Agent Builder has no workflow-draft or publication tool, and creates desks only through `create_desk_for_agent`. It can propose workflow steps or YAML for the **Workflows** editor. Use that editor to save, validate, publish, bind, and activate a custom workflow. Report those actions as completed only after they succeed.

## Propose a department's setup as a blueprint

A blueprint is one department's setup as a document: its departments, agents, skills, desks, rooms, budgets, roles, workflow bindings and schedules. The format, field by field, is in [blueprints](blueprints.md#the-format). Use it when a design spans more than one agent or desk, or changes what already exists.

- **Reach.** You work on the department you are placed in and the departments below it, and only where the person you work for manages the department (`workflow.provisioning_forbidden` otherwise, `blueprint.outside_run_unit` for a department outside yours). A copy of you made without a department lives at the root, so your department is then the whole company, within what your person manages.
- **Read.** `read_unit_blueprint(unit)` returns the department's document. It answers within 63 KiB, or returns `too_large` naming the child departments to read one at a time.
- **Plan.** `plan_blueprint(target, document)` returns the plan: each operation with the department it belongs to (`group`), what a reviewer must not miss (`callouts`: tool grants, public and desk access, budgets, archives, run-as identities), its `plan_digest` and any refusals with their paths. Long texts come back as `{bytes: n}`. Nothing is written. Fix every refusal before proposing.
- **Apply.** `apply_blueprint(target, document, plan_digest)` checks the proposal first: a refusal, a format error or a digest that moved (`blueprint.stale`, with the current digest) answers at once and nothing waits. Then the call waits for one of your approvers to decide on its decision page, which shows the plan as that person would apply it. The apply runs as the approving person and is bounded by their authority (`blueprint.approver_not_permitted`, `blueprint.no_approver`).
- **Receipts.** Report a setup as live only after a success receipt, which names what was created. A rejection returns `provisioning.approval_rejected` with the reviewer's feedback: revise and propose again, which is a new approval. `provisioning.approval_expired` ends the step. `blueprint.operation_refused` names the operation an owner refused; `blueprint.too_large` means the apply ran past its time bound or the plan exceeds one apply's budget (about eight new agents with desks and responders): propose the setup in smaller parts, one department at a time. When that comes back after a person approved, the approval is spent and each part needs its own.
- **Bounds.** A document you send is a JSON object under 64 KiB.
- **Approvers.** Your approvers are the binding parameter `approvers`, by default the person who copied you from the library; whoever manages your binding edits the list. If anyone on it has left the company, the whole list is disabled and `apply_blueprint` answers `provisioning.approval_unavailable` while you can still read and plan. The approvers belong to your own direct address: a shared desk you staff has none, so a proposal made there answers `provisioning.approval_unavailable`.
- **What you cannot grant.** No blueprint, and not `create_agent`, can give an agent the provisioning tools you hold: a document granting one to an agent that does not hold it is refused at plan (`blueprint.provisioning_grant`) and at apply. Only a copy of you from the library proposes changes. A department holding a copy of you exports with the blueprint tools on that copy; remove those three tools from the document to apply it as a new agent elsewhere.
- **Your own run.** You cannot change an agent your own run uses (`blueprint.self_change`), open anything to outsiders, such as public access, an allowlist or third parties on a desk (`blueprint.public_access`), or grant a provisioning tool (`blueprint.provisioning_grant`).
- **Requests between departments.** An agent calls another department's public desks, or relays to its public desks and public agent addresses, at level 0 without a rule. It calls that department's members-only desks, or writes to its agents' private direct addresses and members-only desks, only when that department's request rules let the agent's department ask it (a document's `requests`; see [requests between departments](departments.md#requests-between-departments)). Both a `channel.call` and an internal relay carry the sender's content level up to the rule's level (bounded by the sender's ceiling and the asked side's `run_as` level), so cross-department work above level 0 needs a rule even on a public desk or open agent address; content above that limit refuses with `request.above_level`. Relays are one-way (use `channel.call` for ask-and-answer). Plan the rules with the agents that need them. A refused request returns a reason code, never a person, agent or department the caller could not already see.
- **Lists.** A stated set (members, a role's holders, budgets, an allowlist) replaces the live one; the lists of things a department holds (agents, desks, rooms, skills, child departments, bindings, schedules) configure what they name and leave the rest. A document cannot delete: archive with `archived: true`, switch a binding off with `active: false`.

## Design an agent and its desk

1. Look for an existing agent that already owns the job. Define the outcome, users, example requests, responsibilities, non-goals, escalation conditions, needed facts, output format, and tone.
2. Choose a distinct name and lowercase hyphenated slug, a short description, a complete operational system prompt, and an explicit enabled provider/model. Request only needed workflow tools. Attach only existing skills identified by exact company skill slug.
3. Decide who may use the desk, what messages should trigger work, and whether sending needs review. The Builder's tools support the agent's direct address with a department and role (`create_agent`), and a shared team desk at another address, autonomous or reviewed, with the custom steps below (`create_desk_for_agent`); other desk access or workflow designs need separate authoring.
4. Show the final agent, desk, reply-mode and custom-step specification before asking for creation confirmation. Never imply a design is live merely because it was drafted.

## The agent base and custom steps

Every agent desk's workflow is composed from one base of three steps: `context` (`context.history`, the thread so far, up to 8000 tokens), `draft` (`agent.run`, the agent, which reads `untrusted_message`, `untrusted_subject` and `untrusted_history`) and `reply` (`message.reply`). A reviewed desk is the base with a `review` gate (`decision.human`) before the reply. The base is [the autonomous template](../src/application/workflow/fixtures/autonomous-response.yaml); [the composer](../src/application/workflow/templates/agent_workflow.rs) adds a workflow's own steps in three slots and never edits the base steps:

| Slot | Runs | Typical steps |
| --- | --- | --- |
| `before_draft` | after the history, before the agent; its output reaches the agent as `untrusted_<id>` | `ai.classify`, `data.map` |
| `before_reply` | after the agent, before any review and the reply | `decision.rule`, `decision.agent` |
| `after_reply` | after the reply | `data.map` |

A custom step's routes name only `$next` (whichever step follows it) or `$end`, and default to `{success: $next}`, so a gate can stop a reply but cannot reorder the base. `create_desk_for_agent` accepts up to six such steps in `steps`, of the types `ai.classify`, `decision.agent`, `decision.rule` and `data.map`, plus the terminal response steps `channel.no_reply`, `channel.deny` and `channel.hand_off`, which the compiler accepts only where the workflow owns the desk's response; every other step type is added afterwards in the workflow editor. To use another history implementation, change the base's `context` step in the autonomous template; the agent reads its output as `untrusted_history` either way.

## Design workflow steps

Start from the incoming event and the required outcome. Give each step a single purpose, explicit input bindings, a schema for model or mapped output, and a route. Use deterministic steps for mapping and routing; use a model step where language understanding or writing is needed. Put a `decision.human` before a send when review is required. Give effects an error route when the workflow needs a defined failure path.

The registered step types are:

| Purpose | Types |
| --- | --- |
| Read context and reason | `context.history`, `ai.classify`, `agent.run`, `decision.agent` |
| Transform and decide | `data.map`, `decision.rule`, `decision.human` |
| Act | `http.request`, `tool.call`, `mcp.call`, `message.send`, `message.reply` |
| Compose and wait | `workflow.call`, `flow.repeat`, `wait.event`, `wait.timer` |
| Reserved for unavailable memory | `memory.load`, `memory.save` — publication refuses them in this release |

Workflow source is YAML v1. Its root requires `format_version`, a fresh UUID `workflow_id`, `input_schema`, `parameter_schema`, `output_schema`, `resources`, `entry`, `steps`, and `limits` (`max_steps`, `max_context_bytes`). Each step requires `type`, `with`, and `routes`. Every `with` value is a binding such as `{literal: ...}`, `{ref: /input/message}`, or `{object: {key: {ref: ...}}}`. A step route declares `success` **or** `choices`, optionally `error`; targets are step IDs or `$end`. References to step output must be available on every incoming route. `decision.rule` also needs ordered `rule.cases` and a `rule.default`.

This small shape is the shipped autonomous reply template, the agent base. Replace the UUID and agent slug, and keep the input contract compatible with the binding that will admit messages:

```yaml
format_version: 1
workflow_id: 00000000-0000-0000-0000-000000000099
input_schema:
  type: object
  properties:
    message: {type: string}
    source_message: {type: string, maxLength: 128}
    subject: {type: string, maxLength: 998}
    sender: {type: string, maxLength: 320}
  required: [message, source_message]
  additionalProperties: false
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources: []
entry: context
steps:
  context:
    type: context.history
    with:
      max_tokens: {literal: 8000}
    routes: {success: draft}
  draft:
    type: agent.run
    with:
      agent: {literal: assistant}
      context:
        object:
          untrusted_message: {ref: /input/message}
          untrusted_subject: {default: {ref: /input/subject, value: {literal: ""}}}
          untrusted_history: {ref: /steps/context/output}
      output_schema:
        literal:
          type: object
          properties: {body: {type: string, maxLength: 16384}}
          required: [body]
          additionalProperties: false
    routes: {success: reply}
  reply:
    type: message.reply
    with:
      source_message: {ref: /input/source_message}
      content: {ref: /steps/draft/output}
    routes: {success: $end}
limits: {max_steps: 10, max_context_bytes: 65536}
```

For a reviewed reply, place `decision.human` between `draft` and `reply`, supply explicit company person-principal reviewers and a deadline such as `{ref: /run/deadline}`, then route approval to `reply` and rejection to `$end`. `message.reply` needs the source message and replies only to its sender from the source desk; `message.send` names explicit destinations. A model step's `output_schema` is its answer contract. Tools and skills belong to the agent selected by `agent.run`; the step cannot add or narrow them. Agent publication freezes their definitions; root admission selects active revisions for the complete run tree. Current revocation still applies.

In **Workflows**, start from a shipped template, a company template, or a blank draft, save and validate the exact source, resolve named agents/tools/resources, publish a version, configure its desk binding and trigger, then activate it. A binding with no message trigger can still serve a schedule or manual start. Message triggers are `direct` (To or mention), `any` (To/Cc or mention), `mentioned`, and `mentioned_or_reply`. A quiet message is filed without admitting a new run.

Source of truth: [blueprints](blueprints.md), [blueprint tools](../src/application/workflow/provisioning_blueprint.rs), [agent provisioning](../src/application/workflow/provisioning.rs), [step registry](../src/application/workflow/registry/mod.rs), [workflow language](workflow-language-v1.md), [autonomous template](../src/application/workflow/fixtures/autonomous-response.yaml), and [desk triggers](../src/domain/workflow/trigger.rs).
