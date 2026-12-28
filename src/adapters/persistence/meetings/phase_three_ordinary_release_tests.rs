use super::*;
use crate::{
    adapters::persistence::memory::deliveries::{SaveEnqueue, SaveIntent, enqueue_save_on},
    application::memory::NamespaceOwner,
    domain::workflow::{ExecutionId, RunId},
    entities::transport::PrincipalId,
};

pub(super) async fn prove_ordinary_release(
    f: &Fixture,
    app: &MeetingHttp,
    engine: &WorkflowEngine,
    storage: Arc<FakeStorage>,
    meeting: ScopedMeeting,
    association: RelatedAssociation,
    history_binding: WorkflowBindingId,
    history_run: RunId,
    unrelated_run: RunId,
) {
    check_memory_intent(f, history_run, unrelated_run).await;

    let mut source = ordinary_history_source(Some(f.owner));
    source["steps"]["send"]["with"]["content"] = json!({"object":{
        "subject":{"literal":"Transcript-derived delivery"},
        "body":{"default":{"ref":"/steps/history/output/items/0/body","value":{"literal":"Missing context"}}}
    }});
    let binding = configure_source(
        f,
        engine,
        association.target().unwrap().desk_id().unwrap(),
        source,
        json!({}),
        BTreeMap::new(),
    )
    .await;
    let derived = start_ordinary(f, engine, binding, association, "history-derived-outbox").await;
    let stop = tokio_util::sync::CancellationToken::new();
    let handles = engine.spawn(&stop);
    let late = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let body: Option<String> = sqlx::query_scalar(
                "SELECT msg.clean_text_body FROM workflow_message_destinations AS destination
                   JOIN messages AS msg ON (msg.company_id,msg.id)=(destination.company_id,destination.message_id)
                   JOIN message_deliveries AS delivery ON (delivery.company_id,delivery.id)=(destination.company_id,destination.delivery_id)
                   JOIN workflow_message_producer_seals AS producer
                     ON (producer.company_id,producer.message_id)=(msg.company_id,msg.id)
                  WHERE (destination.company_id,destination.run_id)=($1,$2) AND delivery.status='pending'
                    AND producer.producer_run_id=destination.run_id",
            )
            .bind(f.company.as_uuid()).bind(derived.as_uuid()).fetch_optional(f.pool()).await.unwrap();
            if let Some(body) = body {
                assert!(body.contains("Second private discussion"), "{body}");
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let barrier = storage.hold_next_read();
        let interrupted = start_ordinary(f, engine, history_binding, association, "stale-history").await;
        barrier.entered.notified().await;
        let mut deletion = f.pool().begin().await.unwrap();
        fence_meeting_deletion_on(&mut deletion, meeting, MeetingAuditActor::User(f.owner))
            .await.unwrap();
        deletion.commit().await.unwrap();
        barrier.resume.notify_one();
        assert_eq!(live_sample::drain_ordinary_mail(f, app).await, 0);
        loop {
            let retired: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM workflow_runs WHERE company_id=$1 AND id=ANY($2) AND state='cancelled'",
            )
            .bind(f.company.as_uuid()).bind([interrupted.as_uuid(), derived.as_uuid()].as_slice())
            .fetch_one(f.pool()).await.unwrap();
            if retired == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let released: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM workflow_executions
             WHERE (company_id,run_id)=($1,$2) AND committed_output IS NOT NULL",
        )
        .bind(f.company.as_uuid()).bind(interrupted.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert_eq!(released, 0);
    }).await;
    stop.cancel();
    for (name, handle) in handles {
        tokio::time::timeout(Duration::from_secs(10), handle)
            .await
            .unwrap_or_else(|_| panic!("worker {name}"))
            .unwrap();
    }
    late.unwrap();
}

async fn check_memory_intent(f: &Fixture, protected: RunId, ordinary: RunId) {
    let owner: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(f.company.as_uuid())
            .bind(f.owner)
            .fetch_one(f.pool())
            .await
            .unwrap();
    let owner = PrincipalId::new(owner);
    for (run, derived) in [(protected, true), (ordinary, false)] {
        let execution: Uuid = sqlx::query_scalar(
            "SELECT id FROM workflow_executions WHERE (company_id,run_id,step_id)=($1,$2,'history')",
        ).bind(f.company.as_uuid()).bind(run.as_uuid()).fetch_one(f.pool()).await.unwrap();
        let facts = [String::from(
            "Synthetic fact used to distinguish the meeting-lineage gate",
        )];
        let mut tx = f.pool().begin().await.unwrap();
        let outcome = enqueue_save_on(
            &mut tx,
            &SaveIntent {
                company: f.company,
                run,
                execution: ExecutionId::new(execution),
                invocation: None,
                wait: None,
                scope: NamespaceOwner::Principal(owner),
                key: "meeting-lineage-control",
                facts: &facts,
                producer: owner,
                subject: Some(owner),
                external_sources: vec![],
            },
        )
        .await;
        if derived {
            assert!(matches!(outcome, Err(AppError::Forbidden(reason))
                if reason == "Meeting-derived content cannot be saved to memory."));
        } else {
            assert_eq!(outcome.unwrap(), SaveEnqueue::NotEnabled);
        }
        tx.rollback().await.unwrap();
    }
}
