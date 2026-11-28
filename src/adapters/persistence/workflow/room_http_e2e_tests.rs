//! Plan 09 p05 B1 through HTTP (09R-P05-D1 r4): the room pages, routes and live stream mounted on
//! the production routers with session authentication, over the production engine's rows. The
//! families are `room_ui_` (page markup), `room_routes_` (every room route and the D1.1 inventory
//! refusals) and `room_stream_` (the thread stream's room parts and the `access` event).
use super::*;
use crate::adapters::http::session::SessionAuthority;
use crate::application::local_agents::LocalMachineUseCases;
use crate::application::local_agents::management::LocalAgentManagement;
use crate::application::message_outcomes::MessageOutcomeReader;
use crate::application::thread_activity::ThreadActivityReader;
use crate::entities::access_level::AccessLevel;
use crate::infra::events::MailboxEvents;
use crate::use_cases::channel::ChannelUseCases;
use crate::use_cases::company::CompanyUseCases;
use crate::use_cases::company_invite::CompanyInviteUseCases;
use crate::use_cases::department::DepartmentUseCases;
use crate::use_cases::schedule::ScheduleUseCases;
use crate::use_cases::user::{UserPersistence, UserUseCases};
use axum::body::{Body, to_bytes};
use axum::extract::FromRef;
use axum::http::{HeaderValue, Method, Request, StatusCode, header};
use axum::response::Response;
use tower::ServiceExt;

#[path = "room_ui_e2e_tests.rs"]
mod ui;

#[path = "room_routes_e2e_tests.rs"]
mod routes;

#[path = "room_stream_e2e_tests.rs"]
mod stream;

#[path = "room_api_e2e_tests.rs"]
mod api;

/// The use cases the mounted routers extract, composed over the deployment's persistence.
#[derive(Clone)]
pub(super) struct Web {
    companies: Arc<CompanyUseCases>,
    channels: Arc<ChannelUseCases>,
    departments: Arc<DepartmentUseCases>,
    invites: Arc<CompanyInviteUseCases>,
    threads: Arc<ThreadUseCases>,
    users: Arc<UserUseCases>,
    schedules: Arc<ScheduleUseCases>,
    config: Arc<AppConfig>,
    activity: Arc<dyn ThreadActivityReader>,
    outcomes: Arc<dyn MessageOutcomeReader>,
    machines: Arc<LocalMachineUseCases>,
    local_agents: Arc<LocalAgentManagement>,
    events: MailboxEvents,
}

macro_rules! from_web {
    ($($field:ident: $ty:ty),* $(,)?) => {
        $(impl FromRef<Web> for $ty {
            fn from_ref(web: &Web) -> Self {
                web.$field.clone()
            }
        })*
    };
}
from_web!(
    companies: Arc<CompanyUseCases>,
    channels: Arc<ChannelUseCases>,
    departments: Arc<DepartmentUseCases>,
    invites: Arc<CompanyInviteUseCases>,
    threads: Arc<ThreadUseCases>,
    users: Arc<UserUseCases>,
    schedules: Arc<ScheduleUseCases>,
    config: Arc<AppConfig>,
    activity: Arc<dyn ThreadActivityReader>,
    outcomes: Arc<dyn MessageOutcomeReader>,
    machines: Arc<LocalMachineUseCases>,
    local_agents: Arc<LocalAgentManagement>,
    events: MailboxEvents,
);

/// A deployment's company served over HTTP: the people around one room and a signed-in client
/// for each.
pub(super) struct Site {
    pub(super) web: Web,
    persistence: PostgresPersistence,
    router: axum::Router,
    sessions: Arc<SessionAuthority>,
    pub(super) company: Uuid,
    pub(super) owner: Uuid,
    /// On the room's roster.
    pub(super) member: Uuid,
    /// Manages the root unit but is on no roster: configuration only.
    pub(super) admin: Uuid,
    /// A plain company member on no roster.
    pub(super) outsider: Uuid,
}

async fn account(pool: &sqlx::PgPool, company: Uuid, role: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, username, email) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(format!("{role}-{}", id.simple()))
        .bind(format!("{role}-{}@example.com", id.simple()))
        .execute(pool)
        .await
        .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        pool,
        crate::domain::workflow::CompanyId::new(company),
        id,
        role.parse().unwrap(),
        AccessLevel::PUBLIC,
    )
    .await;
    id
}

impl Site {
    pub(super) async fn on(d: &Deployment) -> Self {
        let p = Arc::new(d.p().clone());
        let config = Arc::new(AppConfig {
            app_domain_name: APP_DOMAIN.into(),
            ..AppConfig::for_test()
        });
        let company = d.fixture.target.company.as_uuid();
        let web = Web {
            companies: Arc::new(CompanyUseCases::new(p.clone())),
            channels: Arc::new(ChannelUseCases::new(
                p.clone(),
                p.clone(),
                p.clone(),
                config.spam_scanning(),
            )),
            departments: Arc::new(DepartmentUseCases::new(
                p.clone(),
                d.engine.services().departments(),
            )),
            invites: Arc::new(CompanyInviteUseCases::new(p.clone(), p.clone())),
            threads: Arc::new(
                crate::adapters::persistence::test_support::thread_use_cases(d.p(), APP_DOMAIN),
            ),
            users: Arc::new(UserUseCases::new(
                Arc::new(crate::infra::argon2_password_hasher()),
                p.clone(),
                "test-attempt-secret".into(),
            )),
            schedules: Arc::new(super::super::schedule_test_support::schedule_use_cases(
                d.p(),
            )),
            config: config.clone(),
            activity: p.clone(),
            outcomes: p.clone(),
            machines: Arc::new(LocalMachineUseCases::new(
                p.clone(),
                p.clone(),
                "test-attempt-secret".into(),
            )),
            local_agents: Arc::new(LocalAgentManagement::new(p.clone(), p.clone())),
            events: MailboxEvents::new(),
        };
        let sessions = Arc::new(SessionAuthority::new(&config, p.clone()));
        let router = Self::router_for(&web, &sessions);
        let pool = d.p().pool();
        Self {
            web,
            persistence: d.p().clone(),
            router,
            sessions,
            company,
            owner: d.fixture.target.actor.user_id(),
            member: account(pool, company, "member").await,
            admin: account(pool, company, "admin").await,
            outsider: account(pool, company, "member").await,
        }
    }

    /// The mounted routers over `web`, behind session authentication and the browser checks.
    fn router_for(web: &Web, sessions: &Arc<SessionAuthority>) -> axum::Router {
        crate::adapters::http::routes::ui::mailbox_routes()
            .merge(crate::adapters::http::routes::ui_rooms::router())
            .merge(crate::adapters::http::routes::rooms_api::router())
            .merge(crate::adapters::http::routes::channel::router())
            .merge(crate::adapters::http::routes::ui_channels::router())
            .merge(crate::adapters::http::routes::ui_local_agents::router())
            .route_layer(axum::middleware::from_fn_with_state(
                sessions.clone(),
                crate::adapters::http::auth::require_auth,
            ))
            .with_state(web.clone())
            .layer(axum::middleware::from_fn_with_state(
                web.config.clone(),
                crate::adapters::http::security::browser_security,
            ))
    }

    /// The same site with its activity reader replaced (a stand-in failure).
    pub(super) fn rebuild_with_activity(&mut self, activity: Arc<dyn ThreadActivityReader>) {
        self.web.activity = activity;
        self.router = Self::router_for(&self.web, &self.sessions);
    }

    async fn cookie(&self, user: Uuid) -> HeaderValue {
        let account = UserPersistence::get_by_id(&self.persistence, user)
            .await
            .unwrap()
            .unwrap();
        let cookie = self.sessions.cookie(&account).await.unwrap();
        format!("{}={}", cookie.name(), cookie.value())
            .parse()
            .unwrap()
    }

    pub(super) async fn send(&self, user: Uuid, request: Request<Body>) -> Response {
        let mut request = request;
        let cookie = self.cookie(user).await;
        let headers = request.headers_mut();
        headers.insert(header::HOST, HeaderValue::from_static("localhost"));
        headers.insert(header::COOKIE, cookie);
        headers.insert(header::ORIGIN, HeaderValue::from_static("http://localhost"));
        self.router.clone().oneshot(request).await.unwrap()
    }

    /// `GET path` as `user`; `htmx` adds the request header a fragment load carries.
    pub(super) async fn get(&self, user: Uuid, path: &str, htmx: bool) -> Response {
        let mut request = Request::builder().method(Method::GET).uri(path);
        if htmx {
            request = request.header("HX-Request", "true");
        }
        self.send(user, request.body(Body::empty()).unwrap()).await
    }

    /// A urlencoded form `POST` as a browser (htmx) sends it.
    pub(super) async fn post(&self, user: Uuid, path: &str, fields: &[(&str, String)]) -> Response {
        let body = serde_urlencoded::to_string(fields).unwrap();
        self.post_raw(user, path, body).await
    }

    /// A form `POST` with the body exactly as given (the browser test's captured request).
    pub(super) async fn post_raw(&self, user: Uuid, path: &str, body: String) -> Response {
        let request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("HX-Request", "true")
            .body(Body::from(body))
            .unwrap();
        self.send(user, request).await
    }

    pub(super) async fn principal(&self, d: &Deployment, user: Uuid) -> Uuid {
        d.fixture.principal(user).await
    }
}

pub(super) async fn html(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// The page body of a successful response.
pub(super) async fn page(response: Response) -> String {
    let (status, body) = html(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// The markup inside the element opening at the first `start` marker, to the next `end` marker.
pub(super) fn between<'h>(html: &'h str, start: &str, end: &str) -> &'h str {
    let from = html
        .find(start)
        .unwrap_or_else(|| panic!("{start} in the page"));
    let rest = &html[from..];
    let to = rest[start.len()..]
        .find(end)
        .map_or(rest.len(), |index| index + start.len());
    &rest[..to]
}

/// The thread's message pane as `user`'s browser loads it.
pub(super) async fn thread_pane(site: &Site, user: Uuid, room: Uuid, thread: Uuid) -> String {
    page(
        site.get(
            user,
            &format!(
                "/ui/messages?company_id={}&channel_id={room}&thread_id={thread}",
                site.company
            ),
            true,
        )
        .await,
    )
    .await
}

/// The turn chips rendered for `message`.
pub(super) fn turns_of(pane: &str, message: Uuid) -> &str {
    between(pane, &format!(r#"id="room-turns-{message}""#), "</div>")
}

/// The browser test's inputs (`scripts/tests/room-composer-browser.mjs`): the member's real room
/// page, the shipped scripts, and the real responses for each scenario, from the routers above.
#[tokio::test]
#[ignore = "browser protocol fixture: write the room page, its scripts and the real responses"]
async fn dump_room_browser_fixtures() {
    use crate::adapters::http::routes::ui::stream_tests::Frames;
    use crate::application::ports::channel::RoomRosterChange;
    use crate::infra::events::{MailboxEvent, ThreadScope};
    let directory = std::path::PathBuf::from(
        std::env::var("ROOM_BROWSER_FIXTURES").expect("fixture directory"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let write =
        |name: &str, contents: &str| std::fs::write(directory.join(name), contents).unwrap();
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let room = routes::composer_room(&d, &site).await;
    let company = site.company;
    let handle = super::handle_of(&d, room.helper).await;
    let request = routes::ComposerRequest::new(&handle, room.helper);
    write(
        "app.js",
        &crate::adapters::http::pages::application_javascript(),
    );
    write(
        "theme-init.js",
        crate::adapters::http::pages::theme_init_javascript(),
    );
    let thread_path = format!(
        "/ui?company_id={company}&channel_id={}&thread_id={}",
        room.room, room.thread
    );
    write(
        "page.html",
        &page(site.get(site.member, &thread_path, false).await).await,
    );
    let directory_path = format!(
        "/ui/rooms/{}/members/directory?company_id={company}&q={}",
        room.room,
        &handle[..2]
    );
    write(
        "directory.html",
        &page(site.get(site.member, &directory_path, true).await).await,
    );
    // A room larger than one directory page: a bare `@` lists the first page and the cursor of
    // the next (09R-P05-B1-R1-F1).
    for _ in 0..18 {
        let person = account(d.p().pool(), company, "member").await;
        let principal = site.principal(&d, person).await;
        ChannelPersistence::change_room_roster(
            d.p(),
            d.fixture.target.actor,
            company,
            room.room,
            RoomRosterChange::Add(crate::entities::transport::PrincipalId::new(principal)),
        )
        .await
        .unwrap();
    }
    let everyone = format!(
        "/ui/rooms/{}/members/directory?company_id={company}&q=",
        room.room
    );
    let first_page = page(site.get(site.member, &everyone, true).await).await;
    let next = first_page
        .split(r#"data-next=""#)
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_owned();
    assert!(!next.is_empty(), "{first_page}");
    assert_eq!(first_page.matches(r#"role="option""#).count(), 20);
    let second_page = page(
        site.get(
            site.member,
            &format!("{everyone}&after={}", urlencoding_component(&next)),
            true,
        )
        .await,
    )
    .await;
    assert!(second_page.contains(r#"data-next="""#), "{second_page}");
    write("directory-page-1.html", &first_page);
    write("directory-page-2.html", &second_page);
    let owner_label: String = sqlx::query_scalar(
        "SELECT display_label FROM principals WHERE company_id = $1 AND user_id = $2",
    )
    .bind(company)
    .bind(site.owner)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let helper_label: String = sqlx::query_scalar(
        "SELECT display_label FROM principals WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(room.helper)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    write(
        "expected.json",
        &json!({
            "text_body": request.text_body,
            "mentions": request.mentions,
            "handle": request.handle,
            "helper_label": helper_label,
            "principal": room.helper,
            "reply_to_message_id": room.request,
            "reply_author": owner_label,
            "thread_path": thread_path,
            "directory_next": next,
        })
        .to_string(),
    );
    // The accepted send's real response (the route test asserts what it stored).
    let reply_path = format!("/ui/reply?company_id={company}&channel_id={}", room.room);
    let (code, accepted) = html(
        site.post(
            site.member,
            &reply_path,
            &request.fields(&site, room.room, room.thread, room.request),
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{accepted}");
    write("accepted.html", &accepted);

    // A send naming a member who left meanwhile: the pane comes back with the text, the reply
    // target and no span for them, and says why.
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        company,
        room.room,
        RoomRosterChange::Remove(crate::entities::transport::PrincipalId::new(room.helper)),
    )
    .await
    .unwrap();
    let (code, refused) = html(
        site.post(
            site.member,
            &reply_path,
            &request.fields(&site, room.room, room.thread, room.request),
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{refused}");
    assert!(
        refused.contains(&format!(
            "@{handle} is no longer in the room, so it was dropped."
        )),
        "{refused}"
    );
    write("refused.html", &refused);

    // The viewer removed from the roster while the page is open: the stream's final `access`
    // event, and the directory and a send answering not found.
    let stream_path = format!(
        "/ui/events?company_id={company}&channel_id={}&thread_id={}",
        room.room, room.thread
    );
    let mut frames = Frames::of(site.get(site.member, &stream_path, false).await);
    let opening = frames.next_named("activity").await;
    write("activity.txt", &opening.data);
    let member = site.principal(&d, site.member).await;
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        company,
        room.room,
        RoomRosterChange::Remove(crate::entities::transport::PrincipalId::new(member)),
    )
    .await
    .unwrap();
    site.web
        .events
        .publish(MailboxEvent::ActivityChanged(ThreadScope {
            thread_id: room.thread,
            target: AddressTarget::Desk(room.room),
            company_id: company,
        }));
    let access = loop {
        let frame = frames.next().await;
        if frame.event == "access" {
            break frame.data;
        }
    };
    frames.expect_closed().await;
    write("access.txt", &access);
    let gone = site.get(site.member, &directory_path, true).await;
    let (status, body) = html(gone).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    write(
        "directory-removed.json",
        &json!({"status": status.as_u16(), "body": body}).to_string(),
    );
    let (status, body) = html(
        site.post(
            site.member,
            &reply_path,
            &request.fields(&site, room.room, room.thread, room.request),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    write(
        "send-removed.json",
        &json!({"status": status.as_u16(), "body": body}).to_string(),
    );
}

/// A query-string component, percent-encoded the way `encodeURIComponent` does.
fn urlencoding_component(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
