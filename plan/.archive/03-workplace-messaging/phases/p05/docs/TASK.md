# Phase p05 Task: Integration, Verification, and Operations

- **Plan phase:** `plan/03-workplace-messaging/05-integration-verification-and-operations.md`
- **Coordination revision:** Revision 5 (`plan/03-workplace-messaging/phases/p05/docs/logs/coordination-rev5.md`)
- **Acknowledged notices:** `WM-PWI-001`..`WM-PWI-004`, `03WM-C001` / r1, `03WM-C002` / r1
- **Batch structure:** Single cohesive batch `WM-P05-B1` (Batches 05A + 05B)
- **Reviewer model selection:** `agy usage --json` checked at `p05` boundary (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `52%`, `gemini-5h` = `89%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## Acceptance Criteria

- **05A-1 (Multi-transport mirroring without echo loops):** A desk bound simultaneously to Email + Slack + Teams receives a Slack message -> canonical thread records once -> mirrors to Email and Teams -> excludes source Slack binding -> provider echoes back on all bindings are ignored with zero secondary runs/messages.
- **05A-2 (Cross-channel human approval synchronization):** A workflow reaches `decision.human` -> posts interactive prompts to Slack and Teams + `/ui` -> reviewer approves from Teams -> workflow resumes -> Slack card updates to decided -> late click in Slack returns `already_settled` without mutating workflow state.
- **05A-3 (Two-company tenant isolation & access boundary proofs):** Forged `team_id` / `tenant_id` / `phone_number_id` or cross-company `prompt_id` in interactive callbacks are rejected with zero cross-tenant disclosure; external Slack/WhatsApp users cannot trigger a `Members`-only desk or settle a decision assigned to an internal role.
- **05A-4 (Competing-claimants concurrency suite):** Multiple `InboundEventWorker` and `DeliveryWorker` instances racing on concurrent Slack, Teams, and WhatsApp bursts enforce fenced leases, per-installation `Retry-After` pacing, and exactly-one decision settlement.
- **05A-5 (Zero-egress compatibility check):** All three new provider HTTP clients traverse `ChatHttpClient` -> `guarded_http::client` and fail closed with zero outbound connections under a zero-egress destination policy.
- **05B-1 (Unified `/ui/integrations/messaging` management UI):** Authenticated `/ui/integrations/messaging` workspace showing installations, channel bindings with explicit manager access-grant confirmation, user identity-linking panel (Slack/Teams/WhatsApp), and health/rate-limit diagnostics, strictly CSP-safe (zero inline scripts), escaped against XSS, tenant-isolated, and compatible with `assets/app.css`.
- **05B-2 (Operator documentation):** Update `docs/transport_architecture.md`, `docs/deploy.md` (naming only env keys actually read by code and matching actual startup validation), and `README.md`.
- **05B-3 (Trail & full verification gate):** Run `trail build && trail check`, `cargo fmt --check`, `git diff --check`, `python3 scripts/check-integration-docs.py`, `python3 scripts/integration-boundary.py`, `generated_css_is_current`, fresh-DB migrations + `sqlx prepare --check`, offline `cargo check` + `clippy -D warnings`, full DB-backed test suite + `scripts/stack-budget.sh`, explicitly recording any locally unavailable prerequisites.
