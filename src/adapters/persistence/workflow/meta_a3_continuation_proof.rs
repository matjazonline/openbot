use super::*;
use crate::application::workflow::polling::{PollPage, WorkflowPolling};
use std::path::Path;
use tokio::time::Instant;

#[derive(Clone, Copy)]
pub(super) struct Profile(&'static str);

impl Profile {
    pub(super) fn selected() -> Option<Self> {
        let requested = std::env::var("A3_R51_PROFILE").ok()?;
        let name = match requested.as_str() {
            "w1" => "w1",
            "w1-report" => "w1-report",
            "w1-profit" => "w1-profit",
            "w1-hooks" => "w1-hooks",
            "w1-shop" => "w1-shop",
            "w1-profit-hooks" => "w1-profit-hooks",
            "w1-profit-shop" => "w1-profit-shop",
            other => panic!("unknown R51 fixture profile {other}"),
        };
        let flag = |name| std::env::var_os(name).is_some();
        assert_eq!(flag("A3_W1_HOOKS_CONTINUATION"), name.ends_with("-hooks"));
        assert_eq!(flag("A3_W1_SHOP_CONTINUATION"), name.ends_with("-shop"));
        assert_eq!(flag("A3_W1_PROFIT"), name.starts_with("w1-profit"));
        Some(Self(name))
    }

    pub(super) fn start(self, directory: &Path) {
        super::super::meta_r51_observation::start(self.0, directory);
    }

    pub(super) fn continued(self) -> bool {
        self.0.ends_with("-hooks") || self.0.ends_with("-shop")
    }

    pub(super) fn receipt(
        self,
        directory: &Path,
        phase: &'static str,
        root: Option<RunId>,
        idea: Option<Uuid>,
    ) {
        let name = format!("r51-stage-{phase}.json");
        assert!(!directory.join(&name).is_file());
        a3_peer_json(
            directory,
            &name,
            &json!({
                "profile": self.0,
                "phase": phase,
                "root": root.map(|root| root.as_uuid()),
                "idea": idea,
            }),
        );
    }
}

pub(super) async fn checkpoint(
    profile: Option<Profile>,
    p: &PostgresPersistence,
    directory: &Path,
    stage: super::super::meta_r51_route::Stage,
    subject: Option<(CompanyId, RunId)>,
    idea: Option<Uuid>,
) {
    use super::super::{meta_r51_observation as paid, meta_r51_route::Stage::*};
    let Some(profile) = profile else {
        return;
    };
    let (label, next) = match stage {
        Setup => ("setup", Some(Admit)),
        Admit => (
            "admit",
            Some(if profile.continued() {
                InitialDrive
            } else {
                ModelReady
            }),
        ),
        InitialDrive => ("initial-drive", Some(Resume)),
        Resume => ("resume", Some(ModelReady)),
        ModelReady => ("model-ready", Some(PreviewReady)),
        PreviewReady => ("preview-ready", Some(FileCommitted)),
        FileCommitted => ("file-committed", Some(ViewsVerified)),
        ViewsVerified => ("views-verified", Some(DenialsVerified)),
        DenialsVerified => ("denials-verified", None),
    };
    paid::seal_reservations(p).await;
    paid::finish(stage, next);
    if matches!(stage, Admit | Resume) {
        let (company, run) = subject.unwrap();
        set_paid_run(p, company, run).await;
    }
    profile.receipt(directory, label, subject.map(|(_, run)| run), idea);
}

const READ_TIMEOUT: &str = "Workflow lease transaction timed out";

#[derive(Default)]
pub(super) struct ScopedDiscovery {
    retried: bool,
}

impl ScopedDiscovery {
    pub(super) async fn poll(
        &mut self,
        p: &PostgresPersistence,
        company: CompanyId,
        root: RunId,
        progress: &mut A3FixtureProgress,
        enabled: bool,
    ) -> AppResult<PollPage> {
        let result = p.poll_work(None, 128).await;
        if !enabled || !matches!(&result, Err(AppError::Conflict(reason)) if reason == READ_TIMEOUT)
        {
            return result;
        }
        if !super::super::meta_r51_observation::claim_read_retry() {
            return result;
        }
        let active_cutoff = progress.active_deadline();
        self.fresh_read(active_cutoff, async {
            progress.observe(p, company, root).await;
            super::super::meta_r49_observation::marker("r51_read_only_poll_timed_out", || {
                json!({"company": company.as_uuid(), "root": root.as_uuid(), "cursor": null, "limit": 128})
            });
        }, || p.poll_work(None, 128)).await
    }

    async fn fresh_read<F, Read>(
        &mut self,
        active_cutoff: Instant,
        preflight: impl std::future::Future<Output = ()>,
        retry: Read,
    ) -> AppResult<PollPage>
    where
        F: std::future::Future<Output = AppResult<PollPage>>,
        Read: FnOnce() -> F,
    {
        if self.retried || Instant::now() >= active_cutoff {
            return Err(AppError::Conflict(READ_TIMEOUT.into()));
        }
        self.retried = true;
        preflight.await;
        if Instant::now() >= active_cutoff {
            return Err(AppError::Conflict(READ_TIMEOUT.into()));
        }
        let result = a3_receive_by(active_cutoff, retry()).await;
        result.unwrap_or(Err(AppError::Conflict(READ_TIMEOUT.into())))
    }
}

async fn set_paid_run(p: &PostgresPersistence, company: CompanyId, run: RunId) {
    let financial: Uuid = sqlx::query_scalar(
        "SELECT meta_financial_scope FROM workflow_runs WHERE (company_id,id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    super::super::meta_r51_observation::set_run(run.as_uuid(), financial);
}

#[derive(sqlx::FromRow)]
struct PaidCandidateRow {
    step: String,
    parent_step: Option<String>,
    child: Option<i32>,
    child_wait: Option<i32>,
    ordinal: i32,
    park: Option<Uuid>,
    financial: Uuid,
}

pub(super) async fn set_paid_candidate(
    p: &PostgresPersistence,
    root: RunId,
    selected: PollCandidate,
) {
    let scope = selected.scope;
    let PaidCandidateRow {
        step,
        parent_step,
        child,
        child_wait,
        ordinal,
        park,
        financial,
    } = sqlx::query_as(
        "SELECT e.step_id AS step, parent.step_id AS parent_step, owner.child_ordinal AS child,
                child.child_ordinal AS child_wait, j.attempt_ordinal AS ordinal,
                j.meta_financial_park_attempt AS park, r.meta_financial_scope AS financial
         FROM workflow_runs r
         JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
         JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
         LEFT JOIN workflow_executions parent ON (parent.company_id,parent.run_id,parent.id)
              =(r.company_id,r.parent_run_id,r.parent_execution_id)
         LEFT JOIN workflow_waits owner ON (owner.company_id,owner.child_run_id)=(r.company_id,r.id)
         LEFT JOIN workflow_waits child ON (child.company_id,child.run_id,child.execution_id)
              =(e.company_id,e.run_id,e.id) AND child.state='waiting'
         WHERE (r.company_id,r.id,r.lineage_root_run_id,e.id,j.id)=($1,$2,$3,$4,$5)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(root.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    if matches!(step.as_str(), "rank_1" | "rank_2" | "rank_3") {
        verify_rank_branch(p, scope, &step).await;
    }
    assert_eq!(parent_step.is_some(), child.is_some());
    super::super::meta_r51_observation::candidate(Some(
        super::super::meta_r51_observation::Candidate {
            scope,
            work: selected.work,
            step,
            parent: parent_step.zip(child),
            child_wait,
            ordinal,
            park,
            financial,
        },
    ));
}

async fn verify_rank_branch(p: &PostgresPersistence, scope: ActivationRequest, selected: &str) {
    let (selected_by_winner, eligible): (String, i32) = sqlx::query_as(
        "SELECT choice.route_target,jsonb_array_length(winner.committed_output#>'{structuredContent,data,items}')
         FROM workflow_executions choice JOIN workflow_executions winner
           ON (winner.company_id,winner.run_id,winner.step_id)=(choice.company_id,choice.run_id,'winners')
         WHERE (choice.company_id,choice.run_id,choice.step_id,choice.successor_execution_id)=($1,$2,'winner_evidence',$3)
           AND choice.completed_at IS NOT NULL AND winner.completed_at IS NOT NULL",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
    .fetch_one(p.pool()).await.unwrap();
    assert!(eligible > 0);
    assert_eq!(selected_by_winner, selected);
    assert_eq!(selected, format!("rank_{}", eligible.min(3)));
}

pub(super) async fn start_revoked(
    service: &(impl crate::application::workflow::message_admission::WorkflowAdmitter + ?Sized),
    request: crate::application::workflow::manual::StartRun,
    observed: bool,
) -> AppResult<crate::application::workflow::manual::StartedRun> {
    if observed {
        super::request_proof::start_observed(service, request, "meta-a3-w1-revoked").await
    } else {
        crate::application::workflow::manual::start(service, request).await
    }
}

pub(super) async fn real_extra_guard(
    p: &PostgresPersistence,
    directory: &Path,
    company: CompanyId,
    run: RunId,
    actor: WorkflowActor,
    committed_idea: Uuid,
) {
    use super::super::{meta_financial, meta_r51_observation as proof};
    proof::assert_healthy();
    let scope = a3_wait_financial_permit(|| {
        meta_financial::guard_run(p, company, run, Some(actor.user_id()), None)
    })
    .await
    .unwrap()
    .expect("the genuine extra paid read was still authorized");
    let failed = proof::failure().expect("the first unassigned paid group is rejected");
    assert!(failed.contains("unexpected paid canonical discovery purpose"));
    a3_peer_json(
        directory,
        "r51-extra-guard-return.json",
        &json!({
            "scope": scope, "root": run.as_uuid(), "idea": committed_idea,
            "returned": true, "observer_rejected": true,
        }),
    );
    proof::assert_healthy();
}

#[path = "meta_a3_continuation_controls.rs"]
mod controls;
