# Fix connections 02 — Gateway bridges, MCP-directory install and connect cards

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed plan, 2026-12-08. Nothing in it is implemented.

Source: finding 02 #7 in `plan/.archive/fix-commits/02-4db92462-saas-integration-catalog.md`. The user
decided (COORDINATION FC-I2) to wire this code up through a plan rather than inside the fix
phase. Meanwhile, fix-commits p02 corrected the docs so they no longer promise it.

When this plan is done:

- **MCP directory:** a company manager can install a server listed in the MCP directory as a
  disabled connection awaiting tool review, review its tools, and enable the approved ones.
- **Gateway:** a company administrator can connect an external connector gateway, import
  selected gateway actions as HTTP operations, and later disable it and revoke its access.
- **Connect cards:** a workflow that needs a person's account parks on `integration.connected`
  and sends a connect card to that person. Connecting resumes the run. A workflow that needs a
  secret does the same with a secret card.

## What exists, and what is missing

Already in place (all reachable only from tests today):

- `McpDirectoryInstaller::install_pending_review` and `approve_reviewed_tools`
  (`src/adapters/integrations/catalog.rs`).
- `ExternalConnectorGateway`: `discover_actions`, `connect_company_gateway`,
  `import_selected_actions` and `disable_and_revoke_gateway`
  (`src/adapters/integrations/gateways/mod.rs`). Imports build through `HttpOperation::new`
  (fix-commits p02 D1).
- Card specs and renderers:
  - `ConnectAppCardSpec` and `RequestSecretCardSpec`
    (`src/domain/entities/transport/interactive.rs`), whose links are application paths only
    (p02 D2);
  - Slack and Teams renderers that join those paths with `APP_DOMAIN_NAME`;
  - the in-app `render_chat_integration_card`.
- The consent and secret pages, connect-card sessions, and the resume path that posts
  `integration.connected` to a parked run (`src/adapters/http/routes/ui_vault_cards.rs`).

Missing (the defect):

- No route or composition reaches the installer or the gateway, and each carries
  `#[cfg_attr(not(test), expect(dead_code, reason = "… Phase 04"))]`.
- MCP-directory catalog entries render with no install action (`pages/integrations.rs`), so
  setting `MCP_DIRECTORY_URL` only adds entries nobody can install.
- No production step emits a card. Under p02 D2, an agent's message body is never rendered as a
  card, so today a run waiting on `integration.connected` cannot be resumed by anyone.

## Decisions to make first (architecture gate)

1. **Card transport:**
   - A card travels as a structured part of an outbound message or delivery, never as text.
   - The producer is a workflow step, for example `integration.request_connect` with `app`,
     `destination`, an optional `proposal`, and the recipient person. The step:
     - parks the run on `integration.connected`, correlated with the run;
     - emits the card to the person's own conversation (in-app, Slack or Teams) through the
       existing delivery engine.
   - Decide:
     - the step's name and contract;
     - who may be the recipient (only the person whose account is needed);
     - the wait deadline and what happens when it lapses.
2. **Gateway configuration:** the configuration keys, the vault account that holds the gateway
   credential, and whether one gateway or several are allowed per company.
3. **Install authority:**
   - MCP install needs a company manager; gateway connect and disable need a company
     administrator.
   - Approved tools default to require-approval. Reuse the existing tool-review page.

## Steps

1. **MCP-directory install:**
   - A POST route from the catalog entry creates the pending-review connection, and the existing
     review page approves tools.
   - Remove the `expect(dead_code)` attributes.
   - Render the install action only for managers, and only when a directory is configured.
2. **Gateway bridge:**
   - Configuration, and composition in `src/infra/integrations.rs` (register the gateway as a
     catalog source when it is configured).
   - Admin routes for connect, import selected actions, and disable/revoke.
3. **Card producers:**
   - The workflow step from decision 1, its registry entry and its compiler rules.
   - The structured card part on the outbound message path.
   - Rendering in Mailbox and Rooms from the structured part only.
   - Slack and Teams through the existing renderers.
4. **Docs:** restore the claims in `docs/vault-integrations.md` only for what ships, naming the
   real configuration keys (AGENTS.md).

## Verification

- **Route tests:** role checks (a member is refused; a manager installs; only an administrator
  connects or disables a gateway), and company isolation.
- **End-to-end:** a run parks, the card reaches the person in-app and on Slack, they connect,
  and the run resumes once. A second connect does not resume it again.
- **Production composition:** a test asserts the installer, the gateway (when configured) and the
  step are registered.
- No `expect(dead_code)` naming "Phase 04" remains: `trail grep "Phase 04"` finds nothing.
- **Final gate:** fmt, offline compilation, clippy, migrations on a fresh database, and the
  database-backed suite.
