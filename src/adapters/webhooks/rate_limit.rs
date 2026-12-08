//! Bounded in-process pre-JSON-parse ingress rate limiter for inbound webhook endpoints
//! (`ET-P02-D3`, F5).
//!
//! Runs immediately AFTER signature verification and BEFORE JSON parsing or database insertion so
//! a flooded/noisy verified endpoint returns `429 Too Many Requests` without exhausting CPU or DB
//! write capacity.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::domain::workflow::WebhookTriggerId;

/// Sliding window duration for ingress rate limiting (60 seconds).
const WINDOW: Duration = Duration::from_secs(60);
/// Hard cap on tracked trigger entries so memory stays strictly bounded.
const MAX_TRACKED_TRIGGERS: usize = 4096;
/// Minimum allowed ingress requests per minute per trigger (allows filtered-out event noise while
/// still blocking high-volume verified floods).
const MIN_INGRESS_REQUESTS_PER_MINUTE: usize = 60;

#[derive(Debug, Default)]
pub struct WebhookIngressRateLimiter {
    buckets: Mutex<HashMap<Uuid, VecDeque<Instant>>>,
    limit_override: Option<usize>,
}

impl WebhookIngressRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Test-only / explicit override for deterministic rate-limit testing.
    pub fn with_limit_override(limit: usize) -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
            limit_override: Some(limit.max(1)),
        }
    }

    /// Check and record one verified ingress request for `trigger_id` at `now`.
    /// Returns `true` if admitted within the 60-second sliding window, `false` if throttled (`429`).
    pub fn allow(
        &self,
        trigger_id: WebhookTriggerId,
        max_runs_per_minute: u32,
        now: Instant,
    ) -> bool {
        let limit = self.limit_override.unwrap_or_else(|| {
            usize::try_from(max_runs_per_minute)
                .unwrap_or(60)
                .saturating_mul(4)
                .max(MIN_INGRESS_REQUESTS_PER_MINUTE)
        });

        let mut guard = self
            .buckets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let cutoff = now.checked_sub(WINDOW);

        if guard.len() >= MAX_TRACKED_TRIGGERS && !guard.contains_key(&trigger_id.as_uuid()) {
            // Evict expired buckets first; if still at cap, drop the oldest-touched bucket.
            if let Some(cutoff) = cutoff {
                guard.retain(|_, q| q.back().is_some_and(|&t| t > cutoff));
            }
            if guard.len() >= MAX_TRACKED_TRIGGERS
                && let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, q)| q.back().copied())
                    .map(|(k, _)| *k)
            {
                guard.remove(&oldest_key);
            }
        }

        let bucket = guard.entry(trigger_id.as_uuid()).or_default();
        if let Some(cutoff) = cutoff {
            while bucket.front().is_some_and(|&t| t <= cutoff) {
                bucket.pop_front();
            }
        }
        if bucket.len() >= limit {
            return false;
        }
        bucket.push_back(now);
        true
    }
}
