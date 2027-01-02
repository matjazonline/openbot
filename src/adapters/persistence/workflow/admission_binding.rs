use super::{
    meta_financial,
    meta_financial_http::{ActiveRequest, Purpose, RequestPlan, RerunRender, VISIBILITY},
    *,
};
use crate::application::workflow::{
    AdmissionProtection, AdmissionSelection, AdmissionTarget, AdmitWorkflowRequest, DeliveryPolicy,
    manual::{manual_key, manual_trigger},
};
use crate::domain::entities::correlation::CorrelationId;
use binding::{BindingConfiguration, ConfiguredBinding};
use serde_json::{Value, json};

/// Versioned, unambiguous logical source identity. Trigger UUID is deliberately
/// excluded for externally identified events, allowing redelivery command aliases.
pub(super) struct SourceKey(String);
pub(super) enum AdmissionPayloadSource {
    Public,
    Message(Uuid),
}
impl SourceKey {
    pub(super) fn from_trigger(trigger: &TriggerRef) -> Self {
        let source = match trigger.source() {
            TriggerSource::Manual => json!(["manual", trigger.trigger_id().as_uuid()]),
            TriggerSource::Message { message_id } => json!(["message", message_id.as_uuid()]),
            TriggerSource::Schedule {
                schedule_id,
                occurrence_id,
            } => {
                json!(["schedule", schedule_id.as_uuid(), occurrence_id.as_uuid()])
            }
            TriggerSource::Webhook {
                trigger_id,
                delivery_id,
            } => {
                json!(["webhook", trigger_id.as_uuid(), delivery_id.as_uuid()])
            }
            TriggerSource::ChangeWatch {
                watcher_id,
                poll_id,
            } => {
                json!(["change_watch", watcher_id.as_uuid(), poll_id.as_uuid()])
            }
            TriggerSource::MeetingCompleted {
                meeting_id,
                generation,
                message_id,
            } => json!([
                "meeting.completed",
                meeting_id.as_uuid(),
                generation,
                message_id.as_uuid()
            ]),
            // A step child is `[.., null, ordinal]` (07-D1 §D1.2); a workflow tool call's child
            // is `[.., call, null]` (07-D2 §D2.3). Neither is admissible.
            TriggerSource::Child { parent } => {
                let execution = parent.execution();
                let (call, ordinal) = match parent {
                    ChildCause::Step(step) => (None, Some(step.ordinal().get())),
                    ChildCause::ToolCall(call) => (Some(call.call().as_uuid()), None),
                };
                json!([
                    "child",
                    execution.run_id().as_uuid(),
                    execution.execution_id().as_uuid(),
                    execution.step_id().as_str(),
                    call,
                    ordinal
                ])
            }
        };
        Self(format!("v1:{source}"))
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }

    /// The triggering message of a stored message key (none for any other source).
    pub(super) fn message(stored: &str) -> Option<Uuid> {
        let source: Value = serde_json::from_str(stored.strip_prefix("v1:")?).ok()?;
        match source.as_array().map(Vec::as_slice) {
            Some([kind, message]) if kind == "message" => Uuid::parse_str(message.as_str()?).ok(),
            Some([kind, meeting, generation, message])
                if kind == "meeting.completed"
                    && Uuid::parse_str(meeting.as_str()?).is_ok()
                    && generation.as_i64().is_some_and(|generation| generation > 0) =>
            {
                Uuid::parse_str(message.as_str()?).ok()
            }
            _ => None,
        }
    }

    /// The owning change-watcher of a stored change-watch key (none for any other source).
    pub(super) fn change_watcher(stored: &str) -> Option<ChangeWatcherId> {
        let source: Value = serde_json::from_str(stored.strip_prefix("v1:")?).ok()?;
        match source.as_array().map(Vec::as_slice) {
            Some([kind, watcher_id, poll_id]) if kind == "change_watch" => {
                let watcher = Uuid::parse_str(watcher_id.as_str()?).ok()?;
                let _poll = Uuid::parse_str(poll_id.as_str()?).ok()?;
                Some(ChangeWatcherId::new(watcher))
            }
            _ => None,
        }
    }

    /// Whether a stored key is a person's manual start (not a message, schedule or child).
    /// Anything unreadable is not (fail closed).
    pub(super) fn is_manual(stored: &str) -> bool {
        stored
            .strip_prefix("v1:")
            .and_then(|source| serde_json::from_str::<Value>(source).ok())
            .is_some_and(|source| {
                matches!(source.as_array().map(Vec::as_slice), Some([kind, _]) if kind == "manual")
            })
    }

    /// Only validated manual/schedule sources have the existing public admission-input stamp.
    /// A damaged or unknown stored key must never lower a message's payload classification.
    pub(super) fn payload_source(stored: &str) -> AppResult<AdmissionPayloadSource> {
        if stored.len() > 512 {
            return Err(invalid());
        }
        if let Some(message) = Self::message(stored) {
            return Ok(AdmissionPayloadSource::Message(message));
        }
        let document: Value = serde_json::from_str(stored.strip_prefix("v1:").ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
        let values = document.as_array().ok_or_else(invalid)?;
        let identities = match values.as_slice() {
            [_, trigger] if Self::is_manual(stored) => std::slice::from_ref(trigger),
            [kind, _, _]
                if matches!(kind.as_str(), Some("schedule" | "webhook" | "change_watch")) =>
            {
                &values[1..]
            }
            _ => return Err(invalid()),
        };
        for identity in identities {
            Uuid::parse_str(identity.as_str().ok_or_else(invalid)?).map_err(|_| invalid())?;
        }
        Ok(AdmissionPayloadSource::Public)
    }
}

#[async_trait]
impl WorkflowBindings for PostgresPersistence {
    async fn admission_binding(
        &self,
        request: &AdmitWorkflowRequest,
        mode: AdmissionMode,
    ) -> AppResult<Option<AdmissionBinding>> {
        let selection = {
            let mut tx = read_transaction(self).await?;
            let selected = select_metadata(&mut tx, request, mode).await?;
            tx.commit().await?;
            selected
        };
        let Some(selection) = selection else {
            return Ok(None);
        };
        let protection = protect_admission(self, request, selection).await?;
        let read = load_selection(self, request, mode, &selection, protection.as_ref()).await;
        let (binding, target) = match read {
            Ok(binding) => binding,
            Err(error) => {
                if let Some(protection) = &protection {
                    let _ = protection.finish().await;
                }
                return Err(error);
            }
        };
        let Some(binding) = binding else {
            if let Some(protection) = &protection {
                protection.finish().await?;
            }
            return Ok(None);
        };
        Ok(Some(AdmissionBinding {
            binding,
            saved: target != AdmissionTarget::Current,
            protection: protection.map(|proof| Arc::new(proof) as Arc<dyn AdmissionProtection>),
        }))
    }
}

async fn read_transaction(
    persistence: &PostgresPersistence,
) -> AppResult<Transaction<'_, Postgres>> {
    let mut tx = persistence.pool().begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

pub(crate) async fn binding_association(
    persistence: &PostgresPersistence,
    company: CompanyId,
    binding: WorkflowBindingId,
) -> AppResult<RelatedAssociation> {
    let (channel_id, principal_id, thread_id) = sqlx::query_as(
        "SELECT b.channel_id,b.principal_id,b.thread_id FROM workflow_bindings b
         WHERE (b.company_id,b.id)=($1,$2) AND NOT EXISTS(SELECT FROM native_mcp_brokers n
                 WHERE (n.company_id,n.workflow_binding_id)=(b.company_id,b.id))",
    )
    .bind(company.as_uuid())
    .bind(binding.as_uuid())
    .fetch_optional(persistence.pool())
    .await?
    .ok_or_else(missing)?;
    association::association_from_columns(association::AssociationColumns {
        channel_id,
        principal_id,
        thread_id,
    })
}

pub(crate) async fn is_restricted_binding(
    persistence: &PostgresPersistence,
    company: CompanyId,
    binding: WorkflowBindingId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_bindings b JOIN workflow_binding_revisions c
           ON (c.company_id,c.binding_id,c.revision)=(b.company_id,b.id,b.configuration_revision)
         WHERE (b.company_id,b.id)=($1,$2) AND (c.requires_meta_financial_scope OR EXISTS(SELECT FROM workflow_meta_financial_scopes s
              WHERE (s.company_id,s.binding_id,s.binding_revision)=(c.company_id,c.binding_id,c.revision))))",
    )
    .bind(company.as_uuid())
    .bind(binding.as_uuid())
    .fetch_one(persistence.pool())
    .await?)
}

pub(super) async fn select_metadata(
    db: &mut PgConnection,
    request: &AdmitWorkflowRequest,
    mode: AdmissionMode,
) -> AppResult<Option<AdmissionSelection>> {
    select_target(
        db,
        request.company_id,
        request.binding_id,
        &request.idempotency_key,
        &request.trigger,
        mode,
    )
    .await
}

async fn select_target(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    key: &IdempotencyKey,
    trigger: &TriggerRef,
    mode: AdmissionMode,
) -> AppResult<Option<AdmissionSelection>> {
    if trigger.company_id() != company {
        return Err(conflict());
    }
    let source = SourceKey::from_trigger(trigger);
    if let Some(run) = saved_run(db, company, binding, key, trigger, &source).await? {
        return Ok(Some(saved_selection(db, company, binding, run).await?));
    }
    let refused = admission_refusal::saved_outcome_metadata(
        db,
        admission_refusal::RefusalKey {
            company,
            binding,
            command: key,
            trigger,
            source: &source,
        },
    )
    .await?;
    if let Some(refused) = refused {
        return Ok(Some(
            refusal_selection(db, company, binding, &refused).await?,
        ));
    }
    if mode == AdmissionMode::ReplayOnly {
        return Ok(None);
    }
    let frozen = channel_reply::frozen_revision(db, company, binding, trigger).await?;
    revision_selection(db, company, binding, frozen, AdmissionTarget::Current, None).await
}

#[derive(sqlx::FromRow)]
struct ProtectionMetadata {
    revision: i64,
    version_id: Uuid,
    actor_id: Uuid,
    restricted: bool,
    scope_id: Option<Uuid>,
}

impl ProtectionMetadata {
    fn select(
        self,
        company: CompanyId,
        binding: WorkflowBindingId,
        target: AdmissionTarget,
        original_actor: Option<Uuid>,
    ) -> AppResult<AdmissionSelection> {
        if self.restricted != self.scope_id.is_some() {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        let revision = u64::try_from(self.revision)
            .ok()
            .and_then(BindingRevision::new)
            .ok_or_else(invalid)?;
        Ok(AdmissionSelection {
            company,
            binding,
            revision,
            version: VersionId::new(self.version_id),
            actor: WorkflowActor::authenticated(original_actor.unwrap_or(self.actor_id))?,
            financial_scope: self.scope_id,
            target,
        })
    }
}

pub(super) async fn saved_selection(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    run: Uuid,
) -> AppResult<AdmissionSelection> {
    let row: ProtectionMetadata = sqlx::query_as(
        "SELECT r.binding_revision AS revision,r.version_id,r.actor_id,
            c.requires_meta_financial_scope AS restricted,s.id AS scope_id
         FROM workflow_runs r
         JOIN workflow_binding_revisions c ON (c.company_id,c.binding_id,c.revision)=(r.company_id,r.binding_id,r.binding_revision)
         LEFT JOIN workflow_meta_financial_scopes s ON (s.company_id,s.binding_id,s.binding_revision)=(c.company_id,c.binding_id,c.revision)
         WHERE (r.company_id,r.id,r.binding_id)=($1,$2,$3)
           AND r.requires_meta_financial_scope=c.requires_meta_financial_scope
           AND (r.meta_financial_scope IS NOT NULL)=c.requires_meta_financial_scope",
    )
    .bind(company.as_uuid())
    .bind(run)
    .bind(binding.as_uuid())
    .fetch_optional(db)
    .await?
    .ok_or_else(missing)?;
    row.select(
        company,
        binding,
        AdmissionTarget::Run(RunId::new(run)),
        None,
    )
}

pub(super) async fn refusal_selection(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    refused: &admission_refusal::SavedRefusal,
) -> AppResult<AdmissionSelection> {
    revision_selection(
        db,
        company,
        binding,
        Some(admission_refusal::saved_revision(refused)?),
        AdmissionTarget::Refusal(refused.id),
        Some(refused.actor_id),
    )
    .await?
    .ok_or_else(missing)
}

async fn revision_selection(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    revision: Option<BindingRevision>,
    target: AdmissionTarget,
    original_actor: Option<Uuid>,
) -> AppResult<Option<AdmissionSelection>> {
    let revision = revision
        .map(|value| super::revision(value.get()))
        .transpose()?;
    let row: Option<ProtectionMetadata> = sqlx::query_as(
        "SELECT c.revision,c.version_id,c.run_as_user_id AS actor_id,
            c.requires_meta_financial_scope AS restricted,s.id AS scope_id
         FROM workflow_bindings b JOIN workflow_binding_revisions c
           ON (c.company_id,c.binding_id,c.revision)=(b.company_id,b.id,coalesce($3,b.configuration_revision))
         LEFT JOIN workflow_meta_financial_scopes s
           ON (s.company_id,s.binding_id,s.binding_revision)=(c.company_id,c.binding_id,c.revision)
         WHERE (b.company_id,b.id)=($1,$2) AND (b.active OR $4)",
    )
    .bind(company.as_uuid()).bind(binding.as_uuid()).bind(revision)
    .bind(target != AdmissionTarget::Current)
    .fetch_optional(db).await?;
    row.map(|row| row.select(company, binding, target, original_actor))
        .transpose()
}

struct BoundProtection {
    persistence: PostgresPersistence,
    selection: AdmissionSelection,
    actor: WorkflowActor,
    original: Option<RunId>,
    owned: Option<Arc<ActiveRequest>>,
}

#[async_trait]
impl AdmissionProtection for BoundProtection {
    fn selection(&self) -> AdmissionSelection {
        self.selection
    }

    fn expires_at(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        self.persistence
            .meta_financial_request
            .as_ref()
            .map(|request| request.expires_at())
    }

    async fn confirm_writer(&self) -> AppResult<()> {
        if let Some(original) = self.original {
            meta_financial::guard_rerun_request(
                &self.persistence,
                self.selection.company,
                original,
                self.actor.user_id(),
            )
            .await?;
        }
        self.check_target(Purpose::AdmitBinding).await
    }

    async fn finish(&self) -> AppResult<()> {
        if let Some(owned) = &self.owned {
            owned.finish(&self.persistence).await?;
        }
        Ok(())
    }
}

impl BoundProtection {
    async fn check_target(&self, purpose: Purpose) -> AppResult<()> {
        if let Some(scope) = self.selection.financial_scope {
            meta_financial::guard_binding_request(
                &self.persistence,
                self.selection.company,
                scope,
                self.selection.binding.as_uuid(),
                self.actor.user_id(),
                purpose,
            )
            .await?;
        }
        Ok(())
    }
}

async fn protect_admission(
    persistence: &PostgresPersistence,
    request: &AdmitWorkflowRequest,
    selection: AdmissionSelection,
) -> AppResult<Option<BoundProtection>> {
    let company = request.company_id;
    let actor = request.actor;
    let original_protected = match request.rerun_of {
        Some(original) => {
            meta_financial::is_restricted(persistence.pool(), company, original).await?
        }
        None => false,
    };
    if request.rerun_of.is_some() && original_protected != selection.financial_scope.is_some() {
        return Err(crate::application::workflow::meta_financial::denied());
    }
    if let Some(active) = &persistence.meta_financial_request
        && !active.matches_admission(selection)
    {
        return Err(selection_changed());
    }
    if selection.financial_scope.is_none() && !original_protected {
        return Ok(None);
    }
    if let Some(scope) = selection.financial_scope {
        if selection.actor != actor
            || request.history_session.is_some()
            || request.selection.is_some()
            || !matches!(
                request.trigger.source(),
                TriggerSource::Manual | TriggerSource::Schedule { .. }
            )
        {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        meta_financial::binding_request_scope(persistence, company, scope, actor.user_id()).await?;
    }
    let mut scoped = persistence.clone();
    let mut owned = None;
    if !scoped.has_meta_financial_request() {
        let mut plan = RequestPlan::new(
            company,
            actor,
            "workflow-admission",
            request.binding_id.as_uuid(),
            request.idempotency_key.as_str().as_bytes(),
        );
        plan.set_admission(selection);
        add_admission_purposes(&mut plan, persistence, selection, actor, request.rerun_of).await?;
        if let Some(active) = plan.admit(persistence, None).await? {
            #[cfg(test)]
            if let Some(invocation) = super::meta_r49_observation::invocation() {
                super::meta_r49_observation::record(|| {
                    super::meta_r49_observation::Evidence::Bound {
                        turn: active.fixture_identity(),
                        invocation,
                        company: selection.company.as_uuid(),
                        viewer: selection.actor.user_id(),
                        binding: selection.binding.as_uuid(),
                        revision: selection.revision.get(),
                        publication: selection.version.as_uuid(),
                        scope: selection.financial_scope,
                    }
                });
            }
            scoped = scoped.with_meta_financial_request(active.clone());
            owned = Some(active);
        }
    }
    Ok(Some(BoundProtection {
        persistence: scoped,
        selection,
        actor,
        original: request.rerun_of.filter(|_| original_protected),
        owned,
    }))
}

#[derive(Clone, Copy)]
pub(crate) enum RunRerunSurface {
    Html,
    SavedReview(ExecutionId),
}

pub(crate) async fn rerun_plan(
    persistence: &PostgresPersistence,
    company: CompanyId,
    actor: WorkflowActor,
    original: RunId,
    client_key: &str,
    surface: RunRerunSurface,
) -> AppResult<RequestPlan> {
    let mut plan = RequestPlan::new(
        company,
        actor,
        match surface {
            RunRerunSurface::Html => "html-rerun",
            RunRerunSurface::SavedReview(_) => "meta-review-retry",
        },
        original.as_uuid(),
        client_key.as_bytes(),
    );
    let original_scope =
        meta_financial::request_scope(persistence, company, original, Some(actor.user_id()))
            .await?;
    if let Some(scope) = &original_scope {
        let purposes: &[Purpose] = match surface {
            RunRerunSurface::Html => &VISIBILITY,
            RunRerunSurface::SavedReview(_) => &[Purpose::ReadReviewAssembly],
        };
        plan.add_scope(scope, original.as_uuid(), purposes);
    }
    let key = match (manual_key(client_key), surface) {
        (Ok(key), RunRerunSurface::Html) => key,
        (Ok(_), RunRerunSurface::SavedReview(_)) => {
            IdempotencyKey::parse(format!("r:{client_key}"))?
        }
        (Err(_), RunRerunSurface::Html) => {
            plan.add_rerun_panes(original.as_uuid(), original_scope.as_ref(), None);
            return Ok(plan);
        }
        (Err(error), RunRerunSurface::SavedReview(_)) => return Err(error),
    };
    let mut tx = read_transaction(persistence).await?;
    let binding: Uuid =
        sqlx::query_scalar("SELECT binding_id FROM workflow_runs WHERE (company_id,id)=($1,$2)")
            .bind(company.as_uuid())
            .bind(original.as_uuid())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
    let request = AdmitWorkflowRequest {
        company_id: company,
        actor,
        association: RelatedAssociation::Company,
        correlation_id: CorrelationId::new(),
        binding_id: WorkflowBindingId::new(binding),
        idempotency_key: key.clone(),
        trigger: TriggerRef::new(
            company,
            manual_trigger(company, &key),
            TriggerSource::Manual,
        )
        .map_err(|error| AppError::Internal(error.to_string()))?,
        input: Value::Null,
        rerun_of: Some(original),
        selection: None,
        history_session: None,
        expected_binding_revision: None,
        delivery_policy: DeliveryPolicy::Deliver,
        admission_claim: match surface {
            RunRerunSurface::Html => None,
            RunRerunSurface::SavedReview(execution) => {
                Some(AdmissionClaim::MetaReviewRerun(execution))
            }
        },
    };
    let selection = match select_metadata(&mut tx, &request, AdmissionMode::StartOrReplay).await {
        Ok(selection) => selection,
        Err(AppError::Conflict(_)) if matches!(surface, RunRerunSurface::Html) => {
            plan.add_rerun_panes(original.as_uuid(), original_scope.as_ref(), None);
            return Ok(plan);
        }
        Err(error) => return Err(error),
    };
    tx.commit().await?;
    if let Some(selection) = selection {
        if original_scope.is_some() != selection.financial_scope.is_some()
            || (selection.financial_scope.is_some() && selection.actor != actor)
        {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        add_admission_purposes(&mut plan, persistence, selection, actor, Some(original)).await?;
        plan.set_admission(selection);
    }
    if matches!(surface, RunRerunSurface::Html) {
        // A rerun's runtime scope is assigned by the lineage trigger from its original.
        plan.add_rerun_panes(
            original.as_uuid(),
            original_scope.as_ref(),
            original_scope.as_ref(),
        );
        plan.set_rerun(RerunRender {
            original,
            command: key,
            selection,
            runtime_scope: original_scope.as_ref().map(|scope| scope.id),
        });
    }
    Ok(plan)
}

pub(super) async fn add_admission_purposes(
    plan: &mut RequestPlan,
    persistence: &PostgresPersistence,
    selection: AdmissionSelection,
    actor: WorkflowActor,
    original: Option<RunId>,
) -> AppResult<()> {
    if let Some(original) = original {
        plan.add_run(persistence, original, &[Purpose::RerunOriginal])
            .await?;
    }
    if let Some(id) = selection.financial_scope {
        let scope = meta_financial::binding_request_scope(
            persistence,
            selection.company,
            id,
            actor.user_id(),
        )
        .await?;
        plan.add_scope(
            &scope,
            selection.binding.as_uuid(),
            &[Purpose::ReadBinding, Purpose::AdmitBinding],
        );
    }
    Ok(())
}

async fn load_selection(
    persistence: &PostgresPersistence,
    request: &AdmitWorkflowRequest,
    mode: AdmissionMode,
    selection: &AdmissionSelection,
    protection: Option<&BoundProtection>,
) -> AppResult<(Option<Arc<ConfiguredBinding>>, AdmissionTarget)> {
    if let Some(protection) = protection {
        protection.check_target(Purpose::ReadBinding).await?;
    }
    let mut tx = read_transaction(persistence).await?;
    let Some(actual) = select_metadata(&mut tx, request, mode).await? else {
        if protection.is_some() {
            return Err(selection_changed());
        }
        return Ok((None, AdmissionTarget::Current));
    };
    if (protection.is_some() || actual.financial_scope.is_some()) && &actual != selection {
        return Err(selection_changed());
    }
    let selection = actual;
    if let Some(protection) = protection {
        check_protected_local(
            &mut tx,
            selection,
            protection.original,
            protection.expires_at(),
            false,
        )
        .await?;
    }
    let binding = match selection.target {
        AdmissionTarget::Run(run) => Some(
            read_saved_binding(&mut tx, selection.company, selection.binding, run.as_uuid())
                .await?,
        ),
        AdmissionTarget::Refusal(_) => binding_rows::read_binding_at(
            &mut tx,
            selection.company,
            selection.binding,
            Some(selection.revision),
        )
        .await?
        .map(|state| state.configuration),
        AdmissionTarget::Current => {
            current_binding(
                &mut tx,
                selection.company,
                selection.binding,
                &request.trigger,
            )
            .await?
        }
    };
    if selection.financial_scope.is_some()
        && let Some(binding) = &binding
    {
        meta_financial::validate_token_configuration(binding)?;
    }
    tx.commit().await?;
    Ok((binding, selection.target))
}

pub(super) async fn require_current_selection(
    db: &mut PgConnection,
    command: &PreparedAdmission,
    frozen: Option<BindingRevision>,
) -> AppResult<bool> {
    let Some(actual) = revision_selection(
        db,
        command.company_id(),
        command.binding().id(),
        frozen,
        AdmissionTarget::Current,
        None,
    )
    .await?
    else {
        return Ok(false);
    };
    require_selection(db, command, &actual).await?;
    Ok(true)
}

pub(super) fn selection_changed() -> AppError {
    AppError::Conflict("The workflow binding changed. Retry with the same command key.".into())
}

pub(super) async fn require_selection(
    db: &mut PgConnection,
    command: &PreparedAdmission,
    actual: &AdmissionSelection,
) -> AppResult<()> {
    let planned = command.protection().map(AdmissionProtection::selection);
    if (actual.financial_scope.is_some() || planned.is_some()) && planned.as_ref() != Some(actual) {
        return Err(selection_changed());
    }
    verify_protected_local(db, command).await
}

pub(super) async fn verify_writer_target(
    db: &mut PgConnection,
    command: &PreparedAdmission,
) -> AppResult<()> {
    if command.protection().is_some() {
        let actual = select_target(
            db,
            command.company_id(),
            command.binding().id(),
            command.idempotency_key(),
            command.trigger(),
            command.mode(),
        )
        .await?
        .ok_or_else(selection_changed)?;
        require_selection(db, command, &actual).await?;
    }
    Ok(())
}

async fn verify_protected_local(
    db: &mut PgConnection,
    command: &PreparedAdmission,
) -> AppResult<()> {
    if let Some(protection) = command.protection() {
        check_protected_local(
            db,
            protection.selection(),
            command.rerun_of(),
            protection.expires_at(),
            true,
        )
        .await?;
    }
    Ok(())
}

async fn check_protected_local(
    db: &mut PgConnection,
    selected: AdmissionSelection,
    original: Option<RunId>,
    expires: Option<chrono::DateTime<chrono::Utc>>,
    write: bool,
) -> AppResult<()> {
    let denied = crate::application::workflow::meta_financial::denied;
    let Some(expires) = expires else {
        return Err(denied());
    };
    let mut scopes = Vec::with_capacity(2);
    if let Some(scope) = selected.financial_scope {
        scopes.push(scope);
    }
    if let Some(original) = original {
        let scope: Option<Uuid> = sqlx::query_scalar(
            "SELECT meta_financial_scope FROM workflow_runs WHERE (company_id,id,actor_id)=($1,$2,$3)",
        ).bind(selected.company.as_uuid()).bind(original.as_uuid()).bind(selected.actor.user_id())
        .fetch_optional(&mut *db).await?.ok_or_else(denied)?;
        scopes.push(scope.ok_or_else(denied)?);
    }
    scopes.sort_unstable();
    scopes.dedup();
    for scope in scopes {
        let live = if write {
            meta_financial::local_live_on(db, selected.company, scope).await?
        } else {
            meta_financial::local_live_read(db, selected.company, scope).await?
        };
        if !live {
            return Err(denied());
        }
    }
    let within_turn: bool = sqlx::query_scalar("SELECT clock_timestamp()<$1")
        .bind(expires)
        .fetch_one(db)
        .await?;
    if !within_turn {
        return Err(denied());
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct CommandRow {
    run_id: Uuid,
    binding_id: Uuid,
    source_key: String,
    trigger_id: Uuid,
}

async fn saved_run(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    key: &IdempotencyKey,
    trigger: &TriggerRef,
    source: &SourceKey,
) -> AppResult<Option<Uuid>> {
    let command = sqlx::query_as::<_, CommandRow>(
        "SELECT command.run_id, admission.binding_id, admission.source_key, command.trigger_id \
         FROM workflow_admission_commands AS command JOIN workflow_admissions AS admission \
           ON admission.company_id = command.company_id AND admission.run_id = command.run_id \
         WHERE command.company_id = $1 AND command.command_key = $2",
    )
    .bind(company.as_uuid())
    .bind(key.as_str())
    .fetch_optional(&mut *db)
    .await?;
    if let Some(command) = command {
        if command.binding_id != binding.as_uuid()
            || command.source_key != source.as_str()
            || command.trigger_id != trigger.trigger_id().as_uuid()
        {
            return Err(conflict());
        }
        return Ok(Some(command.run_id));
    }
    Ok(sqlx::query_scalar(
        "SELECT run_id FROM workflow_admissions \
         WHERE company_id = $1 AND binding_id = $2 AND source_key = $3",
    )
    .bind(company.as_uuid())
    .bind(binding.as_uuid())
    .bind(source.as_str())
    .fetch_optional(db)
    .await?)
}

async fn current_binding(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    trigger: &TriggerRef,
) -> AppResult<Option<Arc<ConfiguredBinding>>> {
    let frozen = channel_reply::frozen_revision(db, company, binding, trigger).await?;
    let Some(state) = binding_rows::read_binding_at(db, company, binding, frozen).await? else {
        return Ok(None);
    };
    Ok(binding_is_selectable(db, &state)
        .await?
        .then_some(state.configuration))
}

pub(super) async fn binding_is_selectable(
    db: &mut PgConnection,
    state: &BindingState,
) -> AppResult<bool> {
    if !state.active {
        return Ok(false);
    }
    let definition = state.configuration.bundle().compiled().graph().definition();
    definition_is_selectable(db, state.configuration.company_id(), definition.workflow_id).await
}

pub(super) async fn definition_is_selectable(
    db: &mut PgConnection,
    company: CompanyId,
    workflow: WorkflowId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT NOT archived FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .fetch_one(db)
    .await?)
}

#[derive(sqlx::FromRow)]
struct SavedBindingRow {
    workflow_id: Uuid,
    version_id: Uuid,
    binding_revision: i64,
    bundle: Vec<u8>,
    params: Value,
    resources: Value,
    actor_id: Uuid,
    escalation: Option<Value>,
}

/// A committed run's own configuration snapshot. It never reads the binding head or its
/// revisions, so replay survives their removal; the snapshot acts with the run's actor and
/// admits nothing further.
pub(super) async fn read_saved_binding(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    run: Uuid,
) -> AppResult<Arc<ConfiguredBinding>> {
    let row = sqlx::query_as::<_, SavedBindingRow>(
        "SELECT workflow_id, version_id, binding_revision, stored.bundle AS bundle, params, resources, actor_id, run.escalation \
         FROM workflow_runs AS run LEFT JOIN workflow_bundles AS stored ON stored.company_id=run.company_id AND stored.digest=run.bundle_digest WHERE run.company_id = $1 AND id = $2 AND binding_id = $3",
    )
    .bind(company.as_uuid())
    .bind(run)
    .bind(binding.as_uuid())
    .fetch_optional(db)
    .await?
    .ok_or_else(invalid)?;
    let bundle = restore_bundle(
        &row.bundle,
        &crate::adapters::workflow_source::WorkflowSourceDecoder,
    )?;
    let definition = bundle.compiled().graph().definition();
    if bundle.company_id() != company
        || definition.workflow_id.as_uuid() != row.workflow_id
        || definition.version_id.as_uuid() != row.version_id
    {
        return Err(invalid());
    }
    let revision =
        BindingRevision::new(u64::try_from(row.binding_revision).map_err(|_| invalid())?)
            .ok_or_else(invalid)?;
    ConfiguredBinding::new(
        BindingConfiguration {
            escalation: row
                .escalation
                .map(serde_json::from_value)
                .transpose()
                .map_err(|_| invalid())?,
            company_id: company,
            id: binding,
            revision,
            params: row.params,
            resources: serde_json::from_value(row.resources).map_err(|_| invalid())?,
            run_as: WorkflowActor::authenticated(row.actor_id).map_err(|_| invalid())?,
            message_trigger: None,
        },
        bundle,
    )
    .map(Arc::new)
    .map_err(|_| invalid())
}
