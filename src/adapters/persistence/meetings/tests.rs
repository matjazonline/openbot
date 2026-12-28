use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicUsize, Ordering},
};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{Duration, Utc};
use hmac::{Hmac, Mac};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use sha2::Sha256;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use crate::{
    adapters::{
        http::routes::webhooks::meetings::{MeetingWebhookState, router},
        meetings::{
            ManagedMeetingApiDriver, MeetingDrivers, SelfHostedCaptureDriver,
            tests::{Server, response},
        },
        persistence::{
            PostgresPersistence,
            credentials::{CredentialCipher, CredentialContext, envelope::MeetingCredentialSlot},
            test_support::{OwnDatabase, insert_company_with_owner, own_database},
        },
    },
    app_error::{AppError, AppResult},
    application::{
        meetings::{
            ports::*,
            webhook::{MeetingWebhookStore, MeetingWebhookWorker, WorkflowPolicyVerdict},
        },
        ports::account_deletion::HostAccountDeletion,
        transport::lease::WorkerId,
        use_cases::company::CompanyPersistence,
    },
    domain::workflow::CompanyId,
    entities::meeting::{
        MeetingJoinUrl, MeetingProviderAccountId, MeetingRequestId, MeetingSessionId, ScopedMeeting,
    },
};

use super::*;

#[path = "calendar_tests.rs"]
mod calendar_sync;

#[path = "phase_two_tests.rs"]
mod phase_two;
pub(in crate::adapters::persistence) use phase_two::erase_published_meeting_for_call;

struct Fixture {
    _db: Option<OwnDatabase>,
    store: Arc<PostgresPersistence>,
    owner: Uuid,
    company: CompanyId,
    slug: String,
    account: MeetingProviderAccountId,
    webhooks: axum::Router,
}

impl Fixture {
    async fn new(kind: MeetingProviderKind) -> Self {
        let db = own_database().await.expect("PostgreSQL fixture");
        let store = Arc::new(PostgresPersistence::with_credential_cipher(
            db.pool.clone(),
            cipher(1),
        ));
        let owner = insert_user(&db.pool).await;
        let company = CompanyId::new(Uuid::new_v4());
        let slug = format!("meeting-{}", company.as_uuid().simple());
        insert_company_with_owner(
            &db.pool,
            company.as_uuid(),
            "Meeting fixtures",
            &slug,
            owner,
        )
        .await;
        let account = MeetingProviderAccountId::random();
        store
            .store_meeting_provider_credentials(
                company,
                &MeetingProviderCredentials {
                    id: account,
                    kind,
                    api_key: SecretString::from("provider-key-fixture"),
                    webhook_secret: SecretString::from(format!(
                        "whsec_{}",
                        STANDARD.encode([42; 32])
                    )),
                },
            )
            .await
            .unwrap();
        sqlx::query("UPDATE company_meeting_settings SET enabled=true,remote_enabled=true WHERE company_id=$1")
            .bind(company.as_uuid())
            .execute(&db.pool)
            .await
            .unwrap();
        let webhooks = router().with_state(MeetingWebhookState::new(store.clone()));
        Self {
            _db: Some(db),
            store,
            owner,
            company,
            slug,
            account,
            webhooks,
        }
    }

    async fn in_test_company(pool: &PgPool, company: CompanyId, owner: Uuid) -> Self {
        let store = Arc::new(PostgresPersistence::with_credential_cipher(
            pool.clone(),
            cipher(1),
        ));
        let slug = sqlx::query_scalar("SELECT slug FROM companies WHERE id=$1")
            .bind(company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
        sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1 AND email_verified_at IS NULL")
            .bind(owner).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO company_meeting_settings(company_id,enabled,in_person_enabled)
            VALUES($1,true,true) ON CONFLICT(company_id) DO UPDATE SET enabled=true,in_person_enabled=true")
            .bind(company.as_uuid()).execute(pool).await.unwrap();
        let webhooks = router().with_state(MeetingWebhookState::new(store.clone()));
        Self {
            _db: None,
            store,
            owner,
            company,
            slug,
            account: MeetingProviderAccountId::random(),
            webhooks,
        }
    }

    fn pool(&self) -> &PgPool {
        self.store.pool()
    }

    async fn remote(&self, actor: Uuid) -> ScopedMeeting {
        self.remote_at_level(actor, crate::entities::access_level::AccessLevel::L2)
            .await
    }

    async fn remote_at_level(
        &self,
        actor: Uuid,
        access_level: crate::entities::access_level::AccessLevel,
    ) -> ScopedMeeting {
        self.remote_at_level_with_id(actor, access_level, MeetingSessionId::random())
            .await
    }

    async fn remote_at_level_with_id(
        &self,
        actor: Uuid,
        access_level: crate::entities::access_level::AccessLevel,
        session: MeetingSessionId,
    ) -> ScopedMeeting {
        let meeting = ScopedMeeting {
            company: self.company,
            session,
        };
        let url =
            MeetingJoinUrl::parse("https://zoom.us/j/987?pwd=storage-fixture-secret").unwrap();
        let envelope = self.store.seal_meeting_join_url(meeting, &url).unwrap();
        sqlx::query("INSERT INTO meeting_sessions
            (id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,
            visibility,access_level,platform,encrypted_join_url,capture_reserved_at)
            VALUES ($1,$2,$3,'remote_bot','scheduled','Fixture',clock_timestamp()-interval '1 second',$3,
                'private_requester',$5,'zoom',$4,clock_timestamp())",
        ).bind(meeting.session.as_uuid()).bind(self.company.as_uuid()).bind(actor).bind(envelope)
            .bind(i16::from(access_level))
            .execute(self.pool()).await.unwrap();
        meeting
    }

    async fn dispatch(
        &self,
        meeting: ScopedMeeting,
        handle: Option<ProviderSessionHandle>,
    ) -> DispatchReservation {
        let claim = self.enqueue_dispatch(meeting, WorkerId::random()).await;
        let dispatch = self.reservation(claim);
        let mut tx = self.pool().begin().await.unwrap();
        assert!(begin_dispatch_on(&mut tx, dispatch).await.unwrap());
        tx.commit().await.unwrap();
        if let Some(handle) = handle {
            assert!(
                self.store
                    .record_meeting_dispatch_handle(dispatch, handle)
                    .await
                    .unwrap()
            );
        }
        dispatch
    }

    async fn enqueue_dispatch(&self, meeting: ScopedMeeting, owner: WorkerId) -> ClaimedDispatch {
        let mut tx = self.pool().begin().await.unwrap();
        enqueue_meeting_dispatch_on(&mut tx, meeting, 1, 0)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let claim = self
            .store
            .claim_meeting_dispatch(owner)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.meeting, meeting);
        claim
    }

    fn reservation(&self, claim: ClaimedDispatch) -> DispatchReservation {
        DispatchReservation {
            meeting: claim.meeting,
            generation: claim.generation,
            lease: claim.lease,
            account: self.account,
            request: MeetingRequestId::random(),
            deadline: Utc::now() + Duration::minutes(10),
        }
    }

    async fn sibling(&self, kind: MeetingProviderKind) -> (CompanyId, String) {
        let other = CompanyId::new(Uuid::new_v4());
        let slug = format!("other-{}", other.as_uuid().simple());
        insert_company_with_owner(
            self.pool(),
            other.as_uuid(),
            "Other account",
            &slug,
            self.owner,
        )
        .await;
        self.store
            .store_meeting_provider_credentials(
                other,
                &MeetingProviderCredentials {
                    id: MeetingProviderAccountId::random(),
                    kind,
                    api_key: SecretString::from("other-key"),
                    webhook_secret: SecretString::from(format!(
                        "whsec_{}",
                        STANDARD.encode([73; 32])
                    )),
                },
            )
            .await
            .unwrap();
        (other, slug)
    }

    async fn session_status(&self, meeting: ScopedMeeting) -> String {
        sqlx::query_scalar("SELECT status FROM meeting_sessions WHERE (company_id,id)=($1,$2)")
            .bind(meeting.company.as_uuid())
            .bind(meeting.session.as_uuid())
            .fetch_one(self.pool())
            .await
            .unwrap()
    }

    async fn jobs(&self, meeting: ScopedMeeting, action: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM meeting_jobs WHERE (company_id,meeting_session_id,action)=($1,$2,$3)")
            .bind(self.company.as_uuid()).bind(meeting.session.as_uuid()).bind(action).fetch_one(self.pool()).await.unwrap()
    }

    async fn send(&self, event: &str, body: String, valid: bool) -> StatusCode {
        let secret = if valid { [42; 32] } else { [0; 32] };
        self.send_to(&self.slug, event, body, secret, Utc::now().timestamp())
            .await
    }

    async fn send_to(
        &self,
        slug: &str,
        event: &str,
        body: String,
        secret: [u8; 32],
        at: i64,
    ) -> StatusCode {
        let mut mac = Hmac::<Sha256>::new_from_slice(&secret).unwrap();
        mac.update(format!("{event}.{at}.{body}").as_bytes());
        let signature = STANDARD.encode(mac.finalize().into_bytes());
        self.serve(webhook_request(
            slug,
            event,
            at,
            &signature,
            Body::from(body),
        ))
        .await
    }

    async fn serve(&self, request: Request<Body>) -> StatusCode {
        self.webhooks
            .clone()
            .oneshot(request)
            .await
            .unwrap()
            .status()
    }
}

fn webhook_request(slug: &str, event: &str, at: i64, signature: &str, body: Body) -> Request<Body> {
    Request::post(format!("/webhooks/meetings/{slug}"))
        .header("webhook-id", event)
        .header("webhook-timestamp", at)
        .header("webhook-signature", format!("v1,{signature}"))
        .body(body)
        .unwrap()
}

fn cipher(version: u32) -> CredentialCipher {
    CredentialCipher::for_test_with_keys(&[(1, [7; 32]), (2, [8; 32])], version)
}

async fn insert_user(pool: &PgPool) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id,username,email) VALUES ($1,$2,$3)")
        .bind(id)
        .bind(format!("meet_{}", id.simple()))
        .bind(format!("{id}@example.test"))
        .execute(pool)
        .await
        .unwrap();
    id
}

fn assert_constraint(error: sqlx::Error, constraint: &str) {
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some(constraint),
        "{error}"
    );
}

fn worker_body(
    handle: ProviderSessionHandle,
    request: MeetingRequestId,
    kind: &str,
    ended: bool,
    at: chrono::DateTime<Utc>,
) -> String {
    json!({"version":1,"handle":handle,"request_id":request,
        "kind":kind,"event_at":at,"capture_ended":ended})
    .to_string()
}

struct Policy(AtomicU8);
#[async_trait::async_trait]
impl MeetingEgressPolicy for Policy {
    async fn allows(&self, _: CompanyId, _: MeetingEffect) -> AppResult<bool> {
        match self.0.load(Ordering::SeqCst) {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(AppError::ServiceUnavailable(
                "test policy unavailable".into(),
            )),
        }
    }
}

#[derive(Default)]
struct ProviderSpy {
    status_calls: AtomicUsize,
    purge_calls: AtomicUsize,
    blocked: Option<Arc<BlockedStatus>>,
    lookup: Option<ProviderSessionHandle>,
    status: Option<ProviderObservation>,
    status_error: Option<ProviderError>,
    leave_calls: AtomicUsize,
}

#[derive(Default)]
struct BlockedStatus {
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    dropped: AtomicUsize,
}

struct InFlightProbe<'a>(&'a AtomicUsize);

impl Drop for InFlightProbe<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
impl MeetingProviderDirectory for ProviderSpy {
    fn provider(&self, _: MeetingProviderKind) -> Option<&dyn MeetingBotProvider> {
        Some(self)
    }
}
#[async_trait::async_trait]
impl MeetingBotProvider for ProviderSpy {
    async fn dispatch_bot(
        &self,
        _: &ProviderAccount,
        _: &DispatchBotRequest,
    ) -> ProviderResult<ProviderSessionHandle> {
        panic!("receipt must never dispatch a bot")
    }
    async fn lookup_request(
        &self,
        _: &ProviderAccount,
        request: MeetingRequestId,
    ) -> ProviderResult<Option<ProviderObservation>> {
        Ok(self.lookup.map(|handle| ProviderObservation {
            handle,
            request: Some(request),
            kind: ProviderEventKind::Joined,
            event_at: Utc::now(),
            capture_ended: false,
        }))
    }
    async fn status(
        &self,
        _: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<ProviderObservation> {
        self.status_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(blocked) = &self.blocked {
            let _probe = InFlightProbe(&blocked.dropped);
            blocked.entered.notify_one();
            blocked.release.notified().await;
        }
        if let Some(error) = &self.status_error {
            return Err(error.clone());
        }
        Ok(self.status.unwrap_or(ProviderObservation {
            handle,
            request: None,
            kind: ProviderEventKind::Ready,
            event_at: Utc::now(),
            capture_ended: true,
        }))
    }
    async fn leave_meeting(
        &self,
        _: &ProviderAccount,
        _: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        self.leave_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn fetch_transcript(
        &self,
        _: &ProviderAccount,
        _: ProviderSessionHandle,
    ) -> ProviderResult<DiarizedTranscript> {
        panic!("callback must not fetch transcript")
    }
    async fn delete_provider_media(
        &self,
        _: &ProviderAccount,
        _: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        self.purge_calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn composed_worker(
    fixture: &Fixture,
    server: &Server,
    policy: Arc<dyn MeetingEgressPolicy>,
) -> Arc<MeetingWebhookWorker> {
    use crate::infra::setup::{compose_meeting_services, compose_meeting_worker};
    let services = compose_meeting_services(
        Arc::new(MeetingDrivers {
            managed: ManagedMeetingApiDriver::scripted(&server.base, &server.base),
            self_hosted: Some(SelfHostedCaptureDriver::scripted(&server.base)),
        }),
        None,
        None,
        policy,
    )
    .unwrap();
    compose_meeting_worker(fixture.store.clone(), &services)
}

async fn make_job_due(f: &Fixture, meeting: ScopedMeeting, action: &str) {
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=clock_timestamp()-interval '1 second'
        WHERE meeting_session_id=$1 AND action=$2 AND state='pending'",
    )
    .bind(meeting.session.as_uuid())
    .bind(action)
    .execute(f.pool())
    .await
    .unwrap();
}

async fn job_state(f: &Fixture, meeting: ScopedMeeting, action: &str) -> (String, Option<String>) {
    sqlx::query_as(
        "SELECT state,failure_code FROM meeting_jobs WHERE meeting_session_id=$1 AND action=$2",
    )
    .bind(meeting.session.as_uuid())
    .bind(action)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

fn recall_body(handle: ProviderSessionHandle, kind: &str) -> serde_json::Value {
    json!({"id":handle,"status_changes":[{"code":kind,"created_at":Utc::now()}]})
}

async fn capture_reserved(f: &Fixture, meeting: ScopedMeeting) -> bool {
    sqlx::query_scalar("SELECT capture_reserved_at IS NOT NULL FROM meeting_sessions WHERE id=$1")
        .bind(meeting.session.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn request_deletion(f: &Fixture, meeting: ScopedMeeting) {
    // Drive the same generation fence and cleanup intents used by the p01 custody teardown.
    let mut tx = f.pool().begin().await.unwrap();
    fence_meeting_deletion_on(&mut tx, meeting, MeetingAuditActor::User(f.owner))
        .await
        .unwrap();
    let row = super::transitions::load_session(&mut tx, meeting)
        .await
        .unwrap()
        .unwrap();
    super::transitions::enqueue_cleanup(&mut tx, &row)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn claim_due_poll(
    f: &Fixture,
    meeting: ScopedMeeting,
    owner: WorkerId,
) -> crate::application::meetings::webhook::ClaimedProviderJob {
    make_job_due(f, meeting, "poll_provider").await;
    let claim = f.store.claim_provider_job(owner).await.unwrap().unwrap();
    assert_eq!(claim.meeting, meeting);
    assert_eq!(
        claim.kind,
        crate::application::meetings::webhook::ProviderJobKind::Poll
    );
    claim
}

async fn expire_job(f: &Fixture, id: crate::entities::meeting::MeetingJobId) {
    sqlx::query("UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(id.as_uuid()).execute(f.pool()).await.unwrap();
}

struct BlockingPolicy(Arc<BlockedStatus>);

#[async_trait::async_trait]
impl MeetingEgressPolicy for BlockingPolicy {
    async fn allows(&self, _: CompanyId, _: MeetingEffect) -> AppResult<bool> {
        let _dropped = InFlightProbe(&self.0.dropped);
        self.0.entered.notify_one();
        self.0.release.notified().await;
        Ok(true)
    }
}

mod jobs;
mod leases;
mod receipts;
mod schema;
