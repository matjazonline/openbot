# 03 — Integration and verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [01](01-http-connection-slugs-and-grants.md)–[02](02-blueprint-slot-bindings-and-operations.md).
Proves a person's blueprint carries HTTP/MCP procedures, agent HTTP grants, and per-desk slot
bindings by slug across units and companies, under concurrent change, and runs the final gate.

## Batch 03A — Focused families, end-to-end acceptance, and races

### Focused test families
Record exact commands, nonzero selected/executed test counts (`-- --list` before execution),
results, and any unavailable checks per batch:

| Doc | Focused test families | Additional proof |
| --- | --- | --- |
| 01 | `http_slug_`, `blueprint_http_grant_`, `blueprint_available_http_` | Unique slug DB constraint, competing slug rename race, zero secret leak in `available` |
| 02 | `blueprint_doc_operations_`, `blueprint_doc_resources_`, `blueprint_carried_operations_`, `blueprint_binding_resources_` | Real local HTTP + MCP test servers, multi-desk slot reuse (`stripe-eu` / `stripe-us`), editor-published export, `ON DELETE SET NULL (connection_id)` and soft-deleted MCP export omission, competing connection-move race |

### Integrated end-to-end acceptance (`blueprint_integration_portability_e2e_`)
- Company A with two nested units (`billing`, `support`), two keyed HTTP connections
  (`stripe-eu`, `stripe-us`) with registered operations, and one ready MCP connection (`hubspot`).
- **Editor publish:** a person publishes procedure P in the workflow editor with an HTTP selection
  (`billing` slot) and an MCP selection (`crm` slot), binds it to desk `billing-eu` with
  `stripe-eu`, and grants an agent the `stripe-eu` `invoices.get` HTTP tool.
- **Export:** the `billing` export carries P with `operations`, the binding with `resources`, and
  the agent's `{http: ...}` grant; `omitted` lists no `http_tool` and no `binding_resources`.
- **Reuse:** the person applies the document with a second desk `billing-us` bound to
  `stripe-us`. A message to each desk runs P against its own test server (0 cross hits), with
  one copy of the YAML.
- **Round trip:** export → re-plan produces 0 operations, before and after renaming `stripe-eu`.
- **Another company:** applying the document in company B, whose connections carry the same
  slugs, plans, applies, and runs P against B's test servers.
- **Gone connection:** after `hubspot` is soft-deleted and a new connection takes its slug, export
  leaves P out with `Omission::ProcedureOperation` and does not name the new connection.

### Competing claimants
- Competing HTTP slug renames: exactly one wins on the optimistic revision.
- Slug rename or connection move out of the unit racing `apply_blueprint`: the apply either sees
  the old state and succeeds consistently, or refuses with no partial write.

## Batch 03B — Final full-suite verification gate

Run once 01–02 are integrated against a fresh disposable PostgreSQL database (matching
`.github/workflows/ci.yml`):

- `cargo fmt --all -- --check` and `git diff --check`
- `cargo check --locked --offline --all-targets` and
  `cargo clippy --locked --offline --all-targets -- -D warnings`
- `SQLX_OFFLINE=false cargo sqlx migrate run` and
  `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
- `scripts/test-network-isolation.sh cargo test --locked --offline --all-targets`
- `scripts/test-network-isolation.sh scripts/stack-budget.sh --offline`
- `scripts/test-network-isolation.sh scripts/lease-budget.sh --offline`
- `npm run check:css` (rebuild `assets/app.css` for any new Tailwind classes) and browser protocol
  tests (HTTP connection settings form)
- `python3 scripts/check-integration-docs.py` and all transport/sample/boundary scripts.
- Update `docs/blueprints.md` (the `http` grant, `operations`, and `resources` fields; the
  carried-workflow paragraph, which no longer refuses HTTP/MCP selections; the omission table:
  `http_tool` removed, `binding_resources` narrowed, `procedure_operation` added,
  `http_connection` named by slug) and the HTTP connection settings docs, naming only
  configuration keys the app actually reads; refresh the trail index; keep
  `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs` updated.

## Exit criteria

A person's blueprint carries HTTP/MCP procedures, agent HTTP grants, and per-desk slot bindings
by slug, round-trips with zero operations within and across companies, and the full suite passes.
