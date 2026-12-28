use super::*;

pub(super) async fn ui(app: &MeetingHttp, user: Uuid, path: &str) -> axum::response::Response {
    let cookie = app.sessions.cookie_for_test(user).await;
    let host = Url::parse(&app.config.public_base_url()).unwrap();
    app.router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .uri(path)
                .header("host", host.host_str().unwrap())
                .header("cookie", format!("{}={}", cookie.name(), cookie.value()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn ui_meetings_share_denies_foreign_desk_and_thread_for_completed_private_meeting() {
    use crate::{
        adapters::persistence::test_support::create_channel,
        application::ports::channel::ChannelWrite,
    };

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let (other, _) = f.sibling(MeetingProviderKind::Recall).await;
    let desk = super::publication_handoff::target(&f, "local-share")
        .await
        .channel_id
        .unwrap();
    let foreign_desk = create_channel(
        &f.store,
        other.as_uuid(),
        ChannelWrite {
            name: "Foreign share desk".into(),
            slug: "foreign-share-desk".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let foreign_thread = Uuid::new_v4();
    sqlx::query("INSERT INTO threads(id,company_id,channel_id,subject) VALUES ($1,$2,$3,$4)")
        .bind(foreign_thread)
        .bind(other.as_uuid())
        .bind(foreign_desk.id)
        .bind("Other company's valid thread")
        .execute(f.pool())
        .await
        .unwrap();

    let peer = Server::start([response(
        200,
        json!({"text":"Completed private share fixture","language":"en"}),
    )])
    .await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let id = meeting.session.as_uuid();
    let path = format!("/{id}/share");
    let snapshot = || async {
        sqlx::query_as::<_, (String, String, Option<Uuid>, Option<Uuid>, i64, i64, i64)>(
            "SELECT status,visibility,channel_id,thread_id,
                (SELECT count(*) FROM meeting_jobs WHERE meeting_session_id=$2 AND action='publish'),
                (SELECT count(*) FROM meeting_publications WHERE meeting_session_id=$2),
                (SELECT count(*) FROM meeting_audit WHERE meeting_session_id=$2)
             FROM meeting_sessions WHERE (company_id,id)=($1,$2)",
        )
        .bind(f.company.as_uuid())
        .bind(id)
        .fetch_one(f.pool())
        .await
        .unwrap()
    };
    let before = snapshot().await;
    assert_eq!(
        (
            &*before.0, &*before.1, before.2, before.3, before.4, before.5
        ),
        ("completed", "private_requester", None, None, 0, 0)
    );
    let reads = storage.reads();
    let objects = storage.objects().len();
    let calls = peer.calls();
    for (channel, thread) in [
        (foreign_desk.id, None),
        (foreign_desk.id, Some(foreign_thread)),
        (desk, Some(foreign_thread)),
    ] {
        let body = json!({"channel_id":channel,"thread_id":thread,"access_level":0});
        let (status, result) = app.json(f.owner, "POST", &path, None, body).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "{channel}/{thread:?}: {result}"
        );
        assert_eq!(snapshot().await, before);
        assert_eq!(storage.reads(), reads);
        assert_eq!(storage.objects().len(), objects);
        assert_eq!(peer.calls(), calls);
    }

    let (status, result) = app
        .json(
            f.owner,
            "POST",
            &path,
            None,
            json!({"channel_id":desk,"access_level":0}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{result}");
    let after = snapshot().await;
    assert_eq!(
        (
            &*after.0, &*after.1, after.2, after.3, after.4, after.5, after.6
        ),
        (
            "completed",
            "channel_shared",
            Some(desk),
            None,
            1,
            0,
            before.6 + 1
        )
    );
}

#[tokio::test]
async fn ui_meetings_authorization_private_export_revoked_after_storage() {
    use crate::adapters::persistence::test_support::insert_root_member;
    use crate::entities::{access_level::AccessLevel, company_member::CompanyAccessRole};

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(
        200,
        json!({"text":"Private usability canary <script>" }),
    )])
    .await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let requester = insert_user(f.pool()).await;
    insert_root_member(
        f.pool(),
        f.company,
        requester,
        CompanyAccessRole::Member,
        AccessLevel::PUBLIC,
    )
    .await;
    let meeting = seal_microphone_for(&f, &app, requester).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let company = f.company.as_uuid();
    let id = meeting.session.as_uuid();
    let detail = format!("/ui/meetings/{id}?company_id={company}");
    let path = format!("/ui/meetings/{id}/download/markdown?company_id={company}");
    let before = storage.reads();
    assert_eq!(
        ui(&app, f.owner, &path).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        ui(&app, f.owner, &detail).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(storage.reads(), before);
    let response = ui(&app, requester, &detail).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Private usability canary &lt;script&gt;"));
    assert!(!html.contains("Private usability canary <script>"));
    assert!(html.contains("Speakers were not separated."));
    for (name, media_type) in [("markdown", "text/markdown"), ("json", "application/json")] {
        use sha2::{Digest, Sha256};
        let download = format!("/ui/meetings/{id}/download/{name}?company_id={company}");
        let allowed = ui(&app, requester, &download).await;
        assert_eq!(allowed.status(), StatusCode::OK);
        assert!(
            allowed.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with(media_type)
        );
        assert_eq!(allowed.headers()["cache-control"], "no-store");
        assert!(
            allowed.headers()["content-disposition"]
                .to_str()
                .unwrap()
                .starts_with("attachment;")
        );
        let kind = format!("transcript_{name}");
        let expected: Vec<u8> = sqlx::query_scalar(
            "SELECT sha256 FROM meeting_objects
            WHERE (company_id,meeting_session_id,kind)=($1,$2,$3) AND state='verified'",
        )
        .bind(company)
        .bind(id)
        .bind(kind)
        .fetch_one(f.pool())
        .await
        .unwrap();
        let exported = to_bytes(allowed.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(Sha256::digest(exported).as_slice(), expected);
    }
    let cookie = app.sessions.cookie_for_test(requester).await;
    let session = app.sessions.verify(cookie.value()).await.unwrap().unwrap();
    let origin = Url::parse(&app.config.public_base_url()).unwrap();
    let request = Request::get(&path)
        .header("host", origin.host_str().unwrap())
        .header("cookie", format!("{}={}", cookie.name(), cookie.value()))
        .body(Body::empty())
        .unwrap();
    let barrier = storage.hold_next_read();
    let (revoked, ()) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(app.router.clone().oneshot(request), async {
            barrier.entered.notified().await;
            app.sessions.revoke(session).await.unwrap();
            barrier.resume.notify_one();
        })
    })
    .await
    .unwrap();
    let revoked = revoked.unwrap();
    assert_eq!(revoked.status(), StatusCode::NOT_FOUND);
    assert!(!revoked.headers().contains_key("content-disposition"));
    let barrier = storage.hold_next_read();
    let (download, denied) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(ui(&app, requester, &path), async {
            barrier.entered.notified().await;
            let response = app
                .raw(f.owner, "DELETE", &format!("/{id}"), None, Body::empty())
                .await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            let accepted = app
                .raw(requester, "DELETE", &format!("/{id}"), None, Body::empty())
                .await;
            assert_eq!(accepted.status(), StatusCode::ACCEPTED);
            barrier.resume.notify_one();
        })
    })
    .await
    .unwrap();
    let () = denied;
    assert_eq!(download.status(), StatusCode::NOT_FOUND);
    assert!(!download.headers().contains_key("content-disposition"));
    assert!(
        !String::from_utf8_lossy(&to_bytes(download.into_body(), 1024).await.unwrap())
            .contains("canary")
    );
}

#[tokio::test]
async fn ui_meetings_authorization_shared_room_admin_can_erase_without_export_access() {
    use crate::adapters::persistence::test_support::insert_root_member;
    use crate::entities::{access_level::AccessLevel, company_member::CompanyAccessRole};
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let room = browser_room(&f).await;
    let peer = Server::start([response(
        200,
        json!({"text":"Scoped room transcript canary"}),
    )])
    .await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let admin = insert_user(f.pool()).await;
    insert_root_member(
        f.pool(),
        f.company,
        admin,
        CompanyAccessRole::Admin,
        AccessLevel::PUBLIC,
    )
    .await;
    let mut body = microphone_body(true);
    body["target"]["channel_id"] = json!(room);
    let (status, result) = app
        .json(f.owner, "POST", "/recordings", Some(Uuid::new_v4()), body)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{result}");
    let id = id(&result);
    let meeting = seal_recording_session(&f, &app, f.owner, id).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let company = f.company.as_uuid();
    let path = format!("/ui/meetings/{id}/download/markdown?company_id={company}");
    let before = storage.reads();
    assert_eq!(ui(&app, admin, &path).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(storage.reads(), before);
    assert_eq!(ui(&app, f.owner, &path).await.status(), StatusCode::OK);
    assert!(storage.reads() > before);
    let recorder = format!("/ui/meetings/recorder?company_id={company}&channel_id={room}");
    assert_eq!(ui(&app, f.owner, &recorder).await.status(), StatusCode::OK);
    assert_eq!(
        ui(&app, admin, &recorder).await.status(),
        StatusCode::NOT_FOUND
    );
    let barrier = storage.hold_next_read();
    let detail = format!("/ui/meetings/{id}?company_id={company}");
    let (held, ()) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(ui(&app, f.owner, &detail), async {
            barrier.entered.notified().await;
            let removed = sqlx::query(
                "DELETE FROM room_members AS member USING principals AS person
                WHERE (member.company_id,member.channel_id,person.user_id)=($1,$2,$3)
                AND (person.company_id,person.id)=(member.company_id,member.principal_id)",
            )
            .bind(company)
            .bind(room)
            .bind(f.owner)
            .execute(f.pool())
            .await
            .unwrap();
            assert_eq!(removed.rows_affected(), 1);
            barrier.resume.notify_one();
        })
    })
    .await
    .unwrap();
    assert_eq!(held.status(), StatusCode::NOT_FOUND);
    assert!(
        !String::from_utf8_lossy(&to_bytes(held.into_body(), 1024).await.unwrap())
            .contains("Scoped room transcript canary")
    );
    assert_eq!(
        ui(&app, f.owner, &recorder).await.status(),
        StatusCode::NOT_FOUND
    );
    let (status, receipt) = app
        .json(admin, "DELETE", &format!("/{id}"), None, json!({}))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    assert_eq!(receipt["status"], "pending");
    let before = storage.reads();
    assert_eq!(
        ui(&app, f.owner, &path).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(storage.reads(), before);
    let status_path = format!("/{id}/erasure/{}", receipt["id"].as_str().unwrap());
    assert_eq!(
        app.json(admin, "GET", &status_path, None, json!({}))
            .await
            .1,
        receipt
    );
    let sibling = app.start_microphone(f.owner).await;
    let (status, sibling_receipt) = app
        .json(f.owner, "DELETE", &format!("/{sibling}"), None, json!({}))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let substitution = format!("/{id}/erasure/{}", sibling_receipt["id"].as_str().unwrap());
    assert_eq!(
        app.json(admin, "GET", &substitution, None, json!({}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let private = format!(
        "/{sibling}/erasure/{}",
        sibling_receipt["id"].as_str().unwrap()
    );
    assert_eq!(
        app.json(admin, "GET", &private, None, json!({})).await.0,
        StatusCode::NOT_FOUND
    );
    let mut invalid = microphone_body(true);
    invalid["target"]["channel_id"] = json!(room);
    let before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM meeting_sessions WHERE company_id=$1")
            .bind(company)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(
        app.json(admin, "POST", "/recordings", Some(Uuid::new_v4()), invalid)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.upload_chunk(admin, sibling, 0, unread_body()).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM meeting_sessions WHERE company_id=$1")
            .bind(company)
            .fetch_one(f.pool())
            .await
            .unwrap(),
        before
    );
    assert!(
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .erasure
            .step()
            .await
            .unwrap()
    );
    assert_eq!(f.session_status(meeting).await, "deleted");
    assert!(storage.objects().is_empty());
}

#[tokio::test]
async fn meeting_deletion_cascade_erases_private_exports_and_replays_receipt() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(200, json!({"text":"Erase all private editions"}))]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    assert_eq!(storage.objects().len(), 3);
    let path = format!("/{}", meeting.session.as_uuid());
    let remove = || app.raw(f.owner, "DELETE", &path, None, Body::empty());
    let (a, b) = tokio::join!(remove(), remove());
    let receipt = async |response: axum::response::Response| {
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        serde_json::from_slice::<serde_json::Value>(
            &to_bytes(response.into_body(), 4096).await.unwrap(),
        )
        .unwrap()
    };
    let a = receipt(a).await;
    let b = receipt(b).await;
    assert_eq!(a, b);
    assert_eq!(a["status"], "pending");
    assert_eq!(
        ui(
            &app,
            f.owner,
            &format!(
                "/ui/meetings/{}?company_id={}",
                meeting.session.as_uuid(),
                f.company.as_uuid()
            )
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let worker = &app.services.runtime.as_ref().unwrap().erasure;
    assert!(worker.step().await.unwrap());
    assert_eq!(f.session_status(meeting).await, "deleted");
    assert!(storage.objects().is_empty());
    assert_eq!(chunk_count(&f, meeting).await, 0);
    let replay = receipt(remove().await).await;
    assert_eq!(replay["id"], a["id"]);
    assert_eq!(replay["status"], "deleted");
    let (objects, manifests, audited): (i64,i64,i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM meeting_objects WHERE (company_id,meeting_session_id)=($1,$2)),
           (SELECT count(*) FROM meeting_manifests WHERE (company_id,meeting_session_id)=($1,$2)),
           (SELECT count(*) FROM meeting_audit WHERE (company_id,meeting_session_id,action)=($1,$2,'meeting.deleted'))",
    ).bind(f.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!((objects, manifests, audited), (0, 0, 1));
}

#[tokio::test]
async fn meeting_deletion_cascade_fences_live_writer_replays_start_and_preserves_a_second_capture()
{
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let key = Uuid::new_v4();
    let start = || {
        app.json(
            f.owner,
            "POST",
            "/recordings",
            Some(key),
            microphone_body(true),
        )
    };
    let (status, accepted) = start().await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let meeting = id(&accepted);
    let barrier = storage.hold_next_capture_write();
    let worker = &app.services.runtime.as_ref().unwrap().erasure;
    let purge = async {
        tokio::time::timeout(
            std::time::Duration::from_secs(8),
            barrier.entered.notified(),
        )
        .await
        .unwrap();
        let response = app
            .raw(
                f.owner,
                "DELETE",
                &format!("/{meeting}"),
                None,
                Body::empty(),
            )
            .await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(start().await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            app.upload_chunk(f.owner, meeting, 1, unread_body()).await,
            StatusCode::NOT_FOUND
        );
        assert!(worker.step().await.unwrap());
        assert_ne!(f.session_status(scoped(&f, meeting)).await, "deleted");
        barrier.resume.notify_one();
    };
    let (response, ()) = tokio::join!(
        app.upload_chunk(f.owner, meeting, 0, Body::from(CAPTURE_WAVE)),
        purge
    );
    assert!(!response.is_success());
    let sibling = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, sibling, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    for _ in 0..4 {
        if f.session_status(scoped(&f, meeting)).await == "deleted" {
            break;
        }
        make_job_due(&f, scoped(&f, meeting), "erase").await;
        worker.step().await.unwrap();
    }
    assert_eq!(f.session_status(scoped(&f, meeting)).await, "deleted");
    assert_eq!(f.session_status(scoped(&f, sibling)).await, "recording");
    assert_eq!(storage.objects().len(), 1);
    assert_eq!(chunk_count(&f, scoped(&f, meeting)).await, 0);
    assert!(peer.calls().is_empty());
}

#[tokio::test]
async fn meeting_deletion_cascade_holds_capacity_until_departure_then_redrives_exact_failed_purge()
{
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let handle = ProviderSessionHandle::random();
    let peer = Server::start([
        response(201, json!({"id":handle.as_uuid()})),
        response(200, recall_body(handle, "in_call_recording")),
        response(200, json!({})),
        response(200, recall_body(handle, "in_call_recording")),
        response(200, recall_body(handle, "call_ended")),
        response(503, json!({"retry":true})),
        response(200, json!({"id":handle.as_uuid()})),
    ])
    .await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(private_storage()), None).await;
    let provider = composed_worker(&f, &peer, policy);
    let key = Uuid::new_v4();
    let start = || app.json(f.owner, "POST", "", Some(key), remote_body(true));
    let (status, result) = start().await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let meeting = scoped(&f, id(&result));
    assert!(app.worker().step().await.unwrap());
    let (status, receipt) = app
        .json(
            f.owner,
            "DELETE",
            &format!("/{}", meeting.session.as_uuid()),
            None,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    let operation = id(&receipt);
    assert_eq!(start().await.0, StatusCode::NOT_FOUND);
    assert!(provider.step().await.unwrap());
    assert_eq!(peer.calls().len(), 4);
    assert!(capture_reserved(&f, meeting).await);
    let (status, _) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    make_job_due(&f, meeting, "leave_provider").await;
    assert!(provider.step().await.unwrap());
    assert_eq!(peer.calls().len(), 5);
    assert!(!capture_reserved(&f, meeting).await);
    let sibling = app.start_microphone(f.owner).await;
    assert_eq!(f.session_status(scoped(&f, sibling)).await, "recording");
    let purge: Uuid = sqlx::query_scalar(
        "UPDATE meeting_jobs SET attempts=15 WHERE (company_id,meeting_session_id,action)=($1,$2,'purge_provider') RETURNING id",
    ).bind(f.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert!(provider.step().await.unwrap());
    assert_eq!(peer.calls().len(), 6);
    let worker = &app.services.runtime.as_ref().unwrap().erasure;
    worker.step().await.unwrap();
    assert_ne!(f.session_status(meeting).await, "deleted");
    let receipt_path = format!("/{}/erasure/{operation}", meeting.session.as_uuid());
    let (status, receipt) = app
        .json(f.owner, "GET", &receipt_path, None, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["status"], "attention_required");
    assert!(
        f.store
            .redrive_meeting_erasure(f.company, operation, Uuid::new_v4())
            .await
            .is_err()
    );
    assert_eq!(
        f.store
            .redrive_meeting_erasure(f.company, operation, purge)
            .await
            .unwrap(),
        1
    );
    assert!(provider.step().await.unwrap());
    assert_eq!(peer.calls().len(), 7);
    make_job_due(&f, meeting, "erase").await;
    assert!(worker.step().await.unwrap());
    assert_eq!(f.session_status(meeting).await, "deleted");
    assert_eq!(f.session_status(scoped(&f, sibling)).await, "recording");
    assert!(
        f.store
            .redrive_meeting_erasure(f.company, operation, purge)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn meeting_deletion_cascade_overdue_capture_reaper_races_the_native_delete_receipt() {
    use crate::{
        adapters::persistence::test_support::wait_until_blocked_by,
        application::meetings::deletion::{MeetingDeletionStore, MeetingErasureWorker},
    };

    for manual_first in [true, false] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let peer = Server::start([]).await;
        let app = MeetingHttp::build(
            &f,
            &peer,
            Arc::new(Policy(AtomicU8::new(0))),
            Some(private_storage()),
            None,
        )
        .await;
        let id = app.start_microphone(f.owner).await;
        sqlx::query(
            "UPDATE company_meeting_settings SET max_concurrent_meetings=2 WHERE company_id=$1",
        )
        .bind(f.company.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
        let sibling = app.start_microphone(f.owner).await;
        sqlx::query("UPDATE meeting_sessions SET capture_deadline_at=clock_timestamp()-interval '2 hours' WHERE id=$1")
            .bind(id).execute(f.pool()).await.unwrap();
        let path = format!("/{id}");
        let manual = || app.json(f.owner, "DELETE", &path, None, json!({}));
        let reaper = || f.store.reap(WorkerId::random());
        let mut barrier = f.pool().begin().await.unwrap();
        // Both normal entry points hold the session before inserting the durable receipt.
        sqlx::query("LOCK TABLE meeting_erasure_operations IN SHARE MODE")
            .execute(&mut *barrier)
            .await
            .unwrap();
        let blocker = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
        let (receipt, reaped) = if manual_first {
            tokio::join!(manual(), async {
                wait_until_blocked_by(f.pool(), blocker).await;
                let attempted = reaper().await;
                barrier.commit().await.unwrap();
                attempted
            })
        } else {
            let (reaped, receipt, ()) = tokio::join!(
                reaper(),
                async {
                    wait_until_blocked_by(f.pool(), blocker).await;
                    manual().await
                },
                async {
                    let reaping = wait_until_blocked_by(f.pool(), blocker).await;
                    wait_until_blocked_by(f.pool(), reaping).await;
                    barrier.commit().await.unwrap();
                }
            );
            (receipt, reaped)
        };
        assert_eq!(reaped.unwrap(), !manual_first);
        assert_eq!(receipt.0, StatusCode::ACCEPTED, "{}", receipt.1);
        let original = &app.services.runtime.as_ref().unwrap().erasure;
        let restarted = MeetingErasureWorker {
            store: original.store.clone(),
            storage: original.storage.clone(),
            memory: original.memory.clone(),
            owner: WorkerId::random(),
        };
        assert!(restarted.step().await.unwrap());
        let replay = manual().await;
        assert_eq!(replay.1["id"], receipt.1["id"]);
        assert_eq!(replay.1["status"], "deleted");
        assert_eq!(f.session_status(scoped(&f, sibling)).await, "recording");
        let facts: (i64,i64,i64) = sqlx::query_as("SELECT
            (SELECT generation FROM meeting_sessions WHERE (company_id,id)=($1,$2)),
            (SELECT count(*) FROM meeting_erasure_operations WHERE (company_id,meeting_session_id)=($1,$2)),
            (SELECT count(*) FROM meeting_audit WHERE (company_id,meeting_session_id,action)=($1,$2,'meeting.deleted'))")
            .bind(f.company.as_uuid()).bind(id).fetch_one(f.pool()).await.unwrap();
        assert_eq!(facts, (2, 1, 1));
        assert!(peer.calls().is_empty());
    }
}

#[tokio::test]
async fn meeting_deletion_cascade_purges_failed_and_transcribing_capture() {
    use crate::application::meetings::deletion::MeetingDeletionStore;
    for (allow_retention, failed, retain_then_reap) in [
        (true, true, false),
        (true, true, true),
        (false, false, false),
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        sqlx::query(
            "UPDATE company_meeting_settings SET allow_audio_retention=$2 WHERE company_id=$1",
        )
        .bind(f.company.as_uuid())
        .bind(allow_retention)
        .execute(f.pool())
        .await
        .unwrap();
        let peer =
            Server::start([response(200, json!({"invalid":"missing transcript text"}))]).await;
        let storage = private_storage();
        let app = MeetingHttp::build(
            &f,
            &peer,
            Arc::new(Policy(AtomicU8::new(0))),
            Some(storage.clone()),
            None,
        )
        .await;
        let meeting = seal_microphone(&f, &app).await;
        let media_worker = media(&f, &app, &peer);
        let id = meeting.session.as_uuid();
        let audio = format!(
            "/ui/meetings/{id}/download/audio?company_id={}",
            f.company.as_uuid()
        );
        if failed {
            assert!(media_worker.step(WorkerId::random()).await.unwrap());
            assert_eq!(f.session_status(meeting).await, "failed");
            use crate::adapters::persistence::test_support::insert_root_member;
            use crate::entities::{access_level::AccessLevel, company_member::CompanyAccessRole};
            let admin = insert_user(f.pool()).await;
            insert_root_member(
                f.pool(),
                f.company,
                admin,
                CompanyAccessRole::Admin,
                AccessLevel::L2,
            )
            .await;
            let reads = storage.reads();
            assert_eq!(
                ui(&app, admin, &audio).await.status(),
                StatusCode::NOT_FOUND
            );
            assert_eq!(storage.reads(), reads);
            let response = ui(&app, f.owner, &audio).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                to_bytes(response.into_body(), 1024).await.unwrap().as_ref(),
                CAPTURE_WAVE
            );
        } else {
            assert_eq!(f.session_status(meeting).await, "transcribing");
        }
        assert_eq!(chunk_count(&f, meeting).await, 1);
        if retain_then_reap {
            sqlx::query("UPDATE meeting_sessions SET terminal_at=clock_timestamp()-interval '36 hours' WHERE id=$1")
                .bind(id).execute(f.pool()).await.unwrap();
            sqlx::query("UPDATE company_meeting_settings SET transcript_retention_days=2 WHERE company_id=$1")
                .bind(f.company.as_uuid()).execute(f.pool()).await.unwrap();
            assert!(!f.store.reap(WorkerId::random()).await.unwrap());
            assert_eq!(ui(&app, f.owner, &audio).await.status(), StatusCode::OK);
            sqlx::query("UPDATE company_meeting_settings SET transcript_retention_days=1 WHERE company_id=$1")
                .bind(f.company.as_uuid()).execute(f.pool()).await.unwrap();
            let (left, right) = tokio::join!(
                f.store.reap(WorkerId::random()),
                f.store.reap(WorkerId::random())
            );
            assert_ne!(left.unwrap(), right.unwrap());
        }
        assert_eq!(
            app.json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
                .await
                .0,
            StatusCode::ACCEPTED
        );
        assert_eq!(
            ui(&app, f.owner, &audio).await.status(),
            StatusCode::NOT_FOUND
        );
        assert!(!media_worker.step(WorkerId::random()).await.unwrap());
        assert_eq!(peer.calls().len(), usize::from(failed));
        assert!(
            app.services
                .runtime
                .as_ref()
                .unwrap()
                .erasure
                .step()
                .await
                .unwrap()
        );
        assert_eq!(f.session_status(meeting).await, "deleted");
        assert_eq!(chunk_count(&f, meeting).await, 0);
        assert!(storage.objects().is_empty());
    }
}

#[tokio::test]
#[ignore = "exports native authenticated meeting pages for the Chromium check"]
async fn dump_meetings_browser_fixtures() {
    let directory = std::path::PathBuf::from(std::env::var("MEETINGS_BROWSER_FIXTURES").unwrap());
    std::fs::create_dir_all(&directory).unwrap();
    use crate::adapters::http::pages::{application_javascript, theme_init_javascript};
    std::fs::write(directory.join("app.js"), application_javascript()).unwrap();
    std::fs::write(directory.join("theme-init.js"), theme_init_javascript()).unwrap();
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let mut turns = vec![json!({"text":"First page fixture turn","speaker":"Speaker one"}); 75];
    turns.push(json!({"text":"Second page <script> canary","speaker":"Analyst <script>"}));
    let peer = Server::start([
        response(200, json!({"text":"Fixture transcript <script>"})),
        response(
            200,
            json!({"text":"Paged fixture transcript","segments":turns}),
        ),
    ])
    .await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        Some(scripted_inspection(&peer)),
    )
    .await;
    let (desk, room) = {
        use crate::application::ports::channel::ChannelWrite;
        let desk = crate::adapters::persistence::test_support::create_channel(
            &f.store,
            f.company.as_uuid(),
            ChannelWrite {
                name: "Browser Desk".into(),
                slug: "meeting-browser-desk".into(),
                enabled: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // The native Room fixture helper carries its explicit roster membership.
        let room = browser_room(&f).await;
        (desk.id, room)
    };
    let meeting = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let paged = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    sqlx::query(
        "UPDATE company_meeting_settings SET max_concurrent_meetings=3 WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    for (channel, title) in [(desk, "Design review"), (room, "Weekly planning")] {
        let mut body = remote_body(true);
        body["title"] = json!(title);
        body["target"]["channel_id"] = json!(channel);
        let (status, response) = app
            .json(f.owner, "POST", "", Some(Uuid::new_v4()), body)
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{response}");
    }
    let company = f.company.as_uuid();
    let id = meeting.session.as_uuid();
    let cursor = url::form_urlencoded::Serializer::new(String::new())
        .append_pair(
            "after_time",
            &(Utc::now() + Duration::minutes(1)).to_rfc3339(),
        )
        .append_pair("after_id", &id.to_string())
        .finish();
    let older_path = format!("/ui/meetings?company_id={company}&channel_id={desk}&{cursor}");
    let paged_path = format!(
        "/ui/meetings/{}?company_id={company}",
        paged.session.as_uuid()
    );
    let next_transcript = format!("{paged_path}&search=&page=1");
    let search_transcript = format!("{paged_path}&search=Second+page");
    let manifest = [
        (
            "meetings.html",
            format!("/ui/meetings?company_id={company}"),
        ),
        (
            "desk.html",
            format!("/ui/meetings?company_id={company}&channel_id={desk}"),
        ),
        (
            "room.html",
            format!("/ui/meetings?company_id={company}&channel_id={room}"),
        ),
        ("older.html", older_path.clone()),
        ("paged.html", paged_path.clone()),
        ("later-transcript.html", next_transcript.clone()),
        ("searched-transcript.html", search_transcript),
        (
            "desk-fragment.html",
            format!("/ui/meetings/workspace?company_id={company}&channel_id={desk}"),
        ),
        (
            "room-fragment.html",
            format!("/ui/meetings/workspace?company_id={company}&channel_id={room}"),
        ),
        (
            "recorder.html",
            format!("/ui/meetings/recorder?company_id={company}&channel_id={desk}"),
        ),
        (
            "transcript.html",
            format!("/ui/meetings/{id}?company_id={company}"),
        ),
    ];
    for (file, path) in &manifest {
        let response = ui(&app, f.owner, path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        std::fs::write(directory.join(file), bytes).unwrap();
    }
    std::fs::write(
        directory.join("ids.json"),
        serde_json::to_vec(&json!({
            "company":company,"meeting":id,"desk":desk,"room":room,"pages":manifest,"older_path":older_path,"paged_path":paged_path,
        }))
        .unwrap(),
    )
    .unwrap();
}

async fn browser_room(f: &Fixture) -> Uuid {
    use crate::{
        application::{
            ports::channel::{ChannelPersistence, ChannelWrite, RoomCreate},
            workflow::WorkflowActor,
        },
        entities::{department::DepartmentId, transport::PrincipalId},
    };
    let department: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    let principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(f.company.as_uuid())
            .bind(f.owner)
            .fetch_one(f.pool())
            .await
            .unwrap();
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    f.store
        .create_room(
            WorkflowActor::authenticated(f.owner).unwrap(),
            f.company.as_uuid(),
            RoomCreate {
                settings: ChannelWrite {
                    name: "Browser Room".into(),
                    slug: "meeting-browser-room".into(),
                    enabled: true,
                    department_id: Some(DepartmentId::new(department)),
                    ..Default::default()
                },
                members: vec![PrincipalId::new(principal)],
            },
        )
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn meeting_deletion_cascade_prefenced_parent_and_empty_owned_company_keep_teardown_barriers()
{
    use crate::adapters::persistence::test_support::insert_root_member;
    use crate::application::ports::account_deletion::HostAccountDeletion;
    use crate::entities::{access_level::AccessLevel, company_member::CompanyAccessRole};

    for account in [false, true] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let (empty, _) = f.sibling(MeetingProviderKind::Recall).await;
        sqlx::query("UPDATE company_meeting_settings SET enabled=true,remote_enabled=true,in_person_enabled=true WHERE company_id=$1")
            .bind(empty.as_uuid()).execute(f.pool()).await.unwrap();
        let peer_user = insert_user(f.pool()).await;
        for company in [f.company, empty] {
            insert_root_member(
                f.pool(),
                company,
                peer_user,
                CompanyAccessRole::Member,
                AccessLevel::PUBLIC,
            )
            .await;
        }
        let peer = Server::start([]).await;
        let mut app = MeetingHttp::build(
            &f,
            &peer,
            Arc::new(Policy(AtomicU8::new(0))),
            Some(private_storage()),
            None,
        )
        .await;
        let capture = app.start_microphone(f.owner).await;
        assert_eq!(
            app.json(f.owner, "DELETE", &format!("/{capture}"), None, json!({}))
                .await
                .0,
            StatusCode::ACCEPTED
        );
        let remove = || async {
            if account {
                f.store.delete_user_account(f.owner).await
            } else {
                f.store
                    .delete_for_user(f.owner, f.company.as_uuid())
                    .await
                    .map(|_| ())
            }
        };
        assert!(matches!(remove().await, Err(AppError::Conflict(_))));
        assert!(matches!(remove().await, Err(AppError::Conflict(_))));
        for company in [f.company, empty] {
            app.company = company;
            let response = app
                .json(
                    peer_user,
                    "POST",
                    "/recordings",
                    Some(Uuid::new_v4()),
                    microphone_body(true),
                )
                .await
                .0;
            if account || company == f.company {
                assert!(!response.is_success());
                assert!(
                    sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM meeting_company_teardowns WHERE company_id=$1)"
                    )
                    .bind(company.as_uuid())
                    .fetch_one(f.pool())
                    .await
                    .unwrap()
                );
            } else {
                assert_eq!(response, StatusCode::ACCEPTED);
            }
        }
        assert!(
            app.services
                .runtime
                .as_ref()
                .unwrap()
                .erasure
                .step()
                .await
                .unwrap()
        );
        remove().await.unwrap();
        assert!(
            !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM companies WHERE id=$1)")
                .bind(f.company.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap()
        );
        assert_eq!(
            sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM companies WHERE id=$1)")
                .bind(empty.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap(),
            !account
        );
    }
}

#[tokio::test]
async fn meeting_deletion_cascade_failed_key_page_allows_later_objects_and_reclaims_absent_key() {
    use crate::adapters::storage::{BucketKind, FileStorage};
    use crate::application::meetings::deletion::MeetingDeletionStore;
    use crate::entities::value_objects::ObjectKey;

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    sqlx::query(
        "UPDATE company_meeting_settings SET max_concurrent_meetings=2 WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let peer = Server::start([]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let id = app.start_microphone(f.owner).await;
    let meeting = scoped(&f, id);
    for seq in 0..12 {
        assert_eq!(
            app.upload_chunk(f.owner, id, seq, Body::from(CAPTURE_WAVE))
                .await,
            StatusCode::OK
        );
    }
    let writer = Uuid::new_v4();
    let writer_key = ObjectKey::new(format!(
        "meetings/{}/{id}/stalled-writer",
        f.company.as_uuid()
    ));
    let capability = app
        .services
        .storage
        .as_ref()
        .unwrap()
        .begin_capture_upload(&writer_key, "audio/wav")
        .await
        .unwrap();
    let repaired = cipher(1)
        .seal_envelope(
            &super::recording::capture_upload_context(meeting, writer),
            &capability,
        )
        .unwrap();
    sqlx::query(
        "INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,
        kind,byte_len,sha256,write_attempt,write_deadline_at,encrypted_upload_session)
        VALUES($1,$2,$3,1,$4,'audio_chunk',1,decode(repeat('00',32),'hex'),gen_random_uuid(),
            clock_timestamp()+interval '1 minute','unreadable fixture envelope')",
    )
    .bind(writer)
    .bind(f.company.as_uuid())
    .bind(id)
    .bind(writer_key.as_str())
    .execute(f.pool())
    .await
    .unwrap();
    let (status, receipt) = app
        .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let operation = receipt["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    let poison = app.start_microphone(f.owner).await;
    sqlx::query("UPDATE meeting_sessions SET capture_deadline_at=clock_timestamp()-interval '2 hours' WHERE id=$1")
        .bind(poison).execute(f.pool()).await.unwrap();
    sqlx::raw_sql(&format!(
        "CREATE FUNCTION fixture_due_failure() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             IF NEW.id='{poison}'::uuid THEN RAISE EXCEPTION 'fixture custody failure'; END IF;
             RETURN NEW;
         END $$;
         CREATE TRIGGER fixture_due_failure BEFORE UPDATE OF deletion_requested_at ON meeting_sessions
             FOR EACH ROW EXECUTE FUNCTION fixture_due_failure()"
    ))
    .execute(f.pool())
    .await
    .unwrap();
    let worker = &app.services.runtime.as_ref().unwrap().erasure;
    for _ in 0..8 {
        storage.fail_next_delete();
    }
    worker.step().await.unwrap();
    assert_eq!(storage.objects().len(), 12);
    let parked: bool = sqlx::query_scalar(
        "SELECT erasure_reap_after>clock_timestamp() AND deletion_requested_at IS NULL
         FROM meeting_sessions WHERE id=$1",
    )
    .bind(poison)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(parked);
    let attempts: i32 =
        sqlx::query_scalar("SELECT erasure_attempts FROM meeting_objects WHERE id=$1")
            .bind(writer)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(attempts, 1);
    let failed: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE meeting_objects
        SET erasure_available_at=clock_timestamp()+interval '1 hour'
        WHERE meeting_session_id=$1 AND erasure_attempts=1 AND encrypted_upload_session IS NULL
        RETURNING id",
    )
    .bind(id)
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(failed.len(), 8);
    make_job_due(&f, meeting, "erase").await;
    assert!(worker.step().await.unwrap());
    assert_eq!(storage.objects().len(), 8);
    assert_ne!(f.session_status(meeting).await, "deleted");

    let exhausted = failed[0];
    sqlx::query("UPDATE meeting_objects SET erasure_attempts=16,erasure_available_at=clock_timestamp() WHERE id=$1")
        .bind(exhausted).execute(f.pool()).await.unwrap();
    let status_path = format!("/{id}/erasure/{operation}");
    assert_eq!(
        app.json(f.owner, "GET", &status_path, None, json!({}))
            .await
            .1["status"],
        "attention_required"
    );
    assert!(
        f.store
            .redrive_meeting_erasure(f.company, operation, failed[1])
            .await
            .is_err()
    );
    assert_eq!(
        f.store
            .redrive_meeting_erasure(f.company, operation, exhausted)
            .await
            .unwrap(),
        1
    );
    let vanished_owner = f
        .store
        .claim_erasure(WorkerId::random())
        .await
        .unwrap()
        .unwrap();
    let keys = f.store.erasure_keys(vanished_owner).await.unwrap();
    assert_eq!(keys.len(), 1);
    storage
        .delete_object(BucketKind::Private, &keys[0])
        .await
        .unwrap();
    expire_job(&f, vanished_owner.lease.row).await;
    sqlx::query("UPDATE meeting_jobs SET attempts=16 WHERE id=$1")
        .bind(vanished_owner.lease.row.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let younger = app.start_microphone(f.owner).await;
    sqlx::query("UPDATE meeting_sessions SET capture_deadline_at=clock_timestamp()-interval '1 hour 1 minute' WHERE id=$1")
        .bind(younger).execute(f.pool()).await.unwrap();
    assert!(worker.step().await.unwrap());
    assert_eq!(f.session_status(scoped(&f, younger)).await, "deleted");
    assert_eq!(f.session_status(scoped(&f, poison)).await, "recording");
    assert_eq!(
        app.json(f.owner, "GET", &status_path, None, json!({}))
            .await
            .1["status"],
        "attention_required",
    );
    assert_eq!(
        f.store
            .redrive_meeting_erasure(f.company, operation, vanished_owner.lease.row.as_uuid())
            .await
            .unwrap(),
        1
    );
    sqlx::query("UPDATE meeting_objects SET erasure_available_at=clock_timestamp() WHERE meeting_session_id=$1")
        .bind(id).execute(f.pool()).await.unwrap();
    sqlx::query(
        "UPDATE meeting_objects SET erasure_attempts=16,encrypted_upload_session=$2 WHERE id=$1",
    )
    .bind(writer)
    .bind(repaired)
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(
        f.store
            .redrive_meeting_erasure(f.company, operation, writer)
            .await
            .unwrap(),
        1
    );
    assert!(worker.step().await.unwrap());
    assert_ne!(f.session_status(meeting).await, "deleted");
    make_job_due(&f, meeting, "erase").await;
    assert!(worker.step().await.unwrap());
    assert_eq!(f.session_status(meeting).await, "deleted");
    assert!(storage.objects().is_empty());
    assert_eq!(chunk_count(&f, meeting).await, 0);
    assert!(
        !f.store
            .record_key_erased(vanished_owner, &keys[0])
            .await
            .unwrap()
    );
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM meeting_audit
        WHERE meeting_session_id=$1 AND action='meeting.deleted'",
    )
    .bind(id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(audit, 1);
}

#[tokio::test]
async fn meeting_deletion_cascade_scheduled_unarmed_releases_its_only_slot_without_provider_work() {
    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        None,
    )
    .await;
    let (status, body) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let id = id(&body);
    assert!(capture_reserved(&f, scoped(&f, id)).await);
    assert_eq!(
        app.json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            microphone_body(true)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
            .await
            .0,
        StatusCode::ACCEPTED
    );
    assert!(!capture_reserved(&f, scoped(&f, id)).await);
    let sibling = app.start_microphone(f.owner).await;
    assert!(!app.worker().step().await.unwrap());
    assert!(
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .erasure
            .step()
            .await
            .unwrap()
    );
    assert_eq!(f.session_status(scoped(&f, id)).await, "deleted");
    assert_eq!(f.session_status(scoped(&f, sibling)).await, "recording");
    assert!(peer.calls().is_empty());
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_audit WHERE meeting_session_id=$1 AND action='meeting.deleted'")
        .bind(id).fetch_one(f.pool()).await.unwrap();
    assert_eq!(audit, 1);
}

#[tokio::test]
#[ignore = "Requires the isolated memory-service HTTP fixture"]
async fn meeting_deletion_cascade_real_memory_receipt_survives_loss_and_rejects_replaced_provisioner()
 {
    use crate::adapters::memory_service::MemoryServiceHttp;
    use crate::application::{
        meetings::deletion::MeetingErasureWorker,
        memory::{MemoryProvisioner, TenantExternalId},
    };
    use crate::infra::memory_config::{MemoryServiceConfig, ProvisionerToken};
    use axum::{Json, response::IntoResponse, routing::post};

    let fixture: serde_json::Value = serde_json::from_slice(
        &std::fs::read(std::env::var("MEMORY_ERASURE_FIXTURE").unwrap()).unwrap(),
    )
    .unwrap();
    let config = |url: String, token: &str| MemoryServiceConfig {
        base_url: url,
        provisioner: ProvisionerToken::parse(SecretString::from(token.to_owned())).unwrap(),
        request_timeout: std::time::Duration::from_secs(5),
        recall_deadline: std::time::Duration::from_secs(1),
        interactive_in_flight: 2,
        background_in_flight: 1,
    };
    let service_url = fixture["base_url"].as_str().unwrap();
    let token = fixture["token"].as_str().unwrap();
    let direct = config(service_url.into(), token);

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let id = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, id, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    let remote = MemoryServiceHttp::new(&direct).unwrap();
    remote
        .create_tenant(TenantExternalId(f.company.as_uuid()))
        .await
        .unwrap();
    let seeded = reqwest::Client::new()
        .post(format!("{service_url}/__meeting_erasure_fixture"))
        .json(&json!({"tenant":f.company.as_uuid(),"meeting":id}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(seeded["observations"], 2200);
    sqlx::query("INSERT INTO memory_tenants(company_id,state,revision,disable_epoch,provisioner_credential_id,
        changed_by,changed_at) VALUES($1,'disabled',1,0,$2,$3,clock_timestamp())")
        .bind(f.company.as_uuid()).bind(direct.provisioner.credential_id()).bind(f.owner)
        .execute(f.pool()).await.unwrap();

    let page = ui(
        &app,
        f.owner,
        &format!("/ui/meetings?company_id={}", f.company.as_uuid()),
    )
    .await;
    let page = to_bytes(page.into_body(), 1024 * 1024).await.unwrap();
    let page = String::from_utf8_lossy(&page);
    assert!(!page.contains("Record in person"));
    assert!(!page.contains("Join meeting"));
    let (status, settings) = app.json(f.owner, "GET", "/settings", None, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert_eq!(settings["readiness"]["remote_consumer"], false);
    assert_eq!(settings["readiness"]["recording_consumer"], false);
    for (remote_enabled, in_person_enabled) in [(true, false), (false, true)] {
        let (status, response) = app.json(f.owner,"PUT","/settings",None,json!({
            "expected_revision":settings["revision"],"enabled":true,"remote_enabled":remote_enabled,
            "in_person_enabled":in_person_enabled,"max_concurrent_meetings":1,
            "max_meeting_duration_minutes":60,"default_bot_display_name":"Meeting recorder fixture",
        })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{response}");
    }
    let recorder = format!("/ui/meetings/recorder?company_id={}", f.company.as_uuid());
    assert_eq!(
        ui(&app, f.owner, &recorder).await.status(),
        StatusCode::NOT_FOUND
    );
    for (route, body) in [
        ("", remote_body(true)),
        ("/recordings", microphone_body(true)),
    ] {
        assert_eq!(
            app.json(f.owner, "POST", route, Some(Uuid::new_v4()), body)
                .await
                .0,
            StatusCode::CONFLICT
        );
    }

    let route = "/admin/v1/sources/meeting/erase";
    let upstream_url = format!("{service_url}{route}");
    let received = Arc::new(AtomicUsize::new(0));
    let forwarded = Arc::new(AtomicUsize::new(0));
    let proxy = {
        let (received, forwarded) = (received.clone(), forwarded.clone());
        let client = reqwest::Client::new();
        axum::Router::new().route(
            route,
            post(
                move |headers: axum::http::HeaderMap, Json(body): Json<serde_json::Value>| {
                    let (received, forwarded, client, url) = (
                        received.clone(),
                        forwarded.clone(),
                        client.clone(),
                        upstream_url.clone(),
                    );
                    async move {
                        let attempt = received.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            return StatusCode::SERVICE_UNAVAILABLE.into_response();
                        }
                        let response = client
                            .post(url)
                            .header("authorization", headers["authorization"].as_bytes())
                            .json(&body)
                            .send()
                            .await
                            .unwrap();
                        assert_eq!(response.status(), StatusCode::OK);
                        let mut receipt: serde_json::Value = response.json().await.unwrap();
                        assert_eq!(receipt["tenant"], body["tenant"]);
                        assert_eq!(receipt["meeting"], body["meeting"]);
                        assert_eq!(receipt["complete"], attempt >= 22);
                        forwarded.fetch_add(1, Ordering::SeqCst);
                        match attempt {
                            1 | 22 => StatusCode::SERVICE_UNAVAILABLE.into_response(),
                            2 => {
                                receipt["meeting"] = json!(Uuid::new_v4());
                                Json(receipt).into_response()
                            }
                            _ => Json(receipt).into_response(),
                        }
                    }
                },
            ),
        )
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", listener.local_addr().unwrap());
    let proxy_task = tokio::spawn(async move { axum::serve(listener, proxy).await.unwrap() });

    let memory = Arc::new(MemoryServiceHttp::new(&config(proxy_url.clone(), token)).unwrap());
    let erase = MeetingErasureWorker {
        store: f.store.clone(),
        storage: app.services.storage.clone(),
        memory: Some(memory),
        owner: WorkerId::random(),
    };
    let meeting = scoped(&f, id);
    assert_eq!(
        app.json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
            .await
            .0,
        StatusCode::ACCEPTED
    );
    let due = || async {
        make_job_due(&f, meeting, "erase").await;
        sqlx::query(
            "UPDATE meeting_erasure_operations SET memory_available_at=clock_timestamp()
            WHERE (company_id,meeting_session_id)=($1,$2)",
        )
        .bind(f.company.as_uuid())
        .bind(id)
        .execute(f.pool())
        .await
        .unwrap();
    };
    for requests in 1..=3 {
        due().await;
        erase.step().await.unwrap();
        assert_eq!(received.load(Ordering::SeqCst), requests);
        assert_ne!(f.session_status(meeting).await, "deleted");
    }
    assert!(storage.objects().is_empty());
    assert_eq!(forwarded.load(Ordering::SeqCst), 2);

    let replacement = format!("msk_adm_{}_{}", Uuid::new_v4().simple(), "A".repeat(43));
    let replacement = config(proxy_url, &replacement);
    sqlx::query("UPDATE memory_tenants SET provisioner_credential_id=$2,revision=revision+1 WHERE company_id=$1")
        .bind(f.company.as_uuid()).bind(replacement.provisioner.credential_id()).execute(f.pool()).await.unwrap();
    let replaced = MeetingErasureWorker {
        store: f.store.clone(),
        storage: app.services.storage.clone(),
        memory: Some(Arc::new(MemoryServiceHttp::new(&replacement).unwrap())),
        owner: WorkerId::random(),
    };
    due().await;
    replaced.step().await.unwrap();
    assert_eq!(received.load(Ordering::SeqCst), 3);
    assert_ne!(f.session_status(meeting).await, "deleted");
    for requests in 4..23 {
        due().await;
        erase.step().await.unwrap();
        assert_eq!(received.load(Ordering::SeqCst), requests);
        assert_ne!(f.session_status(meeting).await, "deleted");
        let attempts: i32 = sqlx::query_scalar(
            "SELECT memory_attempts FROM meeting_erasure_operations WHERE meeting_session_id=$1",
        )
        .bind(id)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(attempts, 0);
    }
    due().await;
    erase.step().await.unwrap();
    assert_ne!(f.session_status(meeting).await, "deleted");
    assert_eq!(received.load(Ordering::SeqCst), 23);
    assert_eq!(forwarded.load(Ordering::SeqCst), 22);
    due().await;
    assert!(erase.step().await.unwrap());
    assert_eq!(received.load(Ordering::SeqCst), 24);
    assert_eq!(forwarded.load(Ordering::SeqCst), 23);
    assert_eq!(f.session_status(meeting).await, "deleted");
    proxy_task.abort();
}

#[tokio::test]
async fn ui_meetings_authorization_older_cursor_survives_first_live_reconciliation_and_reconnect() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(200, json!({"text":"Older transcript"}))]).await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        None,
    )
    .await;
    let older = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let company = f.company.as_uuid();
    let old_id = older.session.as_uuid();
    let title: String =
        sqlx::query_scalar("SELECT meeting_title FROM meeting_sessions WHERE id=$1")
            .bind(old_id)
            .fetch_one(f.pool())
            .await
            .unwrap();
    let cut = Utc::now();
    let mut body = microphone_body(true);
    body["title"] = json!("Newer meeting excluded from the older page");
    assert_eq!(
        app.json(f.owner, "POST", "/recordings", Some(Uuid::new_v4()), body)
            .await
            .0,
        StatusCode::ACCEPTED
    );
    let cursor = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("after_time", &cut.to_rfc3339())
        .append_pair("after_id", &old_id.to_string())
        .finish();
    let scope = format!("company_id={company}&{cursor}");
    let rendered = ui(&app, f.owner, &format!("/ui/meetings?{scope}")).await;
    let rendered = to_bytes(rendered.into_body(), 1024 * 1024).await.unwrap();
    let rendered = String::from_utf8_lossy(&rendered);
    assert!(rendered.contains(&title));
    assert!(!rendered.contains("Newer meeting excluded"));
    let escaped = scope.replace('&', "&amp;");
    assert!(rendered.contains(&format!("/ui/meetings/panel?{escaped}")));
    assert!(rendered.contains(&format!("/ui/meetings/events?{escaped}")));

    assert_eq!(
        app.json(f.owner, "DELETE", &format!("/{old_id}"), None, json!({}))
            .await
            .0,
        StatusCode::ACCEPTED
    );
    for _ in 0..2 {
        let stream = ui(&app, f.owner, &format!("/ui/meetings/events?{scope}")).await;
        assert_eq!(stream.status(), StatusCode::OK);
        let mut data = stream.into_body().into_data_stream();
        let event = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            futures::StreamExt::next(&mut data),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        let event = String::from_utf8_lossy(&event);
        assert!(event.contains("event: meetings"));
        assert!(!event.contains(&old_id.to_string()));
        let panel = ui(&app, f.owner, &format!("/ui/meetings/panel?{scope}")).await;
        let panel = to_bytes(panel.into_body(), 1024 * 1024).await.unwrap();
        let panel = String::from_utf8_lossy(&panel);
        assert!(!panel.contains(&title));
        assert!(!panel.contains("Newer meeting excluded"));
    }
}

#[tokio::test]
async fn meeting_deletion_cascade_armed_unknown_waits_for_exact_late_handle_and_departure() {
    use axum::response::IntoResponse;

    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    enable_recording(&f).await;
    let handle = ProviderSessionHandle::random();
    let (observed, reply) = tokio::sync::oneshot::channel::<String>();
    let lookup = futures::stream::once(async move {
        Ok::<_, std::io::Error>(bytes::Bytes::from(reply.await.unwrap()))
    });
    let peer = Server::start([
        response(503, json!({})),
        axum::http::Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(Body::from_stream(lookup))
            .unwrap(),
        axum::http::StatusCode::NO_CONTENT.into_response(),
        axum::http::StatusCode::NO_CONTENT.into_response(),
    ])
    .await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(private_storage()), None).await;
    let (status, body) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let id = id(&body);
    let meeting = scoped(&f, id);
    assert!(app.worker().step().await.unwrap());
    let request: Uuid =
        sqlx::query_scalar("SELECT provider_request_id FROM meeting_sessions WHERE id=$1")
            .bind(id)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(
        job_state(&f, meeting, "dispatch").await.0,
        "outcome_unknown"
    );
    assert_eq!(
        app.json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
            .await
            .0,
        StatusCode::ACCEPTED
    );
    assert!(capture_reserved(&f, meeting).await);
    assert_eq!(
        app.json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            microphone_body(true)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        f.send(
            "deleting-armed-handle",
            worker_body(
                handle,
                MeetingRequestId::new(request),
                "waiting",
                false,
                Utc::now()
            ),
            true
        )
        .await,
        StatusCode::ACCEPTED
    );
    let provider = composed_worker(&f, &peer, policy);
    observed
        .send(worker_body(
            handle,
            MeetingRequestId::new(request),
            "waiting",
            false,
            Utc::now(),
        ))
        .unwrap();
    assert!(provider.step().await.unwrap());
    let bound: Option<Uuid> =
        sqlx::query_scalar("SELECT provider_session_id FROM meeting_sessions WHERE id=$1")
            .bind(id)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(bound, Some(handle.as_uuid()));
    assert!(capture_reserved(&f, meeting).await);
    make_job_due(&f, meeting, "leave_provider").await;
    assert!(provider.step().await.unwrap());
    assert!(!capture_reserved(&f, meeting).await);
    assert_eq!(job_state(&f, meeting, "leave_provider").await.0, "done");
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "pending");
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);
    let sibling = app.start_microphone(f.owner).await;
    assert!(provider.step().await.unwrap());
    assert!(
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .erasure
            .step()
            .await
            .unwrap()
    );
    assert_eq!(f.session_status(meeting).await, "deleted");
    assert_eq!(f.session_status(scoped(&f, sibling)).await, "recording");
    assert_eq!(
        peer.calls(),
        vec![
            ("PUT".to_owned(), format!("/v1/operations/{request}")),
            ("GET".to_owned(), format!("/v1/operations/{request}")),
            (
                "POST".to_owned(),
                format!("/v1/sessions/{}/leave", handle.as_uuid())
            ),
            (
                "DELETE".to_owned(),
                format!("/v1/sessions/{}/media", handle.as_uuid())
            ),
        ]
    );
}

#[tokio::test]
async fn ui_meetings_authorization_rejects_valid_foreign_routes_before_side_effects() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let room = browser_room(&f).await;
    let (other, _) = f.sibling(MeetingProviderKind::Recall).await;
    sqlx::query("UPDATE company_meeting_settings SET enabled=true,remote_enabled=true,in_person_enabled=true WHERE company_id=$1")
        .bind(other.as_uuid()).execute(f.pool()).await.unwrap();
    let peer = Server::start([]).await;
    let storage = private_storage();
    let mut app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    app.company = other;
    let foreign = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, foreign, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    app.company = f.company;
    let target_for = |body: serde_json::Value| {
        let mut body = body;
        body["target"]["channel_id"] = json!(room);
        body
    };
    let totals = || async {
        sqlx::query_as::<_, (i64, i64, i64, i64)>(
            "SELECT (SELECT count(*) FROM meeting_sessions),
              (SELECT count(*) FROM meeting_jobs),
              (SELECT count(*) FROM meeting_erasure_operations),
              (SELECT count(*) FROM meeting_audit)",
        )
        .fetch_one(f.pool())
        .await
        .unwrap()
    };
    let before = totals().await;
    let reads = storage.reads();
    let foreign_scope = format!("company_id={}", f.company.as_uuid());
    for suffix in [
        "",
        "/download/markdown",
        "/download/json",
        "/download/audio",
    ] {
        assert_eq!(
            ui(
                &app,
                f.owner,
                &format!("/ui/meetings/{foreign}{suffix}?{foreign_scope}")
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
    }
    let fake_target = json!({"channel_id":room,"access_level":0});
    for (method, suffix, body) in [
        ("GET", "", json!({})),
        ("DELETE", "", json!({})),
        ("POST", "/leave", json!({})),
        ("POST", "/cancel", json!({})),
        (
            "POST",
            "/finish",
            json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()}),
        ),
        ("POST", "/share", fake_target),
    ] {
        let (status, result) = app
            .json(f.owner, method, &format!("/{foreign}{suffix}"), None, body)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {suffix}: {result}");
    }
    assert_eq!(
        app.upload_chunk(f.owner, foreign, 1, unread_body()).await,
        StatusCode::NOT_FOUND
    );
    app.company = other;
    for (path, body) in [
        ("", target_for(remote_body(true))),
        ("/recordings", target_for(microphone_body(true))),
    ] {
        assert_eq!(
            app.json(f.owner, "POST", path, Some(Uuid::new_v4()), body)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(totals().await, before);
    assert_eq!(storage.reads(), reads);
    assert_eq!(storage.objects().len(), 1);
    assert!(peer.calls().is_empty());
    assert_eq!(
        app.upload_chunk(f.owner, foreign, 1, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );

    use crate::adapters::persistence::test_support::insert_root_member;
    use crate::entities::{access_level::AccessLevel, company_member::CompanyAccessRole};
    let scoped_requester = insert_user(f.pool()).await;
    insert_root_member(
        f.pool(),
        f.company,
        scoped_requester,
        CompanyAccessRole::Member,
        AccessLevel::L2,
    )
    .await;
    app.company = f.company;
    let mut capture = microphone_body(true);
    capture["target"]["access_level"] = json!(2);
    let (status, result) = app
        .json(
            scoped_requester,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            capture.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{result}");
    let erased = id(&result);
    let (_, receipt) = app
        .json(
            scoped_requester,
            "DELETE",
            &format!("/{erased}"),
            None,
            json!({}),
        )
        .await;
    let receipt_path = format!("/{erased}/erasure/{}", id(&receipt));
    let before = totals().await;
    sqlx::query(
        "UPDATE department_members SET access_level=0 WHERE (company_id,root_user_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(scoped_requester)
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(
        app.json(scoped_requester, "GET", &receipt_path, None, json!({}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.json(
            scoped_requester,
            "DELETE",
            &format!("/{erased}"),
            None,
            json!({})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(totals().await, before);
    sqlx::query(
        "UPDATE department_members SET access_level=2 WHERE (company_id,root_user_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(scoped_requester)
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(
        app.json(scoped_requester, "GET", &receipt_path, None, json!({}))
            .await
            .0,
        StatusCode::OK
    );
    let (status, result) = app
        .json(
            scoped_requester,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            capture,
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{result}");
    let active = id(&result);
    use crate::application::use_cases::company_invite::{
        CompanyInvitePersistence, RemoveCompanyMember,
    };
    f.store
        .remove_member(RemoveCompanyMember {
            actor_id: f.owner,
            company_id: f.company.as_uuid(),
            member_user_id: scoped_requester,
        })
        .await
        .unwrap();
    let before = totals().await;
    assert_eq!(
        app.upload_chunk(scoped_requester, active, 0, unread_body())
            .await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.json(scoped_requester, "GET", &receipt_path, None, json!({}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(totals().await, before);
}

#[tokio::test]
async fn meeting_deletion_cascade_covers_local_cancellation_inspection_and_both_audio_policies() {
    use sha2::Digest;

    for variant in [
        "cancelled",
        "inspection",
        "complete-retain",
        "complete-purge",
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        sqlx::query(
            "UPDATE company_meeting_settings SET allow_audio_retention=$2 WHERE company_id=$1",
        )
        .bind(f.company.as_uuid())
        .bind(variant == "complete-retain")
        .execute(f.pool())
        .await
        .unwrap();
        let inspection = variant == "inspection";
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let peer = Server::start(if inspection {
            let controlled = futures::stream::once({
                let entered = entered.clone();
                let release = release.clone();
                async move {
                    entered.notify_one();
                    release.notified().await;
                    let digest = format!("{:x}", Sha256::digest(CAPTURE_WAVE));
                    Ok::<_, std::io::Error>(bytes::Bytes::from(
                        json!({"version":1,"duration_ms":1000,"sha256":digest}).to_string(),
                    ))
                }
            });
            vec![
                response(200, json!({"version":1,"verifies_duration":true})),
                axum::http::Response::builder()
                    .status(200)
                    .header("content-type", "application/json")
                    .body(Body::from_stream(controlled))
                    .unwrap(),
            ]
        } else {
            vec![response(200, json!({"text":"Local erasure fixture"}))]
        })
        .await;
        let storage = private_storage();
        let app = MeetingHttp::build(
            &f,
            &peer,
            Arc::new(Policy(AtomicU8::new(0))),
            Some(storage.clone()),
            inspection.then(|| -> Arc<dyn AudioInspection> { scripted_inspection(&peer) }),
        )
        .await;
        let id = if inspection {
            let (status, result) = app
                .json(
                    f.owner,
                    "POST",
                    "/recordings",
                    Some(Uuid::new_v4()),
                    file_body(CAPTURE_WAVE.len()),
                )
                .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{result}");
            id(&result)
        } else {
            app.start_microphone(f.owner).await
        };
        let meeting = scoped(&f, id);
        if variant == "cancelled" {
            assert_eq!(
                app.upload_chunk(f.owner, id, 0, Body::from(CAPTURE_WAVE))
                    .await,
                StatusCode::OK
            );
            let (status, body) = app
                .json(f.owner, "POST", &format!("/{id}/cancel"), None, json!({}))
                .await;
            assert!(status.is_success(), "{body}");
            assert_eq!(f.session_status(meeting).await, "cancelled");
        } else if inspection {
            assert_eq!(
                app.upload_chunk(f.owner, id, 0, Body::from(CAPTURE_WAVE))
                    .await,
                StatusCode::OK
            );
            let (status, result) = app
                .json(
                    f.owner,
                    "POST",
                    &format!("/{id}/finish"),
                    None,
                    json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()}),
                )
                .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{result}");
            assert_eq!(f.session_status(meeting).await, "recording");
            assert_eq!(job_state(&f, meeting, "inspect_audio").await.0, "pending");
        } else {
            seal_recording_session(&f, &app, f.owner, id).await;
            assert!(
                media(&f, &app, &peer)
                    .step(WorkerId::random())
                    .await
                    .unwrap()
            );
            assert_eq!(f.session_status(meeting).await, "completed");
            let expected_audio = if variant == "complete-retain" { 1 } else { 0 };
            let retained: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_objects WHERE meeting_session_id=$1 AND kind='retained_audio' AND state='verified'")
                .bind(id).fetch_one(f.pool()).await.unwrap();
            assert_eq!(retained, expected_audio);
        }
        let before = peer.calls().len();
        let path = format!("/{id}");
        let remove = || app.json(f.owner, "DELETE", &path, None, json!({}));
        let (status, pending) = if inspection {
            let (_, result) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                tokio::join!(app.recording_step(), async {
                    entered.notified().await;
                    let result = remove().await;
                    release.notify_one();
                    result
                })
            })
            .await
            .unwrap();
            assert_eq!(job_state(&f, meeting, "inspect_audio").await.0, "cancelled");
            assert_eq!(f.jobs(meeting, "transcribe_audio").await, 0);
            result
        } else {
            remove().await
        };
        assert_eq!(status, StatusCode::ACCEPTED, "{pending}");
        assert_eq!(pending["status"], "pending");
        assert_eq!(
            ui(
                &app,
                f.owner,
                &format!("/ui/meetings/{id}?company_id={}", f.company.as_uuid())
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        let erasure = &app.services.runtime.as_ref().unwrap().erasure;
        assert!(erasure.step().await.unwrap());
        assert_eq!(f.session_status(meeting).await, "deleted");
        assert_eq!(chunk_count(&f, meeting).await, 0);
        assert!(storage.objects().is_empty());
        assert_eq!(peer.calls().len(), before + usize::from(inspection));
        if inspection {
            let calls = peer.calls();
            let (method, path) = calls.last().unwrap();
            assert_eq!(method, "POST");
            assert!(path.ends_with("/inspect-audio"));
        }
        let (_, replay) = app
            .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
            .await;
        assert_eq!(replay["id"], pending["id"]);
        assert_eq!(replay["status"], "deleted");
        let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_audit WHERE meeting_session_id=$1 AND action='meeting.deleted'")
            .bind(id).fetch_one(f.pool()).await.unwrap();
        assert_eq!(audits, 1);
    }
}

#[tokio::test]
async fn meeting_deletion_cascade_erases_waiting_denied_failed_and_cancelled_bots() {
    for (state, provider_state, departure_at_poll) in [
        ("waiting_room", "in_waiting_room", false),
        ("denied_permission", "call_ended", true),
        ("failed", "fatal", true),
        ("cancelled", "in_waiting_room", false),
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let handle = ProviderSessionHandle::random();
        let mut observed = recall_body(handle, provider_state);
        if state == "denied_permission" {
            observed["status_changes"][0]["sub_code"] = json!("recording_permission_denied");
        }
        let mut replies = vec![response(201, json!({"id":handle})), response(200, observed)];
        if !departure_at_poll {
            replies.push(response(200, recall_body(handle, "call_ended")));
        }
        replies.push(response(200, json!({"id":handle})));
        let peer = Server::start(replies).await;
        let policy = Arc::new(Policy(AtomicU8::new(0)));
        let storage = private_storage();
        let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await;
        let provider = composed_worker(&f, &peer, policy);
        let (status, result) = app
            .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        let id = id(&result);
        let meeting = scoped(&f, id);
        assert!(app.worker().step().await.unwrap());
        make_job_due(&f, meeting, "poll_provider").await;
        assert!(provider.step().await.unwrap());
        if state == "cancelled" {
            assert_eq!(
                app.json(f.owner, "POST", &format!("/{id}/leave"), None, json!({}))
                    .await
                    .0,
                StatusCode::ACCEPTED
            );
        }
        assert_eq!(f.session_status(meeting).await, state);
        assert_eq!(capture_reserved(&f, meeting).await, !departure_at_poll);
        let (status, pending) = app
            .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(pending["status"], "pending");
        assert_eq!(
            app.json(f.owner, "GET", &format!("/{id}"), None, json!({}))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        if !departure_at_poll {
            assert_eq!(
                app.json(
                    f.owner,
                    "POST",
                    "/recordings",
                    Some(Uuid::new_v4()),
                    microphone_body(true)
                )
                .await
                .0,
                StatusCode::CONFLICT
            );
            assert!(provider.step().await.unwrap());
        }
        assert!(!capture_reserved(&f, meeting).await);
        let sibling = app.start_microphone(f.owner).await;
        assert!(provider.step().await.unwrap());
        assert!(
            app.services
                .runtime
                .as_ref()
                .unwrap()
                .erasure
                .step()
                .await
                .unwrap()
        );
        assert_eq!(f.session_status(meeting).await, "deleted");
        assert_eq!(f.session_status(scoped(&f, sibling)).await, "recording");
        assert!(storage.objects().is_empty());
        let calls = peer.calls();
        assert_eq!(calls.len(), if departure_at_poll { 3 } else { 4 });
        assert_eq!(
            calls.last().unwrap(),
            &(
                "POST".to_owned(),
                format!("/bot/{}/delete_media/", handle.as_uuid())
            )
        );
        let (_, replay) = app
            .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
            .await;
        assert_eq!(replay["id"], pending["id"]);
        assert_eq!(replay["status"], "deleted");
        let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_audit WHERE meeting_session_id=$1 AND action='meeting.deleted'")
            .bind(id).fetch_one(f.pool()).await.unwrap();
        assert_eq!(audits, 1);
    }
}
