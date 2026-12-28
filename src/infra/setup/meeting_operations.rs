use std::{sync::Arc, time::Duration};

use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;

use crate::{
    adapters::persistence::{PostgresPersistence, meetings::MeetingOperationsSnapshot},
    domain::monitoring::MonitoringService,
};

pub struct MeetingOperationsMonitor {
    persistence: Arc<PostgresPersistence>,
    monitoring: Arc<dyn MonitoringService>,
    interval: Duration,
}

impl MeetingOperationsMonitor {
    pub(super) fn new(
        persistence: Arc<PostgresPersistence>,
        monitoring: Arc<dyn MonitoringService>,
    ) -> Self {
        Self {
            persistence,
            monitoring,
            interval: Duration::from_secs(60),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        persistence: Arc<PostgresPersistence>,
        monitoring: Arc<dyn MonitoringService>,
        interval: Duration,
    ) -> Self {
        Self {
            interval,
            ..Self::new(persistence, monitoring)
        }
    }

    pub(super) async fn run(self, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(self.interval);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                result = tokio::time::timeout(Duration::from_secs(3), self.persistence.meeting_operations()) => {
                    if let Ok(Ok(snapshot)) = result {
                        self.record(snapshot);
                    } else {
                        self.monitoring.increment_counter("meeting_operations_probe_failures", 1, &[]);
                    }
                }
            }
        }
    }

    fn record(&self, snapshot: MeetingOperationsSnapshot) {
        let states = [
            ("pending", snapshot.pending),
            ("leased", snapshot.leased),
            ("failed", snapshot.failed),
            ("outcome_unknown", snapshot.outcome_unknown),
        ];
        let depth: i64 = states.iter().map(|(_, count)| count).sum();
        for (state, count) in states {
            self.monitoring
                .record_gauge("meeting_jobs", count as f64, &[("state", state)]);
        }
        self.monitoring
            .record_gauge("meeting_queue_depth", depth as f64, &[]);
        self.monitoring.record_gauge(
            "meeting_provider_retries_waiting",
            snapshot.provider_retries_waiting as f64,
            &[],
        );
        for (kind, count) in [
            ("storage", snapshot.storage_attention),
            ("memory", snapshot.memory_attention),
        ] {
            self.monitoring.record_gauge(
                "meeting_erasure_attention",
                count as f64,
                &[("kind", kind)],
            );
        }
        self.monitoring.record_gauge(
            "meeting_oldest_cleanup_seconds",
            snapshot.oldest_cleanup_seconds,
            &[],
        );
    }
}
