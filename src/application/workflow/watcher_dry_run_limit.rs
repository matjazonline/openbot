//! In-process limiter for watcher dry runs (finding 03 #17).
//!
//! A dry run makes a live upstream request on the author's behalf, so it is bounded twice: one
//! start per watcher every [`DRY_RUN_INTERVAL`], and at most [`MAX_CONCURRENT_DRY_RUNS`] running per
//! company. The state is per process and holds at most [`MAX_TRACKED_WATCHERS`] watcher entries,
//! like the webhook ingress limiter.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use uuid::Uuid;

/// Shortest time between two dry runs of one watcher.
pub const DRY_RUN_INTERVAL: Duration = Duration::from_secs(10);
/// Dry runs one company may have in flight at once.
pub const MAX_CONCURRENT_DRY_RUNS: usize = 2;
/// Watcher entries the limiter remembers.
const MAX_TRACKED_WATCHERS: usize = 4096;

#[derive(Debug, Default)]
pub struct WatcherDryRunLimiter {
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    last_start: HashMap<Uuid, Instant>,
    running: HashMap<Uuid, usize>,
}

/// Why a dry run may not start now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DryRunRefusal {
    /// This watcher ran a dry run less than [`DRY_RUN_INTERVAL`] ago.
    TooSoon,
    /// The company already has [`MAX_CONCURRENT_DRY_RUNS`] dry runs in flight.
    Busy,
}

impl DryRunRefusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::TooSoon => "Wait a few seconds before running this watcher's dry run again",
            Self::Busy => "Other dry runs are in progress; try again when they finish",
        }
    }
}

/// A running dry run; dropping it frees the company's slot.
#[derive(Debug)]
pub struct DryRunPermit<'a> {
    limiter: &'a WatcherDryRunLimiter,
    company: Uuid,
}

impl WatcherDryRunLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_start(
        &self,
        company: Uuid,
        watcher: Uuid,
        now: Instant,
    ) -> Result<DryRunPermit<'_>, DryRunRefusal> {
        let mut state = self.lock();
        if state
            .last_start
            .get(&watcher)
            .is_some_and(|&started| now.saturating_duration_since(started) < DRY_RUN_INTERVAL)
        {
            return Err(DryRunRefusal::TooSoon);
        }
        if state.running.get(&company).copied().unwrap_or(0) >= MAX_CONCURRENT_DRY_RUNS {
            return Err(DryRunRefusal::Busy);
        }
        if state.last_start.len() >= MAX_TRACKED_WATCHERS
            && !state.last_start.contains_key(&watcher)
        {
            state.last_start.retain(|_, &mut started| {
                now.saturating_duration_since(started) < DRY_RUN_INTERVAL
            });
            if state.last_start.len() >= MAX_TRACKED_WATCHERS
                && let Some(oldest) = state
                    .last_start
                    .iter()
                    .min_by_key(|(_, started)| **started)
                    .map(|(key, _)| *key)
            {
                state.last_start.remove(&oldest);
            }
        }
        state.last_start.insert(watcher, now);
        *state.running.entry(company).or_default() += 1;
        Ok(DryRunPermit {
            limiter: self,
            company,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for DryRunPermit<'_> {
    fn drop(&mut self) {
        let mut state = self.limiter.lock();
        if let Some(count) = state.running.get_mut(&self.company) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.running.remove(&self.company);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_start_per_watcher_per_interval_and_two_per_company() {
        let limiter = WatcherDryRunLimiter::new();
        let (company, other_company) = (Uuid::new_v4(), Uuid::new_v4());
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let t0 = Instant::now();

        let first = limiter.try_start(company, a, t0).unwrap();
        assert_eq!(
            limiter
                .try_start(company, a, t0 + Duration::from_secs(9))
                .unwrap_err(),
            DryRunRefusal::TooSoon
        );
        let second = limiter.try_start(company, b, t0).unwrap();
        assert_eq!(
            limiter.try_start(company, c, t0).unwrap_err(),
            DryRunRefusal::Busy
        );
        // Another company is not held up by this one.
        let elsewhere = limiter.try_start(other_company, c, t0).unwrap();
        drop(elsewhere);

        drop(first);
        let third = limiter.try_start(company, Uuid::new_v4(), t0).unwrap();
        drop((second, third));
        assert!(limiter.lock().running.is_empty());
        assert!(limiter.try_start(company, a, t0 + DRY_RUN_INTERVAL).is_ok());
    }

    #[test]
    fn the_watcher_memory_stays_bounded() {
        let limiter = WatcherDryRunLimiter::new();
        let company = Uuid::new_v4();
        let t0 = Instant::now();
        for i in 0..(MAX_TRACKED_WATCHERS + 10) {
            let at = t0 + Duration::from_millis(u64::try_from(i).unwrap());
            drop(limiter.try_start(company, Uuid::new_v4(), at).unwrap());
        }
        assert_eq!(limiter.lock().last_start.len(), MAX_TRACKED_WATCHERS);
    }
}
