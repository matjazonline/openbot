# Builder-authored YAML procedures

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed plan, 2026-12-05. Nothing in this plan is implemented.

Allow **Agent Builder** (`agent-builder`) to author and update custom workflow YAML v1 procedures
inside unit blueprints — including procedures that call **HTTP** and **MCP** operations — when
explicitly enabled for a company. The **blueprint approval is the single human review**: the
approver sees every agent-authored procedure in full before approving, and an agent's apply never
turns on a desk binding for code it publishes in that apply.

The plan adds an owner-controlled company toggle (`allow_agent_procedures`, off by default),
agent-specific static guardrails on authored YAML, the paused-bindings rule, and a decision page
that shows every carried procedure in full (audit summary, YAML, diff against the live version).

## Dependency

Depends on [blueprint-integration-portability](../blueprint-integration-portability/README.md),
which lands first: HTTP connection slugs, `{http: ...}` agent grants, the `read_unit_blueprint`
connection catalog, `ProcedureSpec.operations`, `BindingSpec.resources`, and saved publish-time
selections. Those fields are what a Builder-authored procedure states its HTTP/MCP operations and
desk slot bindings with, and what the decision page calls out.

## One review gate: the blueprint approval

| Stage | What happens | Can the procedure run? |
| --- | --- | --- |
| 1. `plan_blueprint` | Validates company toggle, unit reach, HTTP/MCP operation selections, agent YAML guardrails, and full workflow compilation. Returns exact compiler diagnostics if invalid. | No (read-only) |
| 2. `apply_blueprint` approval | A person who manages the department reviews the decision page, which shows every carried procedure in full: audit summary (steps, HTTP/MCP operations and access levels, agents invoked, desks called, outbound sends, human gates), full YAML, a diff against the live version, and each binding's resource slots. On approval the apply publishes an ordinary version. A binding the apply creates for it is created **paused**. | Not yet: its new bindings are paused |
| 3. Turn on | A desk manager turns the paused binding on with the binding's existing Activate toggle, or approves a later blueprint that turns it on, whose callouts show the procedure it runs. | Yes |

Why one gate rather than a separate procedure review after the apply:

- **Same people.** The apply runs as the approving person, who must manage the department
  (`blueprint.approver_not_permitted`, `docs/blueprints.md`). A second review would go to the same
  managers.
- **The blind spot is fixed where the decision is made.** Today the decision page shows a carried
  procedure as its byte count. [03A](03-decision-page-review-and-verification.md) shows it in full
  instead, and Approve stays disabled while any carried procedure cannot be shown in full, so
  nothing is approved unseen.
- **Rejection already reaches the Builder.** A rejected blueprint returns the reviewer's feedback
  to the Builder, which proposes again; nothing was published, so there is no pending or rejected
  version to clean up.
- **No new version state.** A published agent-authored version is exactly as runnable as a
  human-published one, through the same binding activation, child pinning, and workflow-tool
  paths. Manual runs, schedules, and messages already start only from active bindings, so a paused
  binding runs nothing and no new execution checks are needed.
- **Consistent with agent tool grants.** An agent's MCP and HTTP grants are already reviewed at
  blueprint approval; procedures now follow the same rule.

**Code change and enablement stay separate actions.** An agent's apply never turns a binding on
for code it publishes in that apply: a new binding to it is created paused, and a paused one stays
paused. A binding that is already live and that the document moves onto the new version stays
live; the decision page names each such desk and the version it leaves, so the approver consents
to that switch explicitly.

## Key design decisions and considerations

1. **Company Settings opt-in (owner-only, default `false`):** Stored on `companies` as
   `allow_agent_procedures boolean NOT NULL DEFAULT false`. Checked at `read_unit_blueprint`,
   `plan_blueprint`, and re-checked inside the company-locked `apply_blueprint` transaction (no
   TOCTOU bypass if an owner turns it off while an approval is pending).
2. **Strict static guardrails on agent-originated YAML:** Even when the company toggle is enabled,
   agent-authored procedure YAML is refused during `plan_blueprint` if it:
   - uses `local_agent.run` (native/local machine execution) — refused by the compiler through the
     refused step kinds an agent's plan compiles with, the mechanism that already refuses steps a
     deployment does not run;
   - uses `agent.run` targeting any agent outside the Builder run's unit subtree, any agent in the
     Builder's own run (`SelfChange`), or any agent holding provisioning tools;
   - updates a procedure that has an active binding on a desk outside the plan's target unit
     subtree (prevents Builder from changing procedures shared with units the approver is not
     reviewing).
3. **Outbound & disclosure visibility (no hidden side effects):** `message.send`, `channel.call`
   (another desk's workflow, run under that desk's run-as identity), `workflow.call`,
   `http.request`, `mcp.call`, absence of `decision.human`, and each bound connection's
   `access_level` are extracted from the compiled bundle and surfaced as mandatory callouts on the
   blueprint decision page. Runtime knowledge-release checks (`knowledge_release.rs`) remain
   unchanged and authoritative.
4. **No enablement in the same apply:** In an agent's plan, a binding whose procedure the same
   plan creates or changes cannot be turned on: omitted `active` defaults to `false`, and explicit
   `active: true` is refused (`blueprint.agent_activation`). Bindings to procedures the plan does
   not change, responders, templates, and every person's own plan keep today's defaults.
5. **Bounded size, cost, and catalog feedback:** Agent blueprints remain bounded by the 64 KiB
   tool-argument limit and `MAX_PLAN_COST`, with explicit per-apply procedure count/size caps that
   also keep every carried procedure small enough for the decision page to show in full.
   `read_unit_blueprint` exposes the connection catalog from the portability plan plus the
   `allow_agent_procedures` flag so Builder never guesses names or schemas.
6. **Clean iteration:** A rejected blueprint publishes nothing; Builder receives the reviewer's
   feedback and proposes again with the same procedure `id`. Updating a procedure it authored
   earlier is an ordinary `UpdateProcedure` reviewed at that blueprint's approval.
7. **Concurrency invariants:** Competing toggle-off vs `apply_blueprint` is serialized under the
   company lock with an explicit competing-claimant database test.

## Plan documents

| # | Document | Scope |
| --- | --- | --- |
| 01 | [01-company-toggle.md](01-company-toggle.md) | `companies.allow_agent_procedures` owner toggle, Company Settings UI, `capabilities` in `read_unit_blueprint` |
| 02 | [02-agent-procedure-guardrails-and-paused-bindings.md](02-agent-procedure-guardrails-and-paused-bindings.md) | Lifting `ProcedureSource` when toggled on, agent YAML static guardrails, paused bindings for code an agent's apply publishes, Agent Builder prompt & workflow grammar guidance |
| 03 | [03-decision-page-review-and-verification.md](03-decision-page-review-and-verification.md) | Blueprint decision page as the procedure review (audit callouts, full YAML, diff, live-desk switches, Approve disabled when a procedure cannot be shown), focused per-batch test families, competing-claimant concurrency suite, and final full-suite gate |

## Verification cadence

- **Per batch:** Run the focused unit and database-backed test families listed in each batch
  (`01`–`03`), verifying nonzero selected/executed test counts (`-- --list` before running).
- **Final gate:** Once all three documents are implemented (on top of the portability plan), run
  the full verification suite in
  [03-decision-page-review-and-verification.md](03-decision-page-review-and-verification.md)
  against a fresh disposable PostgreSQL database (formatting, clippy, offline check, migrations +
  `sqlx prepare --check`, network-isolated full test suite, stack/lease budgets, CSS/JS/browser
  protocol checks, and boundary scripts).
