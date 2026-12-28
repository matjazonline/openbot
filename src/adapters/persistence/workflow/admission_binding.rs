use super::*;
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
        company: CompanyId,
        binding: WorkflowBindingId,
        key: &IdempotencyKey,
        trigger: &TriggerRef,
        mode: AdmissionMode,
    ) -> AppResult<Option<AdmissionBinding>> {
        if trigger.company_id() != company {
            return Err(conflict());
        }
        let source = SourceKey::from_trigger(trigger);
        let mut tx = self.pool.begin().await?;
        // The command/source lookup, saved snapshot, and fallback head/version
        // must describe one committed snapshot. This read grants no authority;
        // the admission writer must reauthorize and close selection races.
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let saved = saved_run(&mut tx, company, binding, key, trigger, &source).await?;
        let selected = if let Some(run) = saved {
            Some(AdmissionBinding {
                binding: read_saved_binding(&mut tx, company, binding, run).await?,
                saved: true,
            })
        } else if let Some(binding) = admission_refusal::saved_binding_on(
            &mut tx,
            admission_refusal::RefusalKey {
                company,
                binding,
                command: key,
                trigger,
                source: &source,
            },
        )
        .await?
        {
            Some(AdmissionBinding {
                binding,
                saved: true,
            })
        } else if mode == AdmissionMode::ReplayOnly {
            None
        } else {
            current_binding(&mut tx, company, binding, trigger)
                .await?
                .map(|binding| AdmissionBinding {
                    binding,
                    saved: false,
                })
        };
        tx.commit().await?;
        Ok(selected)
    }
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
