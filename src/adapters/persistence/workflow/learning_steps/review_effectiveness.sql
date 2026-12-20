WITH viewer AS MATERIALIZED (
    SELECT principal.id, CASE WHEN member.role = 'owner' THEN 9 ELSE member.access_level END AS level
      FROM principals AS principal
      JOIN LATERAL public.membership_of(principal.user_id, principal.company_id) AS member ON true
     WHERE principal.company_id = $1 AND principal.user_id = $3 AND principal.kind = 'person'
), cutoff AS (
    SELECT created_at AS at FROM workflow_runs WHERE company_id = $1 AND id = $2
), targets AS MATERIALIZED (
    SELECT learning.id, learning.company_id, learning.scope, learning.department_id,
           learning.channel_id, learning.workflow_id, learning.step_key, learning.created_at
      FROM learnings AS learning
      CROSS JOIN viewer
     WHERE learning.company_id = $1 AND learning.id = ANY($4)
       AND learning.access_level <= viewer.level
), used_runs AS MATERIALIZED (
    SELECT DISTINCT practice.learning_id, practice.run_id
      FROM targets AS learning
      JOIN run_practices AS practice
        ON practice.company_id = learning.company_id AND practice.learning_id = learning.id
      JOIN workflow_runs AS run ON run.company_id = practice.company_id AND run.id = practice.run_id
      CROSS JOIN cutoff CROSS JOIN viewer
     WHERE practice.created_at >= cutoff.at - make_interval(days => $5)
       AND practice.created_at < cutoff.at
       AND run.content_level <= viewer.level
       AND public.workflow_run_person_can_view($1, run.id, viewer.id)
), sample AS (
    SELECT use.learning_id, count(*) AS runs_with, count(*) FILTER (WHERE EXISTS (
        SELECT 1 FROM learning_signals AS signal
         WHERE signal.company_id = $1 AND signal.run_id = use.run_id
           AND signal.created_at >= cutoff.at - make_interval(days => $5)
           AND signal.created_at < cutoff.at
           AND signal.access_level <= viewer.level
           AND public.notification_principal_can_view($1, signal.channel_id, viewer.id)
           AND CASE COALESCE(signal.scope_hint, 'step')
               WHEN 'department' THEN learning.scope = 'department' AND signal.department_id = learning.department_id
               WHEN 'desk' THEN learning.scope = 'desk' AND signal.channel_id = learning.channel_id
               WHEN 'step' THEN learning.scope = 'step' AND signal.workflow_id = learning.workflow_id
                                AND signal.step_key = learning.step_key
               ELSE false END
    )) AS runs_with_feedback
      FROM used_runs AS use JOIN targets AS learning ON learning.id = use.learning_id
      CROSS JOIN cutoff CROSS JOIN viewer
     GROUP BY use.learning_id
)
SELECT learning.id, sample.runs_with, sample.runs_with_feedback,
       CASE WHEN learning.created_at < cutoff.at - make_interval(days => $6) THEN NOT EXISTS (
           SELECT 1
             FROM workflow_runs AS run
             LEFT JOIN channels AS desk ON desk.company_id = run.company_id AND desk.id = run.channel_id
            WHERE run.company_id = $1 AND NOT run.is_learning_pass AND run.created_at < cutoff.at
              AND run.content_level <= viewer.level
              AND CASE learning.scope
                  WHEN 'department' THEN desk.department_id = learning.department_id
                  WHEN 'desk' THEN run.channel_id = learning.channel_id
                  WHEN 'step' THEN run.workflow_id = learning.workflow_id AND EXISTS (
                      SELECT 1 FROM workflow_executions AS execution
                       WHERE execution.company_id = run.company_id AND execution.run_id = run.id
                         AND execution.step_id = learning.step_key AND execution.created_at < cutoff.at)
                  ELSE false END
              AND public.workflow_run_person_can_view($1, run.id, viewer.id)
       ) ELSE false END AS idle
  FROM targets AS learning
  LEFT JOIN sample ON sample.learning_id = learning.id AND sample.runs_with >= 5
  CROSS JOIN cutoff CROSS JOIN viewer
