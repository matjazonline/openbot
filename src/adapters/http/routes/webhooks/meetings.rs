use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{FromRef, Path, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use chrono::Utc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{
    adapters::{
        http::app_state::AppState,
        meetings::webhook::{MAX_WEBHOOK_BYTES, WebhookRefusal, verify_and_decode},
    },
    application::meetings::webhook::{MeetingWebhookStore, ReceiptAcceptance},
    entities::{meeting::MeetingProviderAccountId, value_objects::CompanySlug},
};

const MAX_ACTIVE_COMPANIES: usize = 4096;
const COMPANY_REQUESTS_PER_MINUTE: u16 = 240;
const PER_ACCOUNT_CAPACITY: usize = 4;
const REQUEST_DEADLINE: Duration = Duration::from_secs(8);

#[derive(Clone)]
pub struct MeetingWebhookState {
    store: Arc<dyn MeetingWebhookStore>,
    capacity: Arc<Semaphore>,
    companies: Arc<Mutex<HashMap<MeetingProviderAccountId, RateWindow>>>,
}

struct RateWindow {
    starts: Instant,
    count: u16,
    permits: Arc<Semaphore>,
}

impl MeetingWebhookState {
    pub fn new(store: Arc<dyn MeetingWebhookStore>) -> Self {
        Self {
            store,
            capacity: Arc::new(Semaphore::new(32)),
            companies: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn charge(
        &self,
        account: MeetingProviderAccountId,
    ) -> Result<OwnedSemaphorePermit, StatusCode> {
        let now = Instant::now();
        let mut companies = self
            .companies
            .lock()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if companies.len() >= MAX_ACTIVE_COMPANIES && !companies.contains_key(&account) {
            companies.retain(|_, window| {
                now.duration_since(window.starts) < Duration::from_secs(60)
                    || window.permits.available_permits() != PER_ACCOUNT_CAPACITY
            });
            if companies.len() >= MAX_ACTIVE_COMPANIES {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
        }
        let window = companies.entry(account).or_insert_with(|| RateWindow {
            starts: now,
            count: 0,
            permits: Arc::new(Semaphore::new(PER_ACCOUNT_CAPACITY)),
        });
        if now.duration_since(window.starts) >= Duration::from_secs(60) {
            window.starts = now;
            window.count = 0;
        }
        if window.count >= COMPANY_REQUESTS_PER_MINUTE {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let permit = window
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        window.count += 1;
        Ok(permit)
    }
}

impl FromRef<AppState> for MeetingWebhookState {
    fn from_ref(state: &AppState) -> Self {
        state.meeting_webhook.clone()
    }
}

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    MeetingWebhookState: FromRef<S>,
{
    Router::new().route("/webhooks/meetings/{company_slug}", post(ingress))
}

async fn ingress(
    State(state): State<MeetingWebhookState>,
    Path(company): Path<String>,
    headers: HeaderMap,
    raw: Body,
) -> Result<StatusCode, StatusCode> {
    let _admission = state
        .capacity
        .try_acquire()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    tokio::time::timeout(REQUEST_DEADLINE, admit(&state, company, headers, raw))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
}

async fn admit(
    state: &MeetingWebhookState,
    company: String,
    headers: HeaderMap,
    raw: Body,
) -> Result<StatusCode, StatusCode> {
    if company.is_empty() || company.len() > 128 {
        return Err(StatusCode::NOT_FOUND);
    }
    let slug = CompanySlug::new(company);
    let account = state
        .store
        .webhook_account(&slug)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let _account_permit = state.charge(account.id)?;
    let bytes = to_bytes(raw, MAX_WEBHOOK_BYTES)
        .await
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
    let receipt =
        verify_and_decode(&account, &headers, &bytes, Utc::now()).map_err(|error| match error {
            WebhookRefusal::Authentication => StatusCode::UNAUTHORIZED,
            WebhookRefusal::Payload => StatusCode::UNPROCESSABLE_ENTITY,
        })?;
    let Some(receipt) = receipt else {
        return Ok(StatusCode::NO_CONTENT);
    };
    match state
        .store
        .record_receipt(receipt)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    {
        ReceiptAcceptance::Inserted | ReceiptAcceptance::Replay => Ok(StatusCode::ACCEPTED),
        ReceiptAcceptance::ConflictingDigest => Err(StatusCode::CONFLICT),
        ReceiptAcceptance::UnknownAccount => Err(StatusCode::NOT_FOUND),
    }
}
