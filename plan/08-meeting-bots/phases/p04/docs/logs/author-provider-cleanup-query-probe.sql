
BEGIN;
CREATE TEMP TABLE meeting_jobs(company_id uuid, meeting_session_id uuid, generation bigint, action text, state text DEFAULT 'pending',
    UNIQUE (company_id,meeting_session_id,action,generation));
INSERT INTO meeting_jobs VALUES ('f6530000-0000-0000-0000-000000000001','f6530000-0000-0000-0000-000000000002',1,'dispatch','done');
PREPARE original AS INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action)
             SELECT $1,$2,$3,action FROM unnest($4::text[]) AS action
             WHERE NOT EXISTS (SELECT 1 FROM meeting_jobs AS previous
                WHERE (previous.company_id,previous.meeting_session_id,previous.action)=($1,$2,action)
                  AND previous.state<>'cancelled')
             ON CONFLICT (company_id,meeting_session_id,action,generation) DO NOTHING;
PREPARE current AS INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action)
             SELECT $1,$2,$3,requested.action FROM unnest($4::text[]) AS requested(action)
             WHERE NOT EXISTS (SELECT 1 FROM meeting_jobs AS previous
                WHERE (previous.company_id,previous.meeting_session_id,previous.action)=($1,$2,requested.action)
                  AND previous.state<>'cancelled')
             ON CONFLICT (company_id,meeting_session_id,action,generation) DO NOTHING;
EXECUTE original('f6530000-0000-0000-0000-000000000001','f6530000-0000-0000-0000-000000000002',2,ARRAY['leave_provider','purge_provider']::text[]);
SELECT 'earlier query with completed dispatch only', (SELECT coalesce(string_agg(action || ':' || generation::text || ':' || state,', ' ORDER BY action,generation),'') FROM meeting_jobs) AS jobs;
DO $probe$ BEGIN
   IF (SELECT count(*) FROM meeting_jobs)<>1 THEN RAISE EXCEPTION 'earlier query control invalid'; END IF;
END $probe$;
EXECUTE current('f6530000-0000-0000-0000-000000000001','f6530000-0000-0000-0000-000000000002',2,ARRAY['leave_provider','purge_provider']::text[]);
SELECT 'current query adds leave and purge', (SELECT coalesce(string_agg(action || ':' || generation::text || ':' || state,', ' ORDER BY action,generation),'') FROM meeting_jobs) AS jobs;
DO $probe$ BEGIN
   IF (SELECT count(*) FROM meeting_jobs WHERE action IN ('leave_provider','purge_provider'))<>2
   THEN RAISE EXCEPTION 'independent cleanup obligations were not created'; END IF;
END $probe$;
DELETE FROM meeting_jobs WHERE generation=2;
INSERT INTO meeting_jobs VALUES ('f6530000-0000-0000-0000-000000000001','f6530000-0000-0000-0000-000000000002',1,'leave_provider','cancelled'),('f6530000-0000-0000-0000-000000000001','f6530000-0000-0000-0000-000000000002',1,'purge_provider','done');
EXECUTE current('f6530000-0000-0000-0000-000000000001','f6530000-0000-0000-0000-000000000002',2,ARRAY['leave_provider','purge_provider']::text[]);
EXECUTE current('f6530000-0000-0000-0000-000000000001','f6530000-0000-0000-0000-000000000002',2,ARRAY['leave_provider','purge_provider']::text[]);
SELECT 'replayed query reuses prior exact purge and replaces cancelled leave', (SELECT coalesce(string_agg(action || ':' || generation::text || ':' || state,', ' ORDER BY action,generation),'') FROM meeting_jobs) AS jobs;
DO $probe$ BEGIN
   IF (SELECT count(*) FROM meeting_jobs WHERE generation=2 AND action='leave_provider')<>1
       OR (SELECT count(*) FROM meeting_jobs WHERE action='purge_provider')<>1
   THEN RAISE EXCEPTION 'cleanup replay changed scope'; END IF;
END $probe$;
ROLLBACK;
