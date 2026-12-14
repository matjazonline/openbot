//! End-to-end B2 verification suite for `plan/fix-connections` p01 (AC8–AC11):
//!
//! - AC8: Real workflow final reply to a Slack DM message (`RouteTarget::ReplyChat` +
//!   `ChannelReplyPublisher` + `MessagePlanner::plan_chat` + `ChatDeliveryEngine`) delivers with
//!   `thread_ts` and maps the delivered key into `external_messages`; `InAppOnly` publishes in-app
//!   with zero deliveries; revoking the Slack binding before `begin_part` refuses delivery with
//!   zero outbound HTTP calls.
//! - AC9: Real workflow replies to Microsoft Teams channel (`{channel};messageid={root}`, proving
//!   `validate_on` stays green even when `external_threads` gains rows) and Teams personal chat
//!   (`teams-personal:{conv}:{act}` via explicit `message.reply`, stripping exact prefix even with
//!   colons in `conversation_id`, plus revoked-binding refusal in `message_receipts::run_admission_on`).
//! - AC10: Real workflow reply to WhatsApp inbound message delivers inside 24h customer-care
//!   window, and dead-letters with `window_expired_template_required` and ZERO Meta HTTP calls
//!   when expired with no template.
//! - AC11: Cross-transport mirrors (`plan_binding_mirrors`) post top-level before mirror #1
//!   delivers, and once mirror #1 delivers (`external_messages` mapped) mirror #3 in the same
//!   canonical thread carries `thread_ts` on Slack and `{channel};messageid={root}` on Teams.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{body::Body, http::StatusCode};
use chrono::{Duration as ChronoDuration, Utc};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use uuid::Uuid;

use super::chat_approval_card_tests::{
    MockProviderState, TEST_TEAMS_APP_ID, activation_scope_for_run, all_renderers,
    build_delivery_worker, build_thread_use_cases, chat_http_for, decision_workflow_source,
    drain_message_admissions, install_slack, make_notices, publish_and_bind_message_workflow,
    slack_config_for, slack_signed_headers, start_mock_provider, teams_auth_headers,
    teams_config_for, wa_config_for, wa_signed_headers,
};
use super::*;
use crate::{
    adapters::{
        http::routes::webhooks::{
            guard::WebhookAdmissionGuard,
            slack::{SlackWebhookEndpoint, SlackWebhookVerifier},
            teams::TeamsWebhookVerifier,
            whatsapp::WhatsAppWebhookVerifier,
        },
        monitoring::InMemoryMonitor,
        persistence::{
            PostgresPersistence,
            credentials::CredentialCipher,
            test_support::{create_channel, link_chat_account},
        },
        protocols::{
            slack::{
                SlackApiClient, SlackBindingRequest, SlackInboundDecoder, SlackInstallationService,
                SlackOAuthStateCodec,
            },
            teams::{
                ConnectTeamsInstallationRequest, TeamsBindingRequest, TeamsBotConnectorClient,
                TeamsConsentStateCodec, TeamsInboundDecoder, TeamsInstallationService,
                TeamsJwtVerifier,
            },
            whatsapp::{
                ConnectWhatsAppInstallationRequest, WhatsAppBindingRequest,
                WhatsAppBindingTemplates, WhatsAppCloudClient, WhatsAppInboundDecoder,
                WhatsAppInstallationService,
            },
        },
        workflow_message::MessageRuntime,
    },
    application::{
        ports::{
            channel::ChannelWrite,
            integration::{BindingStatusChange, ChannelBindingPersistence},
        },
        services::inbound_event_worker::{InboundEventWakeups, InboundEventWorker},
        transport::{
            DeliveryComposer, InboundEventDecoderRegistry, chat_kit::CustomerCareWindowStore,
        },
        workflow::{
            batch::{BatchBudget, WorkflowBatch},
            channel_reply::{
                ChannelReplies, ChannelReplyContract, ChannelReplyPublisher, ConfigureChannelReply,
                ConfigureResponder, ReplyPublicationOutcome, ReplyPublicationPage,
                ReplyPublicationWorker, ReplyPublications, ReplyText,
            },
            lease::{
                ClaimedWorkflow, LeasePolicy, WorkflowHandlerOutcome, WorkflowLeases,
                WorkflowWorkerId,
            },
            message::MessagePlanner,
            polling::{PollWork, WorkflowPolling, WorkflowStepKind},
            worker::WorkflowHandler,
        },
    },
    domain::workflow::MessageTrigger,
    entities::{
        address::AddressTarget,
        creation::CreationProvenance,
        transport::{
            BindingAccessPolicy, BindingChangeReason, BindingDeliveryPolicy, BindingStatus,
            ExternalConversationKind, ExternalThreadKey,
        },
    },
};

fn final_reply_workflow_source() -> Value {
    let mut source: Value =
        serde_json::from_str(&registry::example("data.map").unwrap().source).unwrap();
    source["input_schema"] = crate::application::workflow::triggers::MessageTriggerInput::schema();
    source["output_schema"] = json!(true);
    source["steps"]["start"]["with"] =
        json!({"value": {"literal": {"ok": true}}, "output_schema": {"literal": true}});
    source
}

fn explicit_reply_workflow_source(body: &str) -> Value {
    let mut source: Value =
        serde_json::from_str(&registry::example("message.reply").unwrap().source).unwrap();
    source["input_schema"] = crate::application::workflow::triggers::MessageTriggerInput::schema();
    source["steps"]["start"]["with"]["source_message"] = json!({"ref": "/input/source_message"});
    source["steps"]["start"]["with"]["content"] =
        json!({"literal": {"subject": "Re: personal chat", "body": body}});
    source
}

async fn bind_channel_final_reply_workflow(
    fixture: &Fixture,
    channel_id: Uuid,
    reply_body: &str,
) -> WorkflowBindingId {
    let p = &fixture.persistence;
    let wf_id = WorkflowId::new(Uuid::new_v4());
    let version = fixture
        .publish_workflow(wf_id, final_reply_workflow_source())
        .await;
    let binding_svc = BindingService::new(Preflight, p.clone(), p.clone(), p.clone());
    let binding_id = WorkflowBindingId::new(Uuid::new_v4());
    let target = BindingTarget {
        company: fixture.target.company,
        actor: fixture.target.actor,
        binding: binding_id,
    };
    let configured = binding_svc
        .configure(ConfigureBinding {
            escalation: None,
            target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(channel_id)),
            version,
            params: json!({}),
            resources: BTreeMap::new(),
            run_as: None,
            message_trigger: Some(MessageTrigger::Any),
        })
        .await
        .unwrap();
    let active = binding_svc
        .activate(SetBindingActivity {
            target,
            expected: configured.revision,
        })
        .await
        .unwrap();
    p.configure_channel_reply(ConfigureChannelReply {
        company: fixture.target.company,
        target: AddressTarget::Desk(channel_id),
        actor: fixture.target.actor,
        expected: None,
        approval_policy: None,
        responder: Some(ConfigureResponder {
            binding: binding_id,
            expected_binding_revision: active.revision,
            contract: ChannelReplyContract {
                format_version: 1,
                subject: ReplyText::Literal {
                    literal: "Re: status".into(),
                },
                body: ReplyText::Literal {
                    literal: reply_body.into(),
                },
                recipients: None,
            },
        }),
    })
    .await
    .unwrap();
    binding_id
}

async fn advance_and_publish_all_finals(
    p: &Arc<PostgresPersistence>,
    company: CompanyId,
    run_id: Uuid,
) -> Vec<ReplyPublicationOutcome> {
    let scope = activation_scope_for_run(p, company, run_id).await;
    p.advance_pure(scope, BatchBudget::new(4, Duration::from_secs(1)).unwrap())
        .await
        .unwrap();
    let publisher = ChannelReplyPublisher::new(
        p.as_ref().clone(),
        MessagePlanner::new(
            DeliveryComposer::new(all_renderers(), p.clone()),
            p.clone(),
            "agents.test".into(),
        ),
    );
    let claims = p
        .claim_replies(
            ReplyPublicationWorker(Uuid::new_v4()),
            ReplyPublicationPage::try_from(10).unwrap(),
        )
        .await
        .unwrap();
    let mut outcomes = Vec::with_capacity(claims.len());
    for claim in claims {
        outcomes.push(publisher.publish_claim(claim).await.unwrap());
    }
    outcomes
}

async fn claim_next_job(p: &Arc<PostgresPersistence>, lease: LeasePolicy) -> ClaimedWorkflow {
    let page = p.poll_work(None, 20).await.unwrap();
    let candidate = page
        .candidates
        .into_iter()
        .find(|c| c.work == PollWork::Job)
        .expect("expected a runnable workflow job");
    p.claim_io(candidate.scope, WorkflowWorkerId(Uuid::new_v4()), lease)
        .await
        .unwrap()
        .expect("expected to claim workflow job")
}

/// AC8: Slack DM agent reply (`RouteTarget::ReplyChat` + `ChannelReplyPublisher` +
/// `MessagePlanner::plan_chat` + `ChatDeliveryEngine`) delivers with `thread_ts` and maps the
/// delivered key into `external_messages`; `InAppOnly` publishes in-app with zero deliveries;
/// revoking the Slack binding before `begin_part` refuses delivery with zero outbound HTTP calls.
#[tokio::test]
async fn ac8_slack_dm_agent_reply_in_app_only_and_revoked_binding_refusal() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    )
    .with_app_domain("agents.test");
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC8 Slack DM Desk".into(),
            slug: "ac8-slack-dm".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_secret = "ac8-slack-secret";
    let slack_cfg = slack_config_for(&base_url, slack_secret);
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg.clone(),
        slack_api.clone(),
        SlackOAuthStateCodec::new("ac8-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC8", owner_id).await;
    mock.register_slack_dm("D_AC8").await;
    let dm_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC8".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    link_chat_account(
        p.as_ref(),
        company_id,
        owner_id,
        slack_inst.id,
        "U_AC8_USER",
    )
    .await
    .unwrap();

    let wf_binding =
        bind_channel_final_reply_workflow(&fixture, desk.id, "Here is your Slack DM answer.").await;

    let delivery_worker = build_delivery_worker(
        &p,
        slack_api.clone(),
        TeamsBotConnectorClient::new(http.clone(), teams_config_for(&base_url)),
        WhatsAppCloudClient::new(http, wa_config_for(&base_url, "wa")),
        None,
    );
    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let slack_events_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, slack_cfg, p.clone());
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api,
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        wakeups,
    ));
    let now = Utc::now();

    // 1. Delivering Slack DM reply: reaches chat.postMessage with thread_ts + maps external_messages.
    let dm_event_1 = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_AC8",
        "event_id": "Ev_AC8_1",
        "event": {
            "type": "message",
            "channel": "D_AC8",
            "channel_type": "im",
            "user": "U_AC8_USER",
            "text": "What is my invoice status?",
            "ts": "1735100000.000100"
        }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &slack_events_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &dm_event_1,
                    "application/json",
                ),
                Body::from(dm_event_1),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);

    let run_1: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(company_id)
    .bind(wf_binding.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let outcomes_1 = advance_and_publish_all_finals(&p, fixture.target.company, run_1).await;
    assert_eq!(outcomes_1.len(), 1);
    let ReplyPublicationOutcome::Published(receipt_1) = &outcomes_1[0] else {
        panic!("expected published chat reply, got {:?}", outcomes_1[0]);
    };
    assert!(receipt_1.delivery.is_some());

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let posts = mock.slack_posts.lock().await.clone();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0]["channel"], "D_AC8");
    assert_eq!(posts[0]["thread_ts"], "1735100000.000100");
    assert_eq!(posts[0]["text"], "Here is your Slack DM answer.");
    let delivered_ts = posts[0]["_ts"].as_str().unwrap().to_string();

    let mapped_key: String = sqlx::query_scalar(
        "SELECT external_message_key FROM external_messages \
          WHERE company_id = $1 AND binding_id = $2 AND message_id = $3",
    )
    .bind(company_id)
    .bind(dm_binding.id.as_uuid())
    .bind(receipt_1.message.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(mapped_key, delivered_ts);

    // 2. `InAppOnly` mode: publishes canonical message in-app with ZERO deliveries.
    let (source_msg_1, thread_1, author_principal_1): (Uuid, Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT m.id, tm.thread_id, m.author_principal_id \
           FROM messages AS m \
           JOIN thread_messages AS tm ON tm.company_id = m.company_id AND tm.message_id = m.id \
          WHERE m.company_id = $1 AND m.direction = 'inbound' \
          ORDER BY m.created_at DESC LIMIT 1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let msg_2 = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO messages (id, company_id, author_principal_id, authored_identity_id, subject, \
           clean_text_body, direction, role, audience, correlation_id, content_hash) \
         SELECT $2, company_id, author_principal_id, authored_identity_id, subject, \
           'Simulate in-app reply', 'inbound', 'human', 'external_conversation', $2, content_hash \
           FROM messages WHERE company_id = $1 AND id = $3",
    )
    .bind(company_id)
    .bind(msg_2)
    .bind(source_msg_1)
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) \
         VALUES ($1, $2, $3, $4, $5, 'conversation')",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(desk.id)
    .bind(thread_1)
    .bind(msg_2)
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO external_messages (id, company_id, binding_id, external_message_key, message_id) \
         VALUES ($1, $2, $3, '1735100002.000200', $4)",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(dm_binding.id.as_uuid())
    .bind(msg_2)
    .execute(p.pool())
    .await
    .unwrap();
    let intent_2 = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_message_intents (company_id, id, message_id, channel_id, thread_id, \
           role, mentioned, admissible, origin, responder_principal_id, hop_count, trace_targets, \
           delivery_policy, correlation_id) \
         VALUES ($1, $2, $3, $4, $5, 'to', true, true, 'external', $6, 0, '[]', 'in_app_only', $2)",
    )
    .bind(company_id)
    .bind(intent_2)
    .bind(msg_2)
    .bind(desk.id)
    .bind(thread_1)
    .bind(author_principal_1)
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(drain_message_admissions(&p).await, 1);
    let run_2: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND delivery_policy = 'in_app_only' ORDER BY created_at DESC LIMIT 1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let outcomes_2 = advance_and_publish_all_finals(&p, fixture.target.company, run_2).await;
    assert_eq!(outcomes_2.len(), 1);
    let ReplyPublicationOutcome::Published(receipt_2) = &outcomes_2[0] else {
        panic!("expected in-app published reply, got {:?}", outcomes_2[0]);
    };
    assert!(receipt_2.delivery.is_none());
    let audience_2: String =
        sqlx::query_scalar("SELECT audience FROM messages WHERE company_id = $1 AND id = $2")
            .bind(company_id)
            .bind(receipt_2.message.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(audience_2, "internal_only");
    assert_eq!(mock.slack_posts.lock().await.len(), 1);

    // 3. Revoked binding before `begin_part` refuses delivery with ZERO new Slack HTTP calls.
    let dm_event_3 = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_AC8",
        "event_id": "Ev_AC8_3",
        "event": {
            "type": "message",
            "channel": "D_AC8",
            "channel_type": "im",
            "user": "U_AC8_USER",
            "text": "Reply after binding revoked",
            "ts": "1735100003.000300"
        }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &slack_events_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &dm_event_3,
                    "application/json",
                ),
                Body::from(dm_event_3),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);
    let run_3: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND id NOT IN ($2, $3) ORDER BY created_at DESC LIMIT 1",
    )
    .bind(company_id)
    .bind(run_1)
    .bind(run_2)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let outcomes_3 = advance_and_publish_all_finals(&p, fixture.target.company, run_3).await;
    let ReplyPublicationOutcome::Published(receipt_3) = &outcomes_3[0] else {
        panic!("expected published reply 3, got {:?}", outcomes_3[0]);
    };
    let delivery_3 = receipt_3.delivery.expect("delivery created before revoke");

    // Revoke the Slack binding before DeliveryWorker runs `begin_part`.
    p.set_binding_status(BindingStatusChange {
        company_id,
        binding_id: dm_binding.id,
        status: BindingStatus::Disabled,
        reason: Some(BindingChangeReason::ManagerRequest),
        actor: CreationProvenance::user(owner_id),
    })
    .await
    .unwrap();

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let (status_3, error_class_3, cancel_reason_3): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT status, last_error_class, cancellation_reason FROM message_deliveries WHERE id = $1",
        )
        .bind(delivery_3.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(status_3, "dead_letter");
    assert_eq!(error_class_3.as_deref(), Some("superseded"));
    assert_eq!(cancel_reason_3.as_deref(), Some("workflow_revoked"));
    assert_eq!(
        mock.slack_posts.lock().await.len(),
        1,
        "revoked binding must make ZERO outbound HTTP calls"
    );
}

/// AC9: Teams channel reply posts to `{channel};messageid={root}` and `validate_on` stays green
/// even if `external_threads` gains rows; Teams personal-chat explicit `message.reply` strips exact
/// `teams-personal:{conv}:` (even with colons in `conv`) before setting `replyToId`, and refuses
/// at `begin_part` when the binding is revoked.
#[tokio::test]
async fn ac9_teams_channel_and_personal_replies_and_validate_on_stability() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    )
    .with_app_domain("agents.test");
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();

    let channel_desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC9 Teams Channel Desk".into(),
            slug: "ac9-teams-ch".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let dm_desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC9 Teams Personal Desk".into(),
            slug: "ac9-teams-dm".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(http.clone(), teams_cfg.clone());
    let teams_svc = TeamsInstallationService::new(
        teams_cfg.clone(),
        teams_client.clone(),
        TeamsConsentStateCodec::new("ac9-teams-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let tenant_id = "99999999-1111-2222-3333-444444444444";
    let teams_inst = teams_svc
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_TEAMS_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "AC9 Teams".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec!["ChannelMessage.Send".into()],
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let ch_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(channel_desk.id),
            conversation_id: "19:ac9-chan@thread.tacv2".into(),
            team_id: Some("team-ac9".into()),
            service_url: Some(base_url.clone()),
            display_label: "AC9 Channel".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 5,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let personal_conv_id = "a:1personal:chat:9";
    let dm_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(dm_desk.id),
            conversation_id: personal_conv_id.into(),
            team_id: None,
            service_url: Some(base_url.clone()),
            display_label: "AC9 Personal".into(),
            conversation_kind: ExternalConversationKind::DirectMessage,
            observed_member_count: 2,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let user_aad = "12121212-3434-5656-7878-909090909090";
    link_chat_account(p.as_ref(), company_id, owner_id, teams_inst.id, user_aad)
        .await
        .unwrap();

    // Channel desk uses channel-final reply; personal desk uses explicit `message.reply`.
    let ch_wf_binding = bind_channel_final_reply_workflow(
        &fixture,
        channel_desk.id,
        "Teams channel answer in thread.",
    )
    .await;

    let dm_wf_version = fixture
        .publish_with_builtins(
            WorkflowId::new(Uuid::new_v4()),
            explicit_reply_workflow_source("Teams personal reply with stripped activity ID."),
        )
        .await;
    let binding_svc = BindingService::new(
        Preflight,
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
    );
    let dm_wf_binding = WorkflowBindingId::new(Uuid::new_v4());
    let dm_wf_target = BindingTarget {
        company: fixture.target.company,
        actor: fixture.target.actor,
        binding: dm_wf_binding,
    };
    let dm_cfg = binding_svc
        .configure(ConfigureBinding {
            escalation: None,
            target: dm_wf_target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(dm_desk.id)),
            version: dm_wf_version,
            params: json!({}),
            resources: BTreeMap::new(),
            run_as: None,
            message_trigger: Some(MessageTrigger::Any),
        })
        .await
        .unwrap();
    binding_svc
        .activate(SetBindingActivity {
            target: dm_wf_target,
            expected: dm_cfg.revision,
        })
        .await
        .unwrap();

    let slack_cfg = slack_config_for(&base_url, "unused");
    let delivery_worker = build_delivery_worker(
        &p,
        SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone()),
        teams_client,
        WhatsAppCloudClient::new(http.clone(), wa_config_for(&base_url, "wa")),
        None,
    );
    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(http, teams_cfg),
        p.clone(),
        p.clone(),
    );
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(TeamsInboundDecoder::new(
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        wakeups,
    ));
    let now = Utc::now();

    // 1. Teams channel message -> channel-final reply -> add another external_threads row BEFORE
    //    begin_part -> `validate_on` stays green and reply posts to `{channel};messageid={root}`!
    let ch_msg = serde_json::to_vec(&json!({
        "type": "message",
        "id": "teams-ch-root-99",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_id } },
        "conversation": {
            "id": "19:ac9-chan@thread.tacv2;messageid=teams-ch-root-99",
            "tenantId": tenant_id,
            "conversationType": "channel"
        },
        "from": { "id": "29:u1", "name": "Owner", "aadObjectId": user_aad },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "text": "Question in Teams channel"
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(ch_msg),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);

    let ch_run: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(ch_wf_binding.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let ch_outcomes = advance_and_publish_all_finals(&p, fixture.target.company, ch_run).await;
    assert!(matches!(
        ch_outcomes.as_slice(),
        [ReplyPublicationOutcome::Published(r)] if r.delivery.is_some()
    ));

    // Mutate `external_threads` (insert a second thread mapping on this binding) AFTER proposal
    // creation and BEFORE `begin_part`: `validate_on` must still pass because `route_snapshot`
    // holds only immutable source-route facts!
    let ch_thread_id: Uuid =
        sqlx::query_scalar("SELECT thread_id FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(company_id)
            .bind(ch_run)
            .fetch_one(p.pool())
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO external_threads (id, company_id, channel_id, binding_id, thread_id, external_thread_key) \
         VALUES ($1, $2, $3, $4, $5, '19:ac9-chan@thread.tacv2;messageid=later-extra')",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(channel_desk.id)
    .bind(ch_binding.id.as_uuid())
    .bind(ch_thread_id)
    .execute(p.pool())
    .await
    .unwrap();

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let teams_posts = mock.teams_posts.lock().await.clone();
    assert_eq!(teams_posts.len(), 1);
    assert_eq!(
        teams_posts[0]["_conv_id"],
        "19:ac9-chan@thread.tacv2;messageid=teams-ch-root-99"
    );
    assert_eq!(teams_posts[0]["replyToId"], "teams-ch-root-99");
    assert_eq!(teams_posts[0]["text"], "Teams channel answer in thread.");

    // 2. Teams personal chat (`a:1personal:chat:9`) with explicit `message.reply` step:
    let dm_msg = serde_json::to_vec(&json!({
        "type": "message",
        "id": "act-pers-5",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_id } },
        "conversation": {
            "id": personal_conv_id,
            "tenantId": tenant_id,
            "conversationType": "personal"
        },
        "from": { "id": "29:u1", "name": "Owner", "aadObjectId": user_aad },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "text": "Direct personal message with colons in conv id"
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(dm_msg),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);

    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let claim = claim_next_job(&p, lease).await;
    let msg_runtime = MessageRuntime::new(
        p.as_ref().clone(),
        DeliveryComposer::new(all_renderers(), p.clone()),
        "agents.test".into(),
        lease,
    );
    let outcome = msg_runtime
        .execute(&WorkflowStepKind("message.reply".into()), &claim)
        .await;
    assert!(matches!(outcome, WorkflowHandlerOutcome::Suspended(_)));

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let teams_posts_2 = mock.teams_posts.lock().await.clone();
    assert_eq!(teams_posts_2.len(), 2);
    assert_eq!(
        teams_posts_2[1]["_conv_id"], personal_conv_id,
        "personal chat stays flat (no ;messageid=)"
    );
    assert_eq!(
        teams_posts_2[1]["replyToId"], "act-pers-5",
        "teams-personal:{{conv}}: prefix with colons must be stripped before replyToId"
    );
    assert_eq!(
        teams_posts_2[1]["text"],
        "Teams personal reply with stripped activity ID."
    );

    // 3. Explicit `message.reply` with revoked Teams binding refuses at `begin_part` (0 HTTP calls).
    let dm_msg_2 = serde_json::to_vec(&json!({
        "type": "message",
        "id": "act-pers-6",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_id } },
        "conversation": {
            "id": personal_conv_id,
            "tenantId": tenant_id,
            "conversationType": "personal"
        },
        "from": { "id": "29:u1", "name": "Owner", "aadObjectId": user_aad },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "text": "Second personal message before revoke"
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(dm_msg_2),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);
    let claim_2 = claim_next_job(&p, lease).await;
    assert!(matches!(
        msg_runtime
            .execute(&WorkflowStepKind("message.reply".into()), &claim_2)
            .await,
        WorkflowHandlerOutcome::Suspended(_)
    ));

    // Deactivate Teams personal binding before `DeliveryWorker` runs `begin_part`.
    p.set_binding_status(BindingStatusChange {
        company_id,
        binding_id: dm_binding.id,
        status: BindingStatus::Disabled,
        reason: Some(BindingChangeReason::ManagerRequest),
        actor: CreationProvenance::user(owner_id),
    })
    .await
    .unwrap();
    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    assert_eq!(
        mock.teams_posts.lock().await.len(),
        2,
        "revoked explicit message.reply chat binding must make ZERO HTTP calls"
    );
    let (revoked_status, revoked_class, revoked_reason): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT status, last_error_class, cancellation_reason FROM message_deliveries \
              WHERE company_id = $1 AND destination_binding_id = $2 \
              ORDER BY created_at DESC LIMIT 1",
        )
        .bind(company_id)
        .bind(dm_binding.id.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(revoked_status, "dead_letter");
    assert_eq!(revoked_class.as_deref(), Some("superseded"));
    assert_eq!(revoked_reason.as_deref(), Some("workflow_revoked"));
}

/// AC10: WhatsApp workflow reply delivers inside the 24h customer-care window, and dead-letters
/// with `window_expired_template_required` and ZERO Meta HTTP calls outside 24h (no template).
#[tokio::test]
async fn ac10_whatsapp_reply_in_and_out_of_24h_customer_care_window() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    )
    .with_app_domain("agents.test");
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC10 WA Desk".into(),
            slug: "ac10-wa-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let wa_secret = "ac10-wa-secret";
    let wa_cfg = wa_config_for(&base_url, wa_secret);
    let wa_client = WhatsAppCloudClient::new(http.clone(), wa_cfg.clone());
    let wa_svc = WhatsAppInstallationService::new(
        wa_cfg.clone(),
        wa_client.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let wa_inst = wa_svc
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id,
            waba_id: "7001001".into(),
            phone_number_id: "7001002".into(),
            display_phone_number: Some("+14155550700".into()),
            display_name: "AC10 WA".into(),
            access_token: SecretString::from("wa-ac10-tok".to_string()),
            app_secret: SecretString::from(wa_secret.to_string()),
            verify_token: SecretString::from("wa-vt".to_string()),
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let wa_binding = wa_svc
        .bind_phone_number(WhatsAppBindingRequest {
            company_id,
            installation_id: wa_inst.id,
            target: AddressTarget::Desk(desk.id),
            phone_number_id: "7001002".into(),
            display_label: "AC10 WA".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let _wf_binding =
        bind_channel_final_reply_workflow(&fixture, desk.id, "WhatsApp agent reply.").await;

    let slack_cfg = slack_config_for(&base_url, "unused");
    let delivery_worker = build_delivery_worker(
        &p,
        SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone()),
        TeamsBotConnectorClient::new(http.clone(), teams_config_for(&base_url)),
        wa_client.clone(),
        None,
    );
    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let wa_verifier = WhatsAppWebhookVerifier::new(wa_cfg, p.clone(), p.clone());
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(
                WhatsAppInboundDecoder::new(
                    wa_client,
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    None,
                    thread_uc,
                )
                .with_window_store(p.clone()),
            ))
            .unwrap(),
    );
    let inbound_worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        wakeups,
    ));
    let now = Utc::now();

    // 1. Inside 24h window -> delivered to Meta Cloud API.
    let wa_msg_1 = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "7001001",
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": "7001002" },
                    "messages": [{
                        "id": "wamid.AC10_FRESH",
                        "from": "14155550711",
                        "timestamp": now.timestamp().to_string(),
                        "type": "text",
                        "text": { "body": "Hello inside 24h window" }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &wa_signed_headers(wa_secret, &wa_msg_1),
                Body::from(wa_msg_1),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);

    let run_1: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let outcomes_1 = advance_and_publish_all_finals(&p, fixture.target.company, run_1).await;
    assert!(matches!(
        outcomes_1.as_slice(),
        [ReplyPublicationOutcome::Published(r)] if r.delivery.is_some()
    ));

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let wa_posts = mock.wa_posts.lock().await.clone();
    assert_eq!(wa_posts.len(), 1);
    assert_eq!(wa_posts[0]["to"], "+14155550711");
    assert_eq!(wa_posts[0]["text"]["body"], "WhatsApp agent reply.");

    // 2. Outside 24h window (no approved template) -> dead-lettered with ZERO new Meta HTTP calls.
    let expired_at = now - ChronoDuration::hours(30);
    let wa_msg_2 = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "7001001",
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": "7001002" },
                    "messages": [{
                        "id": "wamid.AC10_EXPIRED",
                        "from": "14155550722",
                        "timestamp": expired_at.timestamp().to_string(),
                        "type": "text",
                        "text": { "body": "Old message outside 24h" }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &wa_signed_headers(wa_secret, &wa_msg_2),
                Body::from(wa_msg_2),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    // Ensure the stored window timestamp reflects 30h ago.
    sqlx::query(
        "UPDATE external_threads SET last_inbound_customer_message_at = $3 \
          WHERE company_id = $1 AND binding_id = $2 AND external_thread_key = '+14155550722'",
    )
    .bind(company_id)
    .bind(wa_binding.id.as_uuid())
    .bind(expired_at)
    .execute(p.pool())
    .await
    .unwrap();
    let _ = p
        .last_inbound_customer_message_at(
            company_id,
            wa_binding.id,
            &ExternalThreadKey::parse("+14155550722").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(drain_message_admissions(&p).await, 1);

    let run_2: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND id <> $2 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(company_id)
    .bind(run_1)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let outcomes_2 = advance_and_publish_all_finals(&p, fixture.target.company, run_2).await;
    let ReplyPublicationOutcome::Published(receipt_2) = &outcomes_2[0] else {
        panic!("expected published reply 2, got {:?}", outcomes_2[0]);
    };
    let delivery_2 = receipt_2.delivery.expect("delivery created");

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    assert_eq!(
        mock.wa_posts.lock().await.len(),
        1,
        "expired WhatsApp window reply must make ZERO Meta HTTP calls"
    );
    let (status_2, err_class_2): (String, Option<String>) = sqlx::query_as(
        "SELECT d.status, p.last_error_class \
           FROM message_deliveries AS d \
           JOIN message_delivery_parts AS p ON p.delivery_id = d.id \
          WHERE d.id = $1 AND p.part_index = 0",
    )
    .bind(delivery_2.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(status_2, "dead_letter");
    assert_eq!(
        err_class_2.as_deref(),
        Some("window_expired_template_required")
    );
}

/// AC11: Cross-transport mirrors (`plan_binding_mirrors`):
/// - Mirror #1 (new thread) posts top-level on Slack & Teams.
/// - Mirror #2 (same thread, arriving BEFORE mirror #1 delivers) ALSO posts top-level (`None`).
/// - After mirror #1 delivers (`external_messages` mapped), mirror #3 in the SAME canonical thread
///   carries `thread_ts = msg1_ts` on Slack and `{channel};messageid={msg1_id}` on Teams!
#[tokio::test]
async fn ac11_later_mirrors_place_into_destination_thread_after_root_delivers() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    )
    .with_app_domain("agents.test");
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC11 Mirror Desk".into(),
            slug: "ac11-mirror".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_cfg = slack_config_for(&base_url, "ac11-slack-secret");
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg,
        slack_api.clone(),
        SlackOAuthStateCodec::new("ac11-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC11", owner_id).await;
    mock.register_slack_private_channel("G_AC11", "mirror-ops")
        .await;
    let _slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "G_AC11".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(http.clone(), teams_cfg.clone());
    let teams_svc = TeamsInstallationService::new(
        teams_cfg,
        teams_client.clone(),
        TeamsConsentStateCodec::new("ac11-teams-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let tenant_id = "abababab-1111-2222-3333-cdcdcdcdcdcd";
    let teams_inst = teams_svc
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_TEAMS_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "AC11 Teams".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec!["ChannelMessage.Send".into()],
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let _teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:ac11@thread.tacv2".into(),
            team_id: Some("team-ac11".into()),
            service_url: Some(base_url.clone()),
            display_label: "AC11 Teams".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 4,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let wa_secret = "ac11-wa-secret";
    let wa_cfg = wa_config_for(&base_url, wa_secret);
    let wa_client = WhatsAppCloudClient::new(http.clone(), wa_cfg.clone());
    let wa_svc = WhatsAppInstallationService::new(
        wa_cfg.clone(),
        wa_client.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let wa_inst = wa_svc
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id,
            waba_id: "8001001".into(),
            phone_number_id: "8001002".into(),
            display_phone_number: Some("+14155550800".into()),
            display_name: "AC11 WA".into(),
            access_token: SecretString::from("wa-ac11-tok".to_string()),
            app_secret: SecretString::from(wa_secret.to_string()),
            verify_token: SecretString::from("wa-vt".to_string()),
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let _wa_binding = wa_svc
        .bind_phone_number(WhatsAppBindingRequest {
            company_id,
            installation_id: wa_inst.id,
            target: AddressTarget::Desk(desk.id),
            phone_number_id: "8001002".into(),
            display_label: "AC11 WA".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let thread_uc = build_thread_use_cases(&p);
    let delivery_worker =
        build_delivery_worker(&p, slack_api, teams_client, wa_client.clone(), None);
    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let wa_verifier = WhatsAppWebhookVerifier::new(wa_cfg, p.clone(), p.clone());
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(
                WhatsAppInboundDecoder::new(
                    wa_client,
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    None,
                    thread_uc,
                )
                .with_window_store(p.clone()),
            ))
            .unwrap(),
    );
    let inbound_worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        wakeups,
    ));
    let now = Utc::now();

    let send_wa = |wamid: &str, body: &str| {
        let payload = serde_json::to_vec(&json!({
            "object": "whatsapp_business_account",
            "entry": [{
                "id": "8001001",
                "changes": [{
                    "field": "messages",
                    "value": {
                        "messaging_product": "whatsapp",
                        "metadata": { "phone_number_id": "8001002" },
                        "messages": [{
                            "id": wamid,
                            "from": "14155550888",
                            "timestamp": now.timestamp().to_string(),
                            "type": "text",
                            "text": { "body": body }
                        }]
                    }
                }]
            }]
        }))
        .unwrap();
        let headers = wa_signed_headers(wa_secret, &payload);
        (headers, Body::from(payload))
    };

    // 1. Inbound WhatsApp #1 (new canonical thread) -> mirrors enqueued top-level.
    let (h1, b1) = send_wa("wamid.AC11_1", "First customer message");
    assert_eq!(
        guard.admit_at(&wa_verifier, &h1, b1, now).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );

    // 2. Inbound WhatsApp #2 (same canonical thread, BEFORE #1's mirrors deliver) -> ALSO top-level.
    let (h2, b2) = send_wa(
        "wamid.AC11_2",
        "Second message before root mirror delivered",
    );
    assert_eq!(
        guard.admit_at(&wa_verifier, &h2, b2, now).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );

    // Deliver all 4 pending mirrors (2 for #1 + 2 for #2).
    while delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() > 0 {}
    let slack_posts_before = mock.slack_posts.lock().await.clone();
    let teams_posts_before = mock.teams_posts.lock().await.clone();
    assert_eq!(slack_posts_before.len(), 2);
    assert_eq!(teams_posts_before.len(), 2);
    assert!(
        slack_posts_before[0].get("thread_ts").is_none()
            || slack_posts_before[0]["thread_ts"].is_null(),
        "mirror #1 must post top-level on Slack: {}",
        slack_posts_before[0]
    );
    assert!(
        slack_posts_before[1].get("thread_ts").is_none()
            || slack_posts_before[1]["thread_ts"].is_null(),
        "mirror #2 before #1 delivered must post top-level on Slack: {}",
        slack_posts_before[1]
    );
    assert_eq!(teams_posts_before[0]["_conv_id"], "19:ac11@thread.tacv2");
    assert_eq!(teams_posts_before[1]["_conv_id"], "19:ac11@thread.tacv2");

    let msg1_slack_ts = slack_posts_before[0]["_ts"].as_str().unwrap().to_string();
    let msg1_teams_act = teams_posts_before[0]["_id"].as_str().unwrap().to_string();

    // 3. Now that mirror #1 has delivered and mapped into `external_messages`, WhatsApp #3 in the
    //    same canonical thread MUST place into mirror #1's thread on BOTH Slack and Teams!
    let (h3, b3) = send_wa("wamid.AC11_3", "Third message after root mirror delivered");
    assert_eq!(
        guard.admit_at(&wa_verifier, &h3, b3, now).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    while delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() > 0 {}

    let slack_posts_after = mock.slack_posts.lock().await.clone();
    let teams_posts_after = mock.teams_posts.lock().await.clone();
    assert_eq!(slack_posts_after.len(), 3);
    assert_eq!(teams_posts_after.len(), 3);
    assert_eq!(
        slack_posts_after[2]["thread_ts"], msg1_slack_ts,
        "mirror #3 must thread under mirror #1's Slack ts"
    );
    assert_eq!(
        teams_posts_after[2]["_conv_id"],
        format!("19:ac11@thread.tacv2;messageid={msg1_teams_act}"),
        "mirror #3 must thread under mirror #1's Teams channel root activity"
    );
}

/// FXC-P01-B2-F1: On a multi-binding desk (Slack + Teams), after an inbound Slack message is
/// mirrored to Teams (`external_messages` has both bindings), disabling the originating Slack
/// binding MUST refuse chat replies (`reply_chat_target_on`) and suppress chat approval cards
/// (`resolve_source_chat_binding_on`) rather than falling through to the active Teams mirror.
#[tokio::test]
async fn f1_revoked_origin_binding_on_mirrored_desk_never_redirects_reply_or_card_to_mirror() {
    use crate::application::workflow::decisions::WorkflowDecisions;

    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    )
    .with_app_domain("agents.test");
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();
    let owner_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company_id)
    .bind(owner_id)
    .fetch_one(p.pool())
    .await
    .unwrap();

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "F1 Mirrored Desk".into(),
            slug: "f1-mirrored".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_secret = "f1-slack-secret";
    let slack_cfg = slack_config_for(&base_url, slack_secret);
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg.clone(),
        slack_api.clone(),
        SlackOAuthStateCodec::new("f1-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_F1", owner_id).await;
    mock.register_slack_private_channel("G_F1", "f1-desk").await;
    let slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "G_F1".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(http.clone(), teams_cfg.clone());
    let teams_svc = TeamsInstallationService::new(
        teams_cfg.clone(),
        teams_client.clone(),
        TeamsConsentStateCodec::new("f1-teams-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let teams_inst = teams_svc
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: "00000000-0000-0000-0000-00000000f101".into(),
            app_id: TEST_TEAMS_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "F1 Teams".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec!["ChannelMessage.Send".into()],
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:f1@thread.tacv2".into(),
            team_id: Some("team-f1".into()),
            service_url: Some(base_url.clone()),
            display_label: "F1 Teams Channel".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 4,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let wa_cfg = wa_config_for(&base_url, "f1-wa");
    let wa_client = WhatsAppCloudClient::new(http.clone(), wa_cfg);
    let delivery_worker =
        build_delivery_worker(&p, slack_api.clone(), teams_client, wa_client, None);

    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let slack_events_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, slack_cfg.clone(), p.clone());
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        wakeups,
    ));

    // Bind all three workflows on the mirrored desk: final responder, explicit `message.reply`,
    // and `decision.human`.
    let final_wf = bind_channel_final_reply_workflow(
        &fixture,
        desk.id,
        "Final answer must not redirect to Teams.",
    )
    .await;
    let explicit_wf = publish_and_bind_message_workflow(
        &fixture,
        desk.id,
        explicit_reply_workflow_source("Explicit reply must not redirect to Teams."),
    )
    .await;
    let decision_wf = publish_and_bind_message_workflow(
        &fixture,
        desk.id,
        decision_workflow_source(
            json!([{"kind": "principal", "id": owner_principal}]),
            false,
            "F1-SECRET-PROPOSAL",
        ),
    )
    .await;

    // 1. Ingest inbound Slack message -> mirrors to Teams -> deliver mirror so `external_messages`
    //    carries BOTH the earlier Slack origin row AND the later Teams mirror row.
    let now = Utc::now();
    let slack_ev = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_F1",
        "event_id": "Ev_F1_1",
        "event": {
            "type": "message",
            "channel": "G_F1",
            "channel_type": "group",
            "user": "U_F1_USER",
            "text": "Inbound Slack message mirrored to Teams",
            "ts": "1735500001.000100"
        }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &slack_events_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &slack_ev,
                    "application/json",
                ),
                Body::from(slack_ev),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    while delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() > 0 {}
    assert_eq!(
        mock.teams_posts.lock().await.len(),
        1,
        "mirror to Teams must have delivered once"
    );

    let source_msg_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM messages WHERE company_id = $1 AND direction = 'inbound' LIMIT 1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let mapping_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM external_messages WHERE company_id = $1 AND message_id = $2",
    )
    .bind(company_id)
    .bind(source_msg_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        mapping_count, 2,
        "source message must be mapped on both Slack (origin) and Teams (mirror)"
    );

    // Admit all 3 message-triggered runs BEFORE revoking Slack.
    assert_eq!(drain_message_admissions(&p).await, 1);
    let final_run: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(final_wf.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let explicit_run: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(explicit_wf.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let decision_run: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(decision_wf.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();

    // 2. Disable the originating Slack binding while leaving the Teams mirror binding ACTIVE.
    p.set_binding_status(BindingStatusChange {
        company_id,
        binding_id: slack_binding.id,
        status: BindingStatus::Disabled,
        reason: Some(BindingChangeReason::ManagerRequest),
        actor: CreationProvenance::user(owner_id),
    })
    .await
    .unwrap();

    // 3a. Channel-final reply MUST refuse to route to the active Teams mirror.
    let final_scope = activation_scope_for_run(&p, fixture.target.company, final_run).await;
    p.advance_pure(
        final_scope,
        BatchBudget::new(4, Duration::from_secs(1)).unwrap(),
    )
    .await
    .unwrap();
    let proposal_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM channel_reply_proposals WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company_id)
    .bind(final_run)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        proposal_count, 0,
        "revoked Slack origin must NOT propose a reply redirected to the active Teams mirror"
    );
    let final_run_state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(company_id)
            .bind(final_run)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(final_run_state, "failed");

    // 3b. Explicit `message.reply` MUST fail/refuse rather than redirecting to the Teams mirror.
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let explicit_scope = activation_scope_for_run(&p, fixture.target.company, explicit_run).await;
    let explicit_claim = p
        .claim_io(explicit_scope, WorkflowWorkerId(Uuid::new_v4()), lease)
        .await
        .unwrap()
        .expect("claim explicit message.reply job");
    let msg_runtime = MessageRuntime::new(
        p.as_ref().clone(),
        DeliveryComposer::new(all_renderers(), p.clone()),
        "agents.test".into(),
        lease,
    );
    let explicit_outcome = msg_runtime
        .execute(&WorkflowStepKind("message.reply".into()), &explicit_claim)
        .await;
    assert!(
        matches!(explicit_outcome, WorkflowHandlerOutcome::Completed(Err(_))),
        "revoked Slack origin must refuse explicit message.reply rather than redirecting to Teams: {explicit_outcome:?}"
    );

    // 3c. `decision.human` park MUST suppress the chat approval card rather than redirecting it
    //     to the active Teams mirror.
    let notices = make_notices(&p);
    let decision_scope = activation_scope_for_run(&p, fixture.target.company, decision_run).await;
    p.park_decision(decision_scope, &notices)
        .await
        .unwrap()
        .unwrap();
    let card_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_delivery_interactive_prompts WHERE company_id = $1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        card_rows, 0,
        "revoked Slack origin must suppress approval card rather than redirecting to Teams mirror"
    );

    // 4. Drain delivery worker and verify ZERO new deliveries were sent to the active Teams mirror.
    while delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() > 0 {}
    let teams_deliveries: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_deliveries \
          WHERE company_id = $1 AND destination_binding_id = $2",
    )
    .bind(company_id)
    .bind(teams_binding.id.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        teams_deliveries, 1,
        "only the original inbound mirror delivery may exist on the Teams binding"
    );
    assert_eq!(
        mock.teams_posts.lock().await.len(),
        1,
        "ZERO redirected replies or approval cards may be posted to Teams"
    );
}
