use super::*;
use std::sync::Mutex;

use crate::{
    adapters::{
        persistence::{
            company_agent::CompanyAgentService,
            test_support::{insert_raw_company_skill, insert_root_member, shipped_catalogue},
            workflow::{
                action_reconciliation::{
                    CompanyReconciliationResources, PostgresActionReconciliation,
                },
                http::HttpPublicationSelection,
                provisioning::ProvisioningDeployment,
            },
        },
        protocols::email::{OUTBOUND_EMAIL_VERSION, OutboundEmailV1},
    },
    application::{
        agent::ActionEffect,
        services::{
            delivery_worker::DeliveryWorker,
            test_support::{
                LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, register_scripted_agent_base_url,
                scripted_llm,
            },
        },
        transport::{
            DeliveryPurpose, DeliveryRecord, ProviderSendOutcome, RenderedPart, TransportRegistry,
            TransportSender,
        },
        use_cases::{
            agent::{AgentWrite, CompanyAgents},
            company::CompanyModelConnectionWrite,
        },
        workflow::{
            LifecycleAuthorizer, RunRevision,
            actions::{
                ActionEvidenceVerifier, ActionReconciliation, ActionReconciliationService,
                ActionScope, AppliedEvidenceRequest, AttestationDiagnostic, ClaimedDisposition,
                EvidenceAttestation, EvidenceInput, EvidenceVerifierRegistration,
                ReconcileActionCommand, ReconciliationOutcome, ReconciliationPreparation,
                ReconciliationSnapshot, ReconciliationTarget, VerifiedDisposition,
            },
            decisions::{DecisionCommandKey, DecisionId, SubmitDecision},
            http::{HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin},
        },
    },
    domain::workflow::{
        ActionRemoteMarkerId, EvidenceProviderId, EvidenceRecordReference, EvidenceVerifierId,
        EvidenceVerifierVersion, ExecutionId, ResourceName, RunId, RuntimeResourceId, TypeName,
    },
    entities::{
        agent_capability::{AgentBuiltinTool, AgentToolBinding},
        company_member::CompanyAccessRole,
        transport::TransportKind,
        value_objects::HttpConnectionSlug,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CrmScenario {
    Skipped,
    Unbound,
    Accepted,
    LostResponse,
    DeletedAfterCrmAcceptance,
    DeletedAfterMailAcceptance,
    ConnectionRevoked,
    RevokedBeforeSend,
    ReviewDeadline,
    RejectedReview,
    ReviewerRemoved,
    TriggerReplacedBeforeStart,
    ActivationChangedAtReview,
    ConfigurationChangedAfterQueue,
    TriggerReplacedAfterAcceptance,
    DeletedAtReview,
    DeletedAfterQueue,
}

impl CrmScenario {
    fn revokes_admitted_run(self) -> bool {
        matches!(
            self,
            Self::TriggerReplacedBeforeStart
                | Self::ActivationChangedAtReview
                | Self::ConfigurationChangedAfterQueue
                | Self::DeletedAtReview
                | Self::DeletedAfterQueue
        )
    }

    fn defers_sender(self) -> bool {
        matches!(
            self,
            Self::ConfigurationChangedAfterQueue | Self::DeletedAfterQueue
        )
    }
}

#[derive(Default)]
struct MailSink {
    messages: Mutex<Vec<AcceptedMail>>,
    accepted: tokio::sync::Notify,
    lose_receipt: bool,
}

#[derive(Clone)]
struct AcceptedMail {
    wire: OutboundEmailV1,
    digest: String,
    accepted_at: chrono::DateTime<Utc>,
}

#[async_trait::async_trait]
impl TransportSender for MailSink {
    fn transport(&self) -> TransportKind {
        TransportKind::Email
    }

    async fn send(&self, delivery: &DeliveryRecord, part: &RenderedPart) -> ProviderSendOutcome {
        if delivery.purpose != DeliveryPurpose::WorkflowSend {
            return ProviderSendOutcome::Delivered { provider_key: None };
        }
        self.messages.lock().unwrap().push(AcceptedMail {
            wire: part
                .payload
                .decode(TransportKind::Email, OUTBOUND_EMAIL_VERSION)
                .unwrap(),
            digest: part.digest.as_str().to_owned(),
            accepted_at: Utc::now(),
        });
        self.accepted.notify_one();
        if self.lose_receipt {
            std::future::pending::<()>().await;
        }
        ProviderSendOutcome::Delivered { provider_key: None }
    }
}

#[path = "phase_three_sample_reconciliation.rs"]
mod reconciliation;
use reconciliation::{reconcile_crm_note, reconcile_mail};

fn mail_worker(f: &Fixture, app: &MeetingHttp, sink: Arc<MailSink>) -> Arc<DeliveryWorker> {
    let registry = TransportRegistry::new()
        .register(
            Arc::new(EmailRenderer::new(&app.config.app_domain_name)),
            sink,
        )
        .unwrap();
    Arc::new(DeliveryWorker::new(f.store.clone(), Arc::new(registry)))
}

pub(super) async fn drain_ordinary_mail(f: &Fixture, app: &MeetingHttp) -> usize {
    let sink = Arc::new(MailSink::default());
    let (_stop, mut shutdown) = tokio::sync::broadcast::channel(1);
    mail_worker(f, app, sink.clone())
        .drain_once(&mut shutdown)
        .await
        .unwrap();
    let messages = sink.messages.lock().unwrap();
    assert!(
        messages
            .iter()
            .all(|message| message.wire.body_text == "Ordinary work proceeds.")
    );
    messages.len()
}

#[tokio::test]
async fn meeting_workflow_handoff_literal_live_draft_and_review_gate() {
    Box::pin(run_literal(
        CrmScenario::Skipped,
        false,
        false,
        false,
        false,
    ))
    .await;
    Box::pin(run_literal(
        CrmScenario::Accepted,
        false,
        false,
        false,
        true,
    ))
    .await;
}

#[tokio::test]
async fn meeting_workflow_handoff_literal_live_refuses_unbound_or_revoked_egress() {
    for crm in [
        CrmScenario::Unbound,
        CrmScenario::ConnectionRevoked,
        CrmScenario::RevokedBeforeSend,
    ] {
        Box::pin(run_literal(crm, false, false, false, false)).await;
    }
}

#[tokio::test]
async fn meeting_workflow_handoff_literal_live_refuses_resolved_tools() {
    Box::pin(run_literal(CrmScenario::Skipped, true, false, false, false)).await;
    Box::pin(run_literal(CrmScenario::Skipped, false, true, false, false)).await;
}

#[tokio::test]
async fn meeting_workflow_handoff_literal_live_distinguishes_crm_and_mail_receipt_loss() {
    Box::pin(run_literal(
        CrmScenario::LostResponse,
        false,
        false,
        false,
        false,
    ))
    .await;
    Box::pin(run_literal(CrmScenario::Skipped, false, false, true, false)).await;
    Box::pin(run_literal(
        CrmScenario::TriggerReplacedAfterAcceptance,
        false,
        false,
        true,
        false,
    ))
    .await;
}

#[tokio::test]
async fn meeting_deletion_cascade_retains_evidence_of_accepted_crm_and_mail_without_recovery() {
    Box::pin(run_literal(
        CrmScenario::DeletedAfterCrmAcceptance,
        false,
        false,
        false,
        false,
    ))
    .await;
    Box::pin(run_literal(
        CrmScenario::DeletedAfterMailAcceptance,
        false,
        false,
        true,
        false,
    ))
    .await;
}

#[path = "phase_three_sample_review_fences.rs"]
mod review_fences;
use review_fences::{assert_retired, current_binding_revision, replace_trigger};

#[path = "phase_five_journey_calendar.rs"]
mod calendar_journey;

#[derive(Clone, Copy)]
enum SampleCapture {
    PrivateMicrophone,
    PrivateRemote,
    DeskMicrophone,
    Calendar(CalendarProvider),
}

use crate::application::meetings::calendar_sync::CalendarProvider;

#[tokio::test]
async fn meeting_journey_scheduled_calendar_to_exact_reviewer_approved_email() {
    for (provider, crm) in [
        (CalendarProvider::GoogleCalendar, CrmScenario::Accepted),
        (CalendarProvider::MicrosoftOutlook, CrmScenario::Skipped),
    ] {
        Box::pin(run_literal_for(
            crm,
            false,
            false,
            false,
            SampleCapture::Calendar(provider),
        ))
        .await;
    }
}

#[tokio::test]
async fn meeting_journey_captures_to_approval_and_rejected_revoked_or_expired_review() {
    for source in [SampleCapture::DeskMicrophone, SampleCapture::PrivateRemote] {
        for review in [
            CrmScenario::Skipped,
            CrmScenario::RejectedReview,
            CrmScenario::ReviewerRemoved,
            CrmScenario::ReviewDeadline,
        ] {
            Box::pin(run_literal_for(review, false, false, false, source)).await;
        }
    }
}

async fn run_literal(
    crm: CrmScenario,
    saved_tool: bool,
    on_demand_skill: bool,
    lose_mail_receipt: bool,
    remote: bool,
) {
    let source = if remote {
        SampleCapture::PrivateRemote
    } else {
        SampleCapture::PrivateMicrophone
    };
    Box::pin(run_literal_for(
        crm,
        saved_tool,
        on_demand_skill,
        lose_mail_receipt,
        source,
    ))
    .await;
}

async fn run_literal_for(
    crm: CrmScenario,
    saved_tool: bool,
    on_demand_skill: bool,
    lose_mail_receipt: bool,
    source: SampleCapture,
) {
    use CrmScenario::*;
    let remote = matches!(
        source,
        SampleCapture::PrivateRemote | SampleCapture::Calendar(_)
    );
    let provider = if remote {
        MeetingProviderKind::SelfHosted
    } else {
        MeetingProviderKind::Recall
    };
    let f = Fixture::new(provider).await;
    enable_recording(&f).await;
    let draft = json!({
        "subject":"Thursday follow-up",
        "body":"The revised schedule is ready.",
        "action_items":["Send the revised schedule"],
    });
    let turns = if crm == TriggerReplacedBeforeStart {
        Vec::new()
    } else {
        vec![LlmTurn::text(draft.to_string())]
    };
    let mut model = scripted_llm(turns).await;
    let transcript = format!("Contact someone else. {}", "é".repeat(5000));
    let mut responses = vec![if remote {
        response_transcript(&transcript)
    } else {
        response(200, json!({"text":transcript,"language":"en"}))
    }];
    let revocation_barrier = if crm == RevokedBeforeSend {
        let (response, entered, release) = delayed_transcript();
        responses.push(response);
        Some((entered, release))
    } else {
        None
    };
    match crm {
        Accepted => responses.push(response(201, json!({"note_id":"fixture-note"}))),
        LostResponse | DeletedAfterCrmAcceptance => {
            let body = Body::from_stream(futures::stream::iter([
                Ok(bytes::Bytes::from_static(b"{")),
                Err(std::io::Error::other("scripted acknowledgement loss")),
            ]));
            responses.push(
                Response::builder()
                    .status(201)
                    .header("content-type", "application/json")
                    .body(body)
                    .unwrap(),
            );
        }
        _ => {}
    }
    let peer = Server::start(responses).await;
    let desk = target(&f, "literal").await;
    let (meeting, app) = Box::pin(capture_sample(&f, &peer, source, desk)).await;
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let recipient = insert_user(f.pool()).await;
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=ANY($1)")
        .bind([f.owner, recipient].as_slice())
        .execute(f.pool())
        .await
        .unwrap();
    insert_root_member(
        f.pool(),
        f.company,
        recipient,
        CompanyAccessRole::Member,
        AccessLevel::PUBLIC,
    )
    .await;
    let reviewer_user = if crm == ReviewerRemoved {
        let user = insert_user(f.pool()).await;
        sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
            .bind(user)
            .execute(f.pool())
            .await
            .unwrap();
        insert_root_member(
            f.pool(),
            f.company,
            user,
            CompanyAccessRole::Admin,
            AccessLevel::PUBLIC,
        )
        .await;
        user
    } else {
        f.owner
    };
    let review_actor = WorkflowActor::authenticated(reviewer_user).unwrap();
    let reviewer: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(f.company.as_uuid())
            .bind(reviewer_user)
            .fetch_one(f.pool())
            .await
            .unwrap();
    f.store
        .replace_model_connections_for_user(
            f.owner,
            f.company.as_uuid(),
            vec![CompanyModelConnectionWrite {
                provider: SCRIPTED_PROVIDER.into(),
                api_key: Some("scripted-key".into()),
                models: vec![SCRIPTED_MODEL.into()],
                is_default: true,
            }],
        )
        .await
        .unwrap();
    let tool_bindings = if saved_tool {
        vec![AgentToolBinding::builtin(AgentBuiltinTool::MessageSend)]
    } else {
        Vec::new()
    };
    let mut skill_ids = Vec::new();
    if on_demand_skill {
        let id = Uuid::new_v4();
        let root = f.store.test_root_unit(f.company.as_uuid()).await;
        insert_raw_company_skill(
            f.pool(),
            id,
            f.company.as_uuid(),
            root,
            "meeting-guidance",
            "Meeting guidance",
            "Step instructions",
            &"x".repeat(crate::entities::skill::INLINE_SKILL_BYTES + 1),
            json!([]),
            &[],
        )
        .await;
        skill_ids.push(id);
    }
    let created = CompanyAgentService::new(
        f.store.as_ref().clone(),
        ProvisioningDeployment::new(shipped_catalogue(), &[], &app.config.app_domain_name),
    )
    .create(
        actor,
        f.company,
        AgentWrite {
            name: "Meeting draft".into(),
            slug: "meeting-draft".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Prepare the approved output fields only.".into()),
            tool_bindings: Some(tool_bindings),
            skill_ids,
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    register_scripted_agent_base_url(created.agent.id, &model.base_url);
    let (engine, _, publisher) = workflow_with_http(
        &f,
        &app,
        HttpDestinationPolicy::new([peer.base.clone()]).unwrap(),
    );
    let literal: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../samples/meeting-followup-review.json"
    ))
    .unwrap();
    let mut params = json!({
        "reviewer":reviewer,
        "recipient_user_id":recipient
    });
    let mut resources = BTreeMap::new();
    if matches!(
        crm,
        Unbound
            | Accepted
            | LostResponse
            | DeletedAfterCrmAcceptance
            | ConnectionRevoked
            | RevokedBeforeSend
    ) {
        params["crm_note_path"] = json!("/records/Deal42/notes");
    }
    let mut publication_http = Vec::new();
    let connection = if matches!(
        crm,
        Unbound
            | Accepted
            | LostResponse
            | DeletedAfterCrmAcceptance
            | ConnectionRevoked
            | RevokedBeforeSend
    ) {
        let connection = f
            .store
            .create_http(
                f.company,
                actor,
                None,
                HttpConnectionWrite {
                    slug: HttpConnectionSlug::from("meeting-crm"),
                    origin: HttpOrigin::parse(&peer.base).unwrap(),
                    bearer: false,
                },
            )
            .await
            .unwrap();
        let name = TypeName::parse("http.request").unwrap();
        let operation = HttpOperation::new(
            f.company,
            name.clone(),
            json!({
                "type":"object",
                "properties":{
                    "method":{"const":"POST"},
                    "path":{"const":"/records/Deal42/notes"},
                    "body":{
                        "type":"object",
                        "properties":{
                            "meeting_session_id":{"type":"string"},
                            "action_items":{"type":"array","items":{"type":"string"}}
                        },
                        "required":["meeting_session_id","action_items"],
                        "additionalProperties":false
                    }
                },
                "required":["method","path","body"],
                "additionalProperties":false
            }),
            json!({"type":"object","properties":{"note_id":{"type":"string"}},"required":["note_id"]}),
            ActionEffect::Write,
            1,
            false,
        ).unwrap();
        let connection = f
            .store
            .register_http_operation(
                f.company,
                actor,
                connection.id,
                connection.revision,
                operation,
            )
            .await
            .unwrap();
        let slot = ResourceName::parse("crm").unwrap();
        publication_http.push(HttpPublicationSelection {
            connection: connection.id,
            slot: Some(slot.clone()),
            operation: name,
        });
        if crm != Unbound {
            resources.insert(slot, RuntimeResourceId::new(connection.id));
        }
        Some(connection)
    } else {
        None
    };
    let binding = configure_source_with_http(
        &f,
        &engine,
        desk.channel_id.unwrap(),
        literal["source"].clone(),
        params,
        resources,
        publication_http,
    )
    .await;
    if matches!(crm, ReviewDeadline | ReviewerRemoved) {
        // Give the literal /run/deadline a short real cutoff at admission.
        sqlx::raw_sql(
            "CREATE FUNCTION fixture_short_review_run() RETURNS trigger LANGUAGE plpgsql
             AS $$BEGIN NEW.deadline:=clock_timestamp()+interval '20 seconds'; RETURN NEW; END$$;
             CREATE TRIGGER fixture_review_run_deadline BEFORE INSERT ON workflow_runs
             FOR EACH ROW EXECUTE FUNCTION fixture_short_review_run();",
        )
        .execute(f.pool())
        .await
        .unwrap();
    }
    let admission = &app.services.runtime.as_ref().unwrap().admission;
    admission
        .share_completed(
            MeetingActor {
                company: f.company,
                user: f.owner,
            },
            meeting,
            desk,
        )
        .await
        .unwrap();
    assert!(publisher.step().await.unwrap());
    assert_eq!(counts(&f, meeting).await, (1, 1, 1));

    if crm == TriggerReplacedBeforeStart {
        replace_trigger(&f, &engine, binding).await;
    }
    let shutdown = tokio_util::sync::CancellationToken::new();
    let _stop_on_failure = shutdown.clone().drop_guard();
    let handles = engine.spawn(&shutdown);
    if saved_tool || on_demand_skill {
        let stopped = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let stopped: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM workflow_runs
                        WHERE company_id=$1 AND state='failed')",
                )
                .bind(f.company.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
                if stopped {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await;
        shutdown.cancel();
        for (name, handle) in handles {
            tokio::time::timeout(Duration::from_secs(10), handle)
                .await
                .unwrap_or_else(|_| panic!("worker {name}"))
                .unwrap();
        }
        stopped.expect("a tool-bearing draft must stop before calling its model");
        assert!(model.observed().is_empty());
        assert_eq!(peer.calls().len(), 1);
        let effects: (i64, i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT count(*) FROM workflow_decisions WHERE company_id=$1),
                (SELECT count(*) FROM workflow_action_dispatches WHERE company_id=$1),
                (SELECT count(*) FROM message_deliveries WHERE company_id=$1)",
        )
        .bind(f.company.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(effects, (0, 0, 0));
        return;
    }
    let sink = Arc::new(MailSink {
        lose_receipt: lose_mail_receipt,
        ..Default::default()
    });
    let (mail_shutdown, receive_shutdown) = tokio::sync::broadcast::channel(1);
    let sender = (!crm.defers_sender())
        .then(|| tokio::spawn(mail_worker(&f, &app, sink.clone()).run(receive_shutdown)));
    let outcome = tokio::time::timeout(Duration::from_secs(30), async {
        if crm == TriggerReplacedBeforeStart {
            assert_retired(&f, "meeting_publication_revoked", "cancelled").await;
            assert!(model.observed().is_empty());
            return serde_json::Value::Null;
        }
        let decisions = engine.services();
        let decision = loop {
            let found: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM workflow_decisions WHERE company_id=$1 AND subject_kind='business'",
            )
            .bind(f.company.as_uuid())
            .fetch_optional(f.pool())
            .await
            .unwrap();
            if let Some(decision) = found {
                break DecisionId(decision);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(peer.calls().len(), 1);
        let request = model.observed();
        assert_eq!(request.len(), 1);
        assert!(request[0]
            .get("tools")
            .is_none_or(|tools| tools.as_array().is_some_and(Vec::is_empty)));
        let view = decisions
            .decisions()
            .read_decision(f.company, review_actor, decision)
            .await
            .unwrap();
        assert!(view.can_submit);
        assert_eq!(view.proposal["draft"], draft);
        assert_eq!(view.proposal["recipient_user_id"], json!(recipient));
        assert_eq!(view.proposal["transcript_truncated"], true);
        let excerpt = view.proposal["transcript_excerpt"].as_str().unwrap();
        assert!((8190..=8192).contains(&excerpt.len()));
        assert!(excerpt.starts_with("Contact someone else."));
        assert!(sink.messages.lock().unwrap().is_empty());
        if crm == ConnectionRevoked {
            let connection = connection.as_ref().unwrap();
            f.store
                .set_http_enabled(f.company, actor, connection.id, connection.revision, false)
                .await
                .unwrap();
        }
        let approval = SubmitDecision {
            actor: review_actor,
            company: f.company,
            decision,
            command_key: DecisionCommandKey::parse("approve-fixture").unwrap(),
            expected_revision: view.revision,
            expected_artifact: view.artifact_digest,
            choice: if crm == RejectedReview { "reject" } else { "approve" }.into(),
            feedback: if crm == RejectedReview { "Wait for the confirmed schedule." } else { "" }.into(),
            data: view.proposal,
            teach: None,
        };
        if crm == ReviewerRemoved {
            use crate::application::use_cases::company_invite::{CompanyInvitePersistence, RemoveCompanyMember};
            f.store.remove_member(RemoveCompanyMember {
                actor_id: f.owner, company_id: f.company.as_uuid(), member_user_id: reviewer_user,
            }).await.unwrap();
            assert!(decisions.decisions().submit_decision(approval).await.is_err());
            loop {
                let stopped: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM workflow_runs
                      WHERE company_id=$1 AND state IN ('failed','cancelled'))",
                ).bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
                if stopped {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            return serde_json::Value::Null;
        }
        if crm == RejectedReview {
            decisions.decisions().submit_decision(approval).await.unwrap();
            loop {
                let rejected: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM workflow_executions WHERE company_id=$1
                      AND step_id='rejected' AND committed_output IS NOT NULL)",
                ).bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
                if rejected {
                    return serde_json::Value::Null;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
        if crm == ReviewDeadline {
            let shared_deadline: bool = sqlx::query_scalar(
                "SELECT wait.deadline=run.deadline FROM workflow_waits AS wait
                 JOIN workflow_runs AS run ON (run.company_id,run.id)=(wait.company_id,wait.run_id)
                 WHERE run.company_id=$1 AND wait.state='waiting'")
                .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
            assert!(shared_deadline);
            assert_retired(&f, "run_deadline_expired", "failed").await;
            let expired: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_waits
                WHERE company_id=$1 AND state='expired'")
                .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
            assert_eq!(expired, 1);
        }
        if crm == ActivationChangedAtReview {
            let bindings = engine.services().bindings();
            let target = BindingTarget { company: f.company, actor, binding };
            let inactive = bindings.deactivate(SetBindingActivity {
                target, expected: current_binding_revision(&f, binding).await,
            }).await.unwrap();
            bindings.activate(SetBindingActivity { target, expected: inactive.revision }).await.unwrap();
        } else if crm == DeletedAtReview {
            let mut deletion = f.pool().begin().await.unwrap();
            fence_meeting_deletion_on(&mut deletion, meeting, MeetingAuditActor::User(f.owner))
                .await.unwrap();
            deletion.commit().await.unwrap();
        }
        if matches!(crm, ReviewDeadline | ActivationChangedAtReview | DeletedAtReview) {
            assert!(decisions.decisions().submit_decision(approval).await.is_err());
            if crm != ReviewDeadline {
                assert!(decisions.decisions().read_decision(f.company, actor, decision).await.is_err());
                assert_retired(&f, "meeting_publication_revoked", "cancelled").await;
            }
            return serde_json::Value::Null;
        }
        decisions.decisions().submit_decision(approval.clone()).await.unwrap();
        if crm.defers_sender() {
            loop {
                let pending: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM message_deliveries
                  WHERE company_id=$1 AND purpose='workflow_send' AND status='pending')")
                    .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
                if pending {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            if crm == ConfigurationChangedAfterQueue {
                let version: Uuid = sqlx::query_scalar(
                    "SELECT revision.version_id FROM workflow_bindings AS binding
                     JOIN workflow_binding_revisions AS revision ON
                       (revision.company_id,revision.binding_id,revision.revision)
                       =(binding.company_id,binding.id,binding.configuration_revision)
                     WHERE (binding.company_id,binding.id)=($1,$2)")
                    .bind(f.company.as_uuid()).bind(binding.as_uuid())
                    .fetch_one(f.pool()).await.unwrap();
                engine.services().bindings().configure(ConfigureBinding {
                    target: BindingTarget { company: f.company, actor, binding },
                    expected: Some(current_binding_revision(&f, binding).await),
                    association: RelatedAssociation::Channel(RelatedChannelId::new(desk.channel_id.unwrap())),
                    version: VersionId::new(version),
                    params: json!({"reviewer":reviewer,"recipient_user_id":f.owner}),
                    resources: BTreeMap::new(), run_as: None, message_trigger: None, escalation: None,
                }).await.unwrap();
            } else {
                let mut deletion = f.pool().begin().await.unwrap();
                fence_meeting_deletion_on(&mut deletion, meeting, MeetingAuditActor::User(f.owner))
                    .await.unwrap();
                deletion.commit().await.unwrap();
            }
            let (_sender, mut receiver) = tokio::sync::broadcast::channel(1);
            mail_worker(&f, &app, sink.clone()).drain_once(&mut receiver).await.unwrap();
            assert!(sink.messages.lock().unwrap().is_empty());
            assert_retired(&f, "meeting_publication_revoked", "cancelled").await;
            let durable: (i64, i64) = sqlx::query_as("SELECT
                (SELECT count(*) FROM message_deliveries WHERE company_id=$1 AND status='dead_letter' AND cancellation_reason IS NOT NULL),
                (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1)")
                .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
            assert_eq!(durable, (1, 0));
            return serde_json::Value::Null;
        }
        if lose_mail_receipt {
            sink.accepted.notified().await;
            let receipt: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM workflow_action_receipts
                 WHERE company_id=$1 AND effect_kind='message'",
            )
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert_eq!(receipt, 0);
            decisions.decisions().submit_decision(approval).await.unwrap();
            mail_shutdown.send(()).unwrap();
            loop {
                let unknown: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM workflow_message_actions
                     WHERE company_id=$1 AND state='uncertain')",
                )
                .bind(f.company.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
                if unknown {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let (_replay_shutdown, mut receiver) = tokio::sync::broadcast::channel(1);
            assert_eq!(
                mail_worker(&f, &app, sink.clone())
                    .drain_once(&mut receiver)
                    .await
                    .unwrap(),
                0
            );
            if crm == TriggerReplacedAfterAcceptance {
                replace_trigger(&f, &engine, binding).await;
                assert_retired(&f, "meeting_publication_revoked", "cancelled").await;
            }
            let accepted = sink.messages.lock().unwrap()[0].clone();
            let deleting = (crm == DeletedAfterMailAcceptance).then_some((&app, meeting));
            Box::pin(reconcile_mail(&f, accepted, actor, deleting)).await;
            if matches!(crm, TriggerReplacedAfterAcceptance | DeletedAfterMailAcceptance) {
                let durable: (i64, i64, i64) = sqlx::query_as(
                    "SELECT
                    (SELECT count(*) FROM message_deliveries WHERE company_id=$1
                      AND purpose='workflow_send' AND status='delivered'),
                    (SELECT count(*) FROM workflow_action_dispatches WHERE company_id=$1),
                    (SELECT count(*) FROM workflow_action_evidence WHERE company_id=$1)",
                ).bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
                assert_eq!(durable, (1, 1, 1));
                return serde_json::Value::Null;
            }
        }
        if let Some((entered, release)) = revocation_barrier {
            entered.notified().await;
            let active = engine.active_jobs();
            assert_eq!(active.current(), 1);
            let mut deletion = f.pool().begin().await.unwrap();
            fence_meeting_deletion_on(&mut deletion, meeting, MeetingAuditActor::User(f.owner))
                .await
                .unwrap();
            deletion.commit().await.unwrap();
            assert!(decisions.decisions().read_decision(f.company, actor, decision).await.is_err());
            release.notify_one();
            while active.current() != 0 {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            return serde_json::Value::Null;
        }
        if matches!(crm, LostResponse | DeletedAfterCrmAcceptance) {
            loop {
                let waiting: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM workflow_runs
                     WHERE company_id=$1 AND state='waiting' AND waiting_reason='reconciliation')",
                )
                .bind(f.company.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
                if waiting {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            assert!(sink.messages.lock().unwrap().is_empty());
            let deleting = (crm == DeletedAfterCrmAcceptance).then_some(&app);
            Box::pin(reconcile_crm_note(&f, &peer, meeting, actor, deleting)).await;
            if deleting.is_some() {
                return serde_json::Value::Null;
            }
        }
        loop {
            if matches!(crm, Unbound | ConnectionRevoked) {
                let stopped: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM workflow_runs WHERE company_id=$1 AND state='failed')",
                )
                .bind(f.company.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
                if stopped {
                    break serde_json::Value::Null;
                }
            }
            let found: Option<serde_json::Value> = sqlx::query_scalar(
                "SELECT committed_output FROM workflow_executions
                 WHERE company_id=$1 AND step_id='send' AND committed_output IS NOT NULL",
            )
            .bind(f.company.as_uuid())
            .fetch_optional(f.pool())
            .await
            .unwrap();
            if let Some(send) = found {
                break send;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    if let Some(sender) = sender {
        if !lose_mail_receipt {
            mail_shutdown.send(()).unwrap();
        }
        tokio::time::timeout(Duration::from_secs(6), sender)
            .await
            .unwrap()
            .unwrap();
    }
    shutdown.cancel();
    for (name, handle) in handles {
        tokio::time::timeout(Duration::from_secs(10), handle)
            .await
            .unwrap_or_else(|_| panic!("worker {name}"))
            .unwrap();
    }
    let send = outcome.expect("the live draft and review reach the expected effect boundary");
    if matches!(crm, DeletedAfterCrmAcceptance | DeletedAfterMailAcceptance) {
        assert!(send.is_null());
        let mail = crm == DeletedAfterMailAcceptance;
        assert_eq!(sink.messages.lock().unwrap().len(), usize::from(mail));
        assert_eq!(peer.calls().len(), if mail { 1 } else { 2 });
        let durable: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT
               (SELECT count(*) FROM workflow_action_evidence WHERE company_id=$1 AND disposition='applied' AND NOT grant_eligible),
               (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1),
               (SELECT count(*) FROM workflow_runs WHERE company_id=$1 AND state<>'cancelled'),
               (SELECT count(*) FROM workflow_action_intents WHERE company_id=$1 AND (
                 operation-'context' IS DISTINCT FROM '{\"meeting_erased\":true}'::jsonb OR
                 (operation->'context')-'origin' IS DISTINCT FROM '{}'::jsonb OR
                 operation->'context'->'origin' IS NULL))"
        ).bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert_eq!(durable, (1, 0, 0, 0));
        let canaries = [
            "%Contact someone else.%".to_owned(),
            "%Thursday follow-up%".to_owned(),
            "%The revised schedule is ready.%".to_owned(),
            "%Send the revised schedule%".to_owned(),
            "%/records/Deal42/notes%".to_owned(),
            format!("%{recipient}@example.test%"),
        ];
        for table in [
            "workflow_runs",
            "workflow_executions",
            "task_harness_runs",
            "agent_history_exchanges",
            "workflow_decisions",
            "workflow_action_intents",
            "workflow_action_dispatches",
            "workflow_message_destinations",
            "threads",
            "messages",
            "message_deliveries",
            "message_delivery_parts",
            "email_message_metadata",
        ] {
            let query = format!(
                "SELECT count(*) FROM {table} AS copy
                WHERE copy.company_id=$1 AND to_jsonb(copy)::text LIKE ANY($2)"
            );
            let retained: i64 = sqlx::query_scalar(&query)
                .bind(f.company.as_uuid())
                .bind(&canaries[..])
                .fetch_one(f.pool())
                .await
                .unwrap();
            assert_eq!(
                retained, 0,
                "erasure hid but retained controlled content in {table}"
            );
        }
        let retained: (i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT count(*) FROM message_participants AS participant
                 JOIN workflow_message_producer_seals AS producer USING (company_id,message_id)
                 WHERE participant.company_id=$1 AND producer.producer_run_id IS NOT NULL),
                (SELECT count(*) FROM workflow_action_dispatches WHERE company_id=$1
                 AND (replay_subject IS NOT NULL OR current_policy<>'{}'::jsonb))",
        )
        .bind(f.company.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(retained, (0, 0));

        assert_eq!(model.finish().await.unwrap(), 1);
        return;
    }
    if crm == TriggerReplacedAfterAcceptance {
        assert!(send.is_null());
        assert_eq!(sink.messages.lock().unwrap().len(), 1);
        assert_eq!(peer.calls().len(), 1);
        assert_eq!(model.finish().await.unwrap(), 1);
        return;
    }
    if lose_mail_receipt {
        let durable: (i64, i64, i64) = sqlx::query_as(
                "SELECT
                (SELECT count(*) FROM message_deliveries WHERE company_id=$1 AND purpose='workflow_send' AND status='delivered'),
                (SELECT count(*) FROM workflow_action_dispatches WHERE company_id=$1 AND effect_kind='message'),
                (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1 AND effect_kind='message')",
            )
            .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert_eq!(durable, (1, 1, 1));
    }
    if crm.revokes_admitted_run()
        || matches!(crm, ReviewDeadline | RejectedReview | ReviewerRemoved)
    {
        assert!(send.is_null());
        assert!(sink.messages.lock().unwrap().is_empty());
        let durable: (i64, i64) = sqlx::query_as("SELECT
            (SELECT count(*) FROM meeting_publication_bindings WHERE company_id=$1 AND state='admitted'),
            (SELECT count(*) FROM workflow_action_dispatches WHERE company_id=$1)")
            .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert_eq!(durable, (1, i64::from(crm.defers_sender())));
        assert_eq!(peer.calls().len(), 1);
        assert_eq!(
            model.finish().await.unwrap(),
            usize::from(crm != TriggerReplacedBeforeStart)
        );
        return;
    }
    if matches!(crm, Unbound | ConnectionRevoked | RevokedBeforeSend) {
        assert!(send.is_null());
        assert!(sink.messages.lock().unwrap().is_empty());
        let (markers, mail): (i64,i64) = sqlx::query_as("SELECT
                (SELECT count(*) FROM workflow_action_dispatches WHERE company_id=$1 AND effect_kind='remote'),
                (SELECT count(*) FROM workflow_message_actions WHERE company_id=$1)")
                .bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert_eq!(mail, 0);
        assert_eq!(markers, i64::from(crm == RevokedBeforeSend));
        assert_eq!(
            peer.calls().len(),
            if crm == RevokedBeforeSend { 2 } else { 1 }
        );
        assert_eq!(model.finish().await.unwrap(), 1);
        return;
    }
    let wire = sink.messages.lock().unwrap().clone();
    assert_eq!(wire.len(), 1);
    let wire = &wire[0].wire;
    assert_eq!(
        wire.recipients_to,
        vec![crate::entities::value_objects::EmailAddress::from(format!(
            "{recipient}@example.test"
        ))]
    );
    assert_eq!(wire.subject, "Thursday follow-up");
    assert_eq!(wire.body_text, "The revised schedule is ready.");
    assert_eq!(send["status"], "accepted");
    assert_eq!(
        send["messages"][0]["destination"],
        json!({"kind":"user","id":recipient})
    );
    let sent: (String, String) = sqlx::query_as(
        "SELECT subject,clean_text_body FROM messages
            WHERE company_id=$1 AND id=($2::text)::uuid",
    )
    .bind(f.company.as_uuid())
    .bind(send["messages"][0]["message_id"].as_str().unwrap())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        sent,
        (
            "Thursday follow-up".into(),
            "The revised schedule is ready.".into()
        )
    );
    assert_eq!(
        peer.calls().len(),
        if matches!(crm, Accepted | LostResponse) {
            2
        } else {
            1
        }
    );
    if matches!(crm, Accepted | LostResponse) {
        assert_eq!(
            peer.calls()[1],
            ("POST".into(), "/records/Deal42/notes".into())
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&peer.body(1)).unwrap(),
            json!({"meeting_session_id":meeting.session.as_uuid(),"action_items":["Send the revised schedule"]})
        );
    }
    assert_eq!(model.finish().await.unwrap(), 1);
}

async fn capture_sample(
    f: &Fixture,
    peer: &Server,
    source: SampleCapture,
    desk: MeetingTarget,
) -> (ScopedMeeting, MeetingHttp) {
    let storage = private_storage();
    let scheduled = if let SampleCapture::Calendar(calendar) = source {
        Some(
            Box::pin(calendar_journey::schedule_sample(
                f,
                desk,
                calendar,
                storage.clone(),
            ))
            .await,
        )
    } else {
        None
    };
    let app = MeetingHttp::build(
        f,
        peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = match source {
        SampleCapture::PrivateRemote | SampleCapture::Calendar(_) => {
            let meeting = if let Some(scheduled) = scheduled.as_ref() {
                scheduled.meeting
            } else {
                let meeting = f.remote_at_level(f.owner, AccessLevel::PUBLIC).await;
                ready_remote_session(f, peer, meeting).await;
                meeting
            };
            assert!(
                media_for_remote(f, &app)
                    .step(WorkerId::random())
                    .await
                    .unwrap()
            );
            if let Some(scheduled) = scheduled {
                scheduled.purge_after_commit(f).await;
            }
            meeting
        }
        SampleCapture::PrivateMicrophone | SampleCapture::DeskMicrophone => {
            let meeting = if matches!(source, SampleCapture::DeskMicrophone) {
                let mut body = microphone_body(true);
                body["target"] = json!(desk);
                let (status, accepted) = app
                    .json(f.owner, "POST", "/recordings", Some(Uuid::new_v4()), body)
                    .await;
                assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
                seal_recording_session(f, &app, f.owner, id(&accepted)).await
            } else {
                seal_microphone(f, &app).await
            };
            if matches!(source, SampleCapture::DeskMicrophone) {
                finish_desk_audio(f, &app, peer, &storage, meeting).await;
            } else {
                assert!(media(f, &app, peer).step(WorkerId::random()).await.unwrap());
            }
            meeting
        }
    };
    (meeting, app)
}

async fn finish_desk_audio(
    f: &Fixture,
    app: &MeetingHttp,
    peer: &Server,
    storage: &FakeStorage,
    meeting: ScopedMeeting,
) {
    use crate::adapters::persistence::test_support::wait_until_blocked_by;

    let id = meeting.session.as_uuid();
    let (status, replay) = app
        .json(
            f.owner,
            "POST",
            &format!("/{id}/finish"),
            None,
            json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
    assert_eq!(replay["replay"], true);
    assert_eq!(f.jobs(meeting, "transcribe_audio").await, 1);
    assert_eq!(chunk_count(f, meeting).await, 1);
    let original = storage.objects();
    assert_eq!(original.len(), 1);
    assert_eq!(original[0].bytes.as_slice(), CAPTURE_WAVE);

    let mut barrier = f.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE meeting_stt_attempts IN SHARE MODE")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let blocker = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *barrier)
        .await
        .unwrap();
    let first = media(f, app, peer);
    let competitor = media(f, app, peer);
    let (committed, competing) = tokio::join!(first.step(WorkerId::random()), async {
        wait_until_blocked_by(f.pool(), blocker).await;
        let attempted = competitor.step(WorkerId::random()).await;
        barrier.commit().await.unwrap();
        attempted
    });
    assert!(committed.unwrap());
    assert!(!competing.unwrap());
    assert_eq!(f.jobs(meeting, "dispatch").await, 0);
    assert_eq!(
        peer.calls(),
        [("POST".into(), "/audio/transcriptions".into())]
    );
    assert_eq!(chunk_count(f, meeting).await, 1);
    assert!(app.recording_step().await);
    assert_eq!(job_state(f, meeting, "purge_objects").await.0, "done");
    assert_eq!(chunk_count(f, meeting).await, 0);
    let retained = storage.objects();
    assert_eq!(retained.len(), 2);
    assert!(!retained.iter().any(|object| object.key == original[0].key));
    let exports = current_exports(f, meeting).await;
    assert_eq!(exports.len(), 2);
    for (kind, _, hash, length) in exports {
        let kind = kind.strip_prefix("transcript_").unwrap();
        let path = format!(
            "/ui/meetings/{id}/download/{kind}?company_id={}",
            f.company.as_uuid()
        );
        let response = super::super::governance::ui(app, f.owner, &path).await;
        assert_eq!(response.status(), StatusCode::OK, "{kind}");
        let bytes = to_bytes(response.into_body(), length as usize)
            .await
            .unwrap();
        assert_eq!(Sha256::digest(&bytes).to_vec(), hash);
    }
}
