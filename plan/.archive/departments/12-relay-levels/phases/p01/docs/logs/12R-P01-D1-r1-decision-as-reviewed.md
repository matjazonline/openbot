## Architecture Gate `12R-P01-D1` (Revision 1)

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
   Single SQL source of truth for the request allowance on a relay target:
   - `actor IS NULL` -> `NULL::smallint` (system relay: level 0 only).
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

### D1.2 — Send / Release Boundary (`01A`)

1. **Plumbing `app_domain: Option<&str>`:**
   `knowledge_release::evaluate_on(db, app_domain, action, recipients)` accepts `app_domain: Option<&str>` (from
   `PostgresPersistence::app_domain()`). Every production workflow caller (`actions.rs`, `action_dispatch.rs`,
   `message_publish.rs`, `channel_reply_completion.rs`, `channel_reply_proposals.rs`, `channel_reply_publish_authority.rs`,
   `channel_reply_delivery.rs`, `channel_reply_publish.rs`, `channel_questions.rs`, `message_receipts.rs`,
   `batch_commit.rs`, `local_agents/{preparation,admission,delivery}.rs`) threads `self.app_domain()`.
   Also verify `WorkflowEngine::for_tests` (if it creates a `PostgresPersistence` without `app_domain`, keep callers' explicit
   `persistence.app_domain()`; `WorkflowEngine::for_tests(p: PostgresPersistence)` takes the caller's `PostgresPersistence`!).

2. **Sender identity resolution at release time:**
   In `knowledge_release.rs`, resolve `(sender_principal_id: Option<Uuid>, sender_agent_id: Option<Uuid>)` for the sending
   action using the same semantics as `message::message_author_on`:
   - `ToolCallOrigin::Agent(origin)` -> `sender_agent_id = Some(origin.agent.as_uuid())`,
     `sender_principal_id = SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2 AND kind='agent'`.
   - `ToolCallOrigin::ChannelFinal(_)` -> check binding's `member_principal_id` (room member), else `agent_history_exchanges.agent_id`
     for `(company, run, execution)`, else `workflow_runs.principal_id` if `principals.kind='agent'`.
   - `ToolCallOrigin::Workflow` -> `workflow_runs.principal_id` if `principals.kind='agent'`, else `(None, None)` (system).
   Note: if `sender_principal_id` is `None` (system author):
   - For `kind = 'reply'` targeting an internal desk/agent address -> `relay_limit = 0` (system relays stay level 0).
   - For `kind = 'channel'` targeting a desk (`channels.kind = 'desk'`) -> `message.send` writes directly to the desk
     (not via `message_internal_relays`), using `COALESCE(request_allowance($1, NULL, run_asking_unit($1, $2, NULL), desk.department_id), 0)`
     capped by `run.knowledge_ceiling` — matching `message_writer::send_admits_on` (same-unit desk -> `allowance = 9` ->
     `run.knowledge_ceiling`; cross-unit desk -> rule level or `0`).

3. **Exact `knowledge_message.sql` resolution (single MVCC statement):**
   Bind parameters: `$1 = company_id`, `$2 = run_id`, `$3 = requested jsonb`, `$4 = limit`, `$5 = app_domain Option<&str>`,
   `$6 = sender_principal_id Option<Uuid>`, `$7 = sender_agent_id Option<Uuid>`.
   - **`kind = 'channel'`:**
     - If target channel is a **desk** (`channels.kind = 'desk'`): regardless of `delivery_policy` (since `plan_channel`
       writes directly to the desk), emit `clearance = 'relay'`,
       `access_level = LEAST(run.knowledge_ceiling, COALESCE(public.request_allowance($1, $6, public.run_asking_unit($1, $2, $7), desk.department_id), 0::smallint))`.
     - If target channel is a **room** (`channels.kind = 'room'`): keep `clearance = 'internal'` (rooms do not use request rules).
     - If target channel does not exist: `valid = false` (returns `missing()`).
   - **`kind = 'reply'` with `delivery_policy <> 'in_app_only' AND audience <> 'internal_only' AND NOT in_room`:**
     - Resolve `effective_email = CASE WHEN receiver.frozen THEN receiver.recipient ELSE sender_identity_subject END`
       (where `sender_identity_subject` is `participant_identities.subject` for `source.sender_identity` with `transport = 'email'`).
     - Match internal platform address **strictly with `$5` (`app_domain`)**:
       when `$5 IS NOT NULL AND btrim($5) <> ''`, match `addresses AS addr` (`addr.company_id = $1`) where
       `lower(effective_email) = lower(addr.slug::text || '@' || company.slug::text || '.' || lower(btrim($5)))`
       and the target is EITHER a desk (`channels.kind = 'desk'`) OR an agent principal (`principals.kind = 'agent'`).
       Never match by `company.slug` alone, and never treat rooms or person platform addresses as `'relay'`.
     - If matched as an internal relay target:
       - `target_unit = COALESCE(target_desk.department_id, target_agent_home.department_id)`.
       - `relay_limit = CASE WHEN $6::uuid IS NULL THEN 0::smallint ELSE LEAST(run.knowledge_ceiling, COALESCE(public.request_allowance($1, $6, public.run_asking_unit($1, $2, $7), target_unit), 0::smallint)) END`.
       - Emit `clearance = 'relay'`, `access_level = relay_limit`.
       - On the `'thread'` arm for this same reply: emit one row per distinct `person`/`external` principal in
         `thread_principals` for `(source.channel_id, source.thread_id)` ONLY (no synthetic `kind = NULL` row when the
         thread has zero human/external participants, so agent-only threads are not dropped to 0!). If a human/external
         participant IS present on the thread, their level still enters the `min`.
     - If NOT matched as a desk/agent internal platform address:
       - Existing `'email'` + `'thread'` behavior is 100% unchanged (verified company person -> member level; external/unverified/
         spoofed domain -> `kind = NULL` -> `PUBLIC` (0); room address -> `PUBLIC` (0)).
   - **`kind = 'user'` (`delivery_policy <> 'in_app_only'`):** unchanged (verified company person -> member level, else `PUBLIC`).
   - **`kind = 'reply'` with `in_app_only`, `internal_only`, or `in_room`:** unchanged (`clearance = 'internal'`).

4. **Typed refusal separation (`request.above_level` vs `knowledge.audience_below_content`):**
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
   - **Wiring `AppError::RequestAboveLevel { content, limit }` across all consumers:**
     - `src/application/app_error.rs`: `pub const REQUEST_ABOVE_LEVEL: &str = "request.above_level";` and `AppError::RequestAboveLevel { content, limit }` (`"This run has read content at level {content}; the destination accepts this request up to level {limit}"`).
     - `src/domain/workflow/outcome.rs`: `pub const REQUEST_ABOVE_LEVEL: &str = "request.above_level";` and `StepFailure::from_request_above_level(refusal: KnowledgeRefusal)`.
     - `src/application/workflow/actions/failure.rs` (`action_step_failure`): maps `Preparation/Dispatch(AppError::RequestAboveLevel { content, limit })` -> `StepFailure::from_request_above_level(...)` (Terminal, SafeToRetry).
     - `src/adapters/harness/rig/workflow.rs` (`failure`): maps `AppError::RequestAboveLevel` -> `StepFailure::from_request_above_level(...)`.
     - `src/adapters/workflow_agent/mod.rs` (`dispatch`): maps `Err(AppError::RequestAboveLevel { content, limit })` -> `AgentToolObservation::Completed(tool_error(REQUEST_ABOVE_LEVEL, &format!("This run has read content at level {}; the destination accepts this request up to level {}", content.as_i16(), limit.as_i16())))`.
     - `src/application/workflow/channel_reply/publication.rs`: add `ReplyPublicationFailure::RequestAboveLevel` (`#[serde(rename = "request.above_level")]`), wired in `channel_reply_publish_authority.rs`, `channel_reply/publisher.rs`, `channel_reply_refusal.rs`, `channel_reply_resume.rs`, `recovery.rs`, `pending_recovery.rs`, `attention.rs`.
     - `src/adapters/persistence/workflow/action_dispatch.rs::release_permits`, `channel_questions.rs::release_refusal_on`, `local_agents/{continuation,workflow/mod}.rs`, `inbound_event_worker.rs::classify_commit_error`, `agent_publication/commands.rs::publication_failure`, `http/app_error_impl.rs::into_response` (HTTP 422 with code `"request_above_level"` / `"request.above_level"` matching `KnowledgeRelease`).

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

### D1.4 — Asked Run Admission, History Audience, and Memory Ceiling (`01C`)

1. **Admission (`knowledge.rs::admission_levels_on` + `message_admission.rs::classify`):**
   For `TriggerSource::Message { message_id }`:
   - Query `messages` (`access_level`, `role`, `content_exact`) LEFT JOIN `message_internal_relays`
     (`sender_principal_id`, `sender_ceiling`, `allowance`) on `(company_id, message_id)`.
   - If `sender_principal_id IS NULL` (ordinary message or system relay):
     - Existing rule unchanged (`ceiling = thread_audience_on(...)`, `content > ceiling` -> `AppError::KnowledgeTrigger` ->
       `knowledge.trigger_above_ceiling`).
   - If `sender_principal_id IS NOT NULL` (agent relay):
     - `sender_ceiling = AccessLevel::try_from(row.sender_ceiling)?`
     - `allowance = row.allowance.map(AccessLevel::try_from).transpose()?.unwrap_or(AccessLevel::PUBLIC)`
     - `run_as = actor_level_on(db, company, Some(command.binding().run_as().user_id())).await?`
     - `human_readers = thread_readers_on(...)` (empty on an agent-only thread).
     - `ceiling = AccessLevel::lowest([sender_ceiling, allowance, run_as].into_iter().chain(human_readers))`
     - `content = AccessLevel::try_from(row.access_level)?` (equals `relay.content_level` by guard).
     - If `content > ceiling`: return `Err(AppError::RequestAboveLevel { content, limit: ceiling })`.
       `message_admission::classify` settles it permanently as `BindingOutcome::Refused(REQUEST_ABOVE_LEVEL)` (`"request.above_level"`).
     - Otherwise: admit with `RunKnowledge::new(ceiling, content)` and `exact = stored_message_exactness(&row.role, row.content_exact)?`.

2. **Shared ceiling helper for History Audience (`01C.2`) and Memory Ceiling (`01C.3`):**
   In `src/adapters/persistence/workflow/knowledge.rs`:
   - Replace `call_ceiling_on` with `agent_request_ceiling_on(db, company, run) -> AppResult<Option<AccessLevel>>`:
     Returns `Some(run.knowledge_ceiling)` when `run` is:
     (a) a `workflow_channel_calls` child (`child_run_id = run.id`), OR
     (b) a run (or child descendant of one via `parent_run_id`, bounded recursive CTE depth 16) whose root `workflow_admissions`
         row has `(substring(source_key FROM 4)::jsonb->>0) = 'message'` and that `message_id` has a row in
         `message_internal_relays` with `sender_principal_id IS NOT NULL`.
     (Using `workflow_admissions` rather than `workflow_message_intents` covers BOTH production intent-driven admissions AND
     direct `admit_workflow(TriggerSource::Message { .. })` admissions!)
   - Add `pub(super) async fn thread_destination_level_on(db, company, run, target, thread_id) -> AppResult<AccessLevel>`:
     ```rust
     let readers = thread_readers_on(db, company, target, thread_id).await?;
     match agent_request_ceiling_on(db, company, run).await? {
         Some(ceiling) => Ok(AccessLevel::lowest(readers.into_iter().chain([ceiling]))),
         None => Ok(audience_level(readers)),
     }
     ```
   - Update `knowledge::destination_level_on` (`RelatedAssociation::Thread`) to call `thread_destination_level_on`.
     This covers `memory_steps::read_ceiling_for`, memory search/save tools, and memory recall scopes automatically!
   - Update `agent_history/frozen.rs::audience_on` (`(Some("thread"), RelatedAssociation::Thread { target, thread_id })`)
     to call `knowledge::thread_destination_level_on(db, scope.company, scope.run, target, thread_id)`.
     - On an agent-only relay thread (or `channel.call` child thread), `readers` is empty, so destination is `ceiling` (the
       asked run's admitted ceiling) — NOT 0!
     - If a lower-cleared human is added to the thread later, `readers` contains their level, which lowers destination below
       `content` and refuses history resume with `knowledge.audience_below_content`!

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
  6. *Human added to an agent-only relay thread during/after asked run:* both `thread_destination_level_on` (history/memory)
     and `knowledge_message.sql` (`'thread'` arm) include the human reader's level.
  7. *Spoofed external domain (`finance@acme.evil.com`):* `knowledge_message.sql` requires exact `app_domain` match; never
     classified as `'relay'`, refused at level 0 with `knowledge.audience_below_content`.

---

### D1.6 — Contract Impact & Documentation (`01D`)

- **Docs to update in `01D`:**
  - `docs/inter_channel_agent_communication.md`: document carried level on internal relays, ceiling formula
    `min(sender ceiling, request allowance, run_as)`, `request.above_level`, one-way behavior vs `channel.call`.
  - `docs/custom_tools.md`: document `message.send` / `message.reply` / `message.ask` internal-relay level cap and
    `request.above_level` refusal.
  - `docs/agent-builder-context.md`: update cross-unit relay level description (replaces "level 0 only" note).
  - Check `docs/departments.md`, `docs/agent-authoring.md`, `docs/workflow-operations.md` for any stale "relays carry level 0"
    notes left by Plan 11 p05 and align them cleanly.
- **Planned focused test families (all verified with `--list` nonzero and run against `openbot_p12p01_mac02_test`):**
  1. `relay_level_send_`:
     - same-unit desk and agent sends above 0 succeed;
     - cross-unit desk (`message.send` and `message.reply`) & agent address at/below rule succeed, above rule refused with
       `request.above_level` naming both levels (step & tool);
     - public desk / open-to-public agent with no rule caps at 0 (`request.above_level`);
     - room target does not use request rules (keeps existing rule);
     - external / spoofed domain (`finance@acme.evil.com`) and low-cleared human on thread keep `knowledge.audience_below_content`;
     - sender ceiling lower than rule (`ceiling = 2, rule = 5`) caps release at `min(ceiling, rule) = 2`.
  2. `relay_level_carry_`:
     - relayed message carries `content_level`, `content_exact` (`true` and `false` both verified), `sender_ceiling`, `allowance`
       on `message_internal_relays`, and stamps inbound `messages.access_level` and `messages.content_exact`;
     - person below stamped level reading the thread gets restricted placeholder (`Restricted message`, no body/attachments);
     - direct SQL forgery of `content_level`, `content_exact`, `sender_ceiling`, `messages.access_level`, or `allowance` is
       refused by `message_internal_relay_guard` / `message_internal_relay_target_guard` / table CHECK;
     - system relay keeps NULL agent fields and level 0.
  3. `relay_level_run_`:
     - asked run on agent-only thread admits with `ceiling = min(sender_ceiling, allowance, run_as)`, `content_level = relay.content_level`,
       `content_exact = relay.content_exact`;
     - asked run whose `run_as` is below `content_level` refuses admission permanently with `request.above_level`;
     - asked run's history (`agent_history/frozen.rs::audience_on`) and memory ceiling (`knowledge::destination_level_on`)
       use the carried ceiling (do not drop to 0 on agent-only thread), and drop if a lower-cleared human joins the thread;
     - child run of an asked run inherits the relay-backed ceiling;
     - same-unit agents exchange content above 0 end-to-end without an explicit request rule.
  4. `relay_level_competing_`:
     - real concurrent two-transaction test: relay commit holds transaction after `prove_internal_relay` + `associate_threads`
       while a second connection lowers (or removes on a public desk) the request rule and commits -> first transaction fails
       at `COMMIT` with `message_internal_relay_target_guard` (`AppError::Superseded`), nothing committed -> retry refuses
       permanently (`dead_letter`) when lowered below `content_level`, or commits with the lower `allowance` when still `>= content_level`.
