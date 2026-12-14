# Task: Fix Connections p01 — Chat approval cards and agent replies on Slack, Teams and WhatsApp

## Identity & Settings

- **Phase ID:** `p01` (prefix `FXC-P01`)
- **Workflow:** `implement-neon-reviewed-2-4`
- **Skill directory:** `/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/fix-connections/phases/p01/docs`
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/fix-connections/COORDINATION.md` (last checked rev `1`; applicable notices: `FXC-I1 / r1`–`FXC-I5 / r1`)
- **Original requirements:** `/Users/mac02/dev/openbot/plan/fix-connections/01-chat-approval-cards-and-agent-replies.md`
- **Applicable instructions:** `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/infra/AGENTS.md`
- **Root / Author (A):** conversation `9b64306d-15ae-418f-81ca-6bb20e0656e9`, Gemini 4 Neon (High) (`gemini-4-neon-high`, confirmed by session metadata)
- **Reviewer (B):** conversation `7a9a93a8-cb53-4e74-b72e-98b9e76eb25c` (`TypeName: "reviewer"`, `Model: "inherit"`, `gemini-4-neon-high`) — Opus 5.5 quota checked via `agy usage --json` on 2026-12-13 (`3p-weekly: 0%`, `3p-5h: disabled`, resets `2026-12-20T09:31:20Z`; `gemini-weekly: 77%`, `gemini-5h: 47%`) → pre-authorized fallback.
- **Context handling:** Antigravity host-default auto-compaction in effect (no 75% override); durable checkpoints maintained at every boundary.
- **Worktree & branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit:** `72906233e222efa00880cb93fe84410e3c025032`
- **Preserved pre-existing changes:** untracked `.trail/learnings/2026-12-12-gate-and-review-rework-in-the-mac02.md`
- **Snapshot exclusions:** `plan/fix-connections/phases/p01/docs` and `plan/fix-connections/COORDINATION.md`
- **Resources:** author DB `openbot_fxc_p01_author`, reviewer DB `openbot_fxc_p01_review` (local PostgreSQL 18.7)
- **Prerequisites:** `plan/.archive/fix-commits` p01 (commit `146674a6`): `map_delivered_key_on`, attribution/escaping, leased chat reconciler, retryable pre-send error classification, `teams-personal:{conv}:{act}` keys.
- **Status:** `accepted` (`FXC-P01-B1-R2` PASS + `FXC-P01-B2-R2` PASS, final snapshot digest `1285b2cc966c095e147d7ee8e030a20d94cd1993903d29741ea4e0513a4e2328`; Reviewer B killed at phase boundary)
- **Next action:** Complete (full repository verification suite runs at plan completion after p02 and p03).

## Batch Plan

- **Architecture Gate (`FXC-P01-G1`, decision revision `r2`):** Gates all 6 decisions (D1–D6) for both B1 and B2 in one pass.
- **B1 — Approval cards, recording, unlinked hint, and Slack modal** (D1, D2, D5, D6):
  - Decision-park card producer (`park_on` / `write_park_on` + `DecisionNotices::compose_chat_card`) + `message_delivery_interactive_prompts` table with composite delivery FK.
  - Recording `interactive_prompt_deliveries` in `complete_part` and `settle_unknown_part` when part `0` is delivered (with Teams personal-chat activity ID stripping on card refresh).
  - Unlinked-actor hint across Slack (`response_url` ephemeral with strict host validation), Teams (synchronous `invoke` response message), and WhatsApp (durable `SendText` reply through `CustomerCareWindowGuard`), plus shared `delivery_wakeups` wired into both `DeliveryWorker` and `InboundEventWorker`.
  - Slack `opens_modal` → `views.open` (`render_request_changes_modal`) for verified linked `person` users, `UnlinkedActor` hint for unlinked users, terminal classification of `views.open` errors (`expired_trigger_id`, `invalid_trigger_id`, `trigger_exchanged`, `view_too_large`), `InboundEventIgnoreReason::ModalOpened`, and link-code burning on modal `note` (and Teams `openbot_note`).
- **B2 — Chat reply route, placement, WhatsApp egress, and docs** (D3, D4):
  - `RouteTarget::ReplyChat` in `reply_target_on`, `MessagePlanner::plan_chat`, `channel_reply_completion.rs`, `channel_reply_publish_plan.rs`, `channel_reply_delivery.rs` (carrying `delivery.transport` instead of literal `Email`), `message_receipts.rs::run_admission_on`, `message_writer.rs`, and SQL guards (`workflow_message_destinations`, `channel_reply_proposals`, `require_channel_reply_proposal_links`, `channel_reply_publication_matches`).
  - Shared outbound thread placement (`ExternalCorrelationStore::outbound_thread_placement` + pure `derive_outbound_thread_key`) used by replies (`MessagePlanner::plan_chat`), cards (`park_on`), and cross-transport mirrors (`plan_binding_mirrors`), plus Teams `teams-personal:` stripping for `replyToId`.
  - Docs update (`README.md`, `docs/transport_architecture.md`) matching enforced behavior, and `.sqlx/` regeneration.

---

## Gated Decisions (Revision `r2`, `FXC-P01-G1`)

> **Changes in `r2` (resolving `FXC-P01-G1-F1`–`F6` and adopting `S1`–`S2`):**
> - `F1` (D1): Omit `proposal` payload from chat cards (matching `DecisionNotices::compose` confidentiality bounds), emit full `{public_base_url}/ui/workflow-decisions/{decision}` link in `summary_markdown`, suppress chat cards when `workflow_runs.delivery_policy = 'in_app_only'`, and load `NoticeContext` + `choices` + `feedback_required` for BOTH `PreparedReviewers::Synchronous` and `PreparedReviewers::Follow`.
> - `F2` (D3/D4): Keep mutable `external_thread_key` OUT of `RouteTarget::ReplyChat` (`route_snapshot`) and resolve it at planning time in `MessagePlanner::plan_chat` via `ExternalCorrelationStore::outbound_thread_placement` (so `channel_reply_publish_authority::validate_on`'s strict JSON equality never revokes replies if `external_threads` changes); explicitly update `channel_reply_publish_plan::matches` L48–49 for `RouteCheck::ChatSource` on both `Deliver` and `InAppOnly`; add room exclusion + `installation_id` + `external_endpoint_key` + `conversation_kind` checks to `require_channel_reply_proposal_links`; explicitly pin `delivery.source_binding_id`/`destination_binding_id`/`transport` to `proposal.route_snapshot` in `channel_reply_publication_matches`; and add active-binding admission check in `message_receipts.rs::run_admission_on` for explicit chat `message.reply`.
> - `F3` (D2): Add `UNIQUE (company_id, id, destination_binding_id, transport)` on `message_deliveries` and enforce a single composite FK `(company_id, delivery_id, binding_id, transport) REFERENCES message_deliveries(company_id, id, destination_binding_id, transport) ON DELETE CASCADE` on `message_delivery_interactive_prompts`; retrieve `part_index` via `RETURNING part.part_index` in `complete_part` and select `part_index` + `RETURNING provider_message_key` in `settle_unknown_part`.
> - `F4` (D5/D6): Require `principal.kind == PrincipalKind::Person && principal.user_id.is_some()` via shared helper `is_verified_linked_person` in both Teams invoke and Slack `opens_modal` checks (matching `settle_callback`); reject missing/invalid `from.aadObjectId` on Teams `adaptiveCard/action` invokes with `WebhookRejection::bad_request("invalid_actor_identity")` before inbox admission.
> - `F5` (D6): Add `expired_trigger_id`, `invalid_trigger_id`, `trigger_exchanged`, and `view_too_large` to `classify_slack_error`'s terminal `SlackApiError::InvalidPayload` arm and define the full `SlackApiError` → `InboundEventDecodeOutcome` mapping for `views_open` (including `Ambiguous` → `Terminal`).
> - `F6` (D5): Wire a shared `delivery_wakeups: Arc<tokio::sync::Notify>` into BOTH `DeliveryWorker` (`with_wakeups`, awaited in `tokio::select!` when `pause > Duration::ZERO`) and `InboundEventWorker` in `src/infra/setup.rs` / `workers.rs` / `inbound.rs`.
> - `S1` & `S2`: Exact `hooks.slack.com` host check (no userinfo/fragment/suffix spoofing); non-optional modal deps on `SlackInboundDecoder`; builder `.with_window_store(...)` on `WhatsAppInboundDecoder`; expose `outbound_thread_placement` on `ExternalCorrelationStore`; document shared `prompt_id` in AC7.

### D1 — Where a `decision.human` approval card goes
- **Decision:** When `park_on` parks a `decision.human` step (for BOTH `PreparedReviewers::Synchronous` and `PreparedReviewers::Follow`), load `NoticeContext` (`company_id`, `title`, `company_label`, `correlation_id`, `delivery_policy`, `channel_id`, `principal_id`, `thread_id`, `root_run_id`) in `park_on` before `prepare_reviewers_on` (reusing it for email notices and chat card composition).
  - Extend `DecisionSpecification` (`src/application/workflow/decisions.rs:L260-266`) to carry `choices: Vec<String>` (from `step.routes` `Routes::Choices`) and `feedback_required: Vec<String>` (from `step.inputs.get("feedback_required")` / `activation.inputs.get("feedback_required")`), so both `Synchronous` and `Follow` parks have the step's exact choices and feedback requirements.
  - **Suppression rules (emit NO chat card, only today's email notices):**
    1. `run.delivery_policy == "in_app_only"` (simulation/test mode never emits external chat cards).
    2. The run's target is a **room** (`channels.kind = 'room'`).
    3. The run has no trigger message (schedule, webhook, change-watcher, manual start) — resolved via the same lookup `decisions/read.rs:L73-86` uses (`enclosing_call_source_on(tx, company, scope.run)` or else `workflow_message_intent_bindings` → `workflow_message_intents.message_id` for `root_run_id`).
    4. The trigger message has no active mapped **chat** binding in `external_messages` JOIN `channel_bindings` (using `active_binding_select()`, `transport IN ('slack', 'microsoft_teams', 'whatsapp')`, matching the run's `channel_id` / `principal_id`).
  - Otherwise, resolve outbound thread placement (D4) on `(company_id, binding, thread_id)`, compose ONE `NewBindingNotificationDelivery` (`purpose = 'notification'`, `message_id = NULL`, `source_binding_id = NULL`, `destination_binding_id = binding.id`) with a `ChatDeliveryContext` carrying `interactive_prompt: Some(prompt)` and `external_thread_key` from D4, using idempotency key `notification:workflow-decision:{decision}:card:{binding.id}`, and enqueue it in `write_park_on` via `insert_binding_notification_delivery_on` alongside the `message_delivery_interactive_prompts` row (D2).
- **Prompt contents (confidentiality-preserving):**
  - `InteractivePromptKind::HumanDecision`, `prompt_id = InteractivePromptId::random()`.
  - `title`: `"{workflow_title} / {step}"` (bounded to `MAX_INTERACTIVE_TITLE_BYTES`).
  - `summary_markdown`: **NEVER embeds `proposal` payload** (preventing `INTERNAL`/`CONFIDENTIAL` leaks across `workflow_runs.content_level` to unlinked/lower-clearance chat readers, matching `DecisionNotices::compose` at `src/application/workflow/decisions.rs:L386-393`). Contains non-disclosing review notice text with the full URL `{self.public_base_url}/ui/workflow-decisions/{decision}`:
    `"A workflow decision is waiting for your review in {company_label}.\n\nDeadline: {deadline}\nDecision: {decision}\n\nOpen it: {public_base_url}/ui/workflow-decisions/{decision}"`.
  - `metadata`: `Decision`, `Step`, `Deadline`.
  - `decision_binding`: `Some(InteractiveDecisionBinding { decision_id, expected_revision: 1, expected_artifact: proposal_digest })`.
  - `actions`: from `spec.choices` (up to `MAX_INTERACTIVE_ACTIONS` = 5; `approve` → Primary, `reject` → Danger, others → Secondary; `confirm_required = true` when the choice is in `spec.feedback_required` or equals `"request_changes"` so Slack renders `opens_modal: true`). WhatsApp renderer truncates to at most 3 buttons / 20-char titles as already implemented.
- **Invariants & failure modes:**
  - Card rendering is pure and I/O-free (`DecisionNotices::compose_chat_card`). If a chat binding exists but rendering fails (e.g., renderer not registered in an email-only test harness, or WhatsApp missing `external_thread_key`), log a warning and proceed with email notices rather than failing `decision.human` park as `reviewer_unavailable`. In production (`src/infra/setup/mail.rs`), all 4 renderers are always registered, and card creation is atomic with `workflow_decisions` insertion in `write_park_on`.
  - Never broadcasts to sibling bindings of the desk. Does not interfere with `workflow_decision_reviewers.notice_delivery_id` provenance triggers.

### D2 — Recording a posted card on part completion
- **Decision:**
  - In `migrations/20260817000000_init_schema.sql`:
    - Add `CONSTRAINT message_deliveries_company_id_dest_transport_key UNIQUE (company_id, id, destination_binding_id, transport)` on `public.message_deliveries` (allows multiple rows with `destination_binding_id IS NULL` while enforcing uniqueness on binding deliveries and enabling a single composite FK).
    - Add table `public.message_delivery_interactive_prompts`:
      - Columns: `delivery_id uuid PRIMARY KEY`, `company_id uuid NOT NULL`, `prompt_id uuid NOT NULL`, `binding_id uuid NOT NULL`, `transport text NOT NULL`, `prompt_kind text NOT NULL`, `decision_id uuid`, `expected_revision bigint`, `expected_artifact text`, `external_thread_key text`, `created_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP`.
      - CHECK constraints matching `interactive_prompt_deliveries` (`transport`, `prompt_kind`, `decision_binding_check`, `thread_key_check`).
      - Composite FKs:
        - `CONSTRAINT message_delivery_interactive_prompts_delivery_fk FOREIGN KEY (company_id, delivery_id, binding_id, transport) REFERENCES public.message_deliveries(company_id, id, destination_binding_id, transport) ON DELETE CASCADE` (proves binding and transport agree with the delivery row at the DB boundary).
        - `CONSTRAINT message_delivery_interactive_prompts_binding_fk FOREIGN KEY (company_id, binding_id, transport) REFERENCES public.channel_bindings(company_id, id, transport) ON DELETE CASCADE`.
        - `CONSTRAINT message_delivery_interactive_prompts_decision_fk FOREIGN KEY (company_id, decision_id) REFERENCES public.workflow_decisions(company_id, id) ON DELETE CASCADE`.
  - Written in `write_park_on` right after `insert_binding_notification_delivery_on` returns `DeliveryCreation::Created(_)`.
  - Add `pub(super) async fn record_prompt_delivery_on(tx: &mut Transaction<'_, Postgres>, delivery_id: Uuid, key: &ExternalMessageKey) -> AppResult<()>` in `src/adapters/persistence/delivery/queue.rs` inserting into `interactive_prompt_deliveries` from `message_delivery_interactive_prompts` with `ON CONFLICT (company_id, prompt_id, binding_id) DO NOTHING`.
  - Call sites (every writer of `message_delivery_parts.status = 'delivered'`):
    1. `PostgresPersistence::complete_part` (`src/adapters/persistence/delivery/queue.rs`): add `RETURNING part.part_index` to the `UPDATE message_delivery_parts` statement (`fetch_optional`); when `Some(part_index)` is returned, `transition.status == DeliveryPartStatus::Delivered`, `part_index == 0`, and `transition.provider_key` is `Some(key)`, call `record_prompt_delivery_on(&mut tx, result.fence.row.as_uuid(), key).await?` right beside `map_delivered_key_on`.
    2. `PostgresPersistence::settle_unknown_part` (`src/adapters/persistence/delivery/reconcile.rs`): select `part_index` on `LockedPart`, add `RETURNING provider_message_key` to the `ConfirmedDelivered` `UPDATE message_delivery_parts` statement, resolve the effective `ExternalMessageKey` from the returned column (covering both `Some(key)` and `None` when a key was already stored on the part), and call `map_delivered_key_on` + (when `target_part.part_index == 0`) `record_prompt_delivery_on(&mut tx, delivery_id.as_uuid(), &effective_key).await?`.
  - **Teams personal-chat refresh key:** Add shared helper `pub(crate) fn teams_activity_id<'a>(conversation_id: &str, raw_key: &'a str) -> &'a str` in `src/adapters/protocols/teams/ingress.rs` (stripping exact `teams-personal:{conversation_id}:` prefix, safe when `conversation_id` contains colons). Call it in `TeamsRenderer::render` (`reply_to_id` and `UpdateActivity.activity_id`) and `TeamsEgressClient::resolve_wire_payload` (`UpdateActivity.activity_id`).
- **Invariants & failure modes:**
  - If part 0 ends `dead` or `outcome_unknown` reconciled as `ConfirmedNotApplied`, `record_prompt_delivery_on` is never called → zero row in `interactive_prompt_deliveries`, email notices remain untouched.
  - Lock ordering (`message_deliveries` → `message_delivery_parts` → `interactive_prompt_deliveries` insert; never locks `workflow_decisions` for update) prevents deadlock with `submit_on_typed` / `settle_callback`.
  - If decision was settled via email while card delivery was in flight, `interactive_prompt_deliveries` records `active` and any subsequent card click hits `DecisionSubmitFailure::Closed` → refreshes the card to closed without double-settling.

### D3 — Chat reply route (`RouteTarget::ReplyChat`) and `MessagePlanner::plan_chat`
- **Decision:** Add variant `RouteTarget::ReplyChat` to `src/application/workflow/message.rs` containing ONLY **immutable** source-route facts (no mutable `external_thread_key` in `route_snapshot`, so `channel_reply_publish_authority::validate_on`'s strict JSON equality `serde_json::to_value(current_route) == row.route_snapshot` stays stable across publication and every `begin_part`):
  ```rust
  ReplyChat {
      source: CanonicalMessageId,
      thread: Uuid,
      target: AddressTarget,
      transport: TransportKind,
      binding_id: ChannelBindingId,
      installation_id: InstallationId,
      external_endpoint_key: ExternalEndpointKey,
      reply_to_message_key: ExternalMessageKey,
      conversation_kind: Option<ExternalConversationKind>,
  }
  ```
  - **Resolution in `reply_target_on` (`src/adapters/persistence/workflow/message.rs`):**
    - After existing `RoomReplyEmail` and `ReplyInternal` branches (rooms stay internal/room-email; `internal_only` stays `ReplyInternal`), when `facts.direction == "inbound"` and `facts.audience == "external_conversation"`:
      - If `facts.rfc_message_id` and `facts.sender` are `Some`, return `RouteTarget::ReplyEmail` (unchanged).
      - Else query the source message's earliest mapped chat binding from `external_messages` JOIN `channel_bindings` (using `active_binding_select()`, `transport IN ('slack', 'microsoft_teams', 'whatsapp')`, matching `company_id`, `channel_id IS NOT DISTINCT FROM`, `principal_id IS NOT DISTINCT FROM`, ordered `external_messages.created_at ASC, external_messages.id ASC LIMIT 1`). Require `installation_id` present.
      - Return `RouteTarget::ReplyChat { source, thread, target, transport, binding_id, installation_id, external_endpoint_key, reply_to_message_key, conversation_kind }`.
  - **Planning in `MessagePlanner::plan` / `plan_chat` (`src/application/workflow/message_planner.rs`):**
    - `MessagePlanner` holds `correlation: Arc<dyn ExternalCorrelationStore>` (non-optional, wired in `WorkflowEngine::new` and tests).
    - When `routes.delivery_policy == DeliveryPolicy::InAppOnly`: publish in-app (`MessageAudience::InternalOnly`, `ThreadEntryKind::Conversation`, `delivery: None`, `MessageCorrelation::Internal`, `check: RouteCheck::ChatSource { source, thread, target, binding_id, transport }`), matching `ReplyEmail`.
    - When `routes.delivery_policy == DeliveryPolicy::Deliver`:
      - Resolve `external_thread_key` at planning time via `self.correlation.outbound_thread_placement(identity.company.as_uuid(), *binding_id, *thread).await?` fed into `derive_outbound_thread_key(...)` (D4). (For WhatsApp, `external_threads` holds the customer's E.164 `wa_id`, required by `WhatsAppRenderer::render`.)
      - Build `ChatDeliveryContext` (`interactive_prompt: None`, `card_refresh: None`, `author_label: None`, `external_thread_key`, `reply_to_message_key: Some(reply_to_message_key.clone())`, `conversation_kind`).
      - Call `self.composer.compose(DeliveryRequest { purpose: DeliveryPurpose::WorkflowReply, ... })`.
      - Build `MessageWrite` with `MessageAudience::ExternalConversation`, `ThreadEntryKind::Conversation`, `MessageCorrelation::Internal` (provider key mapped on `complete_part` via `map_delivered_key_on`), `recipient: None`, `check: RouteCheck::ChatSource { source, thread, target, binding_id, transport }`.
  - **Recheck, publish-plan matching, and delivery admission:**
    - `channel_reply_completion.rs::project_on` (L320): add `RouteTarget::ReplyChat { .. } => None` for email `address`.
    - `channel_reply_publish_plan.rs`:
      - Extend `FinalRoute` with `chat: Option<ChatFinalRoute>` (`binding_id`, `transport`).
      - Explicitly update `matches()` L48–49 to verify `RouteCheck::Source { source, thread, target }` for email/internal routes AND `RouteCheck::ChatSource { source, thread, target, binding_id, transport }` for chat routes (on BOTH `Deliver` and `InAppOnly`!).
      - For `Deliver` chat routes: verify `delivery.transport == chat.transport`, `delivery.source_binding_id == chat.binding_id`, `delivery.destination_binding_id == chat.binding_id`, `delivery.external_destination.is_none()`, `destination.recipient.is_none()`, `delivery.purpose == DeliveryPurpose::WorkflowReply`, `matches!(&message.correlation, MessageCorrelation::Internal)`.
    - `message_writer.rs::recheck_routes_on`: for `RouteCheck::ChatSource`, check `thread_messages` membership `FOR KEY SHARE` AND (when `destination.delivery.is_some()`, i.e. delivering) `channel_reply_binding_authority::active_on` for `(company, target, binding_id, transport)`.
    - `channel_reply_delivery.rs::admission_on`: select `delivery.transport` from `message_deliveries` and pass parsed `TransportKind` into `BindingScope { transport, .. }` instead of hardcoded `TransportKind::Email`.
    - `message_receipts.rs::run_admission_on` (explicit `message.reply`): select `delivery.transport`, `delivery.channel_id`, `delivery.principal_id`, `delivery.source_binding_id`, `delivery.destination_binding_id`; when `delivery.transport <> 'email'`, verify `source_binding_id == destination_binding_id` and `channel_reply_binding_authority::active_on`, returning `WorkflowDeliveryAdmission::Refuse(DeliveryCancellationReason::WorkflowRevoked)` if inactive/revoked.
  - **Database guards (`migrations/20260817000000_init_schema.sql`):**
    - `workflow_message_destinations_check`: allow `kind = 'reply'` with `principal_id IS NULL AND (recipient_address IS NULL OR delivery_id IS NOT NULL)`; in `workflow_message_destination_in_app_guard`, when `NEW.kind = 'reply' AND NEW.delivery_id IS NOT NULL`, select `delivery.transport` and enforce `(delivery.transport = 'email') = (NEW.recipient_address IS NOT NULL)`.
    - `channel_reply_proposals` CHECK (L13539): include `'reply_chat'`.
    - `require_channel_reply_proposal_links` (L13858–13887): add `'reply_chat'` branch enforcing:
      - room exclusion (`NOT EXISTS (SELECT 1 FROM public.channels AS room WHERE room.company_id = context.company_id AND room.id = context.channel_id AND room.kind = 'room')`),
      - `NEW.route_snapshot->'targets'->0->'target' = public.address_target_json(context.channel_id, context.principal_id)`,
      - `NEW.route_snapshot->'targets'->0->>'transport' IN ('slack', 'microsoft_teams', 'whatsapp')`,
      - `EXISTS (SELECT 1 FROM public.channel_bindings AS binding WHERE binding.company_id = context.company_id AND binding.id = (NEW.route_snapshot->'targets'->0->>'binding_id')::uuid AND binding.transport = NEW.route_snapshot->'targets'->0->>'transport' AND binding.installation_id = (NEW.route_snapshot->'targets'->0->>'installation_id')::uuid AND binding.external_endpoint_key = NEW.route_snapshot->'targets'->0->>'external_endpoint_key' AND binding.external_conversation_kind IS NOT DISTINCT FROM NULLIF(NEW.route_snapshot->'targets'->0->>'conversation_kind', '') AND binding.channel_id IS NOT DISTINCT FROM context.channel_id AND binding.principal_id IS NOT DISTINCT FROM context.principal_id)`,
      - `EXISTS (SELECT 1 FROM public.external_messages AS mapped WHERE mapped.company_id = context.company_id AND mapped.binding_id = (NEW.route_snapshot->'targets'->0->>'binding_id')::uuid AND mapped.message_id = context.message_id AND mapped.external_message_key = NEW.route_snapshot->'targets'->0->>'reply_to_message_key')`,
      - `EXISTS (SELECT 1 FROM public.messages AS source WHERE source.company_id = context.company_id AND source.id = context.message_id AND source.direction = 'inbound' AND source.audience = 'external_conversation')`.
    - `channel_reply_publication_matches` (L13966–13978):
      - Add `'reply_chat'` to the `in_app_only` branch (`proposal.route_snapshot->'targets'->0->>'kind' IN ('reply_email','reply_chat') AND context.delivery_policy = 'in_app_only'`).
      - Add delivering `'reply_chat'` branch pinning `delivery.transport = proposal.route_snapshot->'targets'->0->>'transport'`, `delivery.transport IN ('slack','microsoft_teams','whatsapp')`, `delivery.source_binding_id = (proposal.route_snapshot->'targets'->0->>'binding_id')::uuid`, `delivery.destination_binding_id = (proposal.route_snapshot->'targets'->0->>'binding_id')::uuid`, `delivery.external_destination IS NULL`, `delivery.purpose = 'workflow_reply'`, `delivery.status = 'pending'`, `delivery.attempt_count = 0`, and every part's `payload->>'transport' = proposal.route_snapshot->'targets'->0->>'transport'`.
  - **WhatsApp:** `WhatsAppEgressClient` already runs `CustomerCareWindowGuard` before any HTTP call; outside 24h without a configured template, it returns `ProviderSendOutcome::Terminal { class: FailureClass::WindowExpiredTemplateRequired }` → dead-letters with 0 HTTP requests.

### D4 — Outbound thread placement
- **Decision:**
  - Application-layer port method on `ExternalCorrelationStore` (`src/application/transport/ports.rs`, preserving `scripts/transport-boundary-check.sh` cleanliness):
    ```rust
    async fn outbound_thread_placement(
        &self,
        company_id: Uuid,
        binding_id: ChannelBindingId,
        thread_id: Uuid,
    ) -> AppResult<(Option<ExternalThreadKey>, Option<ExternalMessageKey>)>;
    ```
    backed by `adapters::persistence::thread::external::outbound_thread_placement_on(conn, company_id, binding_id, thread_id)`:
    1. Query `external_threads` for `(company_id, binding_id, thread_id)` (`ORDER BY created_at ASC, id ASC LIMIT 1`).
    2. If `None`, query `external_messages` JOIN `thread_messages` WHERE `external_messages.company_id = $1 AND external_messages.binding_id = $2 AND thread_messages.thread_id = $3` (`ORDER BY thread_messages.created_at ASC, external_messages.created_at ASC, external_messages.id ASC LIMIT 1`).
  - Pure function `derive_outbound_thread_key` in `src/application/transport/delivery.rs` (or `chat_kit`):
    - `TransportKind::Slack`: `mapped_thread_key.cloned().or_else(|| first_mapped_message_key.and_then(|k| ExternalThreadKey::parse(k.as_str()).ok()))` (`thread_ts`).
    - `TransportKind::MicrosoftTeams`:
      - `Some(ExternalConversationKind::DirectMessage)` → `None` (flat personal chat, nothing to place).
      - Channel → if `mapped_thread_key` contains `;messageid=`, use it; else if `first_mapped_message_key` is present, strip any `teams-personal:{base}:` prefix and build `format!("{base_channel_id};messageid={root_id}")` where `base_channel_id` is `endpoint_key` before any `;messageid=`.
    - `TransportKind::WhatsApp`: `mapped_thread_key.cloned()` (carries customer E.164 `wa_id` required for addressing; flat).
    - `TransportKind::Email`: `None`.
    - If neither exists yet (e.g. root mirror not yet delivered): `None` → top-level post.
  - **Callers (all three outbound chat producers):**
    1. Decision card producer (`park_on` via `outbound_thread_placement_on`),
    2. Chat reply planner (`MessagePlanner::plan_chat` via `self.correlation.outbound_thread_placement`),
    3. Cross-transport mirrors (`plan_binding_mirrors` in `src/application/use_cases/thread/ingest/mod.rs` via `self.correlation.outbound_thread_placement`, using `existing_thread_id` from `prepared` when joining an existing canonical thread).

### D5 — Unlinked-actor hint & live delivery wakeups
- **Decision:**
  - Add shared helper `is_verified_linked_person(linker: &dyn ParticipantIdentityLinker, company_id: Uuid, identity: &QualifiedIdentity) -> AppResult<bool>` in `src/application/transport/chat_kit/identity_link.rs`, checking `find_verified_principal_for_identity` returns `Some((principal, _))` **AND** `principal.kind == PrincipalKind::Person && principal.user_id.is_some()` (exact parity with `settle_callback` at `src/adapters/persistence/interactive.rs:L351-353`).
  - Add application-owned port `InteractiveHintResponder` in `src/application/transport/chat_kit/interactivity.rs`, wired onto `InboundEventWorker` via `.with_interactive_hint_responder(...)`.
  - Add `wakeups: Option<Arc<tokio::sync::Notify>>` + `pub fn with_wakeups(mut self, wakeups: Arc<tokio::sync::Notify>) -> Self` to `DeliveryWorker` (`src/application/services/delivery_worker.rs`), awaited in `tokio::select!` alongside `tokio::time::sleep(pause)` when `pause > Duration::ZERO` (preserving shutdown priority). Create one shared `delivery_wakeups = Arc::new(tokio::sync::Notify::new())` in `src/infra/setup.rs` and wire it into **both** `DeliveryWorker::with_wakeups` (`src/infra/setup/workers.rs`) and `InboundEventWorker::with_delivery_wakeups` (`src/infra/setup/inbound.rs`).
  - Invoked in `InboundEventWorker::decode_and_commit` when `InteractiveCallbackRouter::process_claimed` returns `Ok(InteractiveCallbackExecution::Completed(InteractiveCallbackOutcome::UnlinkedActor { hint }))` (best-effort after durable audit & event commit; logs warning on error, never settles anything).
  - **Slack:** extracts `response_url` from verified `event.payload`, validates via `SlackAppConfig::validate_response_url` (strict URL parse: no userinfo, no fragment, non-empty `/` path; either `https` with exact host `hooks.slack.com`, or exact scheme+host+port match against configured `api_origin` for local mock servers), and POSTs `{"response_type": "ephemeral", "replace_original": false, "text": hint}` via `SlackApiClient::post_response_url` (`ChatHttpClient`, no redirects, bounded timeout).
  - **Teams:** handled synchronously in `TeamsWebhookVerifier::verify` (`/webhooks/teams/messages`). After JWT + `serviceUrl` + tenant + pinned `app_id` verification passes, for `invoke` + `adaptiveCard/action`:
    - Parse `from.aadObjectId` into `QualifiedIdentity(MicrosoftTeams, tenant_id, aad_oid)`; if missing or not a valid Entra UUID, reject immediately with `WebhookRejection::bad_request("invalid_actor_identity")` (matching `decode_invoke`'s requirement and never admitting malformed invokes).
    - Call `is_verified_linked_person(self.identities.as_ref(), installation.company_id, &actor_identity).await`:
      - `Ok(false)` → return `VerifiedWebhookEvent::AdmitThenRespond(event, card_action_message(UNLINKED_ACTOR_APPROVAL_HINT))`.
      - `Ok(true)` → return `VerifiedWebhookEvent::AdmitThenRespond(event, card_action_acknowledgement())`.
      - `Err(_)` → return `WebhookRejection::unavailable("identity_lookup_error")` (fail closed / retryable; never silently default).
    - Admitted events still run through `InboundEventWorker` + `InteractiveCallbackRouter`, which authoritatively verifies identity, writes the `UnlinkedActor` audit row, and settles nothing.
  - **WhatsApp:** enqueues a durable `NewBindingNotificationDelivery` (`WhatsAppWirePayload::SendText`) on `callback.binding_id` addressed to the caller's normalized E.164 `wa_id`, with `body = hint` and stable key `notification:unlinked-hint:{event.id}` via `insert_binding_notification_delivery_on`, and notifies `delivery_wakeups`. Delivered through `WhatsAppEgressClient` + `CustomerCareWindowGuard` (refused with 0 HTTP calls outside the 24h window). `WhatsAppInboundDecoder` gains `.with_window_store(Arc<dyn CustomerCareWindowStore>)` (builder method, avoiding a 9th positional parameter) to touch `last_inbound_customer_message_at` monotonically on interactive taps carrying a valid `timestamp` (wired in `src/infra/setup/inbound.rs`).

### D6 — Slack request-changes modal
- **Decision:**
  - `SlackInboundDecoder` carries non-optional `api: SlackApiClient` and `credentials: Arc<dyn InstallationCredentialStore>` (wired in `src/infra/setup/inbound.rs` and updated in tests, ensuring production can never construct a modal-less decoder).
  - Add `SlackApiClient::views_open(&self, bot_token: &SecretString, trigger_id: &str, view: &Value) -> Result<(), SlackApiError>` calling `POST /api/views.open` with `{"trigger_id": trigger_id, "view": view}`.
  - Update `classify_slack_error` (`src/adapters/protocols/slack/client.rs:L741-751`) to include Slack's documented `views.open` terminal error codes (`"expired_trigger_id" | "invalid_trigger_id" | "trigger_exchanged" | "view_too_large"`; `https://api.slack.com/methods/views.open`) in the terminal `SlackApiError::InvalidPayload` arm.
  - Add `InboundEventIgnoreReason::ModalOpened` (`"modal_opened"`) to Rust (`src/domain/entities/transport/inbound.rs`) and `public.valid_inbound_event_ignore_reason` in `migrations/20260817000000_init_schema.sql`.
  - In `SlackInboundDecoder::decode_interaction`, on `block_actions` when `parsed.opens_modal == true`:
    - Verify active binding and non-empty `channel_id`, `message_ts`, `trigger_id`.
    - Check `is_verified_linked_person(self.identities.as_ref(), event.company_id, &actor_identity).await`:
      - `Ok(false)` → return `InboundEventDecodeOutcome::InteractiveCallback(...)` (so `InteractiveCallbackRouter` audits `UnlinkedActor`, settles nothing, and `InteractiveHintResponder` sends the ephemeral `response_url` hint — no modal opened).
      - `Err(e)` → return `retry_storage(&e.to_string())`.
      - `Ok(true)` → read installation's `BotAccessToken`, call `views_open` with `render_request_changes_modal(parsed.prompt_id, &channel_id, &message_ts, &parsed.action_id, parsed.choice.as_deref())`, and map every `SlackApiError` explicitly:
        - `Ok(())` → `InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::ModalOpened)` (never settles).
        - `SlackApiError::InvalidPayload { detail, .. } | SlackApiError::AuthRejected { detail, .. } | SlackApiError::DestinationUnavailable { detail, .. }` → `InboundEventDecodeOutcome::Terminal { class: InboundEventErrorClass::InvalidPayload, detail }` (never loops on expired 3s `trigger_id`s or invalid auth/views).
        - `SlackApiError::Ambiguous { detail, .. } | SlackApiError::Http(ChatHttpError::Ambiguous { detail, .. })` → `InboundEventDecodeOutcome::Terminal { class: InboundEventErrorClass::ProviderFault, detail }` (single-use 3s `trigger_id` cannot be safely retried after an ambiguous POST).
        - `SlackApiError::RateLimited { detail, .. }` → `InboundEventDecodeOutcome::Retry { class: InboundEventErrorClass::RateLimited, detail }`.
        - `SlackApiError::NotApplied { detail, .. } | SlackApiError::Http(_)` (other pre-send/network/5xx errors) → `InboundEventDecodeOutcome::Retry { class: InboundEventErrorClass::Dependency, detail }`.
  - On `view_submission` (`callback_id == "openbot_request_changes"`):
    - Verified by `SlackWebhookVerifier` (same HMAC + replay window).
    - If `note` is `Some(text)`, immediately call `burn_seen_link_codes(self.identities.as_ref(), event.company_id, text).await` (returning `retry_storage` on DB error) so exposed link codes are burned even if settlement is closed/unauthorized/invalid; `submit_business_on` also burns `command.feedback` inside the settlement transaction.
    - Same `burn_seen_link_codes` call added for Teams `decode_invoke` `openbot_note` for parity.
    - Returns `InboundEventDecodeOutcome::InteractiveCallback(...)` with `note` → settles via `InteractiveCallbackRouter`.

---

## Inventories Behind Universal Claims

| Claim | Search (command, scope) | Hits | Disposition per hit |
| --- | --- | --- | --- |
| Every production writer of `message_delivery_parts.status = 'delivered'` (where `record_prompt_delivery_on` must run alongside `map_delivered_key_on`) | `trail grep "map_delivered_key_on"` + `trail grep "status = 'delivered'" --in src/adapters/persistence/delivery/` | 2 callers of `map_delivered_key_on`: `delivery/queue.rs::complete_part` (L332), `delivery/reconcile.rs::settle_unknown_part` (L142). (`apply_provider_status_receipt` delegates `outcome_unknown` to `settle_unknown_part`.) | Call `record_prompt_delivery_on` in BOTH `complete_part` (`RETURNING part.part_index`) and `settle_unknown_part` (`part_index` + `RETURNING provider_message_key`) when part `0` is delivered. |
| Every consumer / match on `RouteTarget` and `RouteCheck` | `trail grep "RouteTarget"` (6 files, 34 hits) + `trail grep "RouteCheck"` | `application/workflow/message.rs`, `adapters/persistence/workflow/message.rs`, `application/workflow/message_planner.rs`, `adapters/persistence/workflow/channel_reply_completion.rs` (L320), `adapters/persistence/workflow/channel_reply_publish_plan.rs` (L48–49, L92), `adapters/persistence/workflow/message_writer.rs` (`recheck_routes_on`), `room_transport_e2e_tests.rs`. | Add `RouteTarget::ReplyChat` and `RouteCheck::ChatSource`; handle in every site including `channel_reply_publish_plan::matches` L48–49 for both `Deliver` and `InAppOnly`. |
| Every SQL literal / guard checking `route_snapshot` kinds or `TransportKind::Email` in workflow reply paths | `grep -n "reply_email\|room_reply_email\|reply_internal\|'email'" migrations/20260817000000_init_schema.sql` + `trail grep "TransportKind::Email" --in src/adapters/persistence/workflow/` | SQL: `channel_reply_proposals` CHECK (L13539), `require_channel_reply_proposal_links` (L13854–13888), `channel_reply_publication_matches` (L13959–13978), `workflow_message_destinations_check` (L5835), `workflow_message_destination_in_app_guard` (L3309). Rust: `channel_reply_delivery.rs::admission_on` (L75), `channel_reply_publish_plan.rs::matches` (L87), `message_receipts.rs::run_admission_on` (L613–695). | Update all 5 SQL guards and all 3 Rust sites so chat replies carry `delivery.transport`, pin binding/installation/endpoint/conversation_kind, and enforce active-binding admission. |
| Every construction site of `ChatDeliveryContext` | `trail grep "ChatDeliveryContext"` (11 files, 30 hits) | Production: only `use_cases/thread/ingest/mod.rs::plan_binding_mirrors` (L485). Tests: `cross_transport_tests.rs`, `slack_adapter_tests.rs`, `teams_adapter_tests.rs`, `whatsapp_adapter_tests.rs`. | Update `plan_binding_mirrors` with `ExternalCorrelationStore::outbound_thread_placement` (D4); add production constructors in `DecisionNotices::compose_chat_card` (D1) and `MessagePlanner::plan_chat` (D3). |
| Every producer of `decision.human` parks | `trail grep "park_decision"` / `decisions.rs` | `PostgresPersistence::park_decision` → `park_on` → `write_park_on` (both `PreparedReviewers::Synchronous` and `PreparedReviewers::Follow`). | Load `NoticeContext` + `delivery_policy` + `spec.{choices,feedback_required}` for BOTH `Synchronous` and `Follow`; suppress on `in_app_only`/room/non-chat. |
| Every site building or parsing `teams-personal:` message keys | `trail grep "teams_message_key\|teams-personal"` | `teams/ingress.rs::teams_message_key`, `teams/egress.rs::TeamsWirePayload::message_key`, `teams/egress.rs::render`, `teams/egress.rs::resolve_wire_payload`. | Add single `teams_activity_id(conversation_id, key)` helper and call it on `reply_to_id`, `UpdateActivity.activity_id`, and `derive_outbound_thread_key`. |
| Every place `InteractiveCallbackOutcome::UnlinkedActor` or `find_verified_principal_for_identity` gates chat approval UI/actions | `trail grep "UNLINKED_ACTOR_APPROVAL_HINT"` + `participant.rs:L880-928` + `inbound_event_worker.rs:L330-359` | `interactive.rs::settle_callback` (requires `pi.status='verified' AND p.kind='person' AND p.user_id IS NOT NULL`), `inbound_event_worker.rs::decode_and_commit`, `webhooks/teams.rs::verify`, `slack/ingress.rs::decode_interaction`. | Use shared `is_verified_linked_person` (`Person` + `user_id.is_some()`) on Teams invoke and Slack `opens_modal`; wire `InteractiveHintResponder` + shared `delivery_wakeups` on `DeliveryWorker` and `InboundEventWorker`. |
| Every consumer of `InboundEventIgnoreReason` and `SlackApiError` (`views.open`) | `valid_inbound_event_ignore_reason` (`init_schema.sql:L1862`) + `domain/entities/transport/inbound.rs` + `slack/client.rs::classify_slack_error` | SQL allowlist + Rust enum + `classify_slack_error` L741–762. | Add `ModalOpened` / `'modal_opened'` in both Rust and SQL; add `expired_trigger_id`/`invalid_trigger_id`/`trigger_exchanged`/`view_too_large` to `SlackApiError::InvalidPayload`. |

---

## Risk Prompts

- **Production reach:**
  - Approval cards: `WorkflowWorker` → `PostgresPersistence::park_decision` → `write_park_on` → `message_deliveries` + `message_delivery_interactive_prompts` → `DeliveryWorker` (woken by shared `delivery_wakeups` or poll) → `ChatDeliveryEngine` → `complete_part` / `settle_unknown_part` → `interactive_prompt_deliveries`.
  - Callbacks / modal / hints: `/webhooks/slack/interactions`, `/webhooks/teams/messages`, `/webhooks/whatsapp` → `WebhookAdmissionGuard` → `InboundEventWorker` (wired in `src/infra/setup/inbound.rs` with `InteractiveCallbackRouter`, `InteractiveHintResponder`, shared `delivery_wakeups`, `SlackInboundDecoder` with `SlackApiClient` + credentials, and `WhatsAppInboundDecoder::with_window_store`) → `InteractiveCallbackRouter`.
  - Chat replies: `ChannelReplyPublisher` / `MessageActions` → `reply_target_on` → `MessagePlanner::plan_chat` (`ExternalCorrelationStore::outbound_thread_placement`) → `DeliveryWorker` (`ChatDeliveryEngine`) → `complete_part` (`map_delivered_key_on`).
  - Mirrors: `ThreadUseCases::preflight_binding_inbound` → `plan_binding_mirrors` (`self.correlation.outbound_thread_placement`).
- **Trust:**
  - Chat approval cards NEVER embed `proposal` payload (zero cross-`content_level` data leakage to chat channels) and are suppressed on `in_app_only` runs and rooms.
  - Unlinked or non-person actors NEVER settle decisions and NEVER open a Slack modal (`is_verified_linked_person` checks `Person` + `user_id.is_some()`, matching `settle_callback`).
  - Teams webhook verified-identity lookup runs strictly AFTER RS256 JWT + `serviceUrl` + tenant + pinned `app_id` verification; missing/invalid `from.aadObjectId` is rejected with `400 Bad Request`; settlement authority remains in `settle_callback`.
  - Slack `response_url` enforces strict URL parsing (exact host `hooks.slack.com` or configured test `api_origin`, no userinfo/fragment, non-empty `/` path, no redirects).
  - Knowledge release for chat replies (`knowledge_message.sql`) fails closed to `AccessLevel::PUBLIC` for external chat conversations.
- **Provider contract:**
  - Slack Block Kit interactivity (`https://api.slack.com/interactivity/handling`, `https://api.slack.com/methods/views.open`): `block_actions` carries `trigger_id` (3s single-use TTL; terminal error codes `expired_trigger_id`, `invalid_trigger_id`, `trigger_exchanged`, `view_too_large`) and `response_url` (30m TTL, `{"response_type":"ephemeral","replace_original":false,"text":"..."}`); `view_submission` carries `view.callback_id`, `view.private_metadata`, `view.state.values`.
  - Microsoft Teams Adaptive Card Universal Actions (`https://learn.microsoft.com/en-us/microsoftteams/platform/task-modules-and-cards/cards/universal-actions-for-adaptive-cards/work-with-universal-actions-for-adaptive-cards`): `invoke` (`adaptiveCard/action`) returns HTTP 200 with `{"statusCode":200,"type":"application/vnd.microsoft.activity.message","value":"..."}` shown only to the clicker; channel replies use `{channel_id};messageid={root_activity_id}`; personal chat `replyToId` and `PUT .../activities/{activityId}` strip exact `teams-personal:{conversation_id}:` prefix.
  - WhatsApp Cloud API (`https://developers.facebook.com/docs/whatsapp/cloud-api/guides/send-messages`): 24h customer-care window enforced via `CustomerCareWindowGuard`; free-form text/buttons rejected outside 24h with zero HTTP calls unless a configured template exists.
- **State:**
  - Dead-lettered card delivery writes no `interactive_prompt_deliveries` row; email notices remain active.
  - `outcome_unknown` card delivery writes no `interactive_prompt_deliveries` row until reconciled `ConfirmedDelivered` (which reads effective `provider_message_key` and calls `record_prompt_delivery_on` when `part_index == 0`).
  - `ON CONFLICT (company_id, prompt_id, binding_id) DO NOTHING` prevents a late/retried write from overwriting `'updated'`/`'closed'`.
  - `RouteTarget::ReplyChat` holds only immutable source-route facts, so `validate_on` JSON snapshot equality never breaks when `external_threads` gains rows.
  - Modal open marks `inbound_events` `ignored` (`modal_opened`) — terminal; expired/ambiguous `views.open` marks `dead_letter` (terminal, no retry loop).
- **Bounds:**
  - `InteractivePrompt` title/summary/metadata/actions bounded by existing `MAX_INTERACTIVE_*` constants (5 actions, 150-char Slack header, 2900-char mrkdwn, 3 WhatsApp buttons / 20-char titles).
  - `RouteTarget::ReplyChat` JSON ~380 bytes, well inside `channel_reply_proposals.route_snapshot` 16 KiB cap.
  - `SlackApiClient::post_response_url` and `views_open` share `ChatHttpClient` timeouts and body caps (`MAX_CHAT_HTTP_RESPONSE_BYTES`).
- **Concurrency:**
  - Competing approval clicks on two transports serialize on `workflow_decisions` `FOR UPDATE` inside `submit_on_typed`; first settles (`Applied`), second observes `Closed` and refreshes stale cards sharing `prompt_id`.
  - `complete_part` / `settle_unknown_part` lock order (`message_deliveries` → `message_delivery_parts` → `interactive_prompt_deliveries` insert) never locks `workflow_decisions` for update, avoiding deadlock with `submit_on_typed`.
  - Channel-final chat publication uses the existing claim + `channel_reply_publication_commit` deferred constraint trigger.
- **Secrets:**
  - Slack `views.open` uses `BotAccessToken` from `InstallationCredentialStore` (`SecretString`, redacted in HTTP errors); `response_url` is never logged in spans or stored outside the bounded `inbound_events` payload.
  - Modal `note` and Teams `openbot_note` are burned for chat identity link codes via `burn_seen_link_codes` at decode time AND `burn_exposed_link_codes_on` at settlement time so no link code survives even a failed submission.
- **Copy:**
  - Update `README.md` and `docs/transport_architecture.md` in B2 so they accurately describe what ships (chat approval cards for delivering non-room chat-origin `decision.human` runs without disclosing proposal text, Slack request-changes modal, per-transport unlinked hint, chat replies + thread placement, WhatsApp 24h window guard) and do not promise cards for email/schedule/room/`in_app_only` runs.

---

## Acceptance Mapping

| Criterion / Source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| AC1 (D1+D2 Slack DM card & settle, Sync + Follow) | Real `decision.human` run admitted from a bound Slack DM (tested with both synchronous and follow reviewers) → `park_decision` → `ChatDeliveryEngine` posts card → `complete_part` records `interactive_prompt_deliveries` → linked reviewer click via `InboundEventWorker` settles decision & refreshes card | Card POST hits Slack `chat.postMessage` with `thread_ts`, Block Kit actions, full `public_base_url` link, and NO `proposal` secret leakage; `interactive_prompt_deliveries` row created on delivery; click settles `workflow_decisions` and enqueues `chat.update` removing buttons | `chat_approval_card_tests::ac1_slack_dm_decision_card_sync_and_follow_settle_and_confidentiality` (`logs/FXC-P01-B1-R1-tests.txt`, manifest `logs/FXC-P01-B1-R1.evidence.json`) | PASS |
| AC2 (D1+D2 Teams channel card & settle) | Real `decision.human` run admitted from Teams channel → `park_decision` → `ChatDeliveryEngine` posts Adaptive Card to `{channel};messageid={root}` → linked reviewer invoke settles & refreshes | Activity POST targets channel thread with Adaptive Card; `interactive_prompt_deliveries` recorded; invoke settles decision and `PUT` updates card | `chat_approval_card_tests::ac2_teams_channel_decision_card_posts_to_thread_records_and_settles` (`logs/FXC-P01-B1-R1-tests.txt`) | PASS |
| AC3 (D1 non-chat / room / `in_app_only` exclusion) | `decision.human` run started by email, schedule, in a room, or with `delivery_policy = 'in_app_only'` | Zero chat card deliveries enqueued; email notices still enqueued as applicable | `chat_approval_card_tests::ac3_non_chat_room_and_in_app_only_suppress_chat_cards` (`logs/FXC-P01-B1-R1-tests.txt`) | PASS |
| AC4 (D2 dead-letter / reconcile / composite FK) | Card delivery fails terminally (`dead_letter`) vs `outcome_unknown` reconciled `ConfirmedDelivered` (with both `Some(key)` and fallback stored key) + cross-tenant/mismatched-binding FK rejection test | Dead-letter writes 0 `interactive_prompt_deliveries` rows (email notice stands); reconciled delivery writes 1 row; mismatched `(company_id, delivery_id, binding_id, transport)` insert is rejected by Postgres FK | `chat_approval_card_tests::ac4_card_dead_letter_reconcile_and_composite_fk` (`logs/FXC-P01-B1-R1-tests.txt`) | PASS |
| AC5 (D5 unlinked hint — Slack, Teams, WhatsApp + `DeliveryWorker` wakeup) | Unlinked click (and verified non-person principal) on Slack (`block_actions` incl. `opens_modal: true`), Teams (`POST /webhooks/teams/messages` invoke, plus malformed `from.aadObjectId` → 400), and WhatsApp (interactive reply) | Decision remains open (`submitted_at IS NULL`); `UnlinkedActor` audit recorded; Slack POSTs ephemeral hint to validated `response_url` (and rejects spoofed `response_url` hosts); Teams HTTP invoke body returns `UNLINKED_ACTOR_APPROVAL_HINT`; WhatsApp enqueues durable `SendText` with hint (blocked with 0 HTTP calls if window expired) | `chat_approval_card_tests::ac5_unlinked_and_non_person_hint_across_slack_teams_whatsapp`, `slack::config::tests::validate_response_url_enforces_exact_slack_or_test_origin`, `delivery_worker::tests::delivery_worker_wakes_immediately_on_shared_notify` (`logs/FXC-P01-B1-R1-tests.txt`) | PASS |
| AC6 (D6 Slack modal + terminal error + link-code burn) | Linked reviewer clicks `opens_modal: true` button (`request_changes`) → `views.open` called, decision stays open → `view_submission` with note containing a live link code settles decision with note & burns code; plus `expired_trigger_id` terminates immediately without retry | `views.open` receives `render_request_changes_modal` payload; decision NOT settled on button click; `expired_trigger_id` lands in `dead_letter` on first attempt; `view_submission` settles with `feedback == note`; live link code in note is burned (including on failed/unauthorized submission) | `chat_approval_card_tests::ac6_slack_request_changes_modal_terminal_errors_and_link_code_burn`, `slack::client::tests::slack_views_open_trigger_and_view_errors_are_terminal_invalid_payload` (`logs/FXC-P01-B1-R1-tests.txt`) | PASS |
| AC7 (Competing claimants across transports) | Same open `decision.human` with cards sharing one `prompt_id` on two transports (Slack + Teams); two concurrent linked reviewer clicks race | Exactly one settlement (`Applied`), second observes `AlreadySettled`/`Closed`, both cards sharing `prompt_id` are refreshed | `chat_approval_card_tests::ac7_competing_linked_clicks_across_slack_and_teams_shared_prompt` (`logs/FXC-P01-B1-R1-tests.txt`) | PASS |
| AC8 (D3+D4 Slack DM agent reply) | Real agent/workflow run answering a Slack DM message (`ChannelReplyPublisher` + `MessagePlanner::plan_chat` + `ChatDeliveryEngine`), plus `InAppOnly` mode and revoked-binding refusal at `begin_part` | Delivering reply reaches Slack DM (`chat.postMessage`) with `thread_ts` and maps delivered key into `external_messages`; `InAppOnly` publishes in-app with no delivery; revoked binding refuses at `begin_part` (`status = 'dead_letter'`, `last_error_class = 'superseded'`, `cancellation_reason = 'workflow_revoked'`, 0 HTTP calls) | `chat_reply_and_placement_tests::ac8_slack_dm_agent_reply_in_app_only_and_revoked_binding_refusal` (`logs/FXC-P01-B2-R1-chat-tests.txt`, manifest `logs/FXC-P01-B2-R1.evidence.json`) | PASS |
| AC9 (D3+D4 Teams channel & personal reply) | Real workflow reply (both channel-final and explicit `message.reply`) to Teams channel message and Teams personal chat (`teams-personal:{conv}:{act}`) | Channel reply posts to `{channel};messageid={root}` with `replyToId`; personal reply strips exact `teams-personal:{conv}:` (even with colons in `conv`) before setting `replyToId`; `validate_on` stays green even if `external_threads` gains rows; revoked explicit `message.reply` binding refuses at `begin_part` with 0 HTTP calls | `chat_reply_and_placement_tests::ac9_teams_channel_and_personal_replies_and_validate_on_stability` (`logs/FXC-P01-B2-R1-chat-tests.txt`) | PASS |
| AC10 (D3 WhatsApp reply in/out of 24h window) | Workflow reply to WhatsApp inbound message inside 24h window vs outside 24h window (no template) | Inside window: delivered to Meta Cloud API; outside window: dead-lettered with `WindowExpiredTemplateRequired` and ZERO outbound HTTP calls | `chat_reply_and_placement_tests::ac10_whatsapp_reply_in_and_out_of_24h_customer_care_window` (`logs/FXC-P01-B2-R1-chat-tests.txt`) | PASS |
| AC11 (D4 later mirror thread placement) | Inbound message #1 mirrored to Slack & Teams channel, delivered (`external_messages` mapped); inbound message #2 in same canonical thread mirrored | Mirror #2 carries `thread_ts = msg1_ts` on Slack and `{channel};messageid={msg1_id}` on Teams; mirror before #1 delivers posts top-level (`None`) | `chat_reply_and_placement_tests::ac11_later_mirrors_place_into_destination_thread_after_root_delivers` (`logs/FXC-P01-B2-R1-chat-tests.txt`) | PASS |
| AC12 (Production wiring & repo gates) | `src/infra/setup/{mod,inbound,workers}.rs` & `src/infra/workflow.rs` wiring + `scripts/transport-boundary-check.sh`, `cargo sqlx prepare --check`, `cargo fmt --check`, `cargo clippy -D warnings`, `source_modules`, fresh DB migration, docs accuracy | All boundary checks pass; `README.md` and `docs/transport_architecture.md` match enforced behavior; 102/102 focused tests pass | `logs/FXC-P01-B2-R1-{fmt-diff-boundaries,sqlx-prepare-check,source-modules,clippy,chat-tests,workflow-message-tests,message-tests}.txt` (`logs/FXC-P01-B2-R1.evidence.json`) | PASS |

---

## Contract Impact

| Changed contract / value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations / disposition | Focused checks |
| --- | --- | --- | --- |
| `migrations/20260817000000_init_schema.sql` (`message_deliveries` composite UNIQUE, `message_delivery_interactive_prompts`, `workflow_message_destinations_check`, `workflow_message_destination_in_app_guard`, `channel_reply_proposals` CHECK/triggers, `channel_reply_publication_matches`, `valid_inbound_event_ignore_reason`) | All persistence queries, `.sqlx/` offline cache, fresh DB migration | Edit init migration in place (no backward compatibility); regenerate `.sqlx/` (`cargo sqlx prepare -- --all-targets`); verify composite FKs reject mismatched `(company_id, delivery_id, binding_id, transport)` rows | Fresh DB migration + `sqlx prepare --check` + composite FK test |
| `RouteTarget::ReplyChat` & `RouteCheck::ChatSource` (`application/workflow/message.rs`) | `reply_target_on`, `MessagePlanner::plan`, `channel_reply_completion::project_on`, `channel_reply_publish_plan::{route,matches}`, `channel_reply_delivery::admission_on`, `message_receipts::run_admission_on`, `message_writer::recheck_routes_on`, `knowledge_message.sql` | Exhaustive match updates; keep `external_thread_key` out of `route_snapshot`; carry `delivery.transport` in `admission_on` & `run_admission_on`; preserve `InAppOnly` and email reply invariants | B2 reply tests + existing `channel_reply_*` / `message_*` tests |
| `ExternalCorrelationStore::outbound_thread_placement` (`application/transport/ports.rs`) | `PostgresPersistence` (`adapters/persistence/thread/external.rs`), `InMemoryIngress` (`use_cases/thread/test_support.rs`), `MessagePlanner::new` callers | Implement on both store impls; pass `Arc<dyn ExternalCorrelationStore>` into `MessagePlanner::new`; keep `src/application/` free of adapter imports | `scripts/transport-boundary-check.sh` + B2 tests |
| `InboundEventIgnoreReason::ModalOpened` & `SlackApiError` (`views.open`) | `domain/entities/transport/inbound.rs`, `valid_inbound_event_ignore_reason` SQL, `slack/client.rs::classify_slack_error` | Keep Rust enum and SQL allowlist identical; add `views.open` terminal error codes to `SlackApiError::InvalidPayload` | `chat_kit_tests` + `slack_adapter_tests` |
| `SlackInboundDecoder::new`, `WhatsAppInboundDecoder::with_window_store`, `TeamsWebhookVerifier::new` | `src/infra/setup/inbound.rs`, `src/adapters/http/routes/webhooks/teams.rs`, adapter test harnesses | Non-optional modal deps on `SlackInboundDecoder`; builder `.with_window_store` on `WhatsAppInboundDecoder`; `ParticipantIdentityLinker` on `TeamsWebhookVerifier` | Compile `--all-targets` + `slack_adapter_tests` + `teams_adapter_tests` + `whatsapp_adapter_tests` + `cross_transport_webhook_tests` |
| `DeliveryWorker::with_wakeups` & `InboundEventWorker::{with_interactive_hint_responder,with_delivery_wakeups}` | `src/infra/setup.rs`, `src/infra/setup/workers.rs`, `src/infra/setup/inbound.rs`, `src/application/services/{delivery_worker,inbound_event_worker}.rs` | Share one `Arc<tokio::sync::Notify>` between `InboundEventWorker` and `DeliveryWorker`; transport-neutral `InteractiveHintResponder` port in `application/transport/chat_kit/` | `scripts/transport-boundary-check.sh` + B1 tests |
| `teams_activity_id` stripping (`teams-personal:{conv}:{act}`) | `TeamsRenderer::render`, `TeamsEgressClient::resolve_wire_payload`, `derive_outbound_thread_key` | Handle colons inside `conversation_id` by stripping exact `teams-personal:{conversation_id}:` prefix | Unit tests + B1/B2 Teams tests |
