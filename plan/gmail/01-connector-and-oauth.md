# 1. Register Gmail MCP and its OAuth client

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Goal** — establish shared Google MCP client configuration with separate authorisations
for Gmail and Calendar. Build the first registration for Gmail here. Batch 4 adds Calendar
and batch 5 selects both in production.

## Ordered work

1. **Confirm the wire contract.** Start with Google's
   [self-mode toolset](https://developers.google.com/workspace/gmail/api/reference/mcp)
   at `https://gmailmcp.googleapis.com/mcp/v1self`. It includes read and draft tools and is
   designed for clients without interactive MCP form elicitation. Check the actual advertised
   tool names, argument schemas, result shapes and scope requirements against the selected
   endpoint. Use synthetic equivalents in CI. If a required action needs unsupported interactive
   approval, surface that limitation and stop that action. Never silently change endpoints.
2. **Represent an exact MCP destination.** Today
   [ConnectorManifest](../../src/application/integrations/manifests/mod.rs) requires an origin
   without a path, HTTP rules and presets. Add a mutually exclusive MCP transport form that
   uses the existing [AppTransportPolicy::McpEndpoint](../../src/application/integrations/destinations.rs)
   and exact approved destination. Preserve all HTTP validation. Reject mixed transport fields,
   credentials in URLs, query strings, fragments, redirects and alternate paths. Keep endpoint
   validation in both discovery and execution. Do not permit a Gmail token on generic HTTP.
3. **Isolate credentials.** Use a dedicated Google MCP OAuth client for the two agent
   integrations, separate from sign-in. Give each product and capability bundle its own
   app identity and vault grant. Follow
   [IntegrationOAuthConfig](../../src/infra/config.rs) and
   [registry composition](../../src/infra/integrations.rs) with the proposed prefix
   `GOOGLE_MCP`. Read `INTEGRATION_GOOGLE_MCP_CLIENT_ID` and
   `INTEGRATION_GOOGLE_MCP_CLIENT_SECRET` as a pair. Absent means unavailable, partial means a
   startup configuration error. Never fall back to Google login or the HTTP connector client.
   Use provider ID `google` and the existing signed callback flow. Verify callback dispatch
   selects the initiating app and configuration, including when two Google flows overlap.
4. **Configure Google.** Enable the API and MCP service for each product being connected.
   Enable Gmail API and Gmail MCP API for Gmail. See [batch 4](04-calendar.md) for Calendar.
   Create a separate
   Web application OAuth client with **Use this client for an AI-powered agent** selected.
   Register the exact public origin derived from `APP_DOMAIN_NAME` plus
   `/auth/integrations/google/callback`. For local port 3001 this is
   `http://localhost:3001/auth/integrations/google/callback`. Configure consent and a test mailbox.
   Keep the client secret in deployment secrets. Reuse PKCE, verified Google identity,
   offline access, encrypted vault storage, renewal and revocation.
5. **Define two capability bundles.** Retain the identity scopes. Request
   `https://www.googleapis.com/auth/gmail.messages.readonly` for message reads and add
   `https://www.googleapis.com/auth/gmail.drafts.create` for draft creation. Verify both with
   Google before advertising them as working. Reject inadequate or unexpectedly broad grants
   at connect and renewal. Do not substitute `gmail.compose`, `gmail.modify` or `gmail.send`.
   Confirm the same mailbox can hold separate read-only and draft grants without overwriting
   either credential. Do not request Calendar scopes during Gmail consent or accumulate
   previously granted product scopes. Repeat in both connection orders in batch 4.

## Focused checks

- Add `gmail_mcp_` cases for exact endpoint matching, invalid mixed manifests, missing and
  partial configuration, account isolation, callback state mismatch, refused scopes and
  refresh. Include another Google connector and a login-only deployment as controls.
- Run `cargo test --locked --offline gmail_mcp_`,
  `cargo test --locked --offline integration_portability_` and
  `python3 scripts/integration-boundary.py`. Prove registration through production composition
  again after the batch 5 switch. Record live Google checks separately from fixture results.
