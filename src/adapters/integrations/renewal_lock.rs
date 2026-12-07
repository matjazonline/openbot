//! Single-flight OAuth token-renewal lock coordinator.
//!
//! Combines:
//! 1. An in-process per-account single-flight mutex (using weak references so idle accounts never
//!    leak memory) so concurrent tasks sharing one expiring OAuth token—including strict-rotating
//!    providers whose two-phase `reserve` + `execute` cycle releases the row lock between
//!    transactions—serialize cleanly without firing duplicate upstream token refreshes.
//! 2. A PostgreSQL transaction-scoped advisory lock (`pg_advisory_xact_lock`) keyed by a domain-
//!    separated 64-bit hash of `AccountId` so multi-process replicas also serialize safely before
//!    acquiring the `integration_accounts` `FOR UPDATE` row lock.
use crate::domain::integrations::AccountId;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex, Weak},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;

/// Derives a deterministic, domain-separated 64-bit PostgreSQL advisory lock key for an account.
pub(crate) fn advisory_lock_key(account: AccountId) -> i64 {
    let mut hasher = Sha256::new();
    hasher.update(b"openbot:oauth-renewal-lock:v1:");
    hasher.update(account.as_uuid().as_bytes());
    let digest = hasher.finalize();
    i64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ])
}

/// Acquires the PostgreSQL transaction-scoped advisory lock for `account`, honoring the active
/// transaction's `lock_timeout`.
pub(crate) async fn acquire_pg_advisory_xact_lock(
    tx: &mut Transaction<'_, Postgres>,
    account: AccountId,
) -> Result<(), sqlx::Error> {
    let key = advisory_lock_key(account);
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(key)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// In-process single-flight coordinator keyed by `AccountId`.
///
/// Entries are held as `Weak<AsyncMutex<()>>` and pruned opportunistically so bounded memory is
/// preserved across arbitrary account churn.
#[derive(Default, Clone)]
pub(crate) struct RenewalLockRegistry {
    locks: Arc<StdMutex<HashMap<AccountId, Weak<AsyncMutex<()>>>>>,
}

impl RenewalLockRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn slot(&self, account: AccountId) -> Arc<AsyncMutex<()>> {
        let mut map = self
            .locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = map.get(&account).and_then(Weak::upgrade) {
            return existing;
        }
        if map.len() >= 256 {
            map.retain(|_, weak| weak.strong_count() > 0);
        }
        let lock = Arc::new(AsyncMutex::new(()));
        map.insert(account, Arc::downgrade(&lock));
        lock
    }

    /// Acquires the single-flight renewal gate for `account`, respecting `cancellation`.
    /// Returns `None` if cancelled before the gate becomes available.
    pub(crate) async fn acquire(
        &self,
        account: AccountId,
        cancellation: &CancellationToken,
    ) -> Option<OwnedMutexGuard<()>> {
        let lock = self.slot(account);
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => None,
            guard = lock.lock_owned() => Some(guard),
        }
    }
}
