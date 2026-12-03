//! B10-D1: a worker takes the successor its own committed step names at once, not at the next
//! poll. Every worker here polls every ten seconds, so a run that finishes within `until_state`'s
//! five seconds was carried by chaining, not by polling.
use super::*;

struct Chained {
    calls: AtomicUsize,
    output: Value,
}
#[async_trait]
impl WorkflowHandler for Chained {
    fn supports(&self, _: &WorkflowStepKind) -> bool {
        true
    }
    async fn execute(&self, _: &WorkflowStepKind, _: &ClaimedWorkflow) -> WorkflowHandlerOutcome {
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(20)).await;
        WorkflowHandlerOutcome::Completed(Ok(self.output.clone()))
    }
}
fn chained(output: Value) -> Chained {
    Chained {
        calls: AtomicUsize::new(0),
        output,
    }
}
fn history() -> Value {
    json!({"items":[],"token_count":0,"omitted":0})
}

/// Three `context.history` I/O steps in a row.
fn three_io_steps() -> Value {
    let mut source = lease_source();
    let step = source["steps"]["start"].clone();
    for (name, next) in [("second", "third"), ("third", "$end")] {
        source["steps"][name] = step.clone();
        source["steps"][name]["routes"]["success"] = json!(next);
    }
    source["steps"]["start"]["routes"]["success"] = json!("second");
    source
}

fn slow_poll<'a, H: WorkflowHandler>(
    p: &'a PostgresPersistence,
    h: &'a H,
    id: WorkflowWorkerId,
    page_size: u16,
) -> WorkflowWorker<'a, PostgresPersistence, H> {
    WorkflowWorker {
        poll: PollPolicy::new(Duration::from_secs(10), page_size).unwrap(),
        worker: id,
        ..polling(p, h)
    }
}

#[tokio::test]
async fn workflow_chain_runs_committed_io_successors_without_polling() {
    let (f, scope) = fixture_source(three_io_steps()).await;
    let p = f.persistence();
    let handler = chained(history());
    let runner = slow_poll(p, &handler, worker(), 2);
    let (wakeup, cancel) = (Notify::new(), CancellationToken::new());
    tokio::join!(runner.run(&wakeup, &cancel), async {
        until_state(p, scope, "succeeded").await;
        cancel.cancel();
    });
    assert_eq!(handler.calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn workflow_chain_stops_at_the_page_budget_until_the_next_poll() {
    let (f, scope) = fixture_source(three_io_steps()).await;
    let p = f.persistence();
    let handler = chained(history());
    // A one-candidate page buys one successor: the third step waits for the next poll.
    let runner = slow_poll(p, &handler, worker(), 1);
    let (wakeup, cancel) = (Notify::new(), CancellationToken::new());
    tokio::join!(runner.run(&wakeup, &cancel), async {
        tokio::time::timeout(Duration::from_secs(5), async {
            while handler.calls.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel();
    });
    assert_eq!(handler.calls.load(Ordering::SeqCst), 2);
    assert_ne!(run_state(p, scope).await, "succeeded");
}

#[tokio::test]
async fn workflow_chain_two_workers_run_each_step_once() {
    let (f, scope) = fixture_source(three_io_steps()).await;
    let p = f.persistence();
    let handler = chained(history());
    let left = slow_poll(p, &handler, WorkflowWorkerId(Uuid::new_v4()), 2);
    let right = slow_poll(p, &handler, WorkflowWorkerId(Uuid::new_v4()), 2);
    let (wakeup, cancel) = (Notify::new(), CancellationToken::new());
    tokio::join!(
        left.run(&wakeup, &cancel),
        right.run(&wakeup, &cancel),
        async {
            until_state(p, scope, "succeeded").await;
            cancel.cancel();
        }
    );
    assert_eq!(handler.calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn workflow_chain_a_failed_step_names_no_successor() {
    let (f, scope) = fixture_source(three_io_steps()).await;
    let p = f.persistence();
    // Output that fails the step's validation settles a failure: nothing to continue on.
    let handler = chained(json!({"unexpected":true}));
    let runner = slow_poll(p, &handler, worker(), 2);
    let (wakeup, cancel) = (Notify::new(), CancellationToken::new());
    tokio::join!(runner.run(&wakeup, &cancel), async {
        tokio::time::timeout(Duration::from_secs(5), async {
            while handler.calls.load(Ordering::SeqCst) < 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel();
    });
    assert_eq!(handler.calls.load(Ordering::SeqCst), 1);
    assert_ne!(run_state(p, scope).await, "succeeded");
}

#[tokio::test]
async fn workflow_chain_a_resumed_wait_continues_on_its_successor() {
    let (f, scope) = fixture_source(wait_source(false)).await;
    let p = f.persistence();
    p.park_wait(scope).await.unwrap().unwrap();
    recorded(p, signal(scope)).await.unwrap();
    let handler = chained(history());
    let runner = slow_poll(p, &handler, worker(), 2);
    let (wakeup, cancel) = (Notify::new(), CancellationToken::new());
    // One scan resumes the wait, and its pure `finish` successor runs in the same pass.
    tokio::join!(runner.run(&wakeup, &cancel), async {
        until_state(p, scope, "succeeded").await;
        cancel.cancel();
    });
}
