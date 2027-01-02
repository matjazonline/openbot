//! Fulfill a sandbox decision through its exact current local reviewer and controller.
use super::*;
use crate::{
    adapters::persistence::sandbox_control::{
        Controller, lock_controller_on, require_controller_level_on,
    },
    application::workflow::sandbox_control::{
        SandboxController, SandboxDecision, SandboxDecisionStore,
    },
    entities::access_level::AccessLevel,
};

#[derive(sqlx::FromRow)]
struct StoredDecision {
    run_id: Uuid,
    execution_id: Uuid,
    wait_id: Uuid,
    subject_kind: String,
    reply_proposal_id: Option<Uuid>,
    revision: i64,
    proposal_digest: String,
    submitted_by: Option<Uuid>,
    sandbox_control_id: Option<Uuid>,
}

#[async_trait]
impl SandboxDecisionStore for PostgresPersistence {
    async fn submit_sandbox_decision(
        &self,
        controller: SandboxController<'_>,
        mut command: SandboxDecision,
    ) -> AppResult<DecisionSubmission> {
        if command.feedback.len() > 65536
            || command.choice.len() > 140
            || command.artifact.len() != 64
        {
            return Err(AppError::BadRequest(
                "Invalid sandbox decision command".into(),
            ));
        }
        let fingerprint = hex_digest(&json!({
            "version":1,"decision":command.decision.0,"revision":command.revision,
            "artifact":command.artifact,"choice":command.choice,"feedback":command.feedback,
            "data":command.data,"reviewer":command.reviewer,"content_level":command.content_level
        }))?;
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(fingerprint.as_bytes()).to_vec();
        let reviewer = command.reviewer.as_uuid();
        let company = command.company.as_uuid();
        let controller = Controller::from_command(controller, command.company)?;
        let (operator, eval) = controller.columns();
        let mut tx = self.pool().begin().await?;
        let source = lock_controller_on(&mut tx, command.company, controller).await?;
        let head: DecisionHead = sqlx::query_as(
            "SELECT run_id,execution_id FROM workflow_decisions WHERE company_id=$1 AND id=$2",
        )
        .bind(company)
        .bind(command.decision.0)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(missing)?;
        let (run, content, target): (waits::WaitRun, AccessLevel, RunAssociation) =
            run_on(&mut tx, company, head.run_id, head.execution_id).await?;
        require_controller_level_on(
            &mut tx,
            command.company,
            controller,
            content.max(command.content_level),
        )
        .await?;
        let scope = ActivationRequest {
            company: command.company,
            run: RunId::new(head.run_id),
            execution: ExecutionId::new(head.execution_id),
            job: WorkflowJobId(sqlx::query_scalar(
                "SELECT id FROM background_tasks WHERE company_id=$1 AND workflow_execution_id=$2 FOR UPDATE",
            ).bind(company).bind(head.execution_id).fetch_one(&mut *tx).await?),
        };
        let wait = decision_wait(&mut tx, scope, command.decision).await?;
        let decision: StoredDecision = sqlx::query_as(
            "SELECT run_id,execution_id,wait_id,subject_kind,reply_proposal_id,revision,proposal_digest,submitted_by,
                    sandbox_control_id FROM workflow_decisions WHERE company_id=$1 AND id=$2 FOR UPDATE",
        ).bind(company).bind(command.decision.0).fetch_one(&mut *tx).await?;
        if decision.run_id != head.run_id
            || decision.execution_id != head.execution_id
            || decision.wait_id != wait.id
        {
            return Err(missing());
        }
        let final_reply = match decision.subject_kind.as_str() {
            "business" => false,
            "action_approval" if decision.reply_proposal_id.is_some() => {
                let policy = super::sandbox_reply_policy::approval_policy_on(
                    &mut tx,
                    scope,
                    command.decision.0,
                )
                .await?;
                if !super::sandbox_reply_policy::validate_live_on(
                    &mut tx,
                    scope,
                    &policy,
                    Some(command.decision.0),
                )
                .await?
                {
                    return Err(missing());
                }
                approvals::validate_choice(&command.choice, &command.data, &command.feedback)?;
                true
            }
            _ => return Err(missing()),
        };
        let (incarnation, clearance, root_role) =
            reviewer_on(&mut tx, company, command.decision.0, reviewer).await?;
        if content.max(command.content_level) > clearance {
            return Err(AppError::RequestAboveLevel {
                content: content.max(command.content_level),
                limit: clearance,
            });
        }
        if let Some(submitted) = decision.submitted_by {
            let previous: Option<(Option<Uuid>,Option<Uuid>,String,Vec<u8>)> = sqlx::query_as(
                "SELECT operator_user_id,eval_run_id,logical_key,fingerprint FROM sandbox_control_receipts
                  WHERE company_id=$1 AND id=$2 AND kind='decision' AND target_decision_id=$3",
            ).bind(company).bind(decision.sandbox_control_id).bind(command.decision.0)
                .fetch_optional(&mut *tx).await?;
            if submitted == reviewer
                && previous.is_some_and(|(user, eval_run, key, saved)| {
                    (user, eval_run) == (operator, eval)
                        && key == command.key.as_str()
                        && saved == digest
                })
            {
                return Ok(DecisionSubmission {
                    learning_feedback_dropped: false,
                    disposition: DecisionDisposition::Replayed,
                    revision: decision.revision,
                    successor: if final_reply && command.choice == "approve" {
                        None
                    } else {
                        successor_of(&mut tx, scope).await?
                    },
                });
            }
            return Err(AppError::Conflict(
                "Sandbox decision has already been submitted".into(),
            ));
        }
        if decision.revision != command.revision
            || decision.proposal_digest != command.artifact
            || !decision_is_open(&run, &wait, waits::now(&mut tx).await?)
        {
            return Err(AppError::Conflict(
                "Sandbox decision is stale or no longer open".into(),
            ));
        }
        sandbox_run::require_live_on(&mut tx, scope.company, scope.run).await?;
        let proof = SubmissionProof {
            source,
            controller,
            incarnation,
            target,
            content,
            wait: wait.id,
            revision: decision.revision,
            fingerprint: &fingerprint,
            digest: &digest,
        };
        if final_reply {
            record_sandbox_choice_on(&mut tx, scope, &command, &proof).await?;
            approvals::settle_choice_on(&mut tx, scope, command.decision).await?;
            let result = approvals::finish_choice_on(
                &mut tx,
                scope,
                command.decision,
                decision.revision,
                &command.choice,
            )
            .await?;
            tx.commit().await?;
            return Ok(result);
        }
        let binding = admission_binding::read_saved_binding(
            &mut tx,
            scope.company,
            WorkflowBindingId::new(run.binding_id),
            scope.run.as_uuid(),
        )
        .await?;
        let activation = activation::activate_on(&mut tx, scope)
            .await?
            .ok_or_else(invalid)?;
        let learning: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_follow_decisions
              WHERE company_id=$1 AND decision_id=$2 AND selection->>'learning_managers'='true')",
        )
        .bind(company)
        .bind(command.decision.0)
        .fetch_one(&mut *tx)
        .await?;
        if learning {
            restore_learning_sources(&activation.inputs["proposal"], &mut command.data)?;
            let allowed: bool = sqlx::query_scalar(
                "SELECT $4=ANY(workflow_learning_review_managers($1,$2,$3))
                        AND workflow_learning_review_items_allowed($1,$4,$5,$6,$7)",
            )
            .bind(company)
            .bind(scope.run.as_uuid())
            .bind(command.decision.0)
            .bind(reviewer)
            .bind(root_role)
            .bind(clearance.as_i16())
            .bind(&command.data)
            .fetch_one(&mut *tx)
            .await?;
            if !allowed {
                return Err(missing());
            }
        }
        let completion = prepare_business_choice(
            binding.bundle(),
            &activation,
            &command.choice,
            &command.feedback,
            &command.data,
        )?;
        record_sandbox_choice_on(&mut tx, scope, &command, &proof).await?;
        let successor = complete_business_on(
            &mut tx,
            self.app_domain(),
            scope,
            &run,
            batch_commit::CompletedStep {
                activated: &activation,
                graph: binding.bundle().compiled().graph(),
            },
            &completion,
            self.channel_reply_notices(),
        )
        .await?;
        if learning && matches!(successor, batch_commit::CompletionProgress::Advanced(_)) {
            learning_steps::declines::record_on(
                &mut tx,
                scope,
                &command.choice,
                &command.data,
                activation.inputs.get("proposal"),
            )
            .await?;
        }
        let successor = match successor {
            batch_commit::CompletionProgress::Advanced(next) => next,
            batch_commit::CompletionProgress::Parked => None,
            batch_commit::CompletionProgress::Refused => successor_of(&mut tx, scope).await?,
        };
        tx.commit().await?;
        Ok(DecisionSubmission {
            learning_feedback_dropped: false,
            disposition: DecisionDisposition::Applied,
            revision: command.revision + 1,
            successor,
        })
    }
}

struct SubmissionProof<'a> {
    source: Uuid,
    controller: Controller,
    incarnation: Uuid,
    target: RunAssociation,
    content: AccessLevel,
    wait: Uuid,
    revision: i64,
    fingerprint: &'a str,
    digest: &'a [u8],
}

async fn record_sandbox_choice_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    command: &SandboxDecision,
    proof: &SubmissionProof<'_>,
) -> AppResult<()> {
    let source = proof.source;
    let (operator, eval) = proof.controller.columns();
    let (incarnation, target, content) = (proof.incarnation, &proof.target, proof.content);
    let company = scope.company.as_uuid();
    let reviewer = command.reviewer.as_uuid();
    let receipt: Uuid = sqlx::query_scalar(
            "INSERT INTO sandbox_control_receipts
                  (company_id,source_company_id,logical_key,kind,operator_user_id,eval_run_id,
                   author_principal_id,author_membership_id,target_channel_id,target_principal_id,
                   target_thread_id,content_level,fingerprint,target_decision_id,target_wait_id,decision_revision)
             VALUES ($1,$2,$3,'decision',$4,$5,$6,$7,$8,$9,$10,$11::smallint,$12,$13,$14,$15)
             RETURNING id",
        ).bind(company).bind(source).bind(command.key.as_str()).bind(operator).bind(eval)
            .bind(reviewer).bind(incarnation).bind(target.channel_id).bind(target.principal_id)
            .bind(target.thread_id).bind(command.content_level.as_i16()).bind(proof.digest)
            .bind(command.decision.0).bind(proof.wait).bind(proof.revision).fetch_one(&mut **tx).await?;
    super::super::knowledge::raise_content_level_on(
        tx,
        scope.company,
        scope.run,
        content.max(command.content_level),
    )
    .await?;
    sqlx::query(
        "UPDATE workflow_decisions SET submitted_at=clock_timestamp(),submitted_by=$3,
                command_key=$4,command_fingerprint=$5,choice=$6,feedback=$7,data=$8,
                revision=revision+1,sandbox_control_id=$9
             WHERE company_id=$1 AND id=$2 AND submitted_at IS NULL",
    )
    .bind(company)
    .bind(command.decision.0)
    .bind(reviewer)
    .bind(command.key.as_str())
    .bind(proof.fingerprint)
    .bind(&command.choice)
    .bind(&command.feedback)
    .bind(&command.data)
    .bind(receipt)
    .execute(&mut **tx)
    .await?;
    follow_reviewers::withdraw_on(tx, scope.company, command.decision.0, &[]).await?;
    sqlx::query(
            "INSERT INTO workflow_run_events
                   (company_id,run_id,sequence,event_kind,execution_id,actor_standin_principal_id,sandbox_control_id)
             VALUES($1,$2,(SELECT COALESCE(MAX(sequence),0)+1 FROM workflow_run_events
                            WHERE company_id=$1 AND run_id=$2),'decision_submitted',$3,$4,$5)",
        ).bind(company).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(reviewer).bind(receipt).execute(&mut **tx).await?;
    Ok(())
}

async fn run_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    run: Uuid,
    execution: Uuid,
) -> AppResult<(waits::WaitRun, AccessLevel, RunAssociation)> {
    let owner = sqlx::query_as(
        "SELECT binding_id,state,deadline,max_steps FROM workflow_runs
          WHERE company_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(company)
    .bind(run)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    let (content,): (i16,) = sqlx::query_as(
        "SELECT content_level::smallint FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company)
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    let target = sqlx::query_as(
        "SELECT channel_id,principal_id,thread_id FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company)
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query_scalar::<_, Uuid>(
        "SELECT execution.id FROM workflow_executions AS execution
          WHERE execution.company_id=$1 AND execution.run_id=$2 AND execution.id=$3 FOR UPDATE",
    )
    .bind(company)
    .bind(run)
    .bind(execution)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    Ok((owner, content.try_into().map_err(|_| invalid())?, target))
}

pub(in crate::adapters::persistence::workflow) async fn reviewer_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    decision: Uuid,
    reviewer: Uuid,
) -> AppResult<(Uuid, AccessLevel, Option<String>)> {
    let (incarnation, clearance, root_role): (Uuid,i16,Option<String>) = sqlx::query_as(
        "SELECT member.id,LEAST(member.access_level,sandbox.access_level_ceiling)::smallint,
               (SELECT role FROM department_roles WHERE company_id=$1 AND department_id=root.id
                 AND principal_id=$3 AND role IN ('owner','admin') ORDER BY role DESC LIMIT 1)
           FROM workflow_decision_reviewers AS reviewer
           JOIN workflow_decisions AS decision ON decision.company_id=reviewer.company_id AND decision.id=reviewer.decision_id
           JOIN sandbox_standins AS seat ON seat.company_id=reviewer.company_id AND seat.principal_id=reviewer.principal_id
           JOIN sandbox_companies AS sandbox ON sandbox.company_id=reviewer.company_id
           JOIN departments AS root ON root.company_id=reviewer.company_id AND root.is_root
           JOIN department_members AS member ON member.company_id=root.company_id
             AND member.department_id=root.id AND member.principal_id=seat.principal_id
          WHERE reviewer.company_id=$1 AND reviewer.decision_id=$2 AND reviewer.principal_id=$3
            AND reviewer.sandbox_standin AND reviewer.sandbox_membership_id=member.id
            AND workflow_follow_reviewer_eligible($1,decision.run_id,$3)
            AND member.access_level IS NOT NULL FOR SHARE OF reviewer,member",
    ).bind(company).bind(decision).bind(reviewer).fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
    Ok((
        incarnation,
        clearance.try_into().map_err(|_| invalid())?,
        root_role,
    ))
}
