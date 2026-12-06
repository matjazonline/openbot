//! A single throttled open-run snapshot per workspace tab (p08 D4.4).
use super::{
    live_updates::{RefreshScheduler, RefreshTiming, run_count_wake_ups},
    ui::load_managed_company,
};
use crate::{
    adapters::http::{app_state::AppState, auth::AuthError, pages},
    app_error::{AppError, AppResult},
    application::run_counts::RunCountsReader,
    domain::monitoring::MonitoringService,
    entities::user::Viewer,
    infra::events::MailboxEvents,
    use_cases::{channel::ChannelUseCases, company::CompanyUseCases},
};
use axum::{
    Router,
    extract::{FromRequestParts, Query},
    http::request::Parts,
    response::{
        Sse,
        sse::{Event, KeepAlive},
    },
    routing::get,
};
use serde::Deserialize;
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio::time::Instant;
use tokio_stream::Stream;
use uuid::Uuid;

/// Only this stream owns this cadence: a read as soon as one is due, then at most every 5 s.
const RUN_COUNTS_TIMING: RefreshTiming = RefreshTiming {
    debounce: Duration::ZERO,
    spacing: Duration::from_secs(5),
    recheck: Duration::from_secs(60),
};

pub fn router() -> Router<AppState> {
    Router::new().route("/ui/run-counts/events", get(run_counts_stream))
}

struct Workspace {
    companies: Arc<CompanyUseCases>,
    channels: Arc<ChannelUseCases>,
    reader: Arc<dyn RunCountsReader>,
    monitoring: Arc<dyn MonitoringService>,
    events: MailboxEvents,
    viewer: Viewer,
}

impl FromRequestParts<AppState> for Workspace {
    type Rejection = AuthError;
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self {
            companies: state.company_use_cases.clone(),
            channels: state.channel_use_cases.clone(),
            reader: state.run_counts.clone(),
            monitoring: state.monitoring.clone(),
            events: state.events.clone(),
            viewer: Viewer::from_request_parts(parts, state).await?,
        })
    }
}

#[derive(Deserialize)]
struct CountsQuery {
    company_id: Uuid,
}

impl Workspace {
    async fn fragment(&self, company_id: Uuid) -> AppResult<String> {
        let channels = self
            .channels
            .list_managed_readable_channels(&self.viewer, company_id)
            .await?;
        let ids = channels
            .iter()
            .map(|channel| channel.id)
            .collect::<Vec<_>>();
        let snapshot = self
            .reader
            .run_counts(company_id, &ids, self.viewer.user_id)
            .await?;
        Ok(pages::run_counts_fragment(&snapshot))
    }
}

async fn run_counts_stream(
    workspace: Workspace,
    Query(query): Query<CountsQuery>,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let company_id = query.company_id;
    let (_, company) = load_managed_company(
        &workspace.companies,
        workspace.viewer.user_id,
        Some(company_id),
    )
    .await?;
    company.ok_or_else(|| AppError::NotFound("Company not found".into()))?;
    // Subscribe before the first read. Queued wakes survive reads, including the initial one.
    let mut changes = Box::pin(run_count_wake_ups(
        &workspace.events,
        "run-counts",
        company_id,
    ));
    let stream = async_stream::stream! {
        let mut scheduler = RefreshScheduler::pending(RUN_COUNTS_TIMING);
        let mut previous = None;
        while scheduler.next(&mut changes).await.is_some() {
            let started = Instant::now();
            let result = workspace.fragment(company_id).await;
            scheduler.finished();
            let outcome = match &result {
                Ok(fragment) if previous.as_ref() == Some(fragment) => "unchanged",
                Ok(_) => "changed",
                Err(_) => "error",
            };
            workspace.monitoring.record_histogram("run_counts_refresh_duration_seconds",
                started.elapsed().as_secs_f64(), &[("outcome", outcome)]);
            match result {
                Ok(fragment) => {
                    if previous.as_ref() != Some(&fragment) {
                        let event = Event::default().event(pages::RUN_COUNTS_EVENT).data(&fragment);
                        previous = Some(fragment);
                        yield Ok(event);
                    }
                }
                Err(_) => {
                    tracing::warn!(%company_id, "Run counts stream query failed");
                    break;
                }
            }
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

#[cfg(test)]
#[path = "ui_run_counts_tests.rs"]
mod tests;
