use super::*;

#[tokio::test]
async fn meeting_workflow_handoff_room_is_quiet_and_roster_removal_revokes_header() {
    use crate::{
        application::ports::channel::{ChannelPersistence, RoomCreate, RoomRosterChange},
        application::use_cases::thread::ThreadReadScope,
        entities::{department::DepartmentId, transport::PrincipalId, user::Viewer},
    };

    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    let peer = Server::start([response_transcript("Room discussion marker")]).await;
    let (meeting, _) = remote_ready(&f, &peer).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    assert!(
        media_for_remote(&f, &app)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let dept: Uuid =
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
    let verified_at: chrono::DateTime<Utc> = sqlx::query_scalar(
        "UPDATE users SET email_verified_at=clock_timestamp()
        WHERE id=$1 RETURNING email_verified_at",
    )
    .bind(f.owner)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let room = f
        .store
        .create_room(
            actor,
            f.company.as_uuid(),
            RoomCreate {
                settings: ChannelWrite {
                    name: "Meeting room".into(),
                    slug: "meeting-room".into(),
                    enabled: true,
                    department_id: Some(DepartmentId::new(dept)),
                    ..Default::default()
                },
                members: vec![PrincipalId::new(principal)],
            },
        )
        .await
        .unwrap();
    let (_engine, threads, publisher) = workflow(&f, &app);
    assert_eq!(counts(&f, meeting).await, (0, 0, 0));
    assert!(!publisher.step().await.unwrap());
    let before_share_reads = storage.reads();
    let share_path = format!("/{}/share", meeting.session.as_uuid());
    let share = |channel_id| {
        app.json(
            f.owner,
            "POST",
            &share_path,
            None,
            json!({"channel_id": channel_id, "access_level": 0}),
        )
    };
    for replay in [false, true] {
        let (status, receipt) = share(room.id).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
        assert_eq!(receipt["id"], json!(meeting.session.as_uuid()));
        assert_eq!(receipt["replay"], json!(replay));
    }
    let different = target(&f, "other-room-share-target").await;
    let (status, refusal) = share(different.channel_id.unwrap()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refusal}");
    assert_eq!(storage.reads(), before_share_reads);
    assert_eq!(f.jobs(meeting, "publish").await, 1);
    assert!(publisher.step().await.unwrap());
    assert!(!publisher.step().await.unwrap());
    assert_eq!(counts(&f, meeting).await, (1, 0, 0));
    let sharing_audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM meeting_audit
         WHERE (company_id,meeting_session_id)=($1,$2) AND action='meeting.shared'",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(sharing_audit, 1);
    let (thread, message, author, role, level, addressed, turns, deliveries):
        (Uuid, Uuid, Uuid, String, i16, i64, i64, i64) = sqlx::query_as(
        "SELECT publication.thread_id,publication.message_id,message.author_principal_id,message.role,
            message.access_level::smallint,
            (SELECT count(*) FROM room_message_addressees WHERE company_id=$1),
            (SELECT count(*) FROM room_turns WHERE company_id=$1),
            (SELECT count(*) FROM message_deliveries WHERE company_id=$1)
         FROM meeting_publications AS publication
         JOIN messages AS message ON (message.company_id,message.id)=(publication.company_id,publication.message_id)
         WHERE (publication.company_id,publication.meeting_session_id)=($1,$2)")
        .bind(f.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(author, principal);
    assert_eq!(role, "system");
    assert_eq!(level, i16::from(AccessLevel::L2));
    assert_eq!((addressed, turns, deliveries), (0, 0, 0));
    let viewer = Viewer {
        user_id: f.owner,
        email: format!("{}@example.test", f.owner).into(),
        email_verified_at: Some(verified_at),
    };
    let scope = ThreadReadScope::new(&room, thread);
    let initial = threads.get_thread_history(&viewer, scope).await.unwrap();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].canonical_id.as_uuid(), message);
    assert!(initial[0].body.contains("Eve [demo]"));
    assert_eq!(initial[0].attachments.len(), 1);
    let reads_before = storage.reads();
    let sha256 = initial[0].attachments[0].sha256_hash.clone();
    let download = |company, path_thread| {
        crate::adapters::http::routes::ui_attachments::download_attachment_for_test(
            f.store.clone(),
            threads.clone(),
            storage.clone(),
            viewer.clone(),
            (path_thread, sha256.clone()),
            (company, room.id),
        )
    };
    let allowed = download(f.company.as_uuid(), thread).await.unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    let response_bytes = axum::body::to_bytes(allowed.into_body(), 32 * 1024)
        .await
        .unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&response_bytes)), sha256);
    assert_eq!(response_bytes.len(), initial[0].attachments[0].size_bytes);
    assert!(
        std::str::from_utf8(&response_bytes)
            .unwrap()
            .contains("Room discussion marker")
    );
    let (other_company, _) = f.sibling(MeetingProviderKind::SelfHosted).await;
    assert!(download(other_company.as_uuid(), thread).await.is_err());
    assert!(download(f.company.as_uuid(), Uuid::new_v4()).await.is_err());
    assert!(
        crate::adapters::http::routes::ui_attachments::download_attachment_for_test(
            f.store.clone(),
            threads.clone(),
            storage.clone(),
            viewer.clone(),
            (thread, "0".repeat(64)),
            (f.company.as_uuid(), room.id),
        )
        .await
        .is_err()
    );
    assert_eq!(storage.reads(), reads_before + 1);

    let barrier = storage.hold_next_read();
    let delayed = download(f.company.as_uuid(), thread);
    let revoke = async {
        barrier.entered.notified().await;

        f.store
            .change_room_roster(
                actor,
                f.company.as_uuid(),
                room.id,
                RoomRosterChange::Remove(PrincipalId::new(principal)),
            )
            .await
            .unwrap();
        barrier.resume.notify_one();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(delayed, revoke)
    })
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(download(f.company.as_uuid(), thread).await.is_err());
    assert_eq!(storage.reads(), reads_before + 2);
    let restricted = threads.get_thread_history(&viewer, scope).await.unwrap();
    assert_eq!(restricted.len(), 1);
    assert_eq!(restricted[0].canonical_id.as_uuid(), message);
    assert!(restricted[0].restricted);
    assert!(restricted[0].subject.is_empty());
    assert!(restricted[0].body.is_empty());
    assert!(restricted[0].attachments.is_empty());
    use crate::adapters::persistence::test_support::insert_root_member;
    use crate::application::use_cases::company_invite::{
        CompanyInvitePersistence, MemberLevelChange,
    };
    use crate::entities::company_member::CompanyAccessRole;
    let member = insert_user(f.pool()).await;
    insert_root_member(
        f.pool(),
        f.company,
        member,
        CompanyAccessRole::Member,
        AccessLevel::L2,
    )
    .await;
    let member_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(f.company.as_uuid())
            .bind(member)
            .fetch_one(f.pool())
            .await
            .unwrap();
    let verified_at: chrono::DateTime<Utc> = sqlx::query_scalar(
        "UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1 RETURNING email_verified_at")
        .bind(member).fetch_one(f.pool()).await.unwrap();
    f.store
        .change_room_roster(
            actor,
            f.company.as_uuid(),
            room.id,
            RoomRosterChange::Add(PrincipalId::new(member_principal)),
        )
        .await
        .unwrap();
    let member_download = || {
        crate::adapters::http::routes::ui_attachments::download_attachment_for_test(
            f.store.clone(),
            threads.clone(),
            storage.clone(),
            Viewer {
                user_id: member,
                email: format!("{member}@example.test").into(),
                email_verified_at: Some(verified_at),
            },
            (thread, sha256.clone()),
            (f.company.as_uuid(), room.id),
        )
    };
    let clearance = |access_level| MemberLevelChange {
        actor_id: f.owner,
        company_id: f.company.as_uuid(),
        member_user_id: member,
        access_level,
    };
    let barrier = storage.hold_next_read();
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(member_download(), async {
            barrier.entered.notified().await;
            f.store
                .set_member_access_level(clearance(AccessLevel::PUBLIC))
                .await
                .unwrap()
                .unwrap();
            barrier.resume.notify_one();
        })
    })
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(member_download().await.is_err());
    assert_eq!(storage.reads(), reads_before + 3);

    f.store
        .set_member_access_level(clearance(AccessLevel::L2))
        .await
        .unwrap()
        .unwrap();
    let barrier = storage.hold_next_read();
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(member_download(), async {
            barrier.entered.notified().await;
            let mut deletion = f.pool().begin().await.unwrap();
            fence_meeting_deletion_on(&mut deletion, meeting, MeetingAuditActor::User(f.owner))
                .await
                .unwrap();
            deletion.commit().await.unwrap();
            barrier.resume.notify_one();
        })
    })
    .await
    .unwrap();
    assert!(result.is_err());
    assert!(member_download().await.is_err());
    assert_eq!(storage.reads(), reads_before + 4);
    let live: bool = sqlx::query_scalar("SELECT meeting_publication_reader($1,$2,1,$3)")
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .bind(f.owner)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert!(!live);
    assert!(!publisher.step().await.unwrap());
}
