BEGIN;
PREPARE retain_cleanup_redrive AS UPDATE meeting_jobs AS job SET state='pending',attempts=0,failure_code=NULL,
                 available_at=clock_timestamp()
             FROM meeting_sessions AS session
             WHERE (job.company_id,job.meeting_session_id,job.generation,job.id)=($1,$2,$3,$4)
               AND (session.company_id,session.id,session.generation)=
                   (job.company_id,job.meeting_session_id,job.generation)
               AND job.state='failed' AND (
                 (job.action IN ('leave_provider','purge_provider') AND session.source='remote_bot'
                    AND (job.action<>'purge_provider' OR NOT EXISTS (
                    SELECT 1 FROM meeting_jobs AS leaving
                    WHERE (leaving.company_id,leaving.meeting_session_id)=(job.company_id,job.meeting_session_id)
                      AND leaving.action='leave_provider' AND leaving.state NOT IN ('done','cancelled')
                )))
                 OR (job.action IN ('purge_objects','fence_capture_uploads') AND session.source='in_person'
                    AND ((job.action='inspect_audio' AND session.status='recording' AND session.deletion_requested_at IS NULL)
                 OR (job.action='purge_objects' AND session.deletion_requested_at IS NULL
                    AND (session.status IN ('completed','cancelled') OR (session.status='failed' AND (
                        EXISTS(SELECT 1 FROM meeting_capture_retirement AS retirement
                          WHERE (retirement.company_id,retirement.meeting_session_id)=(session.company_id,session.id))
                        OR EXISTS(SELECT 1 FROM company_meeting_settings AS settings WHERE settings.company_id=session.company_id
                          AND session.terminal_at+(settings.transcript_retention_days*interval '1 day')<=clock_timestamp())))))
                 OR (job.action='fence_capture_uploads' AND session.status IN ('recording','transcribing','completed','failed')
                        AND session.deletion_requested_at IS NULL)))
                 OR job.action='retire_exports');
PREPARE provider_lifecycle_claim AS WITH candidate AS (
            SELECT job.id FROM meeting_jobs AS job
            WHERE job.action IN ('poll_provider','leave_provider','purge_provider')
                AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                  OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
                AND (job.action<>'purge_provider' OR NOT EXISTS (
                    SELECT 1 FROM meeting_jobs AS leaving
                    WHERE (leaving.company_id,leaving.meeting_session_id)=(job.company_id,job.meeting_session_id)
                      AND leaving.action='leave_provider' AND leaving.state NOT IN ('done','cancelled')
                ))
            ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END,job.id
            LIMIT 1 FOR UPDATE OF job SKIP LOCKED
         )
         UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1, lease_owner=$1,
            lease_execution=gen_random_uuid(), lease_expires_at=clock_timestamp()+interval '60 seconds'
         FROM candidate WHERE job.id=candidate.id
         RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
            job.meeting_session_id,job.generation,job.action;
PREPARE recording_cleanup_claim AS WITH candidate AS (
            SELECT job.id FROM meeting_jobs AS job
            JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=
                (job.company_id,job.meeting_session_id,job.generation)
            WHERE job.action IN ('inspect_audio','purge_objects','fence_capture_uploads') AND session.source='in_person'
              AND ((job.action='inspect_audio' AND session.status='recording' AND session.deletion_requested_at IS NULL)
                 OR (job.action='purge_objects' AND session.deletion_requested_at IS NULL
                    AND (session.status IN ('completed','cancelled') OR (session.status='failed' AND (
                        EXISTS(SELECT 1 FROM meeting_capture_retirement AS retirement
                          WHERE (retirement.company_id,retirement.meeting_session_id)=(session.company_id,session.id))
                        OR EXISTS(SELECT 1 FROM company_meeting_settings AS settings WHERE settings.company_id=session.company_id
                          AND session.terminal_at+(settings.transcript_retention_days*interval '1 day')<=clock_timestamp())))))
                 OR (job.action='fence_capture_uploads' AND session.status IN ('recording','transcribing','completed','failed')
                        AND session.deletion_requested_at IS NULL))
              AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
            ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END, job.id
            LIMIT 1 FOR UPDATE OF job SKIP LOCKED
        ) UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1,lease_owner=$1,
              lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
          FROM candidate WHERE job.id=candidate.id
          RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
            job.meeting_session_id,job.generation,job.action;
PREPARE recording_cleanup_live AS SELECT EXISTS(SELECT 1 FROM meeting_jobs AS job
        JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=
          (job.company_id,job.meeting_session_id,job.generation)
        WHERE (job.company_id,job.meeting_session_id,job.id,job.generation)=($1,$2,$3,$4)
            AND (job.lease_owner,job.lease_execution)=($5,$6) AND job.state='leased'
            AND job.lease_expires_at>clock_timestamp()
            AND ((job.action='inspect_audio' AND session.status='recording' AND session.deletion_requested_at IS NULL)
                 OR (job.action='purge_objects' AND session.deletion_requested_at IS NULL
                    AND (session.status IN ('completed','cancelled') OR (session.status='failed' AND (
                        EXISTS(SELECT 1 FROM meeting_capture_retirement AS retirement
                          WHERE (retirement.company_id,retirement.meeting_session_id)=(session.company_id,session.id))
                        OR EXISTS(SELECT 1 FROM company_meeting_settings AS settings WHERE settings.company_id=session.company_id
                          AND session.terminal_at+(settings.transcript_retention_days*interval '1 day')<=clock_timestamp())))))
                 OR (job.action='fence_capture_uploads' AND session.status IN ('recording','transcribing','completed','failed')
                        AND session.deletion_requested_at IS NULL)));
PREPARE retire_cancelled_writer AS UPDATE meeting_jobs SET state='cancelled',
            failure_code=CASE WHEN action='fence_capture_uploads' THEN NULL ELSE failure_code END,
            lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
            WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND action IN ('dispatch','inspect_audio','fence_capture_uploads')
                AND (state IN ('pending','leased') OR (action='fence_capture_uploads' AND state='failed'));
EXECUTE retain_cleanup_redrive(gen_random_uuid(),gen_random_uuid(),1,gen_random_uuid());
ROLLBACK;
