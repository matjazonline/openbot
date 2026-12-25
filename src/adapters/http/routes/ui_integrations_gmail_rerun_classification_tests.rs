use super::*;

#[tokio::test]
async fn workflow_rerun_classification_saved_form_after_rebind() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    Box::pin(confirmed_read_replay(&journey)).await;
    for head in [GoogleHead::Thread, GoogleHead::Draft] {
        let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
        Box::pin(plain_form_replay(&journey, head)).await;
    }
}

#[tokio::test]
#[ignore = "requires an isolated PostgreSQL cluster with separately granted runtime access"]
async fn workflow_rerun_classification_runtime_role() {
    let journey = Box::pin(Journey::with_role(
        DRAFT_APP,
        None,
        None,
        FixtureRole::Runtime,
    ))
    .await;
    let grants: (String, bool, bool) = sqlx::query_as(
        "SELECT current_user::text,
                NOT (rolsuper OR rolcreatedb OR rolcreaterole OR rolbypassrls
                  OR has_schema_privilege(current_user,'public','CREATE')
                  OR has_database_privilege(current_user,current_database(),'CREATE')
                  OR pg_has_role(current_user,(SELECT datdba FROM pg_database
                      WHERE datname=current_database()),'MEMBER')),
                has_column_privilege(current_user,'workflow_versions','google_tools','SELECT')
                  AND has_column_privilege(current_user,'workflow_versions','google_tools','INSERT')
         FROM pg_roles WHERE rolname=current_user",
    )
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(grants, ("openbot_calendar_runtime".into(), true, true));
    Box::pin(confirmed_read_replay(&journey)).await;
}

fn rerun_url(api: &Api, original: Uuid) -> String {
    format!(
        "/ui/workflow-runs/{original}/rerun?company_id={}",
        api.company
    )
}

fn redirect_selection(response: &Response) -> String {
    assert_eq!(response.status(), StatusCode::OK);
    response.headers()["HX-Redirect"]
        .to_str()
        .unwrap()
        .to_owned()
}

fn run_location(response: &Response) -> Uuid {
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .split_once("run_id=")
        .unwrap()
        .1
        .parse()
        .unwrap()
}

async fn start_thread(journey: &Journey, api: &Api, binding: &str) -> Uuid {
    let read = api
        .command(binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
        .await;
    let original = api.start(binding, read, StatusCode::CREATED).await;
    Box::pin(drive_fixture(journey, original)).await;
    execution(journey, original).await;
    original
}

async fn confirmed_read_replay(journey: &Journey) {
    let connection = Box::pin(connect(journey)).await;
    Box::pin(agent(journey)).await;
    let api = Api::new(journey).await;
    let binding = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let original = Box::pin(start_thread(journey, &api, &binding)).await;
    let response = form(
        &api,
        &rerun_url(&api, original),
        &[("command_key", "open-confirmation")],
    )
    .await;
    let selection_url = redirect_selection(&response);
    let (status, html) = response_text(get(&api, &selection_url).await).await;
    assert_eq!(status, StatusCode::OK);
    let command = rendered_command(&html);
    let fields = [
        ("command", command.as_str()),
        ("accept", "on"),
        ("thread_id", "T"),
    ];
    let before = selection_counts(journey).await;
    let run = run_location(&form(&api, &selection_url, &fields).await);
    let counts = selection_counts(journey).await;
    assert_eq!(counts, (before.0 + 1, before.1 + 1, before.2));
    Box::pin(rebind_read_to_draft(journey, &api, connection, &binding)).await;

    let replay = form(&api, &selection_url, &fields).await;
    assert_eq!(run_location(&replay), run);
    let mut payload: serde_json::Value = serde_json::from_str(&command).unwrap();
    let object = payload.as_object_mut().unwrap();
    object.remove("calendar_tool");
    object.remove("calendar_reply");
    payload["input"] = json!({"thread_id":"T"});
    assert_saved_json(&api, &binding, payload.clone(), run).await;
    Box::pin(refuse_changed_read_replays(
        journey, &api, &binding, &payload,
    ))
    .await;
    let changed = form(
        &api,
        &selection_url,
        &[
            ("command", &command),
            ("accept", "on"),
            ("thread_id", "another"),
        ],
    )
    .await;
    assert_eq!(changed.status(), StatusCode::CONFLICT);
    let mut new_key = payload.clone();
    new_key["command_key"] = json!("unsubmitted-read-command");
    let refused = api
        .request(
            "POST",
            &format!("{binding}/runs"),
            new_key,
            StatusCode::CONFLICT,
        )
        .await;
    assert!(
        refused
            .to_string()
            .contains("The workflow binding kept changing")
    );

    let mut fresh_form: serde_json::Value = serde_json::from_str(&command).unwrap();
    fresh_form["command_key"] = json!("unsubmitted-read-form");
    let (status, html) = response_text(
        form(
            &api,
            &selection_url,
            &[
                ("command", &fresh_form.to_string()),
                ("accept", "on"),
                ("thread_id", "T"),
            ],
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(html.contains("require a fresh selection"));
    deactivate(&api, &binding).await;
    assert_eq!(
        run_location(&form(&api, &selection_url, &fields).await),
        run
    );
    assert_saved_json(&api, &binding, payload, run).await;
    let McpAuth::Integration(grant) = journey.current(connection).await.auth else {
        panic!("missing workflow use grant");
    };
    journey
        .env
        .integrations
        .revoke_use_grant(&journey.owner, grant.grant, grant.grant_revision)
        .await
        .unwrap();
    let denied = form(&api, &selection_url, &fields).await;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    assert_eq!(selection_counts(journey).await, counts);
    assert_eq!(journey.server.gmail_calls().len(), 1);
    assert!(journey.server.gmail_drafts().is_empty());
    println!("confirmed read replay after draft rebind and deactivation");
}

async fn refuse_changed_read_replays(
    journey: &Journey,
    api: &Api,
    binding: &str,
    saved: &serde_json::Value,
) {
    use crate::application::ports::channel::ChannelWrite;
    let route = format!("{binding}/runs");
    let mut payload = saved.clone();
    payload["selection"]["binding_digest"] = json!("0".repeat(64));
    let refused = api
        .request("POST", &route, payload, StatusCode::CONFLICT)
        .await;
    assert!(
        refused
            .to_string()
            .contains("This idempotency key already started a different workflow run")
    );
    let channel = crate::adapters::persistence::test_support::create_channel(
        &journey.env.persistence,
        api.company,
        ChannelWrite {
            name: "Replay association control".into(),
            slug: "replay-association-control".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut payload = saved.clone();
    payload["association"] = json!({"kind":"channel","channel_id":channel.id});
    let refused = api
        .request("POST", &route, payload, StatusCode::CONFLICT)
        .await;
    assert!(
        refused
            .to_string()
            .contains("This idempotency key already started a different workflow run")
    );
    let other = admin(
        journey,
        "authorized-rerun-actor",
        crate::entities::access_level::AccessLevel::L9,
    )
    .await;
    let other = api.as_user(journey, &other).await;
    let refused = other
        .request("POST", &route, saved.clone(), StatusCode::CONFLICT)
        .await;
    assert!(
        refused
            .to_string()
            .contains("This idempotency key already started a different workflow run")
    );

    let mut malformed = saved.clone();
    malformed["input"]["thread_id"] = json!(false);
    let response = api
        .request("POST", &route, malformed, StatusCode::BAD_REQUEST)
        .await;
    assert!(response.to_string().contains("workflow input"));
}

async fn deactivate(api: &Api, binding: &str) {
    let head = api
        .request("GET", binding, json!(null), StatusCode::OK)
        .await;
    api.request(
        "POST",
        &format!("{binding}/deactivate"),
        json!({"expected_state_revision":head["state_revision"]}),
        StatusCode::OK,
    )
    .await;
}

async fn assert_saved_json(api: &Api, binding: &str, body: serde_json::Value, saved: Uuid) {
    let result = api
        .request("POST", &format!("{binding}/runs"), body, StatusCode::OK)
        .await;
    assert_eq!(result["run_id"], json!(saved));
    assert_eq!(result["replayed"], true);
}

#[derive(Clone, Copy, Debug)]
enum GoogleHead {
    Thread,
    Draft,
}

async fn plain_form_replay(journey: &Journey, head: GoogleHead) {
    let connection = Box::pin(connect(journey)).await;
    Box::pin(agent(journey)).await;
    let api = Api::new(journey).await;
    let fixture = json!({"source":plain_source(Uuid::nil())}).to_string();
    let binding = Box::pin(api.publish_resources(&fixture, vec![], json!({}), json!({}))).await;
    let mut payload =
        json!({"input":{},"association":{"kind":"company"},"command_key":"plain-original"});
    let original = api
        .start(&binding, payload.clone(), StatusCode::CREATED)
        .await;
    Box::pin(drive_fixture(journey, original)).await;
    let url = rerun_url(&api, original);
    let html = workflows::run_page_for_tests(
        &journey.env.persistence,
        journey.fixture.owner.id,
        api.company,
        original,
        None,
    )
    .await
    .unwrap();
    let key = html
        .split_once(&format!("hx-post=\"{url}\""))
        .unwrap()
        .1
        .split_once("name=\"command_key\" value=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    let response = form(&api, &url, &[("command_key", key)]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let saved: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id=$1 AND rerun_of_run_id=$2",
    )
    .bind(api.company)
    .bind(original)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    let counts = selection_counts(journey).await;
    match head {
        GoogleHead::Thread => Box::pin(rebind_thread(&api, connection, &binding)).await,
        GoogleHead::Draft => {
            Box::pin(rebind_read_to_draft(journey, &api, connection, &binding)).await
        }
    }
    let response = form(&api, &url, &[("command_key", key)]).await;
    assert!(!response.headers().contains_key("HX-Redirect"));
    let (status, pane) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(pane.contains("Already started run"));
    assert!(pane.contains(&saved.to_string()));
    payload["rerun_of"] = json!(original);
    payload["command_key"] = json!(key);
    assert_saved_json(&api, &binding, payload, saved).await;
    let fresh = form(&api, &url, &[("command_key", "unused-plain-form")]).await;
    match head {
        GoogleHead::Thread => {
            let selection = redirect_selection(&fresh);
            assert!(selection.contains(&format!("rerun_of={original}")));
            let (status, page) = response_text(get(&api, &selection).await).await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains("name=\"accept\""));
        }
        GoogleHead::Draft => {
            assert!(!fresh.headers().contains_key("HX-Redirect"));
            let (status, pane) = response_text(fresh).await;
            assert_eq!(status, StatusCode::OK);
            assert!(pane.contains("require a fresh selection"));
        }
    }
    assert_eq!(selection_counts(journey).await, counts);
    assert!(journey.server.gmail_calls().is_empty());
    println!("plain rerun replay and unused-key control after {head:?} rebind");
    match head {
        GoogleHead::Thread => {
            let mut fresh = api
                .command(&binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
                .await;
            fresh["rerun_of"] = json!(original);
            let id = api.start(&binding, fresh, StatusCode::CREATED).await;
            Box::pin(drive_fixture(journey, id)).await;
            execution(journey, id).await;
            assert_eq!(journey.server.gmail_calls().len(), 1);
        }
        GoogleHead::Draft => {
            let mut valid = Box::pin(direct_command(&api, &binding)).await;
            api.start(&binding, valid.clone(), StatusCode::CREATED)
                .await;
            let with_control = selection_counts(journey).await;
            valid["command_key"] = json!("fresh-plain-to-draft");
            valid["rerun_of"] = json!(original);
            let refused = api
                .request(
                    "POST",
                    &format!("{binding}/runs"),
                    valid,
                    StatusCode::CONFLICT,
                )
                .await;
            assert!(refused.to_string().contains("require a fresh selection"));
            assert_eq!(selection_counts(journey).await, with_control);
            assert!(journey.server.gmail_calls().is_empty());
        }
    }
}

#[tokio::test]
async fn workflow_rerun_classification_read_plain_contract() {
    use crate::application::workflow::{
        publication::count_bundle_restores,
        reads::{RunRerun, WorkflowReads},
    };
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let original = Box::pin(start_thread(&journey, &api, &binding)).await;
    let company = CompanyId::new(api.company);
    let persistence = &journey.env.persistence;
    let detail = || persistence.run_detail(company, RunId::new(original));
    let (unchanged, restores) = count_bundle_restores(detail()).await;
    let original_mode = unchanged.unwrap().unwrap().rerun;
    assert!(matches!(original_mode, RunRerun::GoogleRead(_)));
    assert_eq!(restores, 0, "unchanged read head");
    let read = api
        .command(&binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
        .await;
    Box::pin(rebind_plain(&api, &binding)).await;
    let (changed, restores) = count_bundle_restores(detail()).await;
    assert_eq!(changed.unwrap().unwrap().rerun, original_mode);
    assert_eq!(restores, 0, "changed read head");
    let url = rerun_url(&api, original);
    let form = form(&api, &url, &[("command_key", "read-plain-form")]).await;
    let (status, changed_page) = response_text(get(&api, &redirect_selection(&form)).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(changed_page.contains("The Google binding changed"));
    assert!(!changed_page.contains("name=\"command\""));
    let head = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    let before = selection_counts(&journey).await;
    let refused = api.request("POST", &format!("{binding}/runs"), json!({
        "command_key":"plain-with-google-selection","rerun_of":original,"input":{},
        "association":{"kind":"company"},"expected_binding_revision":head["configuration_revision"],
        "selection":read["selection"]
    }), StatusCode::CONFLICT).await;
    assert!(refused.to_string().contains("selection changed"));
    assert_eq!(selection_counts(&journey).await, before);

    let mut payload =
        json!({"input":{},"association":{"kind":"company"},"command_key":"plain-control"});
    let (_, control_restores) =
        count_bundle_restores(api.start(&binding, payload.clone(), StatusCode::CREATED)).await;
    assert!(control_restores > 0);
    payload["command_key"] = json!("plain-rerun");
    payload["rerun_of"] = json!(original);
    let (run, fresh_restores) =
        count_bundle_restores(api.start(&binding, payload.clone(), StatusCode::CREATED)).await;
    assert_eq!(fresh_restores, control_restores);
    let (_, replay_restores) =
        count_bundle_restores(assert_saved_json(&api, &binding, payload, run)).await;
    assert!(replay_restores > 0);
    println!(
        "read detail restores unchanged=0 changed=0, plain start={control_restores}, fresh rerun={fresh_restores}, saved replay={replay_restores}"
    );
    Box::pin(drive_fixture(&journey, run)).await;
    execution(&journey, run).await;
    assert_eq!(journey.server.gmail_calls().len(), 1);
}

#[tokio::test]
async fn workflow_rerun_classification_head_identity() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let original = Box::pin(start_thread(&journey, &api, &binding)).await;
    let target = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let row = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    let other = api
        .request("GET", &target, json!(null), StatusCode::OK)
        .await;
    let url = rerun_url(&api, original);
    let selection = redirect_selection(&form(&api, &url, &[("command_key", "show-read")]).await);
    api.request(
        "PUT",
        &binding,
        json!({
            "expected_state_revision":row["state_revision"],"version_id":other["version_id"],
            "association":{"kind":"company"},"params":{},"resources":{"mail":connection}
        }),
        StatusCode::OK,
    )
    .await;
    let command = api
        .command(&binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
        .await;
    api.start(&binding, command, StatusCode::CREATED).await;
    let mut fresh = api
        .command(&binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
        .await;
    fresh["rerun_of"] = json!(original);
    let before = selection_counts(&journey).await;
    let refused = api
        .request(
            "POST",
            &format!("{binding}/runs"),
            fresh.clone(),
            StatusCode::BAD_REQUEST,
        )
        .await;
    assert!(
        refused
            .to_string()
            .contains("A rerun must run the original's workflow")
    );
    let response = form(&api, &url, &[("command_key", "changed-workflow")]).await;
    assert!(!response.headers().contains_key("HX-Redirect"));
    let (status, pane) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(pane.contains("This binding is no longer available for this rerun"));
    assert!(!pane.contains(&format!("hx-post=\"{url}\"")));
    assert_eq!(get(&api, &selection).await.status(), StatusCode::CONFLICT);
    assert_eq!(selection_counts(&journey).await, before);

    let head = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    api.request(
        "PUT",
        &binding,
        json!({
            "expected_state_revision":head["state_revision"],"version_id":row["version_id"],
            "association":{"kind":"company"},"params":{},"resources":{"mail":connection}
        }),
        StatusCode::OK,
    )
    .await;
    deactivate(&api, &binding).await;
    let response = form(&api, &url, &[("command_key", "inactive")]).await;
    assert!(!response.headers().contains_key("HX-Redirect"));
    let (status, pane) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(pane.contains("This binding is no longer available for this rerun"));
    assert!(!pane.contains(&format!("hx-post=\"{url}\"")));
    assert_eq!(get(&api, &selection).await.status(), StatusCode::NOT_FOUND);
    api.request(
        "POST",
        &format!("{binding}/runs"),
        fresh.clone(),
        StatusCode::NOT_FOUND,
    )
    .await;
    let missing = Uuid::new_v4();
    let missing_url = selection.replace(binding.rsplit('/').next().unwrap(), &missing.to_string());
    assert_eq!(
        get(&api, &missing_url).await.status(),
        StatusCode::NOT_FOUND
    );
    api.request(
        "POST",
        &format!("/workflow-bindings/{missing}/runs"),
        fresh,
        StatusCode::NOT_FOUND,
    )
    .await;
    assert_eq!(selection_counts(&journey).await, before);
    assert_eq!(journey.server.gmail_calls().len(), 1);
}

fn child_source(binding: &serde_json::Value) -> serde_json::Value {
    let mut source = plain_source(Uuid::nil());
    source["steps"]["finish"] = json!({
        "type":"workflow.call","child_workflow_id":binding["workflow_id"],
        "child_version_id":binding["version_id"],
        "with":{"input":{"ref":"/input"}},"routes":{"success":"$end"}
    });
    source
}

#[tokio::test]
async fn workflow_rerun_classification_plain_child_and_google_child_refusal() {
    use crate::application::workflow::{
        publication::count_bundle_restores,
        reads::{RunRerun, WorkflowReads},
    };
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let api = Api::new(&journey).await;
    let fixture = json!({"source":plain_source(Uuid::nil())}).to_string();
    let leaf = Box::pin(api.publish_resources(&fixture, vec![], json!({}), json!({}))).await;
    let row = api.request("GET", &leaf, json!(null), StatusCode::OK).await;
    let parent = json!({"source":child_source(&row)}).to_string();
    let parent = Box::pin(api.publish_resources(&parent, vec![], json!({}), json!({}))).await;
    let run = api
        .start(
            &parent,
            json!({"input":{},"association":{"kind":"company"},
        "command_key":"plain-child-root"}),
            StatusCode::CREATED,
        )
        .await;
    let detail = || {
        journey
            .env
            .persistence
            .run_detail(CompanyId::new(api.company), RunId::new(run))
    };
    let (unchanged, restores) = count_bundle_restores(detail()).await;
    assert_eq!(unchanged.unwrap().unwrap().rerun, RunRerun::Standard);
    assert_eq!(restores, 0, "plain child closure, unchanged head");
    Box::pin(rebind_plain(&api, &parent)).await;
    let (changed, restores) = count_bundle_restores(detail()).await;
    assert_eq!(changed.unwrap().unwrap().rerun, RunRerun::Standard);
    assert_eq!(restores, 0, "plain child closure, changed head");

    let google = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let row = api
        .request("GET", &google, json!(null), StatusCode::OK)
        .await;
    let id = Uuid::new_v4();
    let mut source = child_source(&row);
    source["workflow_id"] = json!(id);
    let definition = format!("/workflow-definitions/{id}");
    let draft = api
        .request(
            "PUT",
            &definition,
            json!({
                "title":"Google child must be refused","source":source.to_string()
            }),
            StatusCode::OK,
        )
        .await;
    let (status, error) = api
        .send(
            "POST",
            &format!("{definition}/publish"),
            json!({
                "expected_revision":draft["revision"],"command_key":"forbidden-google-child"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error.contains("publication.google_mcp_child"));
    println!("plain child closure detail restores unchanged=0 changed=0, Google child refused");
}

#[tokio::test]
async fn workflow_rerun_classification_same_key_and_replacement_race() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    Box::pin(agent(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let original = Box::pin(start_thread(&journey, &api, &binding)).await;
    Box::pin(rebind_thread(&api, connection, &binding)).await;
    let url = rerun_url(&api, original);
    let response = form(&api, &url, &[("command_key", "open-read-rerun")]).await;
    let selection = redirect_selection(&response);
    let (status, page) = response_text(get(&api, &selection).await).await;
    assert_eq!(status, StatusCode::OK);
    let stale_form = rendered_command(&page);

    let mut body = api
        .command(&binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
        .await;
    body["rerun_of"] = json!(original);
    let route = format!("{binding}/runs");
    let before = selection_counts(&journey).await;
    let (one, two) = tokio::join!(
        Box::pin(api.send("POST", &route, body.clone())),
        Box::pin(api.send("POST", &route, body.clone())),
    );
    let (created, replay) = if one.0 == StatusCode::CREATED {
        (one, two)
    } else {
        (two, one)
    };
    assert_eq!((created.0, replay.0), (StatusCode::CREATED, StatusCode::OK));
    let created: serde_json::Value = serde_json::from_str(&created.1).unwrap();
    let replay: serde_json::Value = serde_json::from_str(&replay.1).unwrap();
    assert_eq!(created["run_id"], replay["run_id"]);
    assert_eq!(replay["replayed"], true);
    let stable = selection_counts(&journey).await;
    assert_eq!(stable, (before.0 + 1, before.1 + 1, before.2));
    Box::pin(race_draft_rebind(
        &journey, &api, connection, &binding, &body,
    ))
    .await;

    let response = form(
        &api,
        &selection,
        &[
            ("command", &stale_form),
            ("accept", "on"),
            ("thread_id", "T"),
        ],
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_saved_json(&api, &binding, body, parse_id(&created["run_id"])).await;
    assert_eq!(selection_counts(&journey).await, stable);
    let mut write = Box::pin(direct_command(&api, &binding)).await;
    let write_run = api
        .start(&binding, write.clone(), StatusCode::CREATED)
        .await;
    write["command_key"] = json!("fresh-write-rerun");
    write["rerun_of"] = json!(original);
    let (status, error) = api.send("POST", &route, write).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error.contains("require a fresh selection"));
    assert_eq!(
        selection_counts(&journey).await,
        (stable.0 + 1, stable.1 + 1, stable.2)
    );
    assert_ne!(write_run, parse_id(&created["run_id"]));
    assert_eq!(journey.server.gmail_calls().len(), 1);
    assert!(journey.server.gmail_drafts().is_empty());
}

async fn race_draft_rebind(
    journey: &Journey,
    api: &Api,
    connection: Uuid,
    binding: &str,
    read_rerun: &serde_json::Value,
) {
    let read = api
        .request("GET", binding, json!(null), StatusCode::OK)
        .await;
    let workflow = parse_id(&read["workflow_id"]);
    let source = serde_json::from_str::<serde_json::Value>(REPLY).unwrap()["source"].clone();
    let tools = ["get_message", "create_draft"]
        .map(|tool| json!({"connection":connection,"slot":"mail","tool":tool}));
    let draft = Box::pin(publish_for_rebind(api, workflow, source, tools.to_vec())).await;
    let reviewer = principal(journey, journey.fixture.owner.id).await;
    let pool = journey.env.persistence.pool();
    let mut lock = pool.begin().await.unwrap();
    let binding_id: Uuid = binding.rsplit('/').next().unwrap().parse().unwrap();
    sqlx::query("SELECT id FROM workflow_bindings WHERE company_id=$1 AND id=$2 FOR UPDATE")
        .bind(api.company)
        .bind(binding_id)
        .execute(&mut *lock)
        .await
        .unwrap();
    let lock_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *lock)
        .await
        .unwrap();
    let rebind = api.request(
        "PUT",
        binding,
        json!({
            "expected_state_revision":read["state_revision"],"version_id":draft["version_id"],
            "association":{"kind":"company"},"resources":{"mail":connection},
            "params":{"reviewers":[{"kind":"principal","id":reviewer}]}
        }),
        StatusCode::OK,
    );
    let starts = async {
        let rebind_pid = wait_for_waiters(pool, lock_pid, 1).await[0];
        let mut racing = read_rerun.clone();
        racing["command_key"] = json!("competing-rerun-during-draft-rebind");
        let route = format!("{binding}/runs");
        let release = async {
            wait_for_waiters(pool, rebind_pid, 2).await;
            lock.commit().await.unwrap();
        };
        let (one, two, ()) = tokio::join!(
            Box::pin(api.send("POST", &route, racing.clone())),
            Box::pin(api.send("POST", &route, racing)),
            release,
        );
        for (status, error) in [one, two] {
            assert_eq!(status, StatusCode::CONFLICT);
            assert!(error.contains("The workflow binding kept changing"));
        }
    };
    tokio::join!(Box::pin(rebind), Box::pin(starts));
    let head = api
        .request("GET", binding, json!(null), StatusCode::OK)
        .await;
    assert_eq!(head["active"], true);
    assert_eq!(head["workflow_id"], json!(workflow));
    assert_eq!(head["version_id"], draft["version_id"]);
}

#[tokio::test]
async fn workflow_rerun_classification_review_and_pin_integrity() {
    use crate::application::integrations::manifests::CALENDAR_MCP_ENDPOINT;
    use crate::application::workflow::reads::{RunRerun, WorkflowReads};

    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let read = Box::pin(start_thread(&journey, &api, &binding)).await;
    let persistence = &journey.env.persistence;
    let pool = persistence.pool();
    let company = CompanyId::new(api.company);
    let version = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    let version = parse_id(&version["version_id"]);
    let projected: serde_json::Value = sqlx::query_scalar(
        "SELECT google_tools FROM workflow_versions WHERE company_id=$1 AND id=$2",
    )
    .bind(api.company)
    .bind(version)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        projected,
        json!([{"app":DRAFT_APP,"slot":"mail","name":"get_thread"}])
    );
    let evidence: serde_json::Value = sqlx::query_scalar(
        "SELECT google_evidence FROM workflow_version_mcp_selections WHERE company_id=$1 AND version_id=$2",
    ).bind(api.company).bind(version).fetch_one(pool).await.unwrap();

    let mut wrong_app = evidence.clone();
    wrong_app["authorization"]["app"] = json!(APP);
    let mut wrong_destination = evidence.clone();
    wrong_destination["authorization"]["destination"] = json!(CALENDAR_MCP_ENDPOINT);
    let update = "UPDATE workflow_version_mcp_selections SET google_evidence=$3 WHERE company_id=$1 AND version_id=$2";
    for value in [
        None,
        Some(json!({})),
        Some(wrong_app),
        Some(wrong_destination),
    ] {
        sqlx::query(update)
            .bind(api.company)
            .bind(version)
            .bind(value)
            .execute(pool)
            .await
            .unwrap();
        Box::pin(assert_invalid_read(&api, &journey, &binding, read)).await;
    }
    sqlx::query(update)
        .bind(api.company)
        .bind(version)
        .bind(&evidence)
        .execute(pool)
        .await
        .unwrap();

    for tool in ["get_thread", "search_threads"] {
        sqlx::query(
            "INSERT INTO workflow_version_mcp_selections
             (company_id,version_id,\"position\",slot_name,connection_id,tool_name,google_evidence)
             VALUES($1,$2,63,'mail',$3,$4,$5)",
        )
        .bind(api.company)
        .bind(version)
        .bind(connection)
        .bind(tool)
        .bind(&evidence)
        .execute(pool)
        .await
        .unwrap();
        Box::pin(assert_invalid_read(&api, &journey, &binding, read)).await;
        sqlx::query("DELETE FROM workflow_version_mcp_selections WHERE company_id=$1 AND version_id=$2 AND \"position\"=63")
            .bind(api.company).bind(version).execute(pool).await.unwrap();
    }
    assert!(matches!(
        persistence
            .run_detail(company, RunId::new(read))
            .await
            .unwrap()
            .unwrap()
            .rerun,
        RunRerun::GoogleRead(_)
    ));

    let pin: serde_json::Value = sqlx::query_scalar(
        "SELECT google_selection FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(api.company)
    .bind(read)
    .fetch_one(pool)
    .await
    .unwrap();
    Box::pin(rebind_plain(&api, &binding)).await;
    let plain = api
        .start(
            &binding,
            json!({"command_key":"plain-pin-check","input":{},
        "association":{"kind":"company"}}),
            StatusCode::CREATED,
        )
        .await;
    // Deliberate inconsistent run snapshots in this disposable database.
    let mut corrupt = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE workflow_runs DISABLE TRIGGER workflow_run_snapshot_immutable")
        .execute(&mut *corrupt)
        .await
        .unwrap();
    for (run, pin) in [(read, None), (plain, Some(pin))] {
        sqlx::query("UPDATE workflow_runs SET google_selection=$3 WHERE company_id=$1 AND id=$2")
            .bind(api.company)
            .bind(run)
            .bind(pin)
            .execute(&mut *corrupt)
            .await
            .unwrap();
    }
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *corrupt)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE workflow_runs ENABLE TRIGGER workflow_run_snapshot_immutable")
        .execute(&mut *corrupt)
        .await
        .unwrap();
    corrupt.commit().await.unwrap();
    for original in [read, plain] {
        Box::pin(assert_invalid_read(&api, &journey, &binding, original)).await;
    }
}

async fn assert_invalid_read(api: &Api, journey: &Journey, binding: &str, run: Uuid) {
    use crate::application::workflow::reads::{RunRerun, WorkflowReads};
    let before = selection_counts(journey).await;
    let detail = journey
        .env
        .persistence
        .run_detail(CompanyId::new(api.company), RunId::new(run))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.rerun, RunRerun::Blocked);
    assert!(!detail.google_write);
    let (status, error) = api.send("POST", &format!("{binding}/runs"), json!({
        "command_key":Uuid::new_v4(),"rerun_of":run,"input":{"thread_id":"T"},"association":{"kind":"company"}
    })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(error.contains("The Google selection changed"));
    assert_eq!(selection_counts(journey).await, before);
    assert_eq!(journey.server.gmail_calls().len(), 1);
}

#[tokio::test]
async fn workflow_rerun_classification_historical_write_with_read_and_plain_heads() {
    use crate::application::workflow::reads::{RunRerun, WorkflowReads};

    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    Box::pin(agent(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(draft_binding(
        &journey,
        &api,
        connection,
        &[journey.fixture.owner.id],
    ))
    .await;
    let initial = api
        .request("GET", &binding, json!(null), StatusCode::OK)
        .await;
    let saved = Box::pin(direct_command(&api, &binding)).await;
    let original = api
        .start(&binding, saved.clone(), StatusCode::CREATED)
        .await;
    let path = format!("/workflow-runs/{original}");
    let launched = api.request("GET", &path, json!(null), StatusCode::OK).await;
    api.request(
        "POST",
        &format!("{path}/cancel"),
        json!({
            "expected_revision":launched["revision"],"command_key":"cancel-write-original"
        }),
        StatusCode::OK,
    )
    .await;

    Box::pin(rebind_thread(&api, connection, &binding)).await;
    assert_saved_json(&api, &binding, saved, original).await;
    let fresh = api
        .command(&binding, json!({"kind":"direct"}), json!({"thread_id":"T"}))
        .await;
    Box::pin(refuse_historical_write(
        &journey, &api, &binding, original, fresh,
    ))
    .await;

    Box::pin(rebind_plain(&api, &binding)).await;
    sqlx::query("UPDATE workflow_version_mcp_selections SET google_evidence=NULL WHERE company_id=$1 AND version_id=$2")
        .bind(api.company).bind(parse_id(&initial["version_id"]))
        .execute(journey.env.persistence.pool()).await.unwrap();
    let detail = journey
        .env
        .persistence
        .run_detail(CompanyId::new(api.company), RunId::new(original))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.rerun, RunRerun::Blocked);
    assert!(detail.google_write);
    Box::pin(refuse_historical_write(
        &journey,
        &api,
        &binding,
        original,
        json!({
            "command_key":"fresh-plain-control","association":{"kind":"company"},"input":{}
        }),
    ))
    .await;
}

async fn refuse_historical_write(
    journey: &Journey,
    api: &Api,
    binding: &str,
    original: Uuid,
    mut command: serde_json::Value,
) {
    api.start(binding, command.clone(), StatusCode::CREATED)
        .await;
    let before = selection_counts(journey).await;
    command["command_key"] = json!(Uuid::new_v4());
    command["rerun_of"] = json!(original);
    let refused = api
        .request(
            "POST",
            &format!("{binding}/runs"),
            command,
            StatusCode::CONFLICT,
        )
        .await;
    assert!(refused.to_string().contains("require a fresh selection"));
    Box::pin(assert_ui_rerun_refused(
        api,
        original,
        "historical-write-refusal",
    ))
    .await;
    assert_eq!(selection_counts(journey).await, before);
    assert!(journey.server.gmail_calls().is_empty());
}

#[tokio::test]
async fn workflow_rerun_classification_rejects_positional_historical_projection() {
    use crate::adapters::persistence::workflow::google_selection::original_rerun_mode_for_test;
    use crate::application::workflow::{
        publication::count_bundle_restores,
        reads::{RunRerun, WorkflowReads},
    };

    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(connect(&journey)).await;
    let api = Api::new(&journey).await;
    let binding = Box::pin(api.publish(THREAD, connection, &["get_thread"], json!({}))).await;
    let run = Box::pin(start_thread(&journey, &api, &binding)).await;
    let company = CompanyId::new(api.company);
    let persistence = &journey.env.persistence;
    let pool = persistence.pool();
    let version = VersionId::new(parse_id(
        &api.request("GET", &binding, json!(null), StatusCode::OK)
            .await["version_id"],
    ));
    let version_id = version.as_uuid();
    let has_pin: bool = sqlx::query_scalar(
        "SELECT google_selection IS NOT NULL FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(api.company)
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(has_pin);
    let canonical = json!([{"app":DRAFT_APP,"slot":"mail","name":"get_thread"}]);
    let positional = json!([[DRAFT_APP, "mail", "get_thread"]]);
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        original_rerun_mode_for_test(&mut tx, company, version, has_pin)
            .await
            .unwrap(),
        RunRerun::GoogleRead(version),
    );
    Box::pin(replace_test_projection(
        &mut tx,
        company,
        version,
        &positional,
    ))
    .await;
    let (rollback_mode, rollback_restores) = count_bundle_restores(original_rerun_mode_for_test(
        &mut tx, company, version, has_pin,
    ))
    .await;
    tx.rollback().await.unwrap();
    let restored: serde_json::Value = sqlx::query_scalar(
        "SELECT google_tools FROM workflow_versions WHERE company_id=$1 AND id=$2",
    )
    .bind(api.company)
    .bind(version_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(restored, canonical);

    Box::pin(rebind_plain(&api, &binding)).await;
    let detail = || persistence.run_detail(company, RunId::new(run));
    let (control, control_detail_restores) = count_bundle_restores(detail()).await;
    assert_eq!(
        control.unwrap().unwrap().rerun,
        RunRerun::GoogleRead(version)
    );
    assert_eq!(control_detail_restores, 0);
    let mut body = json!({"command_key":"positional-projection-control","rerun_of":run,
        "input":{},"association":{"kind":"company"}});
    let (_, control_restores) =
        count_bundle_restores(api.start(&binding, body.clone(), StatusCode::CREATED)).await;
    assert_eq!(control_restores, 4);

    // Stage corrupt data only in the disposable fixture, then restore it before asserting.
    let mut tx = pool.begin().await.unwrap();
    Box::pin(replace_test_projection(
        &mut tx,
        company,
        version,
        &positional,
    ))
    .await;
    tx.commit().await.unwrap();
    let before = selection_counts(&journey).await;
    let (invalid, detail_restores) = count_bundle_restores(detail()).await;
    let invalid = invalid.unwrap().unwrap();
    body["command_key"] = json!("positional-projection-refusal");
    let path = format!("{binding}/runs");
    let ((status, error), admit_restores) =
        count_bundle_restores(api.send("POST", &path, body)).await;
    let mut tx = pool.begin().await.unwrap();
    Box::pin(replace_test_projection(
        &mut tx, company, version, &canonical,
    ))
    .await;
    tx.commit().await.unwrap();

    let rollback_mode = rollback_mode.unwrap();
    println!(
        "historical projection rollback={rollback_mode:?} changed_head={:?} admission={status} restores={rollback_restores}/{detail_restores}/{admit_restores}",
        invalid.rerun
    );
    assert_eq!(
        (rollback_mode, invalid.rerun, status),
        (RunRerun::Blocked, RunRerun::Blocked, StatusCode::CONFLICT)
    );
    assert!(!invalid.google_write);
    assert!(error.contains("The Google selection changed"));
    assert_eq!(
        (rollback_restores, detail_restores, admit_restores),
        (0, 0, 1)
    );
    assert_eq!(selection_counts(&journey).await, before);
    assert_eq!(journey.server.gmail_calls().len(), 1);
    assert!(journey.server.gmail_drafts().is_empty());
}

async fn replace_test_projection(
    tx: &mut sqlx::PgConnection,
    company: CompanyId,
    version: VersionId,
    projection: &serde_json::Value,
) {
    sqlx::query("ALTER TABLE workflow_versions DISABLE TRIGGER workflow_version_immutable")
        .execute(&mut *tx)
        .await
        .unwrap();
    let update =
        sqlx::query("UPDATE workflow_versions SET google_tools=$3 WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(version.as_uuid())
            .bind(projection)
            .execute(&mut *tx)
            .await
            .unwrap();
    assert_eq!(update.rows_affected(), 1);
    sqlx::query("ALTER TABLE workflow_versions ENABLE TRIGGER workflow_version_immutable")
        .execute(&mut *tx)
        .await
        .unwrap();
}
