//! Real mailbox handlers and shared ingress, with production invite/retirement paths.
use super::*;
#[path = "ui_direct_revocation_tests.rs"]
mod revocation;
use crate::{
    application::ports::participant::PrincipalAccessPersistence,
    entities::{address::AddressTarget, transport::PrincipalId},
    use_cases::company_invite::{
        CompanyInvitePersistence, CompanyInviteUseCases, CreateCompanyInvite,
    },
};

async fn member(h: &Harness, label: &str) -> Viewer {
    let name = format!("{label}_{}", Uuid::new_v4().simple());
    let email = format!("{name}@example.test");
    let user = h
        .persistence
        .create_user(&name, &email, "hash")
        .await
        .unwrap();
    sqlx::query("UPDATE users SET email_verified_at=CURRENT_TIMESTAMP WHERE id=$1")
        .bind(user.id)
        .execute(h.persistence.pool())
        .await
        .unwrap();
    let user = UserPersistence::get_by_id(h.persistence.as_ref(), user.id)
        .await
        .unwrap()
        .unwrap();
    let invites = CompanyInviteUseCases::new(h.persistence.clone(), h.persistence.clone());
    let invite = invites
        .create_company_invite(CreateCompanyInvite {
            actor_id: h.owner.user_id,
            company_id: h.company_id,
            email: email.into(),
            role: crate::entities::company_member::CompanyAccessRole::Member,
            access_level: crate::entities::access_level::AccessLevel::PUBLIC,
        })
        .await
        .unwrap();
    invites.accept_invite(&user, invite.id).await.unwrap();
    Viewer {
        user_id: user.id,
        email: user.email.into(),
        email_verified_at: user.email_verified_at,
    }
}

async fn selection(h: &Harness, viewer: &Viewer) -> InboxSelection {
    let context = h
        .persistence
        .access_context_for_user(h.company_id, viewer.user_id)
        .await
        .unwrap()
        .unwrap();
    InboxSelection {
        channel_id: None,
        principal_id: context.principal_id,
    }
}

async fn direct_thread(h: &Harness, actor: &Viewer, inbox: InboxSelection) -> Thread {
    let result = h
        .threads
        .ingest_canonical(
            CanonicalMessageIngress::new(
                h.company_id,
                inbox.target().unwrap().unwrap(),
                qualified_email_identity(actor.email.as_str()).unwrap(),
                "Private direct body",
                IngressOrigin::TrustedApplication,
            )
            .with_subject("Private direct subject"),
        )
        .await
        .unwrap();
    assert!(result.accepted, "{:?}", result.rejection);
    result.thread.unwrap()
}

async fn pane(
    h: &Harness,
    viewer: Viewer,
    inbox: InboxSelection,
    thread_id: Uuid,
) -> AppResult<String> {
    message_pane_fragment(
        State(h.channels.clone()),
        State(h.threads.clone()),
        State(h.reader()),
        viewer,
        Query(ThreadQuery {
            company_id: h.company_id,
            inbox,
            thread_id,
        }),
    )
    .await
    .map(|html| html.0)
}

fn users(h: &Harness) -> Arc<UserUseCases> {
    Arc::new(UserUseCases::new(
        Arc::new(crate::adapters::crypto::argon2::ArgonPasswordHasher::default()),
        h.persistence.clone(),
        "direct-ui-fixture-attempt-secret".into(),
    ))
}

#[tokio::test]
async fn direct_thread_ui_compose_reply_and_sidebar_keep_the_exact_person_target() {
    let Some(h) = Harness::isolated().await else {
        return;
    };
    let actor = member(&h, "personal").await;
    let inbox = selection(&h, &actor).await;
    let companies = Arc::new(CompanyUseCases::new(h.persistence.clone()));
    let response = create_thread(
        State(companies.clone()),
        State(h.channels.clone()),
        State(h.threads.clone()),
        State(h.reader()),
        State(users(&h)),
        State(h.config.clone()),
        None,
        actor.clone(),
        Form(ComposeForm {
            meeting_request_id: None,
            mentions: None,
            company_id: h.company_id,
            inbox,
            subject: Some("Composed direct".into()),
            text_body: Some("Composed private body".into()),
            deliver: None,
        }),
    )
    .await
    .unwrap();
    let push = response.headers()["HX-Push-Url"].to_str().unwrap();
    assert!(push.contains(&pages::inbox_target_query(inbox.target().unwrap().unwrap())));
    let read = inbox.scope(h.company_id).unwrap();
    let threads = h
        .threads
        .list_inbox_threads(&actor, read, None, 50)
        .await
        .unwrap();
    assert_eq!(threads.len(), 1);
    let thread = &threads[0];
    assert_eq!(thread.target, read.target);
    send_reply(
        State(companies),
        State(h.channels.clone()),
        State(h.threads.clone()),
        State(h.reader()),
        State(users(&h)),
        State(h.config.clone()),
        None,
        actor.clone(),
        Form(ReplyForm {
            meeting_request_id: None,
            mentions: None,
            company_id: h.company_id,
            inbox,
            thread_id: thread.id,
            reply_to_message_id: None,
            text_body: Some("Continued private body".into()),
            deliver: None,
        }),
    )
    .await
    .unwrap();
    let messages = h
        .threads
        .get_thread_history(
            &actor,
            crate::use_cases::thread::ThreadReadScope {
                inbox: read,
                thread_id: thread.id,
            },
        )
        .await
        .unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].body, "Continued private body");
    let intent_count: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_message_intents WHERE company_id=$1 AND principal_id=$2 AND thread_id=$3")
        .bind(h.company_id).bind(inbox.principal_id.unwrap().as_uuid()).bind(thread.id)
        .fetch_one(h.persistence.pool()).await.unwrap();
    assert_eq!(intent_count, 2);
    let inboxes = h
        .threads
        .direct_inboxes(&actor, h.company_id)
        .await
        .unwrap();
    assert_eq!(
        inboxes.len(),
        1,
        "a member sees only their own personal inbox"
    );
    assert_eq!(inboxes[0].target(), read.target);
    let shell = mailbox_page(
        State(Arc::new(CompanyUseCases::new(h.persistence.clone()))),
        State(h.channels.clone()),
        State(h.threads.clone()),
        State(h.reader()),
        State(users(&h)),
        State(h.config.clone()),
        AuthenticatedUser { id: actor.user_id },
        actor.clone(),
        Query(MailboxQuery {
            company_id: Some(h.company_id),
            inbox,
            thread_id: Some(thread.id),
        }),
    )
    .await
    .unwrap()
    .0;
    assert!(shell.contains(r#"<li class="menu-title" data-sidebar-group="direct">Direct</li>"#));
    assert!(shell.contains(&format!("principal_id={}", inbox.principal_id.unwrap())));
    assert!(shell.contains("Composed private body") && shell.contains("Continued private body"));
    let html = pane(&h, actor.clone(), inbox, thread.id).await.unwrap();
    assert!(html.contains("Composed private body") && html.contains("Continued private body"));
    assert!(html.contains(&format!(
        "name=\"principal_id\" value=\"{}\"",
        inbox.principal_id.unwrap()
    )));
    assert!(!html.contains("Open in Simulator") && !html.contains("Run locally"));
}

#[tokio::test]
async fn direct_thread_ui_private_reads_and_retirement_do_not_expose_a_target_to_teammates() {
    let Some(h) = Harness::isolated().await else {
        return;
    };
    let actor = member(&h, "private_person").await;
    let other = member(&h, "other_person").await;
    let inbox = selection(&h, &actor).await;
    let thread = direct_thread(&h, &actor, inbox).await;
    for viewer in [actor.clone(), h.owner.clone()] {
        assert!(
            pane(&h, viewer, inbox, thread.id)
                .await
                .unwrap()
                .contains("Private direct body")
        );
    }
    assert!(matches!(
        pane(&h, other.clone(), inbox, thread.id).await,
        Err(AppError::NotFound(_))
    ));
    assert!(
        !h.threads
            .direct_inboxes(&other, h.company_id)
            .await
            .unwrap()
            .iter()
            .any(|entry| entry.target() == thread.target)
    );
    let foreign = Harness::isolated().await.unwrap();
    let invalid = message_pane_fragment(
        State(h.channels.clone()),
        State(h.threads.clone()),
        State(h.reader()),
        h.owner.clone(),
        Query(ThreadQuery {
            company_id: foreign.company_id,
            inbox,
            thread_id: thread.id,
        }),
    )
    .await;
    assert!(matches!(invalid, Err(AppError::NotFound(_))));
    let wrong = InboxSelection {
        channel_id: Some(h.channel_id),
        principal_id: None,
    };
    assert!(matches!(
        pane(&h, h.owner.clone(), wrong, thread.id).await,
        Err(AppError::NotFound(_))
    ));
    h.persistence
        .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: h.owner.user_id,
            company_id: h.company_id,
            member_user_id: actor.user_id,
        })
        .await
        .unwrap();
    assert!(matches!(
        pane(&h, actor.clone(), inbox, thread.id).await,
        Err(AppError::NotFound(_))
    ));
    let archive = pane(&h, h.owner.clone(), inbox, thread.id).await.unwrap();
    assert!(archive.contains("Private direct body"));
    assert!(!archive.contains("hx-post=\"/ui/reply\"") && !archive.contains("New Message"));
    assert!(!archive.contains("/ui/internal-notes"));
    let archived = h
        .threads
        .direct_inboxes(&h.owner, h.company_id)
        .await
        .unwrap()
        .into_iter()
        .find(|entry| entry.target() == thread.target)
        .unwrap();
    assert!(archived.slug().is_none());
}

#[tokio::test]
async fn direct_thread_ui_live_streams_reconcile_then_close_before_revoked_activity() {
    let Some(h) = Harness::isolated().await else {
        return;
    };
    let actor = member(&h, "live_person").await;
    let inbox = selection(&h, &actor).await;
    let thread = direct_thread(&h, &actor, inbox).await;
    let column = thread_column_stream(
        State(h.channels.clone()),
        State(h.threads.clone()),
        State(h.reader()),
        State(h.events.clone()),
        State(h.config.clone()),
        actor.clone(),
        HeaderMap::new(),
        Query(ChannelStreamQuery {
            company_id: h.company_id,
            inbox,
            after: None,
        }),
    )
    .await
    .unwrap();
    let messages = thread_message_stream(
        State(h.channels.clone()),
        State(h.threads.clone()),
        State(h.reader()),
        State(h.events.clone()),
        actor.clone(),
        HeaderMap::new(),
        Query(ThreadStreamQuery {
            company_id: h.company_id,
            inbox,
            thread_id: thread.id,
            after: None,
        }),
    )
    .await
    .unwrap();
    let mut column = Frames::of(column.into_response());
    let mut messages = Frames::of(messages.into_response());
    assert!(
        column
            .next_named("thread")
            .await
            .data
            .contains("Private direct subject")
    );
    assert!(
        messages
            .next_named("message")
            .await
            .data
            .contains("Private direct body")
    );
    h.persistence
        .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: h.owner.user_id,
            company_id: h.company_id,
            member_user_id: actor.user_id,
        })
        .await
        .unwrap();
    h.set_activity(thread.id, Some(ThreadActivity::AwaitingReview));
    h.events.publish(MailboxEvent::ActivityChanged(ThreadScope {
        company_id: h.company_id,
        target: thread.target,
        thread_id: thread.id,
    }));
    messages.expect_access_then_closed("conversation").await;
    column.expect_closed().await;
    assert!(
        thread_message_stream(
            State(h.channels.clone()),
            State(h.threads.clone()),
            State(h.reader()),
            State(h.events.clone()),
            actor,
            HeaderMap::new(),
            Query(ThreadStreamQuery {
                company_id: h.company_id,
                inbox,
                thread_id: thread.id,
                after: None,
            })
        )
        .await
        .is_err()
    );
}

#[test]
fn direct_thread_ui_selection_requires_exactly_one_typed_target() {
    let id = Uuid::new_v4();
    let principal = PrincipalId::new(id);
    let query = axum::extract::Query::<ChannelQuery>::try_from_uri(
        &format!("/ui/threads?company_id={id}&principal_id={id}")
            .parse()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        query.inbox.target().unwrap(),
        Some(AddressTarget::Principal(principal))
    );
    assert!(
        InboxSelection {
            channel_id: Some(id),
            principal_id: Some(principal)
        }
        .target()
        .is_err()
    );
    assert_ne!(AddressTarget::Desk(id), AddressTarget::Principal(principal));
}

#[tokio::test]
async fn direct_thread_ui_notes_preserve_target_pin_and_recheck_lifecycle_even_on_replay() {
    use crate::entities::internal_note::{
        AddInternalNote, InternalNoteProvenance, TombstoneInternalNote,
    };
    let Some(h) = Harness::isolated().await else {
        return;
    };
    let actor = member(&h, "notes_person").await;
    let other = member(&h, "notes_other").await;
    let inbox = selection(&h, &actor).await;
    let thread = direct_thread(&h, &actor, inbox).await;
    let context = h
        .threads
        .principal_access_for_user(h.company_id, actor.user_id)
        .await
        .unwrap()
        .unwrap();
    let command = AddInternalNote {
        company_id: h.company_id,
        target: thread.target,
        thread_id: thread.id,
        text: "Private note".into(),
        command_id: Uuid::new_v4(),
        supersedes_note_id: None,
        provenance: InternalNoteProvenance::HumanUi,
    };
    let first = h
        .threads
        .add_internal_note(command.clone(), context)
        .await
        .unwrap();
    let replay = h
        .threads
        .add_internal_note(command.clone(), context)
        .await
        .unwrap();
    assert_eq!(first.canonical_id, replay.canonical_id);
    let pin: (Option<Uuid>, Option<Uuid>, Uuid) = sqlx::query_as(
        "SELECT channel_id,principal_id,thread_id FROM internal_notes WHERE company_id=$1 AND message_id=$2")
        .bind(h.company_id).bind(first.canonical_id.as_uuid()).fetch_one(h.persistence.pool()).await.unwrap();
    assert_eq!(
        pin,
        (None, inbox.principal_id.map(|id| id.as_uuid()), thread.id)
    );
    let stranger = h
        .threads
        .principal_access_for_user(h.company_id, other.user_id)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        h.threads.add_internal_note(command.clone(), stranger).await,
        Err(AppError::NotFound(_))
    ));
    let correction = h
        .threads
        .add_internal_note(
            AddInternalNote {
                command_id: Uuid::new_v4(),
                supersedes_note_id: Some(first.internal_note.unwrap().id),
                text: "Corrected private note".into(),
                ..command.clone()
            },
            context,
        )
        .await
        .unwrap();
    let removed = h
        .threads
        .tombstone_internal_note(
            TombstoneInternalNote {
                company_id: h.company_id,
                target: thread.target,
                thread_id: thread.id,
                note_id: correction.internal_note.unwrap().id,
                command_id: Uuid::new_v4(),
            },
            context,
        )
        .await
        .unwrap();
    assert!(removed.tombstoned_at.is_some());
    h.persistence
        .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: h.owner.user_id,
            company_id: h.company_id,
            member_user_id: actor.user_id,
        })
        .await
        .unwrap();
    assert!(matches!(
        h.threads.add_internal_note(command.clone(), context).await,
        Err(AppError::NotFound(_))
    ));
    // The storage entry point repeats current authority, even when application facts are stale.
    assert!(matches!(
        h.persistence
            .create_internal_note(&command, context.principal_id.unwrap())
            .await,
        Err(AppError::NotFound(_))
    ));
}

#[path = "ui_direct_asset_tests.rs"]
mod assets;

/// `room_reply_addressing_ui_`: a room reply sent without a chosen message is a plain message (no
/// implicit audience); choosing the message addresses its author (plan 09 p02, 02B.1).
#[tokio::test]
async fn room_reply_addressing_ui_reply_without_a_target_has_no_implicit_audience() {
    let Some(h) = Harness::isolated().await else {
        return;
    };
    let actor = member(&h, "roomie").await;
    let actor_principal = selection(&h, &actor).await.principal_id.unwrap();
    let owner_principal = selection(&h, &h.owner).await.principal_id.unwrap();
    let root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(h.company_id)
            .fetch_one(h.persistence.pool())
            .await
            .unwrap();
    let room = h
        .channels
        .create_room(
            h.owner.user_id,
            h.company_id,
            crate::application::ports::channel::RoomCreate {
                settings: crate::application::ports::channel::ChannelWrite {
                    name: "UI room".into(),
                    slug: format!("ui-room-{}", &Uuid::new_v4().simple().to_string()[..6]),
                    enabled: true,
                    department_id: Some(crate::entities::department::DepartmentId::new(root)),
                    ..Default::default()
                },
                members: vec![owner_principal, actor_principal],
            },
        )
        .await
        .unwrap();
    let inbox = InboxSelection {
        channel_id: Some(room.id),
        principal_id: None,
    };
    let opened = h
        .threads
        .ingest_canonical(
            CanonicalMessageIngress::new(
                h.company_id,
                AddressTarget::Desk(room.id),
                qualified_email_identity(h.owner.email.as_str()).unwrap(),
                "Kickoff",
                IngressOrigin::TrustedApplication,
            )
            .with_subject("Room thread"),
        )
        .await
        .unwrap();
    assert!(opened.accepted, "{:?}", opened.rejection);
    let thread = opened.thread.unwrap();
    let root_message = opened.inbound_message.unwrap().canonical_id;
    let companies = Arc::new(CompanyUseCases::new(h.persistence.clone()));
    for reply_to in [None, Some(root_message.as_uuid())] {
        send_reply(
            State(companies.clone()),
            State(h.channels.clone()),
            State(h.threads.clone()),
            State(h.reader()),
            State(users(&h)),
            State(h.config.clone()),
            None,
            actor.clone(),
            Form(ReplyForm {
                meeting_request_id: None,
                mentions: None,
                company_id: h.company_id,
                inbox,
                thread_id: thread.id,
                reply_to_message_id: reply_to,
                text_body: Some(format!("reply {reply_to:?}")),
                deliver: None,
            }),
        )
        .await
        .unwrap();
    }
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT message.clean_text_body, count(addressee.principal_id) \
           FROM thread_messages AS association \
           JOIN messages AS message ON message.id = association.message_id \
           LEFT JOIN room_message_addressees AS addressee \
             ON addressee.message_id = association.message_id \
            AND addressee.channel_id = association.channel_id \
            AND addressee.principal_id = $2 AND addressee.reason = 'reply' \
          WHERE association.thread_id = $1 AND message.author_principal_id = $3 \
          GROUP BY message.clean_text_body, association.created_at \
          ORDER BY association.created_at",
    )
    .bind(thread.id)
    .bind(owner_principal.as_uuid())
    .bind(actor_principal.as_uuid())
    .fetch_all(h.persistence.pool())
    .await
    .unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].1, 0, "no chosen message: no implicit audience");
    assert_eq!(rows[1].1, 1, "the chosen message's author is addressed");
}

#[derive(Clone)]
struct MeetingCommandUi {
    channels: Arc<ChannelUseCases>,
    companies: Arc<CompanyUseCases>,
    threads: Arc<ThreadUseCases>,
    users: Arc<UserUseCases>,
    config: Arc<AppConfig>,
    activity: Arc<dyn ThreadActivityReader>,
    events: MailboxEvents,
}

macro_rules! command_ui_state {
    ($field:ident, $ty:ty) => {
        impl axum::extract::FromRef<MeetingCommandUi> for $ty {
            fn from_ref(state: &MeetingCommandUi) -> Self {
                state.$field.clone()
            }
        }
    };
}

command_ui_state!(channels, Arc<ChannelUseCases>);
command_ui_state!(companies, Arc<CompanyUseCases>);
command_ui_state!(threads, Arc<ThreadUseCases>);
command_ui_state!(users, Arc<UserUseCases>);
command_ui_state!(config, Arc<AppConfig>);
command_ui_state!(activity, Arc<dyn ThreadActivityReader>);
command_ui_state!(events, MailboxEvents);

#[tokio::test]
async fn meeting_manual_dispatch_mailbox_and_room_command_canary_avoids_canonical_posts() {
    use crate::{
        adapters::{
            http::{auth, session::SessionAuthority},
            integrations::oauth_engine::OAuthHttpClient,
            mcp::{HttpMcpClient, policy::EndpointPolicy},
            meetings::{
                ManagedMeetingApiDriver, MeetingDrivers, SelfHostedCaptureDriver, tests::Server,
            },
            persistence::{credentials::CredentialCipher, meetings::MeetingProviderCredentials},
        },
        application::{
            meetings::{
                dispatch::MeetingReadiness,
                ports::MeetingProviderKind,
                webhook::{LiveMeetingEgressPolicy, MeetingWebhookWorker},
            },
            ports::channel::RoomCreate,
        },
        entities::department::DepartmentId,
        infra::{
            config::IntegrationOAuthConfig,
            integrations::services_with_scripted_oauth,
            setup::{compose_meeting_runtime, compose_meeting_services},
        },
    };
    use axum::{
        Extension,
        body::{Body, to_bytes},
        http::{Request, StatusCode},
        middleware,
    };
    use tower::ServiceExt;
    let h = Harness::isolated().await.expect("PostgreSQL fixture");
    let user = h.owner.user_id;
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(user)
        .execute(h.persistence.pool())
        .await
        .unwrap();
    let persistence = PostgresPersistence::with_credential_cipher(
        h.persistence.pool().clone(),
        CredentialCipher::for_test_with_keys(&[(1, [7; 32])], 1),
    );
    sqlx::query("UPDATE channels SET enabled=true WHERE (company_id,id)=($1,$2)")
        .bind(h.company_id)
        .bind(h.channel_id)
        .execute(persistence.pool())
        .await
        .unwrap();
    let unit: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id=$1 AND parent_id IS NULL ORDER BY id LIMIT 1",
    )
    .bind(h.company_id)
    .fetch_one(persistence.pool())
    .await
    .unwrap();
    let principal = persistence
        .access_context_for_user(h.company_id, user)
        .await
        .unwrap()
        .unwrap()
        .principal_id
        .unwrap();
    let room = h
        .channels
        .create_room(
            user,
            h.company_id,
            RoomCreate {
                settings: ChannelWrite {
                    name: "Meeting room".into(),
                    slug: "meeting-room".into(),
                    enabled: true,
                    department_id: Some(DepartmentId::new(unit)),
                    ..Default::default()
                },
                members: vec![principal],
            },
        )
        .await
        .unwrap();
    let thread = h.thread("Existing desk thread").await;
    let gateway = services_with_scripted_oauth(
        &persistence,
        &h.config,
        &IntegrationOAuthConfig::default(),
        Arc::new(OAuthHttpClient::new(Default::default())),
        Arc::new(HttpMcpClient::new(EndpointPolicy::new([]).unwrap())),
    )
    .unwrap()
    .gateway;
    use crate::{domain::workflow::CompanyId, entities::meeting::MeetingProviderAccountId};
    use secrecy::SecretString;
    persistence
        .store_meeting_provider_credentials(
            CompanyId::new(h.company_id),
            &MeetingProviderCredentials {
                id: MeetingProviderAccountId::random(),
                kind: MeetingProviderKind::SelfHosted,
                api_key: SecretString::from("browser-test-api-key"),
                webhook_secret: SecretString::from("browser-fixture-signing-key"),
            },
        )
        .await
        .unwrap();
    sqlx::query("UPDATE company_meeting_settings SET enabled=true,remote_enabled=true,max_concurrent_meetings=4 WHERE company_id=$1")
        .bind(h.company_id).execute(persistence.pool()).await.unwrap();
    let entered = Arc::new(tokio::sync::Notify::new());
    let held = Body::from_stream(futures::stream::once({
        let entered = entered.clone();
        async move {
            entered.notify_one();
            std::future::pending::<Result<bytes::Bytes, std::io::Error>>().await
        }
    }));
    let provider_peer = Server::start([axum::response::Response::builder()
        .status(201)
        .body(held)
        .unwrap()])
    .await;
    let mut services = compose_meeting_services(
        Arc::new(MeetingDrivers {
            managed: ManagedMeetingApiDriver::scripted(&provider_peer.base, &provider_peer.base),
            self_hosted: Some(SelfHostedCaptureDriver::scripted(&provider_peer.base)),
        }),
        None,
        None,
        Arc::new(LiveMeetingEgressPolicy),
    )
    .unwrap();
    let runtime = compose_meeting_runtime(
        persistence.clone(),
        &services,
        gateway,
        url::Url::parse("https://openbot.example.test/").unwrap(),
        MeetingReadiness {
            managed_provider: true,
            self_hosted_provider: true,
            remote_consumer: true,
            ..Default::default()
        },
        None,
    );
    Arc::get_mut(&mut services).unwrap().runtime = Some(runtime.clone());
    let state = MeetingCommandUi {
        channels: h.channels.clone(),
        companies: Arc::new(CompanyUseCases::new(h.persistence.clone())),
        threads: h.threads.clone(),
        users: users(&h),
        config: h.config.clone(),
        activity: h.reader(),
        events: h.events.clone(),
    };
    let sessions = Arc::new(SessionAuthority::for_test(&h.config));
    let cookie = sessions.cookie_for_test(user).await;
    let peer = member(&h, "meeting_low_clearance").await;
    let peer_cookie = sessions.cookie_for_test(peer.user_id).await;
    let router = mailbox_routes()
        .merge(crate::adapters::http::routes::rooms_api::router())
        .layer(Extension(runtime.clone()))
        .with_state(state)
        .merge(crate::adapters::http::routes::meetings::router().with_state(services))
        .route_layer(middleware::from_fn_with_state(sessions, auth::require_auth))
        .layer(middleware::from_fn_with_state(
            h.config.clone(),
            crate::adapters::http::security::browser_security,
        ));
    let origin = h.config.public_base_url();
    let origin_url = url::Url::parse(&origin).unwrap();
    let host = &origin_url[url::Position::BeforeHost..url::Position::AfterPort];
    let send = |uri: String, key: Uuid, content_type: &'static str, data: String| {
        let request = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", content_type)
            .header("host", host)
            .header("origin", origin.as_str())
            .header("idempotency-key", key.to_string())
            .header("cookie", format!("{}={}", cookie.name(), cookie.value()))
            .header("hx-request", "true")
            .body(Body::from(data))
            .unwrap();
        router.clone().oneshot(request)
    };
    let company = h.company_id;
    let pool = h.persistence.pool();
    let count = |table: &'static str| async move {
        sqlx::query_scalar::<_, i64>(&format!("SELECT count(*) FROM {table} WHERE company_id=$1"))
            .bind(company)
            .fetch_one(pool)
            .await
            .unwrap()
    };
    let meeting_counts = || async {
        let row: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT
            (SELECT count(*) FROM meeting_join_confirmations WHERE company_id=$1),
            (SELECT count(*) FROM meeting_sessions WHERE company_id=$1),
            (SELECT count(*) FROM meeting_jobs WHERE company_id=$1),
            (SELECT count(*) FROM meeting_audit WHERE company_id=$1)",
        )
        .bind(company)
        .fetch_one(pool)
        .await
        .unwrap();
        row
    };
    let paste = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("company_id", &company.to_string())
        .append_pair("channel_id", &h.channel_id.to_string())
        .append_pair("subject", "Ordinary pasted link")
        .append_pair("text_body", "https://zoom.us/j/987")
        .finish();
    let response = send(
        "/ui/compose".into(),
        Uuid::new_v4(),
        "application/x-www-form-urlencoded",
        paste,
    )
    .await
    .unwrap();
    assert!(response.status().is_success() || response.status().is_redirection());
    assert_eq!(count("messages").await, 1);
    let mail_before = count("message_deliveries").await;
    let intents_before = count("workflow_message_intents").await;
    assert_eq!(meeting_counts().await, (0, 0, 0, 0));
    assert!(!runtime.dispatch.step().await.unwrap());
    assert!(provider_peer.calls().is_empty());
    let canary = "browser-command-canary-aa51";
    let command = format!("/join-meeting https://zoom.us/j/987?pwd={canary}");
    for (route, thread) in [("/ui/compose", None), ("/ui/reply", Some(thread))] {
        let key = Uuid::new_v4();
        let data = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("company_id", &h.company_id.to_string())
            .append_pair("channel_id", &h.channel_id.to_string())
            .append_pair("meeting_request_id", &key.to_string())
            .append_pair("subject", "Safe subject")
            .append_pair("text_body", &command)
            .append_pair("thread_id", &thread.unwrap_or_default().to_string())
            .finish();
        let mut html = None;
        for data in [data.clone(), data] {
            let response = send(route.into(), key, "application/x-www-form-urlencoded", data)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()["cache-control"], "no-store");
            let body = to_bytes(response.into_body(), 8192).await.unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            assert!(body.contains("hx-history=\"false\"") && body.contains("Review and confirm"));
            assert!(!body.contains(canary));
            if let Some(first) = html.replace(body.clone()) {
                assert_eq!(first, body);
            }
        }
    }
    let room_path = format!("/api/companies/{}/rooms/{}/messages", h.company_id, room.id);
    let room_response = send(
        room_path.clone(),
        Uuid::new_v4(),
        "application/json",
        serde_json::json!({"text_body":command}).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(room_response.status(), StatusCode::ACCEPTED);
    assert_eq!(room_response.headers()["cache-control"], "no-store");
    let room_body = to_bytes(room_response.into_body(), 8192).await.unwrap();
    assert!(!String::from_utf8_lossy(&room_body).contains(canary));

    let refused = send(room_path,Uuid::new_v4(),"application/json",
        serde_json::json!({"text_body":format!("/join-meeting https://unsupported.example/{canary}")}).to_string()).await.unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert_eq!(refused.headers()["cache-control"], "no-store");
    assert!(
        !String::from_utf8_lossy(&to_bytes(refused.into_body(), 8192).await.unwrap())
            .contains(canary)
    );
    assert_eq!(count("meeting_join_confirmations").await, 3);
    assert_eq!(count("messages").await, 1);
    assert_eq!(count("workflow_message_intents").await, intents_before);
    assert_eq!(count("message_deliveries").await, mail_before);
    assert_eq!(meeting_counts().await, (3, 0, 0, 0));
    assert!(provider_peer.calls().is_empty());

    let pending: Vec<(Uuid,Option<Uuid>,Option<Uuid>)> = sqlx::query_as(
        "SELECT id,channel_id,thread_id FROM meeting_join_confirmations WHERE company_id=$1 ORDER BY id",
    ).bind(company).fetch_all(pool).await.unwrap();
    let unrestricted = pending
        .iter()
        .find(|row| row.1 == Some(h.channel_id) && row.2.is_none())
        .unwrap()
        .0;
    let stale = pending.iter().find(|row| row.2 == Some(thread)).unwrap().0;
    let confirmation =
        |method: &'static str, origin: String, company: Uuid, id: Uuid, outsider: bool| {
            let cookie = if outsider { &peer_cookie } else { &cookie };
            let request = Request::builder()
                .method(method)
                .uri(format!("/ui/meetings/{company}/confirmations/{id}"))
                .header("host", host)
                .header("origin", origin)
                .header("cookie", format!("{}={}", cookie.name(), cookie.value()))
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("consent_confirmed=true"))
                .unwrap();
            router.clone().oneshot(request)
        };
    assert_eq!(
        confirmation("GET", origin.clone(), company, unrestricted, false)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        confirmation(
            "POST",
            "https://elsewhere.example".into(),
            company,
            unrestricted,
            false
        )
        .await
        .unwrap()
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        confirmation("POST", origin.clone(), company, unrestricted, true)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        confirmation("POST", origin.clone(), Uuid::new_v4(), unrestricted, false)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let settings = crate::application::meetings::dispatch::SettingsChange {
        expected_revision: 1,
        enabled: false,
        remote_enabled: false,
        in_person_enabled: false,
        max_concurrent_meetings: 1,
        max_meeting_duration_minutes: 60,
        default_bot_display_name: "Fixture bot".into(),
        credentials: None,
    };
    assert!(
        runtime
            .admission
            .change_settings(
                crate::application::meetings::dispatch::MeetingActor {
                    company: CompanyId::new(company),
                    user: peer.user_id,
                },
                settings
            )
            .await
            .is_err()
    );
    let accepted = confirmation("POST", origin.clone(), company, unrestricted, false)
        .await
        .unwrap();
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);
    assert!(
        !String::from_utf8_lossy(&to_bytes(accepted.into_body(), 8192).await.unwrap())
            .contains(canary)
    );
    assert_eq!(count("meeting_sessions").await, 1);
    assert_eq!(count("meeting_jobs").await, 1);
    let browser_session: Uuid =
        sqlx::query_scalar("SELECT id FROM meeting_sessions WHERE company_id=$1")
            .bind(company)
            .fetch_one(pool)
            .await
            .unwrap();
    let reserved = || {
        sqlx::query_scalar::<_, bool>(
            "SELECT capture_reserved_at IS NOT NULL
        FROM meeting_sessions WHERE (company_id,id)=($1,$2)",
        )
        .bind(company)
        .bind(browser_session)
        .fetch_one(pool)
    };
    let (progress, request) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(runtime.dispatch.step(), async {
            entered.notified().await;
            let request: Uuid = sqlx::query_scalar(
                "SELECT provider_request_id FROM meeting_sessions WHERE (company_id,id)=($1,$2)",
            )
            .bind(company)
            .bind(browser_session)
            .fetch_one(pool)
            .await
            .unwrap();
            let armed_jobs = || {
                sqlx::query_as::<_, (String, Uuid, String, Option<Uuid>)>(
                    "SELECT action,id,state,lease_execution FROM meeting_jobs
                WHERE (company_id,meeting_session_id)=($1,$2) ORDER BY action",
                )
                .bind(company)
                .bind(browser_session)
                .fetch_all(pool)
            };
            let before = armed_jobs().await.unwrap();
            assert_eq!(
                before
                    .iter()
                    .map(|(action, _, _, _)| action.as_str())
                    .collect::<Vec<_>>(),
                ["dispatch", "poll_provider"]
            );
            assert_eq!(before[0].2, "leased");
            assert!(before[0].3.is_some());
            assert_eq!(before[1].2, "pending");
            let replay = confirmation("POST", origin.clone(), company, unrestricted, false)
                .await
                .unwrap();
            assert_eq!(replay.status(), StatusCode::ACCEPTED);
            assert_eq!(count("meeting_sessions").await, 1);
            assert_eq!(armed_jobs().await.unwrap(), before);
            assert_eq!(
                provider_peer.calls(),
                [("PUT".into(), format!("/v1/operations/{request}"))]
            );
            let leave = send(
                format!("/api/companies/{company}/meetings/{browser_session}/leave"),
                Uuid::new_v4(),
                "application/json",
                "{}".into(),
            )
            .await
            .unwrap();
            assert_eq!(leave.status(), StatusCode::ACCEPTED);
            assert!(reserved().await.unwrap());
            request
        })
    })
    .await
    .unwrap();
    assert!(progress.unwrap());
    let handle = Uuid::new_v4();
    let recovery = Server::start([
        axum::response::Response::builder()
            .status(200)
            .body(Body::from(
                serde_json::json!({
                    "version":1, "handle":handle,"request_id":request,"kind":"waiting",
                    "event_at":chrono::Utc::now(),"capture_ended":false,
                })
                .to_string(),
            ))
            .unwrap(),
        axum::response::Response::builder()
            .status(204)
            .body(Body::empty())
            .unwrap(),
    ])
    .await;
    let lifecycle = MeetingWebhookWorker::new(
        Arc::new(persistence.clone()),
        Arc::new(MeetingDrivers {
            managed: ManagedMeetingApiDriver::scripted(&recovery.base, &recovery.base),
            self_hosted: Some(SelfHostedCaptureDriver::scripted(&recovery.base)),
        }),
        Arc::new(LiveMeetingEgressPolicy),
    );
    for _ in 0..2 {
        sqlx::query("UPDATE meeting_jobs SET available_at=clock_timestamp()
            WHERE (company_id,meeting_session_id,action)=($1,$2,'leave_provider') AND state='pending'")
            .bind(company).bind(browser_session).execute(pool).await.unwrap();
        assert!(lifecycle.step().await.unwrap());
    }
    assert_eq!(
        recovery.calls(),
        [
            ("GET".into(), format!("/v1/operations/{request}")),
            ("POST".into(), format!("/v1/sessions/{handle}/leave"))
        ]
    );
    assert!(!reserved().await.unwrap());
    assert_eq!(count("meeting_publications").await, 0);
    let remote_route = format!("/api/companies/{company}/meetings");
    let queued_key = Uuid::new_v4();
    let stale_input = serde_json::json!({"title":"Understated","target":{"channel_id":h.channel_id,"thread_id":thread,"access_level":0},
        "consent_confirmed":true,"join_url":"https://zoom.us/j/987"});
    let accepted = send(
        remote_route.clone(),
        queued_key,
        "application/json",
        stale_input.to_string(),
    )
    .await
    .unwrap();
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);
    let accepted: serde_json::Value =
        serde_json::from_slice(&to_bytes(accepted.into_body(), 8192).await.unwrap()).unwrap();
    let queued: Uuid = accepted["id"].as_str().unwrap().parse().unwrap();
    let mut changed = stale_input.clone();
    changed["title"] = serde_json::json!("Changed intent");
    assert_eq!(
        send(
            remote_route.clone(),
            queued_key,
            "application/json",
            changed.to_string()
        )
        .await
        .unwrap()
        .status(),
        StatusCode::CONFLICT
    );

    sqlx::query("UPDATE channels SET access_mode='public' WHERE (company_id,id)=($1,$2)")
        .bind(company)
        .bind(h.channel_id)
        .execute(pool)
        .await
        .unwrap();
    use crate::{
        application::meetings::dispatch::{JoinCommand, MeetingActor, MeetingTarget},
        entities::{access_level::AccessLevel, meeting::MeetingJoinUrl},
    };
    let peer_actor = MeetingActor {
        company: CompanyId::new(company),
        user: peer.user_id,
    };
    let peer_proposal = |thread_id| JoinCommand {
        actor: peer_actor,
        key: Uuid::new_v4(),
        target: MeetingTarget {
            channel_id: Some(h.channel_id),
            thread_id,
            access_level: AccessLevel::PUBLIC,
        },
        join: MeetingJoinUrl::parse("https://zoom.us/j/987").unwrap(),
    };
    let peer_stale = runtime
        .admission
        .propose(peer_proposal(Some(thread)))
        .await
        .unwrap();
    let peer_revoked = runtime
        .admission
        .propose(peer_proposal(None))
        .await
        .unwrap();
    let mut cross_target = stale_input.clone();
    cross_target["target"]["thread_id"] = serde_json::json!(Uuid::new_v4());
    assert_eq!(
        send(
            remote_route,
            Uuid::new_v4(),
            "application/json",
            cross_target.to_string()
        )
        .await
        .unwrap()
        .status(),
        StatusCode::NOT_FOUND
    );

    let protected_message = Uuid::new_v4();
    let mut classified = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO messages(id,company_id,author_principal_id,subject,clean_text_body,direction,role,
            correlation_id,content_hash,audience,access_level,content_exact)
        VALUES ($1,$2,$3,'Restricted','Restricted contents','outbound','system',gen_random_uuid(),
            decode(repeat('00',32),'hex'),'internal_only',3,true)")
        .bind(protected_message).bind(company).bind(principal.as_uuid()).execute(&mut *classified).await.unwrap();
    sqlx::query(
        "INSERT INTO thread_messages(id,company_id,channel_id,thread_id,message_id,entry_kind)
        VALUES(gen_random_uuid(),$1,$2,$3,$4,'conversation')",
    )
    .bind(company)
    .bind(h.channel_id)
    .bind(thread)
    .bind(protected_message)
    .execute(&mut *classified)
    .await
    .unwrap();
    classified.commit().await.unwrap();
    assert_eq!(
        confirmation("POST", origin.clone(), company, stale, false)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        confirmation("POST", origin.clone(), company, peer_stale.id, true)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    h.persistence
        .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: user,
            company_id: company,
            member_user_id: peer.user_id,
        })
        .await
        .unwrap();
    assert_eq!(
        confirmation("POST", origin.clone(), company, peer_revoked.id, true)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let start = send(format!("/api/companies/{company}/meetings"),Uuid::new_v4(),"application/json",
        serde_json::json!({"title":"Understated","target":{"channel_id":h.channel_id,"thread_id":thread,"access_level":0},
           "consent_confirmed":true,"join_url":"https://zoom.us/j/987"}).to_string()).await.unwrap();
    assert_eq!(start.status(), StatusCode::NOT_FOUND);
    assert!(runtime.dispatch.step().await.unwrap());
    let stale_job: (String, Option<Uuid>) =
        sqlx::query_as("SELECT status,provider_request_id FROM meeting_sessions WHERE id=$1")
            .bind(queued)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(stale_job, ("failed".into(), None));
    assert_eq!(
        provider_peer.calls(),
        [("PUT".into(), format!("/v1/operations/{request}"))]
    );
    assert_eq!(count("meeting_sessions").await, 2);

    let bare = send(
        format!("/api/companies/{company}/rooms/{}/messages", room.id),
        Uuid::new_v4(),
        "application/json",
        serde_json::json!({"text_body":"https://zoom.us/j/987"}).to_string(),
    )
    .await
    .unwrap();
    assert!(bare.status().is_success());
    assert_eq!(count("meeting_join_confirmations").await, 5);
    assert_eq!(count("meeting_sessions").await, 2);
}
