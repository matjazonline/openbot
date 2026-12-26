//! Counted loopback protocol peer; no live provider or production endpoint bypass.
use crate::entities::mcp::McpDiscoveredTool;
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Counts {
    pub received: usize,
    pub initialize: usize,
    pub initialized: usize,
    pub catalogs: usize,
    pub calls: usize,
    pub deletes: usize,
}
pub(crate) struct Stage {
    entered: std::sync::atomic::AtomicUsize,
    started: Notify,
    release: Semaphore,
}
impl Stage {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            entered: Default::default(),
            started: Notify::new(),
            release: Semaphore::new(0),
        })
    }
    pub fn arrive(&self) {
        self.entered
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.started.notify_waiters();
    }
    pub async fn wait(&self) {
        self.arrive();
        self.release.acquire().await.unwrap().forget();
    }
    pub async fn observed(&self) {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let ready = self.started.notified();
                if self.entered.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                    return;
                }
                ready.await;
            }
        })
        .await
        .unwrap();
    }
    pub fn release(&self) {
        self.release.add_permits(64);
    }
}
#[derive(Default)]
struct CallScript {
    priming: Option<&'static str>,
    rpc_error: Option<Value>,
    fail_delete: bool,
    list_hold: Option<Arc<Stage>>,
    init_statuses: std::collections::VecDeque<StatusCode>,
    gmail: Option<GmailMailbox>,
    calendar: Option<CalendarFixture>,
    sheets: Option<SheetsFixture>,
}

#[derive(Default)]
struct SheetsFixture {
    calls: Vec<Value>,
    recorded_writes: Vec<Value>,
    titles: std::collections::BTreeMap<String, String>,
    replies: std::collections::VecDeque<SheetsReply>,
}

pub(crate) struct SheetsReply {
    pub result: Option<Value>,
    pub rpc_error: Option<Value>,
    pub http_status: Option<StatusCode>,
    pub hold: Option<Arc<Stage>>,
    pub lose_response: bool,
}

impl SheetsReply {
    pub(crate) fn ok(result: Value) -> Self {
        Self {
            result: Some(result),
            rpc_error: None,
            http_status: None,
            hold: None,
            lose_response: false,
        }
    }
    pub(crate) fn http_status(status: StatusCode) -> Self {
        Self {
            result: None,
            rpc_error: None,
            http_status: Some(status),
            hold: None,
            lose_response: false,
        }
    }
    pub(crate) fn rpc_error(error: Value) -> Self {
        Self {
            result: None,
            rpc_error: Some(error),
            http_status: None,
            hold: None,
            lose_response: false,
        }
    }
    pub(crate) fn lost_after_write(result: Value) -> Self {
        Self {
            result: Some(result),
            rpc_error: None,
            http_status: None,
            hold: None,
            lose_response: true,
        }
    }
    pub(crate) fn held(result: Value, hold: Arc<Stage>) -> Self {
        Self {
            result: Some(result),
            rpc_error: None,
            http_status: None,
            hold: Some(hold),
            lose_response: false,
        }
    }
}

impl From<Value> for SheetsReply {
    fn from(result: Value) -> Self {
        Self::ok(result)
    }
}

impl From<CalendarReply> for SheetsReply {
    fn from(reply: CalendarReply) -> Self {
        Self {
            result: Some(reply.result),
            rpc_error: None,
            http_status: None,
            hold: reply.hold,
            lose_response: reply.lose_response,
        }
    }
}

#[derive(Default)]
struct CalendarFixture {
    calls: Vec<Value>,
    created: Vec<Value>,
    replies: std::collections::VecDeque<CalendarReply>,
}

pub(crate) struct CalendarReply {
    pub result: Value,
    pub hold: Option<Arc<Stage>>,
    pub lose_response: bool,
}

impl From<Value> for CalendarReply {
    fn from(result: Value) -> Self {
        Self {
            result,
            hold: None,
            lose_response: false,
        }
    }
}

#[derive(Default)]
struct GmailMailbox {
    drafts: Vec<Value>,
    calls: Vec<Value>,
    read_override: Option<Value>,
    search_override: Option<Value>,
    thread_override: Option<Value>,
    search_cursor: Option<String>,
    draft_response_override: Option<Value>,
    drop_draft_reply: bool,
    draft_response_hold: Option<Arc<Stage>>,
}

impl GmailMailbox {
    fn call(&mut self, call: &Value) -> Option<Value> {
        let arguments = &call["arguments"];
        let cursor = self.search_cursor.as_deref().unwrap_or("continue-page");
        let data = match call["name"].as_str()? {
            "search_threads" if arguments["pageToken"].is_null() => {
                if let Some(result) = self.search_override.take() {
                    return Some(result);
                }
                json!({"threads":[],"nextPageToken":cursor})
            }
            "search_threads" if arguments["pageToken"] == cursor => {
                json!({"threads":[{"id":"T"}]})
            }
            "get_thread" if arguments == &json!({"threadId":"T","messageFormat":"MINIMAL"}) => {
                if let Some(result) = self.thread_override.take() {
                    return Some(result);
                }
                json!({
                    "id":"T",
                    "messages":[
                        {"id":"A","sender":"ada@example.test","subject":"Earlier","date":"2026-12-01"},
                        {"id":"B","sender":"ben@example.test","subject":"Selected","date":"2026-12-02"},
                        {"id":"C","sender":"cam@example.test","subject":"Later","date":"2026-12-03"}
                    ]
                })
            }
            "get_message"
                if arguments == &json!({"messageId":"B","messageFormat":"PLAIN_TEXT"}) =>
            {
                if let Some(result) = self.read_override.take() {
                    return Some(result);
                }
                json!({
                    "id":"B","threadId":"T","sender":"ben@example.test","subject":"Selected",
                    "plaintextBody":"The selected request is for Thursday."
                })
            }
            "create_draft" => {
                let draft = json!({
                    "id":format!("draft-{}", self.drafts.len() + 1),
                    "threadId":"T",
                    "arguments":arguments
                });
                self.drafts.push(draft.clone());
                if let Some(result) = self.draft_response_override.take() {
                    return Some(result);
                }
                json!({"id":draft["id"],"threadId":draft["threadId"]})
            }
            _ => return None,
        };
        Some(json!({"content":[],"isError":false,"structuredContent":data}))
    }
}

#[derive(Clone)]
struct Peer {
    counts: Arc<Mutex<Counts>>,
    hold: Option<Arc<Stage>>,
    name: String,
    sse: bool,
    call_script: Arc<Mutex<CallScript>>,
    tools: Arc<Mutex<Vec<McpDiscoveredTool>>>,
    result: Value,
    expected: Arc<Mutex<Option<SecretString>>>,
}
pub(crate) struct Server {
    pub url: String,
    expected: Arc<Mutex<Option<SecretString>>>,
    tools: Arc<Mutex<Vec<McpDiscoveredTool>>>,
    call_script: Arc<Mutex<CallScript>>,
    counts: Arc<Mutex<Counts>>,
    hold: Option<Arc<Stage>>,
    stop: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Server {
    pub async fn new(hold: Option<Arc<Stage>>) -> Self {
        // Keep the existing fixture entry point small on stock test-thread stacks.
        Box::pin(Self::configured(
            hold,
            "counted-fixture".into(),
            false,
            vec![],
            json!({"content":[],"isError":false}),
            None,
        ))
        .await
    }
    pub async fn with_server_info(name: &str, sse: bool) -> Self {
        Box::pin(Self::configured(
            None,
            name.into(),
            sse,
            vec![],
            json!({"content":[],"isError":false}),
            None,
        ))
        .await
    }
    pub async fn business(
        expected: SecretString,
        tools: Vec<McpDiscoveredTool>,
        result: Value,
    ) -> Self {
        Box::pin(Self::configured(
            None,
            "counted-business".into(),
            false,
            tools,
            result,
            Some(expected),
        ))
        .await
    }
    pub(crate) async fn google_fixture(
        sse: bool,
        tools: Vec<McpDiscoveredTool>,
        result: Value,
    ) -> Self {
        Box::pin(Self::configured(
            None,
            "counted-google-mcp".into(),
            sse,
            tools,
            result,
            Some(SecretString::from("fixture-google-bearer")),
        ))
        .await
    }
    pub(crate) async fn held_google_fixture(hold: Arc<Stage>) -> Self {
        Box::pin(Self::configured(
            Some(hold),
            "counted-google-mcp".into(),
            false,
            vec![],
            json!({"content":[],"isError":false}),
            Some(SecretString::from("fixture-google-bearer")),
        ))
        .await
    }
    async fn configured(
        hold: Option<Arc<Stage>>,
        name: String,
        sse: bool,
        tools: Vec<McpDiscoveredTool>,
        result: Value,
        expected: Option<SecretString>,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let counts = Arc::new(Mutex::new(Counts::default()));
        let stop = CancellationToken::new();
        let token = stop.clone();
        let call_script = Arc::new(Mutex::new(CallScript::default()));
        let tools = Arc::new(Mutex::new(tools));
        let expected = Arc::new(Mutex::new(expected));
        let router = Router::new()
            .route("/mcp", post(message).delete(delete))
            .layer(middleware::from_fn_with_state(
                counts.clone(),
                count_received,
            ))
            .with_state(Peer {
                counts: counts.clone(),
                hold: hold.clone(),
                name,
                sse,
                call_script: call_script.clone(),
                tools: tools.clone(),
                result,
                expected: expected.clone(),
            });
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(token.cancelled_owned())
                .await
                .unwrap();
        });
        Self {
            url,
            expected,
            tools,
            call_script,
            counts,
            hold,
            stop,
            task: Some(task),
        }
    }
    pub(crate) fn expect_bearer(&self, bearer: SecretString) {
        *self.expected.lock().unwrap() = Some(bearer);
    }

    pub fn prime_calls(&self, data: &'static str) {
        self.call_script.lock().unwrap().priming = Some(data);
    }
    pub fn fail_calls_with_json_rpc_error(&self, error: Value) {
        self.call_script.lock().unwrap().rpc_error = Some(error);
    }

    pub(crate) fn hold_next_list(&self, stage: Arc<Stage>) {
        self.call_script.lock().unwrap().list_hold = Some(stage);
    }

    pub(crate) fn fail_delete(&self) {
        self.call_script.lock().unwrap().fail_delete = true;
    }

    pub(crate) fn replace_tools(&self, tools: Vec<McpDiscoveredTool>) {
        *self.tools.lock().unwrap() = tools;
    }

    pub(crate) fn install_gmail_mailbox(&self) {
        self.call_script.lock().unwrap().gmail = Some(GmailMailbox::default());
    }

    pub(crate) fn install_sheets_fixture(
        &self,
        titles: impl IntoIterator<Item = (&'static str, &'static str)>,
    ) {
        let mut fixture = SheetsFixture::default();
        for (id, title) in titles {
            fixture.titles.insert(id.to_owned(), title.to_owned());
        }
        self.call_script.lock().unwrap().sheets = Some(fixture);
    }

    pub(crate) fn script_init_statuses<I>(&self, statuses: I)
    where
        I: IntoIterator<Item = StatusCode>,
    {
        self.call_script
            .lock()
            .unwrap()
            .init_statuses
            .extend(statuses);
    }

    pub(crate) fn script_sheets<I>(&self, replies: I)
    where
        I: IntoIterator,
        I::Item: Into<SheetsReply>,
    {
        let mut script = self.call_script.lock().unwrap();
        let fixture = script.sheets.get_or_insert_with(SheetsFixture::default);
        fixture.replies.extend(replies.into_iter().map(Into::into));
    }

    pub(crate) fn sheets_calls(&self) -> Vec<Value> {
        self.call_script
            .lock()
            .unwrap()
            .sheets
            .as_ref()
            .map(|fixture| fixture.calls.clone())
            .unwrap_or_default()
    }

    pub(crate) fn sheets_recorded_writes(&self) -> Vec<Value> {
        self.call_script
            .lock()
            .unwrap()
            .sheets
            .as_ref()
            .map(|fixture| fixture.recorded_writes.clone())
            .unwrap_or_default()
    }

    pub(crate) fn gmail_search_cursor(&self, cursor: String) {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_mut()
            .unwrap()
            .search_cursor = Some(cursor);
    }

    pub(crate) fn gmail_search_override(&self, result: Value) {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_mut()
            .unwrap()
            .search_override = Some(result);
    }

    pub(crate) fn gmail_thread_override(&self, result: Value) {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_mut()
            .unwrap()
            .thread_override = Some(result);
    }

    pub(crate) fn gmail_read_override(&self, result: Value) {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_mut()
            .unwrap()
            .read_override = Some(result);
    }

    pub(crate) fn drop_gmail_draft_reply(&self) {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_mut()
            .unwrap()
            .drop_draft_reply = true;
    }

    pub(crate) fn gmail_draft_response_override(&self, result: Value) {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_mut()
            .unwrap()
            .draft_response_override = Some(result);
    }

    pub(crate) fn hold_gmail_draft_response(&self, stage: Arc<Stage>) {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_mut()
            .unwrap()
            .draft_response_hold = Some(stage);
    }

    pub(crate) fn gmail_calls(&self) -> Vec<Value> {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_ref()
            .unwrap()
            .calls
            .clone()
    }

    pub(crate) fn gmail_drafts(&self) -> Vec<Value> {
        self.call_script
            .lock()
            .unwrap()
            .gmail
            .as_ref()
            .unwrap()
            .drafts
            .clone()
    }

    pub(crate) fn script_calendar(&self, replies: impl IntoIterator<Item = CalendarReply>) {
        self.call_script
            .lock()
            .unwrap()
            .calendar
            .get_or_insert_with(Default::default)
            .replies
            .extend(replies);
    }

    pub(crate) fn calendar_calls(&self) -> Vec<Value> {
        self.call_script
            .lock()
            .unwrap()
            .calendar
            .as_ref()
            .unwrap()
            .calls
            .clone()
    }

    pub(crate) fn calendar_events(&self) -> Vec<Value> {
        self.call_script
            .lock()
            .unwrap()
            .calendar
            .as_ref()
            .unwrap()
            .created
            .clone()
    }

    pub fn counts(&self) -> Counts {
        *self.counts.lock().unwrap()
    }
    pub async fn close(mut self) {
        if let Some(stage) = &self.hold {
            stage.release();
        }
        self.stop.cancel();
        if let Some(task) = self.task.take() {
            tokio::time::timeout(std::time::Duration::from_secs(5), task)
                .await
                .unwrap()
                .unwrap();
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stage) = &self.hold {
            stage.release();
        }
        self.stop.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}
async fn count_received(
    State(counts): State<Arc<Mutex<Counts>>>,
    request: Request,
    next: Next,
) -> Response {
    counts.lock().unwrap().received += 1;
    next.run(request).await
}

async fn message(
    State(peer): State<Peer>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    // Deliberately never retain or print authorization values.
    if headers.get("authorization").is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(expected) = peer.expected.lock().unwrap().as_ref()
        && headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            != Some(expected.expose_secret())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let result = match body["method"].as_str().unwrap_or("") {
        "initialize" => {
            peer.counts.lock().unwrap().initialize += 1;
            if let Some(status) = peer.call_script.lock().unwrap().init_statuses.pop_front() {
                return status.into_response();
            }
            if let Some(stage) = &peer.hold {
                stage.wait().await;
            }
            json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":peer.name,"version":"1"}})
        }
        "notifications/initialized" => {
            peer.counts.lock().unwrap().initialized += 1;
            return StatusCode::ACCEPTED.into_response();
        }
        "notifications/cancelled" => return StatusCode::ACCEPTED.into_response(),
        "tools/list" => {
            peer.counts.lock().unwrap().catalogs += 1;
            let hold = peer.call_script.lock().unwrap().list_hold.take();
            if let Some(stage) = hold {
                stage.wait().await;
            }
            let offered = peer.tools.lock().unwrap();
            let offset = match body["params"]["cursor"].as_str() {
                Some(cursor) => match cursor.parse::<usize>() {
                    Ok(offset) if offset < offered.len() => offset,
                    _ => return StatusCode::BAD_REQUEST.into_response(),
                },
                None => 0,
            };
            let tools = offered.iter().skip(offset).take(1).map(|tool| json!({
                "name":tool.name,"description":tool.description,"inputSchema":tool.input_schema,"outputSchema":tool.output_schema
            })).collect::<Vec<_>>();
            if offset + 1 < offered.len() {
                json!({"tools":tools,"nextCursor":(offset + 1).to_string()})
            } else {
                json!({"tools":tools})
            }
        }
        "tools/call" => {
            if let Some(gmail) = peer.call_script.lock().unwrap().gmail.as_mut() {
                gmail.calls.push(body["params"].clone());
            }
            {
                let offered = peer.tools.lock().unwrap();
                if !offered.is_empty()
                    && !offered
                        .iter()
                        .any(|tool| body["params"]["name"].as_str() == Some(tool.name.as_str()))
                {
                    return StatusCode::BAD_REQUEST.into_response();
                }
            }
            peer.counts.lock().unwrap().calls += 1;
            let (result, per_call_rpc_error, http_status, hold, lost) = {
                let mut script = peer.call_script.lock().unwrap();
                if let Some(sheets) = script.sheets.as_mut() {
                    let params = &body["params"];
                    sheets.calls.push(params.clone());
                    let is_write = matches!(
                        params["name"].as_str(),
                        Some("append_values" | "update_values")
                    );
                    if let Some(reply) = sheets.replies.pop_front() {
                        if is_write
                            && reply.http_status.is_none()
                            && reply.rpc_error.is_none()
                            && reply.result.is_some()
                        {
                            sheets.recorded_writes.push(params.clone());
                        }
                        (
                            reply.result,
                            reply.rpc_error,
                            reply.http_status,
                            reply.hold,
                            reply.lose_response,
                        )
                    } else if params["name"] == "get_spreadsheet" {
                        let id = params["arguments"]["spreadsheetId"]
                            .as_str()
                            .unwrap_or_default();
                        let reply = match sheets.titles.get(id) {
                            Some(title) => json!({
                                "content": [{"type": "text", "text": format!("Spreadsheet {title}")}],
                                "structuredContent": {"content": {
                                    "spreadsheetId": id,
                                    "properties": {"title": title},
                                    "sheets": [{"properties": {"sheetId": 0, "title": "Leads"}}]
                                }},
                                "isError": false
                            }),
                            None => json!({
                                "content": [{"type": "text", "text": "File not found or inaccessible"}],
                                "isError": true
                            }),
                        };
                        (Some(reply), None, None, None, false)
                    } else {
                        (None, None, None, None, false)
                    }
                } else if let Some(calendar) = script.calendar.as_mut() {
                    let params = &body["params"];
                    calendar.calls.push(params.clone());
                    let reply = calendar.replies.pop_front();
                    if params["name"] == "create_event" && reply.is_some() {
                        calendar.created.push(params["arguments"].clone());
                    }
                    match reply {
                        Some(reply) => (
                            Some(reply.result),
                            None,
                            None,
                            reply.hold,
                            reply.lose_response,
                        ),
                        None => (None, None, None, None, false),
                    }
                } else {
                    match script.gmail.as_mut() {
                        Some(gmail) => {
                            let draft = body["params"]["name"] == "create_draft";
                            let result = gmail.call(&body["params"]);
                            let hold = if draft {
                                gmail.draft_response_hold.take()
                            } else {
                                None
                            };
                            (result, None, None, hold, draft && gmail.drop_draft_reply)
                        }
                        None => (Some(peer.result.clone()), None, None, None, false),
                    }
                }
            };
            if let Some(stage) = hold {
                stage.wait().await;
            }
            if let Some(status) = http_status {
                return status.into_response();
            }
            if let Some(err) = per_call_rpc_error {
                let envelope = json!({"jsonrpc":"2.0","id":body["id"],"error":err});
                if peer.sse {
                    return (
                        [
                            ("mcp-session-id", "fixture-session"),
                            ("content-type", "text/event-stream"),
                        ],
                        format!("event: message\ndata: {envelope}\n\n"),
                    )
                        .into_response();
                }
                return ([("mcp-session-id", "fixture-session")], Json(envelope)).into_response();
            }
            let Some(result) = result else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            if lost {
                let body = axum::body::Body::from_stream(futures::stream::once(async {
                    Err::<axum::body::Bytes, _>(std::io::Error::other("synthetic response lost"))
                }));
                return Response::new(body);
            }
            result
        }
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    let mut envelope = json!({"jsonrpc":"2.0","id":body["id"],"result":result});
    let mut priming = String::new();
    if body["method"] == "tools/call" {
        let config = peer.call_script.lock().unwrap();
        if let Some(error) = &config.rpc_error {
            envelope = json!({"jsonrpc":"2.0","id":body["id"],"error":error});
        }
        if let Some(data) = config.priming {
            priming = format!("event: message\ndata: {data}\n\n");
        }
    }
    if peer.sse {
        return (
            [
                ("mcp-session-id", "fixture-session"),
                ("content-type", "text/event-stream"),
            ],
            format!("{priming}event: message\ndata: {envelope}\n\n"),
        )
            .into_response();
    }
    ([("mcp-session-id", "fixture-session")], Json(envelope)).into_response()
}
async fn delete(State(peer): State<Peer>) -> StatusCode {
    peer.counts.lock().unwrap().deletes += 1;
    if peer.call_script.lock().unwrap().fail_delete {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::NO_CONTENT
    }
}

#[tokio::test]
async fn gmail_mcp_oauth_fixture_counts_requests_rejected_before_application() {
    let server = Server::google_fixture(
        false,
        vec![McpDiscoveredTool {
            name: "search_threads".to_owned().try_into().unwrap(),
            description: "Search fixture threads".into(),
            input_schema: json!({"type":"object"}),
            output_schema: None,
        }],
        json!({"content":[]}),
    )
    .await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for (bearer, expected) in [
        ("wrong-fixture-bearer", StatusCode::UNAUTHORIZED),
        ("fixture-google-bearer", StatusCode::BAD_REQUEST),
    ] {
        let response = client
            .post(&server.url)
            .bearer_auth(bearer)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_message"}}))
            .send().await.unwrap();
        assert_eq!(response.status(), expected);
    }
    assert_eq!(
        server.counts(),
        Counts {
            received: 2,
            ..Counts::default()
        }
    );
    let accepted = client
        .post(&server.url)
        .bearer_auth("fixture-google-bearer")
        .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_threads"}}))
        .send().await.unwrap();
    assert_eq!(accepted.status(), StatusCode::OK);
    let counters = server.counts();
    assert_eq!(counters.received, 3);
    assert_eq!(counters.calls, 1);
}
