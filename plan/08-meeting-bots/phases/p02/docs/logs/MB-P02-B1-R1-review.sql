-- Isolated PostgreSQL replay of production SQL from recording.rs, without calling the worker.
BEGIN;
SELECT gen_random_uuid() AS actor,gen_random_uuid() AS company,gen_random_uuid() AS meeting, gen_random_uuid() AS sealed \gset
INSERT INTO users (id,username,email) VALUES (:'actor','r1','r1@example.test');
INSERT INTO companies(id,user_id,name,slug) VALUES(:'company',:'actor','Review','review');
INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,capture_deadline_at)
SELECT id,:'company',:'actor','in_person','recording','Review',now(),:'actor','private_requester',0,now()+interval '60 minutes' FROM unnest(ARRAY[:'meeting'::uuid,:'sealed'::uuid]) AS id;
INSERT INTO meeting_recordings(company_id,meeting_session_id,mode,verified_bytes,next_seq,mime)
SELECT company_id,id,'microphone',129,129,'audio/webm' FROM meeting_sessions WHERE company_id=:'company';
INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,byte_len,sha256,write_attempt,write_deadline_at,write_settled_at,state)
SELECT gen_random_uuid(),company_id,id,1,'meetings/'||company_id||'/'||id||'/capture/'||s||'/'||repeat('00',32),'audio_chunk',1,decode(repeat('00',32),'hex'),gen_random_uuid(),clock_timestamp()+interval '30 seconds',clock_timestamp(),'verified'
FROM meeting_sessions CROSS JOIN generate_series(0,128) AS s WHERE company_id=:'company';
INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state,object_attempt_id)
SELECT meeting_session_id,split_part(object_key,'/',5)::int,company_id,sha256,1,'verified',id FROM meeting_objects WHERE company_id=:'company';
UPDATE meeting_recordings SET finish_requested_at=clock_timestamp(),sealed_at=clock_timestamp() WHERE meeting_session_id=:'sealed';
UPDATE meeting_sessions SET status='transcribing' WHERE id=:'sealed';
UPDATE meeting_audio_chunks SET sha256=decode(repeat('aa',32),'hex') WHERE meeting_session_id=:'sealed' AND seq=0;
SELECT status,sealed_at IS NOT NULL AS sealed,chunk.sha256<>obj.sha256 AS altered_after_seal
FROM meeting_sessions sess JOIN meeting_recordings rec ON rec.meeting_session_id=sess.id JOIN meeting_audio_chunks chunk ON chunk.meeting_session_id=sess.id JOIN meeting_objects obj ON obj.id=chunk.object_attempt_id WHERE sess.id=:'sealed' AND chunk.seq=0;
UPDATE meeting_sessions SET status='cancelled', terminal_at=clock_timestamp() WHERE id=:'meeting';
INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action) VALUES(:'company',:'meeting',1,'purge_objects');
DO $$ DECLARE j record; obj record; iteration int; BEGIN FOR iteration IN 1..17 LOOP
UPDATE meeting_jobs SET available_at=clock_timestamp()-interval '1 second' WHERE action='purge_objects';
WITH candidate AS (
            SELECT job.id FROM meeting_jobs AS job
            JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=
                (job.company_id,job.meeting_session_id,job.generation)
            WHERE job.action IN ('inspect_audio','purge_objects') AND session.source='in_person'
              AND ((job.action='inspect_audio' AND session.status='recording' AND session.deletion_requested_at IS NULL)
                 OR (job.action='purge_objects' AND session.status='cancelled'))
              AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
            ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END, job.id
            LIMIT 1 FOR UPDATE OF job SKIP LOCKED
        ) UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1,lease_owner=gen_random_uuid(),
              lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
          FROM candidate WHERE job.id=candidate.id
          RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
            job.meeting_session_id,job.generation,job.action INTO j;
IF NOT FOUND THEN RAISE NOTICE 'No lease at iteration %',iteration; EXIT; END IF;
FOR obj IN SELECT object_key FROM meeting_objects
             WHERE (company_id,meeting_session_id)=(j.company_id,j.meeting_session_id) AND state<>'purged'
             GROUP BY object_key HAVING bool_and(write_settled_at IS NOT NULL OR state<>'reserved')
             ORDER BY object_key LIMIT 8 LOOP
UPDATE meeting_objects SET state='purged' WHERE (company_id,meeting_session_id,object_key)=(j.company_id,j.meeting_session_id,obj.object_key)
            AND (write_settled_at IS NOT NULL OR state<>'reserved');
END LOOP;
IF EXISTS (SELECT 1 FROM meeting_objects WHERE meeting_session_id=j.meeting_session_id AND state<>'purged') THEN UPDATE meeting_jobs SET
            state=CASE WHEN 'pending'='pending' AND attempts>=16 THEN 'failed' ELSE 'pending' END,
            failure_code=CASE WHEN 'pending'='done' THEN NULL ELSE 'object_purge_unresolved' END,
            available_at=clock_timestamp()+least(2^least(attempts,7),180)*interval '1 second',
            lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        WHERE (company_id,meeting_session_id,id,generation)=(j.company_id,j.meeting_session_id,j.id,j.generation)
            AND (lease_owner,lease_execution)=(j.lease_owner,j.lease_execution) AND state='leased' AND lease_expires_at>clock_timestamp(); END IF; END LOOP; END $$;
SELECT state,attempts,(SELECT count(*) FROM meeting_objects WHERE meeting_session_id=:'meeting' AND state<>'purged') AS remaining FROM meeting_jobs WHERE meeting_session_id=:'meeting'; ROLLBACK;
