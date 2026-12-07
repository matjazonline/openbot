# Plan coordination: 03-workplace-messaging

- Authority: /Users/mac02/dev/openbot/plan/03-workplace-messaging/COORDINATION.md
- Writer: Root/Author (conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, `/Users/mac02/dev/openbot`)
- Revision: 2

## Plan-wide instructions
- **WM-PWI-001 / r1 (No backward compatibility):** Per `/Users/mac02/dev/openbot/AGENTS.md` and `plan/03-workplace-messaging/README.md`, do not add data backfills, dual reads/writes, legacy decoders, compatibility shims, or staged rollouts for existing data. Schema updates edit `migrations/20260817000000_init_schema.sql` directly and verify against a fresh disposable PostgreSQL database (`SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`).
- **WM-PWI-002 / r1 (Zero protocol leakage & strict layering):** `src/domain/` and `src/application/` must never import Slack, Microsoft Bot Framework, Meta Graph, `axum`, `sqlx`, `reqwest`, `adapters::`, `infra::`, or `tokio::net::`. `src/application/transport/` and `src/application/workflow/` must never import `use_cases::` (enforced by `src/application/transport/dependency_tests.rs` and `scripts/transport-boundary-check.sh`).
- **WM-PWI-003 / r1 (Preserved pre-existing untracked work):** Never touch, stage, or delete `output/website-previews/v2-smb-brand-editorial.png`.
- **WM-PWI-004 / r1 (Shared egress & encryption):** All outbound provider HTTP clients traverse `src/adapters/guarded_http.rs` (`HttpDestinationPolicy`); all installation secrets live in `integration_credentials` sealed with AES-256-GCM `enc:v2` via `src/adapters/persistence/credentials/envelope.rs`.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths | Status |
| --- | --- | --- | --- | --- |
| `p01` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/03-workplace-messaging/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/03-workplace-messaging/phases/p01/docs/HANDOFF.md` | `accepted in phase` (`WM-P01-B1-R2` PASS, digest `6febabd83ab2a6d7d09127210352828a7520bd795d5225e96454ca7090ca74ad`) |
| `p02` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/03-workplace-messaging/phases/p02/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/03-workplace-messaging/phases/p02/docs/HANDOFF.md` | `in progress` |

## Cross-phase notices
### 03WM-C001 / r1
- State: active
- Origin: `p01` (`WM-P01-D1` rev 2, `WM-P01-B1-R2` PASS)
- Targets: `p02`, `p03`, `p04`, `p05`
- Instruction/change: All chat adapters (`Slack`, `MicrosoftTeams`, `WhatsApp`) reuse Phase 01's Chat Transport Kit contracts: (1) `WebhookAdmissionGuard` + `WebhookVerifier` (`src/adapters/http/routes/webhooks/guard.rs`), (2) `ChatHttpClient` (`src/adapters/protocols/chat_kit/http.rs` via `guarded_http::client`), (3) `ChatDeliveryEngine` + `ChatRateLimiter` + `chunk_markdown_message` (`src/application/transport/chat_kit/`), (4) `InteractiveCallbackRouter` + `InteractivePromptDeliveryStore` + binding-attributed notifications (`NewBindingNotificationDelivery`, `InteractiveCardRefreshPayload`), and (5) `BindingAccessGrant` + `IntegrationCredentialKind::{BotAccessToken, WebhookSigningSecret, WebhookVerifyToken, OauthClientSecret}` sealed via `enc:v2`.
- Dependencies/order: Produced by `p01` (`6febabd83ab2a6d7d09127210352828a7520bd795d5225e96454ca7090ca74ad`).
- Evidence/review: `WM-P01-B1-R2-N1` PASS.
- Verification: Adapter-specific focused tests plus `dependency_tests` and `source_modules`.
- Responses:
  - `p02`: acknowledged (`p02/docs/TASK.md`)
  - `p03`: pending
  - `p04`: pending
  - `p05`: pending
