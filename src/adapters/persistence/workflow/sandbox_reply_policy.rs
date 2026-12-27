//! Sealed setup and current authority for a final reply review in a sandbox.
use super::*;
use crate::{
    application::workflow::{
        activation::ActivationRequest,
        channel_reply::{ConfigureChannelReply, ReplyApprovalPolicy},
    },
    entities::transport::PrincipalId,
};

pub(super) async fn selected_policy_on(
    db: &mut PgConnection,
    request: &ConfigureChannelReply,
    member: Option<PrincipalId>,
) -> AppResult<Option<(Uuid, ReplyApprovalPolicy)>> {
    use crate::entities::address::AddressTarget;
    let (channel, principal) = match request.target {
        AddressTarget::Desk(channel) => (Some(channel), None),
        AddressTarget::Principal(principal) => (None, Some(principal.as_uuid())),
    };
    let row: Option<(Uuid, sqlx::types::Json<ReplyApprovalPolicy>)> = sqlx::query_as(
        "SELECT protected.binding_id,protected.policy FROM sandbox_setup_reply_policies AS protected
         JOIN channel_reply_settings AS selected ON (selected.company_id,selected.binding_id)=(protected.company_id,protected.binding_id)
         WHERE selected.company_id=$1 AND selected.channel_id IS NOT DISTINCT FROM $2::uuid
           AND selected.principal_id IS NOT DISTINCT FROM $3::uuid
           AND selected.member_principal_id IS NOT DISTINCT FROM $4::uuid AND selected.approval_policy=protected.policy",
    ).bind(request.company.as_uuid()).bind(channel).bind(principal)
        .bind(member.map(PrincipalId::as_uuid)).fetch_optional(db).await?;
    Ok(row.map(|(binding, sqlx::types::Json(policy))| (binding, policy)))
}

pub(super) async fn install_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
    binding: WorkflowBindingId,
    source: Uuid,
    policy: &ReplyApprovalPolicy,
    originals: &[Uuid],
) -> AppResult<()> {
    let locals = policy.reviewers();
    if locals.len() != originals.len() {
        return Err(missing());
    }
    let mut seats: Vec<_> = locals.iter().zip(originals).enumerate().collect();
    seats.sort_unstable_by_key(|(_, (local, _))| **local);
    let company = request.company;
    let related = RelatedAssociation::inbox(request.target);
    let mut memberships = vec![Uuid::nil(); locals.len()];
    for (index, (&local, &original)) in seats {
        let eligible: Option<Uuid> = sqlx::query_scalar(
            "SELECT seat.principal_id FROM sandbox_standins AS seat
             JOIN departments AS root ON root.company_id=seat.company_id AND root.is_root
             JOIN department_roles AS role ON (role.company_id,role.department_id,role.principal_id)=(seat.company_id,root.id,seat.principal_id)
             WHERE seat.company_id=$1 AND seat.source_company_id=$2 AND seat.principal_id=$3
               AND seat.source_principal_id=$4 AND role.role='admin' FOR SHARE OF seat,role",
        ).bind(company.as_uuid()).bind(source).bind(local).bind(original)
            .fetch_optional(&mut **tx).await?;
        if eligible.is_none() {
            return Err(missing());
        }
        let (incarnation, _) = super::bindings::check_standin_association_on(
            tx,
            company,
            PrincipalId::new(local),
            related,
        )
        .await?;
        memberships[index] = incarnation;
    }
    sqlx::query(
        "INSERT INTO sandbox_setup_reply_policies
            (company_id,binding_id,source_company_id,policy,source_reviewers,local_reviewers,memberships)
         VALUES($1,$2,$3,$4,$5,$6,$7)",
    ).bind(company.as_uuid()).bind(binding.as_uuid()).bind(source)
        .bind(serde_json::to_value(policy).map_err(|_| invalid())?)
        .bind(originals).bind(locals).bind(&memberships).execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn validate_live_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    policy: &ReplyApprovalPolicy,
    decision: Option<Uuid>,
) -> AppResult<bool> {
    let company = scope.company.as_uuid();
    let run = scope.run.as_uuid();
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_runs AS run
         JOIN sandbox_setup_reply_policies AS copied ON (copied.company_id,copied.binding_id)=(run.company_id,run.binding_id)
         WHERE run.company_id=$1 AND run.id=$2)",
    )
    .bind(company).bind(run).fetch_one(&mut *db).await?;
    if !installed {
        return Ok(false);
    }
    sandbox_run::require_live_on(db, scope.company, scope.run).await?;
    let bytes = serde_json::to_value(policy).map_err(|_| invalid())?;
    let (reviewers, memberships): (Vec<Uuid>, Vec<Uuid>) = sqlx::query_as(
        "SELECT copied.local_reviewers,copied.memberships
         FROM workflow_runs AS run
         JOIN channel_reply_owners AS owned ON (owned.company_id,owned.run_id)=(run.company_id,run.id)
         JOIN sandbox_setup_reply_policies AS copied ON (copied.company_id,copied.binding_id)=(run.company_id,run.binding_id)
         JOIN channel_reply_settings AS selected ON (selected.company_id,selected.binding_id)=(copied.company_id,copied.binding_id)
             AND (selected.channel_id,selected.principal_id,selected.member_principal_id) IS NOT DISTINCT FROM
                 (owned.channel_id,owned.principal_id,owned.member_principal_id)
         WHERE run.company_id=$1 AND run.id=$2 AND owned.approval_policy=$3
           AND copied.policy=$3 AND selected.approval_policy=$3 FOR SHARE OF copied,selected",
    ).bind(company).bind(run).bind(bytes).fetch_optional(&mut *db).await?.ok_or_else(missing)?;
    if reviewers != policy.reviewers() || reviewers.len() != memberships.len() {
        return Err(missing());
    }
    let mut seats: Vec<_> = reviewers.into_iter().zip(memberships).collect();
    seats.sort_unstable();
    for (reviewer, membership) in seats {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT member.id FROM workflow_runs AS run
             JOIN sandbox_companies AS setup ON setup.company_id=run.company_id
             JOIN departments AS root ON root.company_id=run.company_id AND root.is_root
             JOIN department_members AS member ON member.company_id=root.company_id AND member.department_id=root.id
             JOIN department_roles AS role ON (role.company_id,role.department_id,role.principal_id)=(member.company_id,member.department_id,member.principal_id)
             WHERE run.company_id=$1 AND run.id=$2 AND member.principal_id=$3 AND member.id=$4
               AND role.role='admin' AND LEAST(member.access_level,setup.access_level_ceiling)>=run.content_level
               AND public.workflow_follow_reviewer_eligible($1,$2,$3)
               AND ($5::uuid IS NULL OR EXISTS (SELECT 1 FROM workflow_decision_reviewers AS pending
                  WHERE pending.company_id=$1 AND pending.decision_id=$5 AND pending.principal_id=$3
                    AND pending.sandbox_standin AND pending.sandbox_membership_id=$4))
             FOR SHARE OF member,role",
        ).bind(company).bind(run).bind(reviewer).bind(membership)
            .bind(decision).fetch_optional(&mut *db).await?.ok_or_else(missing)?;
    }
    Ok(true)
}

pub(super) async fn approval_policy_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: Uuid,
) -> AppResult<ReplyApprovalPolicy> {
    let policy: serde_json::Value = sqlx::query_scalar(
        "SELECT proposal.approval_policy FROM workflow_decisions AS decision
         JOIN channel_reply_proposals AS proposal
           ON (proposal.company_id,proposal.run_id,proposal.execution_id,proposal.id)=
              (decision.company_id,decision.run_id,decision.execution_id,decision.reply_proposal_id)
         JOIN workflow_action_intents AS action ON (action.company_id,action.id)=
              (proposal.company_id,proposal.invocation_id)
         JOIN workflow_waits AS wait ON (wait.company_id,wait.run_id,wait.execution_id,wait.id)=
              (decision.company_id,decision.run_id,decision.execution_id,decision.wait_id)
         WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3
           AND decision.id=$4 AND decision.job_id=$5 AND decision.subject_kind='action_approval'
           AND (proposal.approval_decision_id,proposal.invocation_id,proposal.job_id)=
               (decision.id,decision.action_invocation_id,decision.job_id)
           AND (proposal.argument_digest,proposal.operation_digest)=(decision.argument_digest,decision.operation_digest)
           AND action.origin_kind='channel_final' AND action.reply_proposal_id=proposal.id
           AND proposal.approval_deadline=wait.deadline AND proposal.approval_policy IS NOT NULL",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(decision).bind(scope.job.0).fetch_optional(db).await?.ok_or_else(missing)?;
    serde_json::from_value(policy).map_err(|_| invalid())
}

pub(super) async fn approved_receipt_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_decisions AS decision
         JOIN sandbox_control_receipts AS receipt
           ON (receipt.company_id,receipt.id)=(decision.company_id,decision.sandbox_control_id)
         JOIN workflow_decision_reviewers AS reviewer
           ON (reviewer.company_id,reviewer.decision_id,reviewer.principal_id)=
              (decision.company_id,decision.id,decision.submitted_by)
         WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.id=$4
           AND decision.subject_kind='action_approval' AND decision.reply_proposal_id IS NOT NULL
           AND receipt.kind='decision' AND receipt.target_decision_id=decision.id AND receipt.target_wait_id=decision.wait_id
           AND receipt.author_principal_id=decision.submitted_by AND reviewer.sandbox_standin
           AND receipt.author_membership_id=reviewer.sandbox_membership_id
           AND receipt.accepted_xact=decision.submitted_xact AND receipt.decision_revision+1=decision.revision
           AND receipt.logical_key=decision.command_key
           AND receipt.fingerprint=sha256(convert_to(decision.command_fingerprint,'UTF8')))",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(decision).fetch_one(db).await?)
}
