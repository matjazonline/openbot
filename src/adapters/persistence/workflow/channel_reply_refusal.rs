use super::*;
use crate::application::workflow::{activation::ActivationRequest, lease::LeaseReleaseCause};
use crate::domain::workflow::KnowledgeRefusal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReleaseRefusal {
    Audience(KnowledgeRefusal),
    Request(KnowledgeRefusal),
}

impl ReleaseRefusal {
    pub(super) fn step_failure(self) -> StepFailure {
        match self {
            Self::Audience(refusal) => StepFailure::from_knowledge_refusal(refusal),
            Self::Request(refusal) => StepFailure::from_request_above_level(refusal),
        }
    }

    fn pending_failure(self) -> pending_recovery::PendingFailure {
        match self {
            Self::Audience(_) => pending_recovery::PendingFailure::KnowledgeRefused,
            Self::Request(_) => pending_recovery::PendingFailure::RequestAboveLevel,
        }
    }
}

/// Preserve the release cause through the original step owner. Knowledge failures never route.
pub(super) async fn settle_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    owner: completion_job::CompletionOwner,
    refusal: Option<ReleaseRefusal>,
) -> AppResult<()> {
    match owner {
        completion_job::CompletionOwner::Pure => {
            let failure = refusal.map_or(
                pending_recovery::PendingFailure::InvalidOutput,
                ReleaseRefusal::pending_failure,
            );
            pending_recovery::settle(db, scope, failure).await?
        }
        completion_job::CompletionOwner::Fenced(fence) => {
            let cause = match refusal {
                Some(refusal) => LeaseReleaseCause::Classified(
                    recovery::classify_final_refusal_on(db, scope, refusal).await?,
                ),
                None => LeaseReleaseCause::InvalidResult,
            };
            recovery::retire_on(db, fence, lease::Retirement::Interrupted(cause)).await?
        }
        completion_job::CompletionOwner::Parked(_)
        | completion_job::CompletionOwner::Approved { .. } => {
            if matches!(owner, completion_job::CompletionOwner::Approved { .. }) {
                completion_job::finish(db, scope, owner).await?;
            }
            let failure = match refusal {
                Some(refusal) => refusal.step_failure(),
                None => StepFailure::new(
                    FailureClass::Terminal,
                    FailureCode::parse("message.final_response_refused").map_err(|_| invalid())?,
                    None,
                )
                .map_err(|_| invalid())?,
            };
            let routed = recovery::route_parked_failure(db, scope, &failure).await?;
            // An unrouted refusal fails the root; its own typed audit is what the default
            // ladder's case proves its reason against (D1.3).
            if refusal.is_some() || !routed {
                waits::audit(db, scope, failure.code().as_str()).await?;
            }
            if !routed {
                Box::pin(super::escalations::run_failed_on(db, scope, failure.code())).await?;
            }
        }
        completion_job::CompletionOwner::Recovered => return Err(invalid()),
    }
    Ok(())
}

pub(super) async fn prepare_on(
    db: &mut PgConnection,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    completion: &crate::application::workflow::batch::PureCompletion,
    owner: completion_job::CompletionOwner,
    notices: Option<&crate::application::workflow::decisions::DecisionNotices>,
) -> AppResult<Option<channel_reply_completion::PreparedFinal>> {
    if completion.state != RunState::Succeeded || completion.target != TransitionTarget::End {
        return Ok(Some(channel_reply_completion::PreparedFinal::Unowned));
    }
    sqlx::query("SAVEPOINT channel_final_stage")
        .execute(&mut *db)
        .await?;
    let staged = Box::pin(channel_reply_completion::prepare_on(
        db, app_domain, scope, completion, owner, notices,
    ))
    .await;
    let prepared = match staged {
        Ok(prepared) => Some(prepared),
        Err(
            error @ (AppError::BadRequest(_)
            | AppError::NotFound(_)
            | AppError::KnowledgeRelease { .. }
            | AppError::RequestAboveLevel { .. }),
        ) => {
            sqlx::query("ROLLBACK TO SAVEPOINT channel_final_stage")
                .execute(&mut *db)
                .await?;
            Box::pin(settle_on(db, scope, owner, release_refusal(&error))).await?;
            None
        }
        Err(error) => return Err(error),
    };
    sqlx::query("RELEASE SAVEPOINT channel_final_stage")
        .execute(db)
        .await?;
    Ok(prepared)
}

pub(super) fn release_refusal(error: &AppError) -> Option<ReleaseRefusal> {
    match error {
        AppError::KnowledgeRelease {
            content,
            destination,
        } => Some(ReleaseRefusal::Audience(KnowledgeRefusal {
            content: *content,
            destination: *destination,
        })),
        AppError::RequestAboveLevel { content, limit } => {
            Some(ReleaseRefusal::Request(KnowledgeRefusal {
                content: *content,
                destination: *limit,
            }))
        }
        _ => None,
    }
}
