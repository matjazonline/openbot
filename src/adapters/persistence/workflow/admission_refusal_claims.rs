use super::*;

pub(in crate::adapters::persistence::workflow) async fn settle_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    refusal: &RoleAdmissionRefusal,
    binding_revision: BindingRevision,
) -> AppResult<bool> {
    if !admission::claim_holds(tx, command).await? {
        return Ok(false);
    }
    let detail = serde_json::to_value(refusal).map_err(|_| invalid())?;
    match command.admission_claim() {
        None | Some(AdmissionClaim::MetaReviewRerun(_)) => {}
        Some(AdmissionClaim::Message(claim)) => {
            sqlx::query(
                "INSERT INTO workflow_message_intent_bindings \
                 (company_id,intent_id,binding_id,binding_revision,outcome,reason,role_refusal) \
                 VALUES ($1,$2,$3,$4,'refused',$5,$6) \
                 ON CONFLICT (company_id,intent_id,binding_id) DO NOTHING",
            )
            .bind(claim.company.as_uuid())
            .bind(claim.intent)
            .bind(command.binding().id().as_uuid())
            .bind(revision(binding_revision.get())?)
            .bind(refusal.kind.code())
            .bind(detail)
            .execute(&mut **tx)
            .await?;
        }
        Some(AdmissionClaim::RoomTurn(claim)) => {
            room_turns::refuse_on(tx, *claim, refusal.kind.code()).await?;
        }
        Some(AdmissionClaim::Schedule(claim)) => {
            let schedule: Uuid = sqlx::query_scalar(
                "UPDATE schedule_runs SET run_id=NULL,refusal=$3,role_refusal=$4,last_error=$5, \
                 materialization_status='failed',materialization_worker_id=NULL, \
                 materialization_generation=NULL,materialization_locked_at=NULL, \
                 materialization_lock_expires_at=NULL,updated_at=clock_timestamp() \
                 WHERE company_id=$1 AND id=$2 RETURNING schedule_id",
            )
            .bind(claim.company.as_uuid())
            .bind(claim.occurrence)
            .bind(refusal.kind.code())
            .bind(detail)
            .bind(refusal.to_string())
            .fetch_one(&mut **tx)
            .await?;
            sqlx::query("UPDATE channel_schedules SET last_error=$3 WHERE company_id=$1 AND id=$2")
                .bind(claim.company.as_uuid())
                .bind(schedule)
                .bind(refusal.to_string())
                .execute(&mut **tx)
                .await?;
        }
        Some(AdmissionClaim::Meeting(selection)) => {
            sqlx::query(
                "UPDATE meeting_publication_bindings SET state='refused',reason=$4
                WHERE (company_id,meeting_session_id,binding_id)=($1,$2,$3) AND state='pending'",
            )
            .bind(selection.claim.meeting.company.as_uuid())
            .bind(selection.claim.meeting.session.as_uuid())
            .bind(selection.binding.as_uuid())
            .bind(refusal.kind.code())
            .execute(&mut **tx)
            .await?;
        }
        Some(AdmissionClaim::ExternalTrigger(claim)) => {
            if let Some(fence) = claim.watcher_lease.as_deref() {
                return change_watchers::settle_role_refusal_on(
                    tx,
                    claim.company,
                    fence,
                    refusal.kind.code(),
                )
                .await;
            }
            let update = match claim.trigger_kind {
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
                WorkflowTriggerKind::Message
                | WorkflowTriggerKind::Schedule
                | WorkflowTriggerKind::MeetingCompleted => {
                    return Ok(false);
                }
            };
            sqlx::query(update)
                .bind(claim.company.as_uuid())
                .bind(claim.trigger_row_id)
                .bind(refusal.kind.code())
                .execute(&mut **tx)
                .await?;
            if let Some(fence) = claim.delivery_lease {
                let updated = sqlx::query(
                    "UPDATE workflow_webhook_deliveries \
                     SET status = 'ignored', ignore_reason = 'role_refused', \
                         processed_at = clock_timestamp(), \
                         last_error_class = NULL, last_error_detail = NULL, \
                         execution_id = NULL, owner_worker_id = NULL, \
                         locked_at = NULL, lock_expires_at = NULL, \
                         updated_at = clock_timestamp() \
                     WHERE company_id = $1 AND id = $2 AND trigger_id = $3 \
                       AND status = 'processing' \
                       AND execution_id = $4 AND owner_worker_id = $5 \
                       AND lock_expires_at > clock_timestamp()",
                )
                .bind(claim.company.as_uuid())
                .bind(fence.delivery_id)
                .bind(claim.trigger_row_id)
                .bind(fence.execution_id)
                .bind(fence.owner_worker_id)
                .execute(&mut **tx)
                .await?
                .rows_affected();
                return Ok(updated == 1);
            }
        }
    }
    Ok(true)
}
