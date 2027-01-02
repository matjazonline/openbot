use super::*;
use crate::application::workflow::actions::ActionScope;
use crate::application::workflow::{
    activation::*, batch::PureCompletion, channel_reply::*, completion::*, decisions::*,
};
use serde_json::Value;

#[async_trait]
impl WorkflowFinalizations for PostgresPersistence {
    async fn resume_finalization(
        &self,
        scope: ActivationRequest,
    ) -> AppResult<FinalizationProgress> {
        let authority =
            if super::meta_financial::is_restricted(self.pool(), scope.company, scope.run).await? {
                let mut connection = self.pool().acquire().await?;
                let exists = channel_reply_proposals::existing_on(&mut connection, scope)
                    .await?
                    .is_some();
                drop(connection);
                if exists {
                    Box::pin(super::meta_financial::ActivationAuthority::prepare(
                        self, scope,
                    ))
                    .await?
                } else {
                    super::meta_financial::ActivationAuthority::UNCHECKED
                }
            } else {
                super::meta_financial::ActivationAuthority::UNCHECKED
            };
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            let mut tx = self.pool().begin().await?;
            channel_reply_publication::bounds(&mut tx).await?;
            match Box::pin(resume_on(
                &mut tx,
                self.app_domain(),
                scope,
                self.channel_reply_notices(),
                &authority,
            ))
            .await
            {
                Ok(result) => {
                    tx.commit().await?;
                    Ok(result)
                }
                Err(error) => {
                    tx.rollback().await?;
                    Err(error)
                }
            }
        })
        .await
        .map_err(|_| lease::timed_out())?
    }
}

#[derive(sqlx::FromRow)]
struct ResumeRun {
    binding_id: Uuid,
    state: String,
    max_steps: i32,
    continuation_count: i16,
    status: String,
    completed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResumePurpose {
    Replay,
    Pending,
    Refused,
    Complete,
}

fn purpose(run: Option<&ResumeRun>) -> ResumePurpose {
    let Some(run) = run else {
        return ResumePurpose::Refused;
    };
    if run.completed {
        return if run.state == "succeeded" {
            ResumePurpose::Replay
        } else {
            ResumePurpose::Refused
        };
    }
    if run.state == "waiting" {
        return ResumePurpose::Pending;
    }
    if run.state == "running" && run.status == "pending" {
        ResumePurpose::Complete
    } else {
        ResumePurpose::Refused
    }
}

enum ResumeRead {
    Observe,
    Lock,
}

async fn read_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    read: ResumeRead,
) -> AppResult<Option<ResumeRun>> {
    const SELECT: &str = "SELECT run.binding_id,run.state,run.max_steps,job.continuation_count,job.status,(execution.completed_at IS NOT NULL) AS completed \
        FROM workflow_runs AS run JOIN workflow_executions AS execution ON execution.company_id=run.company_id AND execution.run_id=run.id \
        JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id \
        WHERE run.company_id=$1 AND run.id=$2 AND execution.id=$3 AND job.id=$4";
    let query = match read {
        ResumeRead::Observe => SELECT.to_owned(),
        ResumeRead::Lock => format!("{SELECT} FOR UPDATE OF run,execution,job"),
    };
    Ok(sqlx::query_as(&query)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .fetch_optional(db)
        .await?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResumeAccounts {
    Company,
    Reply,
}

async fn prelock_on(db: &mut PgConnection, scope: ActivationRequest) -> AppResult<ResumeAccounts> {
    let observed = Box::pin(read_on(db, scope, ResumeRead::Observe)).await?;
    let owned = if purpose(observed.as_ref()) == ResumePurpose::Complete {
        let reply = action_authority::prelock_reply_on(
            db,
            ActionScope {
                company: scope.company,
                run: scope.run,
                execution: scope.execution,
            },
            None,
        )
        .await;
        match reply {
            Ok(_) => ResumeAccounts::Reply,
            Err(error) => {
                let current = Box::pin(read_on(db, scope, ResumeRead::Observe)).await?;
                if matches!(&error, AppError::NotFound(_))
                    && purpose(current.as_ref()) != ResumePurpose::Complete
                {
                    ResumeAccounts::Company
                } else {
                    return Err(error);
                }
            }
        }
    } else {
        ResumeAccounts::Company
    };
    lease::lock_lease_company_on(db, scope.company).await?;
    let current = Box::pin(read_on(db, scope, ResumeRead::Observe)).await?;
    if owned == ResumeAccounts::Company && purpose(current.as_ref()) == ResumePurpose::Complete {
        return Err(changed());
    }
    Ok(owned)
}

fn changed() -> AppError {
    AppError::Conflict("Workflow finalization purpose changed; retry".into())
}

pub(super) async fn resume_on(
    db: &mut PgConnection,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    notices: Option<&DecisionNotices>,
    authority: &super::meta_financial::ActivationAuthority,
) -> AppResult<FinalizationProgress> {
    let Some(saved) = channel_reply_proposals::existing_on(db, scope).await? else {
        return Ok(FinalizationProgress::Unstaged);
    };
    // Box preparation/row readers so observing a saved result adds no large parent frame.
    let accounts = Box::pin(prelock_on(db, scope)).await?;
    let run = Box::pin(read_on(db, scope, ResumeRead::Lock)).await?;
    let Some(run) = run else {
        return Ok(FinalizationProgress::Refused);
    };
    if !Box::pin(authority.permits_on(db, scope)).await? {
        return Ok(FinalizationProgress::Refused);
    }
    match purpose(Some(&run)) {
        ResumePurpose::Replay => replay_on(db, scope).await,
        ResumePurpose::Pending => Ok(FinalizationProgress::Pending),
        ResumePurpose::Refused => Ok(FinalizationProgress::Refused),
        ResumePurpose::Complete => {
            if accounts != ResumeAccounts::Reply {
                return Err(changed());
            }
            // The saved result, rather than a handler future, owns this continuation.
            Box::pin(complete_saved_on(
                db, app_domain, scope, run, saved, notices,
            ))
            .await
        }
    }
}

async fn complete_saved_on(
    db: &mut PgConnection,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    run: ResumeRun,
    saved: channel_reply_proposals::ProposalRow,
    notices: Option<&DecisionNotices>,
) -> AppResult<FinalizationProgress> {
    let Some(decision) = saved.approval_decision_id else {
        return Err(invalid());
    };
    let activation = activation::activate_on(db, scope)
        .await?
        .ok_or_else(invalid)?;
    // The frozen graph names the step's kind for the exactness hook (phase 05 E3).
    let binding = admission_binding::read_saved_binding(
        db,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    // A reviewer's edit becomes the published output: conversational input (E3).
    let submitted: Option<Value> =
        sqlx::query_scalar("SELECT data FROM workflow_decisions WHERE company_id=$1 AND id=$2")
            .bind(scope.company.as_uuid())
            .bind(decision)
            .fetch_one(&mut *db)
            .await?;
    if !crate::application::workflow::exactness::reviewed_output_exact(submitted.as_ref()) {
        super::knowledge::lower_content_exact_on(db, scope.company, scope.run).await?;
    }
    let completion = PureCompletion {
        output: saved.business_output,
        route: wait_commit::saved_route(&saved.completion_route)?,
        target: TransitionTarget::End,
        state: RunState::Succeeded,
        response_disposition: ResponseDisposition::Automatic,
    };
    let owner = completion_job::CompletionOwner::Approved {
        proposal: ReplyProposalId::new(saved.id),
        decision: DecisionId(decision),
        continuation: run.continuation_count,
    };
    sqlx::query("SAVEPOINT channel_saved_completion")
        .execute(&mut *db)
        .await?;
    let result = Box::pin(batch_commit::complete(
        db,
        app_domain,
        scope,
        batch_commit::CompletedStep {
            activated: &activation,
            graph: binding.bundle().compiled().graph(),
        },
        &completion,
        run.max_steps,
        owner,
        notices,
    ))
    .await;
    let progress = match result {
        Ok(progress) => progress,
        Err(
            error @ (AppError::NotFound(_)
            | AppError::Conflict(_)
            | AppError::KnowledgeRelease { .. }
            | AppError::RequestAboveLevel { .. }),
        ) => {
            sqlx::query("ROLLBACK TO SAVEPOINT channel_saved_completion")
                .execute(&mut *db)
                .await?;
            Box::pin(channel_reply_refusal::settle_on(
                db,
                scope,
                owner,
                channel_reply_refusal::release_refusal(&error),
            ))
            .await?;
            sqlx::query("RELEASE SAVEPOINT channel_saved_completion")
                .execute(&mut *db)
                .await?;
            return Ok(FinalizationProgress::Refused);
        }
        Err(error) => return Err(error),
    };
    sqlx::query("RELEASE SAVEPOINT channel_saved_completion")
        .execute(&mut *db)
        .await?;
    saved_result(progress, completion)
}

fn saved_result(
    progress: batch_commit::CompletionProgress,
    completion: PureCompletion,
) -> AppResult<FinalizationProgress> {
    if matches!(progress, batch_commit::CompletionProgress::Refused) {
        return Ok(FinalizationProgress::Refused);
    }
    let batch_commit::CompletionProgress::Advanced(successor) = progress else {
        return Err(invalid());
    };
    Ok(FinalizationProgress::Completed(Box::new(
        CommittedWorkflowStep {
            disposition: CommitDisposition::Committed,
            response_disposition: completion.response_disposition,
            output: completion.output,
            route: completion.route,
            target: completion.target,
            successor,
        },
    )))
}

#[derive(sqlx::FromRow)]
struct ReplayRow {
    committed_output: Value,
    committed_route: String,
    response_disposition: String,
}
async fn replay_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<FinalizationProgress> {
    let row: ReplayRow=sqlx::query_as("SELECT committed_output,committed_route,response_disposition FROM workflow_executions \
        WHERE company_id=$1 AND run_id=$2 AND id=$3 AND completed_at IS NOT NULL AND route_target='$end'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).fetch_one(db).await?;
    Ok(FinalizationProgress::Completed(Box::new(
        CommittedWorkflowStep {
            disposition: CommitDisposition::Replayed,
            response_disposition: row.response_disposition.parse().map_err(|_| invalid())?,
            output: row.committed_output,
            route: wait_commit::saved_route(&row.committed_route)?,
            target: TransitionTarget::End,
            successor: None,
        },
    )))
}
