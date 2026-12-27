//! Admission and live authority for a typed sandbox execution seat.

use super::*;
use crate::{
    application::workflow::binding::{BindingRunAs, ConfiguredBinding},
    entities::access_level::{AccessLevel, RunKnowledge},
};
use serde_json::Value;
use sqlx::{Postgres, Transaction};

pub(super) struct ControlledAdmission<'a> {
    pub company: CompanyId,
    pub binding: &'a ConfiguredBinding,
    pub association: RelatedAssociation,
    pub content: AccessLevel,
    pub exact: bool,
    pub trigger: TriggerRef,
    pub correlation: Uuid,
    pub input: &'a Value,
    pub control: Uuid,
    pub room: Option<agent_manifest::RoomCapture>,
}

pub(super) async fn admit_on(
    tx: &mut Transaction<'_, Postgres>,
    command: ControlledAdmission<'_>,
) -> AppResult<RunId> {
    let source = admission_binding::SourceKey::from_trigger(&command.trigger);
    let company = command.company;
    let (seat, ceiling) = seat_for_binding_on(
        tx,
        command.company,
        command.binding,
        command.association,
        command.control,
    )
    .await?;
    if command.content > ceiling {
        return Err(AppError::RequestAboveLevel {
            content: command.content,
            limit: ceiling,
        });
    }
    let previous: Option<Uuid> = sqlx::query_scalar(
        "SELECT run.id FROM workflow_admissions AS admission
           JOIN workflow_runs AS run ON run.company_id=admission.company_id AND run.id=admission.run_id
          WHERE admission.company_id=$1 AND admission.binding_id=$2 AND admission.source_key=$3
            AND run.origin_sandbox_control_id=$4 AND run.binding_revision=$5",
    ).bind(company.as_uuid()).bind(command.binding.id().as_uuid()).bind(source.as_str())
        .bind(command.control).bind(revision(command.binding.revision().get())?)
        .fetch_optional(&mut **tx).await?;
    if let Some(run) = previous {
        return Ok(RunId::new(run));
    }
    let bound = command.binding.bundle();
    bound
        .compiled()
        .validate_input(command.input)
        .map_err(|error| AppError::BadRequest(error.message.into()))?;
    admission::refuse_archived_desk_on(tx, company, command.association).await?;
    let limits = work_limits::company_on(tx, company).await?;
    work_limits::check_queue_on(tx, company, limits.queued_runs).await?;
    let run = RunId::new(Uuid::new_v4());
    let capture = agent_manifest::CaptureScope {
        company,
        binding: command.binding,
        association: command.association,
        scope_root: run,
        room: command.room,
    };
    let manifest = agent_manifest::capture_on(tx, capture).await?;
    let goal = goals::resolve_on(tx, company, goals::GoalOrigin::of(command.association)).await?;
    admission_write::insert_run(
        tx,
        &admission_write::RunRow {
            company,
            run,
            binding: command.binding,
            association: command.association,
            knowledge: RunKnowledge::new(ceiling, command.content).map_err(|_| invalid())?,
            content_exact: command.exact,
            seat,
            trigger: command.trigger.trigger_id(),
            correlation: command.correlation,
            input: command.input,
            google_selection: None,
            deadline: admission_write::RunDeadline::AdmissionWindow,
            parent: None,
            rerun_of: None,
            delivery_policy: DeliveryPolicy::InAppOnly,
            native_mcp_call: None,
            goal,
        },
    )
    .await?;
    agent_manifest::persist_on(tx, &manifest).await?;
    admission_write::insert_first_job(
        tx,
        &admission_write::FirstJob {
            company,
            run,
            execution: ExecutionId::new(Uuid::new_v4()),
            entry: &bound.compiled().graph().definition().entry,
            association: command.association,
            correlation: command.correlation,
        },
    )
    .await?;
    admission_write::insert_admission(tx, company, command.binding.id(), &source, run).await?;
    admission_write::insert_admitted(tx, company, run, None).await?;
    run_scopes::capture_on(tx, capture, &manifest).await?;
    crate::adapters::persistence::unit_budgets::check_admission_on(tx, company, run).await?;
    Ok(run)
}

pub(super) async fn seat_for_binding_on(
    db: &mut PgConnection,
    company: CompanyId,
    binding: &ConfiguredBinding,
    association: RelatedAssociation,
    control: Uuid,
) -> AppResult<(admission_write::RunSeat, AccessLevel)> {
    let BindingRunAs::StandIn(principal) = binding.run_as() else {
        return Err(missing());
    };
    let (incarnation, level) =
        bindings::check_standin_association_on(db, company, principal, association).await?;
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM sandbox_control_receipts AS receipt
              JOIN sandbox_companies AS sandbox ON sandbox.company_id=receipt.company_id
              JOIN workflow_binding_revisions AS config ON config.company_id=receipt.company_id
               AND config.binding_id=$3 AND config.revision=$4
             WHERE receipt.company_id=$1 AND receipt.id=$2
               AND sandbox.status='ready' AND sandbox.expires_at>clock_timestamp()
               AND (receipt.eval_run_id IS NULL OR receipt.eval_run_id=sandbox.locked_by_eval_run_id)
               AND config.run_as_standin_principal_id=$5 AND config.run_as_standin_membership_id=$6
        )",
    )
    .bind(company.as_uuid())
    .bind(control)
    .bind(binding.id().as_uuid())
    .bind(revision(binding.revision().get())?)
    .bind(principal.as_uuid())
    .bind(incarnation)
    .fetch_one(db)
    .await?;
    if !valid {
        return Err(missing());
    }
    Ok((
        admission_write::RunSeat::StandIn {
            principal: principal.as_uuid(),
            incarnation,
            control,
        },
        level,
    ))
}

pub(super) async fn is_sandbox_on(db: &mut PgConnection, company: CompanyId) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar(
            "SELECT NOT public.company_is_production(id) FROM companies WHERE id=$1",
        )
        .bind(company.as_uuid())
        .fetch_optional(db)
        .await?
        .unwrap_or(false),
    )
}

/// Used after the company lock and before a sandbox run performs more work.
pub(in crate::adapters::persistence) async fn require_live_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<()> {
    current_seat_on(db, company, run).await.map(|_| ())
}

pub(super) async fn current_seat_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<(BindingRunAs, AccessLevel)> {
    #[derive(sqlx::FromRow)]
    struct RunSeatRow {
        channel_id: Option<Uuid>,
        principal_id: Option<Uuid>,
        thread_id: Option<Uuid>,
        actor_standin_principal_id: Uuid,
        actor_standin_membership_id: Uuid,
        content_level: i16,
    }
    let row: RunSeatRow = sqlx::query_as(
        "SELECT run.channel_id,run.principal_id,run.thread_id,run.actor_standin_principal_id,
                run.actor_standin_membership_id,run.content_level::smallint
           FROM workflow_runs AS run
           JOIN sandbox_companies AS sandbox ON sandbox.company_id=run.company_id
           JOIN sandbox_control_receipts AS receipt ON receipt.company_id=run.company_id
                AND receipt.id=run.origin_sandbox_control_id
          WHERE run.company_id=$1 AND run.id=$2 AND sandbox.status='ready'
            AND sandbox.expires_at>clock_timestamp()
            AND (receipt.eval_run_id IS NULL OR receipt.eval_run_id=sandbox.locked_by_eval_run_id)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(&mut *db)
    .await?
    .ok_or_else(missing)?;
    let association = association::association_from_columns(association::AssociationColumns {
        channel_id: row.channel_id,
        principal_id: row.principal_id,
        thread_id: row.thread_id,
    })?;
    let principal = crate::entities::transport::PrincipalId::new(row.actor_standin_principal_id);
    let (incarnation, level) =
        bindings::check_standin_association_on(db, company, principal, association).await?;
    if incarnation != row.actor_standin_membership_id {
        return Err(missing());
    }
    let content = AccessLevel::try_from(row.content_level).map_err(|_| invalid())?;
    if content > level {
        return Err(AppError::RequestAboveLevel {
            content,
            limit: level,
        });
    }
    Ok((BindingRunAs::StandIn(principal), level))
}
