# 03 — Full-company cloning and stubs

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 01–02 and [blueprint-integration-portability](../.archive/blueprint-integration-portability/README.md),
which makes agent HTTP grants, HTTP/MCP binding resources, and procedures with HTTP/MCP operations
travel in the ordinary Blueprint by connection slug. Build an atomic, authorized **Clone Company
Setup** use case that populates a
new `eval_sandbox` (or an ephemeral `eval_attempt`) from a production company's root unit, gives
every Blueprint omission a stated outcome, never copies a secret, and never leaks restricted data.

## One export, one apply, two modes

Do not build a second serializer or a parallel writer beside Blueprints. Blueprint export and
plan/apply gain a **clone mode**:

- Clone mode produces and consumes a **clone document**: the ordinary root Blueprint (the
  *promotable* part) plus a *clone-only* section for setup a Blueprint does not carry.
- A clone document is internal. It is produced and consumed only by the clone, freeze, and
  instantiate use cases, is never accepted from a request body, and is never offered for
  promotion. Ordinary export and apply are unchanged, including every refusal they make today.
- The same pair serves all three movements: production → sandbox (clone), sandbox → snapshot
  (freeze), snapshot → attempt (instantiate). Promotion uses the ordinary export
  ([04](04-editing-promotion-and-teardown.md)).
- The Blueprint bounds apply to a clone document. An export refused by `MAX_UNITS`, `MAX_AGENTS`,
  `MAX_DOCUMENT_BYTES`, or procedures that do not fit (`ProcedureLeftOut`) refuses the clone and
  names the bound.

## Batch 03A — Root Blueprint clone, keyless stubs, stand-ins, and the manifest

1. **Create, then apply, as one staged operation** (`creating` → `ready`; a failed clone is torn
   down, never left half-built):
   - Create the sandbox company with its reserved slug, the creating operator as root owner, and
     the root unit carrying the sandbox slug ([01](01-sandbox-company-model-and-authority.md)).
   - Create a **stand-in** for every production human the export names, with the same roles,
     memberships, access level, and label, and a synthetic address. Rewrite member, reviewer,
     sponsor, and run-as addresses in the document to the stand-ins' addresses.
   - Create **keyless stub connections** (below), then apply the document.
   - Record `base_blueprint_digest` from the unrewritten production export.
2. **Keyless stub connections.**
   - For every production model, HTTP, and MCP connection in the cloned tree, create a stub in
     the sandbox with the same name or slug, owning unit, provider and model list, origin, and
     cached operation schemas, and **no key, token, or secret header**. HTTP stubs copy the
     production connection's slug, so the cloned document's `{http: ...}` grants, binding
     `resources`, and procedure `operations` resolve to the stubs, and a promoted document names
     the production connections.
   - Each stub records the production connection it stands for (`sandbox_connection_stubs`), for
     the live delegate in [02-company-evals/04](../02-company-evals/04-live-models-and-disposable-integrations.md).
   - Agents, responders, and procedures resolve stubs by the normal lookup; the wall in
     [02](02-runtime-egress-and-worker-wall.md) decides what a call against a stub does.
3. **Clone Manifest.** Persist a structured manifest listing every cloned object with its class
   (promotable or clone-only), every stub, every stand-in, and every omission with its outcome.
   The manifest is shown after cloning and is the source for the omission count that every eval
   report repeats.

Every `Omission` variant has exactly one outcome. Adding a variant without choosing one must fail
a test:

| Omission | Outcome in a clone |
| --- | --- |
| `ModelConnection`, `McpConnection`, `HttpConnection` | Keyless stub (03A) |
| `WorkflowTool` | Clone-only grant bound to the cloned workflow (03B) |
| `BindingEscalation` | Clone-only, carried on the binding (03B) |
| `BindingResources` | Omitted (after the portability plan it means a slot whose connection is gone); the desk is marked unfaithful |
| `SkillFiles` | Clone-only, copied within the storage cap (03B) |
| `KnowledgeDocuments` | Omitted by default; optional access-checked snapshot (03C) |
| `ArchivedUnit`, `SpentSchedule` | Omitted; no effect on behavior |
| `UnaddressedMember`, `BindingRunAs` | Omitted; the unit or desk is marked unfaithful |
| `AmbiguousBindings`, `Binding`, `Schedules`, `AmbiguousSchedules`, `CompanyWideSchedule` | Omitted; the desk is marked unfaithful |
| `ProcedureDraft`, `ProcedureOperation` | Omitted as the export reports it (a draft-only procedure, or one whose operation's connection is gone); a binding left without its procedure marks the desk unfaithful |
| `ProcedureLeftOut` | The clone is refused (a bound, see above) |

**Focused checks:** `sandbox_clone_blueprint_`, `sandbox_clone_stubs_`, `sandbox_clone_principals_`,
and `sandbox_clone_bounds_` database-backed tests cloning a rich production company (nested
departments, rooms, desks, schedules, connections of all three kinds):

- zero credential bytes in any row owned by the sandbox;
- stand-ins hold the production roles and cannot trigger a real email;
- a test that enumerates every `Omission` variant and fails on one without an outcome;
- a company past a bound is refused with the bound named, and leaves nothing behind;
- **an unedited sandbox promotes as an empty plan**: its ordinary export, mapped back
  ([04](04-editing-promotion-and-teardown.md)), plans no change against production.

## Batch 03B — Clone-only extensions, read-only

Carry the setup a realistic run needs but a Blueprint does not state. All of it is clone-only:
present in the sandbox, visible in the UI, and **not editable there**.

1. **Workflow tool grants and binding escalation.** Workflow tool grants and non-default binding
   escalation, bound to the cloned workflows. (Agent HTTP tool grants and HTTP/MCP binding
   resources travel in the ordinary Blueprint by slug and are promotable.)
2. **Procedures an ordinary apply refuses.** Carried procedures with memory steps, compiled
   against the sandbox fixture store. (Procedures with HTTP/MCP operations travel in the ordinary
   Blueprint by slug and compile against the stubs.)
   - Before allowing each in clone mode, find why the ordinary apply refuses it and record the
     reason in the batch notes. Clone mode may allow only what is safe because the target is a
     keyless sandbox behind the wall.
3. **Skill files.** Copy attachment files referenced by cloned skills into sandbox-scoped storage
   under a per-sandbox cap (initial default 32 MiB). A clone that would exceed the cap is refused.
4. **Read-only enforcement.** The owning use cases refuse edits to clone-only setup in a sandbox
   company (a typed refusal the UI renders), so the rule holds for every caller, not only the
   pages in [04](04-editing-promotion-and-teardown.md).

**Focused checks:** `sandbox_clone_procedures_` and `sandbox_clone_readonly_` database-backed
tests: every cloned procedure compiles, a call from one reaches the dispatcher and no socket, an
ordinary apply still refuses the same procedures, edits to each clone-only kind are refused in a
sandbox and still allowed in production, and the manifest classes match what was written.

## Batch 03C — Knowledge, frozen snapshots, and the measured cost of an attempt company

1. **Optional access-checked knowledge.**
   - Default clone mode is **setup-only**: no production knowledge or memory is copied; authors
     or eval cases attach synthetic fixtures.
   - **Include knowledge snapshot** copies selected documents into sandbox-owned knowledge rows
     only when the cloning actor currently has read authority for every selected document and
     unit. `access_level_ceiling` is raised atomically to the highest included level.
   - Copy stored embeddings (same local model id) instead of re-embedding. Never copy production
     customer threads, messages, or memory observations.
2. **Freeze Sandbox Snapshot.** Capture an immutable, content-addressed snapshot
   (`setup_snapshot_digest`) of an `eval_sandbox`: its clone document, stub and stand-in tables,
   skill file digests, and knowledge/memory seed. Stored under the source company.
3. **Instantiate Attempt Sandbox.** Create an `eval_attempt` company from a frozen snapshot using
   the same staged create-then-apply path as 03A. Later edits to the `eval_sandbox` do not affect
   it.
4. **Measure before anyone depends on per-attempt companies.** Nothing in this plan assumes
   instantiation is fast.
   - Define a reference company in test fixtures (for example 8 units, 24 agents, 16 desks,
     4 rooms, 16 procedures, 8 schedules, 4 MiB of skill files).
   - Record, on the CI database class, instantiate and teardown wall time (median and p95, alone
     and with 8 running concurrently) and rows written per instantiate.
   - **Decision rule, recorded in [02-company-evals](../02-company-evals/README.md):** if p95
     instantiate plus teardown is at most 2 s, evals use one company per attempt. Otherwise they
     use one company per (subject, repeat).
   - Keep a check that fails early: assert rows and statements per instantiate against a recorded
     bound (deterministic), not wall time (load-sensitive). Raising the bound needs a recorded
     reason.

**Focused checks:** `sandbox_clone_knowledge_`, `sandbox_snapshot_instantiate_`, and
`sandbox_instantiate_cost_` tests: a low-privilege cloner cannot include higher-level documents,
the ceiling blocks lower-level readers, freeze → instantiate → freeze yields the same digest,
editing an `eval_sandbox` after freezing does not alter an instantiated attempt, and the cost
measurement is recorded with its row/statement bound enforced.

## Exit criteria

A production company within the Blueprint bounds clones into a keyless sandbox through one export
and one apply; every setup element is classified and every omission has a stated outcome; an
unedited clone promotes as an empty plan; frozen snapshots reproduce; and the cost of an attempt
company is measured and bounded rather than assumed.
