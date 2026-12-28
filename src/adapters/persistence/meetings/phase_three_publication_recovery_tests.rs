use super::*;

#[tokio::test]
async fn meeting_workflow_handoff_expired_final_claim_settles_exact_durable_progress() {
    use crate::application::meetings::publication::MeetingPublicationStore;

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer =
        Server::start((0..4).map(|_| response(200, json!({"text":"Transcript", "language":"en"}))))
            .await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        None,
    )
    .await;
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    let desk = target(&f, "exhaustion").await;
    let (engine, _, publisher) = workflow(&f, &app);
    let binding = publish_binding(&f, &engine, desk.channel_id.unwrap()).await;

    for expected in [
        (0, None, "failed"),
        (1, Some("refused"), "failed"),
        (1, Some("admitted"), "done"),
    ] {
        let meeting = seal_microphone(&f, &app).await;
        assert!(
            media(&f, &app, &peer)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .admission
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
        sqlx::query(
            "UPDATE meeting_jobs SET attempts=15
            WHERE (company_id,meeting_session_id,action)=($1,$2,'publish')",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();

        match expected.1 {
            None => {
                let claim = f
                    .store
                    .claim_publication(WorkerId::random())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(claim.meeting, meeting);
            }
            Some(outcome) => {
                // Both injected faults happen after canonical commit. The admission fault
                // rolls back its first job. The settlement fault leaves the admitted run intact.
                sqlx::raw_sql(
                    "CREATE FUNCTION fixture_forget_publication_outcome() RETURNS trigger LANGUAGE plpgsql
                        AS $$BEGIN RAISE EXCEPTION 'fixture loses final publication lease'; END$$;
                     CREATE TRIGGER fixture_fail_publication_settlement BEFORE UPDATE ON meeting_jobs
                       FOR EACH ROW WHEN (OLD.action='publish' AND NEW.state IN ('done','failed'))
                       EXECUTE FUNCTION fixture_forget_publication_outcome();",
                ).execute(f.pool()).await.unwrap();
                if outcome == "refused" {
                    sqlx::raw_sql("CREATE TRIGGER fixture_fail_publication_admission BEFORE INSERT ON background_tasks
                        FOR EACH ROW EXECUTE FUNCTION fixture_forget_publication_outcome();")
                        .execute(f.pool()).await.unwrap();
                }
                assert!(publisher.step().await.is_err());
                sqlx::raw_sql("DROP FUNCTION fixture_forget_publication_outcome() CASCADE")
                    .execute(f.pool())
                    .await
                    .unwrap();
            }
        }
        let before = counts(&f, meeting).await;
        assert_eq!(before.0, expected.0);
        assert_eq!(before.1, i64::from(expected.1 == Some("admitted")));
        sqlx::query(
            "UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second'
            WHERE (company_id,meeting_session_id,action,state)=($1,$2,'publish','leased')",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
        assert!(!publisher.step().await.unwrap());
        assert!(!publisher.step().await.unwrap());
        assert_eq!(counts(&f, meeting).await, before);
        assert_eq!(job_state(&f, meeting, "publish").await.0, expected.2);
        let receipt: Option<String> = sqlx::query_scalar(
            "SELECT state FROM meeting_publication_bindings
             WHERE (company_id,meeting_session_id,binding_id)=($1,$2,$3)",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .bind(binding.as_uuid())
        .fetch_optional(f.pool())
        .await
        .unwrap();
        assert_eq!(receipt.as_deref(), expected.1);
    }

    let unpublished = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    app.services
        .runtime
        .as_ref()
        .unwrap()
        .admission
        .share_completed(
            MeetingActor {
                company: f.company,
                user: f.owner,
            },
            unpublished,
            desk,
        )
        .await
        .unwrap();
    let before = counts(&f, unpublished).await;
    assert_eq!((before.0, before.1), (0, 0));
    request_deletion(&f, unpublished).await;
    assert!(!publisher.step().await.unwrap());
    assert_eq!(job_state(&f, unpublished, "publish").await.0, "cancelled");
    assert_eq!(counts(&f, unpublished).await, before);
}

#[derive(Default)]
struct HeldBindingPolicy {
    calls: AtomicUsize,
    entered: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl MeetingEgressPolicy for HeldBindingPolicy {
    async fn allows(&self, _: CompanyId, effect: MeetingEffect) -> AppResult<bool> {
        if effect == MeetingEffect::PublishWorkflow
            && self.calls.fetch_add(1, Ordering::SeqCst) == 1
        {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        Ok(true)
    }
}

#[tokio::test]
async fn meeting_setup_supervised_publication_joins_and_resumes_original_binding() {
    use super::super::super::operations::cancel_and_join;
    use crate::infra::setup::{
        MeetingOperationsMonitor, install_meeting_publisher, spawn_meeting_workers,
    };
    use tokio_util::sync::CancellationToken;

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(
        200,
        json!({"text":"Supervisor fixture","language":"en"}),
    )])
    .await;
    let policy = Arc::new(HeldBindingPolicy::default());
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(private_storage()), None).await;
    let (meeting, engine, threads) = queue_private_share(&f, &app, &peer).await;
    let spawn = |stop: &CancellationToken| {
        let mut services = app.services.as_ref().clone();
        Arc::make_mut(services.runtime.as_mut().unwrap());
        install_meeting_publisher(
            &mut services,
            f.store.clone(),
            threads.clone(),
            &engine.services(),
        );
        let workers = spawn_meeting_workers(
            composed_worker(&f, &peer, policy.clone()),
            services.runtime,
            MeetingOperationsMonitor::for_test(
                f.store.clone(),
                Arc::new(InMemoryMonitor::new()),
                Duration::from_secs(60),
            ),
            stop,
        );
        assert_eq!(
            workers.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            [
                "meeting lifecycle",
                "meeting operations",
                "meeting erasure",
                "meeting publication",
                "meeting media",
                "meeting export cleanup",
                "meeting dispatch",
                "meeting calendars",
                "meeting recordings",
            ]
        );
        workers
    };
    let stop = CancellationToken::new();
    let _stop_on_failure = stop.clone().drop_guard();
    let workers = spawn(&stop);
    tokio::time::timeout(Duration::from_secs(8), policy.entered.notified())
        .await
        .unwrap();
    assert_eq!(counts(&f, meeting).await, (1, 0, 0));
    cancel_and_join(stop, workers).await;
    assert_eq!(job_state(&f, meeting, "publish").await.0, "leased");
    assert_eq!(counts(&f, meeting).await, (1, 0, 0));
    let row: Uuid = sqlx::query_scalar(
        "SELECT id FROM meeting_jobs
        WHERE (company_id,meeting_session_id,action)=($1,$2,'publish')",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    expire_job(&f, crate::entities::meeting::MeetingJobId::new(row)).await;
    let restarted = CancellationToken::new();
    let _restart_guard = restarted.clone().drop_guard();
    let workers = spawn(&restarted);
    tokio::time::timeout(Duration::from_secs(8), async {
        while job_state(&f, meeting, "publish").await.0 != "done" {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    cancel_and_join(restarted, workers).await;
    assert_eq!(counts(&f, meeting).await, (1, 1, 1));
    assert!(peer.calls() == [("POST".into(), "/audio/transcriptions".into())]);
}

async fn queue_private_share(
    f: &Fixture,
    app: &MeetingHttp,
    peer: &Server,
) -> (ScopedMeeting, WorkflowEngine, Arc<ThreadUseCases>) {
    let meeting = seal_microphone(f, app).await;
    assert!(media(f, app, peer).step(WorkerId::random()).await.unwrap());
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    let desk = target(f, "reviewed-publication").await;
    let (engine, threads, _) = workflow(f, app);
    publish_binding(f, &engine, desk.channel_id.unwrap()).await;
    let (status, body) = app
        .json(
            f.owner,
            "POST",
            &format!("/{}/share", meeting.session.as_uuid()),
            None,
            json!({"channel_id":desk.channel_id,"access_level":0}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    (meeting, engine, threads)
}

#[tokio::test]
async fn meeting_journey_native_delete_contends_with_active_publication_in_both_orders() {
    use crate::adapters::persistence::test_support::wait_until_blocked_by;

    for delete_first in [true, false] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let peer = Server::start([response(
            200,
            json!({"text":"Protected meeting marker","language":"en"}),
        )])
        .await;
        let held = Arc::new(HeldBindingPolicy::default());
        let policy: Arc<dyn MeetingEgressPolicy> = if delete_first {
            held.clone()
        } else {
            Arc::new(Policy(AtomicU8::new(0)))
        };
        let storage = private_storage();
        let app = MeetingHttp::build(&f, &peer, policy, Some(storage.clone()), None).await;
        let (meeting, engine, threads) = queue_private_share(&f, &app, &peer).await;
        let sibling = reserve_retained_sibling(&f, &app).await;
        let mut services = app.services.as_ref().clone();
        Arc::make_mut(services.runtime.as_mut().unwrap());
        crate::infra::setup::install_meeting_publisher(
            &mut services,
            f.store.clone(),
            threads,
            &engine.services(),
        );
        let publisher = services
            .runtime
            .as_ref()
            .unwrap()
            .publication
            .as_ref()
            .unwrap();
        let path = format!("/{}", meeting.session.as_uuid());
        let deleting = || app.json(f.owner, "DELETE", &path, None, json!({}));
        let (worked, receipt) = tokio::time::timeout(Duration::from_secs(12), async {
            if delete_first {
                tokio::join!(publisher.step(), async {
                    held.entered.notified().await;
                    assert_eq!(counts(&f, meeting).await, (1, 0, 0));
                    let receipt = deleting().await;
                    assert_eq!(receipt.0, StatusCode::ACCEPTED, "{}", receipt.1);
                    assert_eq!(
                        meeting_detail_status(&f, &app, meeting).await,
                        StatusCode::NOT_FOUND
                    );
                    held.resume.notify_one();
                    receipt
                })
            } else {
                let mut barrier = f.pool().begin().await.unwrap();
                sqlx::query("LOCK TABLE background_tasks IN SHARE MODE")
                    .execute(&mut *barrier)
                    .await
                    .unwrap();
                let blocker = sqlx::query_scalar("SELECT pg_backend_pid()")
                    .fetch_one(&mut *barrier)
                    .await
                    .unwrap();
                let (worked, receipt, ()) = tokio::join!(
                    publisher.step(),
                    async {
                        wait_until_blocked_by(f.pool(), blocker).await;
                        deleting().await
                    },
                    async {
                        let admitting = wait_until_blocked_by(f.pool(), blocker).await;
                        wait_until_blocked_by(f.pool(), admitting).await;
                        barrier.commit().await.unwrap();
                    }
                );
                (worked, receipt)
            }
        })
        .await
        .unwrap();
        assert!(worked.unwrap());
        assert_eq!(receipt.0, StatusCode::ACCEPTED, "{}", receipt.1);
        let (messages, runs, _) = counts(&f, meeting).await;
        assert_eq!((messages, runs), (1, i64::from(!delete_first)));
        let message: Uuid = sqlx::query_scalar("SELECT message_id FROM meeting_publications WHERE (company_id,meeting_session_id)=($1,$2)")
            .bind(f.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert!(!publisher.step().await.unwrap());
        assert_eq!(counts(&f, meeting).await.1, runs);
        finish_native_erasure(&f, &app, &storage, meeting, &receipt.1, sibling).await;
        let body: String = sqlx::query_scalar(
            "SELECT clean_text_body FROM messages WHERE (company_id,id)=($1,$2)",
        )
        .bind(f.company.as_uuid())
        .bind(message)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(body, "[Meeting transcript deleted]");
    }
}
