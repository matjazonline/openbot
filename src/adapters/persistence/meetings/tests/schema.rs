use super::*;

#[tokio::test]
async fn meeting_domain_and_schema_rejects_null_combinations_cross_scope_and_invalid_edges() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::Recall)).await;
    let meeting = f.remote(f.owner).await;
    for (column, value, constraint) in [
        ("platform", "NULL", "meeting_sessions_source_check"),
        (
            "encrypted_join_url",
            "NULL",
            "meeting_sessions_source_check",
        ),
        (
            "consent_confirmed_by_user_id",
            "NULL",
            "meeting_sessions_transition_guard",
        ),
        (
            "thread_id",
            "gen_random_uuid()",
            "meeting_sessions_scope_check",
        ),
        ("status", "'recording'", "meeting_sessions_transition_guard"),
        ("generation", "2", "meeting_sessions_transition_guard"),
        ("status", "'deleted'", "meeting_sessions_transition_guard"),
    ] {
        let statement = format!("UPDATE meeting_sessions SET {column}={value} WHERE id=$1");
        assert_constraint(
            sqlx::query(&statement)
                .bind(meeting.session.as_uuid())
                .execute(f.pool())
                .await
                .unwrap_err(),
            constraint,
        );
    }
    assert_constraint(
        sqlx::query(
            "INSERT INTO meeting_sessions
            (id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,
                consent_confirmed_by_user_id,visibility,access_level)
            VALUES (gen_random_uuid(),$1,$2,'in_person','recording','Consent required',
                clock_timestamp()-interval '1 second',NULL,'private_requester',1)",
        )
        .bind(f.company.as_uuid())
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap_err(),
        "meeting_sessions_consent_check",
    );
    let in_person = Uuid::new_v4();
    sqlx::query("INSERT INTO meeting_sessions
        (id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,
            consent_confirmed_by_user_id,visibility,access_level)
        VALUES ($1,$2,$3,'in_person','recording','Local fixture',clock_timestamp()-interval '1 second',$3,'private_requester',1)")
        .bind(in_person).bind(f.company.as_uuid()).bind(f.owner).execute(f.pool()).await.unwrap();
    assert_constraint(
        sqlx::query("UPDATE meeting_sessions SET encrypted_join_url='x' WHERE id=$1")
            .bind(in_person)
            .execute(f.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_source_check",
    );
    assert_constraint(
        sqlx::query("UPDATE meeting_sessions SET status='dispatching' WHERE id=$1")
            .bind(in_person)
            .execute(f.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_transition_guard",
    );
    assert_constraint(sqlx::query("INSERT INTO meeting_audio_chunks
           (meeting_session_id,seq,company_id,sha256,byte_len,write_state) VALUES ($1,0,$2,$3,1,'reserved')")
        .bind(in_person).bind(Uuid::new_v4()).bind(vec![0u8;32]).execute(f.pool()).await.unwrap_err(),
        "meeting_audio_chunk_session_fk");
    assert_constraint(
        sqlx::query(
            "UPDATE company_meeting_settings SET max_concurrent_meetings=0 WHERE company_id=$1",
        )
        .bind(f.company.as_uuid())
        .execute(f.pool())
        .await
        .unwrap_err(),
        "company_meeting_settings_max_concurrent_meetings_check",
    );
    sqlx::query("INSERT INTO meeting_jobs (company_id,meeting_session_id,generation,action) VALUES ($1,$2,1,'transcribe_audio')")
        .bind(f.company.as_uuid()).bind(in_person).execute(f.pool()).await.unwrap();
    assert_constraint(sqlx::query("UPDATE meeting_jobs SET state='leased',lease_owner=gen_random_uuid() WHERE meeting_session_id=$1")
        .bind(in_person).execute(f.pool()).await.unwrap_err(),"meeting_jobs_lease_check");
    assert_constraint(
        sqlx::query(
            "INSERT INTO meeting_jobs (company_id,meeting_session_id,generation,action)
        VALUES ($1,$2,1,'transcribe_audio')",
        )
        .bind(f.company.as_uuid())
        .bind(in_person)
        .execute(f.pool())
        .await
        .unwrap_err(),
        "meeting_jobs_operation_key",
    );
}

#[tokio::test]
async fn meeting_domain_and_schema_meeting_custody_rotates_scoped_secrets_and_guards_parent_deletion()
 {
    let f = Box::pin(Fixture::new(MeetingProviderKind::Recall)).await;
    let requester = insert_user(f.pool()).await;
    let meeting = f.remote(requester).await;
    let context = |company: CompanyId, row: Uuid, slot| {
        CredentialContext::meeting_credential(company.as_uuid(), row, slot)
    };
    let sealed: String =
        sqlx::query_scalar("SELECT encrypted_join_url FROM meeting_sessions WHERE id=$1")
            .bind(meeting.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(!sealed.contains("storage-fixture-secret"));
    for wrong in [
        context(f.company, Uuid::new_v4(), MeetingCredentialSlot::JoinUrl),
        context(
            CompanyId::new(Uuid::new_v4()),
            meeting.session.as_uuid(),
            MeetingCredentialSlot::JoinUrl,
        ),
        context(
            f.company,
            meeting.session.as_uuid(),
            MeetingCredentialSlot::ApiKey,
        ),
    ] {
        assert!(cipher(1).open_envelope(&wrong, &sealed).is_err());
    }
    let loaded = f.store.meeting_join_url(meeting).await.unwrap().unwrap();
    assert!(
        loaded
            .provider_value()
            .ends_with("pwd=storage-fixture-secret")
    );
    assert!(!format!("{loaded:?}").contains("storage-fixture-secret"));

    let rotating = PostgresPersistence::with_credential_cipher(f.pool().clone(), cipher(2));
    assert_eq!(
        rotating.credential_status().await.unwrap().versions.get(&1),
        Some(&3)
    );
    rotating.rotate_credentials().await.unwrap();
    let rewritten: String =
        sqlx::query_scalar("SELECT encrypted_join_url FROM meeting_sessions WHERE id=$1")
            .bind(meeting.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_ne!(sealed, rewritten);
    assert_eq!(
        rotating.credential_status().await.unwrap().versions.get(&2),
        Some(&3)
    );
    rotating.rotate_credentials().await.unwrap();
    let repeated: String =
        sqlx::query_scalar("SELECT encrypted_join_url FROM meeting_sessions WHERE id=$1")
            .bind(meeting.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(rewritten, repeated);
    assert_eq!(
        rotating
            .meeting_provider_account(f.company, f.account)
            .await
            .unwrap()
            .unwrap()
            .api_key
            .expose_secret(),
        "provider-key-fixture"
    );

    let dispatch = f.dispatch(meeting, None).await;
    let ciphertext: String = sqlx::query_scalar(
        "SELECT encrypted_provider_api_key FROM company_meeting_settings WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(matches!(
        f.store.delete_for_user(f.owner, f.company.as_uuid()).await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        f.store.delete_user_account(f.owner).await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        f.store.delete_user_account(requester).await,
        Err(AppError::Conflict(_))
    ));
    let preserved: String = sqlx::query_scalar(
        "SELECT encrypted_provider_api_key FROM company_meeting_settings WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(ciphertext, preserved);
    assert_eq!(f.jobs(meeting, "dispatch").await, 1);

    let tombstone = "UPDATE meeting_sessions SET status='deleted',terminal_at=clock_timestamp(),requested_by_user_id=NULL,
        consent_confirmed_by_user_id=NULL,meeting_title=NULL,encrypted_join_url=NULL,
        provider_account_id=NULL,provider_request_id=NULL,provider_dispatched_at=NULL,capture_reserved_at=NULL WHERE id=$1";
    assert_constraint(
        sqlx::query(tombstone)
            .bind(meeting.session.as_uuid())
            .execute(f.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_transition_guard",
    );
    assert!(
        f.store
            .record_meeting_dispatch_handle(dispatch, ProviderSessionHandle::random())
            .await
            .unwrap()
    );
    assert_eq!(f.jobs(meeting, "leave_provider").await, 1);
    assert_eq!(f.jobs(meeting, "purge_provider").await, 1);
}

#[tokio::test]
async fn meeting_domain_and_schema_audit_refuses_direct_dml_and_rolls_back_with_transition() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let meeting = f.remote(f.owner).await;
    for statement in [
        "UPDATE meeting_audit SET actor_kind='worker'",
        "DELETE FROM meeting_audit",
        "TRUNCATE meeting_audit",
        "INSERT INTO meeting_audit(company_id,meeting_session_id,action,operation_key,actor_id,actor_kind,outcome)
            VALUES (gen_random_uuid(),gen_random_uuid(),'meeting.forged','any',gen_random_uuid(),'user','committed')",
    ] {
        assert_constraint(sqlx::query(statement).execute(f.pool()).await.unwrap_err(),"meeting_audit_append_only");
    }
    let dispatch = f.reservation(f.enqueue_dispatch(meeting, WorkerId::random()).await);
    let mut tx = f.pool().begin().await.unwrap();
    assert!(begin_dispatch_on(&mut tx, dispatch).await.unwrap());
    tx.rollback().await.unwrap();
    assert_eq!(f.session_status(meeting).await, "scheduled");
    assert_eq!(f.jobs(meeting, "poll_provider").await, 0);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM meeting_audit WHERE meeting_session_id=$1")
            .bind(meeting.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn meeting_domain_and_schema_sibling_thread_and_unverified_object_cannot_be_committed() {
    use crate::entities::creation::CreationProvenance;
    use sha2::Digest;

    let fixture = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let meeting = fixture.remote(fixture.owner).await;
    let primary = Uuid::new_v4();
    let sibling = Uuid::new_v4();
    let thread = Uuid::new_v4();
    for channel in [primary, sibling] {
        sqlx::query("INSERT INTO channels(id,company_id,name,created_by,department_id)
            SELECT $1,unit.company_id,$3,$4,unit.id FROM departments AS unit WHERE unit.company_id=$2 AND unit.is_root")
            .bind(channel).bind(fixture.company.as_uuid()).bind(format!("Test {channel}"))
            .bind(sqlx::types::Json(CreationProvenance::system())).execute(fixture.pool()).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO threads(id,company_id,channel_id,subject) VALUES ($1,$2,$3,'Sibling fixture')",
    )
    .bind(thread)
    .bind(fixture.company.as_uuid())
    .bind(sibling)
    .execute(fixture.pool())
    .await
    .unwrap();
    assert_constraint(sqlx::query("UPDATE meeting_sessions SET visibility='channel_shared',channel_id=$2,thread_id=$3 WHERE id=$1")
        .bind(meeting.session.as_uuid()).bind(primary).bind(thread).execute(fixture.pool()).await.unwrap_err(),
        "meeting_sessions_transition_guard");
    let create_shared = "INSERT INTO meeting_sessions
        (id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,
         consent_confirmed_by_user_id,visibility,access_level,channel_id,thread_id)
        VALUES ($1,$2,$3,'in_person','recording','Scoped fixture',
                clock_timestamp()-interval '1 second',$3,'channel_shared',1,$4,$5)";
    let scoped_insert = |channel| {
        sqlx::query(create_shared)
            .bind(Uuid::new_v4())
            .bind(fixture.company.as_uuid())
            .bind(fixture.owner)
            .bind(channel)
            .bind(thread)
            .execute(fixture.pool())
    };
    assert_constraint(
        scoped_insert(primary).await.unwrap_err(),
        "meeting_sessions_thread_fk",
    );
    assert_eq!(scoped_insert(sibling).await.unwrap().rows_affected(), 1);

    let local = ScopedMeeting {
        company: fixture.company,
        session: MeetingSessionId::random(),
    };
    sqlx::query("INSERT INTO meeting_sessions
        (id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,
            consent_confirmed_by_user_id,visibility,access_level)
        VALUES ($1,$2,$3,'in_person','recording','Local fixture',clock_timestamp()-interval '1 second',$3,'private_requester',1)")
        .bind(local.session.as_uuid()).bind(fixture.company.as_uuid()).bind(fixture.owner).execute(fixture.pool()).await.unwrap();
    let bytes = b"bounded audio";
    let digest: [u8; 32] = sha2::Sha256::digest(bytes).into();
    let key = audio_chunk_key(local, 0, &digest);
    let hex_digest = digest.iter().fold(String::new(), |mut output, byte| {
        use std::fmt::Write as _;
        write!(output, "{byte:02x}").unwrap();
        output
    });
    assert_eq!(
        key.as_str(),
        format!(
            "meetings/{}/{}/capture/0/{hex_digest}",
            local.company.as_uuid(),
            local.session.as_uuid()
        )
    );

    let record = MeetingObjectReservation {
        meeting: local,
        generation: 1,
        id: Uuid::new_v4(),
        key,
        kind: MeetingObjectKind::AudioChunk,
        byte_len: bytes.len() as i64,
        sha256: digest,
        attempt: Uuid::new_v4(),
        deadline: Utc::now() + Duration::minutes(1),
    };
    let mut tx = fixture.pool().begin().await.unwrap();
    assert!(reserve_meeting_object_on(&mut tx, &record).await.unwrap());
    assert!(!reserve_meeting_object_on(&mut tx, &record).await.unwrap());
    tx.commit().await.unwrap();

    let status_change = "UPDATE meeting_sessions SET status='transcribing' WHERE id=$1";
    assert_constraint(
        sqlx::query(status_change)
            .bind(local.session.as_uuid())
            .execute(fixture.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_transition_guard",
    );
    let mut tx = fixture.pool().begin().await.unwrap();
    assert!(
        verify_meeting_object_on(&mut tx, &record, bytes)
            .await
            .unwrap()
    );
    sqlx::query("INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state,object_attempt_id)
        VALUES ($1,0,$2,$3,$4,'verified',$5)").bind(local.session.as_uuid()).bind(local.company.as_uuid())
        .bind(record.sha256.as_slice()).bind(record.byte_len as i32).bind(record.id).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state)
        VALUES ($1,1,$2,$3,$4,'verified')").bind(local.session.as_uuid()).bind(local.company.as_uuid())
        .bind(record.sha256.as_slice()).bind(record.byte_len as i32).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    assert_constraint(
        sqlx::query(status_change)
            .bind(local.session.as_uuid())
            .execute(fixture.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_transition_guard",
    );
    sqlx::query("UPDATE meeting_audio_chunks SET object_attempt_id=$2 WHERE meeting_session_id=$1 AND seq=1")
        .bind(local.session.as_uuid()).bind(record.id).execute(fixture.pool()).await.unwrap();
    assert_constraint(
        sqlx::query(status_change)
            .bind(local.session.as_uuid())
            .execute(fixture.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_transition_guard",
    );
    let second = MeetingObjectReservation {
        key: audio_chunk_key(local, 1, &digest),
        id: Uuid::new_v4(),
        attempt: Uuid::new_v4(),
        ..record
    };
    let mut tx = fixture.pool().begin().await.unwrap();
    assert!(reserve_meeting_object_on(&mut tx, &second).await.unwrap());
    assert!(
        verify_meeting_object_on(&mut tx, &second, bytes)
            .await
            .unwrap()
    );
    sqlx::query("UPDATE meeting_audio_chunks SET object_attempt_id=$2 WHERE meeting_session_id=$1 AND seq=1")
        .bind(local.session.as_uuid()).bind(second.id).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO meeting_recordings(company_id,meeting_session_id,mode,mime,next_seq,verified_bytes,
        finish_requested_at,capture_sha256,sealed_at)
        VALUES ($1,$2,'microphone','audio/webm',2,$3,clock_timestamp(),meeting_capture_digest($1,$2),clock_timestamp())")
        .bind(local.company.as_uuid()).bind(local.session.as_uuid()).bind(second.byte_len*2)
        .execute(&mut *tx).await.unwrap();
    sqlx::query(status_change)
        .bind(local.session.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let status = fixture.session_status(local).await;
    assert_eq!(status, "transcribing");
}

#[tokio::test]
async fn meeting_domain_and_schema_rejects_nonwinning_manifest_and_unverified_optional_audio() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let meeting = f.remote(f.owner).await;
    f.dispatch(meeting, Some(ProviderSessionHandle::random()))
        .await;
    let session = meeting.session.as_uuid();
    let company = f.company.as_uuid();
    sqlx::query("UPDATE meeting_sessions SET status='transcribing' WHERE id=$1")
        .bind(session)
        .execute(f.pool())
        .await
        .unwrap();
    let manifest = Uuid::new_v4();
    let stale = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO meeting_manifests(id,company_id,meeting_session_id,generation)
        VALUES ($1,$3,$4,1),($2,$3,$4,2)",
    )
    .bind(manifest)
    .bind(stale)
    .bind(company)
    .bind(session)
    .execute(f.pool())
    .await
    .unwrap();
    let mut audio = Uuid::nil();
    for kind in ["transcript_json", "transcript_markdown", "retained_audio"] {
        let object = Uuid::new_v4();
        let state = if kind == "retained_audio" {
            audio = object;
            "reserved"
        } else {
            "verified"
        };
        sqlx::query("INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,
            byte_len,sha256,write_attempt,write_deadline_at,state)
            VALUES ($1,$2,$3,1,$4,$5,1,decode(repeat('00',32),'hex'),gen_random_uuid(),now()+interval '1 minute',$6)")
            .bind(object).bind(company).bind(session)
            .bind(format!("meetings/{company}/{session}/{kind}")).bind(kind).bind(state)
            .execute(f.pool()).await.unwrap();
        sqlx::query(
            "INSERT INTO meeting_manifest_entries VALUES ($1,$2,$3,$5,$6),($1,$2,$4,$5,$6)",
        )
        .bind(company)
        .bind(session)
        .bind(manifest)
        .bind(stale)
        .bind(object)
        .bind(kind)
        .execute(f.pool())
        .await
        .unwrap();
    }
    let complete = "UPDATE meeting_sessions SET status='completed',manifest_id=$2,terminal_at=clock_timestamp() WHERE id=$1";
    assert_constraint(
        sqlx::query(complete)
            .bind(session)
            .bind(manifest)
            .execute(f.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_transition_guard",
    );
    sqlx::query("UPDATE meeting_objects SET state='verified' WHERE id=$1")
        .bind(audio)
        .execute(f.pool())
        .await
        .unwrap();
    assert_constraint(
        sqlx::query(complete)
            .bind(session)
            .bind(stale)
            .execute(f.pool())
            .await
            .unwrap_err(),
        "meeting_sessions_transition_guard",
    );
    assert_eq!(
        sqlx::query(complete)
            .bind(session)
            .bind(manifest)
            .execute(f.pool())
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    assert_eq!(f.session_status(meeting).await, "completed");
}

#[tokio::test]
async fn meeting_domain_and_schema_drained_meeting_releases_parent_teardown_with_historical_audit()
{
    let fixture = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let meeting = fixture.remote(fixture.owner).await;
    assert!(matches!(
        fixture.store.delete_user_account(fixture.owner).await,
        Err(AppError::Conflict(_))
    ));
    let worker = crate::application::meetings::deletion::MeetingErasureWorker {
        store: fixture.store.clone(),
        storage: None,
        memory: None,
        owner: WorkerId::random(),
    };
    assert!(worker.step().await.unwrap());
    assert_eq!(fixture.session_status(meeting).await, "deleted");
    fixture
        .store
        .delete_user_account(fixture.owner)
        .await
        .unwrap();
    let (company,audit): (i64,i64)=sqlx::query_as("SELECT
        (SELECT count(*) FROM companies WHERE id=$1),
        (SELECT count(*) FROM meeting_audit WHERE company_id=$1 AND meeting_session_id=$2 AND action='meeting.deleted')")
        .bind(fixture.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(fixture.pool()).await.unwrap();
    assert_eq!((company, audit), (0, 1));
}
