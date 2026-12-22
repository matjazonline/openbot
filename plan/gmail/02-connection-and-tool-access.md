# 2. Connect a mailbox and approve the permitted tools

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Depends on** [batch 1](01-connector-and-oauth.md). The same endpoint and capability
restrictions must hold in the catalogue, at authoring time and at dispatch.

## Ordered work

1. **Expose the two Gmail choices** in [Integrations](../../src/adapters/http/pages/integrations/catalog.rs)
   and the private vault. Describe read-only and read-plus-draft access in ordinary language.
   Show unavailable configuration, cancellation, denied permissions and reconnect states.
   Connect through the existing private OAuth flow. An administrator cannot browse someone
   else's accounts or obtain a credential. Keep secrets out of HTML, workflow source and logs.
2. **Create the company connection.** Let an authorised manager create a disabled MCP connection
   for the relevant unit from the built-in Gmail entry. Pin the endpoint from batch 1. Reuse
   existing management and approval controls without requiring a public directory listing.
   Start without tool grants. The account owner reviews the company, destination, account
   and connection revision before consenting. Keep discovery permission separate from
   business calls. A changed destination or revision must invalidate stale consent.
3. **Discover and review.** Reuse authenticated `tools/list` and the existing bounded
   [catalogue and invocation checks](../../src/adapters/integrations/execution/mcp.rs).
   Intersect the app's capabilities with the actual catalogue and the company's approved
   operations. Allow `search_threads`, `get_thread` and `get_message` as reads. Permit
   `create_draft` only as a write for the draft bundle. Treat all other tools as unavailable
   for this connector, including newly discovered ones. Never infer write safety from a
   server annotation. Require explicit review of tool name, schemas, effect and approval
   settings before enabling a connection.
4. **Enforce at use time.** Use the same restrictions for explicit `mcp.call` steps and
   any agent tool selections. Preserve current membership, owner, unit, grant, connection,
   tool version and schema checks. Reject revoked accounts and changed tools before the
   business call. Require fresh review for drift. Keep the existing OAuth renewal and
   cancellation path, including cleanup of failed MCP sessions.
5. **Make the outcome visible.** Show the connected account privately, the approved destination,
   enabled tools and any missing steps appropriate to the viewer. Provide visible progress
   during discovery and actionable errors. Update the connection copy with the behaviour.
   Reuse this flow for Calendar in [batch 4](04-calendar.md). Switch both production
   registrations in batch 5.

## Focused checks

- Use local OAuth and Streamable HTTP fixtures to exercise consent, discovery, approval and
  dispatch. Include an unapproved sender tool, read-only draft attempt, changed schema,
  foreign company, revoked owner and spoofed endpoint. Assert zero business calls on denial.
  Prove discovery alone cannot perform a write.
- Run `cargo test --locked --offline gmail_mcp_`,
  `cargo test --locked --offline integration_portability_` and
  `python3 scripts/integration-boundary.py`. For changed styles regenerate with
  `npm run build:css` and verify with `npm run check:css`.
- Extend the vault browser cases in both themes. Set `VAULT_AUTHORING_BROWSER_FIXTURES`
  to a fresh temporary directory, export it, then run
  `cargo test --locked --offline vault_authoring_picker_is_owner_scoped_and_only_exposes_approved_metadata`
  and `node --test scripts/tests/vault-authoring-browser.mjs`. Also exercise the full
  Integrations page with its actual navigation and permission controls.
