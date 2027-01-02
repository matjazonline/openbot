//! Committed branch prefixes for the paired filing checkpoint.
use super::{A3FrontierWitness, CompanyId, PageOrder, Stopped, is_exact_stop};
use crate::adapters::persistence::workflow::meta_financial;
use crate::adapters::persistence::workflow::meta_financial_park::ResultWitness;
use crate::application::workflow::activation::{ActivationRequest, WorkflowJobId};
use crate::domain::workflow::ExecutionId;
use crate::domain::workflow::RunId;
use serde_json::{Value, json};
use sqlx::PgConnection;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
enum Branch {
    Manual,
    Scheduled,
    Page,
    ChildZero,
    ChildOne,
}

#[derive(Clone, Copy, Debug)]
enum Work {
    Start,
    Return,
    Rule(&'static str),
    Output,
    Admit(Branch),
    Settle { child: Branch, failed: bool },
    RefuseFile,
}

#[derive(Clone, Copy, Debug)]
struct Step {
    branch: Branch,
    name: &'static str,
    work: Work,
}

impl Branch {
    fn step(self, name: &'static str, work: Work) -> Step {
        Step {
            branch: self,
            name,
            work,
        }
    }

    fn call(self, name: &'static str) -> [Step; 2] {
        [self.step(name, Work::Start), self.step(name, Work::Return)]
    }

    fn scope(self) -> [Step; 3] {
        let [start, returned] = self.call("publication_scope");
        [
            start,
            returned,
            self.step("match_publication_scope", Work::Rule("choice:current")),
        ]
    }

    fn withholding(self) -> impl Iterator<Item = Step> {
        self.scope()
            .into_iter()
            .chain(self.call("lookup"))
            .chain([self.step("classify_lookup", Work::Rule("choice:absent"))])
            .chain(self.call("variant"))
            .chain([self.step("variant_current", Work::Rule("choice:ready"))])
            .chain(self.call("idea"))
            .chain(self.call("set"))
            .chain([
                self.step("ownership", Work::Rule("choice:resolved")),
                self.step("file", Work::RefuseFile),
            ])
    }

    fn released(self) -> impl Iterator<Item = Step> {
        self.scope().into_iter().chain(self.call("lookup")).chain([
            self.step("classify_lookup", Work::Rule("choice:present")),
            self.step("prior_state", Work::Rule("choice:closed")),
            self.step("original", Work::Output),
        ])
    }
}

struct Paths {
    manual: Vec<Step>,
    scheduled: Vec<Step>,
    manual_floor: usize,
    scheduled_floor: usize,
}

impl Paths {
    fn new(order: PageOrder) -> Self {
        use Branch::{ChildOne, ChildZero, Manual, Page, Scheduled};
        let manual: Vec<_> = Manual.withholding().collect();
        let mut scheduled: Vec<_> = Scheduled
            .scope()
            .into_iter()
            .chain([Scheduled.step("cursor", Work::Rule("choice:start"))])
            .chain(Scheduled.call("start"))
            .chain([Scheduled.step("first", Work::Admit(Page))])
            .collect();
        let scheduled_floor = scheduled.len();
        scheduled.extend([
            Page.step("has_0", Work::Rule("choice:yes")),
            Page.step("run_0", Work::Admit(ChildZero)),
        ]);
        if order == PageOrder::ReleasedFirst {
            scheduled.extend(ChildZero.released());
            scheduled.extend([
                Page.step(
                    "run_0",
                    Work::Settle {
                        child: ChildZero,
                        failed: false,
                    },
                ),
                Page.step("has_1", Work::Rule("choice:yes")),
                Page.step("run_1", Work::Admit(ChildOne)),
            ]);
        }
        let (last, slot) = match order {
            PageOrder::TargetFirst => (ChildZero, "run_0"),
            PageOrder::ReleasedFirst => (ChildOne, "run_1"),
        };
        scheduled.extend(last.withholding());
        scheduled.extend([
            Page.step(
                slot,
                Work::Settle {
                    child: last,
                    failed: true,
                },
            ),
            Scheduled.step(
                "first",
                Work::Settle {
                    child: Page,
                    failed: true,
                },
            ),
        ]);
        let manual_floor = manual
            .iter()
            .position(|step| step.name == "variant" && matches!(step.work, Work::Return))
            .unwrap();
        Self {
            manual,
            scheduled,
            manual_floor,
            scheduled_floor,
        }
    }

    fn remaining(&self, manual: usize, scheduled: usize) -> Demand {
        let mut demand = Demand::default();
        for step in self.manual[manual..]
            .iter()
            .chain(&self.scheduled[scheduled..])
        {
            match step.work {
                Work::Start | Work::RefuseFile => demand.starts += 1,
                Work::Return => demand.returns += 1,
                Work::Rule(_) | Work::Output | Work::Admit(_) | Work::Settle { .. } => {
                    demand.locals += 1
                }
            }
        }
        demand
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Demand {
    pub(super) starts: usize,
    returns: usize,
    locals: usize,
}

impl Demand {
    pub(super) fn audience(self) -> usize {
        2 * self.starts + 4 * self.returns + self.locals
    }

    pub(super) fn frontiers(self) -> usize {
        self.starts + 3 * self.returns + self.locals
    }

    fn fits(self, order: PageOrder) -> bool {
        let (marketing, audience, frontiers) = match order {
            PageOrder::TargetFirst => (8, 51, 36),
            PageOrder::ReleasedFirst => (10, 70, 51),
        };
        self.starts <= marketing && self.audience() <= audience && self.frontiers() <= frontiers
    }
}

#[derive(sqlx::FromRow)]
struct StepFact {
    branch: Branch,
    run: Uuid,
    terminal: Option<Uuid>,
    run_state: String,
    parent_execution: Option<Uuid>,
    financial_scope: Option<Uuid>,
    variant: Option<Uuid>,
    step: String,
    execution: Uuid,
    job: Uuid,
    ordinal: i32,
    park: Option<Uuid>,
    generation: Option<Uuid>,
    completed: bool,
    route: Option<String>,
    observed_output: Option<Value>,
}

impl StepFact {
    fn matches_refusal(&self, stop: &Stopped) -> bool {
        stop.execution_id == self.execution
            && stop.job_id == self.job
            && Some(stop.ordinal) == self.ordinal.checked_sub(1)
            && is_exact_stop(stop)
    }
}

pub(super) struct Graph<'a> {
    pub(super) company: CompanyId,
    pub(super) roots: [Uuid; 2],
    pub(super) withheld: Uuid,
    pub(super) released: Uuid,
    pub(super) released_proposal: Uuid,
    pub(super) store: Uuid,
    pub(super) order: PageOrder,
    pub(super) stops: &'a [Stopped],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct AdmittedPrefix {
    pub(super) manual: usize,
    pub(super) scheduled: usize,
    pub(super) demand: Demand,
    pub(super) valid_until: Option<Instant>,
}

impl Graph<'_> {
    pub(super) async fn prefix(
        &self,
        db: &mut PgConnection,
        current: [Option<A3FrontierWitness>; 2],
    ) -> Result<AdmittedPrefix, String> {
        let facts: Vec<StepFact> = sqlx::query_as(
            "WITH roots AS MATERIALIZED (
                 SELECT id,company_id FROM workflow_runs WHERE company_id=$1 AND id=ANY($2)
             ), descendants AS MATERIALIZED (
                 SELECT r.*,CASE
                   WHEN r.id=$3 THEN 'manual'
                   WHEN r.id=$4 THEN 'scheduled'
                   WHEN r.parent_run_id=$4 AND parent.step_id='first' THEN 'page'
                   WHEN parent_run.parent_run_id=$4 AND grandparent.step_id='first'
                       AND parent.step_id='run_0' THEN 'child_zero'
                   WHEN parent_run.parent_run_id=$4 AND grandparent.step_id='first'
                       AND parent.step_id='run_1' THEN 'child_one'
                   ELSE NULL
                 END AS branch
                 FROM workflow_runs r
                 JOIN roots root ON (root.company_id,root.id)=(r.company_id,r.lineage_root_run_id)
                 LEFT JOIN workflow_runs parent_run ON (parent_run.company_id,parent_run.id)=(r.company_id,r.parent_run_id)
                 LEFT JOIN workflow_executions parent ON (parent.company_id,parent.id)=(r.company_id,r.parent_execution_id)
                 LEFT JOIN workflow_executions grandparent
                     ON (grandparent.company_id,grandparent.id)=(parent_run.company_id,parent_run.parent_execution_id)
             )
             SELECT r.branch,r.id AS run,r.terminal_execution_id AS terminal,
                    r.state AS run_state,r.parent_execution_id AS parent_execution,
                    r.meta_financial_scope AS financial_scope,
                    (r.input->>'variant_id')::uuid AS variant,e.step_id AS step,
                    e.id AS execution,j.id AS job,j.attempt_ordinal AS ordinal,
                    j.meta_financial_park_attempt AS park,j.execution_generation AS generation,
                    (e.completed_at IS NOT NULL AND e.committed_output IS NOT NULL) AS completed,
                    e.committed_route AS route,CASE
                      WHEN e.step_id IN ('publication_scope','start')
                        THEN e.committed_output#>'{structuredContent,data}'
                      WHEN e.step_id='original' THEN e.committed_output
                    END AS observed_output
               FROM descendants r
               JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
               JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(r.company_id,e.id)",
        ).bind(self.company.as_uuid()).bind(self.roots.as_slice()).bind(self.roots[0]).bind(self.roots[1])
            .fetch_all(&mut *db).await.map_err(|error| error.to_string())?;
        let paths = Paths::new(self.order);
        self.validate_identity(&facts, &paths)?;
        let scopes = facts
            .iter()
            .map(|fact| fact.financial_scope)
            .collect::<std::collections::BTreeSet<_>>();
        for scope in scopes {
            let scope = scope.ok_or("a contender has no exact protected scope")?;
            if !meta_financial::local_live_read(db, self.company, scope)
                .await
                .map_err(|error| error.to_string())?
            {
                return Err("the witnessed contender scope is no longer authorized".into());
            }
        }
        let manual = self.completed_prefix(db, &facts, &paths.manual).await?;
        let scheduled = self.completed_prefix(db, &facts, &paths.scheduled).await?;
        if manual < paths.manual_floor || scheduled < paths.scheduled_floor {
            return Err(format!(
                "exact branch floor is missing: manual {manual}, scheduled {scheduled}"
            ));
        }
        let demand = paths.remaining(manual, scheduled);
        if !demand.fits(self.order) {
            return Err(format!(
                "remaining branch work exceeds the approved envelope: {demand:?}"
            ));
        }
        let manual_until =
            self.frontier_until(&facts, &paths.manual, manual, Branch::Manual, &current[0])?;
        let scheduled_until = self.frontier_until(
            &facts,
            &paths.scheduled,
            scheduled,
            Branch::Scheduled,
            &current[1],
        )?;
        Ok(AdmittedPrefix {
            manual,
            scheduled,
            demand,
            valid_until: manual_until
                .zip(scheduled_until)
                .map(|(manual, scheduled)| manual.min(scheduled))
                .or(manual_until)
                .or(scheduled_until),
        })
    }

    fn validate_identity(&self, facts: &[StepFact], paths: &Paths) -> Result<(), String> {
        let (first, next) = match self.order {
            PageOrder::TargetFirst => (self.withheld, self.released),
            PageOrder::ReleasedFirst => (self.released, self.withheld),
        };
        for fact in facts {
            let expected = match fact.branch {
                Branch::Manual => Some(self.withheld),
                Branch::ChildZero => Some(first),
                Branch::ChildOne if self.order == PageOrder::ReleasedFirst => Some(next),
                Branch::ChildOne => return Err("target-first must never create child one".into()),
                Branch::Scheduled | Branch::Page => None,
            };
            if let Some(expected) = expected
                && fact.variant != Some(expected)
            {
                return Err(
                    "ordered child or manual variant does not match the held fixture".into(),
                );
            }
            if !paths
                .manual
                .iter()
                .chain(&paths.scheduled)
                .any(|step| (step.branch, step.name) == (fact.branch, fact.step.as_str()))
            {
                return Err(format!(
                    "the published branch took an unexpected step {:?}/{}",
                    fact.branch, fact.step
                ));
            }
            if fact.step == "publication_scope"
                && fact.completed
                && fact
                    .observed_output
                    .as_ref()
                    .and_then(|v| v.get("store_id"))
                    != Some(&json!(self.store))
            {
                return Err("finalized publication scope does not match the owned store".into());
            }
            if fact.branch == Branch::Scheduled && fact.step == "start" && fact.completed {
                let output = fact
                    .observed_output
                    .as_ref()
                    .ok_or("the verified page is absent")?;
                let ids: Option<Vec<_>> = output["items"]
                    .as_array()
                    .and_then(|rows| rows.iter().map(|row| row.get("id").cloned()).collect());
                if ids.as_deref() != Some(&[json!(first), json!(next)])
                    || output.get("next_cursor") != Some(&Value::Null)
                {
                    return Err(
                        "the committed scheduled page has the wrong native roles or continuation"
                            .into(),
                    );
                }
            }
            if fact.branch == Branch::ChildZero && fact.step == "original" && fact.completed {
                let output = fact
                    .observed_output
                    .as_ref()
                    .ok_or("the closed original result is absent")?;
                if output["proposal_id"] != json!(self.released_proposal)
                    || output["state"] != "rejected"
                {
                    return Err(
                        "the released child did not commit its exact closed native original".into(),
                    );
                }
            }
        }
        Ok(())
    }

    async fn completed_prefix(
        &self,
        db: &mut PgConnection,
        facts: &[StepFact],
        path: &[Step],
    ) -> Result<usize, String> {
        for (index, step) in path.iter().enumerate() {
            let Some(fact) = Self::fact(facts, step)? else {
                return Ok(index);
            };
            let complete = match step.work {
                Work::Start if fact.completed => self.success(fact, "success")?,
                Work::Start if fact.park.is_some() => {
                    let scope = ActivationRequest {
                        company: self.company,
                        run: RunId::new(fact.run),
                        execution: ExecutionId::new(fact.execution),
                        job: WorkflowJobId(fact.job),
                    };
                    if let Some(result) = ResultWitness::pending(db, scope)
                        .await
                        .map_err(|e| e.to_string())?
                    {
                        result.position == (fact.ordinal, fact.park)
                            && result
                                .verify_on(db, scope)
                                .await
                                .map_err(|e| e.to_string())?
                    } else {
                        false
                    }
                }
                Work::Start => false,
                Work::Return | Work::Output => self.success(fact, "success")?,
                Work::Rule(route) => self.success(fact, route)?,
                Work::RefuseFile => self.stops.iter().any(|stop| fact.matches_refusal(stop)),
                Work::Admit(child) => facts.iter().any(|entry| {
                    entry.branch == child && entry.parent_execution == Some(fact.execution)
                }),
                Work::Settle {
                    child,
                    failed: false,
                } => {
                    let closed = facts.iter().any(|entry| {
                        entry.branch == child
                            && entry.parent_execution == Some(fact.execution)
                            && entry.run_state == "succeeded"
                    });
                    closed && self.success(fact, "success")?
                }
                Work::Settle {
                    child,
                    failed: true,
                } => {
                    fact.terminal == Some(fact.execution)
                        && fact.run_state == "failed"
                        && facts.iter().any(|entry| {
                            entry.branch == child
                                && entry.parent_execution == Some(fact.execution)
                                && entry.run_state == "failed"
                        })
                }
            };
            if !complete {
                return Ok(index);
            }
        }
        Ok(path.len())
    }

    fn fact<'a>(facts: &'a [StepFact], step: &Step) -> Result<Option<&'a StepFact>, String> {
        let mut rows = facts
            .iter()
            .filter(|row| row.branch == step.branch && row.step == step.name);
        let fact = rows.next();
        if rows.next().is_some() {
            return Err(format!(
                "duplicate execution in the finite branch {:?}/{}",
                step.branch, step.name
            ));
        }
        Ok(fact)
    }

    fn success(&self, fact: &StepFact, route: &str) -> Result<bool, String> {
        if fact.completed && fact.route.as_deref() != Some(route) {
            return Err(format!(
                "unexpected committed route at {:?}/{}",
                fact.branch, fact.step
            ));
        }
        Ok(fact.completed)
    }

    fn frontier_until(
        &self,
        facts: &[StepFact],
        path: &[Step],
        index: usize,
        root: Branch,
        current: &Option<A3FrontierWitness>,
    ) -> Result<Option<Instant>, String> {
        let Some(step) = path.get(index) else {
            if facts.iter().any(|row| {
                row.branch == root && row.run_state == "failed" && row.terminal.is_some()
            }) {
                return Ok(None);
            }
            return Err("a supposedly finished prefix lacks its exact root terminal".into());
        };
        let row = Self::fact(facts, step)?.ok_or("the exact graph frontier has no current job")?;
        let frontier = current
            .as_ref()
            .ok_or("the exact graph frontier is neither eligible nor verified waiting")?;
        if frontier.position != (row.job, row.park, row.ordinal)
            || frontier.generation != row.generation
        {
            return Err("the witnessed worker frontier belongs to a different position".into());
        }
        Ok(Some(frontier.until))
    }
}

#[test]
fn meta_a3_remaining_frontiers_accept_crossed_prefixes_and_reject_under_progress() {
    for order in [PageOrder::TargetFirst, PageOrder::ReleasedFirst] {
        let paths = Paths::new(order);
        assert!(
            !paths
                .remaining(paths.manual_floor, paths.scheduled_floor)
                .fits(order)
        );
        let set = paths
            .manual
            .iter()
            .position(|step| step.name == "set" && matches!(step.work, Work::Start))
            .unwrap();
        let lookup = paths
            .scheduled
            .iter()
            .position(|step| {
                step.branch == Branch::ChildZero
                    && step.name == "lookup"
                    && matches!(step.work, Work::Return)
            })
            .unwrap();
        let evidence = [
            paths.remaining(paths.manual_floor, lookup),
            paths.remaining(set, paths.scheduled_floor),
        ];
        assert!(evidence.into_iter().all(|rest| rest.fits(order)));
        assert_eq!(
            evidence.map(|rest| rest.starts),
            match order {
                PageOrder::TargetFirst => [7, 8],
                PageOrder::ReleasedFirst => [9, 10],
            }
        );
        let (previous_audience, max_groups) = match order {
            PageOrder::TargetFirst => (49, 7),
            PageOrder::ReleasedFirst => (68, 9),
        };
        let mut totals = (0, 0);
        let mut additional = Vec::new();
        for manual in paths.manual_floor..=paths.manual.len() {
            for scheduled in paths.scheduled_floor..=paths.scheduled.len() {
                totals.0 += 1;
                let remaining = paths.remaining(manual, scheduled);
                if remaining.fits(order) {
                    totals.1 += 1;
                    assert!(paths.remaining(paths.manual.len(), scheduled).fits(order));
                    assert!(paths.remaining(manual, paths.scheduled.len()).fits(order));
                    // A non-final rolling group admits at least eight of the
                    // ten units, with at most three in the next whole event.
                    // This includes the first group still occupied at cutoff.
                    assert!(remaining.audience().div_ceil(8) <= max_groups);
                    if remaining.audience() > previous_audience {
                        additional.push((
                            manual - paths.manual_floor,
                            scheduled - paths.scheduled_floor,
                        ));
                    }
                }
            }
        }
        assert_eq!(
            totals,
            match order {
                PageOrder::TargetFirst => (180, 166),
                PageOrder::ReleasedFirst => (279, 265),
            }
        );
        assert_eq!(additional, [(0, 5), (2, 3), (3, 2)]);
        assert_eq!(totals.0 - totals.1, 14);
    }
}

#[test]
fn meta_a3_exact_prefix_requires_the_current_variant_position_and_page() {
    let manual = Uuid::new_v4();
    let scheduled = Uuid::new_v4();
    let withheld = Uuid::new_v4();
    let released = Uuid::new_v4();
    let graph = Graph {
        company: CompanyId::new(Uuid::new_v4()),
        roots: [manual, scheduled],
        withheld,
        released,
        released_proposal: Uuid::new_v4(),
        store: Uuid::new_v4(),
        order: PageOrder::ReleasedFirst,
        stops: &[],
    };
    let paths = Paths::new(graph.order);
    let mut facts = vec![StepFact {
        branch: Branch::Manual,
        run: manual,
        terminal: None,
        run_state: "running".into(),
        parent_execution: None,
        financial_scope: Some(Uuid::new_v4()),
        variant: Some(withheld),
        step: "variant".into(),
        execution: Uuid::new_v4(),
        job: Uuid::new_v4(),
        ordinal: 2,
        park: Some(Uuid::new_v4()),
        generation: None,
        completed: false,
        route: None,
        observed_output: None,
    }];
    assert_eq!(graph.validate_identity(&facts, &paths), Ok(()));
    facts[0].variant = Some(released);
    assert!(
        graph
            .validate_identity(&facts, &paths)
            .unwrap_err()
            .contains("variant")
    );
    facts[0].variant = Some(withheld);

    let now = Instant::now();
    let current = A3FrontierWitness {
        position: (facts[0].job, facts[0].park, facts[0].ordinal),
        generation: None,
        until: now,
    };
    let observe = |frontier| {
        graph.frontier_until(
            &facts,
            &paths.manual,
            paths.manual_floor,
            Branch::Manual,
            &frontier,
        )
    };
    assert_eq!(observe(Some(current.clone())), Ok(Some(now)));
    assert!(observe(None).is_err());
    let mut wrong = current.clone();
    wrong.position.1 = None;
    assert!(observe(Some(wrong)).is_err());
    let mut wrong = current.clone();
    wrong.position.2 += 1;
    assert!(observe(Some(wrong)).is_err());
    let mut wrong = current;
    wrong.generation = Some(Uuid::new_v4());
    assert!(observe(Some(wrong)).is_err());

    let mut stop = Stopped {
        root_id: manual,
        job_id: facts[0].job,
        execution_id: facts[0].execution,
        ordinal: 1,
        code: Some("mcp.publication_unavailable".into()),
        failure_class: Some("terminal".into()),
        retry_safety: Some("safe".into()),
        reservations: 0,
        retryable: false,
    };
    assert!(facts[0].matches_refusal(&stop));
    stop.ordinal = 0;
    assert!(!facts[0].matches_refusal(&stop));
    stop.ordinal = 1;
    stop.job_id = Uuid::new_v4();
    assert!(!facts[0].matches_refusal(&stop));

    facts.push(StepFact {
        branch: Branch::Scheduled,
        run: scheduled,
        terminal: None,
        run_state: "running".into(),
        parent_execution: None,
        financial_scope: Some(Uuid::new_v4()),
        variant: None,
        step: "start".into(),
        execution: Uuid::new_v4(),
        job: Uuid::new_v4(),
        ordinal: 2,
        park: None,
        generation: None,
        completed: true,
        route: Some("success".into()),
        observed_output: Some(json!({
            "items":[{"id":released},{"id":withheld}],"next_cursor":null
        })),
    });
    assert_eq!(graph.validate_identity(&facts, &paths), Ok(()));
    facts[1].observed_output.as_mut().unwrap()["items"] = json!([{"id":withheld},{"id":released}]);
    assert!(
        graph
            .validate_identity(&facts, &paths)
            .unwrap_err()
            .contains("page")
    );
}
