//! A company whose run queue is full: an accepted message waits for a place without spending an
//! attempt, and ends by name once it has waited as long as any work may.
use super::*;
use crate::application::workflow::work_limits::OwnWorkLimits;

impl Intents {
    async fn limit_queue(&self, queued_runs: u16) {
        let own = OwnWorkLimits {
            queued_runs: Some(queued_runs),
            ..OwnWorkLimits::NONE
        };
        let company = self.fixture.target.company.as_uuid();
        self.p()
            .set_own_work_limits(self.owner().user_id(), company, own)
            .await;
    }

    async fn drain_once(&self) -> usize {
        self.drain(&self.admissions(admission(self.p()))).await
    }
}

#[tokio::test]
async fn message_intent_waits_while_the_run_queue_is_full() {
    let s = Intents::new().await;
    let binding = s.binding(MessageTrigger::Any, None).await;
    s.limit_queue(1).await;
    let first = s.intent(TO).await;
    s.drain_once().await;
    assert_eq!(s.admitted(first).await, ids(&[binding]));

    // A page of held messages costs no attempts and leaves the next poll nothing to claim.
    let held = [s.intent(TO).await, s.intent(TO).await, s.intent(TO).await];
    assert_eq!(s.drain_once().await, 3);
    for intent in held {
        assert_eq!(s.intent_state(intent).await, ("pending".into(), None, 0));
        assert!(s.outcomes(intent).await.is_empty());
    }
    assert_eq!(s.drain_once().await, 0);

    // A raised limit applies to the next try, and only as far as it goes.
    s.limit_queue(2).await;
    for intent in held {
        s.make_due(intent).await;
    }
    assert_eq!(s.drain_once().await, 3);
    assert_eq!(s.runs(binding).await.len(), 2);
    let mut waiting = Vec::new();
    for intent in held {
        if s.intent_state(intent).await.0 == "pending" {
            waiting.push(intent);
        }
    }
    assert_eq!(waiting.len(), 2);

    // One that has waited a whole day ends with the reason; the other keeps waiting. The binding
    // was active when that message came: an older message would not be its to answer.
    sqlx::query(
        "UPDATE workflow_bindings SET activated_at = clock_timestamp() - interval '2 days' \
         WHERE id = $1",
    )
    .bind(binding.as_uuid())
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "UPDATE workflow_message_intents SET created_at = clock_timestamp() - interval '25 hours' \
         WHERE id = $1",
    )
    .bind(waiting[0])
    .execute(s.pool())
    .await
    .unwrap();
    for intent in &waiting {
        s.make_due(*intent).await;
    }
    assert_eq!(s.drain_once().await, 2);
    assert_eq!(
        s.outcomes(waiting[0]).await[&binding.as_uuid()],
        ("failed".into(), Some("queue_full".into()))
    );
    assert_eq!(s.intent_state(waiting[0]).await.0, "done");
    assert_eq!(
        s.intent_state(waiting[1]).await,
        ("pending".into(), None, 0)
    );
}

#[tokio::test]
async fn message_intent_replays_its_run_while_the_run_queue_is_full() {
    let s = Intents::new().await;
    let binding = s.binding(MessageTrigger::Any, None).await;
    s.limit_queue(1).await;
    let crashing = Scripted::new(
        s.p(),
        Box::new(|_, _| Box::pin(async { Script::DelegateThenFail })),
    );
    let intent = s.intent(TO).await;
    s.drain(&s.admissions(crashing)).await;
    let runs = s.runs(binding).await;
    assert_eq!(runs.len(), 1, "admitted, and the queue is now full");
    s.make_due(intent).await;
    s.drain_once().await;
    assert_eq!(s.admitted(intent).await, ids(&[binding]));
    assert_eq!(s.runs(binding).await, runs);
}
