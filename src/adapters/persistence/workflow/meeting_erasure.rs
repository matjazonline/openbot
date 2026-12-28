use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app_error::AppResult, application::meetings::deletion::ErasureClaim, domain::workflow::RunId,
};

use super::controls;

pub(in crate::adapters::persistence) async fn erase_meeting_derivatives_on(
    tx: &mut PgConnection,
    claim: ErasureClaim,
    after: Option<Uuid>,
) -> AppResult<Option<Uuid>> {
    let meeting = claim.meeting;
    let company = meeting.company.as_uuid();
    let session = meeting.session.as_uuid();
    sqlx::query(
        "SELECT set_config('openbot.meeting_erasure_session',$1,true),
        set_config('openbot.meeting_erasure_execution',$2,true)",
    )
    .bind(session.to_string())
    .bind(claim.lease.execution.as_uuid().to_string())
    .execute(&mut *tx)
    .await?;
    let runs: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT run.id,run.state IN ('queued','running','waiting') FROM workflow_runs AS run
         WHERE run.company_id=$1 AND ($3::uuid IS NULL OR run.id>$3)
           AND EXISTS(SELECT 1 FROM workflow_run_meetings AS witness
             WHERE (witness.company_id,witness.meeting_session_id)=($1,$2)
                AND witness.run_id IN (run.id,run.lineage_root_run_id))
         ORDER BY run.id LIMIT 8 FOR UPDATE",
    )
    .bind(company)
    .bind(session)
    .bind(after)
    .fetch_all(&mut *tx)
    .await?;
    for &(run, active) in &runs {
        if active {
            controls::cancel_run_on(tx, meeting.company, RunId::new(run)).await?;
        }
        scrub_run(tx, company, run).await?;
        scrub_messages(tx, company, Some(run), None).await?;
    }
    if runs.len() == 8 {
        return Ok(runs.last().map(|(run, _)| *run));
    }
    scrub_messages(tx, company, None, Some(session)).await?;
    sqlx::query(
        "UPDATE meeting_publication_bindings SET state='refused',reason='meeting_deleted'
         WHERE (company_id,meeting_session_id)=($1,$2) AND state='pending'",
    )
    .bind(company)
    .bind(session)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE meeting_publications SET manifest_id=NULL,attachment_attempt_id=NULL,erased_at=clock_timestamp()
         WHERE (company_id,meeting_session_id)=($1,$2) AND erased_at IS NULL",
    )
    .bind(company)
    .bind(session)
    .execute(tx)
    .await?;
    Ok(None)
}

// Every statement uses the same exact message inventory. This retires topic content while
// preserving canonical message IDs and the narrow evidence links used by late settlement.
async fn scrub_messages(
    tx: &mut PgConnection,
    company: Uuid,
    run: Option<Uuid>,
    meeting: Option<Uuid>,
) -> AppResult<()> {
    const AFFECTED: &str = "WITH affected AS (
        SELECT message_id FROM meeting_publications WHERE (company_id,meeting_session_id)=($1,$3)
        UNION ALL
        SELECT message_id FROM workflow_message_producer_seals WHERE (company_id,producer_run_id)=($1,$2)
    ) ";
    for statement in [
        "UPDATE messages AS message SET subject='',clean_text_body='[Meeting transcript deleted]',
           attachments=NULL,structured_response=NULL,interactive_prompt=NULL
           FROM affected WHERE (message.company_id,message.id)=($1,affected.message_id)",
        "UPDATE email_message_metadata AS metadata SET raw_text_body=NULL,raw_html_body=NULL
           FROM affected WHERE (metadata.company_id,metadata.message_id)=($1,affected.message_id)",
        "DELETE FROM message_participants AS participant USING affected
           WHERE (participant.company_id,participant.message_id)=($1,affected.message_id)",
    ] {
        sqlx::query(&format!("{AFFECTED}{statement}"))
            .bind(company)
            .bind(run)
            .bind(meeting)
            .execute(&mut *tx)
            .await?;
    }
    Ok(())
}

async fn scrub_run(tx: &mut PgConnection, company: Uuid, run: Uuid) -> AppResult<()> {
    for statement in [
        "UPDATE task_harness_runs SET meeting_erased_at=clock_timestamp(),workflow_prepared='{}',checkpoint='{}'
            WHERE (company_id,workflow_run_id)=($1,$2) AND meeting_erased_at IS NULL",
        "UPDATE workflow_runs SET input='{}',params='{}' WHERE (company_id,id)=($1,$2)",
        "UPDATE workflow_executions SET frozen_inputs=CASE WHEN activated_at IS NULL THEN NULL ELSE '{}'::jsonb END,
            committed_output=CASE WHEN committed_output IS NULL THEN NULL ELSE '{}'::jsonb END
            WHERE (company_id,run_id)=($1,$2)",
        "UPDATE workflow_wait_events SET payload='{}',event_name='meeting.erased',correlation=id::text
            WHERE (company_id,run_id)=($1,$2)",
        "UPDATE workflow_waits SET event_name=NULL,correlation=NULL,notification_intent=NULL
            WHERE (company_id,run_id)=($1,$2) AND google_card_proposal IS NULL
              AND (event_name IS NOT NULL OR correlation IS NOT NULL OR notification_intent IS NOT NULL)",
        "UPDATE workflow_decision_comments AS comment SET body='[Meeting transcript deleted]'
            FROM workflow_decisions AS decision
            WHERE (decision.company_id,decision.run_id)=($1,$2)
              AND (comment.company_id,comment.decision_id)=(decision.company_id,decision.id)",
        r#"UPDATE workflow_channel_call_results SET result=CASE WHEN closure='error'
            THEN '{"error":"meeting_erased"}'::jsonb ELSE '{}'::jsonb END WHERE (company_id,run_id)=($1,$2)"#,
        "UPDATE workflow_decisions SET data='{}',feedback=''
            WHERE (company_id,run_id)=($1,$2) AND submitted_at IS NOT NULL",
        "UPDATE workflow_message_destinations SET recipient_address=NULL
            WHERE (company_id,run_id)=($1,$2) AND recipient_address IS NOT NULL AND delivery_id IS NOT NULL",
        "UPDATE workflow_action_intents SET operation=jsonb_build_object('meeting_erased',true,'context',
            jsonb_build_object('origin',operation->'context'->'origin')) WHERE (company_id,run_id)=($1,$2)",
        "UPDATE workflow_action_dispatches SET current_policy='{}',replay_subject=NULL
            WHERE (company_id,run_id)=($1,$2)",
        r#"UPDATE workflow_action_receipts SET result='{"meeting_erased":true}' WHERE (company_id,run_id)=($1,$2)"#,
        "UPDATE agent_history_exchanges SET payload_retained=false,payload_expired_at=clock_timestamp(),
            output=NULL,frozen_preparation=NULL WHERE (company_id,run_id)=($1,$2)
            AND state IN ('completed','failed','cancelled') AND payload_retained",
        "UPDATE message_deliveries AS delivery SET external_destination=NULL,last_error_detail=NULL
            WHERE delivery.company_id=$1 AND delivery.message_id IS NOT NULL
              AND (EXISTS(SELECT 1 FROM workflow_message_destinations AS destination
                WHERE (destination.company_id,destination.run_id,destination.delivery_id)=($1,$2,delivery.id))
             OR EXISTS(SELECT 1 FROM channel_reply_decisions AS final
                WHERE (final.company_id,final.run_id,final.delivery_id)=($1,$2,delivery.id)))",
        "UPDATE message_delivery_parts AS part SET payload=jsonb_build_object(
            'transport',part.payload->'transport','version',part.payload->'version')
            WHERE part.company_id=$1 AND (EXISTS(SELECT 1 FROM workflow_message_destinations AS destination
                WHERE (destination.company_id,destination.run_id,destination.delivery_id)=($1,$2,part.delivery_id))
             OR EXISTS(SELECT 1 FROM channel_reply_decisions AS final
                WHERE (final.company_id,final.run_id,final.delivery_id)=($1,$2,part.delivery_id)))",
    ] {
        sqlx::query(statement).bind(company).bind(run).execute(&mut *tx).await?;
    }
    Ok(())
}
