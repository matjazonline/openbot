//! Database-backed verification for Phase p01 Chat Transport Kit & Interactive Cards (WM-P01-B1).

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::post,
};
use chrono::{DateTime, Utc};
use serde_json::json;
use tokio::sync::{Barrier, Mutex, broadcast};
use uuid::Uuid;

use super::{decision_tests::DecisionFixture, *};
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::routes::webhooks::guard::{
            VerifiedWebhookEvent, WebhookAdmissionGuard, WebhookRejection, WebhookVerifier,
        },
        monitoring::InMemoryMonitor,
        persistence::{
            delivery::enqueue::insert_binding_notification_delivery_on,
            test_support::create_channel,
        },
        protocols::chat_kit::{
            ChatHttpClient, ChatHttpError, ChatHttpRequest, compute_hmac_sha256_hex,
            verify_hmac_sha256_hex, verify_replay_timestamp,
        },
    },
    application::{
        ports::{
            channel::ChannelWrite,
            integration::{BindingStatusChange, BindingWrite, ChannelBindingPersistence},
        },
        services::{
            delivery_worker::DeliveryWorker,
            inbound_event_worker::{InboundEventWakeups, InboundEventWorker},
        },
        transport::{
            AuthenticatedInboundEvent, ContentDigest, DeliveryKey, DeliveryQueue,
            InboundContentType, InboundEventDecodeOutcome, InboundEventDecoder,
            InboundEventDecoderRegistry, InboundEventInbox, InboundEventPayload,
            InboundEventRecord, InboundMessageCommitter, MAX_DELIVERY_ATTEMPTS,
            MAX_INBOUND_EVENT_PAYLOAD_BYTES, NewBindingNotificationDelivery, NewDelivery,
            PartIndex, PartKey, ProviderSendOutcome, RenderedPart, SafeHeaderFacts,
            TransportPayload, TransportRegistry, TransportRenderer,
            chat_kit::{
                ChatChunkPolicy, ChatDeliveryEngine, ChatDeliveryReconciler, ChatEgressClient,
                ChatRateLimiter, ChatReconcileOutcome, ChatReconcileSettlement,
                InteractiveCallbackExecution, InteractiveCallbackOutcome,
                InteractiveCallbackRouter, InteractivePromptDeliveryStore, MAX_RECONCILE_PROBES,
                NewInteractivePromptDelivery, PacingScope, UNLINKED_ACTOR_APPROVAL_HINT,
            },
        },
        use_cases::integration::{InstallationPersistence, InstallationWrite},
        workflow::http::{HttpMethod, HttpOrigin, HttpPath},
    },
    entities::{
        address::AddressTarget,
        creation::CreationProvenance,
        transport::{
            BindingAccessGrant, BindingAccessPolicy, BindingAccessSnapshot, BindingDeliveryPolicy,
            BindingStatus, CHAT_CARD_REFRESH_PAYLOAD_VERSION, ChannelBinding, ChannelBindingId,
            DeliveryId, DeliveryPartId, DeliveryStatus, EndpointNamespace,
            ExternalConversationKind, ExternalEndpointKey, ExternalEventKey, ExternalMessageKey,
            ExternalTenantKey, FailureClass, IdentityNamespace, IdentitySubject, InboundEventId,
            InstallationId, IntegrationInstallation, InteractiveCallback,
            InteractiveCardRefreshPayload, InteractiveDecisionBinding, InteractivePromptId,
            InteractivePromptKind, QualifiedIdentity, TransportKind,
        },
    },
};

async fn install_chat(
    p: &PostgresPersistence,
    company_id: Uuid,
    owner_id: Uuid,
    transport: TransportKind,
) -> IntegrationInstallation {
    p.install(InstallationWrite {
        company_id,
        transport,
        external_tenant_key: ExternalTenantKey::parse(format!("T{}", Uuid::new_v4().simple()))
            .unwrap(),
        display_name: format!("{transport} workspace"),
        granted_scopes: vec!["chat:write".into()],
        metadata: json!({"bot_id": "B123"}),
        actor: CreationProvenance::user(owner_id),
    })
    .await
    .unwrap()
}

async fn bind_chat_desk(
    p: &PostgresPersistence,
    company_id: Uuid,
    channel_id: Uuid,
    granted_by_user_id: Uuid,
    installation: &IntegrationInstallation,
    endpoint: &str,
) -> ChannelBinding {
    p.create_binding(BindingWrite {
        company_id,
        target: AddressTarget::Desk(channel_id),
        installation_id: Some(installation.id),
        transport: installation.transport,
        namespace: EndpointNamespace::parse(installation.external_tenant_key.as_str()).unwrap(),
        external_endpoint_key: ExternalEndpointKey::parse(endpoint).unwrap(),
        display_label: format!("#{endpoint}"),
        access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
        delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
        access_snapshot: BindingAccessSnapshot::provider_conversation(true, false, 5),
        access_grant: Some(BindingAccessGrant {
            granted_by_user_id,
            granted_at: Utc::now(),
            external_conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 5,
        }),
        metadata: json!({"channel_topic": "approvals"}),
        created_by: CreationProvenance::user(granted_by_user_id),
    })
    .await
    .unwrap()
}

async fn link_verified_identity(
    p: &PostgresPersistence,
    company_id: Uuid,
    principal_id: Uuid,
    identity: &QualifiedIdentity,
    status: &str,
) {
    sqlx::query(
        r#"INSERT INTO participant_identities (
               id, company_id, principal_id, transport, namespace, subject,
               display_label, status, claim_metadata, provenance
           ) VALUES ($1, $2, $3, $4, $5, $6, 'Linked User', $7,
                     '{"version":1,"kind":"account"}'::jsonb, 'account')"#,
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(principal_id)
    .bind(identity.transport().as_str())
    .bind(identity.namespace().as_str())
    .bind(identity.subject().as_str())
    .bind(status)
    .execute(p.pool())
    .await
    .unwrap();
}

async fn create_second_company(p: &PostgresPersistence) -> (Uuid, Uuid) {
    let suffix = Uuid::new_v4().simple().to_string();
    let user = p
        .create_user(
            &format!("owner_{}", &suffix[..8]),
            &format!("owner_{}@example.test", &suffix[..8]),
            "hash",
        )
        .await
        .unwrap();
    let company = CompanyPersistence::create(
        p,
        user.id,
        CompanyWrite {
            name: format!("Company {}", &suffix[..8]),
            slug: format!("co-{}", &suffix[..8]),
            ..CompanyWrite::default()
        },
    )
    .await
    .unwrap();
    (company.id, user.id)
}

#[tokio::test]
async fn chat_transport_domain_db_consent_and_composite_fks() {
    let f_a = Box::pin(DecisionFixture::configured(1, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let p = f_a.persistence();

    let company_a = f_a.scope.company.as_uuid();
    let owner_a = f_a.admission.binding.target.actor.user_id();
    let (company_b, owner_b) = create_second_company(p).await;

    let desk_a = create_channel(
        p,
        company_a,
        ChannelWrite {
            name: "Chat Ops".into(),
            slug: format!("chat-ops-{}", Uuid::new_v4().simple()),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let desk_b = create_channel(
        p,
        company_b,
        ChannelWrite {
            name: "Foreign Ops".into(),
            slug: format!("foreign-ops-{}", Uuid::new_v4().simple()),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();

    let inst_a = install_chat(p, company_a, owner_a, TransportKind::MicrosoftTeams).await;
    let inst_b = install_chat(p, company_b, owner_b, TransportKind::WhatsApp).await;

    // 1. Missing consent rejected before SQL.
    let no_consent = p
        .create_binding(BindingWrite {
            company_id: company_a,
            target: AddressTarget::Desk(desk_a.id),
            installation_id: Some(inst_a.id),
            transport: TransportKind::MicrosoftTeams,
            namespace: EndpointNamespace::parse(inst_a.external_tenant_key.as_str()).unwrap(),
            external_endpoint_key: ExternalEndpointKey::parse("19:missing@thread.v2").unwrap(),
            display_label: "#no-consent".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyOnly,
            access_snapshot: BindingAccessSnapshot::provider_conversation(true, false, 2),
            access_grant: None,
            metadata: json!({}),
            created_by: CreationProvenance::user(owner_a),
        })
        .await;
    assert!(matches!(no_consent, Err(AppError::BadRequest(_))));

    // 2. Grant recorded by a foreign company's user is refused with Forbidden.
    let foreign_grant = p
        .create_binding(BindingWrite {
            company_id: company_a,
            target: AddressTarget::Desk(desk_a.id),
            installation_id: Some(inst_a.id),
            transport: TransportKind::MicrosoftTeams,
            namespace: EndpointNamespace::parse(inst_a.external_tenant_key.as_str()).unwrap(),
            external_endpoint_key: ExternalEndpointKey::parse("19:foreign@thread.v2").unwrap(),
            display_label: "#foreign-grant".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyOnly,
            access_snapshot: BindingAccessSnapshot::provider_conversation(true, false, 2),
            access_grant: Some(BindingAccessGrant {
                granted_by_user_id: owner_b,
                granted_at: Utc::now(),
                external_conversation_kind: ExternalConversationKind::StandardChannel,
                observed_member_count: 2,
            }),
            metadata: json!({}),
            created_by: CreationProvenance::user(owner_a),
        })
        .await;
    assert!(matches!(foreign_grant, Err(AppError::Forbidden(_))));

    // 3. Valid same-company consent succeeds on Teams and WhatsApp and preserves metadata round-trip.
    let binding_a =
        bind_chat_desk(p, company_a, desk_a.id, owner_a, &inst_a, "19:ok@thread.v2").await;
    assert_eq!(
        binding_a
            .access_grant
            .as_ref()
            .map(|g| g.granted_by_user_id),
        Some(owner_a)
    );
    let reread_inst = p
        .get_installation(company_a, inst_a.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reread_inst.metadata, json!({"bot_id": "B123"}));
    let reread_binding = p
        .get_binding(company_a, binding_a.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reread_binding.metadata,
        json!({"channel_topic": "approvals"})
    );
    let binding_b = bind_chat_desk(p, company_b, desk_b.id, owner_b, &inst_b, "+15551234567").await;

    // 4. Composite FK enforcement on interactive_prompt_deliveries:
    //    cross-company binding, wrong transport, and cross-company decision all fail in Postgres.
    let view = f_a.park().await;
    let valid_decision_binding = InteractiveDecisionBinding::parse(
        view.decision.0,
        view.revision,
        view.artifact_digest.clone(),
    )
    .unwrap();

    // Cross-company binding_id fails FK.
    let cross_binding = p
        .record_prompt_delivery(NewInteractivePromptDelivery {
            company_id: company_a,
            prompt_id: InteractivePromptId::random(),
            binding_id: binding_b.id,
            transport: TransportKind::WhatsApp,
            prompt_kind: InteractivePromptKind::HumanDecision,
            decision_binding: Some(valid_decision_binding.clone()),
            external_thread_key: None,
            external_message_key: ExternalMessageKey::parse("msg-1").unwrap(),
        })
        .await;
    assert!(cross_binding.is_err(), "cross-company binding must fail FK");

    // Wrong transport for binding_a (Slack instead of MicrosoftTeams) fails transport-coherent FK.
    let wrong_transport = p
        .record_prompt_delivery(NewInteractivePromptDelivery {
            company_id: company_a,
            prompt_id: InteractivePromptId::random(),
            binding_id: binding_a.id,
            transport: TransportKind::Slack,
            prompt_kind: InteractivePromptKind::HumanDecision,
            decision_binding: Some(valid_decision_binding.clone()),
            external_thread_key: None,
            external_message_key: ExternalMessageKey::parse("msg-2").unwrap(),
        })
        .await;
    assert!(
        wrong_transport.is_err(),
        "mismatched transport on interactive_prompt_deliveries must fail FK"
    );

    // Cross-company decision_id fails composite FK.
    let cross_decision = p
        .record_prompt_delivery(NewInteractivePromptDelivery {
            company_id: company_b,
            prompt_id: InteractivePromptId::random(),
            binding_id: binding_b.id,
            transport: TransportKind::WhatsApp,
            prompt_kind: InteractivePromptKind::HumanDecision,
            decision_binding: Some(valid_decision_binding.clone()),
            external_thread_key: None,
            external_message_key: ExternalMessageKey::parse("msg-3").unwrap(),
        })
        .await;
    assert!(
        cross_decision.is_err(),
        "cross-company decision must fail FK"
    );

    // 5. Append-only trigger on interactive_callback_audits blocks direct UPDATE and DELETE.
    let audit_id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO interactive_callback_audits (
               id, company_id, binding_id, transport, prompt_id, decision_id,
               actor_namespace, actor_subject, resolved_principal_id,
               action_id, callback_correlation_id, outcome, detail
           ) VALUES ($1, $2, $3, 'microsoft_teams', $4, $5, 'T1', 'U1', NULL,
                     'accept', 'cb-append', 'unlinked_actor', 'hint')"#,
    )
    .bind(audit_id)
    .bind(company_a)
    .bind(binding_a.id.as_uuid())
    .bind(Uuid::new_v4())
    .bind(view.decision.0)
    .execute(p.pool())
    .await
    .unwrap();

    let upd_err = sqlx::query(
        "UPDATE interactive_callback_audits SET outcome = 'settled' WHERE company_id = $1 AND id = $2",
    )
    .bind(company_a)
    .bind(audit_id)
    .execute(p.pool())
    .await
    .unwrap_err();
    assert_eq!(
        upd_err
            .as_database_error()
            .and_then(|e| e.code())
            .as_deref(),
        Some("23514")
    );

    let del_err =
        sqlx::query("DELETE FROM interactive_callback_audits WHERE company_id = $1 AND id = $2")
            .bind(company_a)
            .bind(audit_id)
            .execute(p.pool())
            .await
            .unwrap_err();
    assert_eq!(
        del_err
            .as_database_error()
            .and_then(|e| e.code())
            .as_deref(),
        Some("23514")
    );
}

struct HmacTestVerifier {
    company_id: Uuid,
    installation_id: InstallationId,
    secret: Vec<u8>,
}

#[async_trait]
impl WebhookVerifier for HmacTestVerifier {
    fn transport(&self) -> TransportKind {
        TransportKind::Slack
    }

    async fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWebhookEvent, WebhookRejection> {
        let ts_str = headers
            .get("x-test-timestamp")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| WebhookRejection::unauthorized("missing_timestamp"))?;
        let ts: i64 = ts_str
            .parse()
            .map_err(|_| WebhookRejection::unauthorized("invalid_timestamp"))?;
        verify_replay_timestamp(ts, now.timestamp(), 300)
            .map_err(|_| WebhookRejection::unauthorized("stale_timestamp"))?;

        let sig = headers
            .get("x-test-signature")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| WebhookRejection::unauthorized("missing_signature"))?;
        if !verify_hmac_sha256_hex(&self.secret, raw_body, sig) {
            return Err(WebhookRejection::unauthorized("bad_signature"));
        }

        let json: Value = serde_json::from_slice(raw_body)
            .map_err(|_| WebhookRejection::bad_request("invalid_json"))?;
        if let Some(challenge) = json.get("challenge").and_then(Value::as_str) {
            return Ok(VerifiedWebhookEvent::Challenge(
                (StatusCode::OK, challenge.to_string()).into_response(),
            ));
        }

        let event_id = json
            .get("event_id")
            .and_then(Value::as_str)
            .ok_or_else(|| WebhookRejection::bad_request("missing_event_id"))?;
        Ok(VerifiedWebhookEvent::Admit(AuthenticatedInboundEvent {
            company_id: self.company_id,
            installation_id: Some(self.installation_id),
            transport: TransportKind::Slack,
            external_event_key: ExternalEventKey::parse(event_id).unwrap(),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            payload: InboundEventPayload::parse(raw_body.to_vec()).unwrap(),
            content_type: Some(InboundContentType::parse("application/json").unwrap()),
            safe_header_facts: SafeHeaderFacts::parse(BTreeMap::new()).unwrap(),
            received_at: now,
        }))
    }
}

struct FailingInbox;

#[async_trait]
impl InboundEventInbox for FailingInbox {
    async fn store_authenticated(
        &self,
        _: AuthenticatedInboundEvent,
    ) -> AppResult<crate::transport::InboundEventStoreOutcome> {
        Err(AppError::Database("simulated inbox outage".into()))
    }
}

#[tokio::test]
async fn chat_kit_webhook_guard_enforces_cap_hmac_replay_challenge_and_atomic_store() {
    let f = Fixture::new().await;
    let p = &f.persistence;
    let company_id = f.target.company.as_uuid();
    let inst = install_chat(
        p,
        company_id,
        f.target.actor.user_id(),
        TransportKind::Slack,
    )
    .await;
    let monitor = Arc::new(InMemoryMonitor::new());
    let wakeups = InboundEventWakeups::new();
    let mut rx = wakeups.subscribe();
    let guard = WebhookAdmissionGuard::new(Arc::new(p.clone()), wakeups, monitor);
    let verifier = HmacTestVerifier {
        company_id,
        installation_id: inst.id,
        secret: b"webhook-secret-123".to_vec(),
    };
    let now = Utc::now();

    let signed_headers = |body: &[u8], ts: i64| -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-test-timestamp", ts.to_string().parse().unwrap());
        h.insert(
            "x-test-signature",
            compute_hmac_sha256_hex(b"webhook-secret-123", body)
                .parse()
                .unwrap(),
        );
        h
    };

    // 1. >1 MiB rejected 413 before parsing.
    let oversized = vec![b'a'; MAX_INBOUND_EVENT_PAYLOAD_BYTES + 1];
    let resp = guard
        .admit_at(&verifier, &HeaderMap::new(), Body::from(oversized), now)
        .await;
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // 2. Empty body rejected 400.
    let resp = guard
        .admit_at(&verifier, &HeaderMap::new(), Body::empty(), now)
        .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 3. Invalid HMAC & stale timestamp rejected 401 with zero inbox writes.
    let payload = br#"{"event_id":"EvBad1"}"#;
    let mut bad_sig = signed_headers(payload, now.timestamp());
    bad_sig.insert("x-test-signature", "0".repeat(64).parse().unwrap());
    let resp = guard
        .admit_at(&verifier, &bad_sig, Body::from(payload.as_slice()), now)
        .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let stale = signed_headers(payload, now.timestamp() - 301);
    let resp = guard
        .admit_at(&verifier, &stale, Body::from(payload.as_slice()), now)
        .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 4. Challenge responds 200 without persisting.
    let challenge_body = br#"{"challenge":"hello-challenge"}"#;
    let resp = guard
        .admit_at(
            &verifier,
            &signed_headers(challenge_body, now.timestamp()),
            Body::from(challenge_body.as_slice()),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM inbound_events WHERE company_id = $1")
            .bind(company_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(count, 0);

    // 5. Valid signed event persists atomically before 200 OK and notifies wakeups.
    let good_body = br#"{"event_id":"EvGood1"}"#;
    let resp = guard
        .admit_at(
            &verifier,
            &signed_headers(good_body, now.timestamp()),
            Body::from(good_body.as_slice()),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(
        rx.try_recv().is_ok(),
        "wakeups must fire after durable store"
    );
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM inbound_events WHERE company_id = $1 AND external_event_key = 'EvGood1'")
            .bind(company_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(count, 1);

    // 6. Storage failure returns 500 (never 2xx).
    let failing_guard = WebhookAdmissionGuard::new(
        Arc::new(FailingInbox),
        InboundEventWakeups::new(),
        Arc::new(InMemoryMonitor::new()),
    );
    let resp = failing_guard
        .admit_at(
            &verifier,
            &signed_headers(good_body, now.timestamp()),
            Body::from(good_body.as_slice()),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

struct DummyRenderer(TransportKind);

impl TransportRenderer for DummyRenderer {
    fn transport(&self) -> TransportKind {
        self.0
    }
    fn render(&self, _: &crate::transport::DeliveryEnvelope) -> AppResult<Vec<RenderedPart>> {
        unimplemented!()
    }
    fn render_standalone(
        &self,
        _: &crate::transport::StandaloneDeliveryEnvelope,
    ) -> AppResult<Vec<RenderedPart>> {
        unimplemented!()
    }
    fn rendered_correlation(
        &self,
        _: &RenderedPart,
    ) -> AppResult<crate::transport::ports::RenderedCorrelation> {
        unimplemented!()
    }
    fn application_message_key(
        &self,
        _: &crate::entities::value_objects::CompanySlug,
        _: Uuid,
    ) -> AppResult<ExternalMessageKey> {
        unimplemented!()
    }
    fn application_address(
        &self,
        _: &crate::entities::value_objects::CompanySlug,
        _: &crate::entities::value_objects::ChannelSlug,
    ) -> AppResult<QualifiedIdentity> {
        unimplemented!()
    }
}

struct ScriptedChatClient {
    throttled_installation: InstallationId,
    sent_installations: Arc<Mutex<Vec<InstallationId>>>,
    calls_for_throttled: Arc<AtomicUsize>,
}

#[async_trait]
impl ChatEgressClient for ScriptedChatClient {
    fn transport(&self) -> TransportKind {
        TransportKind::Slack
    }

    fn chunk_policy(&self) -> ChatChunkPolicy {
        ChatChunkPolicy::new(3000, 10)
    }

    fn pacing_scopes(
        &self,
        _delivery: &crate::transport::DeliveryRecord,
        part: &RenderedPart,
    ) -> Vec<PacingScope> {
        let payload: InteractiveCardRefreshPayload = part
            .payload
            .decode(TransportKind::Slack, CHAT_CARD_REFRESH_PAYLOAD_VERSION)
            .unwrap();
        let inst = payload.installation_id.unwrap();
        vec![PacingScope::Installation(inst)]
    }

    async fn send_part(
        &self,
        _delivery: &crate::transport::DeliveryRecord,
        part: &RenderedPart,
    ) -> ProviderSendOutcome {
        let payload: InteractiveCardRefreshPayload = part
            .payload
            .decode(TransportKind::Slack, CHAT_CARD_REFRESH_PAYLOAD_VERSION)
            .unwrap();
        let inst = payload.installation_id.unwrap();
        if inst == self.throttled_installation {
            self.calls_for_throttled.fetch_add(1, Ordering::SeqCst);
            return ProviderSendOutcome::RetryAfter {
                retry_after: Duration::from_secs(60),
                class: FailureClass::RateLimited,
                detail: crate::transport::FailureDetail::parse("HTTP 429 Retry-After: 60").unwrap(),
            };
        }
        self.sent_installations.lock().await.push(inst);
        ProviderSendOutcome::Delivered {
            provider_key: Some(ExternalMessageKey::parse("1700000001.000100").unwrap()),
        }
    }

    async fn reconcile_part(
        &self,
        _: &crate::transport::DeliveryRecord,
        _: &RenderedPart,
        _: Option<chrono::DateTime<chrono::Utc>>,
    ) -> ChatReconcileOutcome {
        ChatReconcileOutcome::ConfirmedDelivered {
            provider_key: Some(ExternalMessageKey::parse("1700000001.000200").unwrap()),
        }
    }
}

#[tokio::test]
async fn chat_kit_delivery_pacing_isolates_tenants_and_reconciles_multipart_unknown() {
    let f_a = Fixture::new().await;
    let p = &f_a.persistence;

    let comp_a = f_a.target.company.as_uuid();
    let owner_a = f_a.target.actor.user_id();
    let (comp_b, owner_b) = create_second_company(p).await;
    let desk_a = create_channel(
        p,
        comp_a,
        ChannelWrite {
            name: "Desk A".into(),
            slug: format!("desk-a-{}", Uuid::new_v4().simple()),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let desk_b = create_channel(
        p,
        comp_b,
        ChannelWrite {
            name: "Desk B".into(),
            slug: format!("desk-b-{}", Uuid::new_v4().simple()),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let inst_a = install_chat(p, comp_a, owner_a, TransportKind::Slack).await;
    let inst_b = install_chat(p, comp_b, owner_b, TransportKind::Slack).await;
    let bind_a = bind_chat_desk(p, comp_a, desk_a.id, owner_a, &inst_a, "CA1").await;
    let bind_b = bind_chat_desk(p, comp_b, desk_b.id, owner_b, &inst_b, "CB1").await;

    let make_refresh_part =
        |binding_id: ChannelBindingId, inst_id: InstallationId, key: &str, idx: u16| {
            let payload = InteractiveCardRefreshPayload {
                prompt_id: InteractivePromptId::random(),
                binding_id,
                installation_id: Some(inst_id),
                external_thread_key: None,
                external_message_key: ExternalMessageKey::parse(key).unwrap(),
                status: crate::entities::transport::InteractivePromptDeliveryStatus::Updated,
                settled_summary: "Approved by Maya".into(),
            };
            RenderedPart {
                index: PartIndex::new(idx),
                key: PartKey::parse(format!("part:{idx}")).unwrap(),
                payload: TransportPayload::encode(
                    TransportKind::Slack,
                    CHAT_CARD_REFRESH_PAYLOAD_VERSION,
                    &payload,
                )
                .unwrap(),
                digest: ContentDigest::sha256_of(key.as_bytes()),
            }
        };

    // Enqueue 2 deliveries for throttled tenant A and 1 for healthy tenant B.
    let del_a1 = DeliveryId::random();
    let del_a2 = DeliveryId::random();
    let del_b1 = DeliveryId::random();
    let mut tx = p.pool().begin().await.unwrap();
    for (del_id, comp, desk, bind, inst, key) in [
        (del_a1, comp_a, desk_a.id, bind_a.id, inst_a.id, "a-1"),
        (del_a2, comp_a, desk_a.id, bind_a.id, inst_a.id, "a-2"),
        (del_b1, comp_b, desk_b.id, bind_b.id, inst_b.id, "b-1"),
    ] {
        insert_binding_notification_delivery_on(
            &mut tx,
            &NewBindingNotificationDelivery {
                id: del_id,
                company_id: comp,
                target: AddressTarget::Desk(desk),
                destination_binding_id: bind,
                correlation_id: crate::entities::correlation::CorrelationId::new(),
                transport: TransportKind::Slack,
                idempotency_key: DeliveryKey::parse(format!("test:{key}")).unwrap(),
                max_attempts: MAX_DELIVERY_ATTEMPTS,
                parts: NewDelivery::frozen_parts(vec![make_refresh_part(bind, inst, key, 0)])
                    .unwrap(),
            },
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    let sent_installations = Arc::new(Mutex::new(Vec::new()));
    let calls_for_throttled = Arc::new(AtomicUsize::new(0));
    let limiter = Arc::new(ChatRateLimiter::default());
    let engine = Arc::new(ChatDeliveryEngine::new(
        ScriptedChatClient {
            throttled_installation: inst_a.id,
            sent_installations: sent_installations.clone(),
            calls_for_throttled: calls_for_throttled.clone(),
        },
        limiter,
    ));
    let registry = Arc::new(
        TransportRegistry::new()
            .register(Arc::new(DummyRenderer(TransportKind::Slack)), engine)
            .unwrap(),
    );
    let worker = DeliveryWorker::new(Arc::new(p.clone()), registry);
    let (_tx_stop, mut rx_stop) = broadcast::channel(1);
    let drained = worker.drain_once(&mut rx_stop).await.unwrap();
    assert_eq!(drained, 3);

    // Tenant A was throttled on its first call; second delivery for A hit in-memory limiter
    // without even calling the provider; tenant B delivered cleanly in the same batch!
    assert_eq!(calls_for_throttled.load(Ordering::SeqCst), 1);
    assert_eq!(*sent_installations.lock().await, vec![inst_b.id]);

    let (status_a1, attempts_a1): (String, i32) =
        sqlx::query_as("SELECT status, attempt_count FROM message_deliveries WHERE id = $1")
            .bind(del_a1.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(status_a1, DeliveryStatus::Retryable.as_str());
    assert_eq!(
        attempts_a1, 0,
        "Retry-After must not consume retry attempts"
    );

    let status_b1: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(del_b1.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(status_b1, DeliveryStatus::Delivered.as_str());

    // Multi-part outcome_unknown reconciliation:
    // Case A: part 0 is outcome_unknown, part 1 is prepared -> ConfirmedDelivered transitions
    // parent to `retryable` (`reconciled_part_continuation`) so part 1 continues cleanly.
    let del_multi = DeliveryId::random();
    let mut tx = p.pool().begin().await.unwrap();
    insert_binding_notification_delivery_on(
        &mut tx,
        &NewBindingNotificationDelivery {
            id: del_multi,
            company_id: comp_b,
            target: AddressTarget::Desk(desk_b.id),
            destination_binding_id: bind_b.id,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            transport: TransportKind::Slack,
            idempotency_key: DeliveryKey::parse("test:multi-reconcile").unwrap(),
            max_attempts: MAX_DELIVERY_ATTEMPTS,
            parts: NewDelivery::frozen_parts(vec![
                make_refresh_part(bind_b.id, inst_b.id, "m-0", 0),
                make_refresh_part(bind_b.id, inst_b.id, "m-1", 1),
            ])
            .unwrap(),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let part0_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM message_delivery_parts WHERE delivery_id = $1 AND part_index = 0",
    )
    .bind(del_multi.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    sqlx::query("UPDATE message_deliveries SET status = 'outcome_unknown', last_error_class = 'timeout', last_error_detail = 'ambiguous' WHERE id = $1")
        .bind(del_multi.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE message_delivery_parts SET status = 'outcome_unknown', request_started_at = CURRENT_TIMESTAMP, last_error_class = 'timeout', last_error_detail = 'ambiguous' WHERE id = $1")
        .bind(part0_id)
        .execute(p.pool())
        .await
        .unwrap();

    // StillUnknown probes increment until MAX_RECONCILE_PROBES - 1 without dead-lettering.
    let probe1 = p
        .settle_unknown_part(
            comp_b,
            del_multi,
            DeliveryPartId::new(part0_id),
            ChatReconcileOutcome::StillUnknown,
            crate::transport::chat_kit::ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap();
    assert_eq!(
        probe1,
        ChatReconcileSettlement::StillUnknown { probes_used: 1 }
    );

    // ConfirmedDelivered marks part 0 delivered and requeues parent for part 1 continuation.
    let settled = p
        .settle_unknown_part(
            comp_b,
            del_multi,
            DeliveryPartId::new(part0_id),
            ChatReconcileOutcome::ConfirmedDelivered {
                provider_key: Some(ExternalMessageKey::parse("1700000099.000100").unwrap()),
            },
            crate::transport::chat_kit::ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap();
    assert_eq!(settled, ChatReconcileSettlement::RequeuedForContinuation);
    let (parent_status, parent_class): (String, Option<String>) =
        sqlx::query_as("SELECT status, last_error_class FROM message_deliveries WHERE id = $1")
            .bind(del_multi.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(parent_status, DeliveryStatus::Retryable.as_str());
    assert_eq!(
        parent_class.as_deref(),
        Some(FailureClass::ReconciledPartContinuation.as_str())
    );

    // Case B: StillUnknown exhaustion dead-letters at MAX_RECONCILE_PROBES and preserves
    // `FailureClass::Timeout` even when `cancellation_requested_at IS NOT NULL`.
    let del_exhaust = DeliveryId::random();
    let mut tx = p.pool().begin().await.unwrap();
    insert_binding_notification_delivery_on(
        &mut tx,
        &NewBindingNotificationDelivery {
            id: del_exhaust,
            company_id: comp_b,
            target: AddressTarget::Desk(desk_b.id),
            destination_binding_id: bind_b.id,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            transport: TransportKind::Slack,
            idempotency_key: DeliveryKey::parse("test:exhaust-reconcile").unwrap(),
            max_attempts: MAX_DELIVERY_ATTEMPTS,
            parts: NewDelivery::frozen_parts(vec![make_refresh_part(
                bind_b.id, inst_b.id, "ex-0", 0,
            )])
            .unwrap(),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let ex_part_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM message_delivery_parts WHERE delivery_id = $1 AND part_index = 0",
    )
    .bind(del_exhaust.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    sqlx::query("UPDATE message_deliveries SET status = 'outcome_unknown', last_error_class = 'timeout', last_error_detail = 'ambiguous', cancellation_requested_at = CURRENT_TIMESTAMP, cancellation_reason = 'workflow_cancelled' WHERE id = $1")
        .bind(del_exhaust.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE message_delivery_parts SET status = 'outcome_unknown', request_started_at = CURRENT_TIMESTAMP, last_error_class = 'timeout', last_error_detail = 'ambiguous' WHERE id = $1")
        .bind(ex_part_id)
        .execute(p.pool())
        .await
        .unwrap();

    for expected_probe in 1..MAX_RECONCILE_PROBES {
        let res = p
            .settle_unknown_part(
                comp_b,
                del_exhaust,
                DeliveryPartId::new(ex_part_id),
                ChatReconcileOutcome::StillUnknown,
                crate::transport::chat_kit::ReconcileAuthority::ProviderStatement,
            )
            .await
            .unwrap();
        assert_eq!(
            res,
            ChatReconcileSettlement::StillUnknown {
                probes_used: expected_probe
            }
        );
    }
    let final_res = p
        .settle_unknown_part(
            comp_b,
            del_exhaust,
            DeliveryPartId::new(ex_part_id),
            ChatReconcileOutcome::StillUnknown,
            crate::transport::chat_kit::ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap();
    assert_eq!(
        final_res,
        ChatReconcileSettlement::DeadLettered {
            class: FailureClass::Timeout
        }
    );
    let exhausted_class: Option<String> =
        sqlx::query_scalar("SELECT last_error_class FROM message_deliveries WHERE id = $1")
            .bind(del_exhaust.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(
        exhausted_class.as_deref(),
        Some(FailureClass::Timeout.as_str()),
        "cancelled StillUnknown exhaustion must retain FailureClass::Timeout rather than Superseded"
    );

    // Case C: ConfirmedNotApplied reopens when attempts remain and dead-letters when exhausted.
    for (key, attempts, expected) in [
        (
            "not-applied-reopen",
            1,
            ChatReconcileSettlement::RequeuedNotApplied,
        ),
        (
            "not-applied-exhausted",
            MAX_DELIVERY_ATTEMPTS,
            ChatReconcileSettlement::DeadLettered {
                class: FailureClass::NotAppliedExhausted,
            },
        ),
    ] {
        let del_id = DeliveryId::random();
        let mut tx = p.pool().begin().await.unwrap();
        insert_binding_notification_delivery_on(
            &mut tx,
            &NewBindingNotificationDelivery {
                id: del_id,
                company_id: comp_b,
                target: AddressTarget::Desk(desk_b.id),
                destination_binding_id: bind_b.id,
                correlation_id: crate::entities::correlation::CorrelationId::new(),
                transport: TransportKind::Slack,
                idempotency_key: DeliveryKey::parse(format!("test:{key}")).unwrap(),
                max_attempts: MAX_DELIVERY_ATTEMPTS,
                parts: NewDelivery::frozen_parts(vec![make_refresh_part(
                    bind_b.id, inst_b.id, key, 0,
                )])
                .unwrap(),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let p_id: Uuid = sqlx::query_scalar(
            "SELECT id FROM message_delivery_parts WHERE delivery_id = $1 AND part_index = 0",
        )
        .bind(del_id.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        sqlx::query("UPDATE message_deliveries SET status = 'outcome_unknown', attempt_count = $2, last_error_class = 'timeout', last_error_detail = 'ambiguous' WHERE id = $1")
            .bind(del_id.as_uuid())
            .bind(attempts)
            .execute(p.pool())
            .await
            .unwrap();
        sqlx::query("UPDATE message_delivery_parts SET status = 'outcome_unknown', request_started_at = CURRENT_TIMESTAMP, last_error_class = 'timeout', last_error_detail = 'ambiguous' WHERE id = $1")
            .bind(p_id)
            .execute(p.pool())
            .await
            .unwrap();
        let res = p
            .settle_unknown_part(
                comp_b,
                del_id,
                DeliveryPartId::new(p_id),
                ChatReconcileOutcome::ConfirmedNotApplied,
                crate::transport::chat_kit::ReconcileAuthority::ProviderStatement,
            )
            .await
            .unwrap();
        assert_eq!(res, expected);
    }

    // Case D: Canonical message ConfirmedDelivered writes `external_messages` mapping.
    let owner_b_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(comp_b)
    .bind(owner_b)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let canon_msg_id = Uuid::new_v4();
    let canon_del_id = DeliveryId::random();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, correlation_id, content_hash, audience, content_exact
           ) VALUES ($1, $2, $3, 'Canonical Reply', 'Hello Slack',
                     'outbound', 'agent', $4, decode(repeat('ab', 32), 'hex'), 'external_conversation', true)"#,
    )
    .bind(canon_msg_id)
    .bind(comp_b)
    .bind(owner_b_principal)
    .bind(Uuid::new_v4())
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO message_deliveries (
               id, company_id, channel_id, message_id, source_binding_id,
               destination_binding_id, correlation_id, transport, purpose,
               idempotency_key, status, max_attempts, message_audience,
               last_error_class, last_error_detail
           ) VALUES ($1, $2, $3, $4, $5, $5, $6, 'slack', 'workflow_reply',
                     'test:canon-ext-msg', 'outcome_unknown', 5, 'external_conversation',
                     'timeout', 'ambiguous')"#,
    )
    .bind(canon_del_id.as_uuid())
    .bind(comp_b)
    .bind(desk_b.id)
    .bind(canon_msg_id)
    .bind(bind_b.id.as_uuid())
    .bind(Uuid::new_v4())
    .execute(p.pool())
    .await
    .unwrap();
    let canon_part_id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO message_delivery_parts (
               id, company_id, delivery_id, part_index, part_key, payload,
               status, content_digest, request_started_at, last_error_class, last_error_detail
           ) VALUES ($1, $2, $3, 0, 'part:0', '{"transport":"slack","version":1,"body":{}}'::jsonb,
                     'outcome_unknown', 'digest-canon', CURRENT_TIMESTAMP, 'timeout', 'ambiguous')"#,
    )
    .bind(canon_part_id)
    .bind(comp_b)
    .bind(canon_del_id.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    let canon_settled = p
        .settle_unknown_part(
            comp_b,
            canon_del_id,
            DeliveryPartId::new(canon_part_id),
            ChatReconcileOutcome::ConfirmedDelivered {
                provider_key: Some(ExternalMessageKey::parse("1700000888.000100").unwrap()),
            },
            crate::transport::chat_kit::ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap();
    assert_eq!(canon_settled, ChatReconcileSettlement::Delivered);
    let mapped_msg: Option<Uuid> = sqlx::query_scalar(
        "SELECT message_id FROM external_messages WHERE company_id = $1 AND binding_id = $2 AND external_message_key = $3",
    )
    .bind(comp_b)
    .bind(bind_b.id.as_uuid())
    .bind("1700000888.000100")
    .fetch_optional(p.pool())
    .await
    .unwrap();
    assert_eq!(mapped_msg, Some(canon_msg_id));

    // ChatHttpClient: enforces guarded_http policy & classifies 429/401/multiline-502 accurately.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let origin_str = format!("http://127.0.0.1:{}", addr.port());
    let server = tokio::spawn(async move {
        let app = Router::new()
            .route(
                "/rate-limit",
                post(|| async {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        [("retry-after", "12")],
                        "slow down",
                    )
                }),
            )
            .route(
                "/auth-fail",
                post(|| async { (StatusCode::UNAUTHORIZED, "bad token") }),
            )
            .route(
                "/server-err",
                post(|| async {
                    (
                        StatusCode::BAD_GATEWAY,
                        "<html>\r\n\t<body>502 Bad Gateway\nUpstream fault</body>\r\n</html>",
                    )
                }),
            );
        let _ = axum::serve(listener, app).await;
    });

    // Empty private allowlist refuses 127.0.0.1 before any request leaves the process.
    let strict_client = ChatHttpClient::new(HttpDestinationPolicy::default());
    let origin = HttpOrigin::parse(&origin_str).unwrap();
    let blocked = strict_client
        .send(ChatHttpRequest {
            origin: origin.clone(),
            method: HttpMethod::Post,
            path: HttpPath::parse("/rate-limit").unwrap(),
            headers: BTreeMap::new(),
            bearer_token: None,
            json_body: Some(json!({"ok": true})),
        })
        .await
        .unwrap_err();
    assert!(matches!(blocked, ChatHttpError::PolicyRefused { .. }));

    // Explicitly allowing the local test origin exercises real HTTP classification.
    let allowed_client =
        ChatHttpClient::new(HttpDestinationPolicy::new([origin_str.clone()]).unwrap());
    let rl = allowed_client
        .send(ChatHttpRequest {
            origin: origin.clone(),
            method: HttpMethod::Post,
            path: HttpPath::parse("/rate-limit").unwrap(),
            headers: BTreeMap::new(),
            bearer_token: None,
            json_body: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(
        rl,
        ChatHttpError::RateLimited { retry_after, .. } if retry_after == Duration::from_secs(12)
    ));
    let auth_err = allowed_client
        .send(ChatHttpRequest {
            origin: origin.clone(),
            method: HttpMethod::Post,
            path: HttpPath::parse("/auth-fail").unwrap(),
            headers: BTreeMap::new(),
            bearer_token: None,
            json_body: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(
        auth_err.into_provider_outcome(),
        ProviderSendOutcome::Terminal {
            class: FailureClass::Authentication,
            ..
        }
    ));
    let srv_err = allowed_client
        .send(ChatHttpRequest {
            origin,
            method: HttpMethod::Post,
            path: HttpPath::parse("/server-err").unwrap(),
            headers: BTreeMap::new(),
            bearer_token: None,
            json_body: None,
        })
        .await
        .unwrap_err();
    let srv_outcome = srv_err.into_provider_outcome();
    assert!(matches!(
        &srv_outcome,
        ProviderSendOutcome::OutcomeUnknown {
            class: FailureClass::ProviderFault,
            detail,
        } if !detail.as_str().chars().any(char::is_control)
    ));
    server.abort();
}

struct JsonCallbackDecoder(TransportKind);

#[async_trait]
impl InboundEventDecoder for JsonCallbackDecoder {
    fn transport(&self) -> TransportKind {
        self.0
    }

    async fn decode(&self, event: &InboundEventRecord) -> InboundEventDecodeOutcome {
        let cb: InteractiveCallback = serde_json::from_slice(event.payload.as_bytes()).unwrap();
        InboundEventDecodeOutcome::InteractiveCallback(Box::new(cb))
    }
}

struct UnusedCommitter;

#[async_trait]
impl InboundMessageCommitter for UnusedCommitter {
    async fn authenticate_internal_relay(
        &self,
        _: &crate::transport::InternalRelayMail<'_>,
    ) -> AppResult<Option<crate::transport::AuthenticatedRelaySource>> {
        unreachable!()
    }
    async fn relay_target_admits(
        &self,
        _: Uuid,
        _: crate::entities::transport::PrincipalId,
        _: Option<Uuid>,
        _: AddressTarget,
    ) -> AppResult<bool> {
        unreachable!()
    }
    async fn relay_target_allowance(
        &self,
        _: Uuid,
        _: crate::entities::transport::PrincipalId,
        _: Option<Uuid>,
        _: AddressTarget,
    ) -> AppResult<Option<crate::entities::access_level::AccessLevel>> {
        unreachable!()
    }
    async fn commit_inbound(
        &self,
        _: crate::transport::InboundCommitRequest,
    ) -> AppResult<crate::transport::InboundCommitOutcome> {
        unreachable!()
    }
}

#[tokio::test]
async fn chat_kit_interactivity_unlinked_inactive_stale_and_competing_claimants() {
    let f = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let view = f.park().await;
    let p = f.persistence();
    let company_id = f.scope.company.as_uuid();
    let owner_id = f.admission.binding.target.actor.user_id();

    let desk = create_channel(
        p,
        company_id,
        ChannelWrite {
            name: "Approvals".into(),
            slug: format!("approvals-{}", Uuid::new_v4().simple()),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();

    // Two active bindings (Slack + Teams) and one paused Slack binding.
    let slack_inst = install_chat(p, company_id, owner_id, TransportKind::Slack).await;
    let teams_inst = install_chat(p, company_id, owner_id, TransportKind::MicrosoftTeams).await;
    let slack_bind = bind_chat_desk(p, company_id, desk.id, owner_id, &slack_inst, "C-LIVE").await;
    let teams_bind =
        bind_chat_desk(p, company_id, desk.id, owner_id, &teams_inst, "19:live@t").await;
    let paused_bind =
        bind_chat_desk(p, company_id, desk.id, owner_id, &slack_inst, "C-PAUSED").await;

    let prompt_id = InteractivePromptId::random();
    let decision_binding = InteractiveDecisionBinding::parse(
        view.decision.0,
        view.revision,
        view.artifact_digest.clone(),
    )
    .unwrap();
    for (bind, msg_key) in [
        (&slack_bind, "1700000100.000100"),
        (&teams_bind, "teams-act-100"),
        (&paused_bind, "1700000100.000200"),
    ] {
        p.record_prompt_delivery(NewInteractivePromptDelivery {
            company_id,
            prompt_id,
            binding_id: bind.id,
            transport: bind.transport,
            prompt_kind: InteractivePromptKind::HumanDecision,
            decision_binding: Some(decision_binding.clone()),
            external_thread_key: None,
            external_message_key: ExternalMessageKey::parse(msg_key).unwrap(),
        })
        .await
        .unwrap();
    }

    // Pause `paused_bind` after posting to verify inactive binding refusal & fan-out exclusion.
    p.set_binding_status(BindingStatusChange {
        company_id,
        binding_id: paused_bind.id,
        status: BindingStatus::Paused,
        reason: None,
        actor: CreationProvenance::user(owner_id),
    })
    .await
    .unwrap();

    // Link reviewer 0 on Slack (verified), reviewer 1 on Teams (verified),
    // an unlinked observed identity on Slack, and a non-reviewer linked member on Slack.
    let rev0_slack = QualifiedIdentity::new(
        TransportKind::Slack,
        IdentityNamespace::parse(slack_inst.external_tenant_key.as_str()).unwrap(),
        IdentitySubject::parse("U-REV0").unwrap(),
    );
    let rev1_teams = QualifiedIdentity::new(
        TransportKind::MicrosoftTeams,
        IdentityNamespace::parse(teams_inst.external_tenant_key.as_str()).unwrap(),
        IdentitySubject::parse("aad-rev1").unwrap(),
    );
    let observed_slack = QualifiedIdentity::new(
        TransportKind::Slack,
        IdentityNamespace::parse(slack_inst.external_tenant_key.as_str()).unwrap(),
        IdentitySubject::parse("U-UNLINKED").unwrap(),
    );
    let bystander_slack = QualifiedIdentity::new(
        TransportKind::Slack,
        IdentityNamespace::parse(slack_inst.external_tenant_key.as_str()).unwrap(),
        IdentitySubject::parse("U-BYSTANDER").unwrap(),
    );

    link_verified_identity(p, company_id, f.principals[0], &rev0_slack, "verified").await;
    link_verified_identity(p, company_id, f.principals[1], &rev1_teams, "verified").await;
    // Observed-only identity must NOT satisfy explicit link check!
    link_verified_identity(p, company_id, f.principals[0], &observed_slack, "observed").await;
    let bystander_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company_id)
    .bind(owner_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    link_verified_identity(
        p,
        company_id,
        bystander_principal,
        &bystander_slack,
        "verified",
    )
    .await;

    let router = Arc::new(InteractiveCallbackRouter::new(Arc::new(p.clone())));

    // 1. Paused binding is refused + audited without settling.
    let paused_res = router
        .process_direct(&InteractiveCallback {
            company_id,
            installation_id: Some(slack_inst.id),
            actor_identity: rev0_slack.clone(),
            binding_id: paused_bind.id,
            external_message_key: ExternalMessageKey::parse("1700000100.000200").unwrap(),
            prompt_id,
            action_id: "accept".into(),
            note: None,
            callback_correlation_id: "cb-paused".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        paused_res,
        InteractiveCallbackExecution::Completed(InteractiveCallbackOutcome::InactiveBinding)
    );

    // 2. Unlinked (observed-only) provider user is refused with hint + audited.
    let unlinked_res = router
        .process_direct(&InteractiveCallback {
            company_id,
            installation_id: Some(slack_inst.id),
            actor_identity: observed_slack,
            binding_id: slack_bind.id,
            external_message_key: ExternalMessageKey::parse("1700000100.000100").unwrap(),
            prompt_id,
            action_id: "accept".into(),
            note: None,
            callback_correlation_id: "cb-unlinked".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        unlinked_res,
        InteractiveCallbackExecution::Completed(InteractiveCallbackOutcome::UnlinkedActor {
            hint: UNLINKED_ACTOR_APPROVAL_HINT,
        })
    );

    // 3. Linked non-reviewer company member is refused + audited.
    let unauth_res = router
        .process_direct(&InteractiveCallback {
            company_id,
            installation_id: Some(slack_inst.id),
            actor_identity: bystander_slack,
            binding_id: slack_bind.id,
            external_message_key: ExternalMessageKey::parse("1700000100.000100").unwrap(),
            prompt_id,
            action_id: "accept".into(),
            note: None,
            callback_correlation_id: "cb-unauth".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        unauth_res,
        InteractiveCallbackExecution::Completed(InteractiveCallbackOutcome::UnauthorizedActor)
    );

    // 3b. Stale revision/artifact is refused (`StalePrompt`) + audited without settling.
    let stale_prompt = InteractivePromptId::random();
    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id: stale_prompt,
        binding_id: slack_bind.id,
        transport: TransportKind::Slack,
        prompt_kind: InteractivePromptKind::HumanDecision,
        decision_binding: Some(
            InteractiveDecisionBinding::parse(
                view.decision.0,
                view.revision + 99,
                view.artifact_digest.clone(),
            )
            .unwrap(),
        ),
        external_thread_key: None,
        external_message_key: ExternalMessageKey::parse("1700000150.000100").unwrap(),
    })
    .await
    .unwrap();
    let stale_res = router
        .process_direct(&InteractiveCallback {
            company_id,
            installation_id: Some(slack_inst.id),
            actor_identity: rev0_slack.clone(),
            binding_id: slack_bind.id,
            external_message_key: ExternalMessageKey::parse("1700000150.000100").unwrap(),
            prompt_id: stale_prompt,
            action_id: "accept".into(),
            note: None,
            callback_correlation_id: "cb-stale".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        stale_res,
        InteractiveCallbackExecution::Completed(InteractiveCallbackOutcome::StalePrompt)
    );

    // 4. Lost ExecutionLease rolls back cleanly without settling the decision!
    let fake_lease = crate::transport::ExecutionLease {
        row: InboundEventId::random(),
        execution: crate::transport::ExecutionId::random(),
        owner: crate::transport::WorkerId::random(),
        expires_at: Utc::now() + chrono::Duration::seconds(60),
    };
    let lost_res = router
        .process_claimed(
            &InteractiveCallback {
                company_id,
                installation_id: Some(slack_inst.id),
                actor_identity: rev0_slack.clone(),
                binding_id: slack_bind.id,
                external_message_key: ExternalMessageKey::parse("1700000100.000100").unwrap(),
                prompt_id,
                action_id: "accept".into(),
                note: None,
                callback_correlation_id: "cb-lost-lease".into(),
            },
            Some(slack_inst.id),
            &fake_lease,
        )
        .await
        .unwrap();
    assert_eq!(lost_res, InteractiveCallbackExecution::LeaseLost);
    let still_open: Option<String> = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(view.decision.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(
        still_open.is_none(),
        "lost lease must roll back decision settlement"
    );

    // 5. ConnectAppCard branch acknowledges cleanly without touching workflow_decisions.
    let connect_prompt = InteractivePromptId::random();
    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id: connect_prompt,
        binding_id: slack_bind.id,
        transport: TransportKind::Slack,
        prompt_kind: InteractivePromptKind::ConnectAppCard,
        decision_binding: None,
        external_thread_key: None,
        external_message_key: ExternalMessageKey::parse("1700000199.000100").unwrap(),
    })
    .await
    .unwrap();
    let connect_res = router
        .process_direct(&InteractiveCallback {
            company_id,
            installation_id: Some(slack_inst.id),
            actor_identity: rev0_slack.clone(),
            binding_id: slack_bind.id,
            external_message_key: ExternalMessageKey::parse("1700000199.000100").unwrap(),
            prompt_id: connect_prompt,
            action_id: "connect_hubspot".into(),
            note: None,
            callback_correlation_id: "cb-connect".into(),
        })
        .await
        .unwrap();
    assert!(matches!(
        connect_res,
        InteractiveCallbackExecution::Completed(
            InteractiveCallbackOutcome::ConnectAppAcknowledged { .. }
        )
    ));

    // 6. Competing claimants: reviewer 0 (Slack) and reviewer 1 (Teams) race simultaneously on
    //    `Barrier::new(2)` to settle the same `decision.human` step!
    let barrier = Arc::new(Barrier::new(2));
    let cb_left = InteractiveCallback {
        company_id,
        installation_id: Some(slack_inst.id),
        actor_identity: rev0_slack.clone(),
        binding_id: slack_bind.id,
        external_message_key: ExternalMessageKey::parse("1700000100.000100").unwrap(),
        prompt_id,
        action_id: "accept".into(),
        note: Some("Approved from Slack".into()),
        callback_correlation_id: "cb-race-slack".into(),
    };
    let cb_right = InteractiveCallback {
        company_id,
        installation_id: Some(teams_inst.id),
        actor_identity: rev1_teams,
        binding_id: teams_bind.id,
        external_message_key: ExternalMessageKey::parse("teams-act-100").unwrap(),
        prompt_id,
        action_id: "revise".into(),
        note: Some("Revise from Teams".into()),
        callback_correlation_id: "cb-race-teams".into(),
    };
    let r_left = router.clone();
    let b_left = barrier.clone();
    let r_right = router.clone();
    let b_right = barrier.clone();
    let (res_left, res_right) = tokio::join!(
        async move {
            b_left.wait().await;
            r_left.process_direct(&cb_left).await.unwrap()
        },
        async move {
            b_right.wait().await;
            r_right.process_direct(&cb_right).await.unwrap()
        }
    );

    let results = [res_left, res_right];
    let settled_count = results
        .iter()
        .filter(|r| {
            matches!(
                r,
                InteractiveCallbackExecution::Completed(InteractiveCallbackOutcome::Settled {
                    wake_workflow: true,
                    refresh_enqueued: 2,
                    ..
                })
            )
        })
        .count();
    let already_count = results
        .iter()
        .filter(|r| {
            matches!(
                r,
                InteractiveCallbackExecution::Completed(
                    InteractiveCallbackOutcome::AlreadySettled { summary, .. }
                ) if summary.starts_with("Already decided (")
            )
        })
        .count();
    assert_eq!(
        settled_count, 1,
        "exactly one racer must settle: {results:?}"
    );
    assert_eq!(
        already_count, 1,
        "loser must get deterministic AlreadySettled: {results:?}"
    );

    // Winner's canonical settled_summary must not be overwritten by the loser's AlreadySettled callback.
    let summaries: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT settled_summary FROM interactive_prompt_deliveries WHERE company_id = $1 AND prompt_id = $2",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(summaries.len(), 3);
    for summary in &summaries {
        let text = summary.as_deref().expect("settled_summary set");
        assert!(
            !text.starts_with("Already decided"),
            "loser must not overwrite winner's canonical settled_summary: {text:?}"
        );
    }

    // Verify append-only interactive_callback_audits contains every expected outcome and ZERO row
    // for the rolled-back LeaseLost attempt.
    let audit_rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT callback_correlation_id, outcome FROM interactive_callback_audits WHERE company_id = $1",
    )
    .bind(company_id)
    .fetch_all(p.pool())
    .await
    .unwrap();
    let audit_map: std::collections::HashMap<String, String> = audit_rows.into_iter().collect();
    assert_eq!(
        audit_map.get("cb-paused").map(String::as_str),
        Some("inactive_binding")
    );
    assert_eq!(
        audit_map.get("cb-unlinked").map(String::as_str),
        Some("unlinked_actor")
    );
    assert_eq!(
        audit_map.get("cb-unauth").map(String::as_str),
        Some("unauthorized_actor")
    );
    assert_eq!(
        audit_map.get("cb-stale").map(String::as_str),
        Some("stale_prompt")
    );
    assert_eq!(
        audit_map.get("cb-connect").map(String::as_str),
        Some("connect_app_acknowledged")
    );
    assert!(
        !audit_map.contains_key("cb-lost-lease"),
        "rolled-back LeaseLost must leave zero audit rows"
    );
    let race_outcomes: Vec<&str> = ["cb-race-slack", "cb-race-teams"]
        .iter()
        .map(|k| audit_map.get(*k).expect("race audit row").as_str())
        .collect();
    assert!(race_outcomes.contains(&"settled"));
    assert!(race_outcomes.contains(&"already_settled"));

    // Card-refresh deliveries enqueued ONLY for the 2 active bindings (paused_bind excluded)
    // and claimable by DeliveryQueue with sending_company() == Some(company_id).
    let claimed = p
        .claim_deliveries(
            crate::transport::WorkerId::random(),
            Duration::from_secs(60),
            20,
        )
        .await
        .unwrap();
    let refresh_rows: Vec<_> = claimed
        .iter()
        .filter(|d| d.record.binding_notification.is_some())
        .collect();
    assert_eq!(refresh_rows.len(), 2);
    for row in &refresh_rows {
        assert_eq!(row.record.sending_company(), Some(company_id));
        let dest = row
            .record
            .binding_notification
            .unwrap()
            .destination_binding_id;
        assert_ne!(
            dest, paused_bind.id,
            "paused binding must not receive card refresh"
        );
    }

    // 7. Worker-level fence check via InboundEventWorker: mismatched company_id in decoded
    //    callback is dead-lettered without touching the decision or callback store.
    let bad_cb = InteractiveCallback {
        company_id: Uuid::new_v4(), // forged foreign company
        installation_id: Some(slack_inst.id),
        actor_identity: rev0_slack,
        binding_id: slack_bind.id,
        external_message_key: ExternalMessageKey::parse("1700000100.000100").unwrap(),
        prompt_id,
        action_id: "accept".into(),
        note: None,
        callback_correlation_id: "cb-forged".into(),
    };
    let stored = p
        .store_authenticated(AuthenticatedInboundEvent {
            company_id,
            installation_id: Some(slack_inst.id),
            transport: TransportKind::Slack,
            external_event_key: ExternalEventKey::parse("EvForgedCb1").unwrap(),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            payload: InboundEventPayload::parse(serde_json::to_vec(&bad_cb).unwrap()).unwrap(),
            content_type: Some(InboundContentType::parse("application/json").unwrap()),
            safe_header_facts: SafeHeaderFacts::parse(BTreeMap::new()).unwrap(),
            received_at: Utc::now(),
        })
        .await
        .unwrap();
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(JsonCallbackDecoder(TransportKind::Slack)))
            .unwrap(),
    );
    let worker = Arc::new(
        InboundEventWorker::new(
            Arc::new(p.clone()),
            Arc::new(UnusedCommitter),
            decoders,
            InboundEventWakeups::new(),
        )
        .with_interactive_callbacks(router),
    );
    let (stop_tx, stop_rx) = broadcast::channel(1);
    let handle = tokio::spawn(worker.run(stop_rx));
    // Wait briefly until the single event transitions to dead_letter.
    let mut final_status = String::new();
    for _ in 0..40 {
        final_status = sqlx::query_scalar("SELECT status FROM inbound_events WHERE id = $1")
            .bind(stored.event_id().as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
        if final_status == "dead_letter" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        final_status, "dead_letter",
        "forged cross-company callback must be terminally refused by InboundEventWorker"
    );

    // 8. A click that lands before its prompt is recorded is retried once before it is
    //    answered "no longer open" (fix-review 2.4): the first attempt leaves no audit row and
    //    goes back to the inbox; the second settles as `prompt_not_found`.
    let early_cb = InteractiveCallback {
        company_id,
        installation_id: Some(slack_inst.id),
        actor_identity: QualifiedIdentity::new(
            TransportKind::Slack,
            IdentityNamespace::parse(slack_inst.external_tenant_key.as_str()).unwrap(),
            IdentitySubject::parse("U-EARLY").unwrap(),
        ),
        binding_id: slack_bind.id,
        external_message_key: ExternalMessageKey::parse("1700000300.000100").unwrap(),
        prompt_id: InteractivePromptId::random(),
        action_id: "accept".into(),
        note: None,
        callback_correlation_id: "cb-early".into(),
    };
    let early = p
        .store_authenticated(AuthenticatedInboundEvent {
            company_id,
            installation_id: Some(slack_inst.id),
            transport: TransportKind::Slack,
            external_event_key: ExternalEventKey::parse("EvEarlyCb1").unwrap(),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            payload: InboundEventPayload::parse(serde_json::to_vec(&early_cb).unwrap()).unwrap(),
            content_type: Some(InboundContentType::parse("application/json").unwrap()),
            safe_header_facts: SafeHeaderFacts::parse(BTreeMap::new()).unwrap(),
            received_at: Utc::now(),
        })
        .await
        .unwrap();
    let early_state = async || -> (String, i32, i64) {
        let (status, attempts): (String, i32) =
            sqlx::query_as("SELECT status, attempt_count FROM inbound_events WHERE id = $1")
                .bind(early.event_id().as_uuid())
                .fetch_one(p.pool())
                .await
                .unwrap();
        let audits: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM interactive_callback_audits \
              WHERE company_id = $1 AND callback_correlation_id = 'cb-early' \
                AND outcome = 'prompt_not_found'",
        )
        .bind(company_id)
        .fetch_one(p.pool())
        .await
        .unwrap();
        (status, attempts, audits)
    };
    let mut seen = early_state().await;
    for _ in 0..200 {
        seen = early_state().await;
        if seen.0 == "retryable" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        seen,
        ("retryable".to_string(), 1, 0),
        "first attempt retries"
    );
    sqlx::query("UPDATE inbound_events SET available_at = CURRENT_TIMESTAMP WHERE id = $1")
        .bind(early.event_id().as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    for _ in 0..200 {
        seen = early_state().await;
        if seen.0 == "completed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        seen,
        ("completed".to_string(), 1, 1),
        "second attempt answers"
    );
    let _ = stop_tx.send(());
    let _ = handle.await;
}

/// A stand-in engine for the sweep: answers every probe with `outcome`, and says whether its
/// transport has a history to probe at all.
struct ScriptedProber {
    transport: TransportKind,
    probes_history: bool,
    outcome: ChatReconcileOutcome,
    probes: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl crate::transport::chat_kit::UnknownPartProber for ScriptedProber {
    fn transport(&self) -> TransportKind {
        self.transport
    }

    fn probes_history(&self) -> bool {
        self.probes_history
    }

    async fn probe(
        &self,
        _: &crate::transport::DeliveryRecord,
        _: &crate::transport::StoredPart,
    ) -> ChatReconcileOutcome {
        self.probes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.outcome.clone()
    }
}

/// Finding 01 #6: the reconcile sweep leases due `outcome_unknown` chat parts disjointly,
/// settles a part only under its own live lease, yields to a provider's receipt, backs off on
/// an inconclusive probe, and never probes a transport without history (it waits for the
/// receipt window instead, so a late receipt still settles the part).
#[tokio::test]
async fn chat_reconcile_sweep_claims_disjointly_fences_settlement_and_yields_to_receipts() {
    use crate::transport::chat_kit::{ChatReconcileQueue, ChatReconcileWorker, ReconcileAuthority};
    let f = Fixture::new().await;
    let p = &f.persistence;
    let company = f.target.company.as_uuid();
    let owner = f.target.actor.user_id();
    let desk = create_channel(
        p,
        company,
        ChannelWrite {
            name: "Sweep desk".into(),
            slug: format!("sweep-{}", Uuid::new_v4().simple()),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let slack = install_chat(p, company, owner, TransportKind::Slack).await;
    let slack_binding = bind_chat_desk(p, company, desk.id, owner, &slack, "CSWEEP").await;
    let whatsapp = install_chat(p, company, owner, TransportKind::WhatsApp).await;
    let whatsapp_binding = bind_chat_desk(p, company, desk.id, owner, &whatsapp, "15550001").await;

    // One single-part delivery whose part is `outcome_unknown`, its schedule backdated so the
    // global claim takes it first.
    let unknown = |transport: TransportKind, binding: &ChannelBinding, inst: InstallationId| {
        let binding_id = binding.id;
        async move {
            let delivery = DeliveryId::random();
            let key = format!("sweep-{}", Uuid::new_v4().simple());
            let payload = InteractiveCardRefreshPayload {
                prompt_id: InteractivePromptId::random(),
                binding_id,
                installation_id: Some(inst),
                external_thread_key: None,
                external_message_key: ExternalMessageKey::parse(&key).unwrap(),
                status: crate::entities::transport::InteractivePromptDeliveryStatus::Updated,
                settled_summary: "Approved".into(),
            };
            let part = RenderedPart {
                index: PartIndex::new(0),
                key: PartKey::parse("part:0").unwrap(),
                payload: TransportPayload::encode(
                    transport,
                    CHAT_CARD_REFRESH_PAYLOAD_VERSION,
                    &payload,
                )
                .unwrap(),
                digest: ContentDigest::sha256_of(key.as_bytes()),
            };
            let mut tx = p.pool().begin().await.unwrap();
            insert_binding_notification_delivery_on(
                &mut tx,
                &NewBindingNotificationDelivery {
                    id: delivery,
                    company_id: company,
                    target: AddressTarget::Desk(desk.id),
                    destination_binding_id: binding_id,
                    correlation_id: crate::entities::correlation::CorrelationId::new(),
                    transport,
                    idempotency_key: DeliveryKey::parse(format!("test:{key}")).unwrap(),
                    max_attempts: MAX_DELIVERY_ATTEMPTS,
                    parts: NewDelivery::frozen_parts(vec![part]).unwrap(),
                },
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
            sqlx::query(
                "UPDATE message_deliveries SET status = 'outcome_unknown', \
                 last_error_class = 'timeout', last_error_detail = 'ambiguous' WHERE id = $1",
            )
            .bind(delivery.as_uuid())
            .execute(p.pool())
            .await
            .unwrap();
            let part_id: Uuid = sqlx::query_scalar(
                "UPDATE message_delivery_parts SET status = 'outcome_unknown', \
                 request_started_at = clock_timestamp() - interval '1 minute', \
                 last_error_class = 'timeout', last_error_detail = 'ambiguous' \
                 WHERE delivery_id = $1 RETURNING id",
            )
            .bind(delivery.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
            // The schedule trigger scheduled it on entry; pull it forward.
            let scheduled: bool = sqlx::query_scalar(
                "SELECT next_reconcile_at > clock_timestamp() FROM message_delivery_parts \
                 WHERE id = $1",
            )
            .bind(part_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
            assert!(scheduled, "entering outcome_unknown schedules the part");
            sqlx::query(
                "UPDATE message_delivery_parts \
                    SET next_reconcile_at = timestamptz '2000-01-01' WHERE id = $1",
            )
            .bind(part_id)
            .execute(p.pool())
            .await
            .unwrap();
            (delivery, DeliveryPartId::new(part_id))
        }
    };
    let state = |part: DeliveryPartId| async move {
        sqlx::query_as::<_, (String, i32, Option<Uuid>, bool)>(
            "SELECT status, reconcile_attempts, reconcile_lease_owner, \
                    COALESCE(next_reconcile_at > clock_timestamp(), false) \
               FROM message_delivery_parts WHERE id = $1",
        )
        .bind(part.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap()
    };
    let lease = std::time::Duration::from_secs(300);

    // 1. Competing claimants take disjoint parts.
    let mine = [
        unknown(TransportKind::Slack, &slack_binding, slack.id).await,
        unknown(TransportKind::Slack, &slack_binding, slack.id).await,
        unknown(TransportKind::Slack, &slack_binding, slack.id).await,
    ];
    let barrier = Arc::new(Barrier::new(2));
    let claim = |owner: Uuid| {
        let barrier = barrier.clone();
        let p = p.clone();
        async move {
            barrier.wait().await;
            p.claim_unknown_parts(owner, 2, lease).await.unwrap()
        }
    };
    // The fixture owns its database, so these parts are every due part there is.
    let (sweeper_a, sweeper_b) = (Uuid::new_v4(), Uuid::new_v4());
    let (claimed_a, claimed_b) = tokio::join!(claim(sweeper_a), claim(sweeper_b));
    assert_eq!(
        claimed_a.len() + claimed_b.len(),
        mine.len(),
        "the two claims took the due parts between them, once each"
    );
    let ids = |claimed: &[crate::transport::chat_kit::ClaimedUnknownPart]| {
        claimed.iter().map(|c| c.part.id).collect::<Vec<_>>()
    };
    let (ids_a, ids_b) = (ids(&claimed_a), ids(&claimed_b));
    assert!(
        ids_a.iter().all(|id| !ids_b.contains(id)),
        "claims are disjoint"
    );
    for (_, part) in &mine {
        assert!(
            ids_a.contains(part) || ids_b.contains(part),
            "every due part was claimed by one sweeper"
        );
    }
    let (first_delivery, first) = mine[0];
    let holder = if ids_a.contains(&first) {
        sweeper_a
    } else {
        sweeper_b
    };
    let stranger = if holder == sweeper_a {
        sweeper_b
    } else {
        sweeper_a
    };

    // 2. Only the lease holder's probe settles; a stranger's changes nothing.
    assert_eq!(
        p.settle_unknown_part(
            company,
            first_delivery,
            first,
            ChatReconcileOutcome::StillUnknown,
            ReconcileAuthority::Sweep { owner: stranger },
        )
        .await
        .unwrap(),
        ChatReconcileSettlement::LeaseLost
    );
    assert_eq!(state(first).await.1, 0, "a refused settle changes nothing");
    // The holder's inconclusive probe backs off and gives the part back.
    assert_eq!(
        p.settle_unknown_part(
            company,
            first_delivery,
            first,
            ChatReconcileOutcome::StillUnknown,
            ReconcileAuthority::Sweep { owner: holder },
        )
        .await
        .unwrap(),
        ChatReconcileSettlement::StillUnknown { probes_used: 1 }
    );
    let (status, attempts, lease_owner, later) = state(first).await;
    assert_eq!(
        (status.as_str(), attempts, lease_owner, later),
        ("outcome_unknown", 1, None, true)
    );

    // 3. A provider receipt settles a part a sweeper holds; the sweeper's later probe is refused.
    let (second_delivery, second) = mine[1];
    let second_holder = if ids_a.contains(&second) {
        sweeper_a
    } else {
        sweeper_b
    };
    assert_eq!(
        p.settle_unknown_part(
            company,
            second_delivery,
            second,
            ChatReconcileOutcome::ConfirmedDelivered { provider_key: None },
            ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap(),
        ChatReconcileSettlement::Delivered
    );
    let (status, _, lease_owner, scheduled) = state(second).await;
    assert_eq!(
        (status.as_str(), lease_owner, scheduled),
        ("delivered", None, false)
    );
    assert_eq!(
        p.settle_unknown_part(
            company,
            second_delivery,
            second,
            ChatReconcileOutcome::ConfirmedNotApplied,
            ReconcileAuthority::Sweep {
                owner: second_holder
            },
        )
        .await
        .unwrap(),
        ChatReconcileSettlement::NotOutcomeUnknown
    );
    assert_eq!(
        state(second).await.0,
        "delivered",
        "the receipt's answer stands"
    );

    // 4. A lapsed lease is lost: the holder can no longer settle.
    let (third_delivery, third) = mine[2];
    let third_holder = if ids_a.contains(&third) {
        sweeper_a
    } else {
        sweeper_b
    };
    sqlx::query(
        "UPDATE message_delivery_parts \
            SET reconcile_lease_until = clock_timestamp() - interval '1 second' WHERE id = $1",
    )
    .bind(third.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(
        p.settle_unknown_part(
            company,
            third_delivery,
            third,
            ChatReconcileOutcome::ConfirmedNotApplied,
            ReconcileAuthority::Sweep {
                owner: third_holder
            },
        )
        .await
        .unwrap(),
        ChatReconcileSettlement::LeaseLost
    );

    // 5. The worker end to end: it claims the lapsed part again and settles it delivered.
    let delivered_prober = Arc::new(ScriptedProber {
        transport: TransportKind::Slack,
        probes_history: true,
        outcome: ChatReconcileOutcome::ConfirmedDelivered { provider_key: None },
        probes: std::sync::atomic::AtomicUsize::new(0),
    });
    let worker = ChatReconcileWorker::new(
        Arc::new(p.clone()),
        Arc::new(p.clone()),
        vec![delivered_prober.clone()],
    );
    sqlx::query(
        "UPDATE message_delivery_parts SET next_reconcile_at = timestamptz '2000-01-01' \
          WHERE id = $1",
    )
    .bind(third.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    worker.sweep_once().await.unwrap();
    assert_eq!(state(third).await.0, "delivered");

    // 6. A transport with no history probe is never probed: the sweep waits out the receipt
    //    window without counting attempts, and a late receipt still settles it.
    let (wa_delivery, wa_part) =
        unknown(TransportKind::WhatsApp, &whatsapp_binding, whatsapp.id).await;
    let silent_prober = Arc::new(ScriptedProber {
        transport: TransportKind::WhatsApp,
        probes_history: false,
        outcome: ChatReconcileOutcome::StillUnknown,
        probes: std::sync::atomic::AtomicUsize::new(0),
    });
    let wa_worker = ChatReconcileWorker::new(
        Arc::new(p.clone()),
        Arc::new(p.clone()),
        vec![silent_prober.clone(), delivered_prober.clone()],
    );
    for _ in 0..5 {
        sqlx::query(
            "UPDATE message_delivery_parts SET next_reconcile_at = timestamptz '2000-01-01' \
              WHERE id = $1",
        )
        .bind(wa_part.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
        wa_worker.sweep_once().await.unwrap();
    }
    let (status, attempts, lease_owner, deferred) = state(wa_part).await;
    assert_eq!(
        (status.as_str(), attempts, lease_owner, deferred),
        ("outcome_unknown", 0, None, true),
        "deferred to the receipt window, never counted"
    );
    assert_eq!(
        silent_prober
            .probes
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(
        p.settle_unknown_part(
            company,
            wa_delivery,
            wa_part,
            ChatReconcileOutcome::ConfirmedDelivered { provider_key: None },
            ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap(),
        ChatReconcileSettlement::Delivered
    );
    // Past the window with no receipt, the sweep dead-letters for a person.
    let (late_delivery, late_part) =
        unknown(TransportKind::WhatsApp, &whatsapp_binding, whatsapp.id).await;
    sqlx::query(
        "UPDATE message_delivery_parts \
            SET request_started_at = clock_timestamp() - interval '25 hours' WHERE id = $1",
    )
    .bind(late_part.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    wa_worker.sweep_once().await.unwrap();
    assert_eq!(state(late_part).await.0, "dead");
    let _ = late_delivery;
}

/// fix-review 2.4: a reviewer decides on the web while another clicks the chat card. Exactly one
/// settles the decision. When the web wins, the click is told it was already decided and the
/// card is refreshed; when the click wins, the web submit is refused.
#[tokio::test]
async fn chat_kit_web_decision_and_chat_click_race_settles_once() {
    let f = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let view = f.park().await;
    let p = f.persistence();
    let company_id = f.scope.company.as_uuid();
    let owner_id = f.admission.binding.target.actor.user_id();
    let desk = create_channel(
        p,
        company_id,
        ChannelWrite {
            name: "Race".into(),
            slug: format!("race-{}", Uuid::new_v4().simple()),
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let slack_inst = install_chat(p, company_id, owner_id, TransportKind::Slack).await;
    let slack_bind = bind_chat_desk(p, company_id, desk.id, owner_id, &slack_inst, "C-RACE").await;
    let prompt_id = InteractivePromptId::random();
    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id,
        binding_id: slack_bind.id,
        transport: TransportKind::Slack,
        prompt_kind: InteractivePromptKind::HumanDecision,
        decision_binding: Some(
            InteractiveDecisionBinding::parse(
                view.decision.0,
                view.revision,
                view.artifact_digest.clone(),
            )
            .unwrap(),
        ),
        external_thread_key: None,
        external_message_key: ExternalMessageKey::parse("1700000500.000100").unwrap(),
    })
    .await
    .unwrap();
    let rev1_slack = QualifiedIdentity::new(
        TransportKind::Slack,
        IdentityNamespace::parse(slack_inst.external_tenant_key.as_str()).unwrap(),
        IdentitySubject::parse("U-REV1-RACE").unwrap(),
    );
    link_verified_identity(p, company_id, f.principals[1], &rev1_slack, "verified").await;
    let router = Arc::new(InteractiveCallbackRouter::new(Arc::new(p.clone())));
    let click = InteractiveCallback {
        company_id,
        installation_id: Some(slack_inst.id),
        actor_identity: rev1_slack,
        binding_id: slack_bind.id,
        external_message_key: ExternalMessageKey::parse("1700000500.000100").unwrap(),
        prompt_id,
        action_id: "accept".into(),
        note: None,
        callback_correlation_id: "cb-race-web".into(),
    };
    use crate::application::workflow::decisions::WorkflowDecisions;
    let web = f.submit(&view, 0, "race-web");
    let barrier = Arc::new(Barrier::new(2));
    let (clicked, submitted) = tokio::join!(
        {
            let barrier = barrier.clone();
            let router = router.clone();
            async move {
                barrier.wait().await;
                router.process_direct(&click).await.unwrap()
            }
        },
        {
            let barrier = barrier.clone();
            let p = p.clone();
            async move {
                barrier.wait().await;
                p.submit_decision(web).await
            }
        }
    );
    let click_settled = matches!(
        clicked,
        InteractiveCallbackExecution::Completed(InteractiveCallbackOutcome::Settled { .. })
    );
    let web_applied = matches!(
        &submitted,
        Ok(submission) if submission.disposition
            == crate::application::workflow::decisions::DecisionDisposition::Applied
    );
    assert!(
        click_settled != web_applied,
        "exactly one settles: click {clicked:?}, web {submitted:?}"
    );
    if web_applied {
        assert!(
            matches!(
                clicked,
                InteractiveCallbackExecution::Completed(
                    InteractiveCallbackOutcome::AlreadySettled { refresh_enqueued, .. }
                ) if refresh_enqueued >= 1
            ),
            "the losing click is told and the card refreshed: {clicked:?}"
        );
    }
    let decided: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_decisions \
          WHERE company_id = $1 AND id = $2 AND submitted_at IS NOT NULL",
    )
    .bind(company_id)
    .bind(view.decision.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(decided, 1);
}
