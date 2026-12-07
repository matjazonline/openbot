# 01 — Eval sandbox companies

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed prerequisite plan, 2026-12-04; revised the same day after a review against the
code (see [Decisions from the review](#decisions-from-the-review)). Nothing in this plan is
implemented. It is the first prerequisite for [02-company-evals](../02-company-evals/README.md)
(which replaced the older single-workflow evals plan, removed on 2026-12-04).

Allow an owner or root admin of a production company to clone that company's organizational setup
into an **isolated, zero-egress sandbox company** inside the production application, inspect and
edit the clone through the normal UI, and export the modified setup back to the production company
through the existing authorized Blueprint **preview → apply** flow.

Running cloned sandboxes inside the same database and runtime avoids building a second
organization engine: company data is keyed by `company_id`, and every runtime rule (department
scopes, role resolution, desk routing, cross-desk `channel.call`, room turns, approval gates,
procedure compilation) runs through real production code. Because sandboxes share the production
database and worker fleet, isolation is enforced at a small number of **choke points that new code
cannot route around** (credential resolution, destination policy, claim eligibility, the
membership derivation), with a CI check that fails when a new outbound path appears. It is never
left to each worker or caller to remember.

## Company kinds

| Kind | Lifecycle | UI visibility | Purpose |
| --- | --- | --- | --- |
| `production` | Permanent until explicitly deleted | Normal company switcher, billing/usage, SMTP/webhooks, schedules | Real customer organization |
| `eval_sandbox` | Bounded TTL (renewable) or explicit delete | Visible only under the parent company's Sandboxes workspace; never in the normal switcher or production billing | Interactive clone where authors modify setup, inspect behavior, and produce candidate snapshots |
| `eval_attempt` | Ephemeral; torn down after evidence settlement (plus TTL reaper) | Never interactive; read only through eval run evidence | Clean execution environment instantiated from an immutable frozen setup snapshot (consumed by [02-company-evals](../02-company-evals/README.md)) |

A **sandbox company** is any company whose kind is not `production`. It links to exactly one
`source_company_id`, which is always a `production` company: cloning a sandbox clones its setup
snapshot, never a chain of parents, and a foreign company cannot be referenced.

## What a clone is, and is not

A Blueprint is a bounded, reviewed document, not a copy of a company. The clone therefore sorts
every setup element into one of three classes, and the Clone Manifest lists each element's class:

| Class | Contents | Editable in the sandbox | Travels back on promotion |
| --- | --- | --- | --- |
| **Promotable** | Everything the root-unit Blueprint carries: departments, roles, members, agents, desks, rooms, skills, budgets, schedules, bindings, and carried procedures a Blueprint apply accepts — including agent HTTP tool grants, HTTP/MCP binding resources, and procedures with HTTP/MCP operations, all by connection slug ([blueprint-integration-portability](../.archive/blueprint-integration-portability/README.md)) | Yes | Yes, through Blueprint preview → apply |
| **Clone-only** | Setup a Blueprint does not carry but a realistic run needs: keyless stub connections, workflow tool grants, non-default binding escalation, carried procedures with memory steps, skill files, optional knowledge snapshot | No, read-only | No |
| **Omitted** | Everything else the export reports as left out (archived units, unaddressed members, ambiguous or unstateable bindings and schedules, draft-only procedures) | Not present | Not present |

Two rules follow, and the rest of this plan depends on them:

1. **What can be edited is what can be promoted.** Clone-only setup is read-only inside a sandbox,
   so a candidate can differ from its baseline only in ways Blueprint apply can carry back. There
   is no manual reconciliation step after a promotion.
2. **A clone is never called a copy of production.** Every omission is listed in the manifest, a
   desk or procedure affected by one is marked unfaithful, and every later eval report built on
   the clone repeats the count.

The root export is subject to the Blueprint bounds (`MAX_UNITS` 32, `MAX_AGENTS` 64,
`MAX_PROCEDURES` 64, `MAX_DOCUMENT_BYTES` in `src/application/blueprint/parse.rs`). A company whose
root export is refused by a bound cannot be cloned in this plan; the refusal names the bound.
Raising a bound, or cloning by subtree, is a separate decision.

## Implementation order

| Group | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Sandbox company model and authority](01-sandbox-company-model-and-authority.md) | `company_kind`, provenance, reserved slugs, the identity model (operators and stand-ins), parent-derived authority, access-level ceiling, quotas | Current `companies`, `principals`, and `membership_of` |
| [02 — Runtime egress and worker wall](02-runtime-egress-and-worker-wall.md) | Choke-point wall: credential refusal, deny-all destination policy, claim eligibility, effect interception, capacity keyed on the source company, and the CI check that fails on a new outbound path | 01 |
| [03 — Full-company cloning and stubs](03-full-company-cloning-and-stubs.md) | Root Blueprint clone with keyless stubs and stand-ins, the classified Clone Manifest, read-only clone-only extensions, optional knowledge, frozen snapshots, and the measured instantiate/teardown cost | 01–02 and [blueprint-integration-portability](../.archive/blueprint-integration-portability/README.md) |
| [04 — Editing, promotion, and teardown](04-editing-promotion-and-teardown.md) | Normal UI editing with sandbox banner and guards, Blueprint diff → preview → apply promotion with a post-apply fidelity check, teardown and TTL expiry | 02–03 |
| [05 — Integration and verification](05-integration-and-verification.md) | Adversarial egress-escape tests, two-company tenant/access proofs, worker races, clone → edit → promote round trip, final full CI gate | All preceding groups |

Each numbered group is independently verifiable with focused checks. This plan is useful before
[02-company-evals](../02-company-evals/README.md) lands: an admin can clone the setup, try an
organizational change in the UI, and preview and apply the resulting Blueprint diff.

## Decisions from the review

These were checked against the code on 2026-12-04 and are binding for the groups below.

1. **Identity inside a sandbox** ([01B](01-sandbox-company-model-and-authority.md)). The schema
   requires every company to have a root owner who is a real `person` principal at level 9
   (`companies_root_owner_agreement`). So a sandbox has real **operators** (the people allowed to
   work in it) and **stand-ins** (a new principal kind, no user, holding the roles production
   humans hold). Authority to act as an operator is derived from the parent company on every
   request through `membership_of`, the one existing derivation of company authority, so demotion
   or removal on the parent takes effect without any sync.
   *Rejected:* keeping production admins as themselves in the sandbox. Behavior would then depend
   on who happens to be an admin, and scripted decisions would act as real users.
2. **The wall is choke points plus a failing check, not a list of workers**
   ([02](02-runtime-egress-and-worker-wall.md)). About twenty non-test files build network
   clients and several workers are easy to miss; a per-worker filter fails open for the next one.
3. **No simulated time.** The code reads the clock directly in roughly 700 places and the schema
   in roughly 300; there is no clock abstraction. Sandboxes run on wall-clock time. A schedule is
   fired explicitly and runs now. Delay-based escalation, timeouts, and schedule cadence are **not
   testable** in a sandbox, and the documentation says so.
4. **No memory service for sandboxes.** The memory service is external. A sandbox never calls it;
   memory steps resolve against fixtures held in PostgreSQL.
5. **Measure before relying on per-attempt companies** ([03C](03-full-company-cloning-and-stubs.md)).
   Instantiate and teardown cost is measured on a reference company, and the result decides the
   isolation granularity [02-company-evals](../02-company-evals/README.md) uses.

Facts that removed a concern: desk endpoints are namespaced by company id
(`EmailEndpointKey::namespace`), so cloned desks keep their addresses' local parts without
colliding; knowledge embeddings run on a local CPU model, so retrieval needs no network.

## Why a separate prerequisite plan

Closing the gap between the current Blueprint export/apply and a production-safe company clone
touches core runtime invariants:

1. **Every company row today is treated as live production.** Background work (`DeliveryWorker`,
   `NotificationWorker`, `SmtpServer`, `InboundEventWorker`, `ScheduleMaterializerWorker`,
   `WorkflowWorker`, `MessageAdmissionWorker`, `ReplyPublicationWorker`, `MemoryDeliveryWorker`,
   `MemoryLifecycleWorker`, room turns, the attribution worker, the mailbox listener, and the
   tool, integration, and model adapters) has no concept of a zero-egress company.
2. **Blueprints leave things out by design.** `Omission` in
   `src/application/blueprint/document/mod.rs` has twenty variants, and Blueprint apply refuses new
   or changed carried procedures that contain HTTP/MCP operation selections or memory steps. A
   realistic clone must give each omission a stated outcome (see the table above).
   [blueprint-integration-portability](../.archive/blueprint-integration-portability/README.md), which
   lands before group 03, carries HTTP/MCP operation selections, agent HTTP grants, and HTTP/MCP
   binding resources by slug, so only memory steps stay refused and the clone-only class shrinks
   to what the table above lists.
3. **Human principals and restricted data cannot be copied naively.** Copying people would risk
   notifying real users or letting them approve sandbox actions; copying knowledge without
   enforcing the cloner's access level would leak confidential documents inside the company.

## Existing owners and reference guidance

- [Company persistence](../../src/adapters/persistence/company.rs) and
  [company use cases](../../src/application/use_cases/company.rs) own company creation, the
  deletion path (`delete_company_with_cleanup`), and encrypted model connections.
- `membership_of` in the [init schema](../../migrations/20260817000000_init_schema.sql) is the one
  derivation of current company authority; `companies_root_owner_agreement` constrains every
  company's root owner.
- [Blueprint domain, export, plan, and apply](../../src/application/blueprint/) and
  [blueprint ports](../../src/application/ports/blueprint.rs) own root/department setup export,
  diff preview, and idempotent authorized apply.
- [Guarded HTTP](../../src/adapters/guarded_http.rs) and the MCP endpoint policy own outbound
  destination policy; [workflow capacity](../../src/adapters/persistence/workflow/capacity.rs)
  owns the global and per-company run limits.
- [Application worker startup](../../src/main.rs) (`serve`) and
  [WorkflowEngine](../../src/infra/workflow.rs) own the background loops.
- [Access rules and scopes](../.archive/departments/05-scopes/README.md),
  [11-access-rules](../.archive/departments/11-access-rules/README.md), and
  [10-blueprints](../.archive/departments/10-blueprints/README.md) define department/unit scope and
  Blueprint semantics.

Read applicable `AGENTS.md` files and run `trail ask` before exploring source. Record focused
commands, nonzero selected/executed counts, results, and unavailable checks per batch. Every
Markdown file here must appear in `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs`.
