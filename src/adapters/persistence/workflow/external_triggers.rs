//! PostgreSQL adapter for external trigger admission preflight, atomic in-transaction burst &
//! company concurrency quotas, firing ledger maintenance, and refusal telemetry
//! (plan/.archive/07-external-event-triggers 01A).

use super::admission_source::LockedExternalTrigger;
use super::*;
use crate::application::workflow::trigger_admission::{
    DEFAULT_EXTERNAL_TRIGGER_COMPANY_CONCURRENCY_LIMIT, ExternalTriggerAdmissionStore,
    ExternalTriggerContext, ExternalTriggerPreflight,
    MAX_EXTERNAL_TRIGGER_COMPANY_CONCURRENCY_LIMIT, WebhookDeliveryFence,
};

#[derive(sqlx::FromRow)]
struct TriggerInspectRow {
    workflow_binding_id: Uuid,
    channel_id: Option<Uuid>,
    status: String,
    max_runs_per_minute: i32,
}

#[async_trait]
impl ExternalTriggerAdmissionStore for PostgresPersistence {
    async fn inspect_external_trigger(
        &self,
        company: CompanyId,
        kind: WorkflowTriggerKind,
        trigger_row_id: Uuid,
    ) -> AppResult<ExternalTriggerPreflight> {
        let query = match kind {
            WorkflowTriggerKind::Webhook => {
                "SELECT workflow_binding_id, channel_id, status, max_runs_per_minute \
                 FROM workflow_webhook_triggers WHERE company_id = $1 AND id = $2"
            }
            WorkflowTriggerKind::ChangeWatch => {
                "SELECT workflow_binding_id, channel_id, status, max_runs_per_minute \
                 FROM workflow_change_watchers WHERE company_id = $1 AND id = $2"
            }
            WorkflowTriggerKind::Message | WorkflowTriggerKind::Schedule => {
                return Err(AppError::BadRequest(
                    "External trigger preflight requires webhook or change_watch trigger kind"
                        .into(),
                ));
            }
        };

        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;

        let Some(trigger) = sqlx::query_as::<_, TriggerInspectRow>(query)
            .bind(company.as_uuid())
            .bind(trigger_row_id)
            .fetch_optional(&mut *tx)
            .await?
        else {
            tx.rollback().await?;
            return Ok(ExternalTriggerPreflight::TriggerNotFound);
        };

        let status: crate::domain::workflow::ExternalTriggerStatus = trigger
            .status
            .parse()
            .map_err(|_| AppError::Database("Invalid external trigger status".into()))?;
        if status != crate::domain::workflow::ExternalTriggerStatus::Active {
            tx.rollback().await?;
            return Ok(ExternalTriggerPreflight::TriggerPaused);
        }

        let binding_id = WorkflowBindingId::new(trigger.workflow_binding_id);
        let Some(current) =
            binding_rows::read_binding_at(&mut tx, company, binding_id, None).await?
        else {
            tx.rollback().await?;
            return Ok(ExternalTriggerPreflight::BindingUnavailable);
        };

        if !current.active {
            tx.rollback().await?;
            return Ok(ExternalTriggerPreflight::BindingPaused);
        }

        let association = match trigger.channel_id {
            Some(channel_id) => RelatedAssociation::Channel(RelatedChannelId::new(channel_id)),
            None => RelatedAssociation::Company,
        };
        if current.association != association {
            tx.rollback().await?;
            return Ok(ExternalTriggerPreflight::BindingUnavailable);
        }

        if let RelatedAssociation::Channel(desk) = association {
            match crate::adapters::persistence::department::require_active_desk_on(
                &mut tx,
                company,
                desk.as_uuid(),
            )
            .await
            {
                Ok(()) => {}
                Err(AppError::UnitArchived) => {
                    tx.rollback().await?;
                    return Ok(ExternalTriggerPreflight::UnitArchived);
                }
                Err(AppError::NotFound(_)) => {
                    tx.rollback().await?;
                    return Ok(ExternalTriggerPreflight::BindingUnavailable);
                }
                Err(error) => return Err(error),
            }
        }

        let run_as = current.configuration.run_as();
        match management::authorize_association_on(&mut tx, company, run_as, association).await {
            Ok(_) => {}
            Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {
                tx.rollback().await?;
                return Ok(ExternalTriggerPreflight::ActorInactive);
            }
            Err(error) => return Err(error),
        }
        match association::authorize_association(&mut tx, company, run_as, association).await {
            Ok(()) => {}
            Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {
                tx.rollback().await?;
                return Ok(ExternalTriggerPreflight::ActorInactive);
            }
            Err(error) => return Err(error),
        }
        match bindings::verify_selection(&mut tx, &current.configuration).await {
            Ok(()) => {}
            Err(AppError::NotFound(_)) => {
                tx.rollback().await?;
                return Ok(ExternalTriggerPreflight::BindingUnavailable);
            }
            Err(error) => return Err(error),
        }

        let max_runs_per_minute =
            u32::try_from(trigger.max_runs_per_minute).map_err(|_| invalid())?;
        tx.rollback().await?;
        Ok(ExternalTriggerPreflight::Ready(ExternalTriggerContext {
            binding_id,
            binding_revision: current.configuration.revision(),
            run_as,
            association,
            max_runs_per_minute,
        }))
    }

    async fn record_external_trigger_refusal(
        &self,
        company: CompanyId,
        kind: WorkflowTriggerKind,
        trigger_row_id: Uuid,
        refusal_code: &'static str,
    ) -> AppResult<()> {
        let query = match kind {
            WorkflowTriggerKind::Webhook => {
                "UPDATE workflow_webhook_triggers \
                 SET last_refused_at = clock_timestamp(), last_refusal_code = $3, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2"
            }
            WorkflowTriggerKind::ChangeWatch => {
                "UPDATE workflow_change_watchers \
                 SET last_refused_at = clock_timestamp(), last_refusal_code = $3, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2"
            }
            WorkflowTriggerKind::Message | WorkflowTriggerKind::Schedule => {
                return Err(AppError::BadRequest(
                    "External trigger refusal recording requires webhook or change_watch kind"
                        .into(),
                ));
            }
        };
        sqlx::query(query)
            .bind(company.as_uuid())
            .bind(trigger_row_id)
            .bind(refusal_code)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn delivery_lease_active(
        &self,
        company: CompanyId,
        trigger_row_id: Uuid,
        lease: WebhookDeliveryFence,
    ) -> AppResult<bool> {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM workflow_webhook_deliveries \
                 WHERE company_id = $1 AND id = $2 AND trigger_id = $3 \
                   AND status = 'processing' \
                   AND execution_id = $4 AND owner_worker_id = $5 \
                   AND lock_expires_at > clock_timestamp() \
             )",
        )
        .bind(company.as_uuid())
        .bind(lease.delivery_id)
        .bind(trigger_row_id)
        .bind(lease.execution_id)
        .bind(lease.owner_worker_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(active)
    }

    async fn watcher_lease_active(
        &self,
        company: CompanyId,
        watcher_id: Uuid,
        owner_worker_id: Uuid,
        lease_generation: Uuid,
    ) -> AppResult<bool> {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM workflow_change_watchers \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'active' \
                   AND lease_owner_worker_id = $3 \
                   AND lease_generation = $4 \
                   AND lease_expires_at > clock_timestamp() \
             )",
        )
        .bind(company.as_uuid())
        .bind(watcher_id)
        .bind(owner_worker_id)
        .bind(lease_generation)
        .fetch_one(&self.pool)
        .await?;
        Ok(active)
    }
}

/// The runs a company's external triggers hold open, as its ceiling counts them.
pub(super) const ACTIVE_TRIGGER_RUNS_SQL: &str = "SELECT COUNT(*) FROM workflow_external_trigger_firings AS firing \
     JOIN workflow_runs AS run ON run.company_id = firing.company_id AND run.id = firing.run_id \
     WHERE firing.company_id = $1 \
       AND run.state IN ('queued', 'running') AND run.deadline > clock_timestamp()";

/// Atomic in-transaction per-trigger 60-second burst cap and per-company active run ceiling.
/// Called inside `PostgresPersistence::admit` AFTER `admission_replay::resolve` and `verify_current`,
/// while holding the trigger row `FOR UPDATE` lock.
pub(super) async fn check_quotas_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    trigger: &LockedExternalTrigger,
) -> AppResult<()> {
    let recent_firings: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_external_trigger_firings \
         WHERE company_id = $1 AND trigger_kind = $2 AND trigger_id = $3 \
           AND admitted_at > clock_timestamp() - interval '60 seconds'",
    )
    .bind(command.company_id().as_uuid())
    .bind(trigger.kind.as_str())
    .bind(trigger.trigger_row_id)
    .fetch_one(&mut **tx)
    .await?;
    if recent_firings >= i64::from(trigger.max_runs_per_minute) {
        return Err(AppError::TriggerRateLimited);
    }

    let company_limit = match command.admission_claim() {
        Some(AdmissionClaim::ExternalTrigger(claim)) => claim
            .company_concurrency_limit
            .clamp(1, MAX_EXTERNAL_TRIGGER_COMPANY_CONCURRENCY_LIMIT),
        _ => DEFAULT_EXTERNAL_TRIGGER_COMPANY_CONCURRENCY_LIMIT,
    };

    // Transaction-scoped advisory lock serializes per-company concurrency checks across distinct
    // triggers without competing with `companies` row locks.
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('external_trigger_company_quota:' || $1::text, 0))",
    )
    .bind(command.company_id().as_uuid())
    .execute(&mut **tx)
    .await?;

    // Finding 03 #3: only runs admitted through external triggers count, which are exactly the
    // runs in the firings ledger; chat, schedule, manual and child runs never block a webhook.
    let active_runs: i64 = sqlx::query_scalar(ACTIVE_TRIGGER_RUNS_SQL)
        .bind(command.company_id().as_uuid())
        .fetch_one(&mut **tx)
        .await?;
    if active_runs >= i64::from(company_limit) {
        return Err(AppError::TriggerConcurrencyLimit);
    }
    Ok(())
}

/// Record the admitted firing in the bounded 60s window ledger and update `last_fired_at`
/// atomically in the same transaction as `workflow_runs` creation.
pub(super) async fn record_firing_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    trigger: &LockedExternalTrigger,
    run_id: RunId,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO workflow_external_trigger_firings (company_id, trigger_kind, trigger_id, run_id, admitted_at) \
         VALUES ($1, $2, $3, $4, clock_timestamp())",
    )
    .bind(company.as_uuid())
    .bind(trigger.kind.as_str())
    .bind(trigger.trigger_row_id)
    .bind(run_id.as_uuid())
    .execute(&mut **tx)
    .await?;

    sqlx::query(
        "DELETE FROM workflow_external_trigger_firings AS firing \
         WHERE firing.company_id = $1 AND firing.trigger_kind = $2 AND firing.trigger_id = $3 \
           AND firing.admitted_at < clock_timestamp() - interval '1 hour' \
           AND NOT EXISTS ( \
               SELECT 1 FROM workflow_runs AS run \
                WHERE run.company_id = firing.company_id AND run.id = firing.run_id \
                  AND run.state IN ('queued', 'running'))",
    )
    .bind(company.as_uuid())
    .bind(trigger.kind.as_str())
    .bind(trigger.trigger_row_id)
    .execute(&mut **tx)
    .await?;

    let update = match trigger.kind {
        WorkflowTriggerKind::Webhook => {
            "UPDATE workflow_webhook_triggers \
             SET last_fired_at = clock_timestamp(), updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2"
        }
        WorkflowTriggerKind::ChangeWatch => {
            "UPDATE workflow_change_watchers \
             SET last_fired_at = clock_timestamp(), updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2"
        }
        WorkflowTriggerKind::Message | WorkflowTriggerKind::Schedule => return Ok(()),
    };
    sqlx::query(update)
        .bind(company.as_uuid())
        .bind(trigger.trigger_row_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
