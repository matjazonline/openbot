//! `room_routes_`: every room route of 09R-P05-D1 D1.2 through the router, with who may reach it
//! (owner, member, a manager who cannot read, an outsider), and the D1.1 inventory's refusals of
//! desk-only routes for a room.
use super::*;

pub(super) async fn root_unit(d: &Deployment) -> Uuid {
    sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL")
        .bind(d.fixture.target.company.as_uuid())
        .fetch_one(d.p().pool())
        .await
        .unwrap()
}

/// The owner creates a room through `POST /ui/rooms`, the form the create page renders.
pub(super) async fn create_through_form(
    site: &Site,
    d: &Deployment,
    slug: &str,
    members: &[Uuid],
) -> Uuid {
    let mut fields = vec![
        ("name", format!("Room {slug}")),
        ("slug", slug.to_owned()),
        ("department_id", root_unit(d).await.to_string()),
    ];
    fields.extend(members.iter().map(|member| ("members", member.to_string())));
    let response = site
        .post(
            site.owner,
            &format!("/ui/rooms?company_id={}", site.company),
            &fields,
        )
        .await;
    let (status, body) = html_with_location(response).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    let prefix = "/ui/rooms/";
    let id = body
        .strip_prefix(prefix)
        .and_then(|rest| rest.split('?').next())
        .unwrap_or_else(|| panic!("a settings redirect: {body}"));
    id.parse().unwrap()
}

/// The status, and the redirect target when there is one or else the body.
pub(super) async fn html_with_location(response: Response) -> (StatusCode, String) {
    if let Some(location) = response.headers().get(header::LOCATION) {
        return (response.status(), location.to_str().unwrap().to_owned());
    }
    html(response).await
}

async fn status(response: Response) -> StatusCode {
    response.status()
}

async fn audit_kinds(d: &Deployment, room: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT transition_kind FROM department_administration_events \
         WHERE company_id = $1 AND channel_id = $2 ORDER BY created_at, id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_all(d.p().pool())
    .await
    .unwrap_or_default()
}

#[tokio::test]
async fn room_routes_settings_roster_actor_and_directory_follow_who_may_reach_them() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let assistant = super::agent_principal(&d, "assistant").await;
    let member = site.principal(&d, site.member).await;
    let outsider = site.principal(&d, site.outsider).await;
    let room = create_through_form(&site, &d, "routes", &[member, assistant]).await;
    let settings = format!("/ui/rooms/{room}?company_id={}", site.company);

    // The owner manages and reads: the settings page with the roster, its readiness, the actor
    // card, the read-only unit, the delete card and the way into the conversation.
    let body = page(site.get(site.owner, &settings, false).await).await;
    let main = between(&body, r#"data-room-settings=""#, "</main>");
    assert!(main.contains(&format!(r#"data-member="{member}""#)));
    assert!(main.contains(&format!(r#"data-member="{assistant}""#)));
    assert!(
        main.contains("data-readiness="),
        "the agent's readiness is shown"
    );
    assert!(main.contains("data-room-unit"));
    assert!(main.contains("A room stays in the department it was created in."));
    assert!(main.contains("data-room-actor"));
    assert!(main.contains(r#"data-submit="confirm-busy""#));
    assert!(main.contains("Open conversation"));
    // The admin manages the root but is on no roster: configuration only, no conversation.
    let body = page(site.get(site.admin, &settings, false).await).await;
    let main = between(&body, r#"data-room-settings=""#, "</main>");
    assert!(!main.contains("Open conversation"));
    // A member who manages nothing, and an outsider, find no such room.
    for user in [site.member, site.outsider] {
        assert_eq!(
            status(site.get(user, &settings, false).await).await,
            StatusCode::NOT_FOUND
        );
    }

    // The directory is for readers: the member finds the agent by handle; the admin and the
    // outsider get not found.
    let handle = super::handle_of(&d, assistant).await;
    let directory = format!(
        "/ui/rooms/{room}/members/directory?company_id={}&q={}",
        site.company,
        &handle[..3]
    );
    let body = page(site.get(site.member, &directory, true).await).await;
    assert!(
        body.contains(&format!(r#"data-principal="{assistant}""#)),
        "{body}"
    );
    assert!(body.contains(&format!("@{handle}")));
    for user in [site.admin, site.outsider] {
        assert_eq!(
            status(site.get(user, &directory, true).await).await,
            StatusCode::NOT_FOUND
        );
    }

    // Roster changes and the actor go through the settings routes, for managers only.
    let add = format!("/ui/rooms/{room}/members?company_id={}", site.company);
    assert_eq!(
        status(
            site.post(site.member, &add, &[("principal_id", outsider.to_string())])
                .await
        )
        .await,
        StatusCode::NOT_FOUND
    );
    let (code, location) = html_with_location(
        site.post(site.owner, &add, &[("principal_id", outsider.to_string())])
            .await,
    )
    .await;
    assert_eq!(
        (code, location.as_str()),
        (StatusCode::SEE_OTHER, settings.as_str())
    );
    let body = page(site.get(site.outsider, &directory, true).await).await;
    assert!(
        body.contains(&format!(r#"data-principal="{assistant}""#)),
        "the new member reads"
    );
    let remove = format!(
        "/ui/rooms/{room}/members/remove?company_id={}",
        site.company
    );
    let (code, _) = html_with_location(
        site.post(
            site.owner,
            &remove,
            &[("principal_id", outsider.to_string())],
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    assert_eq!(
        status(site.get(site.outsider, &directory, true).await).await,
        StatusCode::NOT_FOUND
    );
    let actor = format!("/ui/rooms/{room}/actor?company_id={}", site.company);
    let (code, _) = html_with_location(
        site.post(site.owner, &actor, &[("run_as", site.owner.to_string())])
            .await,
    )
    .await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    let save = format!("/ui/rooms/{room}/settings?company_id={}", site.company);
    let (code, _) = html_with_location(
        site.post(
            site.owner,
            &save,
            &[
                ("name", "Renamed room".to_owned()),
                ("slug", "routes".to_owned()),
                ("enabled", "true".to_owned()),
            ],
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    let body = page(site.get(site.owner, &settings, false).await).await;
    assert!(body.contains("Renamed room"));
    // A refused setting re-renders the page with the reason, not an error page; removing
    // someone who is not a member is not found.
    let body = page(
        site.post(
            site.owner,
            &save,
            &[
                ("name", "Renamed room".to_owned()),
                ("slug", "Not A Slug!".to_owned()),
            ],
        )
        .await,
    )
    .await;
    assert!(body.contains(r#"data-room-settings=""#), "{body}");
    assert!(
        body.contains("Settings: Invalid room address &#39;not-a-slug!&#39;: use lowercase"),
        "the refusal names the setting in room words: {}",
        between(&body, "Settings:", "<")
    );
    // What the person typed is quoted as typed, "desk" included (09R-P05-B1-R1-F5).
    let body = page(
        site.post(
            site.owner,
            &save,
            &[
                ("name", "Renamed room".to_owned()),
                ("slug", "Help_Desk".to_owned()),
            ],
        )
        .await,
    )
    .await;
    assert!(
        body.contains("Settings: Invalid room address &#39;help_desk&#39;: use lowercase"),
        "{}",
        between(&body, "Settings:", "<")
    );
    site.web
        .channels
        .create_channel(
            site.owner,
            site.company,
            crate::application::ports::channel::ChannelWrite {
                name: "Help desk".into(),
                slug: "help-desk".into(),
                enabled: true,
                ..Default::default()
            },
            false,
        )
        .await
        .unwrap();
    let body = page(
        site.post(
            site.owner,
            &save,
            &[
                ("name", "Renamed room".to_owned()),
                ("slug", "help-desk".to_owned()),
            ],
        )
        .await,
    )
    .await;
    assert!(
        body.contains(
            "Address &#39;help-desk&#39; is already in use by a desk, room, person or agent in this company."
        ),
        "{}",
        between(&body, "Settings:", "<")
    );
    assert_eq!(
        status(
            site.post(
                site.owner,
                &remove,
                &[("principal_id", Uuid::new_v4().to_string())]
            )
            .await
        )
        .await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        audit_kinds(&d, room).await.first().map(String::as_str),
        Some("room_created")
    );

    // The rooms list groups by unit; the admin sees the room as configuration only.
    let list = format!("/ui/rooms?company_id={}", site.company);
    let body = page(site.get(site.admin, &list, false).await).await;
    assert!(body.contains("Renamed room"));
    assert!(body.contains("data-config-only"));
    let body = page(site.get(site.member, &list, false).await).await;
    assert!(body.contains("Renamed room"));
    assert!(!body.contains("data-config-only"));
    let body = page(site.get(site.outsider, &list, false).await).await;
    assert!(!body.contains("Renamed room"));
}

#[tokio::test]
async fn room_routes_deletion_from_settings_and_the_older_route_is_audited_and_outsiders_find_nothing()
 {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let first = create_through_form(&site, &d, "gone-one", &[member]).await;
    let second = create_through_form(&site, &d, "gone-two", &[member]).await;

    // A room with a thread is kept: the settings page says so in room words and nothing is
    // deleted (09R-P05-D1-R4-S1 item 1, 09R-P05-B1-R1-S1 item 6).
    let kept = create_through_form(&site, &d, "kept", &[member]).await;
    ask(&d, kept, &[], "history worth keeping").await;
    let body = page(
        site.post(
            site.owner,
            &format!("/ui/rooms/{kept}/delete?company_id={}", site.company),
            &[],
        )
        .await,
    )
    .await;
    assert!(
        body.contains(
            "This room has retained conversations or workflow configuration and cannot be deleted"
        ),
        "{body}"
    );
    assert!(body.contains(r#"data-room-settings=""#), "{body}");
    assert!(
        !audit_kinds(&d, kept)
            .await
            .contains(&"room_deleted".to_owned())
    );

    let delete = format!("/ui/rooms/{first}/delete?company_id={}", site.company);
    for user in [site.outsider, site.member] {
        assert_eq!(
            status(site.post(user, &delete, &[]).await).await,
            StatusCode::NOT_FOUND
        );
    }
    let (code, location) = html_with_location(site.post(site.owner, &delete, &[]).await).await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    assert_eq!(location, format!("/ui/rooms?company_id={}", site.company));
    assert!(
        audit_kinds(&d, first)
            .await
            .contains(&"room_deleted".to_owned())
    );

    // The older `DELETE` route reaches the same `delete_channel` for a room [R3-F1].
    let older = format!("/companies/{}/channels/{second}", site.company);
    let request = |user| {
        site.send(
            user,
            Request::builder()
                .method(Method::DELETE)
                .uri(&older)
                .header("HX-Request", "true")
                .body(Body::empty())
                .unwrap(),
        )
    };
    let refused = request(site.outsider).await.status();
    assert!(
        refused == StatusCode::NOT_FOUND || refused == StatusCode::FORBIDDEN,
        "{refused}"
    );
    let deleted = request(site.owner).await.status();
    assert!(
        deleted.is_success() || deleted.is_redirection(),
        "{deleted}"
    );
    assert!(
        audit_kinds(&d, second)
            .await
            .contains(&"room_deleted".to_owned())
    );
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM channels WHERE id = ANY($1)")
        .bind(vec![first, second])
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn room_routes_desk_only_routes_refuse_a_room() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let room = create_through_form(&site, &d, "inventory", &[member]).await;
    let company = site.company;
    let pointer = format!("This is a room; its settings are at /ui/rooms/{room}.");

    // The older desk edit form, its save and the simulator (D1.1).
    for path in [
        format!("/companies/{company}/channels/{room}/edit"),
        format!("/companies/{company}/channels/{room}/simulate"),
    ] {
        let (code, body) = html(site.get(site.owner, &path, true).await).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{path}: {body}");
        assert!(body.contains(&pointer), "{path}: {body}");
    }
    let put = site
        .send(
            site.owner,
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/companies/{company}/channels/{room}"))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("HX-Request", "true")
                .body(Body::from("name=Taken&slug=inventory&enabled=true"))
                .unwrap(),
        )
        .await;
    let (code, body) = html(put).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains(&pointer));
    // The desk workspace neither lists nor opens it.
    let body = page(
        site.get(
            site.owner,
            &format!("/ui/channels?company_id={company}"),
            false,
        )
        .await,
    )
    .await;
    assert!(
        !body.contains("Room inventory"),
        "the desks list has no rooms"
    );
    // A room id on the workspace URL opens no room pane; the room's own pane route refuses it.
    let body = page(
        site.get(
            site.owner,
            &format!("/ui/channels?company_id={company}&channel_id={room}"),
            false,
        )
        .await,
    )
    .await;
    assert!(!body.contains("Room inventory"));
    let (code, body) = html(
        site.get(
            site.owner,
            &format!("/ui/channels/{room}?company_id={company}"),
            true,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains(&pointer), "{body}");
    // Running locally is for desks.
    let (code, body) = html(
        site.get(
            site.owner,
            &format!("/ui/companies/{company}/local-agents?channel={room}"),
            false,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("Running locally is for desks"), "{body}");
    // A schedule cannot be saved on a room.
    let refused = site
        .web
        .schedules
        .create_schedule(
            site.owner,
            company,
            room,
            crate::entities::schedule::ScheduleWrite {
                name: "Nightly".into(),
                schedule_type: crate::entities::schedule::ScheduleType::Interval,
                interval_seconds: Some(3600),
                scheduled_at: None,
                timezone: crate::entities::schedule::ScheduleTimezone::utc(),
                binding_id: Uuid::new_v4(),
                enabled: true,
            },
        )
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("A room has no workflow to run on a schedule."),
        "{refused}"
    );
}

#[tokio::test]
async fn room_routes_list_filter_create_form_and_settings_refusals() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let company = site.company;
    // The create form lists the people and agents who may join.
    let body = page(
        site.get(
            site.owner,
            &format!("/ui/rooms/new?company_id={company}"),
            false,
        )
        .await,
    )
    .await;
    assert!(body.contains("New Room"));
    assert!(
        body.contains(&format!(r#"name="members" value="{member}""#)),
        "{body}"
    );
    assert!(body.contains(r#"name="department_id""#));

    // Rooms group by unit and filter by a unit's subtree.
    let sales = d.p().test_unit(company, "sales").await;
    let root_room = create_through_form(&site, &d, "lobby", &[member]).await;
    let mut fields = vec![
        ("name", "Room deals".to_owned()),
        ("slug", "deals".to_owned()),
        ("department_id", sales.to_string()),
        ("members", member.to_string()),
    ];
    let (code, _) = html_with_location(
        site.post(
            site.owner,
            &format!("/ui/rooms?company_id={company}"),
            &fields,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    let list = |filter: Uuid| format!("/ui/rooms?company_id={company}&department_id={filter}");
    let body = page(site.get(site.owner, &list(sales), false).await).await;
    assert!(
        body.contains("Room deals") && !body.contains("Room lobby"),
        "{body}"
    );
    let body = page(
        site.get(site.owner, &list(root_unit(&d).await), false)
            .await,
    )
    .await;
    assert!(
        body.contains("Room deals") && body.contains("Room lobby"),
        "the root's subtree"
    );
    // A goal unit is a filter option too, and selects the rooms of the units under it.
    let goal: Uuid = sqlx::query_scalar(
        "INSERT INTO departments (id, company_id, parent_id, name, slug, kind, created_by) \
         VALUES (gen_random_uuid(), $1, $2, 'Launch', 'launch', 'goal', \
         '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}') RETURNING id",
    )
    .bind(company)
    .bind(root_unit(&d).await)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let team = d.p().test_unit(company, "team").await;
    sqlx::query("UPDATE departments SET parent_id = $3 WHERE company_id = $1 AND id = $2")
        .bind(company)
        .bind(team)
        .bind(goal)
        .execute(d.p().pool())
        .await
        .unwrap();
    fields[0].1 = "Room launch".to_owned();
    fields[1].1 = "launchroom".to_owned();
    fields[2].1 = team.to_string();
    let (code, _) = html_with_location(
        site.post(
            site.owner,
            &format!("/ui/rooms?company_id={company}"),
            &fields,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    let body = page(site.get(site.owner, &list(goal), false).await).await;
    assert!(
        body.contains(&format!(r#"<option value="{goal}" selected>"#)),
        "{body}"
    );
    let rooms = between(&body, "data-room-list", "</main>");
    assert!(
        rooms.contains("Room launch")
            && !rooms.contains("Room deals")
            && !rooms.contains("Room lobby"),
        "the goal's subtree: {rooms}"
    );

    // A run-as the caller may not choose re-renders the settings with the reason.
    let actor = format!("/ui/rooms/{root_room}/actor?company_id={company}");
    let body = page(
        site.post(site.admin, &actor, &[("run_as", site.owner.to_string())])
            .await,
    )
    .await;
    assert!(body.contains(r#"data-room-settings=""#), "{body}");
    assert!(body.contains("Automation actor:"), "{body}");

    // A room of an archived department carries the badge, and a roster change is refused with
    // the archive named.
    fields.clear();
    let deals: Uuid = sqlx::query_scalar(
        "SELECT id FROM channels WHERE company_id = $1 AND kind = 'room' AND department_id = $2",
    )
    .bind(company)
    .bind(sales)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    site.web
        .departments
        .archive_department(
            site.owner,
            company,
            crate::entities::department::DepartmentId::new(sales),
            crate::application::ports::department::OpenWork::Refuse,
        )
        .await
        .unwrap();
    let settings = format!("/ui/rooms/{deals}?company_id={company}");
    let body = page(site.get(site.owner, &settings, false).await).await;
    assert!(body.contains("data-room-archived"), "{body}");
    let outsider = site.principal(&d, site.outsider).await;
    let body = page(
        site.post(
            site.owner,
            &format!("/ui/rooms/{deals}/members?company_id={company}"),
            &[("principal_id", outsider.to_string())],
        )
        .await,
    )
    .await;
    assert!(
        body.contains("Members: the room&#39;s department is archived"),
        "{}",
        between(&body, r#"role="alert""#, "</")
    );
}

/// The composer request the browser test makes (09R-P05-D1 D1.6, C003 item 3): a reply to a
/// message, with a line break and a multi-byte character before the mention, whose span is the
/// UTF-8 byte range of `@handle` in `text_body` exactly as htmx urlencodes it (LF, unnormalised).
pub(super) struct ComposerRequest {
    pub(super) text_body: String,
    pub(super) mentions: Value,
    pub(super) handle: String,
}

impl ComposerRequest {
    pub(super) fn new(handle: &str, principal: Uuid) -> Self {
        let before = "Line one\nPrix é ";
        let text_body = format!("{before}@{handle} thanks");
        let start = before.len();
        let end = start + 1 + handle.len();
        assert_eq!(
            &text_body.as_bytes()[start..end],
            format!("@{handle}").as_bytes()
        );
        Self {
            text_body,
            mentions: json!([{"start": start, "end": end, "principal": principal}]),
            handle: handle.to_owned(),
        }
    }

    pub(super) fn fields(
        &self,
        site: &Site,
        room: Uuid,
        thread: Uuid,
        reply_to: Uuid,
    ) -> Vec<(&'static str, String)> {
        vec![
            ("company_id", site.company.to_string()),
            ("channel_id", room.to_string()),
            ("thread_id", thread.to_string()),
            ("reply_to_message_id", reply_to.to_string()),
            ("text_body", self.text_body.clone()),
            ("mentions", self.mentions.to_string()),
        ]
    }
}

/// A room with the owner, the member (the browser's user), the assistant and a helper agent, and
/// a thread the owner opened.
pub(super) struct ComposerRoom {
    pub(super) room: Uuid,
    pub(super) thread: Uuid,
    pub(super) request: Uuid,
    pub(super) helper: Uuid,
}

pub(super) async fn composer_room(d: &Deployment, site: &Site) -> ComposerRoom {
    let idle = crate::services::test_support::scripted_scenario(vec![]).await;
    Box::pin(super::scripted_agent(d, "helper", &idle.base_url)).await;
    let (assistant, helper, owner) = (
        super::agent_principal(d, "assistant").await,
        super::agent_principal(d, "helper").await,
        super::owner_principal(d).await,
    );
    let member = site.principal(d, site.member).await;
    let room = super::open_room(d, "composer", &[owner, member, assistant, helper]).await;
    let (thread, request) = super::ask(d, room, &[], "Shall we start?").await;
    ComposerRoom {
        room,
        thread,
        request,
        helper,
    }
}

#[tokio::test]
async fn room_routes_the_browser_composers_request_is_accepted() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let room = composer_room(&d, &site).await;
    let handle = super::handle_of(&d, room.helper).await;
    let request = ComposerRequest::new(&handle, room.helper);
    let (code, body) = html(
        site.post(
            site.member,
            &format!(
                "/ui/reply?company_id={}&channel_id={}",
                site.company, room.room
            ),
            &request.fields(&site, room.room, room.thread, room.request),
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (stored, addressed): (String, Vec<Uuid>) = sqlx::query_as(
        "SELECT message.clean_text_body, ARRAY(SELECT addressee.principal_id FROM room_message_addressees AS addressee \
           WHERE addressee.company_id = message.company_id AND addressee.message_id = message.id \
             AND addressee.reason = 'mention') \
         FROM messages AS message JOIN thread_messages AS association \
           ON association.company_id = message.company_id AND association.message_id = message.id \
         WHERE message.company_id = $1 AND association.thread_id = $2 AND message.role <> 'agent' \
         ORDER BY message.created_at DESC LIMIT 1",
    )
    .bind(site.company)
    .bind(room.thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(stored, request.text_body, "stored exactly as sent");
    assert_eq!(
        addressed,
        vec![room.helper],
        "the span addressed the helper"
    );
}

/// `src/adapters/http/AGENTS.md` (09R-P05-B1-R1-F4): every new room route, given a valid room or
/// thread of another company, finds nothing, under the caller's own company and under the other
/// one, and changes nothing.
#[tokio::test]
async fn room_routes_another_companys_room_and_thread_are_not_found_and_unchanged() {
    use crate::application::ports::channel::{ChannelWrite, RoomCreate};
    use crate::entities::transport::PrincipalId;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let theirs = create_through_form(&site, &d, "theirs", &[member]).await;
    let (thread, _) = ask(&d, theirs, &[], "private to company A").await;

    // A second company, owned by someone who is not in the first.
    let pool = d.p().pool();
    let stranger = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, username, email) VALUES ($1, $2, $3)")
        .bind(stranger)
        .bind(format!("stranger-{}", stranger.simple()))
        .bind(format!("stranger-{}@example.com", stranger.simple()))
        .execute(pool)
        .await
        .unwrap();
    let other = Uuid::new_v4();
    crate::adapters::persistence::test_support::insert_company_with_owner(
        pool,
        other,
        "Other company",
        "other-company",
        stranger,
    )
    .await;
    let other_root = d.p().test_root_unit(other).await;
    let stranger_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(other)
            .bind(stranger)
            .fetch_one(pool)
            .await
            .unwrap();
    let mine = site
        .web
        .channels
        .create_room(
            stranger,
            other,
            RoomCreate {
                settings: ChannelWrite {
                    name: "Room mine".into(),
                    slug: "mine".into(),
                    enabled: true,
                    department_id: Some(crate::entities::department::DepartmentId::new(other_root)),
                    ..Default::default()
                },
                members: vec![PrincipalId::new(stranger_principal)],
            },
        )
        .await
        .unwrap()
        .id;

    let before: (String, i64) = sqlx::query_as(
        "SELECT channel.name, (SELECT count(*) FROM room_members AS member \
           WHERE member.company_id = channel.company_id AND member.channel_id = channel.id) \
         FROM channels AS channel WHERE channel.id = $1",
    )
    .bind(theirs)
    .fetch_one(pool)
    .await
    .unwrap();
    let audited = audit_kinds(&d, theirs).await;
    for company in [other, site.company] {
        let base = format!("/ui/rooms/{theirs}");
        let query = format!("company_id={company}");
        for path in [
            format!("{base}?{query}"),
            format!("{base}/members/directory?{query}&q=a"),
        ] {
            assert_eq!(
                status(site.get(stranger, &path, false).await).await,
                StatusCode::NOT_FOUND,
                "GET {path}"
            );
        }
        let posts: [(&str, Vec<(&'static str, String)>); 5] = [
            (
                "settings",
                vec![
                    ("name", "Taken over".to_owned()),
                    ("slug", "taken".to_owned()),
                ],
            ),
            (
                "members",
                vec![("principal_id", stranger_principal.to_string())],
            ),
            ("members/remove", vec![("principal_id", member.to_string())]),
            ("actor", vec![("run_as", stranger.to_string())]),
            ("delete", Vec::new()),
        ];
        for (action, fields) in posts {
            let path = format!("{base}/{action}?{query}");
            assert_eq!(
                status(site.post(stranger, &path, &fields).await).await,
                StatusCode::NOT_FOUND,
                "POST {path}"
            );
        }
        // Pause and resume: company A's room and thread, and A's thread under B's own room.
        for room in [theirs, mine] {
            for action in ["pause", "resume"] {
                let path = format!("/ui/rooms/{room}/threads/{thread}/{action}");
                assert_eq!(
                    status(
                        site.post(stranger, &path, &[("company_id", company.to_string())])
                            .await
                    )
                    .await,
                    StatusCode::NOT_FOUND,
                    "POST {path} under {company}"
                );
            }
        }
    }
    let after: (String, i64) = sqlx::query_as(
        "SELECT channel.name, (SELECT count(*) FROM room_members AS member \
           WHERE member.company_id = channel.company_id AND member.channel_id = channel.id) \
         FROM channels AS channel WHERE channel.id = $1",
    )
    .bind(theirs)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(before, after, "company A's room is unchanged");
    let paused: i64 =
        sqlx::query_scalar("SELECT count(*) FROM room_threads WHERE thread_id = $1 AND paused")
            .bind(thread)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(paused, 0, "the thread was not paused");
    assert_eq!(
        audit_kinds(&d, theirs).await,
        audited,
        "no administration event"
    );
}

/// Creating a room with an approving agent (such as Agent Builder, whose direct workflow requires
/// `approvers` in its parameter schema) copies its direct binding's parameters onto the room
/// member binding on initial creation and on re-addition rather than failing with 500.
#[tokio::test]
async fn room_routes_approving_agent_joins_creates_and_rejoins_with_direct_params() {
    use crate::application::use_cases::builtin_agent_library::{
        BuiltinAgentLibraryPersistence, agent_builder_definition,
    };
    use crate::application::workflow::templates::APPROVERS;

    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let p = d.p();
    let company = d.fixture.target.company;
    BuiltinAgentLibraryPersistence::ensure_library_agent(p, agent_builder_definition())
        .await
        .unwrap();
    let library: Uuid = sqlx::query_scalar(
        "SELECT id FROM agents WHERE company_id IS NULL AND slug = 'agent-builder'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    let root = root_unit(&d).await;
    let mut copied = agent_builder_definition().write;
    copied.tool_bindings = None;
    copied.provider = Some(SCRIPTED_PROVIDER.into());
    copied.model = Some(SCRIPTED_MODEL.into());
    let agent = Box::pin(
        crate::adapters::persistence::test_support::company_agents(p).copy_from_library(
            d.fixture.target.actor,
            company,
            library,
            copied,
            Some(crate::application::use_cases::agent::AgentPlacement {
                department: crate::entities::department::DepartmentId::new(root),
                role: None,
            }),
        ),
    )
    .await
    .unwrap()
    .agent;
    let (builder_principal, direct_params): (Uuid, Value) = sqlx::query_as(
        "SELECT principal.id, revision.params FROM workflow_bindings AS binding \
         JOIN principals AS principal ON principal.company_id = binding.company_id \
           AND principal.id = binding.principal_id \
         JOIN workflow_binding_revisions AS revision ON revision.company_id = binding.company_id \
           AND revision.binding_id = binding.id AND revision.revision = binding.configuration_revision \
         WHERE principal.agent_id = $1",
    )
    .bind(agent.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(
        direct_params.get(APPROVERS).is_some(),
        "direct binding requires approvers: {direct_params}"
    );
    let owner = site.principal(&d, site.owner).await;

    // Create the room via POST /ui/rooms?company_id=... with the approving agent selected.
    let room = create_through_form(&site, &d, "builder-room", &[owner, builder_principal]).await;

    // Settings, list, and mailbox conversation pages all open cleanly and show the agent ready.
    let settings = format!("/ui/rooms/{room}?company_id={}", site.company);
    let body = page(site.get(site.owner, &settings, false).await).await;
    let main = between(&body, r#"data-room-settings=""#, "</main>");
    assert!(main.contains(&format!(r#"data-member="{builder_principal}""#)));
    assert!(main.contains(r#"data-readiness="ready""#));

    let list_body = page(
        site.get(
            site.owner,
            &format!("/ui/rooms?company_id={}", site.company),
            false,
        )
        .await,
    )
    .await;
    assert!(list_body.contains(&format!(r#"data-room="{room}""#)));

    let conversation = site
        .get(
            site.owner,
            &format!("/ui?company_id={}&channel_id={room}", site.company),
            false,
        )
        .await;
    assert_eq!(conversation.status(), StatusCode::OK);

    let room_params = || async {
        sqlx::query_scalar::<_, Value>(
            "SELECT revision.params FROM workflow_bindings AS binding \
             JOIN workflow_binding_revisions AS revision \
               ON revision.company_id = binding.company_id \
              AND revision.binding_id = binding.id \
              AND revision.revision = binding.configuration_revision \
             WHERE binding.company_id = $1 AND binding.channel_id = $2 \
               AND binding.member_principal_id = $3 AND binding.active",
        )
        .bind(site.company)
        .bind(room)
        .bind(builder_principal)
        .fetch_one(p.pool())
        .await
        .unwrap()
    };
    assert_eq!(room_params().await, direct_params);

    // Removing and re-adding the agent re-provisions its room binding with its direct params.
    let remove = format!(
        "/ui/rooms/{room}/members/remove?company_id={}",
        site.company
    );
    let (code, loc) = html_with_location(
        site.post(
            site.owner,
            &remove,
            &[("principal_id", builder_principal.to_string())],
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::SEE_OTHER, "{loc}");

    let add = format!("/ui/rooms/{room}/members?company_id={}", site.company);
    let (code, loc) = html_with_location(
        site.post(
            site.owner,
            &add,
            &[("principal_id", builder_principal.to_string())],
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::SEE_OTHER, "{loc}");
    assert_eq!(room_params().await, direct_params);

    // fix-review 4.1: the room copy follows every later write to the direct binding, through the
    // same `save_binding` every binding writer uses. A changed approver list reaches the room at
    // a new revision, and deactivating the direct binding deactivates the room's.
    use crate::application::workflow::lifecycle::{
        BindingLifecycle, BindingTarget, StatedConfiguration, prepared_configuration,
        provisioned_activation,
    };
    let direct_id: Uuid = sqlx::query_scalar(
        "SELECT binding.id FROM workflow_bindings AS binding \
         JOIN principals AS principal ON principal.company_id = binding.company_id \
           AND principal.id = binding.principal_id \
         WHERE principal.agent_id = $1",
    )
    .bind(agent.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let direct_id = WorkflowBindingId::new(direct_id);
    let owner_actor = WorkflowActor::authenticated(site.owner).unwrap();
    let room_revision = || async {
        sqlx::query_as::<_, (i64, bool)>(
            "SELECT configuration_revision, active FROM workflow_bindings \
             WHERE company_id = $1 AND channel_id = $2 AND member_principal_id = $3",
        )
        .bind(site.company)
        .bind(room)
        .bind(builder_principal)
        .fetch_one(p.pool())
        .await
        .unwrap()
    };
    let (revision_before, _) = room_revision().await;
    let current = p.binding(company, direct_id).await.unwrap().unwrap();
    let mut changed = direct_params.clone();
    changed[APPROVERS] =
        json!([{"kind": "principal", "id": site.principal(&d, site.member).await.to_string()}]);
    assert_ne!(changed, direct_params);
    let reconfigure = prepared_configuration(
        BindingTarget {
            company,
            actor: owner_actor,
            binding: direct_id,
        },
        current.association,
        Some(&current),
        current.configuration.bundle().clone(),
        StatedConfiguration {
            params: changed.clone(),
            resources: None,
            run_as: current.configuration.run_as(),
            message_trigger: current.configuration.message_trigger(),
        },
    )
    .unwrap();
    p.save_binding(reconfigure).await.unwrap();
    assert_eq!(
        room_params().await,
        changed,
        "the room follows the new approvers"
    );
    let (revision_after, active) = room_revision().await;
    assert_eq!(revision_after, revision_before + 1);
    assert!(active);

    let current = p.binding(company, direct_id).await.unwrap().unwrap();
    p.save_binding(provisioned_activation(owner_actor, &current, false).unwrap())
        .await
        .unwrap();
    let (_, active) = room_revision().await;
    assert!(
        !active,
        "deactivating the direct binding deactivates the room's"
    );

    let current = p.binding(company, direct_id).await.unwrap().unwrap();
    p.save_binding(provisioned_activation(owner_actor, &current, true).unwrap())
        .await
        .unwrap();
    let (_, active) = room_revision().await;
    assert!(active, "reactivating it reactivates the room's");
}
