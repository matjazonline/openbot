use super::*;
use crate::{
    adapters::persistence::{
        integration_bindings::member_on, integration_connect_authority::browser_deadline_on,
    },
    application::{
        use_cases::integration_binding::GoogleCardConfirmation,
        workflow::{
            activation::{ActivationRequest, WorkflowJobId},
            completion::CommitDisposition,
            decisions::DecisionNotices,
            waits::{
                EventIngress, INTEGRATION_CONNECTED_EVENT, WaitProgress, WorkflowEvent,
                WorkflowEventCorrelation, WorkflowEventId, WorkflowEventName,
            },
        },
    },
    domain::entities::value_objects::keyed_uuid,
};
use chrono::{DateTime, Utc};
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(PartialEq, Eq, sqlx::FromRow)]
struct CardPin {
    wait_id: Uuid,
    execution_id: Uuid,
    job_id: Uuid,
    recipient_user_id: Uuid,
    google_confirmation_digest: Option<String>,
}

pub(in crate::adapters::persistence) struct CardLocks {
    scope: ActivationRequest,
    run: waits::WaitRun,
    wait: waits::WaitRow,
    accounts: wait_commit::account_hints::Accounts,
    event: WorkflowEvent,
    digest: String,
}

pub(super) struct PinRequest<'a> {
    pub scope: ActivationRequest,
    pub correlation: &'a str,
    pub proposal: Uuid,
    pub wait: Uuid,
    pub recipient: Uuid,
    pub app: &'a str,
    pub destination: &'a str,
}

pub(super) async fn pin_on(
    tx: &mut Transaction<'_, Postgres>,
    request: PinRequest<'_>,
) -> AppResult<Option<DateTime<Utc>>> {
    let PinRequest {
        scope,
        correlation,
        proposal,
        wait,
        recipient,
        app,
        destination,
    } = request;
    if app == "sheets_mcp"
        || destination == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT
    {
        return Ok(None);
    }
    waits::lock_event_ingress_on(tx, scope.company, scope.run).await?;
    let competing: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_wait_events
         WHERE company_id=$1 AND run_id=$2 AND event_name=$3 AND correlation=$4)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(INTEGRATION_CONNECTED_EVENT)
    .bind(correlation)
    .fetch_one(&mut **tx)
    .await?;
    if competing {
        return Ok(None);
    }
    sqlx::query_scalar(
        "UPDATE integration_binding_proposals AS proposal SET google_card_wait=$5
         FROM company_mcp_connections AS connection
         JOIN integration_binding_proposals AS discovery ON discovery.id=connection.google_proposal_id
         WHERE proposal.id=$1 AND proposal.company_id=$2 AND proposal.app_id=$3 AND proposal.destination=$4
           AND proposal.google_consent='activate' AND proposal.google_card_wait IS NULL
           AND NOT proposal.consumed AND proposal.expires_at>clock_timestamp()
           AND connection.company_id=proposal.company_id AND connection.id=proposal.connection_id
           AND connection.google_setup_phase='reviewed' AND connection.revision=proposal.connection_revision
           AND connection.deleted_at IS NULL AND connection.unit_id=proposal.google_unit_id
           AND discovery.consumed AND discovery.confirmed_by=$6
           AND discovery.expires_at>clock_timestamp() AND discovery.google_screening_digest=$7
         RETURNING LEAST(proposal.expires_at,discovery.expires_at)",
    ).bind(proposal).bind(scope.company.as_uuid()).bind(app).bind(destination).bind(wait).bind(recipient)
        .bind(crate::application::integrations::screening::disclosure_digest())
        .fetch_optional(&mut **tx).await.map_err(Into::into)
}

async fn pin(
    db: &mut PgConnection,
    command: &GoogleCardConfirmation,
    locked: bool,
) -> AppResult<CardPin> {
    let select = "SELECT card.wait_id,card.execution_id,job.id AS job_id,card.recipient_user_id,
            card.google_confirmation_digest
        FROM workflow_integration_card_waits AS card
        JOIN background_tasks AS job ON job.company_id=card.company_id AND job.workflow_execution_id=card.execution_id
        WHERE card.company_id=$1 AND card.run_id=$2 AND card.correlation=$3 AND card.proposal_id=$4
          AND card.app_id=$5 AND card.destination=$6 AND card.event_name='integration.connected'";
    let query = if locked {
        format!("{select} FOR UPDATE OF card")
    } else {
        select.to_owned()
    };
    sqlx::query_as(&query)
        .bind(command.company)
        .bind(command.run)
        .bind(&command.correlation)
        .bind(command.proposal)
        .bind(command.app.as_str())
        .bind(command.destination.as_str())
        .fetch_optional(db)
        .await?
        .ok_or_else(missing)
}

async fn validate_session_on(
    db: &mut PgConnection,
    command: &GoogleCardConfirmation,
    recipient: Uuid,
) -> AppResult<()> {
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM connect_card_sessions
         WHERE id=$1 AND user_id=$2 AND company_id=$3 AND run_id=$4 AND correlation=$5
           AND proposal_id=$6 AND app_id=$7 AND destination=$8 AND expires_at>clock_timestamp())",
    )
    .bind(command.card_session)
    .bind(recipient)
    .bind(command.company)
    .bind(command.run)
    .bind(&command.correlation)
    .bind(command.proposal)
    .bind(command.app.as_str())
    .bind(command.destination.as_str())
    .fetch_one(db)
    .await?;
    if !valid {
        return Err(missing());
    }
    Ok(())
}

pub(in crate::adapters::persistence) async fn replay_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &GoogleCardConfirmation,
    recipient: Uuid,
) -> AppResult<bool> {
    let hint = pin(tx, command, false).await?;
    if hint.recipient_user_id != recipient {
        return Err(missing());
    }
    let Some(stored) = hint.google_confirmation_digest else {
        return Ok(false);
    };
    if stored != fingerprint(command)? {
        return Err(conflict());
    }
    super::super::integration_bindings::users_on(tx, vec![recipient]).await?;
    lease::lock_lease_company_on(tx, CompanyId::new(command.company)).await?;
    member_on(tx, command.company, recipient).await?;
    browser_deadline_on(tx, &command.owner).await?;
    let event = event_for(command);
    let completed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_waits AS waiting
         JOIN workflow_wait_events AS event ON event.company_id=waiting.company_id AND event.run_id=waiting.run_id
           AND event.consumed_execution_id=waiting.execution_id AND event.event_name=waiting.event_name
           AND event.correlation=waiting.correlation
         WHERE waiting.company_id=$1 AND waiting.run_id=$2 AND waiting.id=$3 AND waiting.state='completed'
           AND event.id=$4 AND event.payload=$5)",
    ).bind(command.company).bind(command.run).bind(hint.wait_id).bind(event.id.0).bind(event.payload)
        .fetch_one(&mut **tx).await?;
    if !completed {
        return Err(conflict());
    }
    Ok(true)
}

pub(in crate::adapters::persistence) async fn lock_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &GoogleCardConfirmation,
    recipient: Uuid,
    administrator: Uuid,
) -> AppResult<CardLocks> {
    let hint = pin(tx, command, false).await?;
    if hint.recipient_user_id != recipient || hint.google_confirmation_digest.is_some() {
        return Err(conflict());
    }
    let scope = ActivationRequest {
        company: CompanyId::new(command.company),
        run: RunId::new(command.run),
        execution: ExecutionId::new(hint.execution_id),
        job: WorkflowJobId(hint.job_id),
    };
    let event = event_for(command);
    let accounts =
        wait_commit::prelock_card_on(tx, scope, [recipient, administrator], &event).await?;
    let run = waits::lock(tx, scope, waits::LockPurpose::Transition)
        .await?
        .ok_or_else(missing)?;
    let wait = waits::row(tx, scope, waits::WaitSelection::Execution)
        .await?
        .ok_or_else(missing)?;
    if hint != pin(tx, command, true).await?
        || wait.id != hint.wait_id
        || wait.state != "waiting"
        || run.state != "waiting"
        || wait.reason != "event"
        || wait.event_name.as_deref() != Some(INTEGRATION_CONNECTED_EVENT)
        || wait.correlation.as_deref() != Some(command.correlation.as_str())
    {
        return Err(conflict());
    }
    validate_session_on(tx, command, recipient).await?;
    let digest = fingerprint(command)?;
    let locks = CardLocks {
        scope,
        run,
        wait,
        accounts,
        event,
        digest,
    };
    if waits::now(tx).await? >= locks.deadline() {
        return Err(conflict());
    }
    Ok(locks)
}

impl CardLocks {
    pub(in crate::adapters::persistence) fn wait_id(&self) -> Uuid {
        self.wait.id
    }

    pub(in crate::adapters::persistence) fn deadline(&self) -> DateTime<Utc> {
        self.wait.deadline.min(self.run.deadline)
    }

    pub(in crate::adapters::persistence) async fn settle(
        self,
        tx: &mut Transaction<'_, Postgres>,
        app_domain: &str,
        notices: &DecisionNotices,
    ) -> AppResult<()> {
        let deadline = self.deadline();
        let card_updated = sqlx::query(
            "UPDATE workflow_integration_card_waits SET google_confirmation_digest=$4,google_event_id=$6
             WHERE company_id=$1 AND run_id=$2 AND wait_id=$3 AND google_confirmation_digest IS NULL
               AND clock_timestamp()<$5",
        )
        .bind(self.scope.company.as_uuid())
        .bind(self.scope.run.as_uuid())
        .bind(self.wait.id)
        .bind(self.digest)
        .bind(deadline)
        .bind(self.event.id.0)
        .execute(&mut **tx)
        .await?;
        if card_updated.rows_affected() != 1
            || waits::record_google_card_on(tx, self.event, self.wait.id).await?
                != EventIngress::Recorded
        {
            return Err(conflict());
        }
        let progress = wait_commit::resume_card_on(
            tx,
            app_domain,
            self.scope,
            self.run,
            self.wait,
            self.accounts,
            notices,
        )
        .await?;
        if !matches!(progress, WaitProgress::Completed(saved) if saved.disposition == CommitDisposition::Committed)
            || waits::now(tx).await? >= deadline
        {
            return Err(conflict());
        }
        Ok(())
    }
}

fn fingerprint(command: &GoogleCardConfirmation) -> AppResult<String> {
    let browser = command.owner.browser.as_ref().ok_or_else(missing)?;
    let facts = json!({
        "company": command.company,
        "run": command.run,
        "correlation": command.correlation,
        "proposal": command.proposal,
        "session": command.card_session,
        "browser": browser.session,
        "app": command.app,
        "destination": command.destination,
        "account": command.account,
        "authorization": command.authorization,
        "screening": command.screening_acceptance,
    });
    let encoded = serde_json::to_vec(&facts).map_err(|_| invalid())?;
    Ok(format!("{:x}", Sha256::digest(encoded)))
}

fn event_for(command: &GoogleCardConfirmation) -> WorkflowEvent {
    WorkflowEvent {
        company: CompanyId::new(command.company),
        run: RunId::new(command.run),
        id: WorkflowEventId(keyed_uuid(&[
            b"workflow.card_event\0",
            command.company.as_bytes(),
            command.run.as_bytes(),
            INTEGRATION_CONNECTED_EVENT.as_bytes(),
            b"\0",
            command.correlation.as_bytes(),
        ])),
        name: WorkflowEventName(INTEGRATION_CONNECTED_EVENT.to_owned()),
        correlation: WorkflowEventCorrelation(command.correlation.clone()),
        payload: json!({"status":"connected","app":command.app,"account_id":command.account,"destination":command.destination}),
    }
}
