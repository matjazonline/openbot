use std::{collections::BTreeMap, time::Duration};

use super::*;
use crate::{
    adapters::{
        monitoring::InMemoryMonitor, protocols::email::EmailRenderer,
        workflow_http::HttpDestinationPolicy,
    },
    application::{
        integrations::unavailable::UnavailableIntegrations,
        knowledge::{KnowledgeLibrary, test_support::DeterministicTextEmbedder},
        meetings::{dispatch::MeetingTarget, publication::MeetingPublicationWorker},
        ports::channel::ChannelWrite,
        transport::{DeliveryComposer, TransportRenderers},
        use_cases::thread::{InboundIngestPorts, ThreadStores, ThreadUseCases},
        workflow::{
            IdempotencyKey, RelatedAssociation, RelatedChannelId, WorkflowActor,
            lifecycle::{
                BindingTarget, ConfigureBinding, DefinitionTarget, DraftContent, PublishDraft,
                SaveDraft, SetBindingActivity,
            },
        },
    },
    domain::workflow::{VersionId, WorkflowBindingId, WorkflowId},
    entities::access_level::AccessLevel,
    infra::workflow::{WorkflowEngine, WorkflowEngineSetup},
};

pub(super) fn workflow(
    f: &Fixture,
    app: &MeetingHttp,
) -> (
    WorkflowEngine,
    Arc<ThreadUseCases>,
    MeetingPublicationWorker,
) {
    workflow_with_http(f, app, HttpDestinationPolicy::default())
}

pub(in crate::adapters::persistence) async fn erase_published_meeting_for_call(
    pool: &PgPool,
    company: CompanyId,
    owner: Uuid,
    desk: Uuid,
    run: crate::domain::workflow::RunId,
) {
    let f = Fixture::in_test_company(pool, company, owner).await;
    let peer = Server::start([response(
        200,
        json!({"text":"Protected channel-call canary"}),
    )])
    .await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        None,
    )
    .await;
    let source = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let target = MeetingTarget {
        channel_id: Some(desk),
        thread_id: None,
        access_level: AccessLevel::PUBLIC,
    };
    let path = format!("/{}", source.session.as_uuid());
    let (status, result) = app
        .json(owner, "POST", &format!("{path}/share"), None, json!(target))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{result}");
    let (_engine, _threads, publisher) = workflow(&f, &app);
    assert!(publisher.step().await.unwrap());

    // Attribute the already parked caller to the native publication. Its channel
    // child and continuation come from the normal channel-call owner.
    let attached = sqlx::query(
        "INSERT INTO workflow_run_meetings(company_id,run_id,meeting_session_id,publication_generation,publication_run_id)
         SELECT company_id,$3,meeting_session_id,generation,$3 FROM meeting_publications
         WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(company.as_uuid()).bind(source.session.as_uuid()).bind(run.as_uuid())
    .execute(pool).await.unwrap();
    assert_eq!(attached.rows_affected(), 1);
    let live = || {
        sqlx::query_scalar::<_, bool>("SELECT meeting_run_publications_live($1,$2,$3)")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .bind(owner)
            .fetch_one(pool)
    };
    assert!(live().await.unwrap());
    let (status, receipt) = app.json(owner, "DELETE", &path, None, json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(receipt["status"], "pending");
    assert!(!live().await.unwrap());
}

fn workflow_with_http(
    f: &Fixture,
    app: &MeetingHttp,
    http_destinations: HttpDestinationPolicy,
) -> (
    WorkflowEngine,
    Arc<ThreadUseCases>,
    MeetingPublicationWorker,
) {
    let store = &f.store;
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(EmailRenderer::new(&app.config.app_domain_name)))
            .unwrap(),
    );
    let engine = WorkflowEngine::new(
        store.as_ref().clone(),
        WorkflowEngineSetup {
            config: &app.config,
            composer: DeliveryComposer::new(renderers.clone(), store.clone()),
            knowledge: Arc::new(KnowledgeLibrary::new(
                store.clone(),
                Arc::new(DeterministicTextEmbedder::default()),
            )),
            integrations: Arc::new(UnavailableIntegrations),
            mcp_client: Arc::new(HttpMcpClient::new(EndpointPolicy::default())),
            monitoring: Arc::new(InMemoryMonitor::new()),
            slots: 1,
            http_destinations,
            delivery_wakeups: None,
            meeting_storage: app.services.storage.clone(),
            card_app_catalog: None,
        },
    )
    .unwrap();
    let threads = Arc::new(
        ThreadUseCases::new(
            ThreadStores {
                threads: store.clone(),
                channels: store.clone(),
                companies: store.clone(),
                participants: store.clone(),
            },
            InboundIngestPorts {
                committer: store.clone(),
                correlation: store.clone(),
                bindings: store.clone(),
                standalone_deliveries: store.clone(),
            },
            renderers,
            app.config.thread_settings(),
        )
        .with_intent_wakeups(engine.intent_wakeups.clone()),
    );
    let publisher = MeetingPublicationWorker {
        store: store.clone(),
        workflows: Arc::new(engine.services().trigger_admission()),
        threads: threads.clone(),
        policy: app.services.policy.clone(),
        owner: WorkerId::random(),
    };
    (engine, threads, publisher)
}

pub(super) async fn publish_binding(
    f: &Fixture,
    engine: &WorkflowEngine,
    channel: Uuid,
) -> WorkflowBindingId {
    let source = json!({
        "format_version":1,
        "input_schema":{"type":"object","properties":{
            "meeting_session_id":{"type":"string","format":"uuid"},
            "publication_generation":{"type":"integer","minimum":1}
        },"required":["meeting_session_id","publication_generation"],"additionalProperties":false},
        "parameter_schema":{"type":"object","additionalProperties":false},
        "output_schema":true,
        "resources":[{"slot":"crm","kind":"http","optional":true}],
        "entry":"read",
        "steps":{
            "read":{"type":"context.meeting","with":{},"routes":{"success":"history"}},
            "history":{"type":"context.history","with":{"max_tokens":{"literal":16000}},
                       "routes":{"success":"$end"}}
        },
        "limits":{"max_steps":4,"max_context_bytes":65536}
    });
    configure_source(f, engine, channel, source, json!({}), BTreeMap::new()).await
}

async fn configure_source(
    f: &Fixture,
    engine: &WorkflowEngine,
    channel: Uuid,
    source: serde_json::Value,
    params: serde_json::Value,
    resources: BTreeMap<
        crate::domain::workflow::ResourceName,
        crate::domain::workflow::RuntimeResourceId,
    >,
) -> WorkflowBindingId {
    configure_source_with_http(f, engine, channel, source, params, resources, Vec::new()).await
}

async fn configure_source_with_http(
    f: &Fixture,
    engine: &WorkflowEngine,
    channel: Uuid,
    source: serde_json::Value,
    params: serde_json::Value,
    resources: BTreeMap<
        crate::domain::workflow::ResourceName,
        crate::domain::workflow::RuntimeResourceId,
    >,
    http: Vec<crate::adapters::persistence::workflow::http::HttpPublicationSelection>,
) -> WorkflowBindingId {
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let (_, version) = publish_definition(f, engine, source, http).await;
    let services = engine.services();
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    let target = BindingTarget {
        company: f.company,
        actor,
        binding,
    };
    let state = services
        .bindings()
        .configure(ConfigureBinding {
            target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(channel)),
            version,
            params,
            resources,
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    services
        .bindings()
        .activate(SetBindingActivity {
            target,
            expected: state.revision,
        })
        .await
        .unwrap();
    assert_eq!(
        services
            .set_meeting_trigger(f.company, actor, binding, 0, true)
            .await
            .unwrap(),
        (1, true)
    );
    binding
}

async fn publish_definition(
    f: &Fixture,
    engine: &WorkflowEngine,
    mut source: serde_json::Value,
    http: Vec<crate::adapters::persistence::workflow::http::HttpPublicationSelection>,
) -> (WorkflowId, VersionId) {
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let workflow = WorkflowId::new(Uuid::new_v4());
    let target = DefinitionTarget {
        company: f.company,
        actor,
        workflow,
    };
    source["workflow_id"] = json!(workflow.as_uuid());
    let services = engine.services();
    let definitions = services.definitions(http, vec![]);
    let draft = definitions
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Test transcript and history".into(),
                description: String::new(),
                source: source.to_string(),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    definitions
        .publish(PublishDraft {
            target,
            expected: draft.revision(),
            version,
            key: IdempotencyKey::parse(workflow.as_uuid().to_string()).unwrap(),
            practice_moves: vec![],
        })
        .await
        .unwrap();
    (workflow, version)
}

pub(super) async fn counts(f: &Fixture, meeting: ScopedMeeting) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT
        (SELECT count(*) FROM meeting_publications WHERE (company_id,meeting_session_id)=($1,$2)),
        (SELECT count(*) FROM workflow_run_meetings WHERE (company_id,meeting_session_id)=($1,$2)),
        (SELECT count(*) FROM background_tasks WHERE company_id=$1)",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

pub(super) async fn target(f: &Fixture, slug: &str) -> MeetingTarget {
    let channel = crate::adapters::persistence::test_support::create_channel(
        &f.store,
        f.company.as_uuid(),
        ChannelWrite {
            name: format!("Meeting {slug}"),
            slug: slug.into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    MeetingTarget {
        channel_id: Some(channel.id),
        thread_id: None,
        access_level: AccessLevel::PUBLIC,
    }
}

#[tokio::test]
async fn meeting_workflow_handoff_share_replay_frozen_selection_and_real_context_reads() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([
        response(
            200,
            json!({"text":format!("Private discussion marker {}", "🙂".repeat(2200)),"language":"en"}),
        ),
        response(
            200,
            json!({"text":"Second private discussion","language":"en"}),
        ),
    ])
    .await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    assert_eq!(current_exports(&f, meeting).await.len(), 2);
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    let desk = target(&f, "first").await;
    let (engine, _, publisher) = workflow(&f, &app);
    let selected = publish_binding(&f, &engine, desk.channel_id.unwrap()).await;
    let revoked = publish_binding(&f, &engine, desk.channel_id.unwrap()).await;
    assert_eq!(counts(&f, meeting).await, (0, 0, 0));
    assert!(!publisher.step().await.unwrap());

    let admission = &app.services.runtime.as_ref().unwrap().admission;
    let actor = MeetingActor {
        company: f.company,
        user: f.owner,
    };
    let (first, replay) = tokio::join!(
        admission.share_completed(actor, meeting, desk),
        admission.share_completed(actor, meeting, desk),
    );
    assert_ne!(first.unwrap().replay, replay.unwrap().replay);
    let wrong = target(&f, "second").await;
    assert!(matches!(
        admission.share_completed(actor, meeting, wrong).await,
        Err(AppError::Conflict(_))
    ));
    let higher = MeetingTarget {
        access_level: AccessLevel::L2,
        ..desk
    };
    assert!(matches!(
        admission.share_completed(actor, meeting, higher).await,
        Err(AppError::Conflict(_))
    ));
    assert_eq!(f.jobs(meeting, "publish").await, 1);

    // Refuse the first job storage statement after admission allocates its run. Canonical
    // publication has its own earlier transaction, which must survive this failure.
    sqlx::raw_sql(
        "CREATE FUNCTION fixture_fail_first_job() RETURNS trigger LANGUAGE plpgsql AS
        $$BEGIN RAISE EXCEPTION 'fixture loses first workflow job'; END$$;
        CREATE TRIGGER fixture_fail_first_job BEFORE INSERT ON background_tasks
        FOR EACH ROW EXECUTE FUNCTION fixture_fail_first_job();",
    )
    .execute(f.pool())
    .await
    .unwrap();
    let (left, right) = tokio::join!(publisher.step(), publisher.step());
    assert_eq!(usize::from(left.unwrap()) + usize::from(right.unwrap()), 1);
    assert_eq!(counts(&f, meeting).await, (1, 0, 0));
    assert_eq!(job_state(&f, meeting, "publish").await.0, "pending");
    let (message, thread, body, raw, title): (Uuid,Uuid,String,Option<String>,String) = sqlx::query_as(
        "SELECT publication.message_id,publication.thread_id,message.clean_text_body,email.raw_text_body,thread.subject
        FROM meeting_publications AS publication JOIN messages AS message ON (message.company_id,message.id)=(publication.company_id,publication.message_id)
        JOIN threads AS thread ON (thread.company_id,thread.id)=(publication.company_id,publication.thread_id)
        LEFT JOIN email_message_metadata AS email ON (email.company_id,email.message_id)=(publication.company_id,publication.message_id)
        WHERE (publication.company_id,publication.meeting_session_id)=($1,$2)")
        .bind(f.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(body, "Meeting transcript");
    assert!(raw.is_none_or(|raw| raw == "Meeting transcript"));
    assert_eq!(title, "Meeting transcript");

    sqlx::raw_sql(
        "DROP TRIGGER fixture_fail_first_job ON background_tasks;
        DROP FUNCTION fixture_fail_first_job();",
    )
    .execute(f.pool())
    .await
    .unwrap();
    let late = publish_binding(&f, &engine, desk.channel_id.unwrap()).await;
    let workflow_actor = WorkflowActor::authenticated(f.owner).unwrap();
    engine
        .services()
        .set_meeting_trigger(f.company, workflow_actor, revoked, 1, false)
        .await
        .unwrap();
    make_job_due(&f, meeting, "publish").await;
    assert!(publisher.step().await.unwrap());
    assert_eq!(counts(&f, meeting).await, (1, 1, 1));
    assert_eq!(job_state(&f, meeting, "publish").await.0, "done");
    assert!(!publisher.step().await.unwrap());
    let receipts: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT binding_id,state FROM meeting_publication_bindings
        WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(receipts.len(), 2);
    assert!(receipts.contains(&(selected.as_uuid(), "admitted".into())));
    assert!(receipts.contains(&(revoked.as_uuid(), "refused".into())));
    assert!(
        receipts
            .iter()
            .all(|(binding, _)| *binding != late.as_uuid())
    );

    let shutdown = tokio_util::sync::CancellationToken::new();
    let handles = engine.spawn(&shutdown);
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let committed: Vec<(String, serde_json::Value)> = sqlx::query_as(
                "SELECT step_id,committed_output FROM workflow_executions
                WHERE company_id=$1 AND committed_output IS NOT NULL ORDER BY step_id",
            )
            .bind(f.company.as_uuid())
            .fetch_all(f.pool())
            .await
            .unwrap();
            if committed.len() == 2 {
                break committed;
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
    let committed = result.expect("real worker executes guarded meeting and history contexts");
    assert_eq!(committed[0].0, "history");
    let items = committed[0].1["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["message_id"], json!(message));
    assert!(items[0]["body"].as_str().unwrap().contains("Room audio"));
    assert!(items[0]["body"].as_str().unwrap().contains("Unattributed"));
    let body = items[0]["body"].as_str().unwrap();
    assert!(body.contains("Private discussion marker"));
    assert!(body.contains('🙂'));
    assert!(body.len() <= 4096 + 2 + 8192);
    assert_eq!(
        items[0]["transcript_attachment_ref"]["message_id"],
        json!(message)
    );
    assert_eq!(committed[1].0, "read");
    let read = &committed[1].1;
    assert_eq!(read["meeting_session_id"], json!(meeting.session.as_uuid()));
    assert_eq!(read["source"], "in_person");
    assert!(read["platform"].is_null());
    assert_eq!(read["speakers"], json!(["Unattributed"]));
    assert!(
        read["transcript_excerpt"]
            .as_str()
            .unwrap()
            .starts_with("Private discussion marker")
    );
    assert_eq!(read["transcript_truncated"], true);
    assert_eq!(
        read["transcript_attachment_ref"]["message_id"],
        json!(message)
    );
    let deliveries: i64 =
        sqlx::query_scalar("SELECT count(*) FROM message_deliveries WHERE company_id=$1")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(deliveries, 0);
    let exact: Uuid = sqlx::query_scalar(
        "SELECT thread_id FROM meeting_publications
        WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(exact, thread);

    let second = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    admission
        .share_completed(actor, second, desk)
        .await
        .unwrap();
    assert!(publisher.step().await.unwrap());
    let admitted: Vec<Uuid> = sqlx::query_scalar(
        "SELECT binding_id FROM meeting_publication_bindings
        WHERE (company_id,meeting_session_id,state)=($1,$2,'admitted') ORDER BY binding_id",
    )
    .bind(f.company.as_uuid())
    .bind(second.session.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(admitted.len(), 2);
    assert!(admitted.contains(&selected.as_uuid()));
    assert!(admitted.contains(&late.as_uuid()));
    assert!(
        admission
            .share_completed(actor, second, desk)
            .await
            .unwrap()
            .replay
    );
    assert!(!publisher.step().await.unwrap());
    assert_eq!(f.jobs(second, "publish").await, 1);

    // A standard manual history read sees the exact second publication even with a revoked
    // sibling in the company. An independent manual send uses no publication lineage.
    let second_thread: Uuid = sqlx::query_scalar(
        "SELECT thread_id FROM meeting_publications
        WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(second.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    {
        use crate::application::ports::thread::ThreadPersistence;
        use crate::entities::{
            internal_note::{AddInternalNote, InternalNoteProvenance},
            transport::PrincipalId,
        };
        let author: Uuid =
            sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
                .bind(f.company.as_uuid())
                .bind(f.owner)
                .fetch_one(f.pool())
                .await
                .unwrap();
        f.store
            .create_internal_note(
                &AddInternalNote {
                    company_id: f.company.as_uuid(),
                    target: crate::entities::address::AddressTarget::Desk(desk.channel_id.unwrap()),
                    thread_id: second_thread,
                    text: "Internal-note marker must remain excluded".into(),
                    command_id: Uuid::new_v4(),
                    supersedes_note_id: None,
                    provenance: InternalNoteProvenance::Api,
                },
                PrincipalId::new(author),
            )
            .await
            .unwrap();
    }
    let later_history = configure_source(
        &f,
        &engine,
        desk.channel_id.unwrap(),
        ordinary_history_source(None),
        json!({}),
        BTreeMap::new(),
    )
    .await;
    let unrelated = configure_source(
        &f,
        &engine,
        wrong.channel_id.unwrap(),
        ordinary_history_source(Some(f.owner)),
        json!({}),
        BTreeMap::new(),
    )
    .await;
    let mut deletion = f.pool().begin().await.unwrap();
    fence_meeting_deletion_on(&mut deletion, meeting, MeetingAuditActor::User(f.owner))
        .await
        .unwrap();
    deletion.commit().await.unwrap();
    let ordinary_thread = |channel, thread_id| RelatedAssociation::Thread {
        target: crate::entities::address::AddressTarget::Desk(channel),
        thread_id: crate::application::workflow::RelatedThreadId::new(thread_id),
    };
    let later = start_ordinary(
        &f,
        &engine,
        later_history,
        ordinary_thread(desk.channel_id.unwrap(), second_thread),
        "later-history",
    )
    .await;
    let erased = start_ordinary(
        &f,
        &engine,
        later_history,
        ordinary_thread(desk.channel_id.unwrap(), thread),
        "erased-history",
    )
    .await;
    let other = start_ordinary(
        &f,
        &engine,
        unrelated,
        RelatedAssociation::Channel(RelatedChannelId::new(wrong.channel_id.unwrap())),
        "unassociated-history-send",
    )
    .await;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let handles = engine.spawn(&shutdown);
    let outcomes = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let committed: Vec<(Uuid, serde_json::Value)> = sqlx::query_as(
                "SELECT run_id,committed_output FROM workflow_executions
                 WHERE (company_id,step_id)=($1,'history') AND run_id=ANY($2)
                   AND committed_output IS NOT NULL",
            )
            .bind(f.company.as_uuid())
            .bind([later.as_uuid(), erased.as_uuid(), other.as_uuid()].as_slice())
            .fetch_all(f.pool())
            .await
            .unwrap();
            let pending: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM workflow_message_actions WHERE
                    (company_id,run_id,state)=($1,$2,'pending'))",
            )
            .bind(f.company.as_uuid())
            .bind(other.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
            if committed.len() == 3 && pending {
                break committed.into_iter().collect::<BTreeMap<_, _>>();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    let attempts = live_sample::drain_ordinary_mail(&f, &app).await;
    shutdown.cancel();
    for (name, handle) in handles {
        tokio::time::timeout(Duration::from_secs(10), handle)
            .await
            .unwrap_or_else(|_| panic!("worker {name}"))
            .unwrap();
    }
    let outcomes = outcomes.unwrap();
    assert_eq!(attempts, 1);
    let items = outcomes[&later.as_uuid()]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert!(
        !outcomes[&later.as_uuid()]
            .to_string()
            .contains("Internal-note marker")
    );
    assert!(
        items[0]["body"]
            .as_str()
            .unwrap()
            .contains("Second private discussion")
    );
    assert!(items[0]["transcript_attachment_ref"]["sha256"].is_string());
    assert_eq!(outcomes[&erased.as_uuid()]["items"], json!([]));
    assert_eq!(outcomes[&other.as_uuid()]["items"], json!([]));
    let live: Vec<(Uuid, bool, bool)> = sqlx::query_as(
        "SELECT run.id,
        meeting_run_has_publication(run.company_id,run.id),
        meeting_run_publications_live(run.company_id,run.id)
        FROM workflow_runs AS run WHERE run.company_id=$1",
    )
    .bind(f.company.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert!(live.contains(&(later.as_uuid(), true, true)));
    assert!(live.contains(&(erased.as_uuid(), false, true)));
    assert!(live.contains(&(other.as_uuid(), false, true)));
    assert_eq!(
        live.iter()
            .filter(|(_, has, is_live)| *has && !*is_live)
            .count(),
        1
    );

    Box::pin(ordinary_release::prove_ordinary_release(
        &f,
        &app,
        &engine,
        storage,
        second,
        ordinary_thread(desk.channel_id.unwrap(), second_thread),
        later_history,
        later,
        other,
    ))
    .await;
}

fn ordinary_history_source(recipient: Option<Uuid>) -> serde_json::Value {
    let mut source = json!({
        "format_version":1,
        "input_schema":{"type":"object"},
        "parameter_schema":{"type":"object","additionalProperties":false},
        "output_schema":true,
        "resources":[],
        "entry":"history",
        "steps":{"history":{"type":"context.history",
            "with":{"max_tokens":{"literal":2000}}, "routes":{"success":"$end"}}},
        "limits":{"max_steps":4,"max_context_bytes":65536}
    });
    if let Some(user) = recipient {
        source["steps"]["history"]["routes"]["success"] = json!("send");
        source["steps"]["send"] = json!({"type":"message.send","with":{
            "content":{"literal":{"subject":"Unrelated delivery","body":"Ordinary work proceeds."}},
            "destinations":{"literal":[{"kind":"user","id":user}]}
        },"routes":{"success":"$end"}});
    }
    source
}

async fn start_ordinary(
    f: &Fixture,
    engine: &WorkflowEngine,
    binding_id: WorkflowBindingId,
    association: RelatedAssociation,
    key: &str,
) -> crate::domain::workflow::RunId {
    use crate::application::workflow::manual::{self, StartRun};
    manual::start(
        &engine.services().service(),
        StartRun {
            selection: None,
            expected_binding_revision: None,
            history_session: None,
            company_id: f.company,
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            binding_id,
            association,
            input: json!({}),
            idempotency_key: key.into(),
            rerun_of: None,
        },
    )
    .await
    .unwrap()
    .run
}

#[path = "phase_three_attachment_tests.rs"]
mod attachments;
#[path = "phase_three_publication_recovery_tests.rs"]
mod publication_recovery;

struct PublicationPolicyAfterSelection {
    calls: AtomicUsize,
    outcome: AtomicU8,
}

#[async_trait::async_trait]
impl MeetingEgressPolicy for PublicationPolicyAfterSelection {
    async fn allows(&self, _: CompanyId, effect: MeetingEffect) -> AppResult<bool> {
        if effect != MeetingEffect::PublishWorkflow
            || self.calls.fetch_add(1, Ordering::SeqCst) == 0
        {
            return Ok(true);
        }
        match self.outcome.load(Ordering::SeqCst) {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(AppError::ServiceUnavailable(
                "test policy read unavailable".into(),
            )),
        }
    }
}

#[tokio::test]
async fn meeting_workflow_handoff_rechecks_meeting_policy_after_binding_selection() {
    for unavailable in [false, true] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let peer = Server::start([response(
            200,
            json!({"text":"Source is otherwise authorized"}),
        )])
        .await;
        let policy = Arc::new(PublicationPolicyAfterSelection {
            calls: AtomicUsize::new(0),
            outcome: AtomicU8::new(if unavailable { 2 } else { 1 }),
        });
        let app =
            MeetingHttp::build(&f, &peer, policy.clone(), Some(private_storage()), None).await;
        let meeting = seal_microphone(&f, &app).await;
        assert!(
            media(&f, &app, &peer)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
            .bind(f.owner)
            .execute(f.pool())
            .await
            .unwrap();
        let desk = target(&f, "policy").await;
        let (engine, _, publisher) = workflow(&f, &app);
        let selected = publish_binding(&f, &engine, desk.channel_id.unwrap()).await;
        let admission = &app.services.runtime.as_ref().unwrap().admission;
        let actor = MeetingActor {
            company: f.company,
            user: f.owner,
        };
        admission
            .share_completed(actor, meeting, desk)
            .await
            .unwrap();
        assert!(publisher.step().await.unwrap());
        assert_eq!(policy.calls.load(Ordering::SeqCst), 2);
        assert_eq!(counts(&f, meeting).await, (1, 0, 0));
        let (state, reason): (String, String) = sqlx::query_as(
            "SELECT state,reason FROM meeting_publication_bindings
            WHERE (company_id,meeting_session_id,binding_id)=($1,$2,$3)",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .bind(selected.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        if unavailable {
            assert_eq!(state, "pending");
            assert_eq!(reason, "meeting_policy_unavailable");
            let late = publish_binding(&f, &engine, desk.channel_id.unwrap()).await;
            policy.outcome.store(0, Ordering::SeqCst);
            make_job_due(&f, meeting, "publish").await;
            assert!(publisher.step().await.unwrap());
            assert_eq!(counts(&f, meeting).await, (1, 1, 1));
            let unselected: bool = sqlx::query_scalar(
                "SELECT NOT EXISTS(SELECT 1 FROM meeting_publication_bindings
                WHERE (company_id,meeting_session_id,binding_id)=($1,$2,$3))",
            )
            .bind(f.company.as_uuid())
            .bind(meeting.session.as_uuid())
            .bind(late.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert!(unselected);
        } else {
            assert_eq!(state, "refused");
            assert_eq!(reason, "meeting_policy_denied");
            policy.outcome.store(0, Ordering::SeqCst);
            assert!(!publisher.step().await.unwrap());
            assert_eq!(counts(&f, meeting).await, (1, 0, 0));
        }
    }
}

#[path = "phase_three_live_sample_tests.rs"]
mod live_sample;

#[path = "phase_three_child_publication_tests.rs"]
mod child_publication;

#[path = "phase_three_ordinary_release_tests.rs"]
mod ordinary_release;

#[tokio::test]
async fn meeting_deletion_cascade_resumes_derivative_pages_and_preserves_ordinary_sibling() {
    use crate::application::meetings::deletion::MeetingDeletionStore;

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    let peer = Server::start([response(200, json!({"text":"Paged protected body canary"}))]).await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        None,
    )
    .await;
    let meeting = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let desk = target(&f, "paged-derivatives").await;
    let desk_id = desk.channel_id.unwrap();
    let (engine, _, publisher) = workflow(&f, &app);
    let binding = configure_source(
        &f,
        &engine,
        desk_id,
        ordinary_history_source(None),
        json!({}),
        BTreeMap::new(),
    )
    .await;
    let wrong = target(&f, "independent-derivatives").await;
    let wrong_id = wrong.channel_id.unwrap();
    let sibling_binding = configure_source(
        &f,
        &engine,
        wrong_id,
        ordinary_history_source(None),
        json!({}),
        BTreeMap::new(),
    )
    .await;
    let path = format!("/{}", meeting.session.as_uuid());
    let share_path = format!("{path}/share");
    let (left, right) = tokio::join!(
        app.json(f.owner, "POST", &share_path, None, json!(desk)),
        app.json(f.owner, "POST", &share_path, None, json!(desk)),
    );
    assert_eq!(left.0, StatusCode::ACCEPTED);
    assert_eq!(right.0, StatusCode::ACCEPTED);
    assert_ne!(left.1["replay"], right.1["replay"]);
    let detail = format!(
        "/ui/meetings/{}?company_id={}",
        meeting.session.as_uuid(),
        f.company.as_uuid()
    );
    let pending = super::governance::ui(&app, f.owner, &detail).await;
    assert!(
        String::from_utf8_lossy(&to_bytes(pending.into_body(), 1024 * 1024).await.unwrap())
            .contains("Publication pending")
    );
    assert!(publisher.step().await.unwrap());
    let thread: Uuid = sqlx::query_scalar(
        "SELECT thread_id FROM meeting_publications WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let published = super::governance::ui(&app, f.owner, &detail).await;
    let published = to_bytes(published.into_body(), 1024 * 1024).await.unwrap();
    let published = String::from_utf8_lossy(&published);
    assert!(published.contains("Ask agent about this call"));
    assert!(published.contains(&format!("thread_id={thread}")));
    let canonical: (i64,i64) = sqlx::query_as("SELECT
        (SELECT count(*) FROM meeting_publications WHERE meeting_session_id=$1),
        (SELECT count(*) FROM meeting_audit WHERE meeting_session_id=$1 AND action='meeting.shared')")
        .bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(canonical, (1, 1));
    let target_thread = || RelatedAssociation::Thread {
        target: crate::entities::address::AddressTarget::Desk(desk_id),
        thread_id: crate::application::workflow::RelatedThreadId::new(thread),
    };
    let mut protected = Vec::new();
    for index in 0..10 {
        protected.push(
            start_ordinary(
                &f,
                &engine,
                binding,
                target_thread(),
                &format!("erase-page-{index}"),
            )
            .await
            .as_uuid(),
        );
    }
    let sibling = start_ordinary(
        &f,
        &engine,
        sibling_binding,
        RelatedAssociation::Channel(RelatedChannelId::new(wrong_id)),
        "unrelated-page",
    )
    .await
    .as_uuid();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let handles = engine.spawn(&shutdown);
    let ready = tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_executions
                WHERE company_id=$1 AND run_id=ANY($2) AND committed_output::text LIKE '%Paged protected body canary%'")
                .bind(f.company.as_uuid()).bind(&protected).fetch_one(f.pool()).await.unwrap();
            if count == 10 { break; }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await;
    shutdown.cancel();
    for (_, handle) in handles {
        tokio::time::timeout(Duration::from_secs(10), handle)
            .await
            .unwrap()
            .unwrap();
    }
    ready.unwrap();

    let (status, _) = app.json(f.owner, "DELETE", &path, None, json!({})).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let worker = &app.services.runtime.as_ref().unwrap().erasure;
    worker.step().await.unwrap();
    let (cursor, done): (Option<Uuid>, bool) = sqlx::query_as(
        "SELECT derivative_after,derivatives_erased_at IS NOT NULL FROM meeting_erasure_operations
         WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let cursor = cursor.unwrap();
    assert!(!done);
    assert_ne!(f.session_status(meeting).await, "deleted");
    let remaining = || {
        sqlx::query_scalar::<_,i64>("SELECT count(*) FROM workflow_executions
        WHERE company_id=$1 AND run_id=ANY($2) AND committed_output::text LIKE '%Paged protected body canary%'")
        .bind(f.company.as_uuid()).bind(&protected).fetch_one(f.pool())
    };
    let next_page = protected.iter().filter(|id| **id > cursor).count();
    assert!((2..10).contains(&next_page));
    assert_eq!(
        remaining().await.unwrap(),
        i64::try_from(next_page).unwrap()
    );
    make_job_due(&f, meeting, "erase").await;
    let lost = f
        .store
        .claim_erasure(WorkerId::random())
        .await
        .unwrap()
        .unwrap();
    expire_job(&f, lost.lease.row).await;
    assert!(!f.store.finish_erasure(lost, false).await.unwrap());
    assert!(worker.step().await.unwrap());
    assert_eq!(remaining().await.unwrap(), 0);
    assert_eq!(f.session_status(meeting).await, "deleted");
    let ordinary: serde_json::Value = sqlx::query_scalar(
        "SELECT committed_output FROM workflow_executions WHERE company_id=$1 AND run_id=$2",
    )
    .bind(f.company.as_uuid())
    .bind(sibling)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(ordinary["items"], json!([]));
}
