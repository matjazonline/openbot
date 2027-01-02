//! Bounded snapshot admission. The database task owns the permit through settlement.
use std::{sync::Arc, time::Duration};

use sqlx::{Acquire, PgConnection, PgPool, Postgres, pool::PoolConnection};
use tokio::{sync::oneshot, time::Instant};
use tokio_util::sync::CancellationToken;

use super::super::hold::{Backend, RENEWAL_SETTLEMENT_TAIL};
use super::{
    AppError, AppResult, CreateSandbox, Hold, InstallRequest, InstantiateAttemptSetup,
    PostgresSandboxSetup, PreparedInstall, SandboxKind, SandboxSetupResult, canonical, capture,
    ceiling, company, document, read_snapshot, stored_install,
};

#[cfg(test)]
pub(in crate::adapters::persistence) struct AttemptAbortSettlement {
    pub waiting: tokio::sync::Notify,
    pub resume: tokio::sync::Notify,
}

#[cfg(test)]
tokio::task_local! {
    pub(in crate::adapters::persistence) static ATTEMPT_KEY_WAIT: Arc<tokio::sync::Notify>;
    pub(in crate::adapters::persistence) static ATTEMPT_QUEUE_WAIT: Arc<tokio::sync::Notify>;
    pub(in crate::adapters::persistence) static ATTEMPT_WRITE_START: Option<Arc<std::sync::OnceLock<std::time::Instant>>>;
    pub(in crate::adapters::persistence) static ATTEMPT_ABORT_SETTLING: Option<Arc<AttemptAbortSettlement>>;
}

struct AttemptRequest {
    command: InstantiateAttemptSetup,
    key: String,
    fingerprint: String,
}

type Captured = Option<AppResult<PreparedInstall>>;
type AttemptResult = AppResult<Option<SandboxSetupResult>>;

pub(super) async fn instantiate(
    service: &PostgresSandboxSetup,
    command: InstantiateAttemptSetup,
) -> AppResult<SandboxSetupResult> {
    let admission_end = Instant::now() + Duration::from_secs(5);
    if command.eval_run.is_nil() {
        return Err(document::invalid("missing eval run"));
    }
    let request = Arc::new(AttemptRequest {
        key: format!("attempt:{}", command.eval_run),
        fingerprint: canonical::digest_of(&(
            &command.snapshot_digest,
            command.actor.user_id(),
            command.label.trim(),
            command.ttl.num_milliseconds(),
        ))?,
        command,
    });
    let abandoned = CancellationToken::new();
    let _caller = abandoned.clone().drop_guard();
    let mut captured = None;
    loop {
        if Instant::now() >= admission_end {
            return Err(busy());
        }
        let acquire = service.admission.clone().acquire_owned();
        #[cfg(test)]
        let acquire = observe_queue_wait(acquire);
        let permit = tokio::time::timeout_at(admission_end, acquire)
            .await
            .map_err(|_| busy())?
            .map_err(|_| busy())?;
        let (reply, result) = oneshot::channel();
        let work = {
            let service = service.clone();
            let request = request.clone();
            let abandoned = abandoned.clone();
            async move {
                let _permit = permit;
                service
                    .run_attempt(&request, admission_end, captured, &abandoned, reply)
                    .await;
            }
        };
        #[cfg(test)]
        let work = inherit_attempt_observers(work);
        tokio::spawn(work);

        let (result, previous_capture) = result.await.map_err(|_| busy())?;
        if let Some(result) = result? {
            return Ok(result);
        }
        captured = previous_capture;
        #[cfg(test)]
        let _ = ATTEMPT_KEY_WAIT.try_with(|notice| notice.notify_one());
        tokio::time::timeout_at(admission_end, tokio::time::sleep(Duration::from_millis(20)))
            .await
            .map_err(|_| busy())?;
    }
}

#[cfg(test)]
async fn observe_queue_wait<T>(acquire: impl std::future::Future<Output = T>) -> T {
    tokio::pin!(acquire);
    if let Ok(waiting) = ATTEMPT_QUEUE_WAIT.try_with(Clone::clone) {
        tokio::select! {
            biased;
            result = &mut acquire => return result,
            () = async {} => waiting.notify_one(),
        }
    }
    acquire.await
}

#[cfg(test)]
fn inherit_attempt_observers<T>(
    work: impl std::future::Future<Output = T>,
) -> impl std::future::Future<Output = T> {
    let started = ATTEMPT_WRITE_START.try_with(Clone::clone).ok().flatten();
    let settling = ATTEMPT_ABORT_SETTLING.try_with(Clone::clone).ok().flatten();
    super::cost::inherit_rows(
        ATTEMPT_WRITE_START.scope(started, ATTEMPT_ABORT_SETTLING.scope(settling, work)),
    )
}

fn busy() -> AppError {
    AppError::Conflict("Sandbox attempt setup is busy. Retry the same request.".into())
}

pub(super) fn deadline() -> AppError {
    document::invalid("the setup exceeded the installation hold")
}

async fn read_attempt_capture(
    connection: &mut PgConnection,
    command: &InstantiateAttemptSetup,
) -> AppResult<PreparedInstall> {
    let mut read = connection.begin().await?;
    capture::begin_read(&mut read).await?;
    let allowed = capture::source_level(&mut read, command.source, command.actor).await?;
    let captured =
        read_snapshot(&mut read, command.source, &command.snapshot_digest, allowed).await?;
    read.rollback().await?;
    PreparedInstall::new(captured)
}

#[derive(Default)]
struct Settlement {
    write_end: Option<Instant>,
    backend: Option<Backend>,
    acknowledged: bool,
}

impl Settlement {
    async fn discard(
        self,
        connection: PoolConnection<Postgres>,
        pool: &PgPool,
        admission_end: Instant,
    ) {
        let settle_end = self.write_end.unwrap_or(admission_end) + RENEWAL_SETTLEMENT_TAIL;
        // The close future owns the checkout. Its transport and pool reservation are dropped
        // on a cutoff, and an unconfirmed writing backend remains fenced by the armed timeout.
        let _ = tokio::time::timeout_at(settle_end, connection.close()).await;
        if !self.acknowledged
            && let Some(backend) = self.backend
        {
            let finished =
                tokio::time::timeout_at(settle_end, backend.transaction_finished_on(pool)).await;
            if !matches!(finished, Ok(Ok(true))) {
                tokio::time::sleep_until(settle_end).await;
            }
        }
    }
}

impl PostgresSandboxSetup {
    async fn run_attempt(
        &self,
        request: &AttemptRequest,
        admission_end: Instant,
        mut captured: Captured,
        abandoned: &CancellationToken,
        reply: oneshot::Sender<(AttemptResult, Captured)>,
    ) {
        if abandoned.is_cancelled() {
            return;
        }
        let pool = self.blueprint.persistence.pool();
        let mut connection = match tokio::time::timeout_at(admission_end, pool.acquire()).await {
            Ok(Ok(connection)) => connection,
            Ok(Err(error)) => {
                let _ = reply.send((Err(error.into()), captured));
                return;
            }
            Err(_) => {
                let _ = reply.send((Err(busy()), captured));
                return;
            }
        };
        let mut settlement = Settlement::default();
        let result = async {
            if captured.is_none() {
                captured = Some(
                    tokio::time::timeout_at(
                        admission_end,
                        read_attempt_capture(&mut connection, &request.command),
                    )
                    .await
                    .map_err(|_| busy())?,
                );
            }
            if abandoned.is_cancelled() || Instant::now() >= admission_end {
                return Err(busy());
            }
            Box::pin(self.write_attempt(
                &mut connection,
                request,
                &mut captured,
                abandoned,
                &mut settlement,
            ))
            .await
        }
        .await;
        let discard = abandoned.is_cancelled() || (result.is_err() && !settlement.acknowledged);
        let _ = reply.send((result, captured));
        if discard {
            settlement.discard(connection, pool, admission_end).await;
        }
    }

    async fn write_attempt(
        &self,
        connection: &mut PoolConnection<Postgres>,
        attempt: &AttemptRequest,
        captured: &mut Captured,
        abandoned: &CancellationToken,
        settlement: &mut Settlement,
    ) -> AttemptResult {
        let started = std::time::Instant::now();
        #[cfg(test)]
        let _ = ATTEMPT_WRITE_START.try_with(|start| {
            if let Some(start) = start {
                let _ = start.set(started);
            }
        });
        let hold = Hold::from(started, self.blueprint.templates.hold_limits());
        let end = hold.end_instant();
        settlement.write_end = Some(end);
        let mut tx = tokio::time::timeout_at(end, (**connection).begin())
            .await
            .map_err(|_| deadline())??;
        let command = &attempt.command;
        let work = async {
            if !hold.arm_attempt_on(&mut tx).await? {
                return Err(deadline());
            }
            settlement.backend = Some(Backend::of(&mut tx).await?);
            let won: bool = sqlx::query_scalar(
                "SELECT pg_try_advisory_xact_lock(hashtextextended(
                   'openbot sandbox install ' || $1::uuid::text || ':' || $2, 0))",
            )
            .bind(command.source.as_uuid())
            .bind(&attempt.key)
            .fetch_one(&mut *tx)
            .await?;
            if !won {
                return Ok(None);
            }
            capture::source_level(&mut tx, command.source, command.actor).await?;
            if let Some(record) = stored_install(&mut tx, command.source, &attempt.key).await? {
                company::sandbox::lock_creation_account(&mut tx, command.actor.user_id()).await?;
                company::sandbox::lock_attempt_publication_source(&mut tx, command.source).await?;
                let allowed = capture::source_level(&mut tx, command.source, command.actor).await?;
                return record.result(allowed, Some(&attempt.fingerprint)).map(Some);
            }
            let prepared = captured.take().ok_or_else(capture::missing)??;
            let request = InstallRequest {
                key: &attempt.key,
                fingerprint: attempt.fingerprint.clone(),
                snapshot: Some(&command.snapshot_digest),
                eval_run: Some(command.eval_run),
                command: CreateSandbox {
                    source: command.source,
                    creator: command.actor.user_id(),
                    kind: SandboxKind::Attempt,
                    label: command.label.clone(),
                    ttl: command.ttl,
                    ceiling: ceiling(prepared.capture.document.ceiling)?,
                },
            };
            #[cfg(test)]
            let row_baseline = super::cost::install_row_baseline(&mut tx).await?;
            let installed = Box::pin(self.install(&mut tx, &request, prepared, Some(hold))).await?;
            #[cfg(test)]
            super::cost::observe_install_rows(&mut tx, row_baseline).await?;
            Ok(Some(installed))
        };
        let outcome = tokio::select! {
            biased;
            () = abandoned.cancelled() => None,
            result = tokio::time::timeout_at(end, work) => result.ok(),
        };
        let outcome = match outcome.filter(|_| !abandoned.is_cancelled()) {
            Some(Ok(Some(result))) if !result.replayed => {
                // Once COMMIT starts, the owner settles it even if the caller has left.
                return match tokio::time::timeout_at(end, tx.commit()).await {
                    Ok(Ok(())) => {
                        settlement.acknowledged = true;
                        Ok(Some(result))
                    }
                    Ok(Err(sqlx::Error::Database(error)))
                        if error.code().is_some_and(|code| code.starts_with("23")) =>
                    {
                        Err(sqlx::Error::Database(error).into())
                    }
                    _ => Err(busy()),
                };
            }
            outcome => outcome,
        };

        let settled = tokio::time::timeout_at(end + RENEWAL_SETTLEMENT_TAIL, async {
            if outcome.is_none() {
                #[cfg(test)]
                if abandoned.is_cancelled()
                    && let Some(probe) =
                        ATTEMPT_ABORT_SETTLING.try_with(Clone::clone).ok().flatten()
                {
                    probe.waiting.notify_one();
                    probe.resume.notified().await;
                }
                if let Some(backend) = &settlement.backend {
                    backend
                        .stop_on(&mut tx, self.blueprint.persistence.pool())
                        .await?;
                }
            }
            tx.rollback().await?;
            Ok::<_, AppError>(())
        })
        .await;
        settlement.acknowledged = matches!(settled, Ok(Ok(())));
        match outcome {
            Some(Ok(result)) if settlement.acknowledged => Ok(result),
            Some(Err(error)) => Err(error),
            _ => Err(deadline()),
        }
    }
}
