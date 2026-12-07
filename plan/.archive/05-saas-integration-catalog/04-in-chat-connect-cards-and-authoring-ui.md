# 04 — In-Chat Connect Cards and Authoring UI

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Make connecting business apps effortless for non-technical operators through a searchable
`/ui/integrations` catalog, an interactive OpenAPI import review screen, and **in-chat Connect App
& Secret Request cards** that keep credentials completely out of chat history and LLM context.

Depends on Steps [01](01-declarative-oauth-and-connector-registry.md) through
[03](03-openapi-and-graphql-tool-generator.md) (and optionally
[plan/.archive/03-workplace-messaging](../03-workplace-messaging/01-chat-transport-kit-and-interactive-cards.md)
for Slack/Teams rendering).

## Batch 04A — Searchable `/ui/integrations` catalog and OpenAPI import wizard

Build HTMX + daisyUI authoring screens under `src/adapters/http/routes/ui_integrations/` and
`src/adapters/http/pages/integrations/`:

- **Catalog browser (`/ui/integrations`):**
  - Search and filter across categories (Email, Calendar, CRM, Payments, Issue Tracking, Docs,
    MCP Directory, Custom OpenAPI/GraphQL).
  - One-click **Connect** launches the manifest's OAuth flow or renders a clean credential form
    (API key / Bearer token) showing the exact HTTPS origin the credential is locked to before
    saving.
  - Shows active company connections, linked personal vault grants, scope bundles, and per-operation
    **Auto-allow vs. Require approval** switches.
- **OpenAPI / GraphQL import preview:**
  - Paste/upload spec or enter URL -> preview discovered operations grouped by read vs. mutating ->
    checkbox-select operations to import -> verify pinned origin -> commit.

**Focused checks:** `ui_integrations_catalog_` route & authorization tests verifying RBAC (plain
members cannot edit company connections or browse another user's private vault accounts) and clean
HTMX form validation without reflecting submitted secrets back in HTML.

## Batch 04B — In-chat `ConnectAppCard` and protected secret-request flow

Extend `InteractivePrompt` (Plan 03) and the Mailbox/Room `/ui` renderer:

- **In-chat `ConnectAppCard`:**
  - When a workflow or agent needs a configured integration whose credential grant is missing or
    expired, it parks safely and emits a `ConnectAppCard` into the thread (rendered natively in
    `/ui` Mailbox/Rooms and, when Plan 03 is enabled, as a link/button card in Slack/Teams).
  - Clicking **Connect** opens the authenticated OpenBots consent page (`/ui/profile/vault/connect?...`)
    showing the exact company, destination origin, and requested scopes; once granted, the parked
    workflow automatically resumes.
- **Protected API-key / secret request card (`request_secret`):**
  - Mirrors the zero-leak pattern: if an agent needs a user-supplied API key for a specific HTTPS
    origin, it posts a protected card naming the target origin and secret slot; submitting writes
    directly to the encrypted vault via an authenticated HTTPS POST, clears the input immediately,
    and never inserts the secret into chat messages, events, or model history.

**Focused checks:** `connect_card_resume_` and `protected_secret_card_` database-backed tests
confirming parked-workflow resume after OAuth/secret grant and proving the secret string never
appears in `messages`, `workflow_steps`, or `organization_audit_events`.
