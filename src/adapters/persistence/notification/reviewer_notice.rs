use super::projection::{SourceLifecycle, SourceSnapshot};
use super::*;
use crate::entities::notification::NotificationTarget;

#[derive(sqlx::FromRow)]
struct ReviewerSource {
    decision_id: Uuid,
    channel_id: Option<Uuid>,
    target_principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    run_id: Uuid,
    correlation_id: Uuid,
    principal_id: Uuid,
    open: bool,
    current_recipient: bool,
}

pub(super) async fn source_on(
    db: &mut PgConnection,
    event: &NotificationEvent,
) -> AppResult<Option<SourceSnapshot>> {
    let NoticeSource {
        table,
        generation,
        current,
    } = source_shape(event)?;
    let ordinary: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT FROM {table} AS notice JOIN workflow_decisions AS decision
           ON (decision.company_id,decision.id)=(notice.company_id,notice.decision_id)
         WHERE (notice.company_id,notice.id)=($1,$2)
           AND NOT workflow_meta_financial_budget(decision.company_id,decision.run_id))"
    ))
    .bind(event.company_id)
    .bind(event.source_id)
    .fetch_one(&mut *db)
    .await?;
    if !ordinary {
        return Ok(None);
    }
    let source:Option<ReviewerSource>=sqlx::query_as(&format!(
        "SELECT notice.decision_id,run.channel_id,run.principal_id AS target_principal_id,run.thread_id,run.id AS run_id,run.correlation_id,notice.principal_id, \
         workflow_follow_is_open(notice.company_id,notice.decision_id) AS open, \
         ({current}) AND workflow_follow_reviewer_eligible(notice.company_id,run.id,notice.principal_id) AS current_recipient \
         FROM {table} AS notice \
         JOIN workflow_decisions AS decision ON decision.company_id=notice.company_id AND decision.id=notice.decision_id \
         JOIN workflow_runs AS run ON run.company_id=decision.company_id AND run.id=decision.run_id \
         WHERE notice.company_id=$1 AND notice.id=$2 AND notice.event_id=$3 AND notice.{generation}=$4"))
        .bind(event.company_id).bind(event.source_id).bind(event.id.as_uuid())
        .bind(i64::try_from(event.source_generation).map_err(|_|AppError::BadRequest("Invalid notice generation".into()))?)
        .fetch_optional(db).await?;
    source
        .map(|source| {
            let inbox = super::super::workflow::association::association_from_columns(
                super::super::workflow::association::AssociationColumns {
                    channel_id: source.channel_id,
                    principal_id: source.target_principal_id,
                    thread_id: source.thread_id,
                },
            )?
            .target();
            Ok(SourceSnapshot {
                inbox,
                thread_id: source.thread_id,
                run_id: Some(source.run_id),
                correlation_id: Some(source.correlation_id),
                responsible_principal_id: Some(source.principal_id),
                target: NotificationTarget::WorkflowDecision {
                    decision_id: source.decision_id,
                },
                lifecycle: if !source.open {
                    SourceLifecycle::Resolved
                } else if !source.current_recipient {
                    SourceLifecycle::Withdrawn
                } else {
                    SourceLifecycle::Active
                },
            })
        })
        .transpose()
}

pub(super) async fn lock_source_on(
    db: &mut PgConnection,
    event: &NotificationEvent,
) -> AppResult<()> {
    let NoticeSource { table, .. } = source_shape(event)?;
    let run:Option<Uuid>=sqlx::query_scalar(&format!(
        "SELECT decision.run_id FROM {table} AS notice \
         JOIN workflow_decisions AS decision ON decision.company_id=notice.company_id AND decision.id=notice.decision_id \
         WHERE notice.company_id=$1 AND notice.id=$2
           AND NOT workflow_meta_financial_budget(decision.company_id,decision.run_id)"))
        .bind(event.company_id).bind(event.source_id).fetch_optional(&mut *db).await?;
    if let Some(run) = run {
        sqlx::query("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE")
            .bind(event.company_id)
            .bind(run)
            .execute(&mut *db)
            .await?;
        sqlx::query(&format!(
            "SELECT decision.id FROM workflow_decisions AS decision JOIN {table} AS notice \
            ON notice.company_id=decision.company_id AND notice.decision_id=decision.id \
            WHERE notice.company_id=$1 AND notice.id=$2 FOR UPDATE OF decision"
        ))
        .bind(event.company_id)
        .bind(event.source_id)
        .execute(db)
        .await?;
    }
    Ok(())
}

/// The first committed outcome is proof of delivery or a real opt-out, retained as history.
pub(super) async fn record_receipt_on(
    db: &mut PgConnection,
    projection: &NotificationProjection,
) -> AppResult<()> {
    if projection.event.source_kind != NotificationSourceKind::DecisionReviewer {
        return Ok(());
    }
    let outcome = match &projection.disposition {
        NotificationDisposition::Active(_) if projection.should_email() => "delivered",
        NotificationDisposition::Active(_) => "opted_out",
        NotificationDisposition::Resolved => "resolved",
        NotificationDisposition::Withdrawn => "withdrawn",
        NotificationDisposition::Control | NotificationDisposition::Agent { .. } => return Ok(()),
    };
    sqlx::query("INSERT INTO workflow_reviewer_notice_receipts(company_id,notice_id,decision_id,event_id,outcome,email_delivery_id) \
        SELECT source.company_id,source.id,source.decision_id,source.event_id,$4,CASE WHEN $4='delivered' THEN notification.email_delivery_id ELSE NULL END \
        FROM workflow_reviewer_notices AS source LEFT JOIN notifications AS notification \
          ON notification.company_id=source.company_id AND notification.event_id=source.event_id \
        WHERE source.company_id=$1 AND source.id=$2 AND source.event_id=$3 ON CONFLICT(company_id,notice_id) DO NOTHING")
        .bind(projection.event.company_id).bind(projection.event.source_id).bind(projection.event.id.as_uuid()).bind(outcome).execute(db).await?;
    Ok(())
}

/// Identifiers and predicates are a closed, server-owned vocabulary, never request text.
struct NoticeSource {
    table: &'static str,
    generation: &'static str,
    current: &'static str,
}

fn source_shape(event: &NotificationEvent) -> AppResult<NoticeSource> {
    match event.source_kind {
        NotificationSourceKind::DecisionReviewer => Ok(NoticeSource {
            table: "workflow_reviewer_notices",
            generation: "assignment_revision",
            current: "EXISTS (SELECT 1 FROM workflow_decision_reviewers AS current WHERE current.company_id=notice.company_id AND current.decision_id=notice.decision_id AND current.principal_id=notice.principal_id AND current.notice_event_id=notice.event_id AND current.notice_assignment_revision=notice.assignment_revision)",
        }),
        NotificationSourceKind::DecisionInformation => Ok(NoticeSource {
            table: "workflow_decision_information_notices",
            generation: "source_generation",
            current: "notice.active AND EXISTS (SELECT 1 FROM workflow_decision_information_members(notice.company_id,notice.decision_id) AS current WHERE current.principal_id=notice.principal_id)",
        }),
        _ => Err(AppError::BadRequest(
            "Invalid decision notice source".into(),
        )),
    }
}
