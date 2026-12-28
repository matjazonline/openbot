use super::*;
use crate::{
    adapters::persistence::meetings::tests::calendar_sync::{calendar_gateway, feed, wire_event},
    application::meetings::calendar_sync::CalendarProvider,
    domain::entities::meeting::MeetingPlatform,
};

pub(super) struct ScheduledSample {
    pub(super) meeting: ScopedMeeting,
    provider: Server,
    handle: ProviderSessionHandle,
    request: MeetingRequestId,
}

impl ScheduledSample {
    pub(super) async fn purge_after_commit(self, f: &Fixture) {
        let facts: (String, i64) = sqlx::query_as(
            "SELECT status, (SELECT count(*) FROM meeting_manifest_entries WHERE meeting_session_id=$1)
             FROM meeting_sessions WHERE (company_id,id)=($2,$1)",
        )
        .bind(self.meeting.session.as_uuid())
        .bind(f.company.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(facts, ("completed".into(), 2));
        make_job_due(f, self.meeting, "purge_provider").await;
        assert!(
            composed_worker(f, &self.provider, Arc::new(Policy(AtomicU8::new(0))))
                .step()
                .await
                .unwrap()
        );
        assert_eq!(job_state(f, self.meeting, "purge_provider").await.0, "done");
        assert_eq!(
            self.provider.calls(),
            [
                (
                    "PUT".into(),
                    format!("/v1/operations/{}", self.request.as_uuid())
                ),
                (
                    "DELETE".into(),
                    format!("/v1/sessions/{}/media", self.handle.as_uuid())
                ),
            ]
        );
    }
}

pub(super) async fn schedule_sample(
    f: &Fixture,
    desk: MeetingTarget,
    calendar: CalendarProvider,
    storage: Arc<FakeStorage>,
) -> ScheduledSample {
    let (platform, link, event) = sample_event(calendar);
    let primary_id = "fixture-primary-calendar";
    let calendar_peer = Server::start([
        feed(calendar, Some(event.clone())),
        response(200, json!({"id":primary_id})),
        feed(calendar, Some(event.clone())),
        response(200, event),
    ])
    .await;
    let (gateway, account) = calendar_gateway(f, &calendar_peer, calendar, false).await;

    let handle = ProviderSessionHandle::random();
    let (respond, request_ready) = tokio::sync::oneshot::channel::<MeetingRequestId>();
    let body = Body::from_stream(futures::stream::once(async move {
        let request = request_ready.await.map_err(std::io::Error::other)?;
        Ok::<_, std::io::Error>(bytes::Bytes::from(worker_body(
            handle,
            request,
            "status",
            false,
            Utc::now(),
        )))
    }));
    let provider = Server::start([
        Response::builder().status(201).body(body).unwrap(),
        Response::builder().status(204).body(Body::empty()).unwrap(),
    ])
    .await;
    let mut services = compose_meeting_services(
        Arc::new(MeetingDrivers {
            managed: ManagedMeetingApiDriver::scripted(&provider.base, &provider.base),
            self_hosted: Some(SelfHostedCaptureDriver::scripted(&provider.base)),
        }),
        Some(storage),
        None,
        Arc::new(Policy(AtomicU8::new(0))),
    )
    .unwrap();
    let runtime = compose_meeting_runtime(
        f.store.as_ref().clone(),
        &services,
        gateway,
        Url::parse("https://openbot.example.test/").unwrap(),
        MeetingReadiness {
            self_hosted_provider: true,
            remote_consumer: true,
            ..Default::default()
        },
        None,
    );
    Arc::get_mut(&mut services).unwrap().runtime = Some(runtime.clone());
    let app = MeetingHttp::with_services(f.company, Arc::new(AppConfig::for_test()), services);
    let meeting = configure_and_scan(f, &app, desk, calendar, account, primary_id, platform).await;
    let request = dispatch_sample(&runtime, &provider, respond, link).await;
    let canonical_metadata_path = match calendar {
        CalendarProvider::GoogleCalendar => "/calendar/v3/calendars/primary?fields=id",
        CalendarProvider::MicrosoftOutlook => "/v1.0/me/calendar?$select=id",
    };
    assert_eq!(
        calendar_peer.calls()[1],
        ("GET".into(), canonical_metadata_path.into())
    );
    assert_eq!(calendar_peer.calls().len(), 4);
    settle_signed_sequence(f, &provider, meeting, request, handle).await;
    ScheduledSample {
        meeting,
        provider,
        handle,
        request,
    }
}

fn sample_event(calendar: CalendarProvider) -> (MeetingPlatform, &'static str, serde_json::Value) {
    let (platform, link) = match calendar {
        CalendarProvider::GoogleCalendar => (
            MeetingPlatform::Zoom,
            "https://zoom.us/j/987?pwd=calendar-fixture",
        ),
        CalendarProvider::MicrosoftOutlook => (
            MeetingPlatform::MicrosoftTeams,
            "https://teams.microsoft.com/l/meetup-join/19%3ameeting_opaque%40thread.v2/0?context=%7B%7D",
        ),
    };
    let starts = Utc::now() + chrono::Duration::seconds(55);
    let mut event = wire_event(calendar, "business-journey", starts, false);
    match calendar {
        CalendarProvider::GoogleCalendar => {
            event.as_object_mut().unwrap().remove("hangoutLink");
            event["conferenceData"] =
                json!({"entryPoints":[{"entryPointType":"video","uri":link}]});
        }
        CalendarProvider::MicrosoftOutlook => event["onlineMeeting"]["joinUrl"] = json!(link),
    }
    (platform, link, event)
}

async fn dispatch_sample(
    runtime: &crate::application::meetings::MeetingRuntime,
    provider: &Server,
    respond: tokio::sync::oneshot::Sender<MeetingRequestId>,
    link: &str,
) -> MeetingRequestId {
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        let (dispatched, request) = tokio::join!(runtime.dispatch.step(), async {
            while provider.calls().is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let wire: serde_json::Value = serde_json::from_slice(&provider.body(0)).unwrap();
            assert_eq!(
                wire["meeting_url"],
                MeetingJoinUrl::parse(link).unwrap().provider_value()
            );
            let request =
                serde_json::from_value::<MeetingRequestId>(wire["request_id"].clone()).unwrap();
            respond.send(request).unwrap();
            request
        });
        assert!(dispatched.unwrap());
        request
    })
    .await
    .unwrap()
}

async fn configure_and_scan(
    f: &Fixture,
    app: &MeetingHttp,
    desk: MeetingTarget,
    calendar: CalendarProvider,
    account: crate::domain::integrations::ConnectedAccount,
    primary_id: &str,
    platform: MeetingPlatform,
) -> ScopedMeeting {
    let (status, page) = app
        .json(
            f.owner,
            "POST",
            &format!("/calendar-accounts/{}/browse", account.id.as_uuid()),
            None,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["occurrences"].as_array().unwrap().len(), 1);
    let rule = Uuid::new_v4();
    let (status, saved) = app.json(f.owner, "POST", "/calendar-rules", None, json!({
        "id":rule, "provider":calendar, "account_id":account.id.as_uuid(),
        "account_authorization":account.authorization_revision.get(), "calendar_id":primary_id,
        "target":desk, "mode":"selected_events_only",
        "selections":[{"kind":"event","key":page["occurrences"][0]["key"]}], "consent_confirmed":true,
    })).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .calendar
            .step()
            .await
            .unwrap()
    );
    let (session, scope, stored_platform, channel): (Uuid, String, String, Option<Uuid>) = sqlx::query_as(
        "SELECT occurrence.meeting_session_id, config.calendar_id, session.platform, session.channel_id
         FROM meeting_calendar_occurrences occurrence
         JOIN meeting_sessions session ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
         JOIN meeting_calendar_rules config ON (config.company_id,config.id)=(occurrence.company_id,occurrence.rule_id)
         WHERE occurrence.rule_id=$1 AND occurrence.company_id=$2 AND occurrence.eligible",
    ).bind(rule).bind(f.company.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(
        (scope.as_str(), stored_platform.as_str(), channel),
        ("primary", platform.as_str(), desk.channel_id)
    );
    let meeting = scoped(f, session);
    assert_eq!(f.session_status(meeting).await, "scheduled");
    meeting
}

async fn settle_signed_sequence(
    f: &Fixture,
    provider: &Server,
    meeting: ScopedMeeting,
    request: MeetingRequestId,
    handle: ProviderSessionHandle,
) {
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=clock_timestamp()+interval '1 minute'
                 WHERE meeting_session_id=$1 AND action='poll_provider' AND state='pending'",
    )
    .bind(meeting.session.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let lifecycle = composed_worker(f, provider, Arc::new(Policy(AtomicU8::new(0))));
    let now = Utc::now();
    for (wire, expected, time) in [
        ("waiting", "waiting_room", now),
        ("joined", "in_call", now + chrono::Duration::milliseconds(1)),
        ("waiting", "in_call", now),
        (
            "ready",
            "transcribing",
            now + chrono::Duration::milliseconds(2),
        ),
    ] {
        let event_id = Uuid::new_v4().to_string();
        let body = worker_body(handle, request, wire, wire == "ready", time);
        assert_eq!(
            f.send(&event_id, body.clone(), true).await,
            StatusCode::ACCEPTED
        );
        assert_eq!(f.send(&event_id, body, true).await, StatusCode::ACCEPTED);
        assert!(lifecycle.step().await.unwrap());
        assert_eq!(f.session_status(meeting).await, expected);
    }
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 1);
}
