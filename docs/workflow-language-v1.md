# Workflow language v1 compiler contract

This document is the contract for workflow source: the YAML shape, the binding language and the
30 step types in `registry::TYPES`. Published workflows run in production;
[workflow operations](workflow-operations.md) covers runs, retries and recovery, and
[release verification](workflow-verification.md) maps each runtime behaviour to its tests.
`application::workflow::registry::compile` uses the built-in catalogue and explicit
caller-supplied tool/pinned-child and dependency facts. The lower-level
`compiler::compile` remains available for explicit descriptor callers and tests. A structurally `ValidatedWorkflow` is not a compiled or
publishable workflow.

The YAML document has exactly these required fields: `format_version: 1`,
`workflow_id` (UUID), `input_schema`, `parameter_schema`, `output_schema`,
`resources` (array), `entry` (step ID), `steps` (map), and `limits` with positive
`max_steps` and `max_context_bytes`. A schema may be `true` to accept any JSON
value. The version ID comes from compilation/publication context and is not a
field in the source. Each step requires `type`, `with`, and `routes`. Its `routes`
mapping declares exactly one of `success: <target>` or `choices: {<choice>:
<target>}`, plus optional `error: <target>`. Targets are checked step IDs or
`$end`; YAML order never supplies a transition. An error route is for the runtime
to select after safe retries have been exhausted. The compiler does not decide
retry eligibility.

Each `with` value is a one-operator binding mapping. Operators are:

| Form | Meaning |
| --- | --- |
| `{literal: VALUE}` | Preserve a JSON value, including `null` and operator-shaped objects |
| `{ref: /input/name}` | Read a checked JSON pointer from `input`, `params`, `steps.<id>.output`, or safe `run` metadata |
| `{object: {key: BINDING}}`, `{array: [BINDING]}` | Build JSON objects and arrays |
| `{concat: [BINDING]}` | Concatenate strings only |
| `{default: {ref: POINTER, value: BINDING}}` | Evaluate fallback only for a missing reference |
| `{eq: [A, B]}`, `{ne: [A, B]}`, `{lt: [A, B]}`, `{le: [A, B]}`, `{gt: [A, B]}`, `{ge: [A, B]}` | Compare two typed values |
| `{in: [VALUE, ARRAY]}` | Test typed membership in an array |
| `{exists: POINTER}` | Test presence, including present `null` |
| `{and: [BINDING]}`, `{or: [BINDING]}`, `{not: BINDING}` | Compose booleans with ordered short circuiting |

Equality compares JSON recursively; JSON numbers compare by exact decimal value,
so `1` equals `1.0`, without an integer-to-float conversion. Ordering accepts
two numbers or two strings. Other operand pairs fail. `default` and `exists`
catch missing values only; invalid pointers, scalar traversal, type errors and
budget failures remain errors. The compiler preflights all binding branches even
if evaluation later short circuits.

`run.id` is a string and `run.parent_id` is always present as a string or `null`.
`run.deadline` is the run's own deadline, fixed at admission and inherited by child runs, as a
UTC RFC3339 string with microsecond precision (`2030-01-01T00:00:00.000000Z`); bind it where a
step needs a deadline that moves with each run, such as a `decision.human` that should expire
with its run.
Before a step starts, the caller must use `prepare_step_inputs` and durably save
its owned snapshot; retries must reuse that saved value. The helper performs no
I/O. Call `validate_step_output` before committing the named step's own output.
Workflow input, parameters, and final output have separate runtime validators.
Static reference checks require a prior step output on every incoming path;
error routes carry no output from the failing step. Optional schema paths require
an explicit `default`. Clearly impossible paths and known scalar traversal fail
even with a default. Runtime schema validation remains authoritative.

A descriptor with an ordered rule requires `rule: {cases: [{when: BINDING,
choice: NAME}], default: NAME}`. Cases are evaluated in sequence and the first
true predicate wins. Every selected and default choice must be declared in
`routes.choices`. A child-control descriptor requires `child_workflow_id` and
`child_version_id`. A repeat descriptor also requires positive
`max_iterations` at most 10,000. The caller supplies a bounded child dependency
graph; the compiler checks it for missing nodes, mismatches and recursion. Child
scheduling and iteration state belong to later phases.
Dependency facts are limited to 4,096 nodes and 8,192 edges. Only nodes reachable
from this workflow enter its compiled identity; the serialized descriptor and
reachable dependency facts have a combined 1 MiB limit.

The decoder limits source to 256 KiB, depth to 48, nodes to 8,192, scalar bytes
to 256 KiB and one document. It rejects duplicate keys, merges, anchors,
aliases and custom tags. Diagnostics include a stable code, semantic field path,
byte span and one-based line/column; runtime schema errors also include instance
and schema paths. Messages are bounded and never include source bodies.

The compiled artifact exposes read-only source, a deterministic JSON
representation, source map, validated graph and SHA-256 identity. The hash frames
the exact source bytes and the normalized descriptor/dependency facts under
`workflow-compiled-v1`; it is an integrity identity, not authorization or a
published dependency bundle. Publication later freezes dependencies and stores
source, compiled representation and hash atomically.


## Registered contracts and authoring help

`registry::TYPES` is the exact 30-name set. `registry::example(type_name)` returns
valid v1 source plus illustrative caller facts; `registry::authoring_help` compiles
a supplied example and returns its specialized input/output schemas, literal-only
fields, routes/control, constraints, notes and source. Required and optional input
fields come directly from the input schema. Examples use JSON (a YAML subset) so
literal wrappers and route spelling are unambiguous. The schema syntax below is
for **resolved values**; every `with` field still needs a binding wrapper.

| Type | Required `with` fields | Optional fields / result |
| --- | --- | --- |
| `context.history` | `max_tokens` | Result `{items: [{message_id, at, role, audience, entry_kind, author, subject, body, truncated}], token_count, omitted}`: the run's thread history frozen at admission, internal notes excluded |
| `memory.load` | `scope`, `query`, `limit` | Result `{items: [{id, source, content}]}`; handled only when `MEMORY_SERVICE_URL` is set, otherwise publication refuses the step |
| `memory.save` | `scope`, `facts` (nonempty strings) | Result `{saved_ids: [...]}`; handled only when `MEMORY_SERVICE_URL` is set, otherwise publication refuses the step |
| `learning.gather` | literal `max_signals` (1–25) | Claims the department's pending feedback signals at or below the run's read ceiling and loads the learnings, desks, steps and caps they concern; result `{state: ready \| empty \| busy, signals, learnings, desks, steps, caps, skipped_above_level}`. Runs only on a desk; one pass per department at a time. See [feedback learning](learning.md) |
| `learning.apply` | `changes`, `handled` | Optional `folds` and literal `approval_step`. Without `approval_step`, applies only what the layer's mode, the outsider rule, the `run_as` person's management and the caps allow, returning the rest as `needs_review` / `needs_review_folds`; result `{applied, needs_review, refused, ...}` |
| `jev.evaluate` | literal `connection`, `model`, `questions`; dynamic `state` | TypeSafe typed questions and exact answers; see Jev contract below |
| `ai.classify` | `agent`, `context`, literal `output_schema` | Tool-free call with the agent's instructions and model; direct schema result; finite string enum, or required `label` enum property |
| `agent.run` | `agent`, `context`, literal `output_schema` | Runs with exactly the agent's saved tools and skills; direct schema result |
| `decision.rule` | `data`, literal `data_schema` | Top-level ordered `rule`; result `{choice, data}` |
| `decision.human` | `proposal`, `reviewers`, `deadline`, literal `data_schema` | Optional literal `feedback_required` choice list and literal `reviewers_follow_role`; result `{choice, feedback, data}` |
| `decision.agent` | `agent`, `context`, literal `data_schema` | Result `{choice, data}` |
| `data.map` | `value`, literal `output_schema` | Direct constructed value, validated against the schema |
| `http.request` | literal `connection`, `method`, `path` | Optional `headers`, `body`; result `{status, headers, body}`. With a registered `operation`, `body` is held to the operation's response-body schema |
| `tool.call` | literal `tool`, `arguments` | Supplied tool schemas govern arguments and direct result |
| `mcp.call` | literal `connection`, literal `tool`, `arguments` | Optional `idempotency_key` (1–128 visible ASCII); result `{content, structuredContent?, isError}`; selected tool governs structured data |
| `message.send` | `content`, `destinations` | Result `{message_id, status: accepted}` |
| `message.reply` | `source_message`, `content` | Same acceptance result |
| `workflow.call` | `input` | Top-level pinned child IDs; child contract governs direct result |
| `flow.repeat` | `input` | Same pins plus top-level `max_iterations`; result `{result, rounds}` |
| `wait.event` | `event`, `correlation`, `deadline`, literal `payload_schema` | Direct schema-validated payload |
| `wait.timer` | `deadline` | Result `{deadline}` |
| `watch.skip_item` | `item_key`, `content_digest` (`sha256:<64 hex>`) | Result `{skipped, reason?, item_key, content_digest}`; marks the item `skipped` in the owning `item_collection` change-watcher's memory when the digest still matches (change-watcher workflows only) |

Decisions derive eligible names from `routes.choices`; there are no fixed
approve/reject names. A required human feedback choice needs nonempty feedback.
Schemas remain Draft 2020-12 with native local resource/reference semantics, not
closed configuration maps. Classifier object contracts require `type: object` (or `[object]`) and a required
finite `label` enum; scalar alternatives are rejected. There is no second
`config` authority.

Registration-owned objects reject unknown fields. Scope is `{kind, id?}` where
kind is company/agent/user and agent/user require an ID. A reviewer is a person principal `{kind: principal, id: UUID}` or a literal department role string (`lead` or `reviewer`). Human and action-review roles are frozen at admission; parameter-selected reviewers use pinned principal objects. Effective reviewers are deduplicated and limited to 16 after role expansion. Token allowance and final-response policies use pinned person principals. Destinations are `{kind, id}` with `user`, `group` or `channel` kind (a `channel` destination is a desk or a room; into a room it posts a conversation entry that opens no agent turn, and a room run's `user` destination is refused — see [rooms](rooms.md#rooms-and-agent-tools)).
Content is `{subject?, body}`. MCP content accepts bounded text (including empty text), image/audio base64, embedded
text/blob resources and resource links, with protocol annotations, icons and `_meta`.
Resource links and icon URIs remain data and are never automatically fetched. These fields follow
the [MCP 2025-11-25 schema](https://modelcontextprotocol.io/specification/2025-11-25/schema).
Structured results use the selected output schema. A handler
must normalize an absent provider `isError` flag before validation; validators
never fabricate it. User context/proposals/HTTP bodies may contain arbitrary JSON
within the workflow context budget; arguments, mapped values, child inputs and
results follow their explicit schemas. HTTP headers are a bounded string map.

An agent owns its tool bindings and ordered skills and publishes revisions independently.
Workflow publication captures scoped agent identities and allowed use modes; root admission
selects active revisions and their transitive workflow dependencies into a native manifest.
`agent.run` uses that selected revision's tools and skills, plus any eligible instructions-only
skills attached to the run's department chain (root to desk), desk, or workflow step (at most
8 per layer; when the same skill appears on multiple layers, the most specific layer wins;
skills outside the desk department's unit reach are withheld with `skill.unit_unavailable`).
When total skill instructions on `agent.run` are at most `8192` bytes (`INLINE_SKILL_BYTES`),
they render inline in the preamble with their layer name; above `8192` bytes, the preamble
lists `- <slug> (<layer>): <description>` and the step automatically receives the built-in
`read_skill` tool (`AgentBuiltinTool::ReadSkill`). `read_skill` is the one built-in a step
receives without an agent binding grant: it cannot be manually bound or shadowed as an alias,
reads only frozen skill instructions already held in the step's prepared document (never the
database, so replays return identical text after live skill edits), and grants no authority.
`ai.classify` and `decision.agent` use instructions/model only, with no tools or agent skills;
they accept only inline step skills totaling at most `4096` bytes (`skill.too_large_for_step`),
never `read_skill`. A step or layer skill cannot add or narrow an agent's tool capabilities
(`skill.tools_on_layer`). Publishing a later agent revision affects new root admissions without changing
the workflow version. Queued/running runs, retries and children retain their selections.
Draft edits alone do not revoke a published grant. Current account/model/connection authority
and one-way binding/skill-assignment revocation are checked before guarded work; removed
access may stop a running call. See [agent authoring](agent-authoring.md).

All identifiers/selections are bounded to 128 characters; selections have
at most 128 tools, skills or destinations. Collections of context/memory
items, saved facts/IDs and MCP content blocks have at most 256 entries. Text fields
are at most 16,384 characters, context token requests at most 131,072, paths 2,048,
correlations 256, and RFC3339 deadlines 64. Header maps have at most 64 properties,
names at most 128 characters and values at most 16,384. The workflow's context-byte
budget additionally bounds resolved input and output JSON, including user data.
MCP base64 payloads are at most 16,384 characters, MIME types and resource names
128, resource URIs 2,048, and metadata maps 64 properties with 128-character keys.
Resource links allow at most 128 icons; each icon source is at most 16,384 characters,
with at most 128 size strings of 128 characters.
Supplied tool/child contracts total at most 256 entries. Borrowed expanded
facts are checked before specialization (1 MiB and 65,536 schema nodes); the exact
serialized descriptor/dependency facts also have a 1 MiB ceiling before validators. Each declared schema uses the existing bounded schema
validator. Duplicate facts fail; named fact lookup is side-effect free.

HTTP resources use kind `http`; MCP resources use kind `mcp`. Literal connection
slots must exist with that kind. These checks do not establish company ownership
or readiness. HTTP methods are GET/HEAD/POST/PUT/PATCH/DELETE/OPTIONS. Paths cannot
supply an origin; credential/origin headers and header line breaks fail, including
after dynamic binding resolution. Deadlines are checked as RFC3339 without a
runtime clock; future-relative checks belong to execution. Context admission
cutoff is a frozen run fact and cannot be configured by the author.

Each registration records capability requirements separately from grants,
conservative effect/recovery semantics, inherited run budgets, frozen input and
runtime deadline requirements, suspension and shared-action constraints. Pure
map/rule steps may recompute; reads/models reuse committed results; effects need
logical idempotency, receipts and reconciliation; waits/children resume durable
identities. Shared HTTP/tool/MCP/message actions may suspend for approval,
reconciliation or delivery continuation. HTTP verbs, MCP metadata and author declarations never establish safe
replay. Existing failure classes/retry eligibility retain their domain meaning.

Specialized schemas, selected tool/child facts,
registration revision and recovery/capability constraints are hashed by **StepId**.
Two same-type steps can have different contracts; catalogue ordering does not
change identity. This is compiler metadata, not an approved publication bundle.
`flow.repeat` runs its pinned child once per round, one round at a time, for at most
`max_iterations` rounds; each round's feedback reaches the next, and rounds count against the
root `repetitions` budget. Running out of rounds never approves. It repeats one child; it does not
iterate over a list.

## Operator starters and company copies

### Shipped starter catalogue

`templates::TemplateCatalogue::build` constructs a trusted composition-time,
immutable starter catalogue (`TemplateCatalogue::shipped` compiles the shipped
YAML templates into the server binary at startup; `learning-review` is held back
as the managed learning pass). This workflow-template catalogue is distinct from
the step-type registry. Assembly supplies illustrative tool/child facts; these are
validated and then discarded, not installed or granted to a company. Future
operator ingress must enforce the account/config operator policy before catalogue
construction. Distribution, operator editing and server configuration are not wired.

The complete offer list is checked before decoding or compiling: at most 64 entries,
nonempty titles of at most 256 bytes, descriptions of at most 4,096 bytes, each
source at most 256 KiB, and at most 2 MiB combined ID/revision/title/description/source bytes.
Duplicate template IDs are rejected, including different revisions of the same ID.
Existing compiler/fact budgets still apply. Validation retains structured diagnostics.
Entries expose a positive revision, exact-source SHA-256 identity and a separate
compiler validation identity. These hashes are not authorization.

`TemplateCopyService` authorizes `WorkflowOperation::CopyTemplate`
(`ManagementTarget::DefinitionCreation`: company owners, admins, and managers of
the actor's default unit) through `LifecycleAuthorizer` before looking up a template
or preparing source. Operator catalogue access confers no company access. Requests
select an exact template revision and a fresh non-nil workflow UUID; stale or missing
selections fail. The compiler rebases only the located root `workflow_id` scalar,
preserving source outside it, then re-decodes and checks the resulting typed identity
and size. Comments, literal UUIDs and child pins remain unchanged.

A successful shipped copy owns its company, new workflow ID, revision 1, descriptive
metadata, rebased source and source identity. Its `template_origin` is an informational
snapshot of the template ID, revision and original source identity. Replacing or
withdrawing the catalogue cannot alter a copy. A draft contains no live template
reference, grants, credentials or frozen fact bundle, and is not an `OwnedVersion` or
executable content. The template's compiled hash is never presented as the rebased
draft's compiled hash. Later validation/publication resolves company facts, authorizes
resources and freezes dependencies before execution.

`WorkflowDraftCopies::insert_copy` is backed by `PostgresPersistence` in production:
it atomically inserts the draft's source, metadata and `template_origin` while
rechecking current `DefinitionCreation` authority for the actor and company inside
the management transaction. Identity collisions return conflict without overwriting;
revocation returns non-disclosing not-found. Shipped templates are served in production
at `GET /api/companies/{company_id}/workflow-templates` and
`POST /api/companies/{company_id}/workflow-templates/{template_id}/copy` (keyed by
`command_key`, replaying a matching retry), and in the workspace at `/ui/workflows/new`
and `POST /ui/workflows/templates/{template_id}/copy`.

### Company workflow templates

Each company also keeps its own company-wide template library (`workflow_templates`),
visible across every unit of the company and managed exclusively by company owners and
admins (`WorkflowOperation::ManageTemplates`, checked by company membership rather than
`ManagementTarget::Root` so root-unit leads cannot create, edit or delete templates).
Listing and reading use `WorkflowOperation::ListManaged` (any unit manager), and copying
reuses `WorkflowOperation::CopyTemplate` (`ManagementTarget::DefinitionCreation`).
Every service call authorizes before any lookup, and every persistence write rechecks
current authority inside the company management transaction.

A company template is an independent snapshot of one published workflow version: its
title, description and YAML source, with the root `workflow_id` rebased to the
template's own UUID so archiving or deleting the source workflow never affects the
template. Templates are saved only from published versions, never from drafts, and
saving also requires `WorkflowOperation::ManageDefinition` on the source workflow
(versions of internally owned native-MCP broker workflows are refused as not found).
Bindings, triggers, schedules, HTTP/MCP operation selections, grants and agents are not
part of a template; saving does not recompile the source, and a copy validates and
chooses its own connections and bindings when it is published.

Each template has one row with a positive `revision` incremented on every update
(changing title, description, or replacing the source with another published version).
Update and delete require `expected_revision`; copying requires the `revision` shown to
the caller. A mismatch returns `409 Conflict` ("The template changed; reload it.").
Delete is a hard delete. Each company may hold at most 64 templates
(`MAX_COMPANY_TEMPLATES`, checked under the company management lock; the 65th fails
with `409 Conflict`). Bounds match `workflow_definitions`: nonblank title of 1–256
UTF-8 bytes, description at most 4,096 bytes, source at most 256 KiB.

Copying a company template rebases the root `workflow_id` to a fresh workflow UUID and
inserts an independent revision-1 draft. Its provenance is stored on
`workflow_definitions` in dedicated nullable columns (`company_template_id`,
`company_template_revision`), mutually exclusive with `template_origin` via a CHECK
constraint and without a foreign key; `workflow_versions` stores no company-template
provenance. Edits keep provenance unchanged, and deleting the template leaves copies
unaffected (their workspace header displays "copied from a deleted company template").
On definition summaries, the JSON API exposes `company_template: {template_id, revision} | null`
alongside `template_origin`. Because company-template copies leave `template_origin`
null, blueprint export carries them in `procedures`, blueprints bind them as procedures,
and the Agent Builder lists them in `procedures`, while blueprint `template` bindings
and the Agent Builder's `templates` list remain shipped-only.

Company templates use separate routes from the shipped catalogue (shipped IDs are names;
company template IDs are UUIDs), with keyed, replay-safe creates and copies:

- `GET /api/companies/{company_id}/company-workflow-templates`: list summaries (`template_id`,
  `revision`, `title`, `description`, `source_workflow_id`, `source_version_id`, `created_at`,
  `updated_at`).
- `GET /api/companies/{company_id}/company-workflow-templates/{template_id}`: summary fields
  plus `source`.
- `POST /api/companies/{company_id}/company-workflow-templates`: `{version_id, title?, description?, command_key}`;
  returns `201` on create or `200` on replay when the key's stored `created_from_version_id`
  matches (`409` otherwise).
- `PUT /api/companies/{company_id}/company-workflow-templates/{template_id}`: `{expected_revision, title, description, version_id?}`.
- `DELETE /api/companies/{company_id}/company-workflow-templates/{template_id}?expected_revision=n`: `204`.
- `POST /api/companies/{company_id}/company-workflow-templates/{template_id}/copy`: `{revision, command_key}`;
  returns `{workflow_id, revision}` with `201` on create or `200` on replay when the keyed
  draft's `company_template_id` matches (even if the template was later updated or deleted).

In the workspace, company templates appear under **Workflows → New** ("Start from a company
template") and are saved from any published version's **Versions** tab (**Save as company
template**), posting under `/ui/workflows/company-templates/…`.
General editing and publication library commands are described below.

## Frozen publication content

`application::workflow::publication::freeze` builds an immutable library bundle from
decoded source and captured company dependencies. It is not a publish command or an
authorization service. The lifecycle layer must load trusted company-owned snapshots
and approved policies; a caller-supplied company identifier is not proof of access.

The workflow bundle retains source/compiler content, scoped agent references/use modes,
explicit action schemas/policies, and pinned immutable explicit child bundles. Agent instructions,
model settings, ordered bindings/skills, schemas and policies belong to independently published
agent revisions selected by the root run manifest, including workflow tools reachable from them.
Compiler facts are derived from that same content. SHA-256 hashes cover each captured
dependency and the version manifest; child hashes transitively cover child content.
Editing a captured input copy or constructing another version cannot mutate a bundle.
Policies come from the trusted policy loader, never MCP server annotations. Tool names
plus MCP slot identify explicit calls; name-only capability selections reject ambiguous
tool names across slots.

An agent selector is a literal agent key or a binding whose compiled type is a
finite string enum of agent keys; publication captures every scoped agent identity in that
set and refuses any other selector. `PublishedBundle::prepare_step_inputs` rejects a resolved
selection outside the captured catalogue. Runtime integration must use this bundle
hook rather than the compiler-only input hook. Agent publication verifies that every attached skill's required aliases exist among its
own bindings. Root admission captures the complete selected revision universe; retries
and first-started children use it without resolving today's active configuration. Captured
content does not grant execution access: the runtime rechecks current authority before
guarded work.

Resource declarations retain slot, kind and optional contract. Explicit `mcp.call` snapshots must
refer to declared MCP slots; an agent's concrete MCP bindings do not require duplicate slots. Company resource selection, provider compatibility and
readiness checks use the binding library below; connections and
credentials are not publication content. Admission snapshots retain the
exact binding revision and resource IDs; effects must resolve current secrets at use time.

Publication rejects missing/duplicate/foreign dependencies, incomplete tool/skill
selections, missing approved policy revisions, mismatched child pins, conflicting
content for a child version and recursive workflow dependencies. Bounds include 256
direct snapshots/children, 256 unique transitive child versions, 32 bundle levels,
128 tools/skills per selection, 16 KiB instruction strings, the shared 1 MiB fact
budget, and a 4 MiB manifest. The fact budget also bounds schemas before copying.
Library tests enforce these bounds at stock 2 MiB stack size. Lifecycle commands below
provide idempotent publication contracts; production storage remains subsequent work.

## Binding configuration and readiness

`application::workflow::binding::ConfiguredBinding` holds one immutable positive
revision, frozen publication bundle, schema- and size-validated parameters, and
exactly the declared resource slots. Selections contain typed runtime resource IDs,
never credentials. Constructing another revision cannot change existing values.

`check_readiness` queries a required `ResourceDirectory` for current identity,
company ownership, actor authorization, resource kind, supported provider contract
and readiness. Missing, foreign, unauthorized or revoked resources fail closed;
directory errors propagate. Resource facts contain at most 256 supported contracts.
Adapters must derive these facts from actual provider/configuration support and
bound their I/O. No production resource adapter is wired yet.

Readiness is an observation, not an activation commit or lasting authorization.
Lifecycle commands must authorize management and atomically select the expected
revision. Admission now selects by logical binding ID and retains its immutable revision,
validated parameters, resource IDs and complete published bundle. Callers supply input,
not parameter overrides. The service validates the input schema and the aggregate
input/parameter byte limit before handing the snapshot to the atomic admission port.
Exact replay uses the original selection even after edits, archive or deactivation,
while current actor/association authorization is checked again. New admissions require
an active, selectable head; the commit port must reject a stale selection without writes.

ResourceDirectory returns only current non-secret facts. A readiness observation is not
an execution grant: effect adapters must check current resource access/revocation and
resolve current credentials at every use. Secret rotation does not rewrite a run's
resource identity or frozen contract. Effect adapters do this at
every call; the MCP handler rechecks credential and approval immediately before `tools/call`.

## Authoring lifecycle commands (library)

After **Save and validate** succeeds, the editor preview leads with the workflow map. A wide
preview shows a drawing with labelled branches where the labels fit. The route outline always
shows each choice and its destination using the source identifiers. `$end` identifies workflow
completion, and a step named `end` keeps its own name. On narrow screens and for graphs above
the drawing limit, use the vertical outline to follow paths from the entry through outcomes and
handoffs.

Open a stage to see its steps in order, and open a step to inspect it. The routes stay beside the
step while its details are open. **Technical details** shows the step's exact identifier and type.
Use Enter or Space on a disclosure heading to toggle it, or Escape to close the open disclosure
and return focus to its heading.

The preview keeps publishing and its dependency checks visible. The duplicate step table,
schemas, and content fingerprint are under **Technical tables and schemas**.

`DefinitionService` saves bounded draft source (including invalid YAML), validates with
source-located compiler diagnostics, publishes an immutable source/bundle record, and archives.
Saves and archive require the expected draft revision; creation is insert-only. Publishing
requires a company-scoped command key and stable proposed version ID. Equivalent replay returns
the original bundle after current authorization, even after draft edits or archive; reusing a
key for another revision/version fails. A template copy retains its original provenance on edit.

`BindingService` configures immutable binding revisions and activates/deactivates with an
expected lifecycle revision. The lifecycle revision changes on configuration and activity writes,
preventing stale activation after an intervening edit or deactivate/reactivate cycle. Related
desk/thread association is fixed when created. Reconfiguration preserves active state only
after current readiness validation. Archive blocks new selection; deactivation remains available
after archive or resource revocation and never cancels an existing run.

These are authorized application commands and mandatory atomic port contracts, backed by
production storage and served by the workflow authoring and binding routes.

## Representative fixtures

`application::workflow::fixtures::ALL` exposes six checked-in YAML sources and their
illustrative captured facts. `Fixture::snapshots(company)` supplies synthetic agent/skill/tool
content for that test tenant; it is not an authorization or production dependency loader.
Use the normal decoder and `publication::freeze`, first freezing `Fixture::child()` when present.
The tests use those same paths, so later runtime/handler tests can reuse and extend these sources.

| Source under `src/application/workflow/fixtures/` | Demonstrated contract |
| --- | --- |
| `reviewed-support.yaml` | The agent base with a human review before the reply, which sends the human-edited data; rejection ends without reply. A copy of what `AgentWorkflow::reviewed` composes |
| `autonomous-response.yaml` | The agent base: thread history → agent → reply, no classifier; the captured agent's saved tools and skills include a tool and a skill |
| `triage-routing.yaml` | Finite classifier → ordered support/sales rule cases with required default |
| `repeated-human-revision.yaml` | Three-round bounded child pin → accepted reply or escalation |
| `human-revision-round.yaml` | Draft with prior body/feedback → human accept/revise with required revision feedback |
| `mcp-lookup.yaml` | Typed integer/boolean/array/object/null arguments and downstream structured result reference |

These are compiler/publication fixtures, not runnable demos. Deadlines, reviewers and message
IDs are inputs/parameters, not embedded operational identities. The runtime behaviour they
describe, including last-round acceptance and exhaustion of the repeated review, is tested by the
suites in [release verification](workflow-verification.md). There is no implicit backward edge in
the language; repetition happens only through `flow.repeat`.

The MCP envelope can omit `structuredContent`; its downstream binding explicitly defaults a
missing result to an empty typed result. Present `null` is invalid for that result contract and
does not take the missing-value fallback. The MCP handler fails the step on a result with
`isError: true` and never resends it, since a tool error does not prove the effect was not applied;
a call whose outcome is unknown is kept for reconciliation, not sent again. These fixtures perform
no network or delivery work.

A company HTTP MCP call reviewed as a write carries a provider key in
`tools/call` under `params._meta["openbot/idempotency-key"]`. Reads omit the key.
The default key identifies the company, run lineage, workflow step, child position,
caller, tool, target and frozen arguments. Every repeat round and child launch has
a distinct position. A rerun with the same positions and arguments sends the
same keys, including on a rerun of a rerun. A new start, schedule fire or message
starts a new lineage. Identical direct calls by the same agent in one step share
a key. A regenerated call with different arguments gets a different key.

A reviewed write in `mcp.call` can set `idempotency_key` to a context-dependent
binding producing 1–128 visible ASCII characters. OpenBot derives the wire key
from that value, the company, target and tool. Separate runs can use the same
business key. The literal business value stays in OpenBot.

The original and a rerun can call the provider concurrently. A server that
deduplicates keys atomically can apply a matching write once. A definitive MCP
tool error is recorded as a tool error. A lost response after entry can leave
an unknown effect for reconciliation. The run's Actions section shows the
exact provider key for the dispatched write.

## Jev typed questions and images

`jev.evaluate` declares a `typesafe` resource slot and selects it with literal
`connection`. Use an exact `jev-MAJOR.MINOR.PATCH` model ID, such as `jev-1.14.0`;
moving aliases are rejected. `state` accepts a string, object, or array through any
normal binding. `questions` is a literal map with 1–32 distinct, nonblank IDs, each
at most 128 UTF-8 bytes and without control characters. Question IDs select
`/steps/<step>/output/answers/<question>`, independently of the workflow step ID.
Escape `~` and `/` as `~0` and `~1` when using them in JSON pointers.

Each question has literal string `instructions` and one of these shapes:

- `noul`: optional `criteria` with exactly string descriptions `true` and `false`.
  Its answer has exactly `type: noul` and `noul` in [0, 1].
- `choice`: `criteria` maps 1–64 nonblank option IDs to string descriptions.
  Its answer has `type: choice`, a declared `choice`, `probabilities` with exactly
  the option keys, and `confidence` in [0, 1].
- `score`: `criteria` is an ordered list of 2–10 string descriptions. Its answer
  has `type: score`, a numeric `score` from zero through the last level index,
  `probabilities` keyed by zero-based level numbers as strings, `legend` with
  the exact original descriptions, and `confidence` in [0, 1].

Instructions and descriptions must be nonblank and at most 16 KiB of UTF-8 each.
Unknown fields and duplicate keys are rejected. Box and image assets follow the experimental contract below.
The exact output envelope contains `answers`, the selected versioned `model`, and
nonnegative integer `usage.input_tokens` / `usage.output_tokens`. Missing, extra,
mismatched, nonfinite and out-of-range answers fail completion. Every probability
is in [0, 1]; each distribution must sum to one within absolute tolerance `1e-6`
to accommodate rounding. Noul remains a probability; confidence does not assert
correctness. Use downstream `decision.rule` for thresholds and routing.

The entire serialized provider request (model, state, questions) and response each
have a 64 KiB ceiling. Borrowed preflight counts bytes before descriptor copies;
resolved state is checked again before dispatch. Existing source (256 KiB), schema
(64 KiB / 4096 nodes), compiled-fact (1 MiB), and workflow context limits also apply,
so aggregate budgets can reject combinations below the individual maxima. This
step is one model invocation with committed-result reuse, without agent tools or
action effects. The production catalogue and worker support the complete text/image contract.
Create a company TypeSafe connection in company Settings, allow the exact model,
then select it for the `typesafe` slot on the workflow Bindings tab. The published
source pins the model and questions; the binding stores only the connection ID.
Rotation uses the current key on the next provider call. Disabled, revoked or
model-disallowed connections fail current-use authorization without fallback.

The mixed Noul/Choice/Score example is available through
`registry::example("jev.evaluate")`. Upstream contracts were checked against the
[System One API](https://docs.typesafe.ai/api/system-one),
[primitives](https://docs.typesafe.ai/primitives), and
[versioned models](https://docs.typesafe.ai/models).


### Experimental Jev images and Box

Images and Box are experimental TypeSafe features. This application supports images
on exact `jev-1.13.PATCH` and `jev-1.14.PATCH` models, and Box on `jev-1.14.PATCH` only.
Future model families require an explicit support update. Text-only requests never
send the image opt-in header.

Optional literal `with.assets` maps 1–4 logical identifiers (ASCII letter followed
by letters, digits or underscores, at most 64 bytes) to immutable private message
attachment references. Each reference has exactly `channel_id`, `thread_id` (nonnil
UUIDs), and `sha256` (64 lowercase hex characters). Public URLs, object keys,
base64 and unverifiable references are rejected. The run actor must currently
have company and desk/thread visibility; cross-company attachments are refused.
Missing, changed, unsupported or oversized images produce explicit `jev.asset_*`
failures. A retry verifies the same digest again before replay or a new provider call.

Local limits are 24 KiB per PNG/JPEG, dimensions 280–1024 each, at most 1,048,576
pixels, still images only. Bytes, MIME, decoded image and digest must agree.
The complete JSON request, including base64 framing, still fits within 64 KiB;
several individually valid images can therefore exceed the aggregate limit.
Image bytes exist only during an authorized provider request. Bundles, invocation
identity, traces and sample reports carry inert references and digests only.
Token admission conservatively adds one token per decoded pixel to the wire-byte
estimate; actual provider usage is retained on settlement.

For requests with assets, provider state is `{ "content": <original state>,
"assets": { "<logical name>": <server opaque placeholder> } }`. Refer to original
state through `content` and images through `assets.NAME`. No user text is replaced
by a short logical token. A `box` question has `type` and string `instructions`
only; instructions must name a declared image as a backtick path such as
`assets.photo`. It forbids `criteria`. Its answer has exactly `type: box`, `box`
with `left`, `right`, `top`, `bottom`, and `confidence`. Coordinates and confidence
are in [0,1], with `left < right` and `top < bottom`. Mixed text and Box answers
have static downstream paths, for example `/steps/start/output/answers/mug/box/left`.

The scripted image sample in `samples/jev-image.json` contains inert references and
supplied results. It never reads private storage or calls TypeSafe. Its format has
`source` (workflow definition) and `sample` (sample request); use them with the
ordinary compile/publication and sample APIs. The mixed scenario in
`samples/jev-triage.json` provides `sample` (automatic routing) and `uncertain_sample`
(a scripted human decision) against one source. Replace the illustrative reviewer
and attachment identifiers with authorized company resources before live use.
Jev sample usage comes from `output.usage.input_tokens` plus `output.usage.output_tokens`;
leave the generic script `tokens` at zero. Samples charge one simulated model call
and enforce their token allowance, without billing or external access.
Contracts checked against [TypeSafe Images](https://docs.typesafe.ai/images)
and [Box](https://docs.typesafe.ai/primitives/box).

## Roles

`agent.run`, `decision.agent` and `ai.classify` take exactly one of `agent` or a
literal `role`, using the fixed vocabulary `lead` and `reviewer`:

```yaml
role: {literal: lead}
```

The published procedure freezes the role requirement. At admission it resolves
against the desk's owning department (for a room turn, the room's), walking to the nearest ancestor that holds
the role within depth 8, and freezes the selected principal and agent revision.
An agent step requires exactly one agent holder; missing, ambiguous or person
holders refuse admission. Later role changes affect later runs. Active bindings
for a role procedure require a department-owned desk; remove or deactivate those
bindings before clearing its department. Pinned agent selection remains available.

A message accepted by the desk stays delivered when role resolution refuses workflow admission.
The message's workflow outcome identifies the step and role that could not be resolved; the
refused workflow creates no run and its intent settles without retrying. Scheduled occurrences
record the same typed refusal, and manual starts return a named bad request.

Agent identity, revision and grants freeze at admission, including requirements in pinned child
workflows. Informational department framing (roster, current lead and charter) freezes when the
agent is first prepared; it cannot select another agent or grant capabilities. Run inspection
and board cards label captured holders with “via role”. Agent filters include the root's frozen
role selections for its children as well as the published pinned-agent universe.

A `decision.human` whose `reviewers` name a role asks that role's person holders frozen at
admission. With `reviewers_follow_role: {literal: true}` (default `false`) a parked decision follows
the role instead: when the role's holders change (assigned, cleared, or removed from the company)
or the department tree above the desk changes, its role reviewers are replaced in the same commit
and the new holders are notified. Pinned
principal reviewers stay. The proposal, its digest and earlier submissions are unchanged, and a
settled decision is not affected. A decision left with no reviewers stays parked until its
deadline and, on a binding with `escalation`, escalates (see
[departments](departments.md#escalation)). A company can have at most 256 parked decisions that
follow their role; parking another is refused with `workflow.pending_follow_limit` and the job
retries later.

See `src/application/workflow/templates/role-lead-response.yaml` for the reusable
`context.history` → role-based `agent.run` → reply example.


A `sponsor` role can have several people or agents; exactly one is marked **decides**.
A step resolves only that decider in the nearest unit with sponsors. `decision.human`
uses a person decider; `agent.run`, `decision.agent` and `ai.classify` need an agent
and return `workflow.role_wrong_kind` for a person decider. Other holders do not change
that kind check. A unit with sponsors but no decider refuses with
`workflow.role_no_decider` instead of falling through to an ancestor. Retirement never
promotes another sponsor automatically.

The admitted run freezes all sponsor holders with `decides` or `informed` capacity.
Only the deciding holder can settle the role-derived decision. Other person sponsors
receive a notice marked **for information only**; agent sponsors receive no notice.
`reviewers_follow_role` updates both capacities and their notices in one commit while
the decision is parked; without it the admission snapshot stays selected.
See `src/application/workflow/fixtures/role-sponsor-approval.yaml` for a lead-agent
draft followed by sponsor approval and a reply.

A unit can set **When work stalls, tell** (role and one or two hops). A binding's own
escalation policy wins; otherwise the live default of the desk's unit, then its nearest
ancestor within eight levels, applies when escalation triggers. Changing that default
also affects already-admitted runs that have no binding policy. No default means no
ladder. `notify: sponsor` uses its decider; no sponsor or no decider skips to the parent
lead when a second hop is enabled. The escalation case retains the selected policy
and each hop records the role and principal it used.

## Feedback learning steps and publish practice moves

`learning.gather` and `learning.apply` are the steps of the shipped `learning-review` template,
which a department's analysis pass binds on the department's own desk. `approval_step` names an
earlier `decision.human` step of the same workflow; the compiler checks that it exists. With it,
`learning.apply` reads that step's submitted decision from the database rather than trusting its
input, requires the choice `approve`, applies only input items whose digest matches an item the
reviewer approved, and requires the submitter to manage each item's layer at the time of apply.

Model steps receive learnings by layer. `agent.run` receives the learnings and layer skills of the
root and each department down to the desk, then the desk's, then its own step's, in that order.
`ai.classify` and `decision.agent` receive only their own step's rules, corrected examples (whose
labels are the step's enum values, or for `decision.agent` its `routes.choices` keys) and inline
step skills. `read_skill` is the one exception to "a step cannot add capabilities": an `agent.run`
whose skills exceed the inline budget receives it automatically, and it only reads instructions
already frozen in the step's preparation.


Learning passes combine bounded feedback gathering with skill folding.

- `learning.gather` preserves the identifiers and trust fields of all claimed signals. It limits excerpts and the desk, step, learning and fold-skill lists, and reports `omitted_scopes` and `clipped_signal_fields`. Skill instructions offered as a fold target are complete. Caps report usage. Local `fold_due` flags reflect the visible learnings and feasible fold destinations included in the output.
- A quiet pass exits before model entry when it has no actionable fold. Reviewers see effectiveness only for eligible runs and matching feedback in the 30 days preceding the pass. Counts require at least five eligible runs. Idle status is shown independently.
- `learning.apply` accepts optional `folds` (at most 2 per pass; each folds 1–20 active learnings in one scope into a new or existing attached layer skill revision of at most 16 KiB and retires the absorbed learnings with `retired_reason = 'folded'` and `folded_into`). Folds never auto-apply: without `approval_step` eligible folds route to `needs_review_folds` (subject to the run's read ceiling and prior declines), and cap-reached auto-mode `add` proposals route to `needs_review` with `reason = "fold_needed"`. Idle `retire` proposals may omit `sources`.
- Publishing a new workflow version accepts optional canonical `practice_moves` (persisted on `workflow_versions.practice_moves`). Each entry moves a removed model step's active learnings and step skills to a target model step (rejecting `learning.label_missing` when an `ai.classify` or `decision.agent` example's label is absent on the destination) or retires them (retiring only removed-label examples when the step still exists). Unmoved step learnings and skills remain active as orphans and resume applying automatically if a later published version restores that step key or label.

## Named Google Sheets (`google-sheets-v1`)

A workflow may declare a Google Sheets MCP resource slot using `kind: mcp`, `contract: google-sheets-v1`, and a non-empty `spreadsheets:` map of local names to opaque Google spreadsheet IDs:

- **Resource declaration rules.** Each `google-sheets-v1` slot declares 1–32 entries; `spreadsheets` is rejected on non-Sheets resources. Local names are 1–80 UTF-8 bytes with no control characters or leading/trailing whitespace and are compared exactly and case-sensitively. Spreadsheet IDs are case-sensitive strings of 1–256 ASCII letters, digits, underscores, or hyphens (`[A-Za-z0-9_-]`); URLs, numbers, bindings, duplicate names, and duplicate IDs within the same slot are rejected.
- **Step resolution and lowering.** Every `mcp.call` step targeting a `google-sheets-v1` slot must supply a literal `with.connection`, a literal `with.spreadsheet` matching a name declared on that exact slot, a supported literal `with.tool` (`get_spreadsheet`, `get_values`, `append_values`, or `update_values`), and an explicit `arguments: {object: ...}` without a user-supplied `spreadsheetId`. During compilation, OpenBot lowers `with.spreadsheet` into a literal `spreadsheetId` inside `arguments.object`, strips the author-only `spreadsheet` selector before provider dispatch, and freezes the `(slot, step, name, id, tool, range)` target in the published bundle.
- **Ranges, values, and empty reads.** Value operations require a literal tab-qualified A1 range (including quoted tab names such as `'Q1 ''26 Sales'!A1:C5`): `get_values` and `update_values` require finite rectangles; `append_values` accepts a bounded column span (such as `Leads!A:B`). Named ranges and external workbook references are rejected. Written `values` must be a non-empty bounded rectangular array of strings, booleans, or finite numbers, and strings starting with `=`, `+`, `-`, or `@` are rejected before dispatch. When reading an empty range, Google may omit `structuredContent.values`; downstream steps should use an explicit fallback such as `{default: {ref: /steps/read_leads/output/structuredContent/values, value: {literal: []}}}`.
- **Result fields.** The workflow preserves Google's MCP envelope. Read cells from `structuredContent.values`, spreadsheet metadata from `structuredContent.content.properties`, append counts from `structuredContent.content.updates`, and update counts from `structuredContent.content`.
- **Versioning, pinned children, and authoring.** A Google title change never changes the frozen spreadsheet ID. Changing a YAML local name or switching an ID requires publishing a new version, and version diffs highlight target ID changes even when the local name stays the same. Bindings select only the company MCP connection; inputs, parameters, agent output, and child bindings cannot override a spreadsheet ID, and pinned child workflows use their own `spreadsheets` declarations. The workflow editor provides a structured Google Sheets panel for adding, picking authorized department files, pasting literal IDs, removing rows, and selecting per-step spreadsheet names that round-trips cleanly with YAML; validation previews and sample runs use synthetic data with zero Google calls.
