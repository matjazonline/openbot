use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

use crate::{
    adapters::{
        integrations::{
            execution::IntegrationTransports, oauth_engine::OAuthHttpClient, owner::owner_for_user,
        },
        mcp::{HttpMcpClient, policy::EndpointPolicy},
        persistence::{
            integration_bindings::PostgresIntegrationBindings, integrations::PostgresVault,
        },
    },
    application::integrations::{
        execute::{AuthenticatedExecution, AuthenticatedTransports},
        management::{AccountRepository, AccountWrite},
        private::TypedInjection,
        renewal::ResolutionResult,
        unavailable::UnavailableIntegrations,
        *,
    },
    application::meetings::{
        calendar_sync::{CalendarProvider, CalendarRuleInput},
        dispatch::{MeetingActor, MeetingReadiness},
    },
    application::services::mcp_client::McpPreparation,
    application::workflow::http::HttpOrigin,
    domain::integrations::{authority::ApprovedDestination, *},
    infra::{
        config::{AppConfig, IntegrationOAuthConfig},
        integrations::registry_with_scripted_oauth,
        setup::{compose_meeting_runtime, compose_meeting_services},
    },
};

use super::*;

struct CalendarPeer {
    native: IntegrationTransports,
    origin: HttpOrigin,
}

#[async_trait::async_trait]
impl AuthenticatedTransports for CalendarPeer {
    fn http_url(&self, invocation: &AuthorizedInvocation) -> IntegrationResult<Url> {
        self.native.http_url(invocation)
    }

    async fn prepare_http(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        injection: TypedInjection,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        self.native
            .prepare_http_loopback(invocation, context, injection, self.origin.clone())
            .await
    }

    fn mcp_destination(&self, _: &ApprovedDestination) -> IntegrationResult<()> {
        Err(IntegrationError::Denied)
    }

    async fn prepare_mcp(
        &self,
        _: &AuthorizedInvocation,
        _: &ExecutionContext,
        _: TypedInjection,
        _: McpPreparation,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        Err(IntegrationError::Denied.into())
    }

    async fn discover_mcp(
        &self,
        _: &OwnerDiscoveryContext,
        _: TypedInjection,
        _: McpPreparation,
    ) -> ResolutionResult<Box<dyn discovery::PreparedCatalog>> {
        Err(IntegrationError::Denied.into())
    }

    async fn verify_google_spreadsheets(
        &self,
        _: &ApprovedDestination,
        _: &[SpreadsheetId],
        _: TypedInjection,
        _: McpPreparation,
    ) -> ResolutionResult<Vec<VerifiedSpreadsheet>> {
        Err(IntegrationError::Denied.into())
    }
}

pub(super) async fn calendar_gateway(
    f: &Fixture,
    peer: &Server,
    provider: CalendarProvider,
    expired: bool,
) -> (Arc<dyn IntegrationGateway>, ConnectedAccount) {
    calendar_gateway_for(f, peer, provider, expired, f.owner).await
}

async fn calendar_gateway_for(
    f: &Fixture,
    peer: &Server,
    provider: CalendarProvider,
    expired: bool,
    user: Uuid,
) -> (Arc<dyn IntegrationGateway>, ConnectedAccount) {
    let (app, prefix, scope) = match provider {
        CalendarProvider::GoogleCalendar => (
            "google_calendar-read_only",
            "GOOGLE_CALENDAR",
            "https://www.googleapis.com/auth/calendar.events.readonly https://www.googleapis.com/auth/calendar.calendars.readonly",
        ),
        CalendarProvider::MicrosoftOutlook => (
            "microsoft_outlook-meeting_calendar",
            "MICROSOFT",
            "Calendars.Read",
        ),
    };
    let oauth = IntegrationOAuthConfig::from_lookup(|key| {
        if key == format!("INTEGRATION_{prefix}_CLIENT_ID") {
            Some("fixture-calendar-client".into())
        } else if key == format!("INTEGRATION_{prefix}_CLIENT_SECRET") {
            Some("fixture-calendar-secret".into())
        } else {
            None
        }
    })
    .unwrap();
    let config = AppConfig::for_test();
    let registry = Arc::new(
        registry_with_scripted_oauth(
            &config,
            &oauth,
            Arc::new(OAuthHttpClient::scripted(
                format!("{}/token", peer.base),
                None,
            )),
        )
        .unwrap(),
    );
    let vault = PostgresVault::with_registry(f.store.as_ref().clone(), registry.clone());
    let entry = registry.get(&AppId::parse(app).unwrap()).unwrap();
    let mut credential = json!({
        "subject":user.to_string(),"client":"fixture-calendar-client","scopes":scope.split_ascii_whitespace().collect::<Vec<_>>(),
        "refresh_token":"fixture-refresh","access_token":"fixture-access",
        "expires_at":Utc::now()+Duration::minutes(if expired {-1} else {60}),"generation":1,
    });
    let label = if provider == CalendarProvider::GoogleCalendar {
        "mailbox"
    } else {
        "account_label"
    };
    credential[label] = json!("calendar@example.test");
    let payload = SecretString::from(credential.to_string());
    let account = vault
        .create(
            &owner_for_user(user),
            AccountWrite {
                key: AccountKey::parse("test-calendar").unwrap(),
                provider: entry.provider.id.clone(),
                config: entry.config.id.clone(),
                method: entry.provider.method,
                schema: entry.provider.schema.clone(),
                identity: entry.adapter.validate(&payload).unwrap(),
                metadata: AccountMetadata::new("Calendar fixture".into(), None).unwrap(),
                payload,
            },
        )
        .await
        .unwrap();
    let bindings = Arc::new(PostgresIntegrationBindings {
        persistence: f.store.as_ref().clone(),
        vault: vault.clone(),
    });
    let engine = Arc::new(AuthenticatedExecution {
        registry,
        credentials: Arc::new(vault.clone()),
        transports: Arc::new(CalendarPeer {
            native: IntegrationTransports {
                http: crate::adapters::guarded_http::HttpDestinationPolicy::new([peer
                    .base
                    .clone()])
                .unwrap(),
                mcp: Arc::new(HttpMcpClient::new(EndpointPolicy::new([]).unwrap())),
            },
            origin: HttpOrigin::parse(&peer.base).unwrap(),
        }),
    });
    (
        vault.gateway(bindings, Arc::new(UnavailableIntegrations), engine),
        account,
    )
}

pub(super) fn wire_event(
    provider: CalendarProvider,
    id: &str,
    start: chrono::DateTime<Utc>,
    cancelled: bool,
) -> Value {
    match provider {
        CalendarProvider::GoogleCalendar => json!({
            "id":id,"recurringEventId":"series-a","status":if cancelled {"cancelled"} else {"confirmed"},
            "originalStartTime":{"dateTime":"2026-03-06T09:00:00","timeZone":"America/New_York"},
            "start":{"dateTime":start.to_rfc3339()},"visibility":"default",
            "hangoutLink":"https://meet.google.com/abc-defg-hij",
        }),
        CalendarProvider::MicrosoftOutlook => json!({
            "id":id,"seriesMasterId":"series-a","type":"exception","originalStart":"2026-03-06T14:00:00Z",
            "start":{"dateTime":start.to_rfc3339(),"timeZone":"UTC"},
            "isCancelled":cancelled,"isDraft":false,"isAllDay":false,"sensitivity":"normal",
            "responseStatus":{"response":"accepted"},"isOrganizer":true,
            "onlineMeeting":{"joinUrl":"https://meet.google.com/abc-defg-hij"},
        }),
    }
}

pub(super) fn feed(provider: CalendarProvider, item: Option<Value>) -> axum::response::Response {
    let field = if provider == CalendarProvider::GoogleCalendar {
        "items"
    } else {
        "value"
    };
    let items = item.into_iter().collect::<Vec<_>>();
    response(200, json!({ (field):items }))
}

#[tokio::test]
async fn ui_meetings_calendar_mutations_hide_foreign_rules_accounts_and_destinations() {
    use super::phase_two::MeetingHttp;
    use crate::{
        adapters::persistence::test_support::{create_channel, insert_root_member},
        application::ports::channel::ChannelWrite,
        entities::{access_level::AccessLevel, company_member::CompanyAccessRole},
    };

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let (other, _) = f.sibling(MeetingProviderKind::Recall).await;
    sqlx::query(
        "UPDATE company_meeting_settings SET enabled=true,remote_enabled=true WHERE company_id=$1",
    )
    .bind(other.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let foreign_desk = create_channel(
        &f.store,
        other.as_uuid(),
        ChannelWrite {
            name: "Foreign calendar desk".into(),
            slug: "foreign-calendar-desk".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let member = insert_user(f.pool()).await;
    insert_root_member(
        f.pool(),
        f.company,
        member,
        CompanyAccessRole::Member,
        AccessLevel::L2,
    )
    .await;
    let provider = CalendarProvider::GoogleCalendar;
    let canonical = "primary-calendar@example.test";
    let server = Server::start([
        feed(
            provider,
            Some(wire_event(
                provider,
                "selected-event",
                Utc::now() + Duration::hours(1),
                false,
            )),
        ),
        response(200, json!({"id":canonical})),
    ])
    .await;
    let (gateway, owner_account) = calendar_gateway(&f, &server, provider, false).await;
    let (_, member_account) = calendar_gateway_for(&f, &server, provider, false, member).await;
    let mut services = compose_meeting_services(
        Arc::new(MeetingDrivers {
            managed: ManagedMeetingApiDriver::scripted(&server.base, &server.base),
            self_hosted: None,
        }),
        None,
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
            managed_provider: true,
            remote_consumer: true,
            ..Default::default()
        },
        None,
    );
    Arc::get_mut(&mut services).unwrap().runtime = Some(runtime);
    let mut local =
        MeetingHttp::with_services(f.company, Arc::new(AppConfig::for_test()), services);
    let owner_rule = Uuid::new_v4();
    let member_rule = Uuid::new_v4();
    let other_rule = Uuid::new_v4();
    let browse =
        |account: &ConnectedAccount| format!("/calendar-accounts/{}/browse", account.id.as_uuid());
    let configure =
        |id, account: &ConnectedAccount, revision, calendar: &str, target, key: &str| {
            json!({
                "id":id, "provider":provider, "account_id":account.id.as_uuid(),
                "account_authorization":account.authorization_revision.get(),
                "expected_revision":revision, "calendar_id":calendar,
                "target":{"channel_id":target,"access_level":0},
                "mode":"selected_events_only","selections":[{"kind":"event","key":key}],
                "consent_confirmed":true,
            })
        };
    let (status, page) = local
        .json(f.owner, "POST", &browse(&owner_account), None, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let selected = page["occurrences"][0]["key"].as_str().unwrap();
    for (company, user, rule, account) in [
        (f.company, f.owner, owner_rule, &owner_account),
        (f.company, member, member_rule, &member_account),
        (other, f.owner, other_rule, &owner_account),
    ] {
        local.company = company;
        let body = configure(rule, account, None, "primary", None::<Uuid>, selected);
        let (status, saved) = local
            .json(user, "POST", "/calendar-rules", None, body)
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(saved, json!({"id":rule,"revision":1,"enabled":true}));
    }

    let inventory = || async {
        sqlx::query_scalar::<_, Value>(
            "SELECT jsonb_build_array(
                (SELECT jsonb_agg(to_jsonb(g) ORDER BY g.id) FROM integration_use_grants g),
                (SELECT jsonb_agg(to_jsonb(p) ORDER BY p.id) FROM meeting_calendar_previews p),
                (SELECT jsonb_agg(to_jsonb(r) ORDER BY r.id) FROM meeting_calendar_rules r),
                (SELECT jsonb_agg(to_jsonb(s) ORDER BY s.company_id,s.rule_id,s.kind,s.selection_key)
                 FROM meeting_calendar_selections s)
            )",
        )
        .fetch_one(f.pool())
        .await
        .unwrap()
    };
    let before = inventory().await;
    let provider_calls = server.calls();
    assert_eq!(provider_calls.len(), 1);
    assert_eq!(before[0].as_array().unwrap().len(), 4);
    assert_eq!(before[1].as_array().unwrap().len(), 1);
    assert_eq!(before[2].as_array().unwrap().len(), 3);
    assert_eq!(before[3].as_array().unwrap().len(), 3);

    local.company = f.company;
    let rejected = local
        .json(member, "POST", &browse(&owner_account), None, json!({}))
        .await;
    assert_eq!(
        rejected.0,
        StatusCode::NOT_FOUND,
        "foreign browse: {}",
        rejected.1
    );
    let attempts = [
        (
            "foreign account",
            f.company,
            member,
            member_rule,
            &owner_account,
            Some(1),
            None,
        ),
        (
            "member's rule",
            f.company,
            member,
            owner_rule,
            &member_account,
            Some(1),
            None,
        ),
        (
            "member's create collision",
            f.company,
            member,
            owner_rule,
            &member_account,
            None,
            None,
        ),
        (
            "other company's rule",
            other,
            f.owner,
            owner_rule,
            &owner_account,
            Some(1),
            None,
        ),
        (
            "other company's create collision",
            other,
            f.owner,
            owner_rule,
            &owner_account,
            None,
            None,
        ),
        (
            "foreign selection destination",
            f.company,
            f.owner,
            owner_rule,
            &owner_account,
            Some(1),
            Some(foreign_desk.id),
        ),
    ];
    for (case, company, user, rule, account, revision, channel) in attempts {
        local.company = company;
        for calendar in [canonical, "primary"] {
            let body = configure(
                rule,
                account,
                revision,
                calendar,
                channel,
                "unexpected-selection",
            );
            let denied = local
                .json(user, "POST", "/calendar-rules", None, body)
                .await;
            assert_eq!(denied, rejected, "{case} ({calendar})");
            assert_eq!(server.calls(), provider_calls, "{case} ({calendar})");
            assert_eq!(inventory().await, before, "{case} ({calendar})");
        }
    }
    let revoke = format!("/calendar-rules/{owner_rule}/revoke");
    for (company, user) in [(f.company, member), (other, f.owner)] {
        local.company = company;
        assert_eq!(
            local
                .json(user, "POST", &revoke, None, json!({"revision":1}))
                .await,
            rejected
        );
    }
    assert_eq!(server.calls(), provider_calls);
    assert_eq!(inventory().await, before);

    local.company = f.company;
    let body = configure(
        member_rule,
        &member_account,
        Some(1),
        canonical,
        None,
        selected,
    );
    let (status, saved) = local
        .json(member, "POST", "/calendar-rules", None, body)
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved, json!({"id":member_rule,"revision":2,"enabled":true}));
    assert_eq!(
        server.calls()[1],
        (
            "GET".into(),
            "/calendar/v3/calendars/primary?fields=id".into()
        )
    );
    assert_eq!(server.calls().len(), 2);
    let (status, revoked) = local
        .json(f.owner, "POST", &revoke, None, json!({"revision":1}))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{revoked}");

    let mut sibling = local.clone();
    sibling.company = other;
    let shared_id = Uuid::new_v4();
    let body = configure(shared_id, &owner_account, None, "primary", None, selected);
    let (local_result, sibling_result) = tokio::join!(
        local.json(f.owner, "POST", "/calendar-rules", None, body.clone()),
        sibling.json(f.owner, "POST", "/calendar-rules", None, body)
    );
    let mut statuses = [local_result.0, sibling_result.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::NOT_FOUND]);
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM meeting_calendar_rules WHERE id=$1 AND enabled AND use_grant_id IS NOT NULL",
    )
    .bind(shared_id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(stored, 1);
    assert_eq!(server.calls().len(), 2);
}

fn cancellation(
    provider: CalendarProvider,
    start: chrono::DateTime<Utc>,
    cancelled: bool,
) -> Value {
    let mut event = wire_event(provider, "late-exception", start, cancelled);
    if provider == CalendarProvider::GoogleCalendar {
        event["originalStartTime"]["dateTime"] = json!("2026-03-13T09:00:00");
    } else {
        event["originalStart"] = json!("2026-03-13T13:00:00Z");
    }
    event
}

fn interrupted_page(
    provider: CalendarProvider,
    start: chrono::DateTime<Utc>,
) -> axum::response::Response {
    let event = cancellation(provider, start, true);
    match provider {
        CalendarProvider::GoogleCalendar => response(
            200,
            json!({"items":[event],"nextPageToken":"fixture-second"}),
        ),
        CalendarProvider::MicrosoftOutlook => {
            let mut answer = response(200, json!({"value":[event]}));
            answer
                .headers_mut()
                .insert("x-fixture-graph-next", "true".parse().unwrap());
            answer
        }
    }
}

#[tokio::test]
async fn meeting_calendar_sync_both_scoped_vault_providers_suspend_and_resume_one_occurrence() {
    for provider in [
        CalendarProvider::GoogleCalendar,
        CalendarProvider::MicrosoftOutlook,
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        let start = Utc::now() + Duration::seconds(45);
        let moved = start + Duration::seconds(5);
        let revised = wire_event(provider, "new-exception", moved, false);
        let handle = Uuid::new_v4();
        let page_field = if provider == CalendarProvider::GoogleCalendar {
            "items"
        } else {
            "value"
        };
        let mut initial = vec![
            wire_event(provider, "old-exception", start, false),
            cancellation(provider, start, false),
        ];
        if provider == CalendarProvider::GoogleCalendar {
            initial.push(json!({
                "id":"all-day-exception","recurringEventId":"series-a","status":"confirmed",
                "originalStartTime":{"date":"2026-03-20"},"start":{"date":"2026-03-20"},
                "hangoutLink":"https://meet.google.com/abc-defg-hij",
            }));
        }
        let server = Server::start([
            response(200, json!({ (page_field): initial })),
            interrupted_page(provider, start),
            response(503, json!({"error":"scripted interruption"})),
            feed(provider, None),
            feed(provider, Some(revised.clone())),
            response(200, revised),
            response(201, json!({"id":handle})),
        ])
        .await;
        let (gateway, account) = calendar_gateway(&f, &server, provider, false).await;
        let services = compose_meeting_services(
            Arc::new(MeetingDrivers {
                managed: ManagedMeetingApiDriver::scripted(&server.base, &server.base),
                self_hosted: None,
            }),
            None,
            None,
            Arc::new(Policy(AtomicU8::new(0))),
        )
        .unwrap();
        let meetings = compose_meeting_runtime(
            f.store.as_ref().clone(),
            &services,
            gateway,
            Url::parse("https://openbot.example.test/").unwrap(),
            MeetingReadiness {
                managed_provider: true,
                remote_consumer: true,
                ..Default::default()
            },
            None,
        );
        let rule = Uuid::new_v4();
        let input: CalendarRuleInput = serde_json::from_value(json!({
            "id":rule,"provider":provider,"account_id":account.id.as_uuid(),
            "account_authorization":account.authorization_revision.get(),"calendar_id":"primary",
            "target":{"access_level":0},"mode":"selected_events_only","selections":[{"kind":"series","key":"series-a"}],
            "consent_confirmed":true,
        })).unwrap();
        let configured = meetings
            .calendar_authorizations
            .configure(
                MeetingActor {
                    company: f.company,
                    user: f.owner,
                },
                input,
            )
            .await
            .unwrap();
        assert!(configured.enabled);
        let due = || async {
            sqlx::query(
                "UPDATE meeting_calendar_rules SET next_sync_at=clock_timestamp() WHERE id=$1",
            )
            .bind(rule)
            .execute(f.pool())
            .await
            .unwrap();
        };
        let observed = || async {
            sqlx::query_as::<_, (Uuid, bool, chrono::DateTime<Utc>, i64, String)>(
                "SELECT session.id,occurrence.eligible,occurrence.observed_start_at,occurrence.schedule_revision,session.status
                FROM meeting_calendar_occurrences AS occurrence
                JOIN meeting_sessions AS session ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
                WHERE occurrence.rule_id=$1 AND occurrence.event_id<>'late-exception'",
            ).bind(rule).fetch_one(f.pool()).await.unwrap()
        };
        assert!(meetings.calendar.step().await.unwrap());
        assert_eq!(
            server.calls().len(),
            1,
            "the first calendar read must enter the approved provider transport"
        );
        let headers = server.headers(0);
        assert!(
            headers
                .get("authorization")
                .is_some_and(|value| value == "Bearer fixture-access")
        );
        if provider == CalendarProvider::MicrosoftOutlook {
            assert!(
                headers.get("prefer").is_some_and(
                    |value| value == "IdType=\"ImmutableId\", outlook.timezone=\"UTC\""
                )
            );
        }
        let scheduled: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM meeting_calendar_occurrences WHERE rule_id=$1",
        )
        .bind(rule)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(
            scheduled, 2,
            "the two timed exceptions qualify without the all-day exception"
        );
        let before = observed().await;
        assert!(before.1);
        assert!(
            before
                .2
                .signed_duration_since(start)
                .num_microseconds()
                .unwrap()
                .abs()
                < 2
        );

        let checkpoint = || async {
            sqlx::query_scalar::<_, chrono::DateTime<Utc>>(
                "SELECT last_synced_at FROM meeting_calendar_rules WHERE id=$1",
            )
            .bind(rule)
            .fetch_one(f.pool())
            .await
            .unwrap()
        };
        let previous_checkpoint = checkpoint().await;
        due().await;
        assert!(meetings.calendar.step().await.unwrap());
        assert_eq!(observed().await, before);
        assert_eq!(checkpoint().await, previous_checkpoint);
        let explicitly_cancelled: String = sqlx::query_scalar(
            "SELECT session.status FROM meeting_sessions AS session
            JOIN meeting_calendar_occurrences AS occurrence ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
            WHERE occurrence.rule_id=$1 AND occurrence.event_id='late-exception'",
        ).bind(rule).fetch_one(f.pool()).await.unwrap();
        assert_eq!(explicitly_cancelled, "cancelled");

        due().await;
        assert!(meetings.calendar.step().await.unwrap());
        let absent = observed().await;
        assert_eq!(
            (absent.0, absent.1, absent.4.as_str()),
            (before.0, false, "scheduled")
        );
        assert!(absent.3 > before.3);
        assert!(!meetings.dispatch.step().await.unwrap());

        due().await;
        assert!(meetings.calendar.step().await.unwrap());
        let resumed = observed().await;
        assert_eq!((resumed.0, resumed.1), (before.0, true));
        assert!(
            resumed
                .2
                .signed_duration_since(moved)
                .num_microseconds()
                .unwrap()
                .abs()
                < 2
        );
        assert!(meetings.dispatch.step().await.unwrap());
        let bound: Uuid =
            sqlx::query_scalar("SELECT provider_session_id FROM meeting_sessions WHERE id=$1")
                .bind(before.0)
                .fetch_one(f.pool())
                .await
                .unwrap();
        assert_eq!(bound, handle);
        let calls = server.calls();
        assert_eq!(calls.len(), 7);
        assert!(calls[5].1.contains("new-exception"));
        assert_eq!(calls[6].0, "POST");
    }
}

#[derive(Default)]
struct CalendarEffects {
    mode: AtomicU8,
    hold_one_read: std::sync::atomic::AtomicBool,
    entered: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl MeetingEgressPolicy for CalendarEffects {
    async fn allows(&self, _: CompanyId, effect: MeetingEffect) -> AppResult<bool> {
        if effect == MeetingEffect::Calendar && self.hold_one_read.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        match (effect, self.mode.load(Ordering::SeqCst)) {
            (MeetingEffect::Dispatch, 1) => Ok(false),
            (MeetingEffect::Dispatch, 2) => Err(AppError::ServiceUnavailable("policy test".into())),
            (MeetingEffect::Calendar, 3) => Ok(false),
            _ => Ok(true),
        }
    }
}

fn continuation(provider: CalendarProvider, events: Vec<Value>) -> axum::response::Response {
    match provider {
        CalendarProvider::GoogleCalendar => response(
            200,
            json!({"items":events,"nextPageToken":"fixture-second"}),
        ),
        CalendarProvider::MicrosoftOutlook => {
            let mut answer = response(200, json!({"value":events}));
            answer
                .headers_mut()
                .insert("x-fixture-graph-next", "true".parse().unwrap());
            answer
        }
    }
}

#[tokio::test]
async fn meeting_calendar_sync_rule_edit_revocation_policy_and_competing_dispatch_for_both_providers()
 {
    for provider in [
        CalendarProvider::GoogleCalendar,
        CalendarProvider::MicrosoftOutlook,
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        let start = Utc::now() + Duration::seconds(40);
        let a = wire_event(provider, "event-a", start, false);
        let mut b = cancellation(provider, start + Duration::seconds(4), false);
        b["id"] = json!("event-b");
        let mut private = wire_event(provider, "event-private", start, false);
        let mut declined = wire_event(provider, "event-declined", start, false);
        match provider {
            CalendarProvider::GoogleCalendar => {
                private["visibility"] = json!("private");
                private["originalStartTime"]["dateTime"] = json!("2026-03-20T09:00:00");
                declined["attendees"] = json!([{"self":true,"responseStatus":"declined"}]);
                declined["originalStartTime"]["dateTime"] = json!("2026-03-27T09:00:00");
            }
            CalendarProvider::MicrosoftOutlook => {
                private["sensitivity"] = json!("private");
                private["originalStart"] = json!("2026-03-20T13:00:00Z");
                declined["responseStatus"]["response"] = json!("declined");
                declined["originalStart"] = json!("2026-03-27T13:00:00Z");
            }
        }
        let field = if provider == CalendarProvider::GoogleCalendar {
            "items"
        } else {
            "value"
        };
        let joined = Uuid::new_v4();
        let mut moved = b.clone();
        moved["id"] = json!("moved-event-b");
        moved["start"]["dateTime"] = json!((start + Duration::seconds(7)).to_rfc3339());
        let both = || response(200, json!({(field):[a.clone(),b.clone()]}));
        let peer = Server::start([
            response(200,json!({"access_token":"fixture-renewed-access","refresh_token":"fixture-renewed-refresh",
                "expires_in":3600,"token_type":"Bearer"})),
            feed(provider, Some(a.clone())),
            feed(provider, Some(a.clone())),
            feed(provider, Some(a.clone())),
            continuation(provider, vec![a.clone(), private, declined]),
            feed(provider, Some(b.clone())),
            both(),
            both(),
            response(200, json!({(field):[a.clone(),moved.clone()]})),
            response(200, moved.clone()),
            response(201, json!({"id":joined})),
        ])
        .await;
        let (gateway, account) = calendar_gateway(&f, &peer, provider, true).await;
        let policy = Arc::new(CalendarEffects::default());
        let services = compose_meeting_services(
            Arc::new(MeetingDrivers {
                managed: ManagedMeetingApiDriver::scripted(&peer.base, &peer.base),
                self_hosted: None,
            }),
            None,
            None,
            policy.clone(),
        )
        .unwrap();
        let runtime = compose_meeting_runtime(
            f.store.as_ref().clone(),
            &services,
            gateway,
            Url::parse("https://openbot.example.test/").unwrap(),
            MeetingReadiness {
                managed_provider: true,
                remote_consumer: true,
                ..Default::default()
            },
            None,
        );
        let actor = MeetingActor {
            company: f.company,
            user: f.owner,
        };
        let rule = Uuid::new_v4();
        let input = |revision, selections: Vec<Value>| -> CalendarRuleInput {
            serde_json::from_value(json!({"id":rule,"expected_revision":revision,"provider":provider,
                "account_id":account.id.as_uuid(),"account_authorization":account.authorization_revision.get(),
                "calendar_id":"primary","target":{"access_level":0},"mode":"selected_events_only",
                "selections":selections,"consent_confirmed":true})).unwrap()
        };
        let a_only = vec![json!({"kind":"event","key":"event-a"})];
        let selected = |a_key: &str| {
            vec![
                json!({"kind":"series","key":"series-a"}),
                json!({"kind":"exclude_occurrence","key":a_key}),
            ]
        };
        let first = runtime
            .calendar_authorizations
            .configure(actor, input(None, a_only.clone()))
            .await
            .unwrap();
        let same = runtime
            .calendar_authorizations
            .configure(actor, input(None, a_only.clone()))
            .await
            .unwrap();
        assert_eq!(first.revision, same.revision);
        let (proof, rule_scope) = runtime
            .calendar
            .store
            .claim_calendar(WorkerId::random())
            .await
            .unwrap()
            .unwrap();
        let mut wrong_account = rule_scope.clone();
        wrong_account.account_id = Uuid::new_v4();
        let mut wrong_calendar = rule_scope.clone();
        wrong_calendar.calendar_id = "different-calendar".into();
        let mut wrong_provider = rule_scope.clone();
        wrong_provider.provider = match provider {
            CalendarProvider::GoogleCalendar => CalendarProvider::MicrosoftOutlook,
            CalendarProvider::MicrosoftOutlook => CalendarProvider::GoogleCalendar,
        };
        let mut stale_grant = rule_scope.clone();
        stale_grant.grant_revision += 1;
        let mut wrong_host = rule_scope.clone();
        wrong_host.id = Uuid::new_v4();
        for invalid in [
            wrong_account,
            wrong_calendar,
            wrong_provider,
            stale_grant,
            wrong_host,
        ] {
            assert!(
                runtime
                    .calendar
                    .reader
                    .page(&invalid, proof, None)
                    .await
                    .is_err()
            );
        }
        policy.mode.store(3, Ordering::SeqCst);
        assert!(
            runtime
                .calendar
                .reader
                .page(&rule_scope, proof, None)
                .await
                .is_err()
        );
        assert!(peer.calls().is_empty());
        runtime
            .calendar
            .store
            .retry_scan(proof, &rule_scope)
            .await
            .unwrap();

        let (poison_company, _) = f.sibling(MeetingProviderKind::Recall).await;
        let poison_id = Uuid::new_v4();
        sqlx::query("UPDATE company_meeting_settings SET enabled=true,remote_enabled=true WHERE company_id=$1")
            .bind(poison_company.as_uuid()).execute(f.pool()).await.unwrap();
        sqlx::query("INSERT INTO meeting_calendar_rules(id,company_id,user_id,integration_account_id,use_grant_id,account_authorization,
            grant_revision,calendar_provider,calendar_id,access_level,default_visibility,consent_confirmed_at,enabled,attempts,
            lease_owner,lease_execution,lease_expires_at) VALUES($1,$2,$3,$4,$5,1,1,$6,'primary',0,'private_requester',clock_timestamp(),true,
            8,gen_random_uuid(),gen_random_uuid(),clock_timestamp()-interval '10 seconds')")
            .bind(poison_id).bind(poison_company.as_uuid()).bind(f.owner).bind(account.id.as_uuid()).bind(rule_scope.grant_id)
            .bind(provider.code()).execute(f.pool()).await.unwrap();
        let scan = || async {
            sqlx::query(
                "UPDATE meeting_calendar_rules SET next_sync_at=clock_timestamp() WHERE id=$1",
            )
            .bind(rule)
            .execute(f.pool())
            .await
            .unwrap();
            runtime.calendar.step().await.unwrap()
        };
        let sessions = || async {
            sqlx::query_as::<_,(String,String,Uuid,bool,i64)>("SELECT occurrence.event_id,occurrence.occurrence_key,
                occurrence.meeting_session_id,occurrence.eligible,occurrence.rule_revision
                FROM meeting_calendar_occurrences AS occurrence WHERE occurrence.rule_id=$1 ORDER BY occurrence.event_id")
                .bind(rule).fetch_all(f.pool()).await.unwrap()
        };
        let mut blocking = f.pool().begin().await.unwrap();
        sqlx::query("SELECT id FROM meeting_calendar_rules WHERE id=$1 FOR UPDATE")
            .bind(poison_id)
            .execute(&mut *blocking)
            .await
            .unwrap();
        policy.mode.store(1, Ordering::SeqCst);
        assert!(scan().await);
        assert_eq!(peer.calls().len(), 2);
        assert_eq!(peer.calls()[0], ("POST".into(), "/token".into()));
        assert_eq!(
            peer.headers(1)["authorization"],
            "Bearer fixture-renewed-access"
        );
        assert!(sessions().await.is_empty());
        blocking.rollback().await.unwrap();
        policy.mode.store(0, Ordering::SeqCst);
        assert!(scan().await);
        let poison_state: (bool, i32, Option<i64>, Option<Uuid>) = sqlx::query_as(
            "SELECT enabled,attempts,configuration_revision,lease_execution
            FROM meeting_calendar_rules WHERE id=$1",
        )
        .bind(poison_id)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(poison_state, (false, 8, None, None));
        assert_eq!(peer.calls().len(), 3);
        let original = sessions().await;
        assert_eq!(original.len(), 1);
        assert!(original[0].3);
        policy.mode.store(2, Ordering::SeqCst);
        assert!(scan().await);
        assert_eq!(sessions().await.len(), 1);
        assert!(!sessions().await[0].3);
        assert!(!runtime.dispatch.step().await.unwrap());
        policy.mode.store(0, Ordering::SeqCst);
        let original_a = original[0].2;
        let key_a = original[0].1.clone();
        let expanded = runtime
            .calendar_authorizations
            .configure(
                actor,
                input(
                    Some(first.revision),
                    vec![json!({"kind":"series","key":"series-a"})],
                ),
            )
            .await
            .unwrap();
        assert!(scan().await);
        let current = sessions().await;
        assert_eq!(current.len(), 2);
        assert_eq!(
            (current[0].2, current[0].3, current[0].4),
            (original_a, true, expanded.revision)
        );
        let target_b = current[1].2;
        let excluded = runtime
            .calendar_authorizations
            .configure(actor, input(Some(expanded.revision), selected(&key_a)))
            .await
            .unwrap();
        assert!(scan().await);
        let current = sessions().await;
        assert_eq!(
            (current[0].2, current[0].3, current[1].2, current[1].3),
            (original_a, false, target_b, true)
        );
        runtime
            .calendar_authorizations
            .revoke(actor, rule, excluded.revision)
            .await
            .unwrap();
        let calls_before = peer.calls().len();
        assert!(!runtime.dispatch.step().await.unwrap());
        let stale = runtime
            .calendar_authorizations
            .configure(actor, input(Some(excluded.revision), selected(&key_a)))
            .await;
        assert!(matches!(stale, Err(AppError::Conflict(_))));
        let stored: (bool,i64,Option<i64>)=sqlx::query_as("SELECT enabled,rule_revision,configuration_revision FROM meeting_calendar_rules WHERE id=$1")
            .bind(rule).fetch_one(f.pool()).await.unwrap();
        assert_eq!(stored, (false, excluded.revision + 1, None));
        assert!(!scan().await);
        assert_eq!(peer.calls().len(), calls_before);
        assert!(
            runtime
                .calendar_authorizations
                .configure(actor, input(Some(stored.1), selected(&key_a)))
                .await
                .unwrap()
                .enabled
        );
        assert!(scan().await);
        let dispatch = &runtime.dispatch;
        let competitor = crate::application::meetings::dispatch::MeetingDispatchWorker {
            store: dispatch.store.clone(),
            providers: dispatch.providers.clone(),
            policy: dispatch.policy.clone(),
            calendar: dispatch.calendar.clone(),
            owner: WorkerId::random(),
        };
        policy.hold_one_read.store(true, Ordering::SeqCst);
        let stale_dispatch = tokio::spawn({
            let dispatch = dispatch.clone();
            async move { dispatch.step().await }
        });
        tokio::time::timeout(std::time::Duration::from_secs(8), policy.entered.notified())
            .await
            .unwrap();
        // The outstanding prejoin lease predates this scan's updated start and event ID.
        assert!(scan().await);
        assert!(competitor.step().await.unwrap());
        policy.resume.notify_one();
        assert!(stale_dispatch.await.unwrap().unwrap());
        let spent:Vec<(Uuid,Uuid)>=sqlx::query_as("SELECT id,provider_session_id FROM meeting_sessions WHERE provider_session_id IS NOT NULL")
            .fetch_all(f.pool()).await.unwrap();
        assert_eq!(spent, [(target_b, joined)]);
        let calls = peer.calls();
        assert_eq!(calls.len(), 11);
        assert!(calls[9].1.contains("moved-event-b"));
        assert_eq!(calls[10].0, "POST");
    }
}

#[tokio::test]
async fn meeting_calendar_sync_exhaustion_parks_due_dispatches_until_fresh_confirmation() {
    use crate::application::meetings::calendar_sync::{Prejoin, PrejoinCalendar};

    for expired in [true, false] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        let (healthy_company, _) = f.sibling(MeetingProviderKind::Recall).await;
        sqlx::query("UPDATE company_meeting_settings SET enabled=true,remote_enabled=true WHERE company_id=$1")
            .bind(healthy_company.as_uuid()).execute(f.pool()).await.unwrap();
        let provider = CalendarProvider::GoogleCalendar;
        let start = Utc::now() + Duration::seconds(40);
        let occurrence = wire_event(provider, "exhausted-occurrence", start, false);
        let mut replies = vec![feed(provider, Some(occurrence.clone()))];
        if !expired {
            replies.push(response(503, json!({"error":"last calendar attempt"})));
        }
        replies.extend([
            feed(provider, None),
            feed(provider, Some(occurrence.clone())),
            response(200, occurrence),
            response(201, json!({"id":Uuid::new_v4()})),
        ]);
        let peer = Server::start(replies).await;
        let (gateway, account) = calendar_gateway(&f, &peer, provider, false).await;
        let services = compose_meeting_services(
            Arc::new(MeetingDrivers {
                managed: ManagedMeetingApiDriver::scripted(&peer.base, &peer.base),
                self_hosted: None,
            }),
            None,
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
                managed_provider: true,
                remote_consumer: true,
                ..Default::default()
            },
            None,
        );
        let owner = MeetingActor {
            company: f.company,
            user: f.owner,
        };
        let healthy_owner = MeetingActor {
            company: healthy_company,
            user: f.owner,
        };
        let rule = Uuid::new_v4();
        let healthy_rule = Uuid::new_v4();
        let input = |id, revision| {
            serde_json::from_value::<CalendarRuleInput>(json!({"id":id,"expected_revision":revision,
            "provider":provider,"account_id":account.id.as_uuid(),"account_authorization":account.authorization_revision.get(),
            "calendar_id":"primary","target":{"access_level":0},"mode":"selected_events_only",
            "selections":[{"kind":"series","key":"series-a"}],"consent_confirmed":true})).unwrap()
        };
        let created = runtime
            .calendar_authorizations
            .configure(owner, input(rule, None))
            .await
            .unwrap();
        assert!(runtime.calendar.step().await.unwrap());
        let old = runtime
            .dispatch
            .store
            .claim_dispatch(WorkerId::random())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(old.meeting.company, f.company);
        let job = old.lease.row.as_uuid();
        let before = sqlx::query_as::<_, (bool, i64)>(
            "SELECT eligible,schedule_revision FROM meeting_calendar_occurrences WHERE rule_id=$1",
        )
        .bind(rule)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert!(before.0);
        runtime
            .calendar_authorizations
            .configure(healthy_owner, input(healthy_rule, None))
            .await
            .unwrap();
        if expired {
            sqlx::query("UPDATE meeting_calendar_rules SET attempts=8,lease_owner=gen_random_uuid(),
              lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()-interval '1 second' WHERE id=$1")
                .bind(rule).execute(f.pool()).await.unwrap();
            // A previously leased prejoin stays fenced even if the retirement transaction is delayed.
            assert!(matches!(
                runtime.calendar.prejoin(old).await.unwrap(),
                Prejoin::Expired
            ));
            assert_eq!(peer.calls().len(), 1);
            let mut blocked = f.pool().begin().await.unwrap();
            sqlx::query("SELECT id FROM meeting_jobs WHERE id=$1 FOR UPDATE")
                .bind(job)
                .execute(&mut *blocked)
                .await
                .unwrap();
            // The healthy tenant can advance while retiring this rule's held job times out.
            assert!(runtime.calendar.step().await.unwrap());
            assert_eq!(peer.calls().len(), 2);
            blocked.rollback().await.unwrap();
            assert!(!runtime.calendar.step().await.unwrap());
        } else {
            sqlx::query("UPDATE meeting_calendar_rules SET attempts=7,next_sync_at=clock_timestamp()-interval '1 minute' WHERE id=$1")
                .bind(rule).execute(f.pool()).await.unwrap();
            assert!(runtime.calendar.step().await.unwrap());
            assert!(runtime.calendar.step().await.unwrap());
        }
        let facts:(bool,bool,i64,i32,Option<Uuid>,String)=sqlx::query_as("SELECT rule.enabled,occurrence.eligible,occurrence.schedule_revision,
             job.attempts,job.lease_execution,job.state FROM meeting_calendar_rules AS rule
             JOIN meeting_calendar_occurrences AS occurrence ON (occurrence.company_id,occurrence.rule_id)=(rule.company_id,rule.id)
             JOIN meeting_jobs AS job ON (job.company_id,job.meeting_session_id)=(occurrence.company_id,occurrence.meeting_session_id)
             WHERE job.id=$1").bind(job).fetch_one(f.pool()).await.unwrap();
        assert_eq!(
            facts,
            (false, false, before.1 + 1, 1, None, "pending".into())
        );
        let healthy: bool = sqlx::query_scalar(
            "SELECT last_synced_at IS NOT NULL FROM meeting_calendar_rules WHERE id=$1",
        )
        .bind(healthy_rule)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert!(healthy);
        let calls = peer.calls().len();
        assert!(matches!(
            runtime.calendar.prejoin(old).await.unwrap(),
            Prejoin::Expired
        ));
        runtime
            .dispatch
            .store
            .defer_dispatch(old, true)
            .await
            .unwrap();
        for _ in 0..2 {
            sqlx::query("UPDATE meeting_jobs SET available_at=clock_timestamp()-interval '2 minutes' WHERE id=$1")
                .bind(job).execute(f.pool()).await.unwrap();
            assert!(!runtime.dispatch.step().await.unwrap());
        }
        assert_eq!(peer.calls().len(), calls);
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT attempts FROM meeting_jobs WHERE id=$1")
                .bind(job)
                .fetch_one(f.pool())
                .await
                .unwrap(),
            1
        );
        let fresh = runtime
            .calendar_authorizations
            .configure(owner, input(rule, Some(created.revision)))
            .await
            .unwrap();
        assert!(fresh.enabled && fresh.revision > created.revision);
        assert!(runtime.calendar.step().await.unwrap());
        let rearmed: (bool,i64,Uuid)=sqlx::query_as("SELECT eligible,rule_revision,meeting_session_id FROM meeting_calendar_occurrences WHERE rule_id=$1")
            .bind(rule).fetch_one(f.pool()).await.unwrap();
        assert_eq!(
            rearmed,
            (true, fresh.revision, old.meeting.session.as_uuid())
        );
        assert!(runtime.dispatch.step().await.unwrap());
        let calls = peer.calls();
        assert!(
            calls[calls.len() - 2]
                .1
                .contains("/events/exhausted-occurrence?")
        );
        assert_eq!(calls.last().unwrap().0, "POST");
    }
}

#[tokio::test]
async fn meeting_deletion_cascade_suppresses_a_held_moved_occurrence_after_rule_revision() {
    use crate::application::meetings::deletion::MeetingDeletionStore;
    for provider in [
        CalendarProvider::GoogleCalendar,
        CalendarProvider::MicrosoftOutlook,
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        let start = Utc::now() + Duration::seconds(70);
        let before = wire_event(provider, "original", start, false);
        let moved = wire_event(provider, "moved", start + Duration::seconds(30), false);
        let mut sibling = wire_event(provider, "sibling", start + Duration::seconds(40), false);
        match provider {
            CalendarProvider::GoogleCalendar => {
                sibling["originalStartTime"]["dateTime"] = json!("2026-03-13T09:00:00")
            }
            CalendarProvider::MicrosoftOutlook => {
                sibling["originalStart"] = json!("2026-03-13T13:00:00Z")
            }
        }
        let field = if provider == CalendarProvider::GoogleCalendar {
            "items"
        } else {
            "value"
        };
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let prejoin_entered = Arc::new(tokio::sync::Notify::new());
        let prejoin_release = Arc::new(tokio::sync::Notify::new());
        let prejoin_response = futures::stream::once({
            let entered = prejoin_entered.clone();
            let release = prejoin_release.clone();
            let fresh = before.clone();
            async move {
                entered.notify_one();
                release.notified().await;
                Ok::<_, std::io::Error>(bytes::Bytes::from(fresh.to_string()))
            }
        });
        let held = futures::stream::once({
            let entered = entered.clone();
            let release = release.clone();
            let moved = moved.clone();
            async move {
                entered.notify_one();
                release.notified().await;
                Ok::<_, std::io::Error>(bytes::Bytes::from(json!({(field):[moved]}).to_string()))
            }
        });
        let peer = Server::start([
            feed(provider, Some(before)),
            axum::http::Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(axum::body::Body::from_stream(held))
                .unwrap(),
            axum::http::Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(axum::body::Body::from_stream(prejoin_response))
                .unwrap(),
            response(200, json!({"id":"fixture-primary-calendar"})),
            response(200, json!({ (field): [moved,sibling] })),
        ])
        .await;
        let (gateway, account) = calendar_gateway(&f, &peer, provider, false).await;
        let services = compose_meeting_services(
            Arc::new(MeetingDrivers {
                managed: ManagedMeetingApiDriver::scripted(&peer.base, &peer.base),
                self_hosted: None,
            }),
            None,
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
                managed_provider: true,
                remote_consumer: true,
                ..Default::default()
            },
            None,
        );
        let actor = MeetingActor {
            company: f.company,
            user: f.owner,
        };
        let rule = Uuid::new_v4();
        let input = |expected| {
            serde_json::from_value::<CalendarRuleInput>(json!({
            "id":rule,"expected_revision":expected,"provider":provider,"account_id":account.id.as_uuid(),
            "account_authorization":account.authorization_revision.get(),"calendar_id":"primary",
            "target":{"access_level":0},"mode":"selected_events_only","selections":[{"kind":"series","key":"series-a"}],
            "consent_confirmed":true,
        })).unwrap()
        };
        let configured = runtime
            .calendar_authorizations
            .configure(actor, input(None))
            .await
            .unwrap();
        assert!(runtime.calendar.step().await.unwrap());
        let session: Uuid = sqlx::query_scalar(
            "SELECT meeting_session_id FROM meeting_calendar_occurrences WHERE rule_id=$1",
        )
        .bind(rule)
        .fetch_one(f.pool())
        .await
        .unwrap();
        sqlx::query("UPDATE meeting_calendar_rules SET next_sync_at=clock_timestamp() WHERE id=$1")
            .bind(rule)
            .execute(f.pool())
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            let (scan, ()) = tokio::join!(runtime.calendar.step(), async {
                entered.notified().await;
                let meeting = ScopedMeeting {
                    company: f.company,
                    session: MeetingSessionId::new(session),
                };
                make_job_due(&f, meeting, "dispatch").await;
                let (prejoin, ()) = tokio::join!(runtime.dispatch.step(), async {
                    prejoin_entered.notified().await;
                    let deleted = f.store.request(actor, meeting).await.unwrap();
                    assert_eq!(
                        deleted.status,
                        crate::application::meetings::deletion::DeletionStatus::Pending
                    );
                    release.notify_one();
                    prejoin_release.notify_one();
                });
                assert!(prejoin.unwrap());
            });
            assert!(scan.unwrap());
        })
        .await
        .unwrap();
        let mut alias = input(Some(configured.revision));
        alias.calendar_id = "fixture-primary-calendar".into();
        let current = runtime
            .calendar_authorizations
            .configure(actor, alias)
            .await
            .unwrap();
        assert!(current.revision > configured.revision);
        let scope: String =
            sqlx::query_scalar("SELECT calendar_id FROM meeting_calendar_rules WHERE id=$1")
                .bind(rule)
                .fetch_one(f.pool())
                .await
                .unwrap();
        assert_eq!(scope, "primary");
        let primary_path = match provider {
            CalendarProvider::GoogleCalendar => "/calendar/v3/calendars/primary?fields=id",
            CalendarProvider::MicrosoftOutlook => "/v1.0/me/calendar?$select=id",
        };
        assert_eq!(peer.calls()[3], ("GET".into(), primary_path.into()));
        assert!(runtime.calendar.step().await.unwrap());
        let stored: Vec<String> = sqlx::query_scalar(
            "SELECT event_id FROM meeting_calendar_occurrences WHERE rule_id=$1 AND eligible",
        )
        .bind(rule)
        .fetch_all(f.pool())
        .await
        .unwrap();
        assert_eq!(stored, vec!["sibling"]);
        let (sessions, suppressed): (i64, i64) = sqlx::query_as(
            "SELECT
            (SELECT count(*) FROM meeting_sessions WHERE company_id=$1),
            (SELECT count(*) FROM meeting_calendar_suppressions WHERE company_id=$1)",
        )
        .bind(f.company.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!((sessions, suppressed), (2, 1));
        assert_eq!(peer.calls().len(), 5);
        assert!(peer.calls().iter().all(|(method, _)| method == "GET"));
    }
}

#[tokio::test]
async fn meeting_calendar_sync_revoked_grant_discards_held_browse_and_primary_id() {
    for (provider, named) in [
        (CalendarProvider::GoogleCalendar, false),
        (CalendarProvider::GoogleCalendar, true),
        (CalendarProvider::MicrosoftOutlook, false),
        (CalendarProvider::MicrosoftOutlook, true),
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        let entry = wire_event(
            provider,
            "revoked-response-canary",
            Utc::now() + Duration::minutes(30),
            false,
        );
        let field = if provider == CalendarProvider::GoogleCalendar {
            "items"
        } else {
            "value"
        };
        let json = if named {
            json!({"id":"fixture-primary-calendar"})
        } else {
            json!({(field):[entry]})
        };
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let body = futures::stream::once({
            let entered = entered.clone();
            let release = release.clone();
            async move {
                entered.notify_one();
                release.notified().await;
                Ok::<_, std::io::Error>(bytes::Bytes::from(json.to_string()))
            }
        });
        let peer = Server::start([axum::http::Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(axum::body::Body::from_stream(body))
            .unwrap()])
        .await;
        let (gateway, account) = calendar_gateway(&f, &peer, provider, false).await;
        let services = compose_meeting_services(
            Arc::new(MeetingDrivers {
                managed: ManagedMeetingApiDriver::scripted(&peer.base, &peer.base),
                self_hosted: None,
            }),
            None,
            None,
            Arc::new(Policy(AtomicU8::new(0))),
        )
        .unwrap();
        let runtime = compose_meeting_runtime(
            f.store.as_ref().clone(),
            &services,
            gateway.clone(),
            Url::parse("https://openbot.example.test/").unwrap(),
            MeetingReadiness {
                managed_provider: true,
                remote_consumer: true,
                ..Default::default()
            },
            None,
        );
        let actor = MeetingActor {
            company: f.company,
            user: f.owner,
        };
        let id = Uuid::new_v4();
        let request = async {
            if named {
                let input = serde_json::from_value::<CalendarRuleInput>(json!({
                    "id":id,"provider":provider,"account_id":account.id.as_uuid(),
                    "account_authorization":account.authorization_revision.get(),"calendar_id":"fixture-primary-calendar",
                    "target":{"access_level":0},"mode":"selected_events_only","selections":[{"kind":"series","key":"series-a"}],
                    "consent_confirmed":true,
                })).unwrap();
                runtime
                    .calendar_authorizations
                    .configure(actor, input)
                    .await
                    .map(|_| ())
            } else {
                runtime
                    .calendar_browser
                    .browse_primary(actor, account.id.as_uuid())
                    .await
                    .map(|_| ())
            }
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
            tokio::join!(request, async {
                entered.notified().await;
                let (grant, revision):(Uuid,i64) = sqlx::query_as("SELECT id,revision FROM integration_use_grants WHERE account_id=$1 AND enabled")
                    .bind(account.id.as_uuid()).fetch_one(f.pool()).await.unwrap();
                gateway.revoke_use_grant(&VerifiedOwner::from_verified_client(owner_for_user(f.owner)),
                    UseGrantId::new(grant),GrantRevision::new(revision).unwrap()).await.unwrap();
                release.notify_one();
            })
        }).await.unwrap();
        assert!(result.is_err());
        assert_eq!(peer.calls().len(), 1);
        let facts:(i64,i64,i64) = sqlx::query_as("SELECT
            (SELECT count(*) FROM meeting_calendar_rules),(SELECT count(*) FROM meeting_calendar_occurrences),
            (SELECT count(*) FROM meeting_sessions)").fetch_one(f.pool()).await.unwrap();
        assert_eq!(facts, (0, 0, 0));
    }
}
