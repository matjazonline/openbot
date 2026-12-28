BEGIN;
LOCK TABLE meeting_jobs IN SHARE MODE;
PREPARE retained_provider_job AS
    SELECT id,generation,state,attempts FROM meeting_jobs
    WHERE (company_id,meeting_session_id,action)=($1,$2,'purge_provider');
PREPARE retained_provider_identity AS
    SELECT provider_request_id,provider_session_id,generation FROM meeting_sessions
    WHERE (company_id,id)=($1,$2);
PREPARE erasure_coordinator AS
    SELECT id FROM meeting_jobs WHERE (company_id,meeting_session_id,action)=($1,$2,'erase');
ROLLBACK;
