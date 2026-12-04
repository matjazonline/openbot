# 12R-P01 — Carried level on internal relays

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** `12R-P01` (`plan/12-relay-levels/01-carried-level.md`), workflow `implement-neon-reviewed-2-4`, records
  `plan/12-relay-levels/phases/p01/docs/`.
- **Roles.** Root = A (Author): Gemini 4 Neon (High). B (Independent Reviewer): Gemini 4 Neon (High) subagent (`reviewer`).
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, starting commit `b3904941` (clean HEAD,
  synced with `origin/main`). Preserved pre-existing untracked file (do not modify/stage):
  `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`.
- **Coordination.** `plan/12-relay-levels/COORDINATION.md` r1.
- **Environment.** Disposable fresh DBs for `12R-P01` after init-migration edit:
  `TEST_DATABASE_URL=postgres://openbot:openbot@localhost:5432/openbot_p12p01_mac02_test` and
  `openbot_p12p01sqlx_mac02` for `sqlx prepare --check`. Do not run `scripts/reset-db.sh` or touch pre-existing DBs.
  `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`.

## Batches

- **Architecture Gate `12R-P01-D1`** before writing implementation code (required: schema/trigger edits to
  `message_internal_relays`, `task_attempts`, `channel_reply_decisions`, `workflow_escalation_run_source_valid`;
  cross-cutting release/relay/admission security protocol).
- **Batch `12R-P01-B1`** covers plan batches `01A` (send/release), `01B` (relay carry, guard, stamp), `01C` (asked run
  admission, history audience, memory ceiling), `01D` (documentation), and all required focused test families
  (`relay_level_send_`, `relay_level_carry_`, `relay_level_run_`, `relay_level_competing_`, and same-unit agents
  exchanging content above 0).

## Live Anchor Trace (at `b3904941`)

- **Send/release:** `src/adapters/persistence/workflow/knowledge_release.rs` (`evaluate_on`, `message_destination_on`) and
  `src/adapters/persistence/workflow/knowledge_message.sql`. Today:
  - `kind = 'channel'` always maps to `'internal'` (`destination = content`), ignoring cross-unit desk request rules.
  - `kind = 'reply'` only resolves `'email'` against `users` + `principals(user_id)` (never internal platform desk/agent
    addresses in `addresses`), and `'thread'` always emits a row (`kind = NULL` -> `PUBLIC`) even on agent-only threads
    with zero `person`/`external` participants.
  - `PostgresPersistence` already holds `app_domain: Option<Arc<str>>` (`src/adapters/persistence/mod.rs:66,113-120`),
    wired in production via `src/infra/workflow.rs:347` and workflow test fixtures (`with_app_domain("agents.test")`).
  - `AppError::KnowledgeRelease` is mapped in `actions/failure.rs`, `rig/workflow.rs`, `workflow_agent/mod.rs`,
    `channel_reply_refusal.rs`, `channel_reply_publish_authority.rs`, `channel_reply_resume.rs`, `channel_questions.rs`,
    `action_dispatch.rs`, `channel_reply/publisher.rs`, `inbound_event_worker.rs`, `agent_publication/commands.rs`,
    `http/app_error_impl.rs`, `local_agents/{continuation,workflow/mod}.rs`, `attention.rs`, `pending_recovery.rs`.
  - `REQUEST_ABOVE_LEVEL = "request.above_level"` already exists in `src/application/workflow/channel_call.rs:36`.
- **Relay commit & guards:** `migrations/20260817000000_init_schema.sql:20036-20190` (`message_internal_relays`,
  `relay_desk_can_participate`, `run_asking_unit`, `internal_relay_source`, `guard_message_internal_relay`,
  `check_message_internal_relay_target`); `src/adapters/persistence/thread/relay.rs` (`RelayClaim`, `authenticate_on`,
  `target_admits_on`, `validate_targets_on`); `src/adapters/persistence/thread/inbound.rs` (`commit_on`, `commit_as_on`,
  `store_canonical` using `MessageStampSource::Public`, `prove_internal_relay`); `src/adapters/persistence/thread/message.rs`
  (`MessageStampSource`, `insert_canonical_message`); `src/application/use_cases/thread/ingest/relay.rs` (`relay_internal`,
  `authorize_relay`); `src/application/use_cases/thread/ingest/routing.rs` (`agent_relay_admits`).
- **Asked run, history, memory:** `src/adapters/persistence/workflow/knowledge.rs` (`admission_levels_on`,
  `thread_audience_on`, `thread_readers_on`, `destination_level_on`, `call_ceiling_on`);
  `src/adapters/persistence/workflow/agent_history/frozen.rs` (`audience_on`, currently calling `thread_audience_on`
  directly); `src/application/workflow/message_admission.rs` (`classify`);
  `src/adapters/persistence/workflow/memory_steps.rs` (`read_ceiling_for` calls `knowledge::destination_level_on`).
- **SQL failure-code constraints:** `task_attempts` (`workflow_attempt_knowledge_refusal`, init schema L4564),
  `channel_reply_decisions.diagnostic_code` (init schema L13466), `workflow_escalation_run_source_valid` (init schema L18660).
- **Plan 11 p03 carried reviewer notes for Plan 12 (`11A-P03-D1-R2-S1`):**
  1. Per-leg allowance storage when one outbound message relays to several targets -> satisfied directly on
     `message_internal_relays` because its PK is `(company_id, message_id)` where `message_id` is the per-leg inbound copy.
  2. Release-time platform address matching must verify exact `app_domain` (never only `company.slug`), so spoofed
     external domains like `finance@acme.evil.com` are never treated as internal relay targets.

---

## Architecture Gate `12R-P01-D1` (Revision 2 — resolves `12R-P01-D1-R1` F1, F2, F3, and adopts S1)

### D1.1 — Schema & SQL Guards (`migrations/20260817000000_init_schema.sql`)

1. **`public.message_internal_relays` columns & checks:**
   Add four columns to `public.message_internal_relays`:
   - `content_level public.access_level`
   - `content_exact boolean`
   - `sender_ceiling public.access_level`
   - `allowance public.access_level`
   Constraints:
   - Existing: `CHECK (num_nonnulls(source_channel_id, source_principal_id) = 1)`
   - Existing: `CHECK ((sender_principal_id IS NULL) = (asking_unit_id IS NULL))`
   - New: `CHECK ((sender_principal_id IS NULL) = (content_level IS NULL))`
   - New: `CHECK ((sender_principal_id IS NULL) = (content_exact IS NULL))`
   - New: `CHECK ((sender_principal_id IS NULL) = (sender_ceiling IS NULL))`
   - New: `CHECK (sender_principal_id IS NOT NULL OR allowance IS NULL)`
   - New: `CHECK (sender_principal_id IS NULL OR content_level <= LEAST(sender_ceiling, COALESCE(allowance, 0::smallint)))`
   Rationale: System relays (`sender_principal_id IS NULL`) carry level 0 only and leave all five agent-relay fields `NULL`.
   Agent relays (`sender_principal_id IS NOT NULL`) always record the source message's `content_level`, `content_exact`, and
   producer run's `sender_ceiling`, plus `allowance` (which may be `NULL` when admitted without a request rule — e.g. public
   desk, open-to-public agent, `participate` grant without a rule, or room — counting as level `0`). Each delivered leg gets
   its own inbound `messages` row and therefore its own `message_internal_relays` row and its own `allowance`.

2. **`public.relay_target_allowance(tenant uuid, target_channel uuid, target_principal uuid, actor uuid, asking uuid) RETURNS smallint`:**
   Single SQL source of truth for the request allowance on a relay target, guarded by `num_nonnulls(target_channel, target_principal) = 1` (adopting S1):
   - `actor IS NULL` OR `num_nonnulls(target_channel, target_principal) <> 1` -> `NULL::smallint` (system relay or invalid dual-target shape: level 0 only).
   - `target_channel IS NOT NULL` -> when `channels.kind = 'desk'` returns `public.request_allowance(tenant, actor, asking, desk.department_id)`;
     for `channels.kind = 'room'` (rooms do not use request rules) or missing channel returns `NULL::smallint`.
   - `target_principal IS NOT NULL` -> when `principals.kind = 'agent'` looks up `department_members.department_id` by
     `(company_id, agent_id)` and returns `public.request_allowance(tenant, actor, asking, home.department_id)`; else `NULL::smallint`.
   - Note: `request_allowance` already returns `NULL` for missing/foreign/archived units on either side, `9` for same-unit
     and default one-step arms, and `max(rule.max_level)` over the asking unit's ancestor chain otherwise.

3. **`public.internal_relay_source(...)`:**
   Extend `RETURNS TABLE` to:
   `(sender_principal_id uuid, asking_unit_id uuid, content_level smallint, content_exact boolean, sender_ceiling smallint)`.
   - When `author.kind = 'agent'`: returns `author.id`, `public.run_asking_unit(tenant, producer.producer_run_id, author.agent_id)`,
     `message.access_level::smallint`, `message.content_exact`, and
     `(SELECT run.knowledge_ceiling::smallint FROM public.workflow_runs AS run WHERE run.company_id = tenant AND run.id = producer.producer_run_id)`.
     Also requires `message.content_exact IS NOT NULL` (already enforced by `messages`, defensive here).
   - When `author.kind = 'system'`: returns `NULL` for all five columns.

4. **`public.guard_message_internal_relay()` (`BEFORE INSERT OR UPDATE OR DELETE ON message_internal_relays`):**
   - Immutability and cascade-delete rules unchanged.
   - On `INSERT`, in addition to matching `sender_principal_id` and `asking_unit_id`, proves:
     - `source.content_level IS NOT DISTINCT FROM NEW.content_level`
     - `source.content_exact IS NOT DISTINCT FROM NEW.content_exact`
     - `source.sender_ceiling IS NOT DISTINCT FROM NEW.sender_ceiling`
     - For agent relay (`source.sender_principal_id IS NOT NULL`):
       `message.access_level = source.content_level AND message.content_exact = source.content_exact`
     - For system relay (`source.sender_principal_id IS NULL`):
       `message.access_level = 0 AND message.content_exact = false`
   - Failure raises `ERRCODE = '23514', CONSTRAINT = 'message_internal_relay_guard'` (non-retryable `relay_refused()`).

5. **`public.check_message_internal_relay_target()` (`AFTER INSERT ON thread_messages DEFERRABLE INITIALLY DEFERRED`):**
   At `COMMIT`, loads `sender_principal_id, asking_unit_id, content_level, sender_ceiling, allowance` from
   `message_internal_relays` for `(NEW.company_id, NEW.message_id)`. If found:
   - Proves participation (`relay_desk_can_participate` / `principal_direct_can_participate`, unchanged).
   - When `actor IS NOT NULL` (agent relay), computes
     `live_allowance := public.relay_target_allowance(NEW.company_id, NEW.channel_id, NEW.principal_id, actor, asking);`
     and requires BOTH:
     - `live_allowance IS NOT DISTINCT FROM recorded_allowance` (so neither a forged allowance nor a stale pre-edit
       allowance can commit across a concurrent rule raise/lower/removal), AND
     - `content_level <= LEAST(sender_ceiling, COALESCE(live_allowance, 0::smallint))`.
   - Failure raises `ERRCODE = '23514', CONSTRAINT = 'message_internal_relay_target_guard'`, which `inbound::commit_error`
     already maps to `AppError::Superseded` so the delivery worker retries against the live rule (and either commits with
     the updated allowance if still permitted, or refuses permanently if `content_level > new_limit`).

6. **SQL refusal-code constraints (`request.above_level`):**
   - `task_attempts` (`workflow_attempt_knowledge_refusal`): allow `workflow_failure_code IN ('knowledge.audience_below_content', 'request.above_level')` when `knowledge_content_level` and `knowledge_destination_level` are set (and forbid `NULL` levels for both codes).
   - `channel_reply_decisions.diagnostic_code`: add `'request.above_level'`.
   - `workflow_escalation_run_source_valid`: add `'request.above_level'` alongside `'knowledge.audience_below_content'`.

---

### D1.2 — Send / Release Boundary (`01A`, revised for F1, F2, S1)

1. **Plumbing `app_domain: Option<&str>`:**
   `knowledge_release::evaluate_on(db, app_domain, action, recipients)` accepts `app_domain: Option<&str>` (from
   `PostgresPersistence::app_domain()`). Every production workflow caller (`actions.rs`, `action_dispatch.rs`,
   `message_publish.rs`, `channel_reply_completion.rs`, `channel_reply_proposals.rs`, `channel_reply_publish_authority.rs`,
   `channel_reply_delivery.rs`, `channel_reply_publish.rs`, `channel_questions.rs`, `message_receipts.rs`,
   `batch_commit.rs`, `local_agents/{preparation,admission,delivery}.rs`) threads `self.app_domain()`.

2. **Single sender identity resolution at release time (adopting S1):**
   In `knowledge_release.rs`, resolve `sender_principal_id: Option<Uuid>` via the shared `message::message_author_on`
   helper (taking `scope`, `MessageAuthorSource::from(action.request().context.origin)`, and the run's `RelatedAssociation`).
   Pass only `$6 = sender_principal_id` into `knowledge_message.sql`, where SQL derives `sender_agent_id` via
   `LEFT JOIN principals AS sender_agent ON sender_agent.company_id = $1 AND sender_agent.id = $6 AND sender_agent.kind = 'agent'`
   (matching `message_writer::send_admits_on`, eliminating any redundant/mismatched parameter pair).
   - For `kind = 'reply'` targeting an internal desk/agent address when `$6 IS NULL` (system author): `relay_limit = 0`
     (system relays stay level 0).
   - For `kind = 'channel'` targeting a desk (`channels.kind = 'desk'`): `message.send` writes directly to the desk
     (not via `message_internal_relays`), using
     `LEAST(run.knowledge_ceiling, COALESCE(public.request_allowance($1, $6, public.run_asking_unit($1, $2, sender_agent.agent_id), desk.department_id), 0::smallint))`
     — matching `message_writer::send_admits_on` (same-unit desk -> `allowance = 9` -> `run.knowledge_ceiling`; cross-unit
     desk -> rule level or `0`).

3. **Exact `knowledge_message.sql` resolution (single MVCC statement, fixing F1 and adopting S1):**
   Bind parameters: `$1 = company_id`, `$2 = run_id`, `$3 = requested jsonb`, `$4 = limit`, `$5 = app_domain Option<&str>`,
   `$6 = sender_principal_id Option<Uuid>`.
   - **`run` CTE:** selects `channel_id, principal_id, thread_id, delivery_policy, knowledge_ceiling::smallint AS knowledge_ceiling`
     from `workflow_runs WHERE company_id = $1 AND id = $2`, plus `sender_agent.agent_id` via
     `LEFT JOIN principals AS sender_agent ON sender_agent.company_id = $1 AND sender_agent.id = $6 AND sender_agent.kind = 'agent'`.
   - **`source` LATERAL join (fixing F1 & S1):**
     - Selects `association.channel_id`, `association.principal_id AS target_principal_id`, `association.thread_id`,
       `message.audience`, `count(*) OVER () AS associations`, `in_room`, and `sender_identity` + `sender_email`
       (filtered on `identity.transport = 'email'`, matching `message.rs:644-649`!).
     - Filters `thread_messages` on BOTH `(run.channel_id IS NULL OR association.channel_id = run.channel_id)` AND
       `(run.principal_id IS NULL OR association.principal_id = run.principal_id)` AND
       `(run.thread_id IS NULL OR association.thread_id = run.thread_id)` so direct-agent inbox runs (`channel_id IS NULL`,
       `principal_id IS NOT NULL`) cannot match another inbox's association.
   - **`kind = 'channel'`:**
     - If target channel is a **desk** (`channels.kind = 'desk'`): regardless of `delivery_policy` (since `plan_channel`
       writes directly to the desk), emit `clearance = 'relay'`,
       `access_level = LEAST(run.knowledge_ceiling, COALESCE(public.request_allowance($1, $6, public.run_asking_unit($1, $2, run.sender_agent_id), desk.department_id), 0::smallint))`.
     - If target channel is a **room** (`channels.kind = 'room'`): keep `clearance = 'internal'` (rooms do not use request rules).
     - If target channel does not exist: `valid = false` (returns `missing()`).
   - **`kind = 'reply'` with `delivery_policy <> 'in_app_only' AND audience <> 'internal_only' AND NOT in_room`:**
     - Resolve `effective_email = CASE WHEN resolved.frozen THEN resolved.recipient ELSE resolved.sender_email END`.
     - Match internal platform address **strictly with `$5` (`app_domain`)**:
       when `$5 IS NOT NULL AND btrim($5) <> ''` and `effective_email IS NOT NULL`, match `addresses AS addr`
       (`addr.company_id = $1`) where
       `lower(effective_email) = lower(addr.slug::text || '@' || company.slug::text || '.' || lower(btrim($5)))`
       and the target is EITHER a desk (`channels.kind = 'desk'`) OR an agent principal (`principals.kind = 'agent'`).
       Never match by `company.slug` alone, and never treat rooms or person platform addresses as `'relay'`.
     - If matched as an internal relay target:
       - `target_unit = COALESCE(target_desk.department_id, target_agent_home.department_id)`.
       - `relay_limit = CASE WHEN $6::uuid IS NULL THEN 0::smallint ELSE LEAST(run.knowledge_ceiling, COALESCE(public.request_allowance($1, $6, public.run_asking_unit($1, $2, run.sender_agent_id), target_unit), 0::smallint)) END`.
       - Emit `clearance = 'relay'`, `access_level = relay_limit`.
       - On the `'thread'` arm for this same reply (**fixing F1**): carry both `channel_id` and `target_principal_id`
         from `source`, and join `thread_principals AS party` using
         `party.channel_id IS NOT DISTINCT FROM receiver.channel_id AND party.target_principal_id IS NOT DISTINCT FROM receiver.target_principal_id AND party.thread_id = receiver.thread_id`
         (matching `knowledge.rs:77-78`!). Emit one row per distinct `person`/`external` principal in `thread_principals`
         ONLY (using `INNER JOIN` on the relay-target `'thread'` arm, so zero `person`/`external` participants on an
         agent-only desk OR direct-agent thread emit zero synthetic rows, while ANY `person` or `external` participant on
         either a desk thread OR a direct-agent thread ALWAYS emits its row and enters the `min`!).
     - If NOT matched as a desk/agent internal platform address:
       - Existing `'email'` + `'thread'` behavior is preserved (with `'thread'` ALSO upgraded to match both `channel_id`
         and `target_principal_id` with `IS NOT DISTINCT FROM` so direct-agent threads with verified members work accurately,
         while still emitting `kind = NULL` -> `PUBLIC` when zero `person`/`external` participants exist on a non-relay thread).
   - **`kind = 'user'` (`delivery_policy <> 'in_app_only'`):** unchanged (verified company person -> member level, else `PUBLIC`).
   - **`kind = 'reply'` with `in_app_only`, `internal_only`, or `in_room`:** unchanged (`clearance = 'internal'`).

4. **Typed refusal separation (`request.above_level` vs `knowledge.audience_below_content`, fixing F2):**
   - Each fact maps to `ReleaseBound { level: AccessLevel, source: ReleaseLimitSource }` where
     `enum ReleaseLimitSource { Audience, RelayRequest }`.
   - Compute `audience_min` (minimum over `Audience` facts, if any) and `relay_min` (minimum over `RelayRequest` facts, if any),
     and `destination = min(audience_min, relay_min)`.
   - If `!may_release(content, destination)`:
     - When `relay_min == Some(destination) && audience_min != Some(destination)` (a relay target's request limit is the
       strictly tightest — or sole — limit): log and return
       `Err(AppError::RequestAboveLevel { content, limit: destination })` (code `"request.above_level"`, display names both
       `content` and `limit`, zero body/email leakage).
     - Otherwise (an `Audience` bound is at `destination`): log and return
       `Err(AppError::KnowledgeRelease { content, destination })` (code `"knowledge.audience_below_content"`).
   - **Complete wiring of `AppError::RequestAboveLevel { content, limit }` across all consumers (fixing F2):**
     - `src/domain/workflow/outcome.rs`:
       - `pub const REQUEST_ABOVE_LEVEL: &str = "request.above_level";`
       - `StepFailure::from_request_above_level(refusal: KnowledgeRefusal) -> Self` (Terminal, code `REQUEST_ABOVE_LEVEL`, `knowledge_refusal: Some(refusal)`).
       - **`StepFailure::fails_run(&self)`** returns `matches!(self.code.as_str(), KNOWLEDGE_AUDIENCE_BELOW_CONTENT | REQUEST_ABOVE_LEVEL)` so a `request.above_level` refusal cannot be swallowed by an authored `error` route or overwritten by a token-budget denial.
     - `src/application/app_error.rs`:
       - `pub use crate::domain::workflow::REQUEST_ABOVE_LEVEL;`
       - `AppError::RequestAboveLevel { content: AccessLevel, limit: AccessLevel }` with display
         `"This run has read content at level {content}; the destination accepts this request up to level {limit}"` (names both levels, never leaks content or email addresses).
       - **`AppError::knowledge_code(&self)`** returns `Some(REQUEST_ABOVE_LEVEL)` for `Self::RequestAboveLevel { .. }`.
     - `src/adapters/http/app_error_impl.rs`:
       - `error_kind = "request_above_level"`
       - Maps `AppError::RequestAboveLevel { content, limit }` to **`StatusCode::FORBIDDEN` (403)** with JSON
         `{"code": knowledge_code, "error": format!("This run has read content at level {}; the destination accepts this request up to level {}", content.as_i16(), limit.as_i16())}` (matching `KnowledgeRelease`'s `StatusCode::FORBIDDEN`).
     - `src/application/workflow/actions/failure.rs` (`action_step_failure`): maps `Preparation/Dispatch(AppError::RequestAboveLevel { content, limit })` -> `StepFailure::from_request_above_level(...)` (Terminal, SafeToRetry).
     - `src/adapters/harness/rig/workflow.rs` (`failure`): maps `AppError::RequestAboveLevel` -> `StepFailure::from_request_above_level(...)`.
     - `src/adapters/workflow_agent/mod.rs` (`dispatch`): maps `Err(AppError::RequestAboveLevel { content, limit })` ->
       `AgentToolObservation::Completed(tool_error(REQUEST_ABOVE_LEVEL, &format!("This run has read content at level {}; the destination accepts this request up to level {}", content.as_i16(), limit.as_i16())))`.
     - **Final-reply & recovery paths (explicit refusal discriminator, no bare `KnowledgeRefusal` collapse):**
       - `src/adapters/persistence/workflow/pending_recovery.rs`: add `PendingFailure::RequestAboveLevel` (`code() => REQUEST_ABOVE_LEVEL`), excluded from error routing and token-budget override identically to `PendingFailure::KnowledgeRefused`.
       - `src/adapters/persistence/workflow/channel_reply_refusal.rs` & `recovery.rs`: introduce typed
         `pub(super) enum ReleaseRefusal { Audience(KnowledgeRefusal), Request(KnowledgeRefusal) }` with helpers
         `step_failure(self) -> StepFailure` and `pending_failure(self) -> PendingFailure`. Both `settle_on` and
         `recovery::classify_final_refusal_on` accept `ReleaseRefusal` so `request.above_level` is preserved end-to-end
         in `task_attempts`, `workflow_run_events`, and escalations!
       - `src/application/workflow/channel_reply/publication.rs`: add `ReplyPublicationFailure::RequestAboveLevel`
         (`#[serde(rename = "request.above_level")]`), wired in `channel_reply_publish_authority.rs` (`classify_refusal`),
         `channel_reply/publisher.rs` (`retry_for`), `channel_reply_resume.rs`.
       - `src/adapters/persistence/attention.rs:243`: handle both `'knowledge.audience_below_content'` and `'request.above_level'`
         when formatting the attention summary with `knowledge_content_level` and `knowledge_destination_level`.
     - Remaining `AppError::KnowledgeRelease` consumers: `action_dispatch.rs::release_permits`, `channel_questions.rs::release_refusal_on`,
       `local_agents/{continuation,workflow/mod}.rs`, `inbound_event_worker.rs::classify_commit_error`, `agent_publication/commands.rs::publication_failure`.

---

### D1.3 — Relay Carrying Level & Stamping the Relayed Copy (`01B`)

1. **`AuthenticatedRelaySource` & `InboundAuthor`:**
   - Extend `AuthenticatedRelaySource` (`src/application/transport/ports.rs`) with:
     - `pub content_level: Option<AccessLevel>`
     - `pub content_exact: Option<bool>`
     - `pub sender_ceiling: Option<AccessLevel>`
     (all `Some` iff `agent_principal.is_some()`).
   - `thread/relay.rs::authenticate_on` reads all 5 columns from `internal_relay_source(...)` and validates invariant
     (`sender_principal_id.is_some() == (asking_unit_id.is_some() && content_level.is_some() && content_exact.is_some() && sender_ceiling.is_some())`).
   - Replace `InboundAuthor::Relay(Option<PrincipalId>, Option<Uuid>)` with `InboundAuthor::Relay(RelaySender)` where:
     ```rust
     #[derive(Clone, Copy, PartialEq, Eq)]
     pub(super) enum RelaySender {
         System,
         Agent {
             principal: PrincipalId,
             asking_unit: Uuid,
             content_level: AccessLevel,
             content_exact: bool,
             sender_ceiling: AccessLevel,
         },
     }
     ```

2. **Routing & commit-time allowance check:**
   - Add `relay_target_allowance_on(db, company_id, writer, asking_unit, target) -> AppResult<Option<AccessLevel>>` calling
     `public.relay_target_allowance(...)` in `src/adapters/persistence/thread/relay.rs`.
   - In `ThreadUseCases::authorize_relay` (`src/application/use_cases/thread/ingest/relay.rs`):
     After resolving `address.target` and verifying desk availability, when `source` is an agent relay
     (`agent_principal: Some(writer)`, `asking_unit`, `content_level: Some(content)`, `sender_ceiling: Some(ceiling)`),
     check the target's allowance via `InboundMessageCommitter::relay_target_allowance(company_id, writer, asking_unit, address.target)`!
     Let `limit = ceiling.min(allowance.unwrap_or(AccessLevel::PUBLIC))`.
     If `content > limit`, return `Err(AppError::Forbidden(format!("request.above_level: content level {} exceeds relay allowance level {}", content.as_i16(), limit.as_i16())))` -> `RelayDisposition::Refused(...)` -> terminal `dead_letter` (never falls back to SMTP!).
   - In `inbound.rs::commit_as_on` (inside the transaction, after `hold_channel_settings` gates):
     - Re-authenticate `current = authenticate_on(tx, &claim)`: if `agent_principal` differs -> `relay_refused()`; if
       `asking_unit`, `content_level`, `content_exact`, or `sender_ceiling` differs -> `AppError::Superseded`.
     - `validate_targets_on` checks BOTH participation (`relay_desk_can_participate` / `principal_direct_can_participate`)
       AND for agent relays that for every target in `request.intents`:
       `content_level <= LEAST(sender_ceiling, COALESCE(relay_target_allowance(...), 0::smallint))`.
       On level refusal, returns `Err(AppError::Forbidden("request.above_level: ..."))` (definite `RelayDisposition::Refused`, never SMTP).

3. **Stamping the relayed copy (`01B.3`):**
   - Add `MessageStampSource::Relay { level: AccessLevel, exact: bool }` to `src/adapters/persistence/thread/message.rs`.
   - `stamp_on` returns `MessageStamp { level, content_exact: carries_bit.then_some(exact) }`.
   - `insert_canonical_message` writes `producer = None` for `Relay` (the inbound copy is not a workflow outbound message).
   - `inbound.rs::store_canonical` accepts `stamp: MessageStampSource`:
     - `InboundAuthor::Relay(RelaySender::Agent { content_level, content_exact, .. })` -> `MessageStampSource::Relay { level: content_level, exact: content_exact }`.
     - `InboundAuthor::Relay(RelaySender::System)` | `Observed` | `AgentNotice` -> `MessageStampSource::Public`.
   - Existing thread read filtering (`get_thread_history` / `viewer_level` / `restricted` placeholder) automatically enforces
     `messages.access_level` for desk/thread viewers, so a person below `content_level` sees `"Restricted message"` and no body/attachments.

4. **Recording `message_internal_relays` (`prove_internal_relay`):**
   - For a relay commit, requires `[only] = &request.associations[..]` (every internal relay delivers to one target per leg;
     multiple associations are refused).
   - For `RelaySender::Agent`: computes `allowance = relay_target_allowance_on(tx, company_id, principal, Some(asking_unit), only.address_target).await?`.
     If `content_level > sender_ceiling.min(allowance.unwrap_or(AccessLevel::PUBLIC))`, returns `Err(AppError::Superseded(...))`
     (rule lowered between `validate_targets_on` and insert; retries cleanly).
     Inserts `(company_id, message_id, delivery_id, part_index, source_channel_id, source_principal_id, sender_principal_id,
     asking_unit_id, content_level, content_exact, sender_ceiling, allowance)` into `message_internal_relays`.
   - For `RelaySender::System`: inserts `NULL` for the 6 agent-only columns (`sender_principal_id`, `asking_unit_id`,
     `content_level`, `content_exact`, `sender_ceiling`, `allowance`).
   - At `COMMIT`, the deferred `check_message_internal_relay_target` re-verifies participation AND `live_allowance IS NOT DISTINCT FROM recorded_allowance` AND `content_level <= LEAST(sender_ceiling, COALESCE(live_allowance, 0))`.

---

### D1.4 — Asked Run Admission, History Audience, and Memory Ceiling (`01C`, revised for F3)

1. **Admission (`knowledge.rs::admission_levels_on` + `message_admission.rs::classify`):**
   For `TriggerSource::Message { message_id }`:
   - Query `messages` (`access_level`, `role`, `content_exact`) LEFT JOIN `message_internal_relays`
     (`sender_principal_id`, `sender_ceiling`, `allowance`) on `(company_id, message_id)`.
   - If `sender_principal_id IS NULL` (ordinary message or system relay):
     - Existing rule unchanged (`ceiling = thread_audience_on(...)`, `content > ceiling` -> `AppError::KnowledgeTrigger` ->
       `knowledge.trigger_above_ceiling`).
   - If `sender_principal_id IS NOT NULL` (agent relay):
     - **Fail-closed on non-thread association (fixing F3):** if `command.association()` is NOT
       `RelatedAssociation::Thread { target, thread_id }`, set `ceiling = AccessLevel::PUBLIC` (matching `thread_audience_on`'s
       fail-closed behavior) rather than substituting an empty reader list.
     - When `RelatedAssociation::Thread { target, thread_id }`:
       - `sender_ceiling = AccessLevel::try_from(row.sender_ceiling)?`
       - `allowance = row.allowance.map(AccessLevel::try_from).transpose()?.unwrap_or(AccessLevel::PUBLIC)`
       - `run_as = actor_level_on(db, company, Some(command.binding().run_as().user_id())).await?`
       - `human_readers = thread_readers_on(db, company, target, thread_id).await?` (empty on an agent-only thread).
       - `ceiling = AccessLevel::lowest([sender_ceiling, allowance, run_as].into_iter().chain(human_readers))`
     - `content = AccessLevel::try_from(row.access_level)?` (equals `relay.content_level` by guard).
     - If `content > ceiling`: return `Err(AppError::RequestAboveLevel { content, limit: ceiling })`.
       `message_admission::classify` settles it permanently as `BindingOutcome::Refused(REQUEST_ABOVE_LEVEL)` (`"request.above_level"`).
     - Otherwise: admit with `RunKnowledge::new(ceiling, content)` and `exact = stored_message_exactness(&row.role, row.content_exact)?`.

2. **Shared ceiling helper for History Audience (`01C.2`) and Memory Ceiling (`01C.3`) (fixing F3):**
   In `src/adapters/persistence/workflow/knowledge.rs`:
   - Replace `call_ceiling_on` with `agent_request_ceiling_on(db, company, run) -> AppResult<Option<AccessLevel>>`:
     1. Run a bounded recursive CTE climbing `parent_run_id` (depth cap 64, matching `memory_tool_checkpoint.rs:347-355`),
        stopping whenever `EXISTS (SELECT 1 FROM workflow_channel_calls WHERE company_id = $1 AND child_run_id = chain.id)`:
        Fetch `(run_ceiling, is_call_child, root_source_key)` for the stopped boundary node(s) (`is_call_child OR chain.parent IS NULL`, `LIMIT 2`).
     2. Require a single unambiguous boundary row (`let [row] = rows.as_slice() else { return Ok(None); }`).
     3. If `row.is_call_child` is `true` -> return `Ok(Some(ceiling))` (covers BOTH a `channel.call` child AND static
        workflow children of a `channel.call` child!).
     4. Otherwise parse `row.root_source_key` in Rust with fallible `admission_binding::SourceKey::message(&key)` (zero raw
        SQL JSON casting; malformed/non-message keys fail closed to `Ok(None)`!).
     5. When `Some(message_id)`, check
        `SELECT EXISTS (SELECT 1 FROM message_internal_relays WHERE company_id = $1 AND message_id = $2 AND sender_principal_id IS NOT NULL)`:
        if `true`, return `Ok(Some(ceiling))`, else `Ok(None)`.
   - Add `pub(super) async fn thread_destination_level_on(db, company, run, target, thread_id) -> AppResult<AccessLevel>`:
     ```rust
     let readers = thread_readers_on(db, company, target, thread_id).await?;
     match agent_request_ceiling_on(db, company, run).await? {
         Some(ceiling) => Ok(AccessLevel::lowest(readers.into_iter().chain([ceiling]))),
         None => Ok(audience_level(readers)),
     }
     ```
   - Update `knowledge::destination_level_on` (`RelatedAssociation::Thread`) to call `thread_destination_level_on`.
     This covers `memory_steps::read_ceiling_for`, memory search/save tools, and memory recall scopes automatically.
   - Update `agent_history/frozen.rs::audience_on` (`(Some("thread"), RelatedAssociation::Thread { target, thread_id })`)
     to call `knowledge::thread_destination_level_on(db, scope.company, scope.run, target, thread_id)`.

---

### D1.5 — Lock Ordering, Concurrency, and Failure Modes

- **Lock ordering:** Unchanged. `companies FOR KEY SHARE` -> `channel_gates` (sorted by `(company_id, channel_id)`) ->
  provider keys -> canonical message / relay rows. No new row locks introduced in `knowledge_message.sql` (remains one
  MVCC snapshot statement under the caller's existing `FOR SHARE OF run` lock).
- **Competing claimants / race windows:**
  1. *Rule lowered or removed between send-freeze and relay commit:* `authorize_relay` and `validate_targets_on` re-read
     `relay_target_allowance` live; `content_level > new_limit` refuses permanently (`dead_letter`, never SMTP).
  2. *Rule lowered or removed between `prove_internal_relay` and `COMMIT`:* deferred `message_internal_relay_target_guard`
     re-checks `live_allowance IS NOT DISTINCT FROM recorded_allowance` and `content_level <= LEAST(sender_ceiling, COALESCE(live_allowance, 0))`,
     failing `COMMIT` with `23514` -> `AppError::Superseded` -> worker retries and re-evaluates cleanly.
  3. *Forged `content_level`, `content_exact`, `sender_ceiling`, or `messages.access_level` on direct SQL insert:*
     `guard_message_internal_relay` rejects at `INSERT` with `message_internal_relay_guard`.
  4. *Forged `allowance` on direct SQL insert:* `check_message_internal_relay_target` rejects at `COMMIT` with
     `message_internal_relay_target_guard`, and table `CHECK` rejects `content_level > LEAST(sender_ceiling, COALESCE(allowance, 0))`
     at `INSERT`.
  5. *`run_as` lowered between relay commit and asked-run admission:* `admission_levels_on` reads live `run_as` level, sees
     `content > min(sender_ceiling, allowance, run_as)` -> refuses admission permanently with `request.above_level`.
  6. *Human added to an agent-only relay thread (desk or direct-agent inbox) during/after asked run:* `thread_destination_level_on`
     (history/memory) and `knowledge_message.sql` (`'thread'` arm using `IS NOT DISTINCT FROM` on both `channel_id` and
     `target_principal_id`) include the human reader's level.
  7. *Spoofed external domain (`finance@acme.evil.com`):* `knowledge_message.sql` requires exact `app_domain` match; never
     classified as `'relay'`, refused at level 0 with `knowledge.audience_below_content`.

---

### D1.6 — Contract Impact, Criterion-to-Assertion Mapping & Documentation (`01D`, adopting S1)

#### Contract Impact Table

| Producer / Surface | Consumer / Guard | Change & Existing-Test Impact |
| --- | --- | --- |
| `message_internal_relays` (+4 cols) & `internal_relay_source` (+3 cols) | `guard_message_internal_relay`, `check_message_internal_relay_target`, `thread/relay.rs`, `thread/inbound.rs` | Update direct-SQL 8-col `INSERT` in `request_relay_tests.rs:308` (`request_relay_forged_asking_unit_is_refused_by_the_row_guard`) for the 12 columns; verify `relay_identity_tests`, `request_relay_tests`, `escalation_origin_relay_*`. |
| `knowledge_release::evaluate_on` (`+app_domain`) & `knowledge_message.sql` (`+app_domain`, `+sender_principal_id`) | All 10 production callers + `knowledge_message_tests.rs`, `knowledge_reply_tests.rs` | Thread `self.app_domain()`; ensure test fixtures exercising internal-relay release call `.with_app_domain(...)`. |
| `AppError::RequestAboveLevel`, `StepFailure::from_request_above_level`, `StepFailure::fails_run()` | `actions/failure.rs`, `rig/workflow.rs`, `workflow_agent/mod.rs`, `channel_reply_refusal.rs`, `recovery.rs`, `pending_recovery.rs`, `channel_reply_publish_authority.rs`, `channel_reply/publisher.rs`, `channel_reply_resume.rs`, `channel_questions.rs`, `action_dispatch.rs`, `local_agents/*`, `inbound_event_worker.rs`, `agent_publication/commands.rs`, `http/app_error_impl.rs`, `attention.rs`, `message_admission.rs`, `task_attempts`, `channel_reply_decisions`, `workflow_escalation_run_source_valid` | `request.above_level` fails the run (cannot be caught by an `error` route), returns HTTP `403 FORBIDDEN` with `code = "request.above_level"`, records `knowledge_content_level` / `knowledge_destination_level` in `task_attempts`, and settles message admission permanently. |
| `MessageStampSource::Relay` | `thread/message.rs`, `thread/inbound.rs`, `thread/reads.rs` | Inbound relayed message carries `content_level` and `content_exact`; `get_thread_history` restricts viewers below `content_level`. |
| `knowledge::thread_destination_level_on` & `agent_request_ceiling_on` | `knowledge::destination_level_on` (memory steps/tools/recall), `agent_history/frozen.rs::audience_on` | Shared helper for `channel.call` children, relay roots, and their static children; fail-closed on non-thread or malformed `source_key`. |
| Docs (`01D`) | `docs/inter_channel_agent_communication.md`, `docs/custom_tools.md`, `docs/agent-builder-context.md` (+ align any stale "relays carry level 0" notes in `docs/departments.md`, `docs/agent-authoring.md`, `docs/workflow-operations.md`) | Document carried level on relays, `min(sender ceiling, request allowance, run_as)`, `request.above_level`, and one-way vs `channel.call`. |

#### Criterion-to-Assertion Mapping (Planned Focused Test Families)

| Plan Criterion (`01-carried-level.md`) | Focused Test Family | Concrete Assertions |
| --- | --- | --- |
| `01A.1`, `01A.2` (release cap for desk & agent targets, `min(ceiling, allowance)`, `request.above_level` naming both levels, unroutable/unrecoverable refusal, non-relay & thread-people keep `knowledge.audience_below_content`, direct-agent inbox thread with lower human, spoofed `app_domain`, rooms excluded) | `relay_level_send_` | Real `message.send`/`message.reply`/tool/final-reply paths on Postgres with `.with_app_domain(...)`: assert `request.above_level` code + both levels named + cannot recover via error route; assert `knowledge.audience_below_content` for spoofed `acme.evil.com`, external email, low-cleared human on BOTH desk AND direct-agent inbox threads; assert same-unit >0 succeeds; assert `ceiling < rule` caps at `ceiling`; assert public desk / open agent without rule caps at 0; assert room skips request rules. |
| `01B.1`–`01B.4` (relay row carries `content_level`, `content_exact`, `sender_ceiling`, `allowance`; inbound `messages` stamped; viewer below level restricted; SQL guards reject forgery; system relay NULL/0) | `relay_level_carry_` | Real delivery worker + `InternalMailRelay` commit: assert stored `message_internal_relays` & `messages` (`access_level`, `content_exact` both `true` and `false`); assert `get_thread_history` restricts viewer below level (`Restricted message`, no body/attachments); assert direct SQL forgery of each column fails `message_internal_relay_guard` / `message_internal_relay_target_guard` / CHECK; assert system relay stays NULL/0. |
| `01C.1`–`01C.3` (asked run ceiling `min(sender_ceiling, allowance, run_as, thread humans)`, `request.above_level` admission refusal when `run_as` below content, history audience & memory ceiling keep carried ceiling on agent-only thread and drop when lower human joins, static child of relay/call inherits ceiling, same-unit agents exchange >0 without rule) | `relay_level_run_` | Real admission + history `audience_on` + memory `destination_level_on` + child run: assert admitted `knowledge_ceiling`/`content_level`/`content_exact`; assert low `run_as` settles `Refused("request.above_level")`; assert history resume & memory read succeed at carried level on agent-only thread and refuse when a level-0 human joins; assert static child inherits ceiling; assert same-unit agents exchange level-3 content end-to-end without a request rule. |
| `01B.4` competing claimants (rule lowered/removed during relay commit) | `relay_level_competing_` | Real concurrent two-connection Postgres test: connection 1 holds relay tx after `prove_internal_relay` + `associate_threads`; connection 2 lowers (and in a second case removes on a public desk) the rule and commits; connection 1's `COMMIT` fails with `message_internal_relay_target_guard` (`AppError::Superseded`) and commits nothing; worker retry refuses permanently (`dead_letter`, zero SMTP) when below `content_level`, or commits with the lower `allowance` when still `>= content_level`. |

---

## Batch `12R-P01-B1` Implementation & Verification Record

- **Round:** `12R-P01-B1-R1`
- **Base commit:** `b3904941333931387ee417a71efbdf59169188be`
- **Reviewed snapshot digest:** `b97e667f799f96e71f04770e85d9782238e94a3f01a4c59f111ce055bb8da6f5`
- **Evidence manifest:** `plan/12-relay-levels/phases/p01/docs/logs/12R-P01-B1-R1.evidence.json` (validated: `PASS: 3, FAIL: 0, NOT EXERCISED: 0`).
- **Scope delivered:**
  - Schema & SQL guards (`migrations/20260817000000_init_schema.sql`): `message_internal_relays` (+`content_level`, `content_exact`, `sender_ceiling`, `allowance`, 5 CHECKs), `public.relay_target_allowance(...)`, 5-col `public.internal_relay_source(...)`, updated `guard_message_internal_relay()` and `check_message_internal_relay_target()`, and `'request.above_level'` in `task_attempts`, `channel_reply_decisions`, and `workflow_escalation_run_source_valid`.
  - Batch `01A` (send/release & `request.above_level`): `knowledge_message.sql`, `knowledge_release.rs` (`+app_domain`, single `$6 = sender_principal_id`, `IS NOT DISTINCT FROM` on `channel_id`/`target_principal_id`, `identity.transport = 'email'`, exact `app_domain`), `REQUEST_ABOVE_LEVEL`, `StepFailure::from_request_above_level`, `StepFailure::fails_run()`, `AppError::RequestAboveLevel` (`knowledge_code()`, HTTP `403 FORBIDDEN`), `PendingFailure::RequestAboveLevel`, typed `ReleaseRefusal`, `ReplyPublicationFailure::RequestAboveLevel`, `attention.rs`, `workflow_agent::dispatch`, `message_admission.rs`, and `app_domain` plumbing across all workflow callers.
  - Batch `01B` (relay carry & stamp): `AuthenticatedRelaySource`, `InboundMessageCommitter::relay_target_allowance`, `MessageStampSource::Relay`, `RelaySender`, `authorize_relay`, `validate_targets_on`, `prove_internal_relay`, and test doubles.
  - Batch `01C` (asked run admission, history audience, memory ceiling): `knowledge.rs` (`admission_levels_on`, `thread_destination_level_on`, `agent_request_ceiling_on` with depth-64 CTE stopping at `workflow_channel_calls` + Rust `SourceKey::message`), `agent_history/frozen.rs::audience_on`.
  - Batch `01D` (docs): `docs/inter_channel_agent_communication.md`, `docs/custom_tools.md`, `docs/agent-builder-context.md`, `docs/departments.md`.
  - Focused tests (`src/adapters/persistence/workflow/relay_level_tests.rs`, wired in `relay_identity_tests.rs`): 9 tests across `relay_level_send_` (3), `relay_level_carry_` (2), `relay_level_run_` (3), `relay_level_competing_` (1).
- **Verification results (all PASS on fresh disposable DBs `openbot_p12p01_mac02_test` & `openbot_p12p01sqlx_mac02`, local Postgres role `mac02`):**
  - `relay_level_`: 9 passed, 0 failed (`logs/12R-P01-B1-relay-level.txt`, `logs/12R-P01-B1-relay-level-list.txt`).
  - Affected regression families (136 passed, 0 failed): `request_relay_` (9), `relay_identity_` (10), `knowledge_run_level_` (52), `channel_reply_knowledge_` (7), `channel_reply_publication_` (19), `agent_history_level_` (17), `request_level_` (6), `room_origin_relay_` (1), `workflow_escalation_origin_` (15) (`logs/12R-P01-B1-regressions.txt`, `logs/12R-P01-B1-channel-reply-pub.txt`).
  - Static & schema gates: `cargo fmt --check`, `git diff --check`, `cargo check --locked --offline --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo sqlx prepare --check -- --all-targets` (`logs/12R-P01-B1-{fmt,diff-check,check,clippy,sqlx-prepare}.txt`).

### Recheck `12R-P01-B1-R2` (resolves `12R-P01-B1-R1-F1` and adopts `S1`)

- **Reviewed snapshot digest:** `0f8607192b0102e840bc6a38368f6c8339c8e6fccb8332ff4ed7d6db8ef63651`
- **Evidence manifest:** `plan/12-relay-levels/phases/p01/docs/logs/12R-P01-B1-R2.evidence.json` (validated: `PASS: 3, FAIL: 0, NOT EXERCISED: 0`).
- **Test-only delta (0 production, SQL, or doc changes since R1):**
  - Split `relay_level_tests.rs` (was 1,895 lines) into three family-scoped files all under 1,000 lines (`relay_level_tests.rs` 990 lines, `relay_level_carry_tests.rs` 818 lines, `relay_level_competing_tests.rs` 534 lines), adopting `12R-P01-B1-R1-S1`.
  - Resolved `12R-P01-B1-R1-F1` with three new tests:
    1. `relay_level_send_mixed_relay_and_user_destinations_report_strictest_limit_code`: single multi-destination `message.send` (`[channel, user]`) verifying user-tighter (`KnowledgeRelease`), desk-tighter (`RequestAboveLevel`), equal tie (`KnowledgeRelease`), and passing case.
    2. `relay_level_competing_commit_first_keeps_committed_allowance_after_later_rule_drop`: relay commits under rule 5 before rule drops `5 -> 3`, confirming committed `allowance` stays `5` and asked run admits at `(5, 4)`.
    3. `relay_level_competing_rule_lowered_still_above_content_retries_with_live_allowance`: rule lowers `5 -> 4` during commit while `content_level = 3`, confirming committed `allowance = 4` (never stale `5`) and asked run admits at `(4, 3)`, plus deferred-guard rejection of stale allowance `4` after `4 -> 3` drop.
- **Verification results (`12R-P01-B1-R2`):**
  - `relay_level_`: 12 passed, 0 failed (`relay_level_send_`: 4, `relay_level_carry_`: 2, `relay_level_run_`: 3, `relay_level_competing_`: 3) (`logs/12R-P01-B1-R2-relay-level.txt`, `logs/12R-P01-B1-R2-relay-level-list.txt`).
  - `source_modules`: 8 passed, 0 failed (`logs/12R-P01-B1-R2-source-modules.txt`).
  - `cargo fmt --check`, `git diff --check`, `cargo check --locked --offline --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`: all PASS (`logs/12R-P01-B1-R2-{fmt,diff-check,check,clippy}.txt`).
