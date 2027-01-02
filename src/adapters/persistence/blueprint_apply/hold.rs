//! How long an apply may hold the company row (plan 10 p05, gate `10B-P05-D1` r4–r7,
//! COORDINATION `10B-C006`).
//!
//! Every lease renewal of every run in the company takes that row first, within a 2 s bound, and
//! a failed renewal stops its step; so does every other company write, which waits one second and
//! then reports itself busy. So an apply runs no step past its deadline, bounds each step's
//! statements by what remains, and at the hard end stops wherever it is: the work is dropped, the
//! statement it left running is cancelled, and the connection is settled before the savepoint is
//! rolled back. What follows the end (cancel, settle, rollbacks) stays well under the 500 ms left
//! of the renewal's bound.
use std::time::{Duration, Instant};

use sqlx::{Connection, PgConnection, PgPool, Postgres, Transaction};

use crate::app_error::{AppError, AppResult};

/// No step starts past this (r7, R7-F2).
pub(crate) const APPLY_DEADLINE: Duration = Duration::from_millis(1250);
/// The hard end of the hold, 500 ms inside the renewal's 2 s bound.
pub(crate) const HOLD_LIMIT: Duration = Duration::from_millis(1500);
/// A timeout this close to the hard end is the hold's own bound, not another writer's.
const HOLD_SLACK: Duration = Duration::from_millis(25);
/// The bounds a step runs under when the hold leaves room for them.
const STEP_LOCK_TIMEOUT: Duration = Duration::from_millis(1000);
const STEP_STATEMENT_TIMEOUT: Duration = Duration::from_millis(5000);
/// After the end: how long one cancel may take, how long the connection then gets to answer, and
/// how many rounds of the two before the per-step bounds are left to end the statement (R7-F1).
const CANCEL_BOUND: Duration = Duration::from_millis(50);
const SETTLE_WAIT: Duration = Duration::from_millis(50);
const SETTLE_ROUNDS: usize = 2;
/// On the action path, what follows the hold's end inside the attempt: at most two rounds of
/// cancel and settle (200 ms), the receipt and the commit.
const ACTION_TAIL: Duration = Duration::from_millis(450);
/// Leaves the observed 310ms needed to finish a production renewal within two seconds.
pub(super) const RENEWAL_SETTLEMENT_TAIL: Duration = Duration::from_millis(190);
/// A dropped pipeline leaves at most one error per pending `Sync`: a prepare and an execute.
const SETTLE_ERRORS: usize = 4;

/// How long an apply may hold the company row: the step deadline and the hard end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldLimits {
    deadline: Duration,
    end: Duration,
}

impl HoldLimits {
    /// Under the 2 s lease renewal bound (10B-C006 items 1 and 4).
    pub const PRODUCTION: Self = Self {
        deadline: APPLY_DEADLINE,
        end: HOLD_LIMIT,
    };
    /// The debug test suite's (item 8); test builds only, so production cannot select it.
    #[cfg(test)]
    pub const SUITE: Self = Self {
        deadline: Duration::from_secs(30),
        end: Duration::from_millis(30_250),
    };

    /// Limits a test chooses, to put the end where it wants it.
    #[cfg(test)]
    pub(crate) const fn new(deadline: Duration, end: Duration) -> Self {
        Self { deadline, end }
    }

    /// The hard end, from the instant the company row was taken.
    #[cfg(test)]
    pub(crate) fn end(self) -> Duration {
        self.end
    }

    /// How long after the production end the row may still be held (cancel, settle, rollbacks)
    /// while a renewal queued behind it keeps the time its own work needs: up to 310 ms in
    /// `scripts/lease-budget.sh`'s record, inside the 2 s bound. The hold tests hold to it and
    /// assert against it (B1-R1-F4).
    #[cfg(test)]
    pub(crate) fn after_end() -> Duration {
        RENEWAL_SETTLEMENT_TAIL
    }
}

/// How long an apply may still hold the company row: a step deadline inside a hard end, both
/// counted from the instant the row was taken.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hold {
    deadline: Instant,
    end: Instant,
}

impl Hold {
    /// The hold of a transaction that took the company row at `locked_at`.
    pub(crate) fn from(locked_at: Instant, limits: HoldLimits) -> Self {
        Self {
            deadline: locked_at + limits.deadline,
            end: locked_at + limits.end,
        }
    }

    /// The hold of an effect on an action transaction that held the company row (in its
    /// account prefix) at `locked` and whose attempt ends at `until`: counted from `locked` as
    /// [`Hold::from`] counts, and also ending [`ACTION_TAIL`] before `until`, so the cancel, the
    /// settle, the receipt and the commit fit inside the attempt (R7-F2, B2-R1-F2). A wait for the
    /// prefix therefore shortens the hold only where it reaches into the attempt's tail.
    pub(crate) fn within(locked: Instant, limits: HoldLimits, until: Instant) -> Self {
        let end = (locked + limits.end).min(until.checked_sub(ACTION_TAIL).unwrap_or(locked));
        let lead = limits.end.saturating_sub(limits.deadline);
        let deadline = (locked + limits.deadline).min(end.checked_sub(lead).unwrap_or(end));
        Self { deadline, end }
    }

    pub(crate) fn past_deadline(self) -> bool {
        Instant::now() > self.deadline
    }

    pub(super) fn end_instant(self) -> tokio::time::Instant {
        tokio::time::Instant::from_std(self.end)
    }

    fn remaining(self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }

    pub(super) async fn arm_attempt_on(
        self,
        tx: &mut Transaction<'_, Postgres>,
    ) -> AppResult<bool> {
        let remaining = self.remaining().as_millis();
        if remaining == 0 {
            return Ok(false);
        }
        sqlx::query(
            "SELECT set_config('transaction_timeout',$1,true),
                    set_config('lock_timeout',$2,true),set_config('statement_timeout',$2,true)",
        )
        .bind(format!("{remaining}ms"))
        .bind(format!(
            "{}ms",
            remaining.min(STEP_STATEMENT_TIMEOUT.as_millis())
        ))
        .execute(&mut **tx)
        .await?;
        Ok(true)
    }

    /// Whether `error` is a lock or statement timeout the hold's own end set.
    pub(super) fn ended_by(self, error: &AppError) -> bool {
        let timeout = matches!(error, AppError::DatabaseTimeout(_))
            || super::super::company_invite::authority::is_busy(error);
        timeout && self.remaining() <= HOLD_SLACK
    }

    /// Bound the statements that follow by what remains of the hold; `false` when nothing does.
    /// Each bound counts from its own statement's start, so this ends a wait on the server near
    /// the end, and the end itself is `end_instant`.
    pub(super) async fn bound_statements_on(
        self,
        tx: &mut Transaction<'_, Postgres>,
    ) -> AppResult<bool> {
        let remaining = self.remaining();
        if remaining < Duration::from_millis(1) {
            return Ok(false);
        }
        let millis = |bound: Duration| format!("{}ms", bound.min(remaining).as_millis().max(1));
        sqlx::query(
            "SELECT set_config('lock_timeout',$1,true),set_config('statement_timeout',$2,true)",
        )
        .bind(millis(STEP_LOCK_TIMEOUT))
        .bind(millis(STEP_STATEMENT_TIMEOUT))
        .execute(&mut **tx)
        .await
        .map_err(super::super::company_invite::authority::database)?;
        Ok(true)
    }

    /// A channel edit's budget, inside the hold.
    pub(super) fn edit_budget(self) -> super::super::channel_edit::EditBudget {
        super::super::channel_edit::EditBudget::DEFAULT.within(self.remaining())
    }
}

/// The server process behind the apply's connection and the start of its transaction, read before
/// the work starts: once the work is dropped mid-statement the connection cannot be asked. A
/// cancel names both, so one delivered late (it was abandoned at its bound) cannot reach a later
/// transaction on that connection, pooled or not (B1-R1-F1).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Backend {
    pid: i32,
    transaction_start: chrono::DateTime<chrono::Utc>,
}

impl Backend {
    pub(crate) async fn of(tx: &mut Transaction<'_, Postgres>) -> AppResult<Self> {
        let (pid, transaction_start) = sqlx::query_as(
            "SELECT activity.pid, activity.xact_start FROM pg_stat_activity AS activity \
             WHERE activity.pid = pg_backend_pid()",
        )
        .fetch_one(&mut **tx)
        .await?;
        Ok(Self {
            pid,
            transaction_start,
        })
    }

    pub(super) async fn transaction_finished_on(&self, pool: &PgPool) -> AppResult<bool> {
        sqlx::query_scalar(
            "SELECT NOT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND xact_start=$2)",
        )
        .bind(self.pid)
        .bind(self.transaction_start)
        .fetch_one(pool)
        .await
        .map_err(Into::into)
    }

    /// After the end, with the work dropped: cancel the statement it may have left running and
    /// wait for the connection to answer, again if it does not. A cancel that reaches an idle
    /// backend is discarded, and the rollback is sent only once the connection has answered, so a
    /// cancel cannot reach it.
    pub(super) async fn stop_on(&self, conn: &mut PgConnection, pool: &PgPool) -> AppResult<()> {
        for _ in 0..SETTLE_ROUNDS {
            self.cancel(pool).await;
            if let Ok(settled) = tokio::time::timeout(SETTLE_WAIT, settle(conn)).await {
                return settled;
            }
        }
        tracing::warn!(
            backend = self.pid,
            event = "blueprint.hold_cancel_unavailable",
            "a blueprint apply's statement outlived its hold; its own bound ends it"
        );
        settle(conn).await
    }

    /// Cancel the statement this transaction is running, if it is still the one on that backend.
    pub(crate) async fn cancel(&self, pool: &PgPool) {
        let cancelled = tokio::time::timeout(
            CANCEL_BOUND,
            sqlx::query(
                "SELECT pg_cancel_backend(activity.pid) FROM pg_stat_activity AS activity \
                 WHERE activity.pid = $1 AND activity.xact_start = $2",
            )
            .bind(self.pid)
            .bind(self.transaction_start)
            .execute(pool),
        )
        .await;
        if !matches!(cancelled, Ok(Ok(_))) {
            tracing::warn!(
                backend = self.pid,
                event = "blueprint.hold_cancel_unavailable",
                "a blueprint apply could not cancel its statement at the hold's end"
            );
        }
    }
}

/// Read the connection up to its last pending answer. sqlx returns a drained error response
/// (the cancelled statement's) once and keeps reading on the next call.
async fn settle(conn: &mut PgConnection) -> AppResult<()> {
    for _ in 0..SETTLE_ERRORS {
        match conn.ping().await {
            Ok(()) => return Ok(()),
            Err(sqlx::Error::Database(_)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Err(AppError::Internal(
        "a blueprint apply's connection did not settle after its hold".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// B1-R1-F1: a cancel named for a finished transaction leaves the next transaction on the same
    /// connection alone, and one named for the running transaction ends its statement.
    #[tokio::test]
    async fn blueprint_apply_hold_a_late_cancel_spares_the_next_transaction() {
        let Some(pool) = crate::adapters::persistence::test_support::test_pool().await else {
            return;
        };
        let mut connection = pool.acquire().await.unwrap();
        let mut finished = Connection::begin(&mut *connection).await.unwrap();
        let late = Backend::of(&mut finished).await.unwrap();
        finished.commit().await.unwrap();

        let mut next = Connection::begin(&mut *connection).await.unwrap();
        let after = |backend: Backend| {
            let pool = pool.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                backend.cancel(&pool).await;
            }
        };
        let (slept, ()) = tokio::join!(
            sqlx::query("SELECT pg_sleep(0.3)").execute(&mut *next),
            after(late)
        );
        slept.expect("a late cancel does not reach the next transaction");
        next.rollback().await.unwrap();

        let mut running = Connection::begin(&mut *connection).await.unwrap();
        let current = Backend::of(&mut running).await.unwrap();
        let (slept, ()) = tokio::join!(
            sqlx::query("SELECT pg_sleep(5)").execute(&mut *running),
            after(current)
        );
        assert!(
            matches!(&slept, Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("57014")),
            "{slept:?}"
        );
        running.rollback().await.unwrap();
    }
}
