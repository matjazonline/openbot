use super::*;
use crate::application::workflow::actions::ErasedEffectSnapshot;
use sha2::{Digest, Sha256};

struct AcceptedCrmNote {
    registration: EvidenceVerifierRegistration,
    path: String,
    origin: String,
    body: serde_json::Value,
    entry: crate::domain::workflow::ActionRemoteEntryId,
    observed_at: chrono::DateTime<Utc>,
}

struct MailEvidence {
    registration: EvidenceVerifierRegistration,
    mail: AcceptedMail,
}

#[async_trait::async_trait]
impl ActionEvidenceVerifier for MailEvidence {
    fn registration(&self) -> &EvidenceVerifierRegistration {
        &self.registration
    }

    async fn verify_erased(
        &self,
        snapshot: &ErasedEffectSnapshot,
        reference: &EvidenceRecordReference,
        _: &tokio_util::sync::CancellationToken,
    ) -> AppResult<Option<EvidenceAttestation>> {
        let delivery = snapshot.delivery.as_ref().unwrap();
        if delivery.message_id != self.mail.wire.message_id.as_str()
            || delivery.recipient_digest
                != format!(
                    "{:x}",
                    Sha256::digest(self.mail.wire.recipients_to[0].as_str())
                )
            || delivery.content_digest != self.mail.digest
            || reference.as_str() != "accepted-mail"
        {
            return Err(AppError::BadRequest(
                "Mail acceptance does not match".into(),
            ));
        }
        Ok(Some(EvidenceAttestation {
            disposition: VerifiedDisposition::Applied {
                recovered_result: None,
                request: AppliedEvidenceRequest::Delivery {
                    accepted_at: self.mail.accepted_at,
                },
            },
            authoritative_reference: reference.clone(),
            observed_at: snapshot.database_now,
            valid_until: snapshot.database_now + chrono::Duration::minutes(1),
            diagnostic: AttestationDiagnostic::new(self.registration.provider().clone()),
        }))
    }

    async fn verify(
        &self,
        snapshot: &ReconciliationSnapshot,
        reference: &EvidenceRecordReference,
        _: &tokio_util::sync::CancellationToken,
    ) -> AppResult<EvidenceAttestation> {
        let subject = snapshot.delivery.as_ref().unwrap();
        assert_eq!(subject.message_id, self.mail.wire.message_id.as_str());
        assert_eq!(subject.recipient, self.mail.wire.recipients_to[0].as_str());
        assert_eq!(subject.content_digest, self.mail.digest);
        Ok(EvidenceAttestation {
            disposition: VerifiedDisposition::Applied {
                recovered_result: None,
                request: AppliedEvidenceRequest::Delivery {
                    accepted_at: self.mail.accepted_at,
                },
            },
            authoritative_reference: reference.clone(),
            observed_at: snapshot.database_now,
            valid_until: snapshot.database_now + chrono::Duration::minutes(1),
            diagnostic: AttestationDiagnostic::new(self.registration.provider().clone()),
        })
    }
}

#[async_trait::async_trait]
impl ActionEvidenceVerifier for AcceptedCrmNote {
    fn registration(&self) -> &EvidenceVerifierRegistration {
        &self.registration
    }

    async fn verify_erased(
        &self,
        snapshot: &ErasedEffectSnapshot,
        reference: &EvidenceRecordReference,
        _: &tokio_util::sync::CancellationToken,
    ) -> AppResult<Option<EvidenceAttestation>> {
        let wire_digest = |value: &serde_json::Value| {
            format!("{:x}", Sha256::digest(serde_json::to_vec(value).unwrap()))
        };
        if snapshot.operation.method.as_deref() != Some("POST")
            || snapshot.operation.path_digest != Some(wire_digest(&json!(self.path)))
            || snapshot.operation.destination_digest
                != Some(format!(
                    "{:x}",
                    Sha256::digest(format!("{}{}", self.origin, self.path))
                ))
            || snapshot.operation.body_digest != Some(wire_digest(&self.body))
            || snapshot.entries.len() != 1
            || snapshot.entries[0].0 != self.entry.as_uuid()
            || reference.as_str() != "fixture-note"
        {
            return Err(AppError::BadRequest("CRM acceptance does not match".into()));
        }
        Ok(Some(EvidenceAttestation {
            disposition: VerifiedDisposition::Applied {
                recovered_result: None,
                request: AppliedEvidenceRequest::RemoteEntry(self.entry),
            },
            authoritative_reference: reference.clone(),
            observed_at: self.observed_at,
            valid_until: self.observed_at + chrono::Duration::minutes(1),
            diagnostic: AttestationDiagnostic::new(self.registration.provider().clone()),
        }))
    }

    async fn verify(
        &self,
        snapshot: &ReconciliationSnapshot,
        reference: &EvidenceRecordReference,
        _: &tokio_util::sync::CancellationToken,
    ) -> AppResult<EvidenceAttestation> {
        assert_eq!(snapshot.entries.len(), 1);
        assert_eq!(snapshot.entries[0].id, self.entry);
        let arguments = &snapshot.action.request().arguments;
        assert_eq!(arguments["path"], self.path);
        assert_eq!(arguments["body"], self.body);
        Ok(EvidenceAttestation {
            disposition: VerifiedDisposition::Applied {
                recovered_result: Some(json!({
                    "status":201,"headers":{},"body":{"note_id":"fixture-note"}
                })),
                request: AppliedEvidenceRequest::RemoteEntry(self.entry),
            },
            authoritative_reference: reference.clone(),
            observed_at: self.observed_at,
            valid_until: self.observed_at + chrono::Duration::minutes(1),
            diagnostic: AttestationDiagnostic::new(self.registration.provider().clone()),
        })
    }
}

struct HeldLegacyCrmNote {
    verifier: Arc<AcceptedCrmNote>,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl ActionEvidenceVerifier for HeldLegacyCrmNote {
    fn registration(&self) -> &EvidenceVerifierRegistration {
        self.verifier.registration()
    }

    async fn verify(
        &self,
        snapshot: &ReconciliationSnapshot,
        reference: &EvidenceRecordReference,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> AppResult<EvidenceAttestation> {
        let accepted = self
            .verifier
            .verify(snapshot, reference, cancellation)
            .await?;
        self.entered.notify_one();
        self.release.notified().await;
        Ok(accepted)
    }
}

pub(super) async fn reconcile_crm_note(
    f: &Fixture,
    peer: &Server,
    meeting: ScopedMeeting,
    actor: WorkflowActor,
    delete_via: Option<&MeetingHttp>,
) {
    assert_eq!(peer.calls().len(), 2);
    let (method, path) = peer.calls()[1].clone();
    assert_eq!(method, "POST");
    assert_eq!(path, "/records/Deal42/notes");
    let body = serde_json::from_slice::<serde_json::Value>(&peer.body(1)).unwrap();
    assert_eq!(
        body,
        json!({
            "meeting_session_id":meeting.session.as_uuid(),
            "action_items":["Send the revised schedule"]
        })
    );
    let (run, execution, marker, subject, revision, entry): (Uuid, Uuid, Uuid, serde_json::Value, i64, Uuid) =
        sqlx::query_as(
            "SELECT dispatch.run_id,dispatch.execution_id,dispatch.id,
               jsonb_build_object('invocation',dispatch.invocation_id,'argument_digest',dispatch.argument_digest),
               run.revision,entry.id
             FROM workflow_action_dispatches AS dispatch
             JOIN workflow_action_remote_entries AS entry
               ON (entry.company_id,entry.dispatch_id)=(dispatch.company_id,dispatch.id)
             JOIN workflow_runs AS run ON (run.company_id,run.id)=(dispatch.company_id,dispatch.run_id)
             WHERE dispatch.company_id=$1 AND dispatch.effect_kind='remote'",
        )
        .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
    let mut command = ReconcileActionCommand {
        actor,
        scope: ActionScope {
            company: f.company,
            run: RunId::new(run),
            execution: ExecutionId::new(execution),
        },
        subject: serde_json::from_value(subject).unwrap(),
        marker: ActionRemoteMarkerId::new(marker),
        target: ReconciliationTarget::Remote,
        expected_revision: RunRevision(revision.try_into().unwrap()),
        command_key: IdempotencyKey::parse("recover-fixture-note").unwrap(),
        input: EvidenceInput::UnknownNote {
            note: String::new(),
            claimed: ClaimedDisposition::Unknown,
        },
    };
    let p = f.store.as_ref();
    let persistence = PostgresActionReconciliation::new(p.clone(), CompanyReconciliationResources);
    let ReconciliationPreparation::Snapshot(snapshot) =
        persistence.snapshot(&command).await.unwrap()
    else {
        panic!("live CRM marker has a fresh reconciliation snapshot");
    };
    let operation = snapshot.action.request();
    let registration = EvidenceVerifierRegistration::approve(
        EvidenceVerifierId::parse("fixture.crm-note").unwrap(),
        EvidenceVerifierVersion::parse("v1").unwrap(),
        EvidenceProviderId::parse("fixture.crm").unwrap(),
        &operation.contract,
        &operation.target,
    )
    .unwrap();
    command.input = EvidenceInput::VerifiedReference {
        registration: registration.id().clone(),
        reference: EvidenceRecordReference::parse("fixture-note").unwrap(),
    };
    let verifier = Arc::new(AcceptedCrmNote {
        registration,
        path,
        origin: peer.base.trim_end_matches('/').to_owned(),
        body,
        entry: crate::domain::workflow::ActionRemoteEntryId::new(entry),
        observed_at: snapshot.database_now,
    });
    let cancellation = tokio_util::sync::CancellationToken::new();
    if let Some(app) = delete_via {
        let legacy = Arc::new(HeldLegacyCrmNote {
            verifier: verifier.clone(),
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        let old_service = ActionReconciliationService::new(
            PostgresActionReconciliation::new(p.clone(), CompanyReconciliationResources),
            LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
            p.clone(),
            Some(legacy.clone()),
        );
        let mut pending = command.clone();
        pending.command_key = IdempotencyKey::parse("held-legacy-crm-verifier").unwrap();
        let held = Box::pin(old_service.reconcile(&pending, &cancellation, Duration::from_secs(8)));
        let deletion = async {
            tokio::time::timeout(Duration::from_secs(4), legacy.entered.notified())
                .await
                .unwrap();
            erase_before_reconciling(f, app, meeting, &mut command).await;
            legacy.release.notify_one();
        };
        let (stale, ()) = tokio::join!(held, deletion);
        assert!(
            stale.is_err()
                || !matches!(
                    stale.unwrap().outcome,
                    ReconciliationOutcome::Scheduled { .. }
                )
        );

        let mut unsupported = command.clone();
        unsupported.command_key = IdempotencyKey::parse("erased-legacy-crm-verifier").unwrap();
        if let Ok(result) = old_service
            .reconcile(&unsupported, &cancellation, Duration::from_secs(5))
            .await
        {
            assert!(!matches!(
                result.outcome,
                ReconciliationOutcome::AppliedRecorded { .. }
            ));
            command.expected_revision = result.revision;
        }
        let retained: (i64,i64) = sqlx::query_as(
            "SELECT
             (SELECT count(*) FROM workflow_action_evidence WHERE company_id=$1 AND disposition='applied'),
             (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1)",
        ).bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert_eq!(retained, (0, 0));
    }
    let service = ActionReconciliationService::new(
        persistence,
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        Some(verifier),
    );
    if delete_via.is_some() {
        let mut wrong = command.clone();
        wrong.input = EvidenceInput::VerifiedReference {
            registration: EvidenceVerifierId::parse("fixture.crm-note").unwrap(),
            reference: EvidenceRecordReference::parse("some-other-note").unwrap(),
        };
        assert!(
            service
                .reconcile(&wrong, &cancellation, Duration::from_secs(5))
                .await
                .is_err()
        );
    }
    let result = service
        .reconcile(&command, &cancellation, Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        result.outcome,
        if delete_via.is_some() {
            ReconciliationOutcome::AppliedRecorded { receipt: false }
        } else {
            ReconciliationOutcome::Scheduled { receipt_only: true }
        }
    );
    assert!(
        service
            .reconcile(&command, &cancellation, Duration::from_secs(5))
            .await
            .unwrap()
            .replayed
    );
    if delete_via.is_some() {
        let mut fresh = command.clone();
        fresh.command_key = IdempotencyKey::parse("recover-same-erased-note").unwrap();
        fresh.expected_revision = result.revision;
        let duplicate = service
            .reconcile(&fresh, &cancellation, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            duplicate.outcome,
            ReconciliationOutcome::AppliedRecorded { receipt: false }
        );
        assert!(duplicate.evidence.is_none());
    }
}

pub(super) async fn reconcile_mail(
    f: &Fixture,
    mail: AcceptedMail,
    actor: WorkflowActor,
    deletion: Option<(&MeetingHttp, ScopedMeeting)>,
) {
    let (run, execution, marker, subject, revision, delivery): (Uuid, Uuid, Uuid, serde_json::Value, i64, Uuid) =
        sqlx::query_as(
            "SELECT dispatch.run_id,dispatch.execution_id,dispatch.id,
               jsonb_build_object('invocation',dispatch.invocation_id,'argument_digest',dispatch.argument_digest),
               run.revision,target.delivery_id
             FROM workflow_action_dispatches AS dispatch
             JOIN workflow_message_destinations AS target
               ON (target.company_id,target.invocation_id)=(dispatch.company_id,dispatch.invocation_id)
             JOIN workflow_runs AS run ON (run.company_id,run.id)=(dispatch.company_id,dispatch.run_id)
             JOIN message_deliveries AS delivery ON (delivery.company_id,delivery.id)=(target.company_id,target.delivery_id)
             WHERE dispatch.company_id=$1 AND dispatch.effect_kind='message'
               AND target.ordinal=0 AND delivery.status='outcome_unknown'",
        )
        .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
    let mut command = ReconcileActionCommand {
        actor,
        scope: ActionScope {
            company: f.company,
            run: RunId::new(run),
            execution: ExecutionId::new(execution),
        },
        subject: serde_json::from_value(subject).unwrap(),
        marker: ActionRemoteMarkerId::new(marker),
        target: ReconciliationTarget::MessageDelivery {
            ordinal: 0,
            delivery,
        },
        expected_revision: RunRevision(revision.try_into().unwrap()),
        command_key: IdempotencyKey::parse("recover-fixture-mail").unwrap(),
        input: EvidenceInput::UnknownNote {
            note: String::new(),
            claimed: ClaimedDisposition::Unknown,
        },
    };
    let p = f.store.as_ref();
    let persistence = PostgresActionReconciliation::new(p.clone(), CompanyReconciliationResources);
    let ReconciliationPreparation::Snapshot(snapshot) =
        persistence.snapshot(&command).await.unwrap()
    else {
        panic!("live mail marker has a fresh reconciliation snapshot");
    };
    let operation = snapshot.action.request();
    let registration = EvidenceVerifierRegistration::approve(
        EvidenceVerifierId::parse("fixture.mail").unwrap(),
        EvidenceVerifierVersion::parse("v1").unwrap(),
        EvidenceProviderId::parse("email").unwrap(),
        &operation.contract,
        &operation.target,
    )
    .unwrap();
    command.input = EvidenceInput::VerifiedReference {
        registration: registration.id().clone(),
        reference: EvidenceRecordReference::parse("accepted-mail").unwrap(),
    };
    if let Some((app, meeting)) = deletion {
        erase_before_reconciling(f, app, meeting, &mut command).await;
    }
    let service = ActionReconciliationService::new(
        persistence,
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        Some(Arc::new(MailEvidence { registration, mail })),
    );
    let cancellation = tokio_util::sync::CancellationToken::new();
    let result = service
        .reconcile(&command, &cancellation, Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(
        result.outcome,
        ReconciliationOutcome::AppliedRecorded { receipt: false }
    );
    assert!(
        service
            .reconcile(&command, &cancellation, Duration::from_secs(5))
            .await
            .unwrap()
            .replayed
    );
}

async fn erase_before_reconciling(
    f: &Fixture,
    app: &MeetingHttp,
    meeting: ScopedMeeting,
    command: &mut ReconcileActionCommand,
) {
    let path = format!("/{}", meeting.session.as_uuid());
    assert_eq!(
        app.raw(f.owner, "DELETE", &path, None, Body::empty())
            .await
            .status(),
        StatusCode::ACCEPTED
    );
    let erasure = &app.services.runtime.as_ref().unwrap().erasure;
    for _ in 0..5 {
        if f.session_status(meeting).await == "deleted" {
            break;
        }
        erasure.step().await.unwrap();
    }
    assert_eq!(f.session_status(meeting).await, "deleted");
    let revision: i64 =
        sqlx::query_scalar("SELECT revision FROM workflow_runs WHERE (company_id,id)=($1,$2)")
            .bind(f.company.as_uuid())
            .bind(command.scope.run.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    command.expected_revision = RunRevision(revision.try_into().unwrap());
}
