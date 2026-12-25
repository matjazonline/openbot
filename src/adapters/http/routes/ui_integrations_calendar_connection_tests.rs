use super::*;

use super::repair_tests::assert_create_counts;

#[tokio::test]
async fn vault_google_e2e_mcp_calendar_mcp_oauth_exact_grants_in_both_connection_orders() {
    for reverse in [false, true] {
        Box::pin(four_grants(reverse)).await;
    }
}

async fn four_grants(reverse: bool) {
    use crate::application::integrations::manifests::CALENDAR_MCP_ENDPOINT;
    const MAIL: &str = include_str!("../../../../samples/gmail-mcp-read.json");
    const DRAFT: &str = include_str!("../../../../samples/gmail-mcp-reply-draft.json");
    let calendar =
        Server::business(SecretString::from("calendar-initial"), vec![], json!({})).await;
    let mut journey = Box::pin(Journey::with_endpoint(
        APP,
        Some((CALENDAR_MCP_ENDPOINT, &calendar.url)),
    ))
    .await;
    let api = Box::pin(Api::new(&journey)).await;
    let products = [
        (
            APP,
            GMAIL_MCP_ENDPOINT,
            READ.to_owned(),
            MAIL,
            &["search_threads"][..],
        ),
        (
            DRAFT_APP,
            GMAIL_MCP_ENDPOINT,
            format!("{READ} https://www.googleapis.com/auth/gmail.drafts.create"),
            DRAFT,
            &["get_message", "create_draft"][..],
        ),
        (
            CALENDAR_APP,
            CALENDAR_MCP_ENDPOINT,
            CALENDAR_SCOPES.to_owned(),
            LIST,
            &["list_events"][..],
        ),
        (
            CALENDAR_BOOKING_APP,
            CALENDAR_MCP_ENDPOINT,
            "https://www.googleapis.com/auth/calendar.events".to_owned(),
            BOOKING,
            &["suggest_time", "create_event"][..],
        ),
    ];
    let mut refs = BTreeMap::new();
    for index in 0..products.len() {
        let index = if reverse {
            products.len() - index - 1
        } else {
            index
        };
        let (app, endpoint, scopes, sample, names) = &products[index];
        journey.app = AppId::parse(*app).unwrap();
        journey.endpoint = endpoint;
        let server = if *endpoint == CALENDAR_MCP_ENDPOINT {
            &calendar
        } else {
            &journey.server
        };
        let token = format!("fixture-isolated-{index}");
        identity(&journey, "owner@example.test");
        *journey.token.state.identity_bearer.lock().unwrap() =
            Some(SecretString::from(token.clone()));
        server.expect_bearer(SecretString::from(token.clone()));
        let scopes = format!("openid email {scopes}");
        *journey.token.state.reply.lock().unwrap() = Reply::Json(json!({
            "access_token":token,"refresh_token":format!("fixture-refresh-{index}"),
            "expires_in":3600,"token_type":"Bearer","scope":scopes,
        }));
        let offered = tools(&[sample]);
        server.replace_tools(offered.clone());
        let pending = journey.pending().await;
        assert!(!pending.enabled);
        let account = Box::pin(
            journey.connect_account_scoped(journey.start(Journey::acceptance()), Some(&scopes)),
        )
        .await;
        let catalogue = Box::pin(journey.discover_account(&pending, &account)).await;
        Box::pin(activate_review(
            &journey, &pending, &catalogue, &account, offered,
        ))
        .await;
        let connection = journey.current(pending.id).await;
        assert!(connection.enabled);
        assert_eq!(account.auth_config_id.as_str(), *app);
        assert_eq!(
            account.external_identity.unwrap().subject.as_str(),
            "calendar-subject"
        );
        let McpAuth::Integration(reference) = connection.auth else {
            panic!("reviewed vault grant");
        };
        let reviewed: Vec<(String, bool)> = sqlx::query_as(
            "SELECT name,approval_required FROM workflow_mcp_operations WHERE company_id=$1 AND connection_id=$2 ORDER BY name",
        ).bind(journey.fixture.company.id).bind(connection.id)
         .fetch_all(journey.env.persistence.pool()).await.unwrap();
        let mut expected = names
            .iter()
            .map(|name| {
                (
                    name.to_string(),
                    matches!(*name, "create_event" | "create_draft"),
                )
            })
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(reviewed, expected);
        refs.insert(*app, (connection.id, reference));
    }
    Box::pin(verify_booking_grant(
        &journey,
        &api,
        &calendar,
        refs[CALENDAR_BOOKING_APP].0,
    ))
    .await;
    let revoked = &refs[CALENDAR_BOOKING_APP].1;
    journey
        .env
        .integrations
        .revoke_use_grant(&journey.owner, revoked.grant, revoked.grant_revision)
        .await
        .unwrap();
    for (app, (_, reference)) in &refs {
        let (enabled, revision): (bool, i64) = sqlx::query_as(
            "SELECT enabled, revision FROM integration_use_grants WHERE id=$1 AND app_id=$2",
        )
        .bind(reference.grant.as_uuid())
        .bind(app)
        .fetch_one(journey.env.persistence.pool())
        .await
        .unwrap();
        assert_eq!(enabled, *app != CALENDAR_BOOKING_APP);
        assert_eq!(
            revision,
            reference.grant_revision.get() + i64::from(!enabled)
        );
    }
    Box::pin(verify_gmail_siblings(
        &journey,
        &api,
        refs[APP].0,
        refs[DRAFT_APP].0,
        MAIL,
        DRAFT,
    ))
    .await;
    let calendar_token = SecretString::from("fixture-isolated-2");
    calendar.expect_bearer(calendar_token.clone());
    *journey.token.state.identity_bearer.lock().unwrap() = Some(calendar_token);
    calendar.replace_tools(tools(&[LIST]));
    calendar.script_calendar([envelope(json!({"events":[]}))]);
    let binding = Box::pin(api.publish_slot(
        LIST,
        refs[CALENDAR_APP].0,
        &["list_events"],
        json!({}),
        "calendar",
    ))
    .await;
    let frozen = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    let wrong = format!("/workflow-bindings/{}", Uuid::new_v4());
    let command = json!({
        "association":{"kind":"company"},
        "version_id":frozen["version_id"],
        "resources":{"calendar":refs[APP].0},
    });
    let (status, response) = api.send("PUT", &wrong, command).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");
    assert_eq!(response.trim(), "Workflow resource");
    assert_eq!(calendar.calendar_calls().len(), 3);
    let run = Box::pin(start(
        &api,
        &binding,
        json!({"kind":"direct"}),
        document(LIST)["sample"]["input"].clone(),
    ))
    .await;
    Box::pin(drive_fixture(&journey, run)).await;
    assert!(output(&journey, run).await.1["structuredContent"]["events"].is_array());
    assert_eq!(calendar.calendar_calls().len(), 4);
    assert_eq!(calendar.calendar_events().len(), 1);
}

async fn verify_booking_grant(journey: &Journey, api: &Api, calendar: &Server, connection: Uuid) {
    let token = SecretString::from("fixture-isolated-3");
    calendar.expect_bearer(token.clone());
    *journey.token.state.identity_bearer.lock().unwrap() = Some(token);
    calendar.replace_tools(tools(&[BOOKING]));
    let receipt = document(BOOKING)["sample"]["scripts"][1]["responses"][0]["output"].clone();
    calendar.script_calendar([free(), free(), receipt.into()]);
    let (run, path, view) = Box::pin(park(journey, api, connection)).await;
    approve(api, &path, &view).await;
    Box::pin(drive_fixture(journey, run)).await;
    assert_eq!(
        output(journey, run).await.1["_meta"]["openbot/calendarEvent"]["id"],
        "event-1"
    );
    assert_eq!(calendar.calendar_calls().len(), 3);
    assert_eq!(calendar.calendar_events().len(), 1);
}

async fn verify_gmail_siblings(
    journey: &Journey,
    api: &Api,
    read_connection: Uuid,
    draft_connection: Uuid,
    mail_sample: &str,
    draft_sample: &str,
) {
    journey.server.install_gmail_mailbox();
    let mut draft_read = document(draft_sample);
    let read = draft_read["source"]["steps"]["read"].clone();
    draft_read["source"]["steps"] = json!({"read":read});
    draft_read["source"]["parameter_schema"] = json!({"type":"object","properties":{}});
    draft_read["source"]["steps"]["read"]["routes"]["success"] = json!("$end");
    draft_read["reviewed_tools"]
        .as_object_mut()
        .unwrap()
        .remove("create_draft");
    let draft_read = draft_read.to_string();
    for (sample, connection, tool, bearer, calls) in [
        (
            mail_sample,
            read_connection,
            "search_threads",
            "fixture-isolated-0",
            1,
        ),
        (
            draft_read.as_str(),
            draft_connection,
            "get_message",
            "fixture-isolated-1",
            2,
        ),
    ] {
        journey.server.expect_bearer(SecretString::from(bearer));
        journey.server.replace_tools(tools(&[sample]));
        let binding =
            Box::pin(api.publish_slot(sample, connection, &[tool], json!({}), "mail")).await;
        let selection = if tool == "search_threads" {
            "search"
        } else {
            "direct"
        };
        let run = Box::pin(start(
            api,
            &binding,
            json!({"kind":selection}),
            document(sample)["sample"]["input"].clone(),
        ))
        .await;
        Box::pin(drive_fixture(journey, run)).await;
        assert!(output(journey, run).await.1["structuredContent"].is_object());
        assert_eq!(journey.server.gmail_calls().len(), calls);
        assert!(journey.server.gmail_drafts().is_empty());
    }
}

pub(in crate::adapters::http::routes::ui_integrations::tests::google_tests) async fn runtime_pool(
    owner: &sqlx::PgPool,
) -> sqlx::PgPool {
    sqlx::raw_sql(
        "GRANT USAGE ON SCHEMA public TO openbot_calendar_runtime;
         GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO openbot_calendar_runtime;
         GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO openbot_calendar_runtime;
         GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA public TO openbot_calendar_runtime;",
    ).execute(owner).await.unwrap();
    let options = owner
        .connect_options()
        .as_ref()
        .clone()
        .username("openbot_calendar_runtime");
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires the isolated Calendar cluster with a separately provisioned runtime role"]
async fn calendar_mcp_booking_non_superuser_tenant_rollback() {
    let journey = Box::pin(Journey::with_role(
        CALENDAR_BOOKING_APP,
        None,
        None,
        FixtureRole::Runtime,
    ))
    .await;
    let pool = journey.env.persistence.pool();
    let roles: (String, bool, bool, bool, bool, bool, bool) = sqlx::query_as(
        "SELECT current_user::text, rolsuper, rolbypassrls, rolcreatedb, rolcreaterole,
             has_schema_privilege(current_user,'public','CREATE'),
             pg_has_role(current_user, (SELECT datdba FROM pg_database WHERE datname=current_database()),'MEMBER')
         FROM pg_roles WHERE rolname=current_user",
    ).fetch_one(pool).await.unwrap();
    assert_eq!(
        roles,
        (
            "openbot_calendar_runtime".into(),
            false,
            false,
            false,
            false,
            false,
            false
        )
    );
    let connection = Box::pin(connect(&journey, tools(&[BOOKING]))).await;
    let api = Box::pin(Api::new(&journey)).await;
    journey
        .server
        .script_calendar([free(), envelope(json!({"timeSlots":[]}))]);
    let (run, path, view) = Box::pin(park(&journey, &api, connection)).await;
    approve(&api, &path, &view).await;
    Box::pin(drive_fixture(&journey, run)).await;
    let company = journey.fixture.company.id;
    let foreign = journey.fixture.foreign.id;
    let outsider = api
        .as_user(&journey, &journey.fixture.stranger)
        .await
        .with_company(foreign);
    api.request(
        "GET",
        &format!("/workflow-runs/{run}"),
        json!(null),
        StatusCode::OK,
    )
    .await;
    outsider
        .request(
            "GET",
            &format!("/workflow-runs/{run}"),
            json!(null),
            StatusCode::NOT_FOUND,
        )
        .await;
    let (step, _) = output(&journey, run).await;
    let (status, _) = response_text(
        outsider
            .ui_get(&format!(
                "/ui/workflow-runs/{run}/steps/{step}?company_id={foreign}"
            ))
            .await,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let mut tx = pool.begin().await.unwrap();
    let McpAuth::Integration(reference) = journey.current(connection).await.auth else {
        panic!("Calendar grant reference");
    };
    for (tenant, expected) in [
        (company, (1_i64, 1_i64, 1_i64, 1_i64)),
        (foreign, (0, 0, 0, 0)),
    ] {
        let facts: (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT count(*) FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3 AND committed_route='success'),
                (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1 AND run_id=$2 AND execution_id=$3),
                (SELECT count(*) FROM workflow_run_events WHERE company_id=$1 AND run_id=$2 AND event_kind='calendar_guard_time_unavailable'),
                (SELECT count(*) FROM integration_use_grants WHERE id=$4 AND host_binding=$5 AND enabled)",
        ).bind(tenant).bind(run).bind(step).bind(reference.grant.as_uuid())
            .bind(format!("mcp/{tenant}/{connection}")).fetch_one(&mut *tx).await.unwrap();
        assert_eq!(facts, expected);
    }
    tx.rollback().await.unwrap();
    assert_create_counts(&journey, 0);
}

#[tokio::test]
async fn calendar_mcp_booking_g06_identity_with_renewed_session() {
    for late_drift in [false, true] {
        Box::pin(renewed_session(late_drift)).await;
    }
}

async fn renewed_session(late_drift: bool) {
    use std::sync::atomic::Ordering::SeqCst;
    let journey = Box::pin(Journey::for_app(CALENDAR_BOOKING_APP)).await;
    let connection = Box::pin(connect(&journey, tools(&[BOOKING]))).await;
    let api = Box::pin(Api::new(&journey)).await;
    journey.server.script_calendar([free()]);
    let (run, path, view) = Box::pin(park(&journey, &api, connection)).await;
    let before = journey.token.state.identities.load(SeqCst);
    assert_eq!(journey.server.calendar_calls().len(), 1);
    assert_eq!(journey.token.calls(), 1);

    let account = Box::pin(expire_parked_booking_token(&journey, connection)).await;
    let renewed = SecretString::from("fixture-renewed-calendar-bearer");
    journey.server.expect_bearer(renewed.clone());
    *journey.token.state.identity_bearer.lock().unwrap() = Some(renewed);
    *journey.token.state.reply.lock().unwrap() = Reply::Json(json!({
        "access_token":"fixture-renewed-calendar-bearer",
        "expires_in":3600,"token_type":"Bearer",
        "scope":"openid email https://www.googleapis.com/auth/calendar.events"
    }));
    let gate = Stage::new();
    let mut guard = free();
    guard.hold = Some(gate.clone());
    let receipt = document(BOOKING)["sample"]["scripts"][1]["responses"][0]["output"].clone();
    journey.server.script_calendar([guard, receipt.into()]);
    approve(&api, &path, &view).await;
    let observe = async {
        gate.observed().await;
        let token = &journey.token.state;
        let versions: (i64, i64) = sqlx::query_as(
            "SELECT credential_generation,authorization_revision FROM integration_accounts WHERE id=$1",
        ).bind(account.id.as_uuid()).fetch_one(journey.env.persistence.pool()).await.unwrap();
        assert_eq!(versions, (2, account.authorization_revision.get()));
        assert_eq!(journey.token.calls(), 2);
        assert_eq!(
            token.observation.lock().unwrap().as_ref().unwrap().grant,
            "refresh_token"
        );
        assert_eq!(token.identities.load(SeqCst), before + 2);
        if late_drift {
            token.defer_identity_profile.store(true, SeqCst);
            token.hold_identity.store(true, SeqCst);
        }
        gate.release();
        if late_drift {
            repair_tests::wait_for_identity(&journey, before + 3).await;
            *token.identity_profile.lock().unwrap() = json!({"sub":"calendar-subject","email":"new-primary@example.test","email_verified":true});
            token.hold_identity.store(false, SeqCst);
            token.identity_gate.add_permits(1);
        }
    };
    tokio::join!(Box::pin(drive_fixture(&journey, run)), observe);
    assert_eq!(journey.token.state.identities.load(SeqCst), before + 3);
    let calls = journey.server.calendar_calls();
    assert_eq!(calls[0], calls[1]);
    assert_eq!(calls.len(), if late_drift { 2 } else { 3 });
    assert_create_counts(&journey, usize::from(!late_drift));
    if late_drift {
        let step = repair_tests::calendar_execution(&journey, run, "book").await;
        let html = repair_tests::step_html(&journey, &api, run, step).await;
        assert!(html.contains("The final availability lookup failed."));
    } else {
        assert_eq!(
            output(&journey, run).await.1["_meta"]["openbot/calendarEvent"]["id"],
            "event-1"
        );
    }
}

/// Seed expiry only in the disposable fixture, retaining the account's context and revision.
async fn expire_parked_booking_token(journey: &Journey, connection: Uuid) -> ConnectedAccount {
    use crate::adapters::persistence::credentials::CredentialContext;
    use secrecy::ExposeSecret;
    let McpAuth::Integration(reference) = journey.current(connection).await.auth else {
        panic!("Calendar grant");
    };
    let account = journey
        .env
        .integrations
        .get_account(&journey.owner, reference.account)
        .await
        .unwrap();
    let pool = journey.env.persistence.pool();
    let stored: String = sqlx::query_scalar(
        "SELECT envelope FROM integration_accounts WHERE id=$1 AND credential_generation=1",
    )
    .bind(account.id.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    let cipher = journey.env.persistence.credential_cipher().unwrap();
    let context = CredentialContext::integration_account(&account);
    let raw = cipher.open_envelope(&context, &stored).unwrap();
    let mut credential: Value = serde_json::from_str(raw.expose_secret()).unwrap();
    credential["expires_at"] = json!(chrono::Utc::now() - chrono::TimeDelta::seconds(1));
    let replacement = cipher
        .seal_envelope(&context, &SecretString::from(credential.to_string()))
        .unwrap();
    let updated = sqlx::query(
        "UPDATE integration_accounts SET envelope=$2 WHERE id=$1 AND credential_generation=1",
    )
    .bind(account.id.as_uuid())
    .bind(replacement)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(updated.rows_affected(), 1);
    account
}

pub(super) async fn assert_event_choices(
    journey: &Journey,
    api: &Api,
    original: Uuid,
    matching: &str,
    run: Uuid,
    step: Uuid,
) {
    let offered = tools(&[&get_sample()]);
    let response = install_google_mcp(
        journey
            .env
            .workspace(&journey.fixture, journey.fixture.owner.id),
        Form(InstallGoogleMcpForm {
            company_id: journey.fixture.company.id,
            unit_id: journey
                .env
                .persistence
                .test_root_unit(journey.fixture.company.id)
                .await,
            entry_id: CALENDAR_APP.into(),
            slug: "alternate-calendar-selection".into(),
        }),
    )
    .await
    .unwrap();
    let location = response.headers()[header::LOCATION].to_str().unwrap();
    let id = Uuid::parse_str(location.rsplit('/').next().unwrap()).unwrap();
    let pending = journey.current(id).await;
    let McpAuth::Integration(reference) = journey.current(original).await.auth else {
        panic!("Calendar grant");
    };
    let account = journey
        .env
        .integrations
        .get_account(&journey.owner, reference.account)
        .await
        .unwrap();
    journey.server.replace_tools(offered.clone());
    let catalogue = Box::pin(journey.discover_account(&pending, &account)).await;
    Box::pin(activate_review(
        journey, &pending, &catalogue, &account, offered,
    ))
    .await;
    let different =
        Box::pin(api.publish_slot(&get_sample(), id, &["get_event"], json!({}), "calendar")).await;
    Box::pin(gmail_reply_tests::insert_earlier_bindings(
        journey,
        &different,
        1..=20,
        true,
    ))
    .await;
    journey
        .server
        .replace_tools(tools(&[LIST, AVAILABILITY, &get_sample()]));
    let html = repair_tests::step_html(journey, api, run, step).await;
    let matching_id = matching.rsplit('/').next().unwrap();
    assert!(
        html.contains(&format!("binding_id={matching_id}")),
        "matching authorization missing after twenty unrelated bindings"
    );
    let wrong = different.rsplit('/').next().unwrap();
    assert!(!html.contains(&format!("binding_id={wrong}")));
    assert!(!html.contains("binding_id=00000000-0000-0000-0000-000000000001"));
    let company = journey.fixture.company.id;
    let response = api.ui_get(&format!("/ui/workflow-runs/gmail-selection?company_id={company}&binding_id={wrong}&run_id={run}&execution_id={step}")).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    Box::pin(gmail_reply_tests::insert_earlier_bindings(
        journey,
        matching,
        21..=40,
        true,
    ))
    .await;
    let first = repair_tests::step_html(journey, api, run, step).await;
    assert!(
        !first.contains(&format!("binding_id={matching_id}")),
        "bounded first page should contain only the twenty earlier compatible bindings"
    );
    let last = Uuid::from_u128(40);
    assert!(
        first.contains(&format!("calendar_after={last}")),
        "missing Calendar continuation"
    );
    let path =
        format!("/ui/workflow-runs/{run}/steps/{step}?company_id={company}&calendar_after={last}");
    let (status, page) = response_text(api.ui_get(&path).await).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains(&format!("binding_id={matching_id}")),
        "matching Calendar binding missing from the second page"
    );
    assert!(!page.contains("More Calendar workflows"));
}
