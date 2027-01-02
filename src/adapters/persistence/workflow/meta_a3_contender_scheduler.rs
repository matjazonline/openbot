//! Test observations of actual fair pages, sticky dispatch and committed chains.
use super::*;
use crate::application::workflow::lease::WorkflowWorkerId;
use crate::application::workflow::polling::{DemandTicket, FairPollPage, PollPolicy};
use crate::application::workflow::worker::fixture_observation::{
    self, Observer, Selection, Step, Verdict, observed_error,
};
use chrono::{DateTime, Utc};
use tokio::sync::{Mutex as AsyncMutex, Notify};

pub(super) struct Stage {
    pub(super) progress: ContenderProgress,
    pub(super) charges: LaneCharges,
    pub(super) fault_pending: Option<CommitFault>,
    gate: Option<CommitGate>,
}

pub(super) struct Runner {
    pub(super) case: Contenders,
    pub(super) stage: AsyncMutex<Stage>,
    pub(super) verdict: Arc<Verdict>,
    pub(super) port: PostgresPersistence,
    pub(super) poll: PollPolicy,
    stage_bound: Instant,
}

impl Runner {
    pub(super) fn new(
        case: Contenders,
        worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    ) -> Self {
        let stage_bound = case.first_started + case.order.stage();
        let progress = ContenderProgress {
            early: EarlyProgress::new(case.first_started),
            clocks: case
                .roots
                .map(|_| A3FixtureProgress::new(case.first_started)),
            terminal: [None, None],
            both: false,
            paid_at_checkpoint: LaneCharges::default(),
            recovery: None,
        };
        Self {
            case,
            stage: AsyncMutex::new(Stage {
                progress,
                charges: LaneCharges::default(),
                fault_pending: CommitFault::selected(),
                gate: None,
            }),
            verdict: Arc::default(),
            port: worker.port.clone(),
            poll: worker.poll,
            stage_bound,
        }
    }

    pub(super) async fn run(
        self: &Arc<Self>,
        worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
        cancel: &CancellationToken,
    ) {
        let initial = self.sample(&mut *self.stage.lock().await).await;
        if let Err(error) = initial {
            self.fail("initial contender observer", error);
            return;
        }
        Box::pin(self.run_phase(worker, cancel)).await;
        let restart = self
            .stage
            .lock()
            .await
            .progress
            .recovery
            .as_ref()
            .map(|r| r.worker);
        if let Some(worker_id) = restart
            && !self.stage.lock().await.progress.both
            && self.verdict.first().is_none()
        {
            let replacement = WorkflowWorker {
                port: worker.port,
                handler: worker.handler,
                notices: worker.notices,
                worker: worker_id,
                lease: worker.lease,
                poll: worker.poll,
                active_jobs: worker.active_jobs,
                monitoring: worker.monitoring,
            };
            Box::pin(self.run_phase(&replacement, cancel)).await;
        }
        if let Some(gate) = &mut self.stage.lock().await.gate {
            // No dispatch is still using this gate. A capacity defer may have
            // left it armed before the fixture hit a different assertion.
            drain_commit_fault(gate, &self.port).await;
        }
    }

    async fn run_phase(
        self: &Arc<Self>,
        worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
        cancel: &CancellationToken,
    ) {
        let shutdown = CancellationToken::new();
        let joined = CancellationToken::new();
        let wake = Notify::new();
        tokio::join!(
            async {
                worker.run_observed(&wake, &shutdown, self.clone()).await;
                joined.cancel();
            },
            async {
                let mut next = Instant::now();
                loop {
                    tokio::select! {
                        biased;
                        _ = joined.cancelled() => return,
                        _ = tokio::time::sleep_until(next) => {},
                    }
                    if let Ok(mut stage) = self.stage.try_lock() {
                        // While a dispatch owns this lock, its concurrent observer
                        // samples the same progress and waits for normal step cleanup.
                        if let Err(error) = self.sample(&mut stage).await {
                            self.fail("idle contender observer", error);
                            shutdown.cancel();
                        }
                        if cancel.is_cancelled() {
                            self.fail("contender stage", "cancelled before proof completed");
                            shutdown.cancel();
                        }
                        if stage.progress.both {
                            shutdown.cancel();
                        }
                        next = stage.progress.next_alarm(self.stage_bound);
                    }
                    let now = Instant::now();
                    next = if next > now {
                        next.min(now + Duration::from_millis(150))
                    } else {
                        now + Duration::from_millis(150)
                    };
                }
            },
        );
    }

    fn fail(&self, context: impl std::fmt::Display, error: impl std::fmt::Display) {
        self.verdict.fail(self.case.first_started, context, error);
    }

    fn require_stage_time(&self) -> Result<(), String> {
        if Instant::now() > self.stage_bound {
            return Err("the original two-contender stage deadline elapsed".into());
        }
        Ok(())
    }

    async fn sample(&self, stage: &mut Stage) -> Result<(), String> {
        self.case
            .observe(&self.port, &mut stage.progress, None)
            .await?;
        sample_charges(&self.port, &mut stage.charges).await?;
        self.require_stage_time()
    }
}

async fn sample_charges(p: &PostgresPersistence, charges: &mut LaneCharges) -> Result<(), String> {
    let mut read = a3_progress_read(p).await?;
    charges.observe_on(&mut read).await?;
    read.rollback().await.map_err(|error| error.to_string())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(in crate::adapters::persistence::workflow::tests) struct Position {
    root_id: Uuid,
    binding_id: Uuid,
    step_id: String,
    protected: bool,
    variant_id: Option<String>,
    ordinal: i32,
    park: Option<Uuid>,
    generation: Option<Uuid>,
    job_state: String,
    run_state: String,
    unopened: bool,
    run_at: DateTime<Utc>,
    financial_due: Option<DateTime<Utc>>,
    statement_at: DateTime<Utc>,
}

impl Position {
    pub(in crate::adapters::persistence::workflow::tests) async fn read(
        p: &PostgresPersistence,
        selection: Selection,
    ) -> Result<Self, String> {
        let position = Self::snapshot(p, selection.candidate.scope).await?;
        let received_utc = Utc::now();
        let received = Instant::now();
        let proven = position.require_due(selection, received_utc);
        eprintln!(
            "R47 dispatch witness for {selection:?} received {received:?} UTC {received_utc}, read elapsed {:?}: {position:?}, due={}",
            received - selection.selected,
            proven.is_ok(),
        );
        proven?;
        Ok(position)
    }

    pub(in crate::adapters::persistence::workflow::tests) async fn snapshot(
        p: &PostgresPersistence,
        scope: ActivationRequest,
    ) -> Result<Self, String> {
        tokio::time::timeout(Duration::from_secs(2), sqlx::query_as::<_, Self>(
            "SELECT r.lineage_root_run_id AS root_id,r.binding_id,e.step_id,
                    r.meta_financial_scope IS NOT NULL AS protected,r.input->>'variant_id' AS variant_id,
                    j.attempt_ordinal AS ordinal,j.meta_financial_park_attempt AS park,
                    j.execution_generation AS generation,j.status AS job_state,r.state AS run_state,
                    e.activated_at IS NULL AND e.completed_at IS NULL AS unopened,
                    j.run_at,j.meta_financial_retry_at AS financial_due,statement_timestamp() AS statement_at
               FROM workflow_runs r
               JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
               JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
              WHERE (r.company_id,r.id,e.id,j.id)=($1,$2,$3,$4)",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(scope.job.0).fetch_optional(p.pool())).await
            .map_err(|_| "bounded dispatch read expired".to_owned())?
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "the selected scoped position was missing".to_owned())
    }

    pub(in crate::adapters::persistence::workflow::tests) fn require_same_position(
        &self,
        saved: &Self,
    ) -> Result<(), String> {
        if self.ordinal != saved.ordinal
            || self.park != saved.park
            || self.generation != saved.generation
            || self.run_at != saved.run_at
            || self.financial_due != saved.financial_due
            || self.job_state != saved.job_state
            || self.run_state != saved.run_state
        {
            return Err(format!(
                "the committed position changed from {saved:?} to {self:?}"
            ));
        }
        Ok(())
    }

    fn require_due(&self, selection: Selection, received_utc: DateTime<Utc>) -> Result<(), String> {
        if !(selection.selected_utc..=received_utc).contains(&self.statement_at) {
            return Err(format!(
                "the same-host statement clock is unproved: {self:?}"
            ));
        }
        let due_by = selection.selected_utc.min(self.statement_at);
        let not_due = match selection.candidate.work {
            PollWork::Job => {
                self.run_at > due_by || self.financial_due.is_some_and(|due| due > due_by)
            }
            PollWork::Wait => self.financial_due.is_some_and(|due| due > due_by),
            PollWork::ExpiredRun
            | PollWork::ExpiredLease
            | PollWork::ExhaustedPending
            | PollWork::MessageReceipt => false,
        };
        if not_due {
            return Err(format!("the selected position was not due: {self:?}"));
        }
        Ok(())
    }

    async fn exact_managed_file(
        &self,
        runner: &Runner,
        candidate: PollCandidate,
    ) -> Result<bool, String> {
        if candidate.work != PollWork::Job
            || self.root_id != runner.case.roots[1].as_uuid()
            || self.step_id != "file"
            || !self.protected
            || !self.unopened
            || self.job_state != "pending"
            || !matches!(self.run_state.as_str(), "queued" | "running")
            || self.variant_id.as_deref() != Some(&runner.case.lost.variant_id.to_string())
        {
            return Ok(false);
        }
        use crate::domain::workflow::Binding;
        let mut read = a3_progress_read(&runner.port).await?;
        let scope = candidate.scope;
        let binding = super::super::super::admission_binding::read_saved_binding(
            &mut read,
            scope.company,
            WorkflowBindingId::new(self.binding_id),
            scope.run.as_uuid(),
        )
        .await
        .map_err(|error| error.to_string())?;
        read.rollback().await.map_err(|error| error.to_string())?;
        let step = binding
            .bundle()
            .compiled()
            .graph()
            .definition()
            .steps
            .iter()
            .find_map(|(id, step)| (id.as_str() == self.step_id).then_some(step))
            .ok_or_else(|| "missing frozen file operation".to_owned())?;
        let key = crate::application::workflow::meta_publication::FILE;
        if step.step_type.as_str() != "mcp.call"
            || !matches!(step.inputs.get("tool"), Some(Binding::Literal(tool)) if tool.as_str() == Some(key))
            || !matches!(step.inputs.get("connection"), Some(Binding::Literal(connection)) if connection.as_str() == Some("marketing"))
        {
            return Err("the withheld scheduled operation did not match the managed file".into());
        }
        Ok(true)
    }
}

#[async_trait(?Send)]
impl Observer for Runner {
    fn cursor(&self, cursor: fixture_observation::CursorAdvance) {
        if cursor.next.is_some() {
            eprintln!(
                "R47 +{:.6}s worker {:?} fair cursor before commit from company {:?} to {}, jobs after {:?} through {:?}, horizon {}",
                self.case.first_started.elapsed().as_secs_f64(),
                cursor.worker,
                cursor.after_company,
                cursor.company,
                cursor.after_job,
                cursor.next,
                cursor.horizon,
            );
        }
    }

    fn poll(&self, worker: WorkflowWorkerId, page: u64, result: &AppResult<FairPollPage>) {
        match result {
            Ok(result) if !result.candidates.is_empty() => {
                eprintln!(
                    "R47 +{:.6}s worker {worker:?} fair page {page}: {result:?}",
                    self.case.first_started.elapsed().as_secs_f64()
                );
            }
            Ok(_) => {}
            Err(error) => self.fail(
                format!("worker {worker:?} fair poll {page}"),
                observed_error(error),
            ),
        }
    }

    fn withdrawal(&self, selection: Selection, ticket: DemandTicket, result: &AppResult<()>) {
        eprintln!(
            "R47 worker {:?} page {} demand {:?} withdrawal: {}",
            selection.worker,
            selection.page,
            ticket,
            result
                .as_ref()
                .map_or_else(observed_error, |()| "ok".into())
        );
        if let Err(error) = result {
            self.fail(
                format!("demand withdrawal {ticket:?} at {selection:?}"),
                observed_error(error),
            );
        }
    }

    fn spent(&self, selection: Selection) {
        eprintln!("R47 spent page budget before {selection:?}");
    }

    async fn dispatch(
        &self,
        selection: Selection,
        step: Step<'_>,
        shutdown: &CancellationToken,
    ) -> Option<AppResult<Processed>> {
        let mut state = self.stage.lock().await;
        let Stage {
            progress,
            charges,
            fault_pending,
            gate,
        } = &mut *state;
        let p = &self.port;
        let candidate = selection.candidate;
        let observed = async {
            let position = Position::read(p, selection).await?;
            let index = self
                .case
                .roots
                .iter()
                .position(|root| root.as_uuid() == position.root_id)
                .filter(|_| candidate.scope.company == self.case.company)
                .ok_or_else(|| {
                    format!(
                        "unexpected selected work in the dedicated contender topology: {position:?}"
                    )
                })?;
            let inject = if let Some(mode) = *fault_pending {
                position
                    .exact_managed_file(self, candidate)
                    .await?
                    .then_some(mode)
            } else {
                None
            };
            sample_charges(p, charges).await?;
            Ok::<_, String>((position, index, inject))
        }
        .await;
        let (position, index, inject) = match observed {
            Ok(value) => value,
            Err(error) => {
                self.fail(format!("unproved dispatch {selection:?}"), error);
                return None;
            }
        };
        let origin = match selection.origin {
            fixture_observation::DispatchOrigin::Page { demand } => {
                format!("page {}, demand {demand:?}", selection.page)
            }
            fixture_observation::DispatchOrigin::Successor { predecessor } => format!(
                "page {}, successor of {predecessor:?}, {} starts and {:?} remaining",
                selection.page, selection.chain_left, selection.chain_time
            ),
        };
        eprintln!(
            "R47 +{:.6}s dispatched {origin} {candidate:?} ordinal {} park {:?} generation {:?}: {position:?}",
            selection
                .selected
                .duration_since(self.case.first_started)
                .as_secs_f64(),
            position.ordinal,
            position.park,
            position.generation
        );
        if let Some(recovery) = progress
            .recovery
            .as_mut()
            .filter(|r| r.hold.scope == candidate.scope && !r.recovered)
        {
            assert_eq!(selection.worker, recovery.worker);
            assert_eq!(position.ordinal, recovery.hold.ordinal);
            assert!(
                recovery.alarm_missed,
                "recovery must preserve the original alarm miss"
            );
            if !recovery.floor_witnessed {
                recovery.hold.assert_mature(p).await;
                recovery.floor_witnessed = true;
            }
        }
        let mut held = None;
        let work = fixture_discovery_observation::capture(candidate.scope, async {
            if let Some(mode) = inject {
                let (exercised, result, recovery) = Box::pin(contend_through_commit_fault(
                    mode,
                    gate,
                    self,
                    selection,
                    (position.ordinal, position.park),
                    shutdown,
                ))
                .await;
                if exercised {
                    *fault_pending = None;
                    *gate = None;
                }
                held = recovery;
                result
            } else {
                Some(step.await)
            }
        });
        let ((result, discovery), observer) = Box::pin(a3_observe_while(work, async || {
            let observed = self
                .case
                .observe(p, progress, None)
                .await
                .and_then(|()| self.require_stage_time());
            if let Err(error) = &observed {
                self.fail(format!("active contender observer at {selection:?}"), error);
            }
            observed?;
            Ok(progress.next_alarm(self.stage_bound))
        }))
        .await;
        let received = self.case.first_started.elapsed().as_secs_f64();
        let checked = result.as_ref().and_then(|result| match result {
            Ok(processed) => {
                eprintln!("R47 +{received:.6}s step result {processed:?} for {selection:?}");
                Some((candidate.scope.job.0, processed.disposition))
            }
            Err(error) if held.is_some() => {
                eprintln!("R47 +{received:.6}s original owner returned the expected unresolved bound for {selection:?}: {}", observed_error(error));
                None
            }
            Err(error) if a3_retryable_fixture_rollback(error) => {
                eprintln!("R47 +{received:.6}s confirmed ordinary rollback for {selection:?}: {error}");
                None
            }
            Err(error) => {
                self.fail(format!("step returned an unexpected error at {selection:?}"), observed_error(error));
                None
            }
        });
        let owner_lost = held.is_some();
        if let Some(hold) = held {
            if result.is_none() {
                eprintln!(
                    "R47 +{received:.6}s simulated loss ended worker {:?} before a result",
                    selection.worker
                );
            }
            assert!(progress.early.closed.as_ref().is_some_and(Result::is_ok));
            assert!(progress.recovery.is_none());
            progress.recovery = Some(RecoveryControl {
                hold,
                worker: WorkflowWorkerId(Uuid::new_v4()),
                alarm_missed: false,
                floor_witnessed: false,
                recovered: false,
            });
        }
        if let Some(recovery) = progress.recovery.as_mut()
            && recovery.hold.scope == candidate.scope
            && selection.worker == recovery.worker
            && matches!(checked, Some((_, WorkDisposition::Done)))
        {
            recovery.hold.assert_recovered(p, selection.worker).await;
            recovery.recovered = true;
        }
        if observer.is_err() {
            shutdown.cancel();
        } else if let Err(error) = self
            .case
            .observe(
                p,
                progress,
                Some(ContenderCheck {
                    index,
                    processed: checked,
                    discovery,
                }),
            )
            .await
            .and_then(|()| self.require_stage_time())
        {
            self.fail(format!("completed-step observer for {selection:?}"), error);
            shutdown.cancel();
        }
        if owner_lost || progress.both {
            shutdown.cancel();
        }
        result
    }
}

#[test]
fn a3_dispatch_due_evidence_uses_the_earliest_clock_and_exact_position() {
    use crate::application::workflow::worker::fixture_observation::DispatchOrigin;
    use crate::domain::workflow::ExecutionId;
    let utc = Utc::now();
    let tick = chrono::TimeDelta::milliseconds(1);
    let received = utc + tick * 3;
    let mut position = Position {
        root_id: Uuid::new_v4(),
        binding_id: Uuid::new_v4(),
        step_id: "test".into(),
        protected: true,
        variant_id: None,
        ordinal: 1,
        park: None,
        generation: None,
        job_state: "pending".into(),
        run_state: "running".into(),
        unopened: true,
        run_at: utc,
        financial_due: Some(utc + tick),
        statement_at: utc + tick * 2,
    };
    let candidate = PollCandidate {
        scope: ActivationRequest {
            company: CompanyId::new(Uuid::new_v4()),
            run: RunId::new(position.root_id),
            execution: ExecutionId::new(Uuid::new_v4()),
            job: WorkflowJobId(Uuid::new_v4()),
        },
        work: PollWork::Job,
    };
    let mut selection = Selection {
        worker: WorkflowWorkerId(Uuid::new_v4()),
        page: 1,
        candidate,
        origin: DispatchOrigin::Page {
            demand: Some(DemandTicket(7)),
        },
        chain_left: 16,
        chain_time: Duration::from_millis(50),
        selected: Instant::now(),
        selected_utc: utc,
    };
    assert!(
        position
            .require_due(selection, received)
            .unwrap_err()
            .contains("not due")
    );
    selection.candidate.work = PollWork::Wait;
    assert!(
        position
            .require_due(selection, received)
            .unwrap_err()
            .contains("not due")
    );
    position.financial_due = None;
    position.run_at = utc + tick;
    assert!(
        position.require_due(selection, received).is_ok(),
        "a Wait has no ordinary job run_at assertion"
    );
    selection.candidate.work = PollWork::Job;
    assert!(
        position
            .require_due(selection, received)
            .unwrap_err()
            .contains("not due")
    );
    selection.selected_utc = utc + tick;
    assert!(position.require_due(selection, received).is_ok());
    for work in [
        PollWork::ExpiredRun,
        PollWork::ExpiredLease,
        PollWork::ExhaustedPending,
        PollWork::MessageReceipt,
    ] {
        selection.candidate.work = work;
        position.financial_due = Some(utc + tick * 4);
        assert!(position.require_due(selection, received).is_ok());
    }
    let original = position.clone();
    position.ordinal += 1;
    assert!(position.require_same_position(&original).is_err());
    position.ordinal = original.ordinal;
    position.park = Some(Uuid::new_v4());
    assert!(position.require_same_position(&original).is_err());
    position.statement_at = utc;
    assert!(
        position
            .require_due(selection, received)
            .unwrap_err()
            .contains("clock is unproved")
    );
}
