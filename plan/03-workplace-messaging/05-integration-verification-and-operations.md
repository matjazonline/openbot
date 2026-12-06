# 05 — Integration, Verification, and Operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Prove multi-channel correctness across Email, Slack, Microsoft Teams, and WhatsApp end to end,
verify strict tenancy and concurrency guarantees, publish operator documentation, and pass the
repository's full CI verification gate.

Depends on Steps [01](01-chat-transport-kit-and-interactive-cards.md) through
[04](04-whatsapp-business-adapter.md).

## Batch 05A — Cross-transport end-to-end and adversarial tests

Add integration suites under `src/adapters/persistence/transport/` and
`src/adapters/http/routes/webhooks/`:

1. **Multi-transport mirroring without echo loops:**
   - A desk bound simultaneously to Email + Slack + Teams receives a message from Slack ->
     canonical thread records once -> mirrors to Email and Teams -> excludes source Slack binding
     -> provider echoes back on all bindings are ignored with zero secondary runs.
2. **Cross-channel human approval synchronization:**
   - A workflow reaches `decision.human` -> posts interactive prompts to Slack and Teams + `/ui` ->
     reviewer approves from Teams -> workflow resumes -> Slack card updates to decided -> late
     click in Slack returns already-settled without mutating workflow state.
3. **Two-company tenant isolation & access boundary proofs:**
   - Forged `team_id` / `tenant_id` / `phone_number_id` or cross-company `prompt_id` in an
     interactive callback is rejected with zero cross-tenant disclosure.
   - An external Slack/WhatsApp user cannot trigger a members-only desk or settle a decision
     assigned to an internal role.
4. **Competing-claimants concurrency suite:**
   - Multiple `InboundEventWorker` and `DeliveryWorker` instances racing on the same Slack, Teams,
     and WhatsApp bursts enforce fenced leases, per-installation `Retry-After` pacing, and
     exactly-one decision settlement.
5. **Zero-egress compatibility check:**
   - Verify all three new provider HTTP clients traverse `guarded_http` and respect sandbox-company
     egress walls (`plan/01-eval-sandbox-companies`).

## Batch 05B — UI management, operator docs, and final full-suite gate

- Add unified `/ui/integrations/messaging` management pages (installations, channel bindings,
  explicit access-grant confirmation, user identity-linking panel, health/rate-limit diagnostics).
- Update `docs/transport_architecture.md`, `docs/deploy.md` (env keys actually read by
  `src/infra/config.rs` only), and `README.md`.
- Refresh Trail index (`trail build`) if needed and run `trail check`.
- Run the **final full verification suite** before declaring completion:
  ```sh
  cargo fmt --check
  git diff --check
  python3 scripts/check-integration-docs.py
  ./scripts/check.sh
  ```
  Record exact commands, results, and any unavailable environment prerequisites explicitly.
