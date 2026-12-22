# 5. Replace the Gmail and Calendar HTTP connectors and verify the release

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Depends on** [Gmail](03-read-and-draft.md) and [Calendar](04-calendar.md).
Complete the switch as one change. The
read-and-draft examples replace the earlier HTTP examples. Sending remains a manual action
in Gmail.

## Ordered work

1. **Switch production registration.** Replace the Gmail and Calendar HTTP manifests and presets
   in [the embedded catalogue](../../src/application/integrations/manifests/mod.rs) with the
   two MCP registrations. Wire the configured apps into the vault, Integrations, connect cards,
   credential-source picker and workflow authoring. Remove their HTTP choices, Gmail send grants
   and obsolete registration helpers. Keep shared Google OAuth code and generic transports.
   Check for remaining consumers of `INTEGRATION_GOOGLE_*` before removing unused HTTP
   configuration. Preserve the separate Google login settings.
   Do not reuse existing HTTP grants or reinterpret saved workflow bindings. Set up fresh
   consent and publish the MCP versions.
2. **Retire the two HTTP samples.** Remove `samples/gmail-read-prepare.json` and
   `samples/gmail-reviewed-send.json` once the replacement examples compile. Update their
   consumers in the same change, including the sample harness, registry examples, connection
   cards, browser fixtures and [database-backed Gmail journey](../../src/adapters/persistence/workflow/vault_gmail_journey.rs).
   Search for `gmail-read_only`, `gmail-send_and_write`, `gmail.googleapis.com`,
   `/gmail/v1/`, `google_calendar-read_only`, `google_calendar-events_write`, `/calendar/v3/`
   and both filenames across active code, docs and CI. Distinguish obsolete
   HTTP assertions from unrelated mail parser fixtures and negative tests.
3. **Preserve coverage.** Move generic HTTP, approval, scope isolation and renewal tests
   that relied on either product to suitable existing fixtures. Keep Google login tests
   and adapt the [two-product tests](../../src/adapters/persistence/workflow/vault_tests/manifest_pack_tests.rs)
   to check separate MCP grants. Retain the CI test families in
   [the documentation gate](../../scripts/check-integration-docs.py). Prove that the new
   provider works through production composition, including a login and mailbox with
   different identities. Verify neither credential can bind to HTTP or the other MCP URL.
4. **Update the operator instructions.** Rewrite [Gmail workflows](../../docs/gmail-workflows.md)
   and update [vault integrations](../../docs/vault-integrations.md), [deployment](../../docs/deploy.md),
   `.env.example` and relevant UI copy. Document Calendar setup, availability and event approval
   alongside the new Calendar examples. Document only implemented keys, callback, Google
   setup, scopes, account consent, tool review, sample versus live results, reconnect and
   uncertain-write recovery. Remove stale preview and HTTP-only claims. Do not describe the
   retired reviewed-send path as available.
5. **Run an isolated live check outside CI.** Use a dedicated test mailbox and a synthetic
   conversation. Connect from the deployed UI, approve the selected tools, open the second
   message and create a draft through a published workflow. Inspect Gmail Drafts for the
   correct thread, recipient and body. Confirm the run links to that draft, Sent is unchanged
   and no send operation is selectable. Verify read-only consent refuses creation and
   revocation prevents further access. Run the [Calendar live checks](04-calendar.md)
   separately and then verify the combined scheduling draft without creating an event.
   Record only sanitised outcomes. Report unavailable live checks by product.

## Focused checks

Run these against the integrated production registration with an isolated test database.

```sh
cargo test --locked --offline gmail_mcp_
cargo test --locked --offline calendar_mcp_
cargo test --locked --offline vault_google_e2e_
cargo test --locked --offline integration_portability_
cargo test --locked --offline integration_service_contract_
python3 scripts/integration-boundary.py
python3 scripts/check-integration-docs.py
python3 scripts/workflow-sample-boundary.py
```

Repeat the browser checks from [batch 2](02-connection-and-tool-access.md) after the switch.
Check that a deployment with only Google login credentials cannot connect either MCP app.

## Final gate

Run `./scripts/check.sh` once all batches are integrated. It must cover formatting, locked
offline compilation, fresh migrations, database-backed tests, boundary checks and browsers.
Run `trail build` after the multi-file implementation and `trail check` before review.
Record commands, results, skips and fixes. Rerun affected checks after fixes and repeat the
full suite for cross-cutting changes. Report the live Google result separately. A scripted
sample or local server cannot establish live Gmail interoperability.
