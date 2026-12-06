# 03 — Blueprint decision page as the procedure review, and verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [01](01-company-toggle.md)–[02](02-agent-procedure-guardrails-and-paused-bindings.md)
and [blueprint-integration-portability](../blueprint-integration-portability/README.md). Makes the
existing blueprint decision page the one place a person reviews an agent-authored procedure —
eliminating the `{"bytes": n}` blind spot so nothing is approved unseen — and proves the whole
feature end to end under adversarial and concurrent load. There is no separate procedure review
screen or review state ([README](README.md#one-review-gate-the-blueprint-approval)).

## Batch 03A — The blueprint decision page as the procedure review

### Upgrade `preview::callouts` (`src/application/blueprint/preview.rs`)
Stop returning empty callouts for procedures and bindings with resources:

- For `Operation::CreateProcedure` and `Operation::UpdateProcedure`, emit structured callouts from
  `ProcedureAuditSummary` (never raw unparsed YAML):
  - Step kinds used (e.g., `Steps: agent.run, decision.human, http.request, message.reply`)
  - Every HTTP / MCP operation selected with connection slug and connection `access_level`
    (e.g., `HTTP: stripe (L2) → invoices.get`, `MCP: hubspot (L1) → contacts.lookup`)
  - Every agent invoked (by slug)
  - Every desk called with `channel.call`, noting that the called desk's workflow runs under that
    desk's own run-as identity (e.g., `Calls desk legal-review (runs as its own run-as)`)
  - Any `message.send` / `workflow.call` steps
  - Explicit warning callout when `has_human_gate == false` on a procedure that performs outbound
    writes (`http.request`, `mcp.call`, `message.send`, `channel.call`)
  - On agent-originated plans: `New bindings to this procedure start paused; a desk manager turns
    them on after the apply`
- For `Operation::CreateBinding` and `Operation::UpdateBinding`:
  - Call out every bound resource slot (`Slot billing → HTTP stripe-eu (L2)`) alongside `run_as`
    and paused/active state.
  - For a live binding the apply moves onto a new version of a procedure the plan changes (02B),
    a warning callout naming the desk and the version it leaves (`Live desk billing-eu switches
    from version 3 to this change on approval`).
  - For an agent plan that turns on a binding to a procedure it does not change (02B), the
    procedure's audit summary next to the activation.

### Decision page shows every carried procedure in full
- In `provisioning_blueprint_review.rs` and the blueprint approval UI
  (`src/adapters/http/pages/company_departments/blueprint.rs`), render for each
  `CreateProcedure` / `UpdateProcedure`: the audit callouts above, the full YAML source, and, on
  an update, a unified diff against the live published version — shown expanded, not as a byte
  count.
- Extend the existing "too large to show" rule: Approve is disabled while any carried procedure's
  source, diff, or audit cannot be shown in full on the page. The 02A per-procedure byte cap keeps
  agent proposals under that bound.
- Render everything HTML-escaped, with no script injection (remember the hostile-script test guard
  in `src/adapters/http`).

### Focused checks (Batch 03A)
- Preview & review tests (`blueprint_procedure_callouts_`): every HTTP/MCP operation, access level,
  invoked agent, called desk, outbound send, missing human gate, bound resource slot,
  paused-binding notice, and live-desk switch appears in callouts and escaped HTML; the full source
  and update diff render on the decision page; Approve is disabled when a carried procedure cannot
  be shown in full; hostile `<script>` payloads inside procedure titles/YAML are strictly escaped.
- Browser protocol fixture for the decision page with a carried procedure (expanded source and
  diff, Approve enabled/disabled states).

## Batch 03B — End-to-end acceptance, concurrency races, and final full-suite gate

### Focused test families across the whole plan
Record exact commands, nonzero selected/executed test counts (`-- --list` before execution),
results, and any unavailable checks per batch:

| Doc | Focused test families | Additional proof |
| --- | --- | --- |
| 01 | `company_agent_procedures_toggle_` | Owner-only toggle, live value in `read_unit_blueprint` |
| 02 | `blueprint_agent_procedure_rules_`, `blueprint_agent_activation_`, `builder_authored_procedure_runtime_` | `local_agent.run` refused by the compiler for agents only, Builder self-call / out-of-unit agent / outside-subtree procedure update refused, `channel.call` in the audit, agent apply cannot turn on code it publishes, competing toggle-off vs `apply_blueprint` |
| 03 | `blueprint_procedure_callouts_`, `builder_procedure_e2e_` | Escaped HTML / hostile script guard, decision-page browser protocol fixture, Approve disabled when a procedure cannot be shown, full Builder chat → blueprint approval → turn on → live HTTP/MCP execution |

### Integrated end-to-end acceptance (`builder_procedure_e2e_`)
- Fresh company with two nested units (`billing`, `support`), two keyed HTTP connections
  (`stripe-eu`, `stripe-us`) with registered operations, one ready MCP connection (`hubspot`), and
  Agent Builder placed at root.
- **Default-off check:** Builder attempts to plan a blueprint carrying a procedure → refused with
  `blueprint.procedure_source`.
- **Owner enables toggle** in Company Settings → `read_unit_blueprint` now reports
  `allow_agent_procedures: true` plus `http_connections` and `mcp_connections` slugs.
- **Builder proposes a slot-based procedure** calling HTTP (`billing` slot) and MCP (`crm` slot),
  bound to two desks (`billing-eu` with `stripe-eu`, `billing-us` with `stripe-us`), with `active`
  unstated.
- **Approver reviews the decision page:** full YAML, audit callouts (HTTP/MCP operations, access
  levels, agents, slots), and the paused-binding notice. Approves → the procedure is published and
  both bindings are paused. Messages sent to `billing-eu` produce **0 runs** and **0 HTTP/MCP
  hits**.
- **Desk manager turns `billing-eu` on** with the binding's Activate toggle.
- **Live execution:** Message to `billing-eu` runs the procedure and hits `stripe-eu` and `hubspot`
  (0 hits to `stripe-us`); export → re-plan produces 0 operations.
- **Builder proposes an update** to the same procedure: the decision page shows the diff and
  `Live desk billing-eu switches from version 1`; after approval `billing-eu` runs the new version
  and `billing-us` stays paused.
- **Rejected proposal:** the reviewer rejects a further change with feedback → nothing is
  published, Builder receives the feedback, and a revised proposal with the same procedure `id`
  plans as an `UpdateProcedure`.
- **Owner turns toggle back off:** `billing-eu` continues working, while any new agent-authored
  procedure proposal is refused again.

### Final full-suite verification gate
Run once all three documents are integrated (on top of the portability plan) against a fresh
disposable PostgreSQL database (matching `.github/workflows/ci.yml`):

- `cargo fmt --all -- --check` and `git diff --check`
- `cargo check --locked --offline --all-targets` and
  `cargo clippy --locked --offline --all-targets -- -D warnings`
- `SQLX_OFFLINE=false cargo sqlx migrate run` and
  `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
- `scripts/test-network-isolation.sh cargo test --locked --offline --all-targets`
- `scripts/test-network-isolation.sh scripts/stack-budget.sh --offline`
- `scripts/test-network-isolation.sh scripts/lease-budget.sh --offline`
- `npm run check:css` (rebuild `assets/app.css` for any new Tailwind classes) and browser protocol
  tests (including the decision-page fixture)
- `python3 scripts/check-integration-docs.py` and all transport/sample/boundary scripts.
- Update `docs/` for `allow_agent_procedures`, procedure review on the blueprint decision page,
  paused bindings for agent-authored procedures, `local_agent.run` refused in an agent's
  blueprint, and the new `blueprint.agent_activation` refusal code (naming only configuration keys
  the app actually reads), refresh the trail index, and keep `NO_BACKWARD_COMPATIBILITY_NOTES` in
  `src/main.rs` updated.

## Exit criteria

Companies that opt in can let Agent Builder create full slot-based YAML procedures wired to HTTP
and MCP connections by slug. Every agent-authored procedure is shown in full to the person who
approves its blueprint, no agent's apply turns on a binding for code it publishes, and the entire
pipeline passes all focused, concurrent, and full-suite CI gates.
