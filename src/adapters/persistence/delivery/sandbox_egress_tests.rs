use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use crate::{
    adapters::protocols::email::EmailRenderer,
    application::{
        ports::sandbox::{CreateSandbox, SandboxPersistence},
        services::delivery_worker::DeliveryWorker,
    },
    domain::workflow::CompanyId,
    entities::{access_level::AccessLevel, company::SandboxKind},
    transport::{
        CanonicalContent, DeliveryContext, EmailDeliveryContext, EmailThreading,
        StandaloneDeliveryEnvelope, TransportRegistry, TransportRenderer, TransportSender,
    },
};

fn captured_mail(renderer: &EmailRenderer, company: Uuid, label: &str) -> NewStandaloneDelivery {
    let key = DeliveryKey::parse(format!("notification:sandbox-wall:{label}")).unwrap();
    let mut delivery = standalone(company, key.clone());
    let email = EmailDeliveryContext {
        from: EmailAddress::from("notifications@example.test"),
        from_name: None,
        recipient_to: EmailAddress::from("rejected-sender@example.com"),
        recipients_cc: vec![EmailAddress::from("copy@example.test")],
        threading: EmailThreading::Standalone,
        relay: None,
    };
    delivery.parts = NewDelivery::frozen_parts(
        renderer
            .render_standalone(&StandaloneDeliveryEnvelope::new(
                delivery.id,
                key,
                delivery.purpose,
                delivery.correlation_id,
                &CanonicalContent::parse("Captured subject", "Expected sandbox body").unwrap(),
                DeliveryContext::Email(email),
            ))
            .unwrap(),
    )
    .unwrap();
    delivery
}

async fn count_smtp_mail(
    socket: tokio::net::TcpStream,
    messages: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut socket = BufReader::new(socket);
    socket
        .get_mut()
        .write_all(b"220 localhost ready\r\n")
        .await?;
    let mut line = String::new();
    let mut in_data = false;
    while socket.read_line(&mut line).await? != 0 {
        if in_data {
            if line.trim_end() == "." {
                messages.fetch_add(1, Ordering::SeqCst);
                socket.get_mut().write_all(b"250 recorded\r\n").await?;
                in_data = false;
            }
        } else if line.starts_with("DATA") {
            socket
                .get_mut()
                .write_all(b"354 end with a dot\r\n")
                .await?;
            in_data = true;
        } else if line.starts_with("QUIT") {
            socket.get_mut().write_all(b"221 closing\r\n").await?;
            return Ok(());
        } else {
            socket.get_mut().write_all(b"250 localhost\r\n").await?;
        }
        line.clear();
    }
    Ok(())
}

#[tokio::test]
async fn sandbox_egress_mail_worker_captures_frozen_mail_and_keeps_production_sender_live() {
    use crate::{
        adapters::{
            persistence::{credentials::CredentialCipher, test_support::thread_use_cases},
            protocols::email::EmailSender,
            resend_api::accounts::{CompanyResendApiClients, ResendApiCompanyTransports},
            smtp::transport::LettreMailTransport,
        },
        entities::{
            company_resend_api::CompanyResendApiIntegrationWrite, value_objects::AuthservId,
        },
        infra::config::{AppConfig, ResendApiConfig},
        use_cases::company_resend_api::CompanyResendApiIntegrationStore,
    };
    use axum::{Json, Router, extract::State, routing::post};
    use serde_json::{Value, json};
    use tokio::net::TcpListener;

    let Some(database) = own_database().await else {
        return;
    };
    let p = Arc::new(PostgresPersistence::with_credential_cipher(
        database.pool.clone(),
        CredentialCipher::for_test(),
    ));
    let scoped = scope(&p).await;
    let source = &scoped.company;
    p.upsert_integration_for_user(
        source.user_id,
        source.id,
        CompanyResendApiIntegrationWrite {
            api_key: Some("fixture-resend-key".into()),
            signing_secret: Some("fixture-signing-key".into()),
            authserv_id: AuthservId::from("resend.com"),
            enabled: true,
        },
    )
    .await
    .unwrap();

    let smtp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let smtp_messages = Arc::new(AtomicUsize::new(0));
    let smtp_config = AppConfig {
        smtp_host: "127.0.0.1".into(),
        smtp_port: smtp.local_addr().unwrap().port(),
        ..AppConfig::for_test()
    };
    let smtp_transport = LettreMailTransport::from_config(&smtp_config, true)
        .await
        .unwrap();
    let smtp_sink = tokio::spawn({
        let messages = smtp_messages.clone();
        async move {
            while let Ok((socket, _)) = smtp.accept().await {
                tokio::spawn(count_smtp_mail(socket, messages.clone()));
            }
        }
    });

    let resend = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resend_config = ResendApiConfig {
        base_url: format!("http://{}", resend.local_addr().unwrap()),
        request_timeout: Duration::from_secs(3),
        ..ResendApiConfig::default()
    };
    let resend_requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let resend_app = Router::new()
        .route("/emails", post(|State(requests): State<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
            requests.lock().unwrap().push(body);
            Json(json!({"id":"fixture-resend-sent"}))
        }))
        .with_state(resend_requests.clone());
    let resend_sink = tokio::spawn(async move { axum::serve(resend, resend_app).await.unwrap() });
    let accounts = Arc::new(CompanyResendApiClients::new(p.clone(), resend_config).unwrap());
    let renderer = Arc::new(EmailRenderer::new("localhost"));
    let sender = Arc::new(EmailSender::new(
        Arc::new(ResendApiCompanyTransports::new(accounts, smtp_transport)),
        Arc::new(thread_use_cases(&p, "localhost")),
    ));
    let registry = TransportRegistry::new()
        .register(renderer.clone(), sender)
        .unwrap();
    let production_notice = p
        .enqueue_standalone_delivery(captured_mail(&renderer, source.id, "live"))
        .await
        .unwrap()
        .delivery_id();
    let mut production_reply = delivery_fixture(
        &p,
        DeliveryFixtureRequest::new(
            source.id,
            scoped.channel.id,
            scoped.thread_id,
            "sandbox-wall-resend-control",
        ),
    )
    .await
    .delivery;
    let mail = EmailDeliveryContext {
        from: EmailAddress::from("service@example.test"),
        from_name: None,
        recipient_to: EmailAddress::from("customer@example.com"),
        recipients_cc: Vec::new(),
        threading: EmailThreading::Standalone,
        relay: None,
    };
    production_reply.parts = NewDelivery::frozen_parts(
        renderer
            .render_standalone(&StandaloneDeliveryEnvelope::new(
                production_reply.id,
                production_reply.idempotency_key.clone(),
                production_reply.purpose,
                production_reply.correlation_id,
                &CanonicalContent::parse("Resend control", "Production reply body").unwrap(),
                DeliveryContext::Email(mail),
            ))
            .unwrap(),
    )
    .unwrap();
    let reply_id = production_reply.id;
    let mut tx = p.pool().begin().await.unwrap();
    enqueue::insert_delivery_on(&mut tx, &production_reply)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let mut sandboxes = Vec::new();
    for kind in [SandboxKind::Interactive, SandboxKind::Attempt] {
        let (company, _) = p
            .create_sandbox(&CreateSandbox {
                source: CompanyId::new(source.id),
                creator: source.user_id,
                kind,
                label: format!("Sandbox mail {kind:?}"),
                ttl: chrono::Duration::minutes(10),
                ceiling: AccessLevel::L3,
            })
            .await
            .unwrap();
        sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
            .bind(company.id)
            .execute(p.pool())
            .await
            .unwrap();
        let delivery = p
            .enqueue_standalone_delivery(captured_mail(
                &renderer,
                company.id,
                &company.id.to_string(),
            ))
            .await
            .unwrap()
            .delivery_id();
        sandboxes.push((company, delivery));
    }
    let worker = DeliveryWorker::new(p.clone(), Arc::new(registry));
    let (_shutdown, mut receiver) = tokio::sync::broadcast::channel(1);
    assert_eq!(worker.drain_once(&mut receiver).await.unwrap(), 4);
    assert_eq!(worker.drain_once(&mut receiver).await.unwrap(), 0);
    assert_eq!(smtp_messages.load(Ordering::SeqCst), 1);
    {
        let requests = resend_requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["subject"], "Resend control");
        assert_eq!(requests[0]["text"], "Production reply body");
    }
    assert_eq!(
        status_of(&p, production_notice).await,
        DeliveryStatus::Delivered
    );
    assert_eq!(status_of(&p, reply_id).await, DeliveryStatus::Delivered);
    for (company, delivery) in sandboxes {
        assert_eq!(
            status_of(&p, delivery).await,
            DeliveryStatus::SandboxIntercepted
        );
        let (payload,): (serde_json::Value,) = sqlx::query_as(
            "SELECT payload FROM sandbox_intercepted_effects
              WHERE company_id=$1 AND source_delivery_id=$2 AND kind='delivery' AND operation='email.send'",
        )
        .bind(company.id)
        .bind(delivery.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert_eq!(payload["email"]["body"], "Expected sandbox body");
        assert_eq!(payload["email"]["subject"], "Captured subject");
        assert_eq!(payload["email"]["body_truncated"], false);
        assert_eq!(
            payload["email"]["to"],
            serde_json::json!(["rejected-sender@example.com"])
        );
        assert_eq!(
            payload["email"]["cc"],
            serde_json::json!(["copy@example.test"])
        );
        let part: (String, bool, bool) = sqlx::query_as(
            "SELECT status,request_started_at IS NULL,provider_message_key IS NULL
               FROM message_delivery_parts WHERE company_id=$1 AND delivery_id=$2",
        )
        .bind(company.id)
        .bind(delivery.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert_eq!(part, ("sandbox_intercepted".into(), true, true));
    }
    smtp_sink.abort();
    resend_sink.abort();
}

#[tokio::test]
async fn sandbox_egress_mail_transport_refuses_deployment_fallback() {
    use crate::{
        adapters::{
            persistence::{credentials::CredentialCipher, test_support::thread_use_cases},
            protocols::email::{EmailSender, MailMessage, MailSendOutcome, MailTransport},
            resend_api::accounts::{CompanyResendApiClients, ResendApiCompanyTransports},
        },
        infra::config::ResendApiConfig,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Relay(AtomicUsize);
    #[async_trait::async_trait]
    impl MailTransport for Relay {
        async fn send(&self, _: MailMessage) -> MailSendOutcome {
            self.0.fetch_add(1, Ordering::SeqCst);
            MailSendOutcome::Accepted { provider_key: None }
        }
    }

    let Some(database) = own_database().await else {
        return;
    };
    let p = Arc::new(PostgresPersistence::with_credential_cipher(
        database.pool.clone(),
        CredentialCipher::for_test(),
    ));
    let source = scope(&p).await.company;
    let (sandbox, _) = p
        .create_sandbox(&CreateSandbox {
            source: CompanyId::new(source.id),
            creator: source.user_id,
            kind: SandboxKind::Attempt,
            label: "Deployment mail refusal".into(),
            ttl: chrono::Duration::minutes(10),
            ceiling: AccessLevel::PUBLIC,
        })
        .await
        .unwrap();
    let renderer = EmailRenderer::new("localhost");
    for (tenant, key) in [
        (source.id, "live-fallback"),
        (sandbox.id, "blocked-fallback"),
    ] {
        p.enqueue_standalone_delivery(captured_mail(&renderer, tenant, key))
            .await
            .unwrap();
    }
    let relay = Arc::new(Relay::default());
    let accounts =
        Arc::new(CompanyResendApiClients::new(p.clone(), ResendApiConfig::default()).unwrap());
    let sender = EmailSender::new(
        Arc::new(ResendApiCompanyTransports::new(accounts, relay.clone())),
        Arc::new(thread_use_cases(&p, "localhost")),
    );
    let work = p
        .claim_deliveries(WorkerId::random(), std::time::Duration::from_secs(30), 2)
        .await
        .unwrap();
    assert_eq!(work.len(), 2);
    for delivery in work {
        assert_eq!(delivery.record.sending_company(), None);
        let outcome = sender
            .send(&delivery.record, &delivery.parts[0].rendered)
            .await;
        if delivery.record.company_id == sandbox.id {
            assert!(matches!(
                outcome,
                ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    ..
                }
            ));
        } else {
            assert!(matches!(outcome, ProviderSendOutcome::Delivered { .. }));
        }
    }
    assert_eq!(relay.0.load(Ordering::SeqCst), 1);
}
