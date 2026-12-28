BEGIN;
DO $$
DECLARE
    actor uuid := gen_random_uuid();
    tenant uuid := gen_random_uuid();
    session uuid := gen_random_uuid();
    attempt uuid := gen_random_uuid();
    digest bytea := sha256(convert_to('known private bytes','UTF8'));
    receipt bytea;
    disabled_epoch bigint;
    violated text;
    statement text;
BEGIN
    INSERT INTO users (id,username,email) VALUES (actor,'capture_probe','capture_probe@example.test');
    INSERT INTO companies(id,user_id,name,slug) VALUES(tenant,actor,'Capture probe','capture-probe');
    INSERT INTO company_meeting_settings(company_id,enabled,in_person_enabled) VALUES(tenant,true,true);
    INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,
        consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,capture_deadline_at)
    VALUES(session,tenant,actor,'in_person','recording','Capture probe',clock_timestamp(),actor,'private_requester',0,
        clock_timestamp()+interval '60 minutes');
    INSERT INTO meeting_recordings(company_id,meeting_session_id,mode,verified_bytes,next_seq,mime)
    VALUES(tenant,session,'microphone',19,1,'audio/webm');
    INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,byte_len,sha256,write_attempt,
        write_deadline_at,write_settled_at,state)
    VALUES(attempt,tenant,session,1,'meetings/'||tenant||'/'||session||'/capture/0/'||encode(digest,'hex'),
        'audio_chunk',19,digest,gen_random_uuid(),clock_timestamp()+interval '30 seconds',clock_timestamp(),'verified');
    INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state,object_attempt_id)
    VALUES(session,0,tenant,digest,19,'verified',attempt);
    UPDATE meeting_recordings SET finish_requested_at=clock_timestamp(),sealed_at=clock_timestamp(),
        capture_sha256=meeting_capture_digest(tenant,session) WHERE meeting_session_id=session RETURNING capture_sha256 INTO receipt;
    UPDATE meeting_sessions SET status='transcribing' WHERE id=session;
    ASSERT receipt IS NOT NULL AND meeting_capture_digest(tenant,session)=receipt;
    FOREACH statement IN ARRAY ARRAY[
        'UPDATE meeting_audio_chunks SET seq=4 WHERE meeting_session_id=$1',
        'UPDATE meeting_audio_chunks SET object_attempt_id=NULL WHERE meeting_session_id=$1',
        'DELETE FROM meeting_audio_chunks WHERE meeting_session_id=$1',
        'UPDATE meeting_objects SET byte_len=20 WHERE meeting_session_id=$1',
        'UPDATE meeting_objects SET object_key=object_key||''x'' WHERE meeting_session_id=$1',
        'UPDATE meeting_recordings SET verified_bytes=2 WHERE meeting_session_id=$1',
        'UPDATE meeting_recordings SET inspected_duration_ms=1 WHERE meeting_session_id=$1'
    ] LOOP
        BEGIN
            EXECUTE statement USING session;
            RAISE EXCEPTION 'mutation unexpectedly managed to execute: %',statement;
        EXCEPTION WHEN check_violation THEN
            GET STACKED DIAGNOSTICS violated=CONSTRAINT_NAME;
            ASSERT violated IN ('meeting_capture_ledger_immutable','meeting_capture_facts_immutable');
        END;
    END LOOP;
    RAISE NOTICE 'sealed capture stays immutable across all seven attempted mutations';
    UPDATE company_meeting_settings SET enabled=false,in_person_enabled=false WHERE company_id=tenant
        RETURNING in_person_capture_epoch INTO disabled_epoch;
    UPDATE company_meeting_settings SET enabled=true,in_person_enabled=true WHERE company_id=tenant;
    ASSERT EXISTS(SELECT 1 FROM company_meeting_settings AS settings JOIN meeting_sessions AS capture
        ON capture.company_id=settings.company_id WHERE capture.id=session AND settings.enabled AND settings.in_person_enabled
        AND settings.in_person_capture_epoch=disabled_epoch AND capture.capture_source_epoch<settings.in_person_capture_epoch);
    RAISE NOTICE 'source disable epoch survives immediate reactivation';
END $$;
ROLLBACK;
