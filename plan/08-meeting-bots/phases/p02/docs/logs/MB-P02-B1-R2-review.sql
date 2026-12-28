-- Isolated PostgreSQL replay of production statement sequences. No application, credentials, or remote calls.
BEGIN;
SELECT gen_random_uuid() AS actor,gen_random_uuid() AS company,gen_random_uuid() AS meeting, gen_random_uuid() AS scheduled, gen_random_uuid() AS account,gen_random_uuid() AS rule \gset
INSERT INTO users (id,username,email) VALUES (:'actor','r2','r2@example.test');
INSERT INTO companies(id,user_id,name,slug) VALUES(:'company',:'actor','Review','review');
INSERT INTO company_meeting_settings(company_id,enabled,remote_enabled,provider_account_id,provider_kind,encrypted_provider_api_key,encrypted_webhook_secret) VALUES(:'company',true,true,:'account','recall','example','example');
INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,platform,encrypted_join_url,capture_reserved_at)
VALUES(:'meeting',:'company',:'actor','remote_bot','scheduled','Review',now(),:'actor','private_requester',0,'zoom','test',clock_timestamp());
UPDATE meeting_sessions SET status='dispatching',provider_request_id=gen_random_uuid(),provider_account_id=:'account',provider_dispatched_at=now() WHERE id=:'meeting';
UPDATE meeting_sessions SET status='in_call',provider_session_id=gen_random_uuid() WHERE id=:'meeting';
UPDATE company_meeting_settings SET enabled=false,remote_enabled=false,revision=revision+1;
UPDATE company_meeting_settings SET enabled=true,remote_enabled=true,revision=revision+1;
SELECT count(*) AS drain_candidates_before_ready FROM (SELECT session.company_id,session.id FROM meeting_sessions AS session
            JOIN company_meeting_settings AS settings ON settings.company_id=session.company_id
            WHERE session.deletion_requested_at IS NULL
              AND ((session.status IN ('scheduled','dispatching','waiting_room','in_call')
                    AND (NOT settings.remote_enabled OR session.capture_source_epoch<>settings.remote_capture_epoch))
                OR (session.status='recording'
                    AND (NOT settings.in_person_enabled OR session.capture_source_epoch<>settings.in_person_capture_epoch)))
            ORDER BY session.updated_at,session.id LIMIT 1) AS d;
UPDATE meeting_sessions SET provider_capture_ended_at=coalesce(provider_capture_ended_at,clock_timestamp()),
           capture_reserved_at=NULL, updated_at=clock_timestamp()
         WHERE (company_id,id,generation)=(:'company', :'meeting',1) AND status <> 'deleted'
         RETURNING provider_capture_ended_at;
UPDATE meeting_sessions SET status='transcribing', provider_event_at=greatest(provider_event_at,clock_timestamp()),
            terminal_at=CASE WHEN false THEN clock_timestamp() ELSE terminal_at END,
            failure_reason=CASE 'transcribing' WHEN 'failed' THEN 'provider_capture_failed'
                WHEN 'denied_permission' THEN 'provider_permission_denied' ELSE failure_reason END,
            updated_at=clock_timestamp()
         WHERE (company_id,id,generation)=(:'company', :'meeting',1) AND status='in_call' AND deletion_requested_at IS NULL;
INSERT INTO meeting_jobs (company_id,meeting_session_id,generation,action,available_at)
         VALUES (:'company', :'meeting',1,'retrieve_transcript',clock_timestamp() + (0::bigint * interval '1 second'))
         ON CONFLICT (company_id,meeting_session_id,action,generation) DO NOTHING;
SELECT count(*) AS drain_candidates_after_ready FROM (SELECT session.company_id,session.id FROM meeting_sessions AS session
            JOIN company_meeting_settings AS settings ON settings.company_id=session.company_id
            WHERE session.deletion_requested_at IS NULL
              AND ((session.status IN ('scheduled','dispatching','waiting_room','in_call')
                    AND (NOT settings.remote_enabled OR session.capture_source_epoch<>settings.remote_capture_epoch))
                OR (session.status='recording'
                    AND (NOT settings.in_person_enabled OR session.capture_source_epoch<>settings.in_person_capture_epoch)))
            ORDER BY session.updated_at,session.id LIMIT 1) AS d;
SELECT s.status,s.capture_source_epoch,settings.remote_capture_epoch, j.action,j.state FROM meeting_sessions s JOIN company_meeting_settings settings USING(company_id) JOIN meeting_jobs j ON j.meeting_session_id=s.id;
INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,platform,encrypted_join_url,scheduled_start_at)
VALUES(:'scheduled',:'company',:'actor','remote_bot','scheduled','Upcoming',now(),:'actor','private_requester',0,'zoom','test',now()+interval '30 seconds');
INSERT INTO meeting_calendar_rules(id,company_id,user_id,integration_account_id,use_grant_id,account_authorization,grant_revision,calendar_provider,calendar_id,access_level,default_visibility,consent_confirmed_at,enabled,attempts,lease_owner,lease_execution,lease_expires_at)
VALUES(:'rule',:'company',:'actor',gen_random_uuid(),gen_random_uuid(),1,1,'google_calendar','primary',0,'private_requester',now(),true,8,gen_random_uuid(),gen_random_uuid(),now()-interval '10 seconds');
INSERT INTO meeting_calendar_occurrences(company_id,rule_id,calendar_id,occurrence_key,event_id,meeting_session_id,rule_revision,observed_start_at,eligible)
VALUES(:'company',:'rule','primary','event:a','a',:'scheduled',1,now()+interval '30 seconds',true);
INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action) VALUES(:'company',:'scheduled',1,'dispatch');
WITH exhausted AS (
                SELECT rule.id FROM meeting_calendar_rules AS rule
                WHERE rule.enabled AND rule.attempts>=8
                    AND ((rule.lease_execution IS NULL AND rule.next_sync_at<=clock_timestamp())
                        OR rule.lease_expires_at<=clock_timestamp())
                ORDER BY COALESCE(rule.lease_expires_at,rule.next_sync_at),rule.id
                LIMIT 1 FOR UPDATE OF rule SKIP LOCKED
            ), retired AS (
                UPDATE meeting_calendar_rules AS rule SET enabled=false,configuration_revision=NULL,
                    lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
                FROM exhausted WHERE rule.id=exhausted.id
            ), ready AS (
                SELECT rule.id FROM meeting_calendar_rules AS rule
                JOIN company_meeting_settings AS settings ON settings.company_id=rule.company_id
                WHERE rule.enabled AND settings.enabled AND settings.remote_enabled AND rule.attempts<8
                  AND ((rule.lease_execution IS NULL AND rule.next_sync_at<=clock_timestamp())
                    OR rule.lease_expires_at<=clock_timestamp())
                ORDER BY COALESCE(rule.lease_expires_at,rule.next_sync_at),rule.id
                LIMIT 1 FOR UPDATE OF rule SKIP LOCKED
            ) UPDATE meeting_calendar_rules AS rule SET attempts=attempts+1,lease_owner=gen_random_uuid(),
                  lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
              FROM ready WHERE rule.id=ready.id
              RETURNING rule.id,rule.company_id,rule.lease_owner,rule.lease_execution,rule.lease_expires_at,
                        rule.rule_revision,clock_timestamp() AS starts_at;
WITH candidate AS (
                SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
                  ON (session.company_id,session.id,session.generation)=
                     (job.company_id,job.meeting_session_id,job.generation)
                WHERE job.action='dispatch' AND session.status='scheduled' AND session.deletion_requested_at IS NULL
                  AND EXISTS (SELECT 1 FROM company_meeting_settings AS settings
                    WHERE settings.company_id=session.company_id AND settings.enabled AND settings.remote_enabled
                      AND session.capture_source_epoch=settings.remote_capture_epoch)
                  AND NOT EXISTS (SELECT 1 FROM meeting_calendar_occurrences AS occurrence
                    WHERE (occurrence.company_id,occurrence.meeting_session_id)=(session.company_id,session.id)
                      AND NOT occurrence.eligible)
                  AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                    OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
                ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END,job.id
                LIMIT 1 FOR UPDATE OF job SKIP LOCKED
             )
             UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1,
                 lease_owner=gen_random_uuid(),lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
             FROM candidate WHERE job.id=candidate.id
             RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
                 job.meeting_session_id,job.generation;
SELECT r.enabled, o.eligible, j.attempts,j.state FROM meeting_calendar_rules r JOIN meeting_calendar_occurrences o ON o.rule_id=r.id JOIN meeting_jobs j USING(meeting_session_id);
UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second' WHERE action='dispatch';
WITH candidate AS (
                SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
                  ON (session.company_id,session.id,session.generation)=
                     (job.company_id,job.meeting_session_id,job.generation)
                WHERE job.action='dispatch' AND session.status='scheduled' AND session.deletion_requested_at IS NULL
                  AND EXISTS (SELECT 1 FROM company_meeting_settings AS settings
                    WHERE settings.company_id=session.company_id AND settings.enabled AND settings.remote_enabled
                      AND session.capture_source_epoch=settings.remote_capture_epoch)
                  AND NOT EXISTS (SELECT 1 FROM meeting_calendar_occurrences AS occurrence
                    WHERE (occurrence.company_id,occurrence.meeting_session_id)=(session.company_id,session.id)
                      AND NOT occurrence.eligible)
                  AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                    OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
                ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END,job.id
                LIMIT 1 FOR UPDATE OF job SKIP LOCKED
             )
             UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1,
                 lease_owner=gen_random_uuid(),lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
             FROM candidate WHERE job.id=candidate.id
             RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
                 job.meeting_session_id,job.generation;
SELECT r.enabled, o.eligible, j.attempts,j.state FROM meeting_calendar_rules r JOIN meeting_calendar_occurrences o ON o.rule_id=r.id JOIN meeting_jobs j USING(meeting_session_id);
UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second' WHERE action='dispatch';
ROLLBACK;
