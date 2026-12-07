# Portable HTTP and MCP integrations in blueprints

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed plan, 2026-12-05. Nothing in this plan is implemented. Split out of
[builder-workflow](../builder-workflow/README.md), which depends on it.

Let a Blueprint carry, by slug, everything a desk needs to run a procedure that calls HTTP or MCP
operations:

- HTTP connections get company-unique slugs (matching MCP connections).
- Agents' HTTP tool grants travel as `{http: {connection: <slug>, operation: <name>}}`.
- Carried procedures state their publish-time operation selections (`ProcedureSpec.operations`),
  and bindings state their runtime slot map (`BindingSpec.resources`).
- Export → plan → apply round-trips with zero operations, closing `Omission::HttpTool` and the
  HTTP/MCP cases of `Omission::BindingResources`.

This is useful on its own: a person's blueprint carries HTTP/MCP procedures between units and
companies, and sandbox clones carry them as promotable setup
([01-eval-sandbox-companies](../../01-eval-sandbox-companies/README.md)). Agent-authored procedures
([builder-workflow](../builder-workflow/README.md)) build on these fields.

## Why slot-based YAML + slug bindings (Option 1)

OpenBot workflows already separate abstract resource slots (`resources: [{slot, kind}]`) from live
connections at two boundaries:

- **Publish time:** `HttpPublicationSelection` and `McpPublicationSelection`
  (`src/adapters/persistence/workflow/http_publication.rs`, `mcp_publication.rs`) map
  `(slot, operation)` to a live connection so compilation freezes the operation's input/output
  schema and policy `ToolSnapshot` into the immutable `workflow_versions` bundle.
- **Bind time:** `BindingConfiguration.resources`
  (`src/application/workflow/binding/mod.rs`) maps each workflow `slot` to the live connection used
  at runtime.

Keeping workflow YAML slot-based and carrying slug bindings in the blueprint (rather than
hardcoding connection slugs inside workflow YAML):

- preserves **reusability** (one procedure can bind to `stripe-eu` on one desk and `stripe-us` on
  another without editing YAML);
- makes **security review structured** (`operations` and `resources` are first-class blueprint
  fields that `preview::callouts` and `agent_rules` inspect directly);
- fits the existing `ToolPublicationDirectory` and `BindingConfiguration` contracts with no
  workflow-runtime redesign; and
- also unlocks `{http: ...}` grants on `AgentSpec.tools`.

## Coordination with other plans

- **Lands before [01-eval-sandbox-companies](../../01-eval-sandbox-companies/README.md) group 03.**
  With this plan in place, agent HTTP tool grants, HTTP/MCP binding resources, and carried
  procedures with HTTP/MCP operations are *promotable* setup in a clone rather than clone-only, and
  keyless stubs copy each production connection's slug, so cloned and promoted documents name the
  same connections. The sandbox plan's class table (README), omission outcomes and clone-only batch
  (03), and read-only list (04) already state this. Why first: this plan is smaller, does not depend
  on the sandbox, and spares the sandbox clone-mode exceptions for HTTP/MCP procedures that this
  plan would then remove.
- **Lands before [builder-workflow](../builder-workflow/README.md),** which adds the company
  toggle, agent guardrails, and decision-page review for agent-authored procedures on top of these
  fields.

## Plan documents

| # | Document | Scope |
| --- | --- | --- |
| 01 | [01-http-connection-slugs-and-grants.md](01-http-connection-slugs-and-grants.md) | `workflow_http_connections.slug`, HTTP Settings UI/API, `{http: ...}` agent tool grants, `read_unit_blueprint` connection catalog |
| 02 | [02-blueprint-slot-bindings-and-operations.md](02-blueprint-slot-bindings-and-operations.md) | `ProcedureSpec.operations`, `BindingSpec.resources`, publish-time capture by slug, selections saved by the shared publish path (connection `ON DELETE SET NULL`), lossless export |
| 03 | [03-integration-and-verification.md](03-integration-and-verification.md) | Focused test families, end-to-end acceptance across units and companies, competing-claimant races, final full-suite gate |

## Verification cadence

- **Per batch:** Run the focused unit and database-backed test families listed in each batch,
  verifying nonzero selected/executed test counts (`-- --list` before running).
- **Final gate:** Once 01–02 are implemented, run the full verification suite in
  [03-integration-and-verification.md](03-integration-and-verification.md) against a fresh
  disposable PostgreSQL database.
