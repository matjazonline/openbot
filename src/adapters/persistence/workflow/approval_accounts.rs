//! Account-lock hints for frozen principal-valued final-response policies.
use super::*;
use crate::application::workflow::actions::ActionScope;
use crate::application::workflow::channel_reply::ReplyApprovalPolicy;
use crate::application::workflow::decisions::{DecisionNotices, reviewer_deadline};
use serde_json::Value;

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub(super) struct PrincipalAccount {
    pub(super) principal_id: Uuid,
    pub(super) user_id: Uuid,
}
#[derive(PartialEq, Eq)]
pub(super) struct ApprovalAccounts {
    policy: Option<Value>,
    mappings: Vec<PrincipalAccount>,
}
impl ApprovalAccounts {
    pub(super) fn users(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.mappings.iter().map(|mapping| mapping.user_id)
    }
}

/// Discover without principal locks. Call again after account locks and company serialization.
pub(super) async fn load_on(
    db: &mut PgConnection,
    scope: ActionScope,
) -> AppResult<ApprovalAccounts> {
    if super::meta_financial::restricted_action_on(db, scope, None).await? {
        return Err(crate::application::workflow::meta_financial::denied());
    }
    let policy: Option<Value> = sqlx::query_scalar(
        "SELECT owner.approval_policy FROM channel_reply_owners AS owner \
        WHERE owner.company_id=$1 AND owner.run_id=$2 AND owner.approval_policy IS NOT NULL",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_optional(&mut *db)
    .await?;
    let Some(value) = policy.as_ref() else {
        return Ok(ApprovalAccounts {
            policy,
            mappings: Vec::new(),
        });
    };
    let parsed: ReplyApprovalPolicy =
        serde_json::from_value(value.clone()).map_err(|_| invalid())?;
    let mappings = resolve_on(db, scope.company, parsed.reviewers()).await?;
    Ok(ApprovalAccounts { policy, mappings })
}

pub(super) async fn resolve_on(
    db: &mut PgConnection,
    company: CompanyId,
    principals: &[Uuid],
) -> AppResult<Vec<PrincipalAccount>> {
    let mappings = mapped_on(db, company, principals).await?;
    if mappings.len() != principals.len() {
        return Err(missing());
    }
    Ok(mappings)
}

pub(super) async fn mapped_on(
    db: &mut PgConnection,
    company: CompanyId,
    principals: &[Uuid],
) -> AppResult<Vec<PrincipalAccount>> {
    if principals.is_empty() {
        return Ok(Vec::new());
    }
    if principals.len() > registry::MAX_REVIEWERS {
        return Err(invalid());
    }
    let mappings: Vec<PrincipalAccount> = sqlx::query_as(
        "SELECT id AS principal_id,user_id FROM principals WHERE company_id=$1 AND id=ANY($2) \
         AND kind='person' ORDER BY id LIMIT 17",
    )
    .bind(company.as_uuid())
    .bind(principals)
    .fetch_all(db)
    .await?;
    Ok(mappings)
}

#[derive(PartialEq, Eq)]
pub(super) enum ActionApprovalAccounts {
    NotApplicable,
    /// A decision or dispatch exists for the invocation. An approved `apply_blueprint` carries
    /// its approver, whose account joins the union before company ownership (p05 D1.4).
    Recorded(Option<PrincipalAccount>),
    GoogleDecider(PrincipalAccount),
    Unavailable(Value),
    Pending {
        configuration: Value,
        principals: Vec<Uuid>,
        mappings: Vec<PrincipalAccount>,
    },
}

impl ActionApprovalAccounts {
    pub(super) fn users(&self) -> impl Iterator<Item = Uuid> + '_ {
        let mappings = match self {
            Self::Pending { mappings, .. } => mappings.as_slice(),
            Self::Recorded(Some(approver)) | Self::GoogleDecider(approver) => {
                std::slice::from_ref(approver)
            }
            _ => &[],
        };
        mappings.iter().map(|mapping| mapping.user_id)
    }
}

/// Read only typed selectors. Missing reviewers remain the actual park's unavailable outcome;
/// all still-present accounts are hinted so even a refused park cannot acquire one late.
pub(super) async fn action_on(
    db: &mut PgConnection,
    request: &crate::application::workflow::actions::ActionDispatchRequest,
    notices: Option<&DecisionNotices>,
) -> AppResult<ActionApprovalAccounts> {
    if super::meta_financial::restricted_action_on(
        db,
        request.scope(),
        Some(request.fence.scope.job),
    )
    .await?
    {
        return Ok(ActionApprovalAccounts::NotApplicable);
    }
    if decisions::approvals::already_recorded_on(db, request).await? {
        return recorded_approver_on(db, request).await;
    }
    if notices.is_none() {
        return Ok(ActionApprovalAccounts::NotApplicable);
    }
    let scope = request.fence.scope;
    let configuration: Option<Value> = sqlx::query_scalar::<_, Option<Value>>(
        "SELECT frozen_inputs->'approval' FROM workflow_executions \
         WHERE company_id=$1 AND run_id=$2 AND id=$3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_optional(&mut *db)
    .await?
    .flatten();
    let Some(configuration) = configuration else {
        return Ok(ActionApprovalAccounts::NotApplicable);
    };
    let Ok((selectors, _)) = reviewer_deadline(&configuration) else {
        return Ok(ActionApprovalAccounts::Unavailable(configuration));
    };
    let principals = match reviewer_resolution::resolve_on(db, scope, &selectors).await {
        Ok(principals) => principals,
        Err(AppError::BadRequest(_) | AppError::WorkflowRole(_)) => {
            return Ok(ActionApprovalAccounts::Unavailable(configuration));
        }
        Err(error) => return Err(error),
    };
    let mappings = mapped_on(db, scope.company, &principals).await?;
    Ok(ActionApprovalAccounts::Pending {
        configuration,
        principals,
        mappings,
    })
}

/// The approver of a recorded `apply_blueprint` approval, read without locks like every hint.
async fn recorded_approver_on(
    db: &mut PgConnection,
    request: &crate::application::workflow::actions::ActionDispatchRequest,
) -> AppResult<ActionApprovalAccounts> {
    let operation: Option<Value> = sqlx::query_scalar(
        "SELECT operation FROM workflow_action_intents WHERE company_id=$1 AND id=$2
         AND run_id=$3 AND execution_id=$4 AND argument_digest=$5",
    )
    .bind(request.scope().company.as_uuid())
    .bind(request.subject.invocation.as_uuid())
    .bind(request.scope().run.as_uuid())
    .bind(request.scope().execution.as_uuid())
    .bind(request.subject.argument_digest.as_str())
    .fetch_optional(&mut *db)
    .await?;
    let Some(operation) = operation else {
        return Ok(ActionApprovalAccounts::Recorded(None));
    };
    let action = crate::application::workflow::actions::FrozenAction::restore(operation)?;
    let google = decisions::approvals::google_write(&action);
    if !google && !decisions::approvals::approves_as_actor(&action) {
        return Ok(ActionApprovalAccounts::Recorded(None));
    }
    let approver = decisions::approvals::approver_on(
        db,
        request.scope(),
        &request.subject,
        action.operation_digest().as_str(),
    )
    .await?;
    if google
        && decisions::approvals::approved(
            db,
            request.fence.scope,
            &request.subject,
            action.operation_digest().as_str(),
        )
        .await?
        .is_some()
    {
        return Ok(ActionApprovalAccounts::GoogleDecider(
            approver.ok_or_else(missing)?,
        ));
    }
    Ok(ActionApprovalAccounts::Recorded(approver))
}
