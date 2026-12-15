//! The reconcile sweep for chat delivery parts left in `outcome_unknown` (finding 01 #6).
//!
//! A part whose send timed out, or whose worker died mid-send, may or may not be held by the
//! provider, so it is never blindly re-sent. The sweep leases due parts, asks the transport's
//! engine whether the provider has the message, and settles the part on that answer under its
//! lease: delivered, safe to retry, still unknown (looked at again later, with back-off), or, once
//! no evidence can come any more, dead-lettered for a person. A transport with no history API
//! (WhatsApp) is never probed: its signed status receipts settle it, and the sweep only
//! dead-letters such a part when the receipt window has passed with none.
//!
//! The same sweep refreshes approval cards whose decision closed anywhere but in chat (decided on
//! its page, expired, cancelled), so no card keeps live buttons for a closed decision.

use std::{sync::Arc, time::Duration};

use chrono::Utc;
use tokio::sync::broadcast;
use tracing::{info, warn};
use uuid::Uuid;

use super::delivery::{
    ChatDeliveryReconciler, ChatReconcileOutcome, ChatReconcileQueue, ChatReconcileSettlement,
    ClaimedUnknownPart, ReconcileAuthority, UnknownPartProber,
};
use crate::app_error::AppResult;

/// How often the sweep looks for due parts.
pub const RECONCILE_SWEEP_INTERVAL: Duration = Duration::from_secs(30);
/// Parts leased per sweep; their probes run concurrently.
pub const RECONCILE_BATCH: i64 = 8;
/// Closed-decision prompts refreshed per sweep.
pub const REFRESH_BATCH: i64 = 50;
/// How long a sweeper holds a part: longer than a batch of concurrent probes can take.
pub const RECONCILE_LEASE: Duration = Duration::from_secs(5 * 60);
/// How long a transport without a history probe may take to send its status receipt.
pub fn receipt_window() -> chrono::Duration {
    chrono::Duration::hours(24)
}

pub struct ChatReconcileWorker {
    queue: Arc<dyn ChatReconcileQueue>,
    reconciler: Arc<dyn ChatDeliveryReconciler>,
    probers: Vec<Arc<dyn UnknownPartProber>>,
    owner: Uuid,
}

impl ChatReconcileWorker {
    pub fn new(
        queue: Arc<dyn ChatReconcileQueue>,
        reconciler: Arc<dyn ChatDeliveryReconciler>,
        probers: Vec<Arc<dyn UnknownPartProber>>,
    ) -> Self {
        Self {
            queue,
            reconciler,
            probers,
            owner: Uuid::new_v4(),
        }
    }

    /// This sweeper's lease identity.
    pub fn owner(&self) -> Uuid {
        self.owner
    }

    /// Claims one batch of due parts and settles each, then refreshes approval cards whose
    /// decision closed off-chat. Returns how many parts were claimed.
    pub async fn sweep_once(&self) -> AppResult<usize> {
        match self
            .queue
            .refresh_closed_decision_cards(REFRESH_BATCH)
            .await
        {
            Ok(0) => {}
            Ok(refreshed) => info!(refreshed, "Refreshed approval cards of closed decisions"),
            Err(error) => warn!(%error, "Could not refresh approval cards of closed decisions"),
        }
        let claimed = self
            .queue
            .claim_unknown_parts(self.owner, RECONCILE_BATCH, RECONCILE_LEASE)
            .await?;
        let results =
            futures::future::join_all(claimed.iter().map(|part| self.reconcile(part))).await;
        for (part, result) in claimed.iter().zip(results) {
            if let Err(error) = result {
                warn!(
                    delivery_id = %part.delivery.id,
                    part_id = %part.part.id,
                    %error,
                    "Could not reconcile an outcome-unknown chat part; it is retried after its lease"
                );
            }
        }
        Ok(claimed.len())
    }

    async fn reconcile(&self, claimed: &ClaimedUnknownPart) -> AppResult<()> {
        let ClaimedUnknownPart { delivery, part } = claimed;
        let Some(prober) = self
            .probers
            .iter()
            .find(|prober| prober.transport() == delivery.transport)
        else {
            // No engine for this transport in this process: look again later.
            self.queue
                .defer_unknown_part(
                    delivery.company_id,
                    part.id,
                    self.owner,
                    Utc::now() + chrono::Duration::from_std(RECONCILE_LEASE).unwrap_or_default(),
                )
                .await?;
            return Ok(());
        };
        let outcome = if prober.probes_history() {
            prober.probe(delivery, part).await
        } else {
            // Without a start time there is no window to wait out: a person must look.
            match part
                .request_started_at
                .map(|started| started + receipt_window())
            {
                Some(deadline) if Utc::now() < deadline => {
                    self.queue
                        .defer_unknown_part(delivery.company_id, part.id, self.owner, deadline)
                        .await?;
                    return Ok(());
                }
                _ => ChatReconcileOutcome::Unresolvable,
            }
        };
        let settlement = self
            .reconciler
            .settle_unknown_part(
                delivery.company_id,
                delivery.id,
                part.id,
                outcome,
                ReconcileAuthority::Sweep { owner: self.owner },
            )
            .await?;
        if matches!(
            settlement,
            ChatReconcileSettlement::LeaseLost | ChatReconcileSettlement::NotOutcomeUnknown
        ) {
            info!(
                delivery_id = %delivery.id,
                part_id = %part.id,
                ?settlement,
                "A reconcile probe's answer was not applied"
            );
        }
        Ok(())
    }

    pub async fn run(self: Arc<Self>, mut shutdown: broadcast::Receiver<()>) {
        info!(owner = %self.owner, "Starting the chat reconcile sweep");
        loop {
            let pause = match self.sweep_once().await {
                Ok(claimed) if claimed as i64 >= RECONCILE_BATCH => Duration::ZERO,
                Ok(_) => RECONCILE_SWEEP_INTERVAL,
                Err(error) => {
                    warn!(%error, "The chat reconcile sweep could not claim parts");
                    RECONCILE_SWEEP_INTERVAL
                }
            };
            tokio::select! {
                _ = shutdown.recv() => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }
}
