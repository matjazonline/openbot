-- Isolated PostgreSQL replay of production statement sequences. No application, credentials, or remote calls.
BEGIN;
SELECT gen_random_uuid() AS actor,gen_random_uuid() AS company,gen_random_uuid() AS meeting, gen_random_uuid() AS scheduled, gen_random_uuid() AS account,gen_random_uuid() AS rule \gset
INSERT INTO users (id,username,email) VALUES (:'actor','r2','r2@example.test');
INSERT INTO companies(id,user_id,name,slug) VALUES(:'company',:'actor','Review','review');
INSERT INTO company_meeting_settings(company_id,enabled,remote_enabled,provider_account_id,provider_kind,encrypted_provider_api_key,encrypted_webhook_secret) VALUES(:'company',true,true,:'account','recall','example','example');

INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,platform,encrypted_join_url,scheduled_start_at)
VALUES(:'scheduled',:'company',:'actor','remote_bot','scheduled','Upcoming',now(),:'actor','private_requester',0,'zoom','test',now()+interval '30 seconds');
INSERT INTO meeting_calendar_rules(id,company_id,user_id,integration_account_id,use_grant_id,account_authorization,grant_revision,calendar_provider,calendar_id,access_level,default_visibility,consent_confirmed_at,enabled,attempts,lease_owner,lease_execution,lease_expires_at)
VALUES(:'rule',:'company',:'actor',gen_random_uuid(),gen_random_uuid(),1,1,'google_calendar','primary',0,'private_requester',now(),true,8,gen_random_uuid(),gen_random_uuid(),now()-interval '10 seconds');
INSERT INTO meeting_calendar_occurrences(company_id,rule_id,calendar_id,occurrence_key,event_id,meeting_session_id,rule_revision,observed_start_at,eligible)
VALUES(:'company',:'rule','primary','event:a','a',:'scheduled',1,now()+interval '30 seconds',true);
INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action) VALUES(:'company',:'scheduled',1,'dispatch');

INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,platform,encrypted_join_url,scheduled_start_at)
VALUES(:'meeting',:'company',:'actor','remote_bot','scheduled','Manual',now(),:'actor','private_requester',0,'zoom','test',now()+interval '30 seconds');
INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action) VALUES(:'company',:'meeting',1,'dispatch');

\echo Exhausted rule remains enabled + eligible before bounded retirement
SELECT rule.enabled, occurrence.eligible, job.attempts,job.state FROM meeting_calendar_rules AS rule JOIN meeting_calendar_occurrences AS occurrence ON occurrence.rule_id=rule.id JOIN meeting_jobs AS job USING(meeting_session_id);
PREPARE claim AS WITH candidate AS (
                SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
                  ON (session.company_id,session.id,session.generation)=
                     (job.company_id,job.meeting_session_id,job.generation)
                WHERE job.action='dispatch' AND session.status='scheduled' AND session.deletion_requested_at IS NULL
                  AND EXISTS (SELECT 1 FROM company_meeting_settings AS settings
                    WHERE settings.company_id=session.company_id AND settings.enabled AND settings.remote_enabled
                      AND session.capture_source_epoch=settings.remote_capture_epoch)
                  AND NOT EXISTS (SELECT 1 FROM meeting_calendar_occurrences AS occurrence
                    JOIN meeting_calendar_rules AS rule ON (rule.company_id,rule.id)=(occurrence.company_id,occurrence.rule_id)
                    WHERE (occurrence.company_id,occurrence.meeting_session_id)=(session.company_id,session.id)
                      AND (NOT occurrence.eligible OR NOT rule.enabled OR occurrence.rule_revision<>rule.rule_revision
                        OR (rule.attempts>=8 AND COALESCE(rule.lease_expires_at,rule.next_sync_at)<=clock_timestamp())))
                  AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                    OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
                ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END,job.id
                LIMIT 1 FOR UPDATE OF job SKIP LOCKED
             )
             UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1,
                 lease_owner=$1,lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
             FROM candidate WHERE job.id=candidate.id
             RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
                 job.meeting_session_id,job.generation;
\echo Dispatch claims only the eligible manual control
EXECUTE claim(gen_random_uuid());
SELECT count(*)=1 AS manual_control_claimed FROM meeting_jobs WHERE meeting_session_id=:'meeting' AND attempts=1 AND state='leased' \gset
\if :manual_control_claimed
\echo Manual dispatch control leased
\else
SELECT 'manual claim failed'::integer;
\endif
\echo Immediate repeat does not claim still-eligible exhausted calendar work
EXECUTE claim(gen_random_uuid());
PREPARE retire AS WITH exhausted AS (
            SELECT id FROM meeting_calendar_rules
            WHERE enabled AND attempts>=8
              AND ((lease_execution IS NULL AND next_sync_at<=clock_timestamp()) OR lease_expires_at<=clock_timestamp())
            ORDER BY COALESCE(lease_expires_at,next_sync_at),id LIMIT 1 FOR UPDATE SKIP LOCKED
        ) UPDATE meeting_calendar_rules AS rule SET enabled=false,configuration_revision=NULL,
            lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
          FROM exhausted WHERE rule.id=exhausted.id RETURNING rule.company_id,rule.id;
PREPARE release AS UPDATE meeting_jobs AS job SET state='pending',lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        FROM meeting_calendar_occurrences AS occurrence JOIN meeting_sessions AS session
          ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
        WHERE (occurrence.company_id,occurrence.rule_id)=($1,$2) AND session.status='scheduled'
          AND (job.company_id,job.meeting_session_id)=(occurrence.company_id,occurrence.meeting_session_id)
          AND job.action='dispatch' AND job.state='leased';
PREPARE park AS UPDATE meeting_calendar_occurrences AS occurrence SET eligible=false,schedule_revision=schedule_revision+1
        FROM meeting_sessions AS session
        WHERE (occurrence.company_id,occurrence.rule_id)=($1,$2) AND occurrence.eligible
          AND (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
          AND session.status='scheduled';
\echo Exact retirement, dependent release and occurrence park
EXECUTE retire;
EXECUTE release(:'company', :'rule');
EXECUTE park(:'company', :'rule');
\echo Observe matching retired and parked state, force due time and try twice
UPDATE meeting_jobs SET available_at=clock_timestamp()-interval '1 second' WHERE meeting_session_id=:'scheduled';
EXECUTE claim(gen_random_uuid());
EXECUTE claim(gen_random_uuid());
SELECT rule.enabled, occurrence.eligible, job.attempts,job.state FROM meeting_calendar_rules AS rule JOIN meeting_calendar_occurrences AS occurrence ON occurrence.rule_id=rule.id JOIN meeting_jobs AS job USING(meeting_session_id);
SELECT count(*)=1 AS retired_and_unclaimed FROM meeting_calendar_rules AS rule JOIN meeting_calendar_occurrences AS occurrence ON occurrence.rule_id=rule.id JOIN meeting_jobs AS job USING(meeting_session_id) WHERE NOT rule.enabled AND NOT occurrence.eligible AND job.attempts=0 AND job.state='pending' \gset
\if :retired_and_unclaimed
\echo Exhausted dispatch made zero claims before or after retirement
\else
SELECT 'exhausted dispatch claimed'::integer;
\endif
ROLLBACK;
