//! `room_api_`: the rooms JSON API of gate 09R-P05-D2 r4 D2.1 through the router — who may reach
//! each route (owner, member, a manager who cannot read, an outsider, another company), its
//! bounds, and the addressed message's idempotency key.
use super::*;

async fn json(response: Response) -> (StatusCode, serde_json::Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, value)
}

/// A JSON request as an API client sends it, with an optional `Idempotency-Key`.
async fn call(
    site: &Site,
    user: Uuid,
    method: Method,
    path: &str,
    body: Option<serde_json::Value>,
    key: Option<&str>,
) -> Response {
    call_raw(
        site,
        user,
        method,
        path,
        body.map(|body| body.to_string()).unwrap_or_default(),
        key,
    )
    .await
}

async fn call_raw(
    site: &Site,
    user: Uuid,
    method: Method,
    path: &str,
    body: String,
    key: Option<&str>,
) -> Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key);
    }
    site.send(user, request.body(Body::from(body)).unwrap())
        .await
}

async fn room_messages(d: &Deployment, room: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages WHERE company_id = $1 AND channel_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// The owner creates a room with `members` through the API.
async fn api_room(site: &Site, d: &Deployment, slug: &str, members: &[Uuid]) -> Uuid {
    let (code, body) = json(
        call(
            site,
            site.owner,
            Method::POST,
            &format!("/api/companies/{}/rooms", site.company),
            Some(json!({
                "name": format!("Room {slug}"),
                "slug": slug,
                "department_id": super::routes::root_unit(d).await,
                "members": members,
            })),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "{body}");
    assert_eq!(body["kind"], "room");
    body["id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn room_api_routes_follow_who_may_reach_them_and_their_bounds() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let assistant = super::super::agent_principal(&d, "assistant").await;
    let member = site.principal(&d, site.member).await;
    let outsider = site.principal(&d, site.outsider).await;
    let company = site.company;
    let room = api_room(&site, &d, "api-room", &[member, assistant]).await;

    // The list: the owner manages and reads it; the admin manages it without reading; an
    // outsider does not see it.
    let rooms = format!("/api/companies/{company}/rooms");
    let (code, list) = json(call(&site, site.owner, Method::GET, &rooms, None, None).await).await;
    assert_eq!(code, StatusCode::OK);
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["room"]["id"] == room.to_string())
        .unwrap()
        .clone();
    assert_eq!(
        (
            row["managed"].clone(),
            row["readable"].clone(),
            row["members"].clone()
        ),
        (json!(true), json!(true), json!(2))
    );
    let (_, list) = json(call(&site, site.outsider, Method::GET, &rooms, None, None).await).await;
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .all(|row| row["room"]["id"] != room.to_string()),
        "{list}"
    );

    // The roster: readers and the managing admin see it (configuration, as the settings page
    // shows it); an outsider and another company's path find nothing.
    let members = format!("/api/companies/{company}/rooms/{room}/members");
    for user in [site.member, site.admin] {
        let (code, roster) = json(call(&site, user, Method::GET, &members, None, None).await).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(roster.as_array().unwrap().len(), 2);
    }
    assert_eq!(
        call(&site, site.outsider, Method::GET, &members, None, None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let foreign = format!("/api/companies/{}/rooms/{room}/members", Uuid::new_v4());
    assert_eq!(
        call(&site, site.owner, Method::GET, &foreign, None, None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    // The owner of another company, signed in, on this company's paths: nothing found, and their
    // post stores nothing (09R-C007 item 2).
    let elsewhere = Uuid::new_v4();
    sqlx::query("INSERT INTO users (id, username, email) VALUES ($1, $2, $3)")
        .bind(elsewhere)
        .bind(format!("elsewhere-{}", elsewhere.simple()))
        .bind(format!("elsewhere-{}@example.com", elsewhere.simple()))
        .execute(d.p().pool())
        .await
        .unwrap();
    crate::adapters::persistence::test_support::insert_company_with_owner(
        d.p().pool(),
        Uuid::new_v4(),
        "Elsewhere",
        &format!("elsewhere-{}", elsewhere.simple()),
        elsewhere,
    )
    .await;
    // The list is the rooms the caller reads or manages: empty, as for a company that does not
    // exist, so it tells them nothing.
    for listed in [company, Uuid::new_v4()] {
        let (code, list) = json(
            call(
                &site,
                elsewhere,
                Method::GET,
                &format!("/api/companies/{listed}/rooms"),
                None,
                None,
            )
            .await,
        )
        .await;
        assert_eq!((code, list), (StatusCode::OK, json!([])));
    }
    let messages = format!("/api/companies/{company}/rooms/{room}/messages");
    for (method, path, body) in [
        (Method::GET, members.clone(), None),
        (
            Method::POST,
            messages,
            Some(json!({"text_body": "from elsewhere"})),
        ),
    ] {
        let response = call(&site, elsewhere, method, &path, body, Some("elsewhere-1")).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(
        room_messages(&d, room).await,
        0,
        "nothing stored from elsewhere"
    );

    // Roster changes: the owner adds and removes; a member who manages nothing finds no room.
    let add = Some(json!({"principal_id": outsider}));
    assert_eq!(
        call(
            &site,
            site.member,
            Method::POST,
            &members,
            add.clone(),
            None
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&site, site.owner, Method::POST, &members, add, None)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &site,
            site.owner,
            Method::DELETE,
            &format!("{members}/{outsider}"),
            None,
            None
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );

    // Bounds: more than 64 members, unknown fields, discussion limits.
    let crowd: Vec<Uuid> = (0..65).map(|_| Uuid::new_v4()).collect();
    let (code, _) = json(
        call(
            &site,
            site.owner,
            Method::POST,
            &rooms,
            Some(json!({"name": "Crowd", "department_id": super::routes::root_unit(&d).await, "members": crowd})),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let posted = json(
        call(
            &site,
            site.member,
            Method::POST,
            &format!("/api/companies/{company}/rooms/{room}/messages"),
            Some(json!({"text_body": "Opening"})),
            Some("open-1"),
        )
        .await,
    )
    .await;
    assert_eq!(posted.0, StatusCode::CREATED, "{}", posted.1);
    let thread = posted.1["thread_id"].as_str().unwrap();
    let discussions = format!("/api/companies/{company}/rooms/{room}/threads/{thread}/discussions");
    for (query, expected) in [
        ("", StatusCode::OK),
        ("?limit=50", StatusCode::OK),
        ("?limit=0", StatusCode::BAD_REQUEST),
        ("?limit=51", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(
            call(
                &site,
                site.member,
                Method::GET,
                &format!("{discussions}{query}"),
                None,
                None
            )
            .await
            .status(),
            expected,
            "{query}"
        );
    }
    assert_eq!(
        call(&site, site.admin, Method::GET, &discussions, None, None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    // Pause and resume: the owner may; an outsider finds nothing.
    for action in ["pause", "resume"] {
        let path = format!("/api/companies/{company}/rooms/{room}/threads/{thread}/{action}");
        assert_eq!(
            call(&site, site.outsider, Method::POST, &path, None, None)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&site, site.owner, Method::POST, &path, None, None)
                .await
                .status(),
            StatusCode::NO_CONTENT,
            "{action}"
        );
    }

    // The generic endpoints: a room PUT without `add_3rd_party` succeeds and keeps the room
    // closed; listing a room's threads needs reading it; JSON channel create makes desks only.
    let channel = format!("/api/companies/{company}/channels/{room}");
    let (code, updated) = json(
        call(
            &site,
            site.owner,
            Method::PUT,
            &channel,
            Some(json!({"name": "Room renamed", "slug": "api-room"})),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{updated}");
    assert_eq!(updated["channel"]["add_3rd_party"], json!(false));
    assert_eq!(
        call(
            &site,
            site.admin,
            Method::GET,
            &format!("{channel}/threads"),
            None,
            None
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let (code, desk) = json(
        call(
            &site,
            site.owner,
            Method::POST,
            &format!("/api/companies/{company}/channels"),
            Some(json!({"name": "Plain desk", "slug": "plain-desk", "kind": "room"})),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "{desk}");
    assert_eq!(desk["channel"]["kind"], "desk");
}

#[tokio::test]
async fn room_api_messages_are_idempotent_by_key_and_bounded() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let assistant = super::super::agent_principal(&d, "assistant").await;
    let member = site.principal(&d, site.member).await;
    let room = api_room(&site, &d, "keyed", &[member, assistant]).await;
    let handle = super::super::handle_of(&d, assistant).await;
    let messages = format!("/api/companies/{}/rooms/{room}/messages", site.company);
    let text = format!("@{handle} please look");
    let body = json!({
        "text_body": text,
        "mentions": [{"start": 0, "end": handle.len() + 1, "principal": assistant}],
    });
    let post = async |user: Uuid, body: serde_json::Value, key: &str| {
        json(call(&site, user, Method::POST, &messages, Some(body), Some(key)).await).await
    };

    let (code, first) = post(site.member, body.clone(), "k-1").await;
    assert_eq!(code, StatusCode::CREATED, "{first}");
    let (code, again) = post(site.member, body.clone(), "k-1").await;
    assert_eq!(code, StatusCode::OK, "a repeat answers 200");
    assert_eq!(again, first, "with the same ids");
    assert_eq!(room_messages(&d, room).await, 1, "one stored message");
    let thread = first["thread_id"].as_str().unwrap().to_string();

    // The same key with anything different is a conflict.
    for different in [
        json!({"text_body": "something else"}),
        json!({"text_body": text}),
        json!({"text_body": text, "mentions": body["mentions"], "thread_id": Uuid::new_v4()}),
        json!({"text_body": text, "mentions": body["mentions"], "reply_to_message_id": first["message_id"]}),
    ] {
        let (code, refused) = post(site.member, different.clone(), "k-1").await;
        assert_eq!(code, StatusCode::CONFLICT, "{different} {refused}");
    }
    // Naming the thread the first request opened is a reply into it, which the ingest stores
    // with the thread's reply subject: another message, so the key conflicts.
    let mut named = body.clone();
    named["thread_id"] = json!(thread);
    assert_eq!(
        post(site.member, named, "k-1").await.0,
        StatusCode::CONFLICT
    );
    // In that thread, a keyed reply repeats as itself.
    let reply = json!({"thread_id": thread, "text_body": "a follow-up"});
    let (code, threaded) = post(site.member, reply.clone(), "k-2").await;
    assert_eq!(code, StatusCode::CREATED, "{threaded}");
    assert_eq!(threaded["thread_id"], json!(thread));
    assert_eq!(
        post(site.member, reply, "k-2").await,
        (StatusCode::OK, threaded)
    );
    // Another caller's identical key is its own message.
    let (code, owner) = post(site.owner, body.clone(), "k-1").await;
    assert_eq!(code, StatusCode::CREATED);
    assert_ne!(owner["message_id"], first["message_id"]);

    // A replay is answered before preflight: with the mentioned agent gone it still repeats.
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        site.company,
        room,
        crate::application::ports::channel::RoomRosterChange::Remove(
            crate::entities::transport::PrincipalId::new(assistant),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        post(site.member, body.clone(), "k-1").await.0,
        StatusCode::OK
    );
    // A removed member's replay is not found, never the stored message.
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        site.company,
        room,
        crate::application::ports::channel::RoomRosterChange::Remove(
            crate::entities::transport::PrincipalId::new(member),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        post(site.member, body.clone(), "k-1").await.0,
        StatusCode::NOT_FOUND
    );
    // An outsider finds no room.
    assert_eq!(
        post(site.outsider, json!({"text_body": "hi"}), "k-9")
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // Bounds.
    let plain = json!({"text_body": "bounded"});
    for key in ["", &"k".repeat(129), "has space"] {
        assert_eq!(
            post(site.owner, plain.clone(), key).await.0,
            StatusCode::BAD_REQUEST,
            "{key:?}"
        );
    }
    assert_eq!(
        call(
            &site,
            site.owner,
            Method::POST,
            &messages,
            Some(plain.clone()),
            None
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST,
        "the key is required"
    );
    let seventeen: Vec<_> = (0..17)
        .map(|_| json!({"start": 0, "end": 1, "principal": Uuid::new_v4()}))
        .collect();
    assert_eq!(
        post(
            site.owner,
            json!({"text_body": "x", "mentions": seventeen}),
            "k-17"
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(
            site.owner,
            json!({"text_body": "x".repeat(65_537)}),
            "k-big"
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let oversized = json!({"text_body": "x".repeat(300 * 1024)}).to_string();
    assert_eq!(
        call_raw(
            &site,
            site.owner,
            Method::POST,
            &messages,
            oversized,
            Some("k-huge")
        )
        .await
        .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

/// Competing claimants on one key (AGENTS.md): the same body twice at once stores one message
/// and answers both with its ids; two bodies at once store one and refuse the other.
#[tokio::test]
async fn room_api_competing_requests_with_one_key_store_one_message() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let room = api_room(&site, &d, "racing-keys", &[member]).await;
    let messages = format!("/api/companies/{}/rooms/{room}/messages", site.company);
    for round in 0..5 {
        let key = format!("same-{round}");
        let body = json!({"text_body": format!("same body {round}")});
        let (a, b) = tokio::join!(
            call(
                &site,
                site.member,
                Method::POST,
                &messages,
                Some(body.clone()),
                Some(&key)
            ),
            call(
                &site,
                site.member,
                Method::POST,
                &messages,
                Some(body.clone()),
                Some(&key)
            ),
        );
        let ((code_a, a), (code_b, b)) = (json(a).await, json(b).await);
        assert!(
            code_a.is_success() && code_b.is_success(),
            "{code_a} {a} {code_b} {b}"
        );
        assert_eq!(a, b, "one message, both answers name it");
    }
    assert_eq!(room_messages(&d, room).await, 5);
    for round in 0..5 {
        let key = format!("split-{round}");
        let (a, b) = tokio::join!(
            call(
                &site,
                site.member,
                Method::POST,
                &messages,
                Some(json!({"text_body": format!("first {round}")})),
                Some(&key)
            ),
            call(
                &site,
                site.member,
                Method::POST,
                &messages,
                Some(json!({"text_body": format!("second {round}")})),
                Some(&key)
            ),
        );
        let mut codes = [a.status(), b.status()];
        codes.sort();
        assert_eq!(
            codes,
            [StatusCode::CREATED, StatusCode::CONFLICT],
            "round {round}"
        );
    }
    assert_eq!(room_messages(&d, room).await, 10);
}

/// 09R-P05-B2-R1-F1: the API compares a retry with what was submitted, and the author is never its
/// own addressee. A reply repeating a line already in the thread, one with a `>` line, and a
/// self-mention each answer 201 then 200 with one stored message. Since 09R-C006 an application
/// post is stored as written: none of them is shortened as quoted history.
#[tokio::test]
async fn room_api_a_repeated_line_a_quote_or_a_self_mention_repeats_as_itself_and_is_stored_as_written()
 {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let room = api_room(&site, &d, "shortened", &[member]).await;
    let me = super::super::handle_of(&d, member).await;
    let messages = format!("/api/companies/{}/rooms/{room}/messages", site.company);
    let post = async |body: serde_json::Value, key: &str| {
        json(
            call(
                &site,
                site.member,
                Method::POST,
                &messages,
                Some(body),
                Some(key),
            )
            .await,
        )
        .await
    };
    let (code, first) = post(json!({"text_body": "Thanks\nplease look"}), "s-1").await;
    assert_eq!(code, StatusCode::CREATED, "{first}");
    let thread = first["thread_id"].clone();
    let cases = [
        ("s-2", json!({"thread_id": thread, "text_body": "Thanks"})),
        (
            "s-3",
            json!({"thread_id": thread, "text_body": "> please look\nmy answer"}),
        ),
        (
            "s-4",
            json!({"thread_id": thread, "text_body": format!("@{me} note to self"),
                   "mentions": [{"start": 0, "end": me.len() + 1, "principal": member}]}),
        ),
    ];
    for (key, body) in cases {
        let (code, created) = post(body.clone(), key).await;
        assert_eq!(code, StatusCode::CREATED, "{key}: {created}");
        if key != "s-4" {
            // Email strips quoted history; an application post keeps every word (09R-C006).
            let stored: String = sqlx::query_scalar(
                "SELECT clean_text_body FROM messages WHERE company_id = $1 AND id = $2",
            )
            .bind(site.company)
            .bind(Uuid::parse_str(created["message_id"].as_str().unwrap()).unwrap())
            .fetch_one(d.p().pool())
            .await
            .unwrap();
            assert_eq!(
                stored,
                body["text_body"].as_str().unwrap(),
                "{key}: stored as written"
            );
        }
        assert_eq!(
            post(body, key).await,
            (StatusCode::OK, created),
            "{key} repeats"
        );
    }
    assert_eq!(
        room_messages(&d, room).await,
        4,
        "one stored message per key"
    );
}

/// 09R-P05-B2-R1-F4 (r4 D2.1 "across origins"): only the caller's own application post answers
/// as a replay. An email reusing an API post's Message-ID with other content is refused by the
/// ingest's own key deduplication and stores nothing; the API keeps answering its own message. An email that arrived first
/// with the Message-ID a key would produce makes that key a conflict, never the email's message.
#[tokio::test]
async fn room_api_an_email_carrying_an_api_message_id_is_never_a_replay() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let company = d.fixture.target.company.as_uuid();
    let (user, email) = verified_member(&d.fixture).await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(user)
        .execute(d.p().pool())
        .await
        .unwrap();
    let (member, emailer) = (
        site.principal(&d, site.member).await,
        site.principal(&d, user).await,
    );
    let room = api_room(&site, &d, "origins", &[member, emailer]).await;
    let messages = format!("/api/companies/{}/rooms/{room}/messages", site.company);
    let post = async |body: serde_json::Value, key: &str| {
        json(
            call(
                &site,
                site.member,
                Method::POST,
                &messages,
                Some(body),
                Some(key),
            )
            .await,
        )
        .await
    };
    let mail = async |message_id: &str, text: &str| {
        d.threads
            .ingest_test_email(RawInboundPayload {
                headers: Some(format!("Message-ID: {message_id}\n")),
                to: d.address("origins"),
                from: email.clone(),
                subject: Some("By email".into()),
                text: Some(text.into()),
                ..Default::default()
            })
            .await
    };

    // (a) API first, then an email carrying its Message-ID.
    let (code, first) = post(json!({"text_body": "from the api"}), "o-1").await;
    assert_eq!(code, StatusCode::CREATED, "{first}");
    let rfc: String = sqlx::query_scalar(
        "SELECT rfc_message_id FROM email_message_metadata WHERE company_id = $1 AND message_id = $2",
    )
    .bind(company)
    .bind(Uuid::parse_str(first["message_id"].as_str().unwrap()).unwrap())
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    // The ingest's own key deduplication refuses the email: the key already stores other content.
    let emailed = mail(&rfc, "from an email").await;
    assert!(
        matches!(&emailed, Err(AppError::Conflict(reason)) if reason.contains("different content")),
        "{emailed:?}"
    );
    assert_eq!(room_messages(&d, room).await, 1);
    assert_eq!(
        post(json!({"text_body": "from the api"}), "o-1").await,
        (StatusCode::OK, first),
        "the API still answers its own message"
    );

    // (b) An email first, with the Message-ID the key `o-2` would produce.
    let nonce = crate::use_cases::thread::room_api_nonce(company, room, site.member, "o-2");
    let domain = d.address("origins").split('@').nth(1).unwrap().to_string();
    let emailed = mail(&format!("<{nonce}@{domain}>"), "email first")
        .await
        .unwrap();
    assert!(emailed.accepted, "{:?}", emailed.rejection);
    assert_eq!(room_messages(&d, room).await, 2);
    let (code, refused) = post(json!({"text_body": "email first"}), "o-2").await;
    assert_eq!(code, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        room_messages(&d, room).await,
        2,
        "nothing stored under the key"
    );

    // (c) The caller's own email, with the Message-ID the key `o-3` would produce and the subject
    // and text the API then posts: author, subject, body and thread all match, so only the
    // application-post scope (09R-P05-B2-R1-F4) refuses the replay (09R-P05-B2-R2-F2).
    let own: String = sqlx::query_scalar(
        "UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1 RETURNING email",
    )
    .bind(site.member)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let nonce = crate::use_cases::thread::room_api_nonce(company, room, site.member, "o-3");
    let emailed = d
        .threads
        .ingest_test_email(RawInboundPayload {
            headers: Some(format!("Message-ID: <{nonce}@{domain}>\n")),
            to: d.address("origins"),
            from: own,
            subject: Some("Same words".into()),
            text: Some("the same words".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(emailed.accepted, "{:?}", emailed.rejection);
    assert_eq!(room_messages(&d, room).await, 3);
    let (code, refused) = post(
        json!({"subject": "Same words", "text_body": "the same words"}),
        "o-3",
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        room_messages(&d, room).await,
        3,
        "nothing stored under the key"
    );
}

/// 09R-P05-B2-R1-F6 item 2: every room route resolves a thread or message inside the room it
/// names. Another room's thread on pause, resume or a post, and a `reply_to` from another room's
/// thread, find nothing; its discussions list empty here; neither room gains a message.
#[tokio::test]
async fn room_api_a_sibling_rooms_thread_or_message_is_never_reached_through_this_room() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let assistant = super::super::agent_principal(&d, "assistant").await;
    let member = site.principal(&d, site.member).await;
    let company = site.company;
    let here = api_room(&site, &d, "here-room", &[member, assistant]).await;
    let there = api_room(&site, &d, "there-room", &[member, assistant]).await;
    let post = |room: Uuid, body: serde_json::Value, key: &'static str| {
        let site = &site;
        async move {
            json(
                call(
                    site,
                    site.member,
                    Method::POST,
                    &format!("/api/companies/{company}/rooms/{room}/messages"),
                    Some(body),
                    Some(key),
                )
                .await,
            )
            .await
        }
    };
    let handle = super::super::handle_of(&d, assistant).await;
    let (code, theirs) = post(
        there,
        json!({"text_body": format!("@{handle} over there"),
               "mentions": [{"start": 0, "end": handle.len() + 1, "principal": assistant}]}),
        "there-1",
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "{theirs}");
    let (code, ours) = post(here, json!({"text_body": "Over here"}), "here-1").await;
    assert_eq!(code, StatusCode::CREATED, "{ours}");
    let their_thread = theirs["thread_id"].as_str().unwrap();
    let their_message = theirs["message_id"].as_str().unwrap();
    let our_thread = ours["thread_id"].as_str().unwrap();

    for action in ["pause", "resume"] {
        let path = format!("/api/companies/{company}/rooms/{here}/threads/{their_thread}/{action}");
        assert_eq!(
            call(&site, site.owner, Method::POST, &path, None, None)
                .await
                .status(),
            StatusCode::NOT_FOUND,
            "{action}"
        );
    }
    // Discussions are read within the named room (the port's contract): their thread has one
    // there and none here.
    let discussions = |room: Uuid| {
        format!("/api/companies/{company}/rooms/{room}/threads/{their_thread}/discussions")
    };
    let (code, listed) = json(
        call(
            &site,
            site.member,
            Method::GET,
            &discussions(there),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
    let (code, listed) = json(
        call(
            &site,
            site.member,
            Method::GET,
            &discussions(here),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!((code, listed), (StatusCode::OK, json!([])));
    for (body, key) in [
        (
            json!({"thread_id": their_thread, "text_body": "Into their thread"}),
            "here-2",
        ),
        (
            json!({"thread_id": our_thread, "reply_to_message_id": their_message, "text_body": "Replying across"}),
            "here-3",
        ),
        (
            json!({"reply_to_message_id": their_message, "text_body": "Replying across"}),
            "here-4",
        ),
    ] {
        let (code, refused) = post(here, body.clone(), key).await;
        assert_eq!(code, StatusCode::NOT_FOUND, "{body} -> {refused}");
    }
    assert_eq!(room_messages(&d, here).await, 1);
    assert_eq!(room_messages(&d, there).await, 1);
}
