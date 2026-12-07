# Phase p03 Handoff: Microsoft Teams Adapter

- **Status:** Accepted in phase (`WM-P03-B1-R2-N1` **PASS**, digest `97f45ce59dc77b04a70be960d83a1aa3673b2331c2af2cd862865ce6dfd3ea14`)
- **Coordination:** Revision 3 (`plan/03-workplace-messaging/phases/p03/docs/logs/coordination-rev3.md`)
- **Active batch:** `WM-P03-B1` (Batches 03A + 03B)
- **Frozen R2 review snapshot:** `97f45ce59dc77b04a70be960d83a1aa3673b2331c2af2cd862865ce6dfd3ea14` (computed via `snapshot.sh plan/03-workplace-messaging/phases/p03/docs`)
- **Evidence bundle:** `plan/03-workplace-messaging/phases/p03/docs/logs/WM-P03-B1-R2.evidence.json`
- **Prior review:** `WM-P03-B1-R1-N1` (`CHANGES REQUESTED`, findings `F1`–`F5`, suggestions `S1`–`S4`)

## R2 Remediation Summary
- **`WM-P03-B1-R1-F1` [High]:** Fail-closed JWT `aud` verification in `src/adapters/http/routes/webhooks/teams.rs` when `config.app_id` is `None` and `installation.metadata["app_id"]` is missing/blank (`401 Unauthorized("missing_pinned_app_id")`), verified by focused test in `teams_adapter_tests.rs`.
- **`WM-P03-B1-R1-F2` [High]:** Strict Entra UUID parsing & lowercase canonicalization (`canonical_teams_tenant_id`) in `connect_installation`, `token_url_for_tenant` (fallible `Result`), `webhooks/teams.rs`, and `TeamsInboundDecoder`; verified with crafted path/query injection refusal and uppercase UUID round-trip test.
- **`WM-P03-B1-R1-F3` [High]:** Token-matched cache eviction (`invalidate_token_if_matches`) in `TeamsBotConnectorClient` plus single refresh-and-retry on HTTP `401` in both `TeamsEgressClient::send_part` and `reconcile_part`; verified with 401 refresh-and-deliver test.
- **`WM-P03-B1-R1-F4` [Medium]:** Mounted authenticated `GET /api/integrations/teams/callback` in `src/adapters/http/routes/teams_oauth.rs` backed by `TeamsInstallationService::verify_admin_consent_callback` enforcing signed state, user match, company admin check, `admin_consent == "True"`, and valid tenant UUID; verified with valid + cross-user + expired + tampered state tests.
- **`WM-P03-B1-R1-F5` [Low]:** Added `validate_teams_jwks_uri` host/scheme/userinfo pinning in `config.rs`/`jwt.rs`, and case-insensitive `<at ...>...</at>` attribute-aware tag stripping in `ingress.rs`; verified with unit tests.
- **`S1`–`S4`:** Preserved Entra `429 Retry-After` via `TeamsApiError::Http`, added `PacingScope::Conversation` for `InteractiveCardRefreshPayload`, hardened `validate_teams_service_url` against leading dots, pre-WHATWG `%2e`/`%2f`/`%5c`/`\` traversal, non-443 ports in production, and IPv6 bracket formatting, and refreshed `Instant::now()` inside `refresh_lock`.

## Verification Summary (`R2`)
- Fresh-DB (`open_bots_p03r2_verify`) migrate + `cargo fmt --check` + `git diff --check` + `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` + `SQLX_OFFLINE=true cargo check --all-targets` + `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings` + `source_modules` (8/8): **PASS** (`logs/p03-r2-build-checks.txt`).
- Focused Teams & boundary tests (`teams_installation_`, `teams_ingress_`, `teams_egress_`, `teams_adaptive_card_`, `teams_service_url_`, `teams_strip_at_`, `dependency_tests`): **14/14 PASS** (`logs/p03-r2-focused-tests.txt`).
- `scripts/transport-boundary-check.sh`: **NOT EXERCISED** (`rg` absent on host PATH; covered by `dependency_tests`).
