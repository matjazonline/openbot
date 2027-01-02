//! Scoped observations of the worker loop in tests. Production builds omit this seam.
use super::*;

#[derive(Debug, Clone, Copy)]
pub(crate) enum DispatchOrigin {
    Page { demand: Option<DemandTicket> },
    Successor { predecessor: PollCandidate },
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Selection {
    pub(crate) worker: WorkflowWorkerId,
    pub(crate) page: u64,
    pub(crate) candidate: PollCandidate,
    pub(crate) origin: DispatchOrigin,
    pub(crate) chain_left: u16,
    pub(crate) chain_time: Duration,
    pub(crate) selected: Instant,
    pub(crate) selected_utc: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug)]
pub(crate) struct CursorAdvance {
    pub(crate) worker: WorkflowWorkerId,
    pub(crate) after_company: Option<uuid::Uuid>,
    pub(crate) company: uuid::Uuid,
    pub(crate) after_job: Option<uuid::Uuid>,
    pub(crate) horizon: chrono::DateTime<chrono::Utc>,
    pub(crate) next: Option<uuid::Uuid>,
}

pub(crate) type Step<'a> = Pin<Box<dyn Future<Output = AppResult<Processed>> + Send + 'a>>;

#[async_trait(?Send)]
pub(crate) trait Observer: Send + Sync {
    fn cursor(&self, _cursor: CursorAdvance) {}
    fn poll(&self, worker: WorkflowWorkerId, page: u64, result: &AppResult<FairPollPage>);
    fn withdrawal(&self, selection: Selection, ticket: DemandTicket, result: &AppResult<()>);
    fn spent(&self, selection: Selection);

    /// None ends this fixture worker without a step result, for a failed
    /// pre-dispatch proof or the explicitly simulated loss of its owner.
    async fn dispatch(
        &self,
        selection: Selection,
        step: Step<'_>,
        shutdown: &CancellationToken,
    ) -> Option<AppResult<Processed>>;
}

tokio::task_local! {
    static OBSERVER: std::sync::Arc<dyn Observer>;
}

pub(crate) async fn observe<T>(
    observer: std::sync::Arc<dyn Observer>,
    work: impl Future<Output = T>,
) -> T {
    OBSERVER.scope(observer, work).await
}

pub(super) fn current() -> Option<std::sync::Arc<dyn Observer>> {
    OBSERVER.try_with(std::sync::Arc::clone).ok()
}

pub(crate) fn cursor(advance: CursorAdvance) {
    if let Some(observer) = current() {
        observer.cursor(advance);
    }
}

#[derive(Default)]
pub(crate) struct Verdict(std::sync::Mutex<Option<String>>);

impl Verdict {
    pub(crate) fn fail(
        &self,
        started: Instant,
        context: impl std::fmt::Display,
        detail: impl std::fmt::Display,
    ) {
        let mut failure = self.0.lock().unwrap();
        if failure.is_none() {
            let first = format!(
                "R47 at +{:.6}s {context}: {detail}",
                started.elapsed().as_secs_f64()
            );
            eprintln!("{first}");
            *failure = Some(first);
        }
    }

    pub(crate) fn first(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }

    pub(crate) fn assert_clear(&self) {
        if let Some(first) = self.0.lock().unwrap().as_ref() {
            panic!("the supervised fixture's first failed assertion was {first}");
        }
    }
}

pub(crate) fn observed_error(error: &AppError) -> String {
    match error {
        AppError::Conflict(message)
            if message == "Native publication awaits reconciliation or original lookup" =>
        {
            format!("Conflict({message})")
        }
        AppError::Conflict(_) => "Conflict".into(),
        AppError::Database(_) => "Database".into(),
        AppError::DatabaseTimeout(_) => "DatabaseTimeout".into(),
        other => format!("{:?}", std::mem::discriminant(other)),
    }
}

pub(crate) fn a3_retryable_fixture_rollback(error: &AppError) -> bool {
    match error {
        AppError::Conflict(message) => matches!(
            message.as_str(),
            "Workflow batch transaction timed out" | "Workflow lease transaction timed out"
        ),
        AppError::DatabaseTimeout(message) => {
            message == "Workflow lease.claim not applied: persistence bound elapsed before commit"
        }
        _ => false,
    }
}
