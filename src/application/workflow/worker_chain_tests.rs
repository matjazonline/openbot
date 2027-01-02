//! The run loop's successor chain (B10-D1) against a scripted port: what a successor's result does
//! to the page, the per-page budget, shutdown, and which results never continue. Steps are pure
//! batches, refused I/O claims, unknown kinds and waits, so no handler runs. Every port method a
//! case does not script panics.
use super::*;
use crate::application::workflow::authorization::WorkflowActor;
use crate::application::workflow::channel_reply::{FinalizationProgress, WorkflowFinalizations};
use crate::domain::workflow::{ExecutionId, RunId};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use uuid::Uuid;

const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone)]
enum Step {
    /// A pure batch committing `completed` steps, naming `next`, taking `takes`.
    Pure {
        disposition: BatchDisposition,
        completed: u8,
        next: Option<ActivationRequest>,
        takes: Duration,
    },
    PureFails,
    /// A supported I/O kind whose claim is refused (held elsewhere, not due): `Deferred`.
    ClaimRefused,
    Unknown,
}

fn pure(next: Option<ActivationRequest>) -> Step {
    Step::Pure {
        disposition: BatchDisposition::Yielded,
        completed: 1,
        next,
        takes: Duration::ZERO,
    }
}

fn activation(company: Uuid) -> ActivationRequest {
    ActivationRequest {
        company: super::super::CompanyId::new(company),
        run: RunId::new(Uuid::new_v4()),
        execution: ExecutionId::new(Uuid::new_v4()),
        job: WorkflowJobId(Uuid::new_v4()),
    }
}

fn job(scope: ActivationRequest) -> PollCandidate {
    PollCandidate {
        scope,
        work: PollWork::Job,
    }
}

#[derive(Default)]
struct Script {
    pages: Mutex<VecDeque<AppResult<FairPollPage>>>,
    polls: Mutex<Vec<Instant>>,
    steps: Mutex<HashMap<Uuid, Step>>,
    waits: Mutex<HashMap<Uuid, WaitProgress>>,
    /// Jobs whose step ran, in order: `advance_pure` or the claim attempt.
    ran: Mutex<Vec<WorkflowJobId>>,
    withdrawn: Mutex<Vec<i64>>,
    started: Notify,
    fail_once: Mutex<HashMap<Uuid, AppError>>,
    withdrawal_error: Mutex<Option<AppError>>,
}

impl Script {
    fn page(&self, candidates: Vec<PollCandidate>, demand: Option<i64>) {
        self.pages.lock().unwrap().push_back(Ok(FairPollPage {
            candidates,
            demand: demand.map(DemandTicket),
        }));
    }
    fn step(&self, scope: ActivationRequest, step: Step) {
        self.steps.lock().unwrap().insert(scope.job.0, step);
    }
    fn ran(&self, scope: ActivationRequest) -> bool {
        self.ran.lock().unwrap().contains(&scope.job)
    }
    fn ran_count(&self) -> usize {
        self.ran.lock().unwrap().len()
    }
    fn polls(&self) -> usize {
        self.polls.lock().unwrap().len()
    }
    fn scripted(&self, scope: ActivationRequest) -> Step {
        self.steps.lock().unwrap()[&scope.job.0].clone()
    }
}

fn unscripted() -> ! {
    panic!("port method not scripted for this case")
}

#[async_trait]
impl WorkflowPolling for Script {
    async fn poll_work(&self, _: Option<PollCursor>, _: u16) -> AppResult<PollPage> {
        unscripted()
    }
    async fn expire_run(&self, _: ActivationRequest) -> AppResult<bool> {
        unscripted()
    }
    async fn step_kind(&self, scope: ActivationRequest) -> AppResult<WorkflowStepKind> {
        let kind = match self.scripted(scope) {
            Step::Pure { .. } | Step::PureFails => "data.map",
            Step::ClaimRefused => "context.history",
            Step::Unknown => "scripted.unknown",
        };
        Ok(WorkflowStepKind(kind.into()))
    }
}

#[async_trait]
impl WorkflowFairPolling for Script {
    async fn poll_fair(&self, _: WorkflowWorkerId, _: u16) -> AppResult<FairPollPage> {
        self.polls.lock().unwrap().push(Instant::now());
        let page = self.pages.lock().unwrap().pop_front();
        page.unwrap_or_else(|| {
            Ok(FairPollPage {
                candidates: vec![],
                demand: None,
            })
        })
    }
    async fn withdraw_demand(&self, _: WorkflowWorkerId, ticket: DemandTicket) -> AppResult<()> {
        self.withdrawn.lock().unwrap().push(ticket.0);
        self.withdrawal_error
            .lock()
            .unwrap()
            .take()
            .map_or(Ok(()), Err)
    }
}

#[async_trait]
impl WorkflowBatch for Script {
    async fn advance_pure(
        &self,
        scope: ActivationRequest,
        _: BatchBudget,
    ) -> AppResult<BatchResult> {
        self.ran.lock().unwrap().push(scope.job);
        self.started.notify_one();
        if let Some(error) = self.fail_once.lock().unwrap().remove(&scope.job.0) {
            return Err(error);
        }
        match self.scripted(scope) {
            Step::Pure {
                disposition,
                completed,
                next,
                takes,
            } => {
                tokio::time::sleep(takes).await;
                Ok(BatchResult {
                    disposition,
                    response_disposition: None,
                    completed,
                    last: scope,
                    continuation: next,
                })
            }
            Step::PureFails => Err(AppError::Database("scripted pure failure".into())),
            _ => unscripted(),
        }
    }
}

#[async_trait]
impl WorkflowWaits for Script {
    async fn park_wait(&self, _: ActivationRequest) -> AppResult<Option<ParkedWorkflow>> {
        unscripted()
    }
    async fn park_integration_card(
        &self,
        _: ActivationRequest,
        _: &crate::application::workflow::decisions::DecisionNotices,
    ) -> AppResult<Option<ParkedIntegrationCard>> {
        unscripted()
    }
    async fn integration_card_wait(
        &self,
        _: crate::application::workflow::CompanyId,
        _: crate::domain::workflow::RunId,
        _: Option<&str>,
    ) -> AppResult<CardWaitMatch> {
        unscripted()
    }
    async fn record_event(&self, _: WorkflowEvent) -> AppResult<EventIngress> {
        unscripted()
    }
    async fn event_wait(
        &self,
        _: crate::application::workflow::CompanyId,
        _: crate::domain::workflow::RunId,
        _: &str,
        _: &str,
    ) -> AppResult<Option<ActivationRequest>> {
        unscripted()
    }
    async fn deliver_reply(&self, _: IngressReply) -> AppResult<ReplyIngress> {
        unscripted()
    }
    async fn resume_wait(&self, scope: ActivationRequest) -> AppResult<WaitProgress> {
        Ok(self
            .waits
            .lock()
            .unwrap()
            .remove(&scope.job.0)
            .expect("scripted wait"))
    }
    async fn sweep_waits(&self, _: u16) -> AppResult<u16> {
        unscripted()
    }
    async fn consume_message_receipts(
        &self,
        _: ActivationRequest,
        _: LeasePolicy,
    ) -> AppResult<u16> {
        unscripted()
    }
}

#[async_trait]
impl WorkflowChildren for Script {
    async fn park_child(&self, _: ActivationRequest) -> AppResult<Option<ParkedWorkflow>> {
        unscripted()
    }
}

#[async_trait]
impl WorkflowDecisions for Script {
    async fn park_decision(
        &self,
        _: ActivationRequest,
        _: &DecisionNotices,
    ) -> AppResult<Option<ParkedWorkflow>> {
        unscripted()
    }
    async fn submit_decision(&self, _: SubmitDecision) -> AppResult<DecisionSubmission> {
        unscripted()
    }
    async fn add_decision_comment(&self, _: AddDecisionComment) -> AppResult<DecisionComment> {
        unscripted()
    }
    async fn read_decision(
        &self,
        _: super::super::CompanyId,
        _: WorkflowActor,
        _: DecisionId,
    ) -> AppResult<DecisionView> {
        unscripted()
    }
}

#[async_trait]
impl WorkflowLeases for Script {
    async fn claim_io(
        &self,
        scope: ActivationRequest,
        _: WorkflowWorkerId,
        _: LeasePolicy,
    ) -> AppResult<Option<ClaimedWorkflow>> {
        self.ran.lock().unwrap().push(scope.job);
        Ok(None)
    }
    async fn renew_io(&self, _: WorkflowFence, _: LeasePolicy) -> AppResult<Option<LeaseWindow>> {
        unscripted()
    }
    async fn validate_io(&self, _: WorkflowFence, _: LeasePolicy) -> AppResult<bool> {
        unscripted()
    }
    async fn release_io(
        &self,
        _: WorkflowFence,
        _: LeasePolicy,
        _: LeaseReleaseCause,
    ) -> AppResult<bool> {
        unscripted()
    }
    async fn confirm_suspension(
        &self,
        _: WorkflowFence,
        _: crate::domain::workflow::WaitId,
    ) -> AppResult<bool> {
        unscripted()
    }
}

#[async_trait]
impl WorkflowLeaseRecovery for Script {
    async fn retire_exhausted_work(&self, _: ActivationRequest, _: LeasePolicy) -> AppResult<bool> {
        unscripted()
    }
    async fn retire_expired_io(&self, _: ActivationRequest, _: LeasePolicy) -> AppResult<bool> {
        unscripted()
    }
}

#[async_trait]
impl WorkflowCompletion for Script {
    async fn advance_protected_result(
        &self,
        _: ActivationRequest,
        _: WorkflowWorkerId,
        _: LeasePolicy,
    ) -> AppResult<ProtectedResultProgress> {
        Ok(ProtectedResultProgress::NoResult)
    }

    async fn complete_io(
        &self,
        _: FencedWorkflowResult,
    ) -> AppResult<Option<CommittedWorkflowStep>> {
        unscripted()
    }
}

#[async_trait]
impl WorkflowFinalizations for Script {
    async fn resume_finalization(&self, _: ActivationRequest) -> AppResult<FinalizationProgress> {
        Ok(FinalizationProgress::Unstaged)
    }
}

#[async_trait]
impl WorkflowGuardFailure for Script {
    async fn fail_run_on_guard(&self, _: GuardFailure) -> AppResult<GuardFailureOutcome> {
        unscripted()
    }
}

struct NoHandler;
#[async_trait]
impl WorkflowHandler for NoHandler {
    fn supports(&self, _: &WorkflowStepKind) -> bool {
        true
    }
    async fn execute(&self, _: &WorkflowStepKind, _: &ClaimedWorkflow) -> WorkflowHandlerOutcome {
        unreachable!("every scripted claim is refused")
    }
}

fn worker<'a>(script: &'a Script, page_size: u16) -> WorkflowWorker<'a, Script, NoHandler> {
    WorkflowWorker {
        port: script,
        handler: &NoHandler,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(3)).unwrap(),
        poll: PollPolicy::new(INTERVAL, page_size).unwrap(),
        active_jobs: None,
        monitoring: None,
    }
}

/// Runs the loop until `done` holds after a poll, then stops it.
async fn run_until(script: &Script, page_size: u16, done: impl Fn(&Script) -> bool) {
    let (wakeup, cancel) = (Notify::new(), CancellationToken::new());
    let runner = worker(script, page_size);
    tokio::join!(runner.run(&wakeup, &cancel), async {
        while !done(script) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        cancel.cancel();
    });
}

#[tokio::test(start_paused = true)]
async fn worker_chain_deferred_successor_ends_its_chain_not_the_page() {
    let script = Script::default();
    let company = Uuid::new_v4();
    let (first, held, other) = (
        activation(company),
        activation(company),
        activation(company),
    );
    script.step(first, pure(Some(held)));
    script.step(held, Step::ClaimRefused);
    script.step(other, pure(None));
    script.page(vec![job(first), job(other)], None);
    run_until(&script, 16, |s| s.ran(other)).await;
    assert!(script.ran(held), "the successor was attempted");
    assert_eq!(
        script.polls(),
        1,
        "the rest of the page ran in the same pass"
    );
}

#[tokio::test(start_paused = true)]
async fn worker_chain_unsupported_successor_keeps_the_page_demand() {
    let script = Script::default();
    let company = Uuid::new_v4();
    let (first, unknown, polled_unknown) = (
        activation(company),
        activation(company),
        activation(company),
    );
    script.step(first, pure(Some(unknown)));
    script.step(unknown, Step::Unknown);
    script.step(polled_unknown, Step::Unknown);
    script.page(vec![job(first)], Some(7));
    // Contrast: the polled candidate's own `Unsupported` still withdraws its page's demand.
    script.page(vec![job(polled_unknown)], Some(8));
    run_until(&script, 16, |s| s.polls() >= 3).await;
    assert_eq!(*script.withdrawn.lock().unwrap(), vec![8]);
}

#[tokio::test(start_paused = true)]
async fn worker_chain_poison_page_never_rescans_early() {
    let script = Script::default();
    let company = Uuid::new_v4();
    let (a, b) = (activation(company), activation(company));
    script.step(a, Step::PureFails);
    script.step(b, Step::PureFails);
    script.page(vec![job(a), job(b)], None);
    script.page(vec![job(a), job(b)], None);
    run_until(&script, 2, |s| s.polls() >= 3).await;
    assert_eq!(
        script.ran_count(),
        4,
        "each failing candidate ran once per page, nothing chained"
    );
    let polls = script.polls.lock().unwrap().clone();
    for pair in polls.windows(2) {
        assert!(
            pair[1] - pair[0] >= INTERVAL,
            "a failing page waits a full interval"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn worker_chain_time_budget_ends_chaining_for_the_page() {
    let script = Script::default();
    let company = Uuid::new_v4();
    let chain: Vec<_> = (0..6).map(|_| activation(company)).collect();
    for pair in chain.windows(2) {
        script.step(
            pair[0],
            Step::Pure {
                disposition: BatchDisposition::Yielded,
                completed: 1,
                next: Some(pair[1]),
                takes: Duration::from_millis(400),
            },
        );
    }
    script.step(chain[5], pure(None));
    script.page(vec![job(chain[0])], None);
    run_until(&script, 16, |s| s.polls() >= 2).await;
    // One interval of successor time: 400 + 400 + 400 ms, the third admitted with 200 ms left.
    assert_eq!(
        *script.ran.lock().unwrap(),
        chain[..4].iter().map(|a| a.job).collect::<Vec<_>>()
    );
}

#[tokio::test(start_paused = true)]
async fn worker_chain_shutdown_stops_a_chain_mid_step() {
    let script = Script::default();
    let company = Uuid::new_v4();
    let (first, slow, never) = (
        activation(company),
        activation(company),
        activation(company),
    );
    script.step(first, pure(Some(slow)));
    script.step(
        slow,
        Step::Pure {
            disposition: BatchDisposition::Yielded,
            completed: 1,
            next: Some(never),
            takes: Duration::from_secs(30),
        },
    );
    script.step(never, pure(None));
    script.page(vec![job(first)], None);
    let (wakeup, cancel) = (Notify::new(), CancellationToken::new());
    let runner = worker(&script, 16);
    tokio::join!(runner.run(&wakeup, &cancel), async {
        while !script.ran(slow) {
            script.started.notified().await;
        }
        cancel.cancel();
    });
    assert!(!script.ran(never));
}

#[tokio::test(start_paused = true)]
async fn worker_chain_another_company_runs_in_the_same_page() {
    let script = Script::default();
    let (busy, quiet) = (Uuid::new_v4(), Uuid::new_v4());
    let chain: Vec<_> = (0..40).map(|_| activation(busy)).collect();
    for pair in chain.windows(2) {
        script.step(pair[0], pure(Some(pair[1])));
    }
    script.step(chain[39], pure(None));
    let other = activation(quiet);
    script.step(other, pure(None));
    script.page(vec![job(chain[0]), job(other)], None);
    run_until(&script, 16, |s| s.ran(other)).await;
    assert_eq!(script.polls(), 1);
    // The busy run got its page's worth of successors, then the other company's job ran.
    assert_eq!(script.ran_count(), 1 + 16 + 1);
}

#[tokio::test(start_paused = true)]
async fn worker_chain_a_reopened_agent_job_runs_without_a_poll() {
    let script = Script::default();
    let parked = activation(Uuid::new_v4());
    script
        .waits
        .lock()
        .unwrap()
        .insert(parked.job.0, WaitProgress::Continued);
    script.step(parked, pure(None));
    script.page(
        vec![PollCandidate {
            scope: parked,
            work: PollWork::Wait,
        }],
        None,
    );
    run_until(&script, 16, |s| s.ran(parked)).await;
    assert_eq!(script.polls(), 1);
}

#[tokio::test(start_paused = true)]
async fn worker_chain_replays_and_errors_never_continue() {
    let script = Script::default();
    let company = Uuid::new_v4();
    let (replayed, failing, after_replay, last) = (
        activation(company),
        activation(company),
        activation(company),
        activation(company),
    );
    script.step(
        replayed,
        Step::Pure {
            disposition: BatchDisposition::Replay,
            completed: 0,
            next: Some(after_replay),
            takes: Duration::ZERO,
        },
    );
    script.step(after_replay, pure(None));
    script.step(failing, Step::PureFails);
    script.step(last, pure(None));
    script.page(vec![job(replayed), job(failing), job(last)], None);
    run_until(&script, 16, |s| s.ran(last)).await;
    assert!(!script.ran(after_replay));
    assert_eq!(script.ran_count(), 3);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReturnSeam {
    Poll,
    Page,
    Chain,
    Withdrawal,
}

struct ObservedSchedule {
    started: Instant,
    verdict: fixture_observation::Verdict,
    completed: Mutex<Vec<(fixture_observation::Selection, Processed)>>,
    spent: Mutex<Vec<fixture_observation::Selection>>,
}

impl ObservedSchedule {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            verdict: fixture_observation::Verdict::default(),
            completed: Mutex::default(),
            spent: Mutex::default(),
        }
    }

    fn fail(&self, seam: ReturnSeam, error: &AppError) {
        self.verdict.fail(
            self.started,
            format!("{seam:?}"),
            fixture_observation::observed_error(error),
        );
    }
}

#[async_trait(?Send)]
impl fixture_observation::Observer for ObservedSchedule {
    fn poll(&self, _: WorkflowWorkerId, _: u64, result: &AppResult<FairPollPage>) {
        if let Err(error) = result {
            self.fail(ReturnSeam::Poll, error);
        }
    }

    fn withdrawal(
        &self,
        _: fixture_observation::Selection,
        _: DemandTicket,
        result: &AppResult<()>,
    ) {
        if let Err(error) = result {
            self.fail(ReturnSeam::Withdrawal, error);
        }
    }

    fn spent(&self, selection: fixture_observation::Selection) {
        self.spent.lock().unwrap().push(selection);
    }

    async fn dispatch(
        &self,
        selection: fixture_observation::Selection,
        step: fixture_observation::Step<'_>,
        _: &CancellationToken,
    ) -> Option<AppResult<Processed>> {
        let result = step.await;
        match &result {
            Ok(value) => self.completed.lock().unwrap().push((selection, *value)),
            Err(error) if fixture_observation::a3_retryable_fixture_rollback(error) => {}
            Err(error) => self.fail(
                match selection.origin {
                    DispatchOrigin::Page { .. } => ReturnSeam::Page,
                    DispatchOrigin::Successor { .. } => ReturnSeam::Chain,
                },
                error,
            ),
        }
        Some(result)
    }
}

async fn observed_run(
    script: &Script,
    observer: &std::sync::Arc<ObservedSchedule>,
    page_size: u16,
    end: ActivationRequest,
) {
    let (wake, cancel) = (Notify::new(), CancellationToken::new());
    let worker = worker(script, page_size);
    let original_deadline = Instant::now() + Duration::from_secs(8);
    tokio::time::timeout_at(original_deadline, async {
        tokio::join!(
            worker.run_observed(&wake, &cancel, observer.clone()),
            async {
                loop {
                    if observer
                        .completed
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|(selection, result)| {
                            selection.candidate.scope == end && *result == Processed::DONE
                        })
                    {
                        cancel.cancel();
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        );
    })
    .await
    .expect("the later successful result must actually occur before its deadline");
}

#[tokio::test(start_paused = true)]
async fn worker_fixture_keeps_actual_first_failure_through_later_success() {
    let conflict =
        || AppError::Conflict("Native publication awaits reconciliation or original lookup".into());
    let rollback = || AppError::Conflict("Workflow lease transaction timed out".into());
    for (seam, error, expected) in [
        (ReturnSeam::Page, conflict(), true),
        (ReturnSeam::Chain, conflict(), true),
        (ReturnSeam::Poll, rollback(), true),
        (ReturnSeam::Withdrawal, rollback(), true),
        (ReturnSeam::Page, rollback(), false),
        (
            ReturnSeam::Page,
            AppError::Conflict("Workflow batch transaction timed out".into()),
            false,
        ),
        (
            ReturnSeam::Page,
            AppError::DatabaseTimeout(
                "Workflow lease.claim not applied: persistence bound elapsed before commit".into(),
            ),
            false,
        ),
        (
            ReturnSeam::Page,
            AppError::Conflict("Workflow lease.claim commit outcome unknown".into()),
            true,
        ),
    ] {
        let script = Script::default();
        let company = Uuid::new_v4();
        let (first, recovered) = (activation(company), activation(company));
        script.step(recovered, pure(None));
        match seam {
            ReturnSeam::Page => {
                script.page(vec![job(recovered)], Some(7));
                script
                    .fail_once
                    .lock()
                    .unwrap()
                    .insert(recovered.job.0, error);
            }
            ReturnSeam::Chain => {
                script.step(first, pure(Some(recovered)));
                script.page(vec![job(first)], None);
                script
                    .fail_once
                    .lock()
                    .unwrap()
                    .insert(recovered.job.0, error);
            }
            ReturnSeam::Poll => script.pages.lock().unwrap().push_back(Err(error)),
            ReturnSeam::Withdrawal => {
                script.step(first, Step::Unknown);
                script.page(vec![job(first)], Some(8));
                *script.withdrawal_error.lock().unwrap() = Some(error);
            }
        }
        script.page(vec![job(recovered)], None);
        let observer = std::sync::Arc::new(ObservedSchedule::new());
        observed_run(&script, &observer, 16, recovered).await;
        let first = observer.verdict.first();
        assert_eq!(first.is_some(), expected, "{seam:?}: {first:?}");
        if let Some(first) = first {
            assert!(first.contains(&format!(" {seam:?}:")), "{first}");
            if seam == ReturnSeam::Chain {
                assert!(
                    first.contains("Native publication awaits reconciliation or original lookup")
                );
            }
        }
        if seam == ReturnSeam::Withdrawal {
            assert_eq!(script.withdrawn.lock().unwrap().as_slice(), [8]);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn worker_fixture_uses_named_successor_in_both_uuid_orders_and_reports_spent_budget() {
    for (successor_first, budget_spent) in
        [(true, false), (false, false), (true, true), (false, true)]
    {
        let script = Script::default();
        let company = Uuid::new_v4();
        let (first, intermediate, mut successor, mut sibling) = (
            activation(company),
            activation(company),
            activation(company),
            activation(company),
        );
        let mut jobs = [successor.job.0, sibling.job.0];
        jobs.sort();
        successor.job.0 = jobs[usize::from(!successor_first)];
        sibling.job.0 = jobs[usize::from(successor_first)];
        script.step(first, pure(Some(intermediate)));
        script.step(intermediate, pure(Some(successor)));
        script.step(successor, pure(None));
        script.step(sibling, pure(None));
        script.page(vec![job(first)], None);
        script.page(vec![job(sibling)], None);
        if budget_spent {
            script.page(vec![job(successor)], None);
        }
        let observer = std::sync::Arc::new(ObservedSchedule::new());
        observed_run(
            &script,
            &observer,
            if budget_spent { 1 } else { 16 },
            if budget_spent { successor } else { sibling },
        )
        .await;
        let completed = observer.completed.lock().unwrap();
        let selected = completed
            .iter()
            .map(|(selection, _)| selection.candidate.scope)
            .collect::<Vec<_>>();
        if budget_spent {
            assert_eq!(selected, [first, intermediate, sibling, successor]);
            let spent = observer.spent.lock().unwrap();
            assert_eq!(spent.len(), 1);
            assert_eq!(spent[0].candidate.scope, successor);
            assert_eq!(spent[0].chain_left, 0);
            assert!(matches!(
                completed[3].0.origin,
                DispatchOrigin::Page { demand: None }
            ));
        } else {
            assert_eq!(selected, [first, intermediate, successor, sibling]);
            assert!(
                matches!(completed[2].0.origin, DispatchOrigin::Successor { predecessor } if predecessor.scope == intermediate)
            );
            assert_eq!(completed[2].0.page, completed[0].0.page);
        }
        observer.verdict.assert_clear();
    }
}
