# 05 — Integration, Verification, and Operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Prove zero-trust security, concurrency safety, Blueprint portability, and operator clarity across
the SaaS Integration Catalog and OpenAPI/MCP auto-connectors, then pass the full CI verification
gate.

Depends on Steps [01](01-declarative-oauth-and-connector-registry.md) through
[04](04-in-chat-connect-cards-and-authoring-ui.md).

## Batch 05A — End-to-end and adversarial verification suite

Add integration tests under `src/adapters/persistence/workflow/vault_tests/`:

1. **Zero-trust non-leakage proofs:**
   - Run an end-to-end workflow using HubSpot (OAuth), Stripe (API key), and an imported OpenAPI
     tool -> assert no token, refresh token, or API key appears in agent prompts, thread messages,
     workflow outputs, Blueprint exports, or audit logs.
2. **Hostile OpenAPI & SSRF suite:**
   - Fuzz/test malicious OpenAPI specs with `$ref` loops, header-injection attempts, cross-origin
     `servers` entries, private-IP redirects, and oversized documents; all fail closed with bounded
     CPU/memory.
3. **OAuth refresh & grant-revocation races:**
   - Competing workflow workers hitting an expiring OAuth token simultaneously perform a single
     upstream refresh.
   - Revoking a vault grant concurrently with step execution prevents credential injection and
     surfaces a clean `ConnectAppCard` / refusal.
4. **Blueprint portability & sandbox compatibility:**
   - Export a department using catalog connectors + OpenAPI operations -> import into a second
     company -> verify slots bind cleanly without carrying credentials.
   - Verify all new outbound paths respect `guarded_http` and Plan 01's sandbox zero-egress wall.

## Batch 05B — Documentation, CI inventory, and final full-suite gate

- Update `docs/vault-integrations.md`, `docs/custom_tools.md`, and `docs/deploy.md` (listing only
  env vars read by `src/infra/config.rs`).
- Refresh Trail index (`trail build`) if needed and run `trail check`.
- Run the **final full verification suite** before declaring completion:
  ```sh
  cargo fmt --check
  git diff --check
  python3 scripts/check-integration-docs.py
  ./scripts/check.sh
  ```
  Record exact commands, results, and any unavailable environment prerequisites explicitly.
