PREPARE meeting_operations AS WITH jobs AS (
                SELECT count(*) FILTER (WHERE state='pending') AS pending,
                    count(*) FILTER (WHERE state='leased') AS leased,
                    count(*) FILTER (WHERE state='failed') AS failed,
                    count(*) FILTER (WHERE state='outcome_unknown') AS outcome_unknown,
                    count(*) FILTER (WHERE state='pending' AND failure_code=$1
                        AND action IN ('poll_provider','leave_provider','purge_provider'))
                        AS provider_retries_waiting,
                    min(created_at) FILTER (WHERE action IN ('leave_provider','purge_provider',
                        'purge_objects','fence_capture_uploads','retire_exports','erase')) AS oldest_cleanup
                FROM meeting_jobs
                WHERE state IN ('pending','leased','failed','outcome_unknown')
             ), erasures AS (
                SELECT operation.company_id, operation.meeting_session_id, operation.created_at,
                    operation.memory_tenant IS NOT NULL AND operation.memory_erased_at IS NULL
                        AND operation.memory_attempts>=$2
                        AND operation.memory_available_at<=statement_timestamp() AS memory_exhausted
                FROM meeting_erasure_operations operation WHERE operation.finished_at IS NULL
             )
             SELECT jobs.pending,jobs.leased,jobs.failed,jobs.outcome_unknown,jobs.provider_retries_waiting,
                (SELECT count(*) FROM meeting_objects object JOIN erasures
                    USING (company_id,meeting_session_id)
                    WHERE object.state<>'purged' AND object.erasure_attempts>=$2
                      AND object.erasure_available_at<=statement_timestamp()) AS storage_attention,
                (SELECT count(*) FROM erasures WHERE memory_exhausted) AS memory_attention,
                greatest(0,extract(epoch FROM statement_timestamp()-least(
                    jobs.oldest_cleanup,(SELECT min(created_at) FROM erasures))))::float8 AS oldest_cleanup_seconds
             FROM jobs;
EXECUTE meeting_operations('provider_retry_pending',16);
