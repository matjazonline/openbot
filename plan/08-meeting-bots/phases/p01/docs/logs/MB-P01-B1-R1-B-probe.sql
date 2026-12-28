BEGIN;
INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level)
SELECT gen_random_uuid(),company_id,requested_by_user_id,'in_person','recording','Two chunks',now(),consent_confirmed_by_user_id,visibility,access_level FROM meeting_sessions WHERE source='remote_bot';
INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,byte_len,sha256,write_attempt,write_deadline_at,state)
SELECT gen_random_uuid(),company_id,id,1,'meetings/' || company_id || '/' || id || '/capture/0/' || repeat('00',32),'audio_chunk',1,decode(repeat('00',32),'hex'),gen_random_uuid(),now()+interval '1 minute','verified' FROM meeting_sessions WHERE source='in_person';
INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state,object_attempt_id)
SELECT meeting_session_id,0,company_id,sha256,1,'verified',id FROM meeting_objects
UNION ALL SELECT meeting_session_id,1,company_id,sha256,1,'verified',NULL FROM meeting_objects;
UPDATE meeting_sessions SET status='transcribing' WHERE source='in_person';
SELECT status,count(*) AS chunks, count(object_attempt_id) AS attempts FROM meeting_sessions JOIN meeting_audio_chunks ON id=meeting_session_id GROUP BY status;
INSERT INTO meeting_manifests(id,company_id,meeting_session_id,generation) SELECT gen_random_uuid(),company_id,id,2 FROM meeting_sessions WHERE source='in_person';
INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,byte_len,sha256,write_attempt,write_deadline_at,state)
SELECT gen_random_uuid(),company_id,id,1,'meetings/' || company_id || '/' || id || '/' || kind,kind,1,decode(repeat('00',32),'hex'),gen_random_uuid(),now()+interval '1 minute',CASE WHEN kind='retained_audio' THEN 'reserved' ELSE 'verified' END FROM meeting_sessions CROSS JOIN unnest(ARRAY['transcript_json','transcript_markdown','retained_audio']) AS kinds(kind) WHERE source='in_person';
INSERT INTO meeting_manifest_entries SELECT object.company_id,object.meeting_session_id,manifest.id,object.id,object.kind FROM meeting_objects AS object JOIN meeting_manifests AS manifest USING(meeting_session_id) WHERE object.kind<>'audio_chunk';
UPDATE meeting_sessions SET status='completed',manifest_id=(SELECT id FROM meeting_manifests),terminal_at=now() WHERE source='in_person';
SELECT session.status,session.generation,manifest.generation AS manifest_generation,object.state AS retained_audio FROM meeting_sessions AS session JOIN meeting_manifests AS manifest ON session.manifest_id=manifest.id JOIN meeting_objects AS object ON object.meeting_session_id=session.id WHERE object.kind='retained_audio';
ROLLBACK;
