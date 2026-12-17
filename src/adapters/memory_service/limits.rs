//! Global and per-company concurrency for memory-service requests (decision E1): interactive work
//! (recall, tools, `memory.load`) never waits behind background work, and no company holds more
//! than its share of any pool, nor the last slot of one. Background work has separate permits for
//! promised deliveries and for lifecycle reconciliation, so a backlog of either never starves the
//! other. A recall with its concurrent scope packs counts as one operation.
use crate::application::memory::MemoryServiceError;
use crate::application::workflow::work_limits::{WorkLimitReader, WorkLimits};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemoryPool {
    Interactive,
    /// Lifecycle reconciliation (admin calls).
    Background,
    /// Promised saves and generation requests (the delivery worker). The worker's claim already
    /// keeps a company to its share, across every process, so no share is kept here.
    Delivery,
}

pub struct MemoryPools {
    interactive: GlobalPool,
    background: GlobalPool,
    delivery: GlobalPool,
    companies: Mutex<HashMap<(MemoryPool, Uuid), Arc<CompanySlots>>>,
    limits: Arc<dyn WorkLimitReader>,
}

struct GlobalPool {
    size: usize,
    slots: Arc<Semaphore>,
}

impl GlobalPool {
    fn new(size: usize) -> Self {
        Self {
            size,
            slots: Arc::new(Semaphore::new(size)),
        }
    }

    /// One slot always stays for another company, unless the pool has only one.
    fn share(&self, limit: u16) -> usize {
        usize::from(limit).min(self.size.saturating_sub(1)).max(1)
    }
}

/// Holds a global slot, and a company slot where the pool keeps shares; both are released on drop.
pub struct MemoryPermit {
    _company: Option<CompanyPermit>,
    _global: OwnedSemaphorePermit,
}

impl MemoryPools {
    pub fn new(interactive: usize, background: usize) -> Self {
        Self {
            interactive: GlobalPool::new(interactive),
            background: GlobalPool::new(background),
            delivery: GlobalPool::new(background),
            companies: Mutex::new(HashMap::new()),
            limits: Arc::new(WorkLimits::default()),
        }
    }

    pub fn with_limits(mut self, limits: Arc<dyn WorkLimitReader>) -> Self {
        self.limits = limits;
        self
    }

    /// Waits at most until `deadline`, the read of the company's limit included; exhaustion is
    /// `Unavailable` (nothing was sent).
    pub async fn acquire(
        &self,
        pool: MemoryPool,
        company: Uuid,
        deadline: Instant,
    ) -> Result<MemoryPermit, MemoryServiceError> {
        // Company first: a company at its share never takes a global slot others could use.
        let company = match self.company_slots(pool, company, deadline).await? {
            Some(slots) => Some(CompanySlots::acquire(slots, deadline).await?),
            None => None,
        };
        let global =
            tokio::time::timeout_at(deadline, self.pool(pool).slots.clone().acquire_owned())
                .await
                .map_err(|_| MemoryServiceError::Unavailable)?
                .map_err(|_| MemoryServiceError::Unavailable)?;
        Ok(MemoryPermit {
            _company: company,
            _global: global,
        })
    }

    /// Company slots of `pool` held right now (test observation of E1's accounting).
    #[cfg(test)]
    pub(crate) fn in_use(&self, pool: MemoryPool, company: Uuid) -> usize {
        lock(&self.companies)
            .get(&(pool, company))
            .map_or(0, |slots| slots.in_use())
    }

    fn pool(&self, pool: MemoryPool) -> &GlobalPool {
        match pool {
            MemoryPool::Interactive => &self.interactive,
            MemoryPool::Background => &self.background,
            MemoryPool::Delivery => &self.delivery,
        }
    }

    /// The company's slots at the size its limit gives them now.
    async fn company_slots(
        &self,
        pool: MemoryPool,
        company: Uuid,
        deadline: Instant,
    ) -> Result<Option<Arc<CompanySlots>>, MemoryServiceError> {
        if pool == MemoryPool::Delivery {
            return Ok(None);
        }
        let asked = [company];
        let limits = tokio::time::timeout_at(deadline, self.limits.work_limits(&asked))
            .await
            .map_err(|_| MemoryServiceError::Unavailable)?
            .map_err(|_| MemoryServiceError::Unavailable)?
            .remove(&company)
            .ok_or(MemoryServiceError::Unavailable)?;
        let limit = match pool {
            MemoryPool::Interactive => limits.memory_calls,
            MemoryPool::Background | MemoryPool::Delivery => limits.background_memory_calls,
        };
        let share = self.pool(pool).share(limit);
        let mut companies = lock(&self.companies);
        // Bounded map: entries nobody holds are dropped before a new one is added.
        companies.retain(|_, slots| Arc::strong_count(slots) > 1);
        let slots = companies
            .entry((pool, company))
            .or_insert_with(|| Arc::new(CompanySlots::new(share)))
            .clone();
        slots.resize(share);
        Ok(Some(slots))
    }
}

/// One company's slots of one pool. An operator can change how many there are while some are held.
struct CompanySlots {
    slots: Arc<Semaphore>,
    size: Mutex<SlotCount>,
}

/// The semaphore's permits, held and free, are always `share + surplus`.
struct SlotCount {
    share: usize,
    /// Slots above a lowered share. They are retired as they are returned instead of reused.
    surplus: usize,
}

impl CompanySlots {
    fn new(share: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(share)),
            size: Mutex::new(SlotCount { share, surplus: 0 }),
        }
    }

    fn resize(&self, share: usize) {
        let mut size = lock(&self.size);
        if share > size.share {
            let more = share - size.share;
            let kept = more.min(size.surplus);
            size.surplus -= kept;
            self.slots.add_permits(more - kept);
        } else {
            let fewer = size.share - share;
            size.surplus += fewer - self.slots.forget_permits(fewer);
        }
        size.share = share;
    }

    async fn acquire(
        this: Arc<Self>,
        deadline: Instant,
    ) -> Result<CompanyPermit, MemoryServiceError> {
        let permit = tokio::time::timeout_at(deadline, this.slots.clone().acquire_owned())
            .await
            .map_err(|_| MemoryServiceError::Unavailable)?
            .map_err(|_| MemoryServiceError::Unavailable)?;
        Ok(CompanyPermit {
            permit: Some(permit),
            slots: this,
        })
    }

    #[cfg(test)]
    fn in_use(&self) -> usize {
        let size = lock(&self.size);
        size.share + size.surplus - self.slots.available_permits()
    }
}

struct CompanyPermit {
    permit: Option<OwnedSemaphorePermit>,
    slots: Arc<CompanySlots>,
}

impl Drop for CompanyPermit {
    fn drop(&mut self) {
        let Some(permit) = self.permit.take() else {
            return;
        };
        // Returned or retired under the lock, so a resize counts it exactly once.
        let mut size = lock(&self.slots.size);
        if size.surplus > 0 {
            size.surplus -= 1;
            permit.forget();
        } else {
            drop(permit);
        }
    }
}

/// Nothing here panics while holding a lock, so a poisoned one still guards consistent counts.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_error::AppResult;
    use std::{sync::atomic::AtomicU16, sync::atomic::Ordering, time::Duration};

    #[derive(Default)]
    struct Limit(AtomicU16);

    #[async_trait::async_trait]
    impl WorkLimitReader for Limit {
        async fn work_limits(&self, companies: &[Uuid]) -> AppResult<HashMap<Uuid, WorkLimits>> {
            WorkLimits {
                memory_calls: self.0.load(Ordering::Relaxed),
                ..WorkLimits::default()
            }
            .work_limits(companies)
            .await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn memory_pools_follow_a_changed_limit_while_calls_are_in_flight() {
        let limit = Arc::new(Limit::default());
        let pools = MemoryPools::new(4, 1).with_limits(limit.clone());
        let company = Uuid::new_v4();
        let call = || {
            let deadline = Instant::now() + Duration::from_millis(50);
            pools.acquire(MemoryPool::Interactive, company, deadline)
        };
        limit.0.store(1, Ordering::Relaxed);
        let first = call().await.unwrap();
        assert!(call().await.is_err());
        // Raised above the pool: one of its four slots still stays for another company.
        limit.0.store(9, Ordering::Relaxed);
        let (second, third) = (call().await.unwrap(), call().await.unwrap());
        assert!(call().await.is_err());
        let other = pools
            .acquire(
                MemoryPool::Interactive,
                Uuid::new_v4(),
                Instant::now() + Duration::from_millis(50),
            )
            .await
            .unwrap();
        drop(other);

        // Lowered to one with three in flight: nothing starts until only the one fits.
        limit.0.store(1, Ordering::Relaxed);
        assert!(call().await.is_err());
        drop(first);
        assert!(call().await.is_err());
        drop(second);
        assert!(call().await.is_err());
        assert_eq!(pools.in_use(MemoryPool::Interactive, company), 1);
        drop(third);
        let last = call().await.unwrap();
        assert!(call().await.is_err());
        // Raised again while one is held: exactly one more.
        limit.0.store(2, Ordering::Relaxed);
        let _second = call().await.unwrap();
        assert!(call().await.is_err());
        drop(last);
        assert!(call().await.is_ok());
    }
}
