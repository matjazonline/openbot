//! A company whose run queue is full: a schedule's occurrence waits for a place and a manual start
//! is refused, while a replayed start still answers with its run.
use super::*;
use crate::application::workflow::work_limits::OwnWorkLimits;

impl Schedules {
    async fn limit_queue(&self, queued_runs: u16) {
        let own = OwnWorkLimits {
            queued_runs: Some(queued_runs),
            ..OwnWorkLimits::NONE
        };
        self.p()
            .set_own_work_limits(self.owner(), self.company(), own)
            .await;
    }

    fn start(&self, key: &str) -> StartRun {
        StartRun {
            selection: None,
            expected_binding_revision: None,
            history_session: None,
            company_id: self.fixture.target.company,
            actor: self.fixture.target.actor,
            binding_id: WorkflowBindingId::new(self.binding),
            association: RelatedAssociation::Company,
            input: json!({}),
            idempotency_key: key.into(),
            rerun_of: None,
        }
    }
}

#[tokio::test]
async fn schedule_occurrence_waits_while_the_run_queue_is_full() {
    let s = Schedules::new().await;
    s.limit_queue(1).await;
    let service = admission(s.p());
    manual::start(&service, s.start("fills-the-queue"))
        .await
        .unwrap();
    let materializer = s.materializer(admission(s.p()));
    let schedule = s.schedule("Hourly").await;
    s.due(schedule.id).await;
    assert_eq!(s.drain(&materializer).await, [Materialized::Deferred]);
    let held = s.occurrences(schedule.id).await.remove(0);
    assert_eq!(
        (held.1.as_str(), held.2, held.3, held.4),
        ("pending", None, None, 0)
    );
    assert_eq!(
        s.last_error(schedule.id).await,
        Some(AppError::RunQueueFull.to_string())
    );
    assert!(s.drain(&materializer).await.is_empty(), "it backs off");

    s.limit_queue(2).await;
    s.retry_now(schedule.id).await;
    assert!(matches!(
        s.drain(&materializer).await[..],
        [Materialized::Admitted(_)]
    ));

    // The queue is full again, and the next occurrence has waited for a day.
    s.due(schedule.id).await;
    assert_eq!(s.drain(&materializer).await, [Materialized::Deferred]);
    sqlx::query(
        "UPDATE schedule_runs SET created_at = clock_timestamp() - interval '25 hours' \
         WHERE schedule_id = $1 AND materialization_status = 'pending'",
    )
    .bind(schedule.id)
    .execute(s.pool())
    .await
    .unwrap();
    s.retry_now(schedule.id).await;
    assert_eq!(
        s.drain(&materializer).await,
        [Materialized::Refused("queue_full")]
    );
    let ended = s
        .occurrences(schedule.id)
        .await
        .into_iter()
        .find(|occurrence| occurrence.1 == "failed")
        .unwrap();
    assert_eq!((ended.2, ended.3.as_deref()), (None, Some("queue_full")));
}

#[tokio::test]
async fn manual_start_is_refused_while_the_run_queue_is_full() {
    let s = Schedules::new().await;
    s.limit_queue(1).await;
    let service = admission(s.p());
    let first = manual::start(&service, s.start("start-1")).await.unwrap();
    assert!(matches!(
        manual::start(&service, s.start("start-2")).await,
        Err(AppError::RunQueueFull)
    ));
    let again = manual::start(&service, s.start("start-1")).await.unwrap();
    assert_eq!((again.run, again.replayed), (first.run, true));
    // The refusal wrote nothing, so the same key starts the run once there is a place.
    s.limit_queue(2).await;
    let second = manual::start(&service, s.start("start-2")).await.unwrap();
    assert!(!second.replayed);
}
