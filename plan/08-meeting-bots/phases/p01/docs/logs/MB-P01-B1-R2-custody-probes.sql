BEGIN;
DO $$
DECLARE
    f_company uuid := '00000000-0000-4000-8000-000000000002';
    f_owner uuid := '00000000-0000-4000-8000-000000000001';
    f_session uuid := gen_random_uuid();
    first_attempt uuid := gen_random_uuid();
    second_attempt uuid := gen_random_uuid();
    manifest_good uuid := gen_random_uuid();
    manifest_other uuid := gen_random_uuid();
    f_audio uuid := gen_random_uuid();
    f_digest bytea := decode(repeat('00',32),'hex');
    refusal text;
BEGIN
    INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level)
    VALUES(f_session,f_company,f_owner,'in_person','recording','Two attempts',now(),f_owner,'private_requester',1);
    INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,byte_len,sha256,write_attempt,write_deadline_at,state)
    SELECT attempt,f_company,f_session,1,'meetings/' || f_company || '/' || f_session || '/capture/' || seq || '/' || encode(f_digest,'hex'),
        'audio_chunk',1,f_digest,gen_random_uuid(),now()+interval '1 minute','verified'
    FROM (VALUES (0,first_attempt),(1,second_attempt)) AS ordered(seq,attempt);
    INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state,object_attempt_id)
    VALUES (f_session,0,f_company,f_digest,1,'verified',first_attempt),(f_session,1,f_company,f_digest,1,'verified',first_attempt);
    BEGIN
        UPDATE meeting_sessions SET status='transcribing' WHERE id=f_session;
        RAISE EXCEPTION 'a reused sequence key was accepted';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS refusal=CONSTRAINT_NAME;
        IF refusal <> 'meeting_sessions_transition_guard' THEN RAISE; END IF;
    END;
    UPDATE meeting_audio_chunks SET object_attempt_id=second_attempt WHERE meeting_session_id=f_session AND seq=1;
    UPDATE meeting_sessions SET status='transcribing' WHERE id=f_session;
    INSERT INTO meeting_manifests(id,company_id,meeting_session_id,generation)
    VALUES (manifest_good,f_company,f_session,1),(manifest_other,f_company,f_session,2);
    INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,byte_len,sha256,write_attempt,write_deadline_at,state)
    SELECT CASE WHEN kind='retained_audio' THEN f_audio ELSE gen_random_uuid() END,
        f_company,f_session,1,'meetings/' || f_company || '/' || f_session || '/' || kind,kind,1,f_digest,
        gen_random_uuid(),now()+interval '1 minute',CASE WHEN kind='retained_audio' THEN 'reserved' ELSE 'verified' END
    FROM unnest(ARRAY['transcript_json','transcript_markdown','retained_audio']) AS kinds(kind);
    INSERT INTO meeting_manifest_entries
    SELECT f_company,f_session,manifest.id,object.id,object.kind FROM meeting_manifests AS manifest
    JOIN meeting_objects AS object USING (meeting_session_id) WHERE manifest.meeting_session_id=f_session AND object.kind <> 'audio_chunk';
    BEGIN
        UPDATE meeting_sessions SET status='completed',manifest_id=manifest_good,terminal_at=now() WHERE id=f_session;
        RAISE EXCEPTION 'unverified optional audio was accepted';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS refusal=CONSTRAINT_NAME;
        IF refusal <> 'meeting_sessions_transition_guard' THEN RAISE; END IF;
    END;
    UPDATE meeting_objects SET state='verified' WHERE id=f_audio;
    BEGIN
        UPDATE meeting_sessions SET status='completed',manifest_id=manifest_other,terminal_at=now() WHERE id=f_session;
        RAISE EXCEPTION 'an unrelated manifest generation was accepted';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS refusal=CONSTRAINT_NAME;
        IF refusal <> 'meeting_sessions_transition_guard' THEN RAISE; END IF;
    END;
    UPDATE meeting_sessions SET status='completed',manifest_id=manifest_good,terminal_at=now() WHERE id=f_session;
    RAISE NOTICE 'Refused bad chunk and manifest custody and accepted matching verified controls.';
END $$;
ROLLBACK;
