//! A department's full page (ui-department 03): its card and one tab's content, read under the
//! same scope and rules as the workspace, so the numbers agree with its card and inspector.
use super::*;
use crate::application::{
    ports::unit_resources::UnitBudgetState,
    workflow::reads::{ActivityEvent, ActivityPosition},
};
use crate::domain::workflow::RunId;
use crate::entities::department::DepartmentAdministrationEntry;

/// How many members the Overview's avatar stack shows, and how many desks its desk panel.
pub const OVERVIEW_MEMBERS: usize = 6;
pub const OVERVIEW_DESKS: usize = 3;

/// The department's parent as this reader may name it.
#[derive(Debug, Clone)]
pub enum ParentLabel {
    /// The root has no parent.
    Root,
    Visible(Box<Department>),
    /// It has one the reader may not see; it is never named.
    Unavailable,
}

#[derive(Debug, Clone)]
pub struct DepartmentDetail {
    pub card: DepartmentCard,
    pub parent: ParentLabel,
    pub content: DetailContent,
}

#[derive(Debug, Clone)]
pub enum DetailContent {
    Overview(Overview),
    Work(WorkContent),
    Members(WorkspacePage<MemberRow>),
    Desks(WorkspacePage<WorkspaceDesk>),
    Activity(Activity),
    Learning,
}

#[derive(Debug, Clone)]
pub struct Overview {
    /// `None` with the card's metrics: the restricted state.
    pub attention: Option<AttentionPage>,
    pub work: Option<Vec<WorkRow>>,
    pub members: WorkspacePage<MemberRow>,
    pub desks: WorkspacePage<WorkspaceDesk>,
    /// The department's spend caps, for its managers only.
    pub spend: Option<Vec<UnitBudgetState>>,
}

#[derive(Debug, Clone)]
pub enum WorkContent {
    /// The reader inspects none of the department's desks.
    Restricted,
    Runs(WorkspacePage<WorkRow>),
    /// Attention items are their own list, never a run state.
    Attention(AttentionPage),
}

#[derive(Debug, Clone)]
pub struct Activity {
    /// Workflow events on the department's inspectable desks; `None` as for `metrics`.
    pub events: Option<WorkspacePage<ActivityRow>>,
    /// The department's recent administration, for its managers only.
    pub history: Option<Vec<DepartmentAdministrationEntry>>,
}

/// One run event with the names it is shown with.
#[derive(Debug, Clone)]
pub struct ActivityRow {
    pub event: ActivityEvent,
    pub title: Option<String>,
    pub desk: Option<String>,
}

impl DepartmentWorkspace {
    /// A visible department's page at `request.tab`. Anything else is not found.
    pub async fn detail(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        request: &WorkspaceRequest,
    ) -> AppResult<DepartmentDetail> {
        let selected = scope.department(department)?.clone();
        let started = Instant::now();
        let metrics = self.metrics(scope).await?;
        let counted = started.elapsed();
        let summaries = self.summaries(scope, &[department]).await?;
        let card = build_card(
            scope,
            &selected,
            0,
            parent_unavailable(scope, &selected),
            &summaries,
            &metrics,
        )?;
        let parent = match selected.parent_id {
            None => ParentLabel::Root,
            Some(parent) => scope
                .department(parent)
                .map_or(ParentLabel::Unavailable, |parent| {
                    ParentLabel::Visible(Box::new(parent.clone()))
                }),
        };
        let operational = card.metrics.is_some();
        let content = match request.tab {
            DepartmentTab::Overview => DetailContent::Overview(Overview {
                attention: match operational {
                    true => Some(
                        self.attention_page(scope, department, None, ATTENTION_PREVIEW)
                            .await?,
                    ),
                    false => None,
                },
                work: match operational {
                    true => Some(self.work_preview(scope, department).await?),
                    false => None,
                },
                members: self
                    .members(scope, department, &PageInput::first(OVERVIEW_MEMBERS))
                    .await?,
                desks: self
                    .desks(scope, department, &PageInput::first(OVERVIEW_DESKS))
                    .await?,
                spend: match scope.capabilities().manages(department) {
                    true => Some(
                        self.budgets
                            .unit_budget_states(
                                scope.viewer.user_id,
                                scope.company(),
                                department.as_uuid(),
                            )
                            .await?,
                    ),
                    false => None,
                },
            }),
            DepartmentTab::Work => DetailContent::Work(match (operational, request.filter) {
                (false, _) => WorkContent::Restricted,
                (true, WorkFilter::Attention) => WorkContent::Attention(
                    self.attention_page(
                        scope,
                        department,
                        request.page.token().as_deref(),
                        request.page.limit(),
                    )
                    .await?,
                ),
                (true, filter) => WorkContent::Runs(
                    self.work_page(scope, department, filter, &request.page)
                        .await?,
                ),
            }),
            DepartmentTab::Members => {
                DetailContent::Members(self.members(scope, department, &request.page).await?)
            }
            DepartmentTab::Desks => {
                DetailContent::Desks(self.desks(scope, department, &request.page).await?)
            }
            DepartmentTab::Activity => DetailContent::Activity(Activity {
                events: match operational {
                    true => Some(self.activity(scope, department, &request.page).await?),
                    false => None,
                },
                history: match scope.capabilities().manages(department) {
                    true => Some(
                        self.departments
                            .administration_history(
                                scope.viewer.user_id,
                                scope.company(),
                                department,
                            )
                            .await?,
                    ),
                    false => None,
                },
            }),
            DepartmentTab::Learning => {
                if !scope.capabilities().manages(department) {
                    return Err(AppError::NotFound("Department not found".into()));
                }
                DetailContent::Learning
            }
        };
        warn_if_slow(scope, "detail", counted, started.elapsed() - counted);
        Ok(DepartmentDetail {
            card,
            parent,
            content,
        })
    }

    /// A page of the department's top-level runs on its inspectable desks, newest first, in one
    /// state (or the open ones), with their workflow, desk and current agents. Succeeded lists
    /// the runs the card's completion count counts: those finished in the scope's window.
    async fn work_page(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        filter: WorkFilter,
        page: &PageInput,
    ) -> AppResult<WorkspacePage<WorkRow>> {
        let key = scope.cursor_scope(&format!("work:{department}:{}", filter.as_str()));
        let after = match page.position(&key)? {
            None => None,
            Some(CursorPosition::Work { id, .. }) => Some(*id),
            Some(_) => return Err(invalid_cursor()),
        };
        let state = match filter {
            WorkFilter::Open | WorkFilter::Attention => None,
            WorkFilter::Running => Some("running"),
            WorkFilter::Waiting => Some("waiting"),
            WorkFilter::Queued => Some("queued"),
            WorkFilter::Succeeded => Some("succeeded"),
            WorkFilter::Failed => Some("failed"),
            WorkFilter::Cancelled => Some("cancelled"),
        };
        let run_filter = RunFilter {
            lineage: RunLineage::TopLevel,
            department: Some(department),
            channels: Some(scope.inspectable_desks(department)),
            open: filter == WorkFilter::Open,
            state: state.map(str::to_owned),
            finished_since: (filter == WorkFilter::Succeeded).then(|| scope.cutoff()),
            ..RunFilter::default()
        };
        let request = PageRequest::new(after, Some(page.limit() as i64))?;
        let company = CompanyId::new(scope.company());
        let found = self.runs.list_runs(company, &run_filter, request).await?;
        let rows = self.work_rows(scope, department, found.items).await?;
        let next_cursor = found.more.then(|| rows.last()).flatten().map(|row| {
            WorkspaceCursor::encode(
                &key,
                CursorPosition::Work {
                    at: row.summary.created_at,
                    id: row.summary.run.as_uuid(),
                },
            )
        });
        Ok(WorkspacePage {
            items: rows,
            next_cursor,
        })
    }

    /// Names each run: its workflow's title, its desk and the agents on it now.
    pub(super) async fn work_rows(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        runs: Vec<RunSummary>,
    ) -> AppResult<Vec<WorkRow>> {
        let company = CompanyId::new(scope.company());
        let workflows: Vec<Uuid> = runs.iter().map(|run| run.workflow.as_uuid()).collect();
        let titles = self.titles.workflow_titles(company, &workflows).await?;
        let ids: Vec<RunId> = runs.iter().map(|run| run.run).collect();
        let mut agents = self.runs.run_agents(company, &ids).await?;
        let desks = self.desk_names(scope, department).await?;
        Ok(runs
            .into_iter()
            .map(|summary| WorkRow {
                title: titles.get(&summary.workflow.as_uuid()).cloned(),
                desk: match summary.association.target() {
                    Some(AddressTarget::Desk(desk)) => desks.get(&desk).cloned(),
                    _ => None,
                },
                agents: agents.remove(&summary.run).unwrap_or_default(),
                summary,
            })
            .collect())
    }

    async fn desk_names(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
    ) -> AppResult<HashMap<Uuid, String>> {
        Ok(self
            .roster
            .desks(CompanyId::new(scope.company()), department)
            .await?
            .into_iter()
            .map(|desk| (desk.id, desk.name))
            .collect())
    }

    /// A page of workflow events on the department's inspectable desks, newest first.
    async fn activity(
        &self,
        scope: &WorkspaceScope,
        department: DepartmentId,
        page: &PageInput,
    ) -> AppResult<WorkspacePage<ActivityRow>> {
        let key = scope.cursor_scope(&format!("activity:{department}"));
        let after = match page.position(&key)? {
            None => None,
            Some(CursorPosition::Activity { at, run, sequence }) => Some(ActivityPosition {
                at: *at,
                run: *run,
                sequence: *sequence,
            }),
            Some(_) => return Err(invalid_cursor()),
        };
        let company = CompanyId::new(scope.company());
        let events = self
            .runs
            .channel_activity(
                company,
                &scope.inspectable_desks(department),
                after,
                page.limit() + 1,
            )
            .await?;
        let workflows: Vec<Uuid> = events
            .iter()
            .map(|event| event.workflow.as_uuid())
            .collect();
        let titles = self.titles.workflow_titles(company, &workflows).await?;
        let desks = self.desk_names(scope, department).await?;
        let rows = events
            .into_iter()
            .map(|event| ActivityRow {
                title: titles.get(&event.workflow.as_uuid()).cloned(),
                desk: desks.get(&event.channel).cloned(),
                event,
            })
            .collect();
        Ok(paged(rows, page.limit(), &key, |row| {
            CursorPosition::Activity {
                at: row.event.at,
                run: row.event.run.as_uuid(),
                sequence: row.event.sequence,
            }
        }))
    }
}
