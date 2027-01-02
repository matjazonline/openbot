//! Each owned native-pair pause is attached to one exact
//! model job in the disposable fixture, and paid checks still use the real peer.
use super::*;

const AUTHORITY_PHASE: Duration = Duration::from_secs(135);
// Once the provider responds, the rest of the final checkpoint phase, two
// delayed delivery phases and the existing next eligible frontier can follow.
pub(super) const RESULT_OBSERVATION: Duration = AUTHORITY_PHASE
    .saturating_mul(3)
    .saturating_add(A3_MAX_QUOTA_WAIT)
    .saturating_add(A3_PROGRESS_GRACE);

struct ModelDelayProof {
    job: PollCandidate,
}

impl ModelDelayProof {
    async fn install(p: &PostgresPersistence, company: CompanyId, root: RunId) -> Self {
        let (run, execution, job): (Uuid, Uuid, Uuid) = sqlx::query_as(
            "SELECT r.id,e.id,j.id FROM workflow_runs r
             JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
             JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
             WHERE r.company_id=$1 AND r.lineage_root_run_id=$2 AND e.step_id='model'
               AND e.completed_at IS NULL AND j.status='pending'",
        )
        .bind(company.as_uuid())
        .bind(root.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE a3_model_authority_delay (
                job uuid PRIMARY KEY, phase text NOT NULL, endpoint text, credential bytea,
                at_triggers integer NOT NULL DEFAULT 0
            );
            CREATE FUNCTION a3_delay_model_authority() RETURNS trigger LANGUAGE plpgsql AS $$
            DECLARE controlled a3_model_authority_delay%ROWTYPE;
            BEGIN
                SELECT * INTO controlled FROM a3_model_authority_delay FOR UPDATE;
                IF TG_TABLE_NAME='workflow_mcp_review_debits' THEN
                    IF OLD.closed_at IS NOT NULL OR NEW.closed_at IS NULL THEN RETURN NEW; END IF;
                    IF NOT EXISTS (SELECT FROM workflow_mcp_review_tickets q
                        WHERE q.authority_job_id=controlled.job AND q.endpoint=NEW.endpoint
                          AND q.credential=NEW.credential AND q.turn_expires_at>clock_timestamp()
                          AND q.authority_used=CASE controlled.phase
                              WHEN 'first' THEN 1 WHEN 'prepared' THEN 3
                              WHEN 'pending-first' THEN 1 WHEN 'pending-second' THEN 1
                              WHEN 'deliver' THEN 2 WHEN 'complete' THEN 3 ELSE -1 END)
                    THEN RETURN NEW; END IF;
                    UPDATE a3_model_authority_delay
                       SET phase='observed',endpoint=NEW.endpoint,credential=NEW.credential,
                           at_triggers=at_triggers+1 WHERE job=controlled.job;
                    UPDATE workflow_mcp_review_limits SET retry_after=clock_timestamp()+interval '3 seconds'
                       WHERE (endpoint,credential)=(NEW.endpoint,NEW.credential);
                ELSE
                    IF (NEW.task_id,NEW.state) IS DISTINCT FROM (controlled.job,'completed'::text)
                        OR OLD.state='completed' OR controlled.phase<>'final' THEN RETURN NEW; END IF;
                    UPDATE a3_model_authority_delay SET phase='observed',at_triggers=at_triggers+1
                       WHERE job=controlled.job;
                    UPDATE workflow_mcp_review_limits SET retry_after=clock_timestamp()+interval '3 seconds'
                       WHERE (endpoint,credential)=(controlled.endpoint,controlled.credential);
                END IF;
                RETURN NEW;
            END $$;
            CREATE TRIGGER a3_delay_after_paid_check AFTER UPDATE OF closed_at
              ON workflow_mcp_review_debits FOR EACH ROW EXECUTE FUNCTION a3_delay_model_authority();
            CREATE TRIGGER a3_delay_after_model_result AFTER UPDATE OF state
              ON task_harness_runs FOR EACH ROW EXECUTE FUNCTION a3_delay_model_authority();",
        ).execute(p.pool()).await.unwrap();
        sqlx::query("INSERT INTO a3_model_authority_delay (job,phase) VALUES($1,'first')")
            .bind(job)
            .execute(p.pool())
            .await
            .unwrap();
        Self {
            job: PollCandidate {
                scope: ActivationRequest {
                    company,
                    run: RunId::new(run),
                    execution: ExecutionId::new(execution),
                    job: WorkflowJobId(job),
                },
                work: PollWork::Job,
            },
        }
    }

    async fn awaits_phase(
        &self,
        worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
        phase: &str,
        shutdown: &CancellationToken,
    ) {
        let p = worker.port;
        sqlx::query("UPDATE a3_model_authority_delay SET phase=$1 WHERE job=$2")
            .bind(phase)
            .bind(self.job.scope.job.0)
            .execute(p.pool())
            .await
            .unwrap();
        // Keep the admitted production due time and actual rolling authority accounting.
        let started = tokio::time::Instant::now();
        tokio::time::timeout(AUTHORITY_PHASE,async {
            loop {
                let ready: bool = sqlx::query_scalar(
                    "SELECT status='pending' AND run_at<=clock_timestamp()
                        AND (meta_financial_retry_at IS NULL OR meta_financial_retry_at<=clock_timestamp())
                     FROM background_tasks WHERE id=$1",
                ).bind(self.job.scope.job.0).fetch_one(p.pool()).await.unwrap();
                if ready {
                    a3_process_candidate(worker,self.job,shutdown).await;
                    let reached: bool = sqlx::query_scalar(
                        "SELECT phase='observed' FROM a3_model_authority_delay WHERE job=$1",
                    ).bind(self.job.scope.job.0).fetch_one(p.pool()).await.unwrap();
                    if reached { break; }
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }).await.expect("the exact model frontier must reach its scoped authority pause");
        eprintln!(
            "Verified the exact protected model {phase} pause in {:.2}s",
            started.elapsed().as_secs_f64()
        );
    }

    async fn park(&self, p: &PostgresPersistence) -> (Uuid, i16, i32, String) {
        sqlx::query_as(
            "SELECT a.id,j.continuation_count,j.retry_count,a.meta_financial_park_kind
             FROM background_tasks j JOIN task_attempts a ON (a.task_id,a.id)=(j.id,j.meta_financial_park_attempt)
             JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
             WHERE j.id=$1 AND j.status='pending' AND e.completed_at IS NULL AND e.committed_output IS NULL",
        ).bind(self.job.scope.job.0).fetch_one(p.pool()).await.unwrap()
    }
}

pub(super) async fn model_capacity_controls(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    root: RunId,
    shutdown: &CancellationToken,
) {
    let proof = ModelDelayProof::install(p, company, root).await;
    let prepared = std::env::var_os("A3_W1_MODEL_PREPARED").is_some();
    let first = if prepared { "prepared" } else { "first" };
    proof.awaits_phase(worker, first, shutdown).await;
    let (id, ordinal, retry, kind) = proof.park(p).await;
    assert_eq!((ordinal, retry, kind.as_str()), (1, 0, "model_unentered"));
    async fn before_entry(p: &PostgresPersistence, job: Uuid) -> (Option<Vec<u8>>, i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT sha256(jsonb_send(workflow_prepared)) FROM task_harness_runs WHERE task_id=$1),
                    (SELECT count(*) FROM model_usage_calls WHERE task_id=$1),
                    (SELECT count(*) FROM task_attempts WHERE task_id=$1)",
        ).bind(job).fetch_one(p.pool()).await.unwrap()
    }
    let job = proof.job.scope.job.0;
    let initial = before_entry(p, job).await;
    assert_eq!(initial.0.is_some(), prepared);
    assert_eq!((initial.1, initial.2), (0, 1));
    for phase in ["pending-first", "pending-second"] {
        proof.awaits_phase(worker, phase, shutdown).await;
        assert_eq!(
            proof.park(p).await,
            (id, 1, 0, "model_unentered".to_owned())
        );
        assert_eq!(before_entry(p, job).await, initial);
    }

    proof.awaits_phase(worker, "final", shutdown).await;
    let original = proof.park(p).await;
    assert_eq!(
        (original.1, original.2, original.3.as_str()),
        (2, 0, "model_result")
    );
    assert_ne!(original.0, id);
    let checkpoint = |p: &PostgresPersistence| {
        let pool = p.pool().clone();
        let job = proof.job.scope.job.0;
        async move {
            sqlx::query_as::<_, (Uuid, Uuid, i64, Vec<u8>, i64)>(
                "SELECT h.id,h.workflow_generation,h.revision,sha256(jsonb_send(h.checkpoint)),
                        (SELECT count(*) FROM model_usage_calls u WHERE u.task_id=h.task_id)
                 FROM task_harness_runs h WHERE h.task_id=$1",
            )
            .bind(job)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let before = checkpoint(p).await;
    assert_eq!(before.4, 1);
    for phase in ["deliver", "complete"] {
        let restarted = WorkflowWorker {
            worker: WorkflowWorkerId(Uuid::new_v4()),
            port: p,
            handler: worker.handler,
            notices: worker.notices,
            lease: worker.lease,
            poll: worker.poll,
            active_jobs: None,
            monitoring: None,
        };
        proof.awaits_phase(&restarted, phase, shutdown).await;
        assert_eq!(proof.park(p).await, original);
        assert_eq!(checkpoint(p).await, before);
    }
    let triggers: i32 =
        sqlx::query_scalar("SELECT at_triggers FROM a3_model_authority_delay WHERE job=$1")
            .bind(proof.job.scope.job.0)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(triggers, 6);
    eprintln!(
        "Protected model produced one exact final checkpoint and one spend across two delayed delivery generations."
    );
}

async fn fixture_token_policy(
    p: &PostgresPersistence,
    company: CompanyId,
    root: RunId,
    policy: Option<Value>,
) {
    let mut tx = p.pool().begin().await.unwrap();
    sqlx::query("ALTER TABLE workflow_root_budgets DISABLE TRIGGER workflow_root_budget_immutable")
        .execute(&mut *tx)
        .await
        .unwrap();
    let changed = sqlx::query(
        "UPDATE workflow_root_budgets SET token_policy=$3 WHERE (company_id,root_run_id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(root.as_uuid())
    .bind(policy)
    .execute(&mut *tx)
    .await
    .unwrap()
    .rows_affected();
    assert_eq!(changed, 1);
    sqlx::query("ALTER TABLE workflow_root_budgets ENABLE TRIGGER workflow_root_budget_immutable")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// Hold a real response after its only provider request, then introduce unusable local
/// approval metadata. The accepted counters and turn must still settle together.
pub(super) async fn model_token_refusal(
    p: &PostgresPersistence,
    worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    company: CompanyId,
    root: RunId,
    agent: Uuid,
    turn: LlmTurn,
    shutdown: &CancellationToken,
) {
    use crate::services::test_support::{ScriptedExchange, ScriptedResponse, scripted_scenario};
    use tokio::sync::oneshot;

    let candidate = drive_a3_tree_to(p, worker, company, root, shutdown, Some(("model", None)))
        .await
        .expect("the published W1 model job");
    let scope = candidate.scope;
    let (arrive, arrived) = oneshot::channel();
    let (release, released) = oneshot::channel();
    let mut response = ScriptedResponse::turn(turn, 0);
    response.barrier = Some((arrive, released));
    let mut model = scripted_scenario(vec![ScriptedExchange::new(
        |request| {
            if request.method == "POST"
                && request.path == "/chat/completions"
                && request.body["model"] == SCRIPTED_MODEL
            {
                Ok(())
            } else {
                Err("expected the exact local W1 model request")
            }
        },
        response,
    )])
    .await;
    register_scripted_agent_base_url(agent, &model.base_url);
    let unusable = json!({"max_tokens":1,"reviewers":[{"kind":"principal","id":Uuid::new_v4()}]});
    let position = async || {
        sqlx::query_as::<_, (chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>, i64, i64, i64, i64)>(
        "SELECT job.run_at,run.deadline,
                (SELECT count(*) FROM task_attempts WHERE task_id=job.id),
                (SELECT count(*) FROM workflow_budget_receipts WHERE (company_id,run_id,execution_id)=(job.company_id,run.id,job.workflow_execution_id)),
                (SELECT count(*) FROM workflow_decisions WHERE (company_id,run_id,execution_id)=(job.company_id,run.id,job.workflow_execution_id)),
                (SELECT count(*) FROM model_usage_calls WHERE task_id=job.id)
           FROM background_tasks AS job JOIN workflow_runs AS run ON (run.company_id,run.id)=($1,$2)
          WHERE job.company_id=$1 AND job.id=$3 AND job.workflow_execution_id=$4 AND job.status='pending'",
    ).bind(company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid())
      .fetch_one(p.pool()).await.unwrap()
    };
    let before = position().await;
    assert_eq!((before.2, before.3, before.4, before.5), (0, 0, 0, 0));
    fixture_token_policy(p, company, root, Some(unusable.clone())).await;
    let delayed = tokio::time::timeout(AUTHORITY_PHASE, async {
        loop {
            let available: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
                "SELECT greatest(run_at,meta_financial_retry_at) FROM background_tasks WHERE id=$1 AND status='pending'",
            ).bind(scope.job.0).fetch_optional(p.pool()).await.unwrap();
            a3_wait_until(available.expect("contaminated pending position must not activate")).await;
            a3_process_candidate(worker, candidate, shutdown).await;
            assert!(model.observed().is_empty());
            let current = position().await;
            if current.0 > before.0 { break current; }
        }
    }).await.expect("the real model job must record its bounded pending token hold");
    assert_eq!(
        (delayed.1, delayed.2, delayed.3, delayed.4, delayed.5),
        (before.1, 0, 0, 0, 0)
    );
    assert!(delayed.0 <= before.1);
    fixture_token_policy(p, company, root, None).await;
    eprintln!(
        "Protected model worker held the exact pending owner before an attempt, charge, review or provider entry."
    );

    let affected = async {
        tokio::time::timeout(AUTHORITY_PHASE, arrived)
            .await
            .unwrap()
            .unwrap();
        let reserved: (Uuid, i64, bool) = sqlx::query_as(
            "SELECT usage.request_id,checkpoint.revision,usage.settled_at IS NULL
             FROM model_usage_calls AS usage JOIN task_harness_runs AS checkpoint
               ON (checkpoint.company_id,checkpoint.task_id,checkpoint.model_request_id)=
                  (usage.company_id,usage.task_id,usage.request_id)
             WHERE (usage.company_id,usage.run_id,usage.execution_id,usage.task_id)=($1,$2,$3,$4)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert!(reserved.2);
        fixture_token_policy(p, company, root, Some(unusable)).await;
        release.send(()).unwrap();
        reserved
    };
    let process = async {
        tokio::time::timeout(AUTHORITY_PHASE, async {
            loop {
                let ready: bool = sqlx::query_scalar(
                    "SELECT status='pending' AND run_at<=clock_timestamp()
                       AND (meta_financial_retry_at IS NULL OR meta_financial_retry_at<=clock_timestamp()) FROM background_tasks WHERE id=$1"
                ).bind(scope.job.0).fetch_one(p.pool()).await.unwrap();
                if ready {
                    a3_process_candidate(worker, candidate, shutdown).await;
                    let done: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT FROM model_usage_calls WHERE (company_id,task_id)=($1,$2) AND settled_at IS NOT NULL)"
                    ).bind(company.as_uuid()).bind(scope.job.0).fetch_one(p.pool()).await.unwrap();
                    if done { break; }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }).await.expect("real protected model settles its received response within the existing proof phase");
    };
    let ((request, previous_revision, _), ()) = tokio::join!(affected, process);
    let (input, output, source, revision, request_cleared, saved, local_decisions, successor):
        (i64, i64, String, i64, bool, bool, i64, Option<Uuid>) = sqlx::query_as(
            "SELECT usage.input_tokens,usage.output_tokens,usage.usage_source,checkpoint.revision,
                    checkpoint.model_request_id IS NULL,
                    checkpoint.checkpoint->'turns'->-1->>'request_id'=usage.request_id::text,
                    (SELECT count(*) FROM workflow_decisions AS decision
                     WHERE (decision.company_id,decision.run_id,decision.execution_id)=(usage.company_id,usage.run_id,usage.execution_id)),
                    execution.successor_execution_id
             FROM model_usage_calls AS usage JOIN task_harness_runs AS checkpoint
               ON (checkpoint.company_id,checkpoint.task_id)=(usage.company_id,usage.task_id)
             JOIN workflow_executions AS execution
               ON (execution.company_id,execution.run_id,execution.id)=(usage.company_id,usage.run_id,usage.execution_id)
             WHERE (usage.company_id,usage.task_id,usage.request_id)=($1,$2,$3) AND usage.settled_at IS NOT NULL"
        ).bind(company.as_uuid()).bind(scope.job.0).bind(request).fetch_one(p.pool()).await.unwrap();
    assert_eq!((input, output, source.as_str()), (1, 1, "reported"));
    assert_eq!(
        (revision, request_cleared, saved, local_decisions, successor),
        (previous_revision + 1, true, true, 0, None)
    );
    assert_eq!(model.observed().len(), 1);
    assert_eq!(model.finish().await.unwrap(), 1);
    eprintln!(
        "One paid protected model settled exact reported usage and its accepted turn under unusable local policy. No decision or successor."
    );
}
