use super::*;
use crate::adapters::persistence::delivery::evidence::{
    UnknownSettlement, settle_unknown_delivery_on,
};
use serde_json::json;

/// Seal the content-free subject in the same reservation that precedes the provider call.
pub(in crate::adapters::persistence) async fn seal_meeting_effect_on(
    tx: &mut PgConnection,
    action: &FrozenAction,
    marker: Uuid,
    provider_key: Option<&ProviderIdempotencyKey>,
) -> AppResult<()> {
    use crate::application::workflow::http::{HttpOrigin, HttpRequest};

    let company = action.scope().company.as_uuid();
    let run = action.scope().run.as_uuid();
    let protected: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_runs AS run JOIN workflow_run_meetings AS witness
             ON witness.company_id=run.company_id AND witness.run_id IN (run.id,run.lineage_root_run_id)
         WHERE (run.company_id,run.id)=($1,$2))",
    ).bind(company).bind(run).fetch_one(&mut *tx).await?;
    if !protected {
        return Ok(());
    }
    let mut binding = ErasedOperation::from_action(action)?;
    binding.provider_key = provider_key.map(|key| key.as_str().to_owned());
    let resource_kind = match &binding.target {
        ActionTarget::Connection { resource_kind, .. }
        | ActionTarget::Local { resource_kind, .. } => resource_kind,
    };
    if resource_kind.as_str() == "http" {
        let origin: String = sqlx::query_scalar(
            "SELECT origin FROM workflow_http_connections WHERE (company_id,id)=($1,$2) FOR SHARE",
        )
        .bind(company)
        .bind(binding.resource())
        .fetch_one(&mut *tx)
        .await?;
        let args = &action.request().arguments;
        let request = if let Some(operation) = super::super::http::load_spec_operation_on(
            tx,
            action.scope().company,
            binding.resource(),
            action.operation_key().as_str(),
        )
        .await?
        {
            let compiled =
                crate::application::integrations::spec_import::compile_operation_request(
                    &operation, args,
                )?;
            HttpRequest::parse(&serde_json::to_value(compiled).map_err(|_| invalid())?)?
        } else {
            HttpRequest::parse(args)?
        };
        let destination =
            crate::adapters::guarded_http::request_url(&HttpOrigin::parse(&origin)?, &request)?;
        binding.bind_http(&request, &destination)?;
    }
    sqlx::query(
        "INSERT INTO workflow_erased_effect_operations(company_id,run_id,dispatch_id,binding)
         VALUES($1,$2,$3,$4)",
    )
    .bind(company)
    .bind(run)
    .bind(marker)
    .bind(serde_json::to_value(binding).map_err(|_| invalid())?)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub(super) async fn has_fenced_custody(
    tx: &mut PgConnection,
    command: &ReconcileActionCommand,
) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT meeting_run_custody_fenced($1,$2)")
            .bind(command.scope.company.as_uuid())
            .bind(command.scope.run.as_uuid())
            .fetch_one(tx)
            .await?,
    )
}

#[derive(sqlx::FromRow)]
struct DeliveryProofRow {
    delivery: Uuid,
    part: Uuid,
    recipient_digest: String,
    message_id: String,
    content_digest: String,
    transport: String,
    started_at: DateTime<Utc>,
}

async fn read(
    tx: &mut Transaction<'_, Postgres>,
    command: &ReconcileActionCommand,
    head: &RunHead,
) -> AppResult<ErasedEffectSnapshot> {
    let value: Value = sqlx::query_scalar(
        "SELECT binding FROM workflow_erased_effect_operations WHERE (company_id,run_id,dispatch_id)=($1,$2,$3)",
    ).bind(command.scope.company.as_uuid()).bind(command.scope.run.as_uuid()).bind(command.marker.as_uuid())
     .fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
    let operation: ErasedOperation = serde_json::from_value(value).map_err(|_| invalid())?;
    resources::lock_erased_resource(tx, command.actor, &operation).await?;
    let marker_created_at = marker_on(tx, command).await?;
    let database_now = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await?;
    let (entries, delivery) = match command.target {
        ReconciliationTarget::Remote => (
            entries_on(tx, command)
                .await?
                .into_iter()
                .map(|entry| (entry.id.as_uuid(), entry.created_at))
                .collect(),
            None,
        ),
        ReconciliationTarget::MessageDelivery { ordinal, delivery } => {
            let row = sqlx::query_as::<_,DeliveryProofRow>(
                "SELECT delivery.id AS delivery,part.id AS part,target.erased_recipient_sha256 AS recipient_digest,
                        metadata.rfc_message_id AS message_id,part.content_digest,delivery.transport,
                        part.request_started_at AS started_at
                 FROM workflow_message_destinations AS target
                 JOIN message_deliveries AS delivery ON (delivery.company_id,delivery.id)=(target.company_id,target.delivery_id)
                 JOIN email_message_metadata AS metadata ON (metadata.company_id,metadata.message_id)=(target.company_id,target.message_id)
                 JOIN message_delivery_parts AS part ON (part.company_id,part.delivery_id)=(delivery.company_id,delivery.id)
                 WHERE (target.company_id,target.run_id,target.invocation_id,target.ordinal,target.delivery_id)=($1,$2,$3,$4,$5)
                    AND delivery.status IN ('outcome_unknown','delivered')
                    AND target.erased_recipient_sha256 IS NOT NULL AND part.request_started_at IS NOT NULL
                    AND (SELECT count(*) FROM message_delivery_parts AS all_parts
                      WHERE (all_parts.company_id,all_parts.delivery_id)=(delivery.company_id,delivery.id))=1
                 FOR UPDATE OF delivery,part",
            ).bind(command.scope.company.as_uuid()).bind(command.scope.run.as_uuid())
             .bind(command.subject.invocation.as_uuid()).bind(i16::from(ordinal)).bind(delivery)
             .fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
            (
                Vec::new(),
                Some(ErasedDelivery {
                    delivery: row.delivery,
                    part: row.part,
                    recipient_digest: row.recipient_digest,
                    message_id: row.message_id,
                    content_digest: row.content_digest,
                    transport: row.transport,
                    request_started_at: row.started_at,
                }),
            )
        }
    };
    let snapshot = ErasedEffectSnapshot {
        operation,
        subject: command.subject.clone(),
        marker: command.marker,
        marker_created_at,
        entries,
        delivery,
        revision: head.revision,
        database_now,
    };
    if !snapshot.owns(command) {
        return Err(missing());
    }
    Ok(snapshot)
}

pub(super) async fn prepare(
    tx: &mut Transaction<'_, Postgres>,
    command: &ReconcileActionCommand,
    head: &RunHead,
    request_digest: &ReconciliationRequestDigest,
) -> AppResult<ReconciliationPreparation> {
    let snapshot = read(tx, command, head).await?;
    if let Some(result) = replay_on(tx, command, request_digest, head.revision).await? {
        return Ok(ReconciliationPreparation::ErasedRecorded {
            operation: snapshot.operation,
            result,
        });
    }
    let outcome = if command.expected_revision != head.revision {
        Some(ReconciliationOutcome::RevisionConflict)
    } else if overflow_on(tx, command).await? {
        Some(ReconciliationOutcome::Blocked {
            reason: ReconciliationBlockedReason::BoundExceeded,
        })
    } else {
        None
    };
    if let Some(outcome) = outcome {
        record_refusal_on(tx, command, request_digest, head.revision, &outcome).await?;
        return Ok(ReconciliationPreparation::ErasedRecorded {
            operation: snapshot.operation,
            result: refusal_result(outcome, head.revision),
        });
    }
    Ok(ReconciliationPreparation::Erased(Box::new(snapshot)))
}

pub(super) async fn settle(
    persistence: &PostgresPersistence,
    command: &ReconcileActionCommand,
    snapshot: &ErasedEffectSnapshot,
    evidence: VerifiedEvidence,
) -> AppResult<ReconciliationResult> {
    let mut tx = persistence.pool().begin().await?;
    sqlx::query(
        "SELECT set_config('lock_timeout','5s',true),set_config('statement_timeout','5s',true)",
    )
    .execute(&mut *tx)
    .await?;
    authority::authorize_person_with_locks(
        &mut tx,
        command.scope.company,
        command.actor,
        row_locks::RowLocks::Wait,
    )
    .await?;
    super::super::super::administration::management_role_on(
        &mut tx,
        command.actor.user_id(),
        command.scope.company,
        crate::application::ports::administration::ManagementTarget::AnyUnit,
    )
    .await?
    .ok_or_else(missing)?;
    let head = head_on(&mut tx, command).await?;
    management::authorize_locked_association_with_locks(
        &mut tx,
        command.scope.company,
        command.actor,
        head.association,
        row_locks::RowLocks::Wait,
    )
    .await?;
    association::authorize_association(
        &mut tx,
        command.scope.company,
        command.actor,
        head.association,
    )
    .await?;
    if !has_fenced_custody(&mut tx, command).await? {
        return Err(missing());
    }
    let current = read(&mut tx, command, &head).await?;
    let digest = command.request_digest()?;
    if let Some(result) = replay_on(&mut tx, command, &digest, head.revision).await? {
        tx.commit().await?;
        return Ok(result);
    }
    if head.revision != snapshot.revision
        || current.coverage()? != snapshot.coverage()?
        || evidence.coverage_digest() != &snapshot.coverage()?
        || evidence.request_digest() != &digest
        || evidence.verified_at() > current.database_now
        || (evidence.registration().is_some() && evidence.valid_until() <= current.database_now)
    {
        let outcome = ReconciliationOutcome::Blocked {
            reason: ReconciliationBlockedReason::StaleSnapshot,
        };
        record_refusal_on(&mut tx, command, &digest, head.revision, &outcome).await?;
        tx.commit().await?;
        return Ok(refusal_result(outcome, head.revision));
    }
    let company = command.scope.company.as_uuid();
    let run = command.scope.run.as_uuid();
    let execution = command.scope.execution.as_uuid();
    let invocation = command.subject.invocation.as_uuid();
    let argument = command.subject.argument_digest.as_str();
    let dispatch = command.marker.as_uuid();
    let registration = evidence.registration();
    let id = ActionEvidenceId::new(Uuid::new_v4());
    let command_id = Uuid::new_v4();
    let applied = evidence.disposition() == EffectiveEvidenceDisposition::Applied;
    let (request, entry) = match evidence.applied_request() {
        Some(AppliedEvidenceRequest::RemoteEntry(entry)) => {
            (Some("remote_entry"), Some(entry.as_uuid()))
        }
        Some(AppliedEvidenceRequest::Delivery { .. }) => (Some("delivery"), None),
        _ => (None, None),
    };
    let (ordinal, delivery) = match command.target {
        ReconciliationTarget::Remote => (None, None),
        ReconciliationTarget::MessageDelivery { ordinal, delivery } => {
            (Some(i16::from(ordinal)), Some(delivery))
        }
    };
    if applied {
        let recorded: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_action_evidence
             WHERE (company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id)=($1,$2,$3,$4,$5,$6)
               AND disposition='applied' AND (applied_remote_entry_id=$7 OR delivery_id=$8))",
        )
        .bind(company).bind(run).bind(execution).bind(invocation).bind(argument).bind(dispatch)
        .bind(entry).bind(delivery).fetch_one(&mut *tx).await?;
        if recorded {
            let outcome = ReconciliationOutcome::AppliedRecorded { receipt: false };
            record_refusal_on(&mut tx, command, &digest, head.revision, &outcome).await?;
            tx.commit().await?;
            return Ok(refusal_result(outcome, head.revision));
        }
    }
    sqlx::query(
        "INSERT INTO workflow_action_evidence(company_id,run_id,execution_id,invocation_id,argument_digest,
             dispatch_id,id,actor_id,command_id,command_key,request_digest,coverage_digest,disposition,
             registration,verifier_version,provider,authoritative_reference,operation_signature,
             observed_at,verified_at,valid_until,grant_eligible,diagnostic,applied_request,applied_remote_entry_id,
             delivery_ordinal,delivery_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,
             false,$22,$23,$24,$25,$26)",
    ).bind(company).bind(run).bind(execution).bind(invocation).bind(argument).bind(dispatch)
     .bind(id.as_uuid()).bind(command.actor.user_id()).bind(command_id).bind(command.command_key.as_str())
     .bind(digest.as_str()).bind(evidence.coverage_digest().as_str()).bind(if applied {"applied"} else {"unknown"})
     .bind(registration.map(|r|r.id().as_str())).bind(registration.map(|r|r.version().as_str()))
     .bind(registration.map(|r|r.provider().as_str())).bind(evidence.authoritative_reference().map(|r|r.as_str()))
     .bind(registration.map(|r|r.operation().as_str())).bind(evidence.observed_at()).bind(evidence.verified_at())
     .bind(evidence.valid_until()).bind(evidence.diagnostic()).bind(request).bind(entry).bind(ordinal).bind(delivery)
     .execute(&mut *tx).await?;
    for (entry, _) in &snapshot.entries {
        sqlx::query("INSERT INTO workflow_action_evidence_coverage(company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,evidence_id,remote_entry_id)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(company).bind(run).bind(execution).bind(invocation).bind(argument).bind(dispatch)
            .bind(id.as_uuid()).bind(entry).execute(&mut *tx).await?;
    }
    let outcome = if let (true, Some(delivery)) = (applied, &current.delivery) {
        let state: String = sqlx::query_scalar(
            "SELECT status FROM message_deliveries WHERE (company_id,id)=($1,$2)",
        )
        .bind(company)
        .bind(delivery.delivery)
        .fetch_one(&mut *tx)
        .await?;
        if state == "outcome_unknown" {
            settle_unknown_delivery_on(
                &mut tx,
                delivery.delivery,
                delivery.part,
                UnknownSettlement::Delivered {
                    evidence: id.as_uuid(),
                },
            )
            .await?;
        }
        ReconciliationOutcome::AppliedRecorded { receipt: false }
    } else if applied {
        facts::truth_on(&mut tx, command, &evidence, id).await?
    } else {
        ReconciliationOutcome::UnknownRecorded
    };
    let audit: i64=sqlx::query_scalar(
        "INSERT INTO workflow_run_events(company_id,run_id,sequence,event_kind,actor_id,execution_id)
         SELECT $1,$2,COALESCE(MAX(sequence),0)+1,'action_reconciled',$3,$4
         FROM workflow_run_events WHERE company_id=$1 AND run_id=$2 RETURNING sequence",
    ).bind(company).bind(run).bind(command.actor.user_id()).bind(execution).fetch_one(&mut *tx).await?;
    let final_revision = head_on(&mut tx, command).await?.revision;
    sqlx::query("INSERT INTO workflow_action_evidence_commands(company_id,command_key,id,run_id,execution_id,invocation_id,
         argument_digest,dispatch_id,actor_id,request_digest,expected_revision,result_revision,outcome,evidence_id,
         audit_sequence,previous_state,previous_waiting_reason) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17)")
        .bind(company).bind(command.command_key.as_str()).bind(command_id).bind(run).bind(execution).bind(invocation)
        .bind(argument).bind(dispatch).bind(command.actor.user_id()).bind(digest.as_str())
        .bind(revision(command.expected_revision.0)?).bind(revision(final_revision.0)?)
        .bind(json!(outcome)).bind(id.as_uuid()).bind(audit).bind(settlement::state_name(head.state))
        .bind(settlement::waiting_reason(head.state)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(ReconciliationResult {
        outcome,
        revision: final_revision,
        evidence: Some(id),
        replayed: false,
    })
}
