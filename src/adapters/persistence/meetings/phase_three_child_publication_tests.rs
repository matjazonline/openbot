use super::*;
use crate::{
    application::workflow::{
        registry,
        waits::{WorkflowEvent, WorkflowEventCorrelation, WorkflowEventId, WorkflowEventName},
    },
    domain::workflow::RunId,
};

#[tokio::test]
async fn meeting_workflow_handoff_child_inherits_guard_through_native_event_wait() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    let peer = Server::start([response(
        200,
        json!({"text":"Inherited protected discussion"}),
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
    let desk = target(&f, "child-guard").await;
    let (engine, _, publisher) = workflow(&f, &app);
    let mut child: serde_json::Value =
        serde_json::from_str(&registry::example("wait.event").unwrap().source).unwrap();
    child["input_schema"] = json!({"type":"object","properties":{"text":{"type":"string"}},
        "required":["text"],"additionalProperties":false});
    child["output_schema"] = json!(true);
    child["steps"]["start"]["routes"]["success"] = json!("finish");
    child["steps"]["finish"] = json!({"type":"data.map","with":{
        "value":{"ref":"/input/text"},"output_schema":{"literal":{"type":"string"}}},
        "routes":{"success":"$end"}});
    let (child_id, child_version) = publish_definition(&f, &engine, child, vec![]).await;
    let source = json!({
        "format_version":1,
        "input_schema":{"type":"object","properties":{
            "meeting_session_id":{"type":"string","format":"uuid"},
            "publication_generation":{"type":"integer","minimum":1}
        },"required":["meeting_session_id","publication_generation"],"additionalProperties":false},
        "parameter_schema":{"type":"object","additionalProperties":false},
        "output_schema":true,
        "resources":[],
        "entry":"read",
        "steps":{
            "read":{"type":"context.meeting","with":{},"routes":{"success":"call"}},
            "call":{"type":"workflow.call","child_workflow_id":child_id.as_uuid(),
                "child_version_id":child_version.as_uuid(),
                "with":{"input":{"object":{"text":{"ref":"/steps/read/output/transcript_excerpt"}}},
                    "params":{"literal":{}}},"routes":{"success":"$end"}}
        },
        "limits":{"max_steps":4,"max_context_bytes":65536}
    });
    configure_source(
        &f,
        &engine,
        desk.channel_id.unwrap(),
        source,
        json!({}),
        BTreeMap::new(),
    )
    .await;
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
    assert!(publisher.step().await.unwrap());

    let stop = tokio_util::sync::CancellationToken::new();
    let handles = engine.spawn(&stop);
    let child = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let waiting = sqlx::query_as("SELECT child.id,meeting_run_publications_live(child.company_id,child.id)
               FROM workflow_runs AS child JOIN workflow_waits AS parked
                 ON (parked.company_id,parked.run_id)=(child.company_id,child.id)
               WHERE child.company_id=$1 AND child.parent_run_id IS NOT NULL AND parked.state='waiting'")
                .bind(f.company.as_uuid()).fetch_optional(f.pool()).await.unwrap();
            if let Some(waiting) = waiting {
                break waiting;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await;
    stop.cancel();
    for (name, handle) in handles {
        tokio::time::timeout(Duration::from_secs(10), handle)
            .await
            .unwrap_or_else(|_| panic!("worker {name}"))
            .unwrap();
    }
    let (run, live): (Uuid, bool) = child.unwrap();
    assert!(live);
    let event = engine
        .services()
        .waits()
        .record_event(WorkflowEvent {
            company: f.company,
            run: RunId::new(run),
            id: WorkflowEventId(Uuid::new_v4()),
            name: WorkflowEventName("review.completed".into()),
            correlation: WorkflowEventCorrelation("request-1".into()),
            payload: json!("accepted"),
        })
        .await
        .unwrap();
    assert_eq!(
        event,
        crate::application::workflow::waits::EventIngress::Recorded
    );
    let services = engine.services();
    let waits = services.waits();
    let late_id = Uuid::new_v4();
    let late = WorkflowEvent {
        company: f.company,
        run: RunId::new(run),
        id: WorkflowEventId(late_id),
        name: WorkflowEventName("review.completed".into()),
        correlation: WorkflowEventCorrelation("request-1".into()),
        payload: json!("post-fence canary"),
    };
    let mut held = f.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR NO KEY UPDATE")
        .bind(f.company.as_uuid())
        .bind(run)
        .execute(&mut *held)
        .await
        .unwrap();
    let guard = async {
        tokio::time::timeout(Duration::from_millis(750), async {
            loop {
                let mut probe = f.pool().begin().await.unwrap();
                let free: bool = sqlx::query_scalar(
                    "SELECT pg_try_advisory_xact_lock(hashtextextended('workflow_wait_events:' || $1::text || ':' || $2::text,0))",
                ).bind(f.company.as_uuid()).bind(run).fetch_one(&mut *probe).await.unwrap();
                probe.rollback().await.unwrap();
                if !free { break; }
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        assert_eq!(
            app.json(
                f.owner,
                "DELETE",
                &format!("/{}", meeting.session.as_uuid()),
                None,
                json!({})
            )
            .await
            .0,
            StatusCode::ACCEPTED
        );
        held.rollback().await.unwrap();
    };
    let (arrived, ()) = tokio::join!(waits.record_event(late.clone()), guard);
    assert_eq!(
        arrived.unwrap(),
        crate::application::workflow::waits::EventIngress::Unmatched
    );
    assert!(
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM workflow_wait_events WHERE company_id=$1 AND id=$2)"
        )
        .bind(f.company.as_uuid())
        .bind(late_id)
        .fetch_one(f.pool())
        .await
        .unwrap()
    );
    let stop = tokio_util::sync::CancellationToken::new();
    let handles = engine.spawn(&stop);
    let proof = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let evidence: (String, bool, i64) = sqlx::query_as(
                "SELECT run.state,meeting_run_publications_live(run.company_id,run.id),
                  (SELECT count(*) FROM workflow_executions WHERE company_id=$1 AND run_id=$2
                   AND step_id='finish' AND committed_output IS NOT NULL)
                 FROM workflow_runs AS run WHERE (run.company_id,run.id)=($1,$2)",
            )
            .bind(f.company.as_uuid())
            .bind(run)
            .fetch_one(f.pool())
            .await
            .unwrap();
            if evidence.0 == "cancelled" {
                assert_eq!(evidence, ("cancelled".into(), false, 0));
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    stop.cancel();
    for (name, handle) in handles {
        tokio::time::timeout(Duration::from_secs(10), handle)
            .await
            .unwrap_or_else(|_| panic!("worker {name}"))
            .unwrap();
    }
    proof.unwrap();
}
