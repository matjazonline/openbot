//! `/ui/workflow-runs` (p09 B2a): the runs workspace, its list, one run's pane and one step of
//! it, the controls (cancel, retry, rerun, the reconciliation annotation) through the JSON
//! routes' own commands, and the run event stream the page reloads on. A run is shown to whoever
//! the JSON routes show it to: an owner or admin of the company who can see the run's channel.
use super::super::bindings::{Visibility, company_agent, company_workflow, visible_binding};
use super::super::board::visible_board;
use super::*;
use crate::adapters::http::routes::deserialize_empty_string_as_none;
use crate::application::workflow::authoring::workflow_graph;
use crate::application::workflow::board::{BoardWindow, RunBoardScope};
use crate::application::workflow::reads::{
    MAX_BINDING_OPTIONS, MAX_LISTED, PageRequest, RunFilter, RunLineage, RunStateName, RunSummary,
};
use crate::application::workflow::run_views::{RunReadScope, RunView};
use crate::domain::workflow::{RunId, WorkflowBindingId, WorkflowId};
use axum::extract::{Path, Query};
use serde::Deserialize;
#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::HashMap;

mod controls;
mod events;
mod gmail;
mod history;

use controls::*;

const LIST_PAGE: i64 = 50;
const CANCEL_ROUTE: &str = "/ui/workflow-runs/{run_id}/cancel";
const RETRY_ROUTE: &str = "/ui/workflow-runs/{run_id}/retry";
const RERUN_ROUTE: &str = "/ui/workflow-runs/{run_id}/rerun";
const RECONCILE_ROUTE: &str = "/ui/workflow-runs/{run_id}/reconcile";
/// Every write this workspace registers; the CSRF test routes these same patterns.
#[cfg(test)]
const WRITE_ROUTES: [&str; 5] = [
    CANCEL_ROUTE,
    RETRY_ROUTE,
    RERUN_ROUTE,
    RECONCILE_ROUTE,
    gmail::ROUTE,
];

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/ui/workflow-runs", get(workspace))
        .route(gmail::ROUTE, get(gmail::page).post(gmail::submit))
        .route("/ui/workflow-runs/list", get(list))
        .route("/ui/workflow-runs/events", get(events::stream))
        .route("/ui/workflow-runs/{run_id}", get(pane))
        .route("/ui/workflow-runs/{run_id}/steps/{execution_id}", get(step))
        .route(
            "/ui/workflow-runs/{run_id}/steps/{execution_id}/history",
            get(history::history),
        )
        .route(CANCEL_ROUTE, post(cancel))
        .route(RETRY_ROUTE, post(retry))
        .route(RERUN_ROUTE, post(rerun))
        .route(RECONCILE_ROUTE, post(reconcile))
}

#[derive(Debug, Deserialize)]
pub struct WorkspaceQuery {
    pub company_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub binding_id: Option<Uuid>,
    /// A workflow of the company; "" (the select's "any") is none.
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub workflow_id: Option<Uuid>,
    /// An agent of the company; "" is none.
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub agent_id: Option<Uuid>,
    /// A department of the company: runs on its desks; "" is none.
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub department_id: Option<Uuid>,
    /// A goal the viewer may see: runs recorded for it; "" is none.
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub goal_id: Option<Uuid>,
    pub state: Option<String>,
    /// `board` for the board, `waiting` for what waits on a person; anything else, or nothing,
    /// is the list.
    pub view: Option<String>,
    /// The board's finished-column window (see [`pages::board_window`]).
    pub window: Option<String>,
    /// With `view=board`, `columns` answers only the `#run-board` region.
    pub part: Option<String>,
    /// `columns` from the board's reload leaf, which keeps only the columns: the toolbar's
    /// options are not read.
    pub reload: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub company_id: Uuid,
    pub binding_id: Option<Uuid>,
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub workflow_id: Option<Uuid>,
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub agent_id: Option<Uuid>,
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub department_id: Option<Uuid>,
    #[serde(default, deserialize_with = "deserialize_empty_string_as_none")]
    pub goal_id: Option<Uuid>,
    pub state: Option<String>,
    pub after: Option<Uuid>,
    /// The run open in the pane, highlighted in the entries.
    pub run_id: Option<Uuid>,
    /// How many rows the list has read so far (visible and hidden).
    pub shown: Option<usize>,
    pub part: Option<ListPart>,
}

/// Which part of the list a GET answers: absent, the whole region (a filter change); `entries`,
/// the entries again as far as the list had read (a wake-up or another run opened); `more`, the
/// next page after `after` ("Load more").
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListPart {
    Entries,
    More,
}

/// One read of the list: the runs the caller may see, how many were left out, the cursor past
/// them, and the workflow titles they name.
struct RunPage {
    items: Vec<RunSummary>,
    hidden: usize,
    next: Option<Uuid>,
    titles: HashMap<Uuid, String>,
}

impl RunPage {
    /// Rows this read took from the list, visible or not.
    fn read(&self) -> usize {
        self.items.len() + self.hidden
    }
}

/// The scope a request names: binding, workflow, agent and department ids as given.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScopeIds {
    pub binding: Option<Uuid>,
    pub workflow: Option<Uuid>,
    pub agent: Option<Uuid>,
    pub department: Option<Uuid>,
    pub goal: Option<Uuid>,
}

impl ScopeIds {
    fn of_workspace(query: &WorkspaceQuery) -> Self {
        Self {
            binding: query.binding_id,
            workflow: query.workflow_id,
            agent: query.agent_id,
            department: query.department_id,
            goal: query.goal_id,
        }
    }

    fn of_list(query: &ListQuery) -> Self {
        Self {
            binding: query.binding_id,
            workflow: query.workflow_id,
            agent: query.agent_id,
            department: query.department_id,
            goal: query.goal_id,
        }
    }

    fn view<'a>(&self, state: Option<&'a str>) -> pages::RunFilterView<'a> {
        pages::RunFilterView {
            binding: self.binding,
            workflow: self.workflow,
            agent: self.agent,
            department: self.department,
            goal: self.goal,
            state,
        }
    }
}

/// What a board read renders: the whole region with the toolbar's options, or (the reload leaf's
/// `reload=columns`) only what the leaf keeps, the columns, leaving the options unread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoardRead {
    Region,
    Columns,
}

impl BoardRead {
    fn of(query: &WorkspaceQuery) -> Self {
        match query.reload.as_deref() {
            Some("columns") => Self::Columns,
            _ => Self::Region,
        }
    }
}

/// A scope resolved company-scoped: a binding the caller may see, a workflow and an agent of the
/// company. Any other id is not found, never ignored.
#[derive(Debug, Clone, Copy, Default)]
struct Scope {
    binding: Option<WorkflowBindingId>,
    workflow: Option<WorkflowId>,
    agent: Option<Uuid>,
    department: Option<crate::entities::department::DepartmentId>,
    goal: Option<crate::entities::department::DepartmentId>,
}

#[derive(Debug, Deserialize)]
pub struct CompanyQuery {
    pub company_id: Uuid,
}

/// A state filter value the list accepts; anything else lists every state.
fn state_filter(state: Option<&str>) -> Option<String> {
    state
        .and_then(RunStateName::parse)
        .map(|state| state.as_str().to_owned())
}

impl Ui {
    fn run_read_scope(
        &self,
        company: Uuid,
        run: Uuid,
    ) -> AppResult<crate::application::workflow::run_views::RunReadScope> {
        Ok(crate::application::workflow::run_views::RunReadScope {
            company: super::company(company),
            run: RunId::new(run),
            viewer: self.actor()?,
        })
    }

    /// The run, when the caller may see it: the company is one they manage (`self.company`
    /// first), and the run's channel is one they can see. Anything else is not found.
    async fn visible_run(&self, company: Uuid, run: Uuid) -> AppResult<RunView> {
        let not_found = || AppError::NotFound("Workflow run not found".into());
        let company_id = super::company(company);
        let view = self
            .engine
            .run_views()
            .run_view(crate::application::workflow::run_views::RunReadScope {
                company: company_id,
                run: RunId::new(run),
                viewer: self.actor()?,
            })
            .await?
            .ok_or_else(not_found)?;
        let mut visibility = Visibility::new(&self.engine, company_id, self.actor()?);
        if !visibility.allows(view.detail.summary.association).await? {
            return Err(not_found());
        }
        Ok(view)
    }

    /// User names by id, for the actors a run's history names.
    async fn people(&self, company: Uuid) -> AppResult<HashMap<Uuid, String>> {
        Ok(self
            .engine
            .authoring_reads()
            // Only the people are read here; the connection lists' reach is irrelevant.
            .binding_options(super::company(company), self.user)
            .await?
            .people
            .into_iter()
            .map(|person| (person.id, person.label))
            .collect())
    }

    async fn run_pane_html(
        &self,
        company: Uuid,
        run: Uuid,
        banner: Option<pages::RunBanner<'_>>,
    ) -> AppResult<String> {
        let parts = self.pane_parts(company, run).await?;
        Ok(pages::run_pane(&parts.view(
            company,
            self.user,
            Uuid::new_v4(),
            banner,
        )))
    }

    /// What a pane renders from, for a run the caller may see.
    async fn pane_parts(&self, company: Uuid, run: Uuid) -> AppResult<PaneParts> {
        if self
            .engine
            .request_persistence()
            .has_meta_financial_request()
        {
            return self.pane_parts_in_scope(company, run).await;
        }
        let scoped = super::super::protect_read(
            &self.engine,
            self.run_read_scope(company, run)?,
            "html-run-pane",
            &[],
            &crate::adapters::persistence::workflow::meta_financial_http::VISIBILITY,
        )
        .await?;
        let mut ui = self.clone();
        ui.engine = scoped.engine.clone();
        let result = ui.pane_parts_in_scope(company, run).await;
        let closed = scoped.finish().await;
        let result = result?;
        closed?;
        Ok(result)
    }

    async fn pane_parts_in_scope(&self, company: Uuid, run: Uuid) -> AppResult<PaneParts> {
        let mut view = self.visible_run(company, run).await?;
        let company_id = super::company(company);
        let run_id = RunId::new(run);
        let bundle = self
            .engine
            .run_views()
            .run_bundle(company_id, run_id)
            .await?;
        let graph_html = match bundle {
            Some(bundle) => {
                let compiled = bundle.compiled();
                let definition = compiled.graph().definition();
                if !view.payload_restricted && definition.steps.keys().any(|id| compiled.rule(id).is_some()) {
                    // Rule details are configuration payload read from the pinned bundle.
                    // Check current clearance after loading it, as step history does.
                    let visibility = self.engine.run_views().run_visibility(RunReadScope {
                        company: company_id,
                        run: run_id,
                        viewer: self.actor()?,
                    }).await?.ok_or_else(|| AppError::NotFound("Workflow run not found".into()))?;
                    view.project(visibility);
                }
                pages::workflow_run_graph(
                    &workflow_graph(definition),
                    &view,
                    company,
                    (!view.payload_restricted).then_some(compiled),
                )
            }
            None => r#"<p class="text-sm opacity-70">The workflow map is unavailable because this run's saved workflow bundle is missing.</p>"#.to_owned(),
        };
        let people = self.people(company).await?;
        let calls = self
            .call_access(
                company,
                &view.channel_calls,
                view.called_by.as_ref(),
                &view.children,
            )
            .await?;
        Ok(PaneParts {
            view,
            graph_html,
            people,
            calls,
        })
    }

    /// What the viewer may follow from these calls (gate AWC-P05-D2 r2, D1): a run they may
    /// open (its knowledge level read and its association visible, as `visible_run` judges), a
    /// desk they may see, and a desk whose response settings they may read (its responder).
    async fn call_access(
        &self,
        company: Uuid,
        calls: &crate::application::workflow::channel_call_views::ChannelCallPage,
        origin: Option<&crate::application::workflow::channel_call_views::ChannelCallOrigin>,
        children: &[crate::application::workflow::run_views::ChildRun],
    ) -> AppResult<pages::CallAccess> {
        use crate::application::workflow::RelatedChannelId;
        let company_id = super::company(company);
        let actor = self.actor()?;
        let mut visibility = Visibility::new(&self.engine, company_id, actor);
        let mut access = pages::CallAccess::default();
        let runs = calls
            .items
            .iter()
            // The final batched child read is newer than the call page's copy of this level.
            .filter(|call| !children.iter().any(|child| child.run == call.child))
            .map(|call| (call.child, call.child_association, call.child_readable))
            .chain(origin.map(|origin| {
                (
                    origin.caller,
                    origin.caller_association,
                    origin.caller_readable,
                )
            }))
            .chain(
                children
                    .iter()
                    .map(|child| (child.run, child.association, child.payload_visible)),
            );
        for (run, association, readable) in runs {
            if readable && visibility.allows(association).await? {
                access.runs.insert(run.as_uuid());
            }
        }
        let desks: std::collections::BTreeSet<Uuid> = calls
            .items
            .iter()
            .map(|call| call.desk)
            .chain(origin.map(|origin| origin.desk))
            .collect();
        for desk in desks {
            if visibility
                .allows(RelatedAssociation::Channel(RelatedChannelId::new(desk)))
                .await?
            {
                access.desks.insert(desk);
            }
            // Only the call list names a responder; the origin line never does.
            if !calls.items.iter().any(|call| call.desk == desk) {
                continue;
            }
            match self
                .engine
                .channel_replies()
                .channel_reply_settings(
                    company_id,
                    crate::entities::address::AddressTarget::Desk(desk),
                    actor,
                )
                .await
            {
                Ok(_) => {
                    access.responders.insert(desk);
                }
                Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {}
                Err(error) => return Err(error),
            }
        }
        // A final review is linked only when the viewer may open that decision, judged by the
        // decision page's own authority (gate D1; AWC-P05-B2-F1). At most one per listed call.
        for call in &calls.items {
            let crate::application::workflow::channel_call_views::CallPhase::AwaitingFinalReview {
                decision,
            } = call.phase
            else {
                continue;
            };
            match self
                .engine
                .decisions()
                .read_decision(
                    company_id,
                    actor,
                    crate::application::workflow::decisions::DecisionId(decision),
                )
                .await
            {
                Ok(_) => {
                    access.decisions.insert(decision);
                }
                Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(access)
    }

    /// `ids` resolved company-scoped (see [`Scope`]).
    async fn scope(&self, company: Uuid, ids: ScopeIds) -> AppResult<Scope> {
        let company_id = super::company(company);
        Ok(Scope {
            binding: match ids.binding {
                Some(binding) => Some(
                    visible_binding(&self.engine, company_id, self.actor()?, binding)
                        .await?
                        .binding,
                ),
                None => None,
            },
            workflow: match ids.workflow {
                Some(workflow) => Some(company_workflow(&self.engine, company_id, workflow).await?),
                None => None,
            },
            agent: match ids.agent {
                Some(agent) => Some(company_agent(&self.engine, company_id, agent).await?),
                None => None,
            },
            department: match ids.department {
                Some(_) => crate::adapters::http::routes::known_department(
                    &self.desk_departments(company).await?,
                    ids.department,
                )?,
                None => None,
            },
            // Plan08 03D.2 (gate D2 r2 F3): only a goal the viewer may see; any other is not
            // found, so the board never names a goal its viewer could not open.
            goal: match ids.goal {
                Some(goal) => {
                    let goal = crate::entities::department::DepartmentId::new(goal);
                    if !self
                        .departments
                        .goal_visible(self.user, company, goal)
                        .await?
                    {
                        return Err(AppError::NotFound("Goal not found".into()));
                    }
                    Some(goal)
                }
                None => None,
            },
        })
    }

    /// The company's departments by desk. The runs workspace is the managers', so every one.
    async fn desk_departments(
        &self,
        company: Uuid,
    ) -> AppResult<crate::entities::department::DeskDepartments> {
        self.departments
            .desk_departments(
                self.user,
                company,
                &[],
                crate::entities::department::ArchivedUnits::Include,
            )
            .await
    }

    /// The workflows and agents the scope controls offer, each at most [`MAX_BINDING_OPTIONS`]
    /// by label, with whether it was cut.
    async fn scope_options(&self, company: Uuid) -> AppResult<pages::ScopeOptions> {
        let definitions = self
            .engine
            .reads()
            .list_definitions(
                super::company(company),
                None,
                PageRequest::new(None, Some(MAX_BINDING_OPTIONS))?,
            )
            .await?;
        let workflows = definitions
            .items
            .into_iter()
            .map(|definition| pages::ScopeOption {
                id: definition.workflow.as_uuid(),
                label: match (definition.title.is_empty(), definition.archived) {
                    (true, _) => "(untitled workflow)".to_owned(),
                    (false, true) => format!("{} (archived)", definition.title),
                    (false, false) => definition.title,
                },
            })
            .collect();
        let (agents, agents_cut) = self
            .engine
            .authoring_reads()
            .agent_options(super::company(company))
            .await?;
        let agents = agents
            .into_iter()
            .map(|agent| pages::ScopeOption {
                id: agent.id,
                label: agent.label,
            })
            .collect();
        // Archived departments are no scope to start from (Plan08 02E.2).
        let departments = self.desk_departments(company).await?.choices(None);
        let departments = crate::entities::department::department_tree(&departments)
            .into_iter()
            .map(|(depth, department)| pages::ScopeOption {
                id: department.id.as_uuid(),
                label: format!("{}{}", "\u{a0}\u{a0}".repeat(depth), department.name),
            })
            .collect();
        let (goals, goals_cut) = self.departments.goal_choices(self.user, company).await?;
        let goals = goals
            .into_iter()
            .map(|(id, label)| pages::ScopeOption { id, label })
            .collect();
        Ok(pages::ScopeOptions {
            workflows,
            workflows_cut: definitions.more,
            agents,
            agents_cut,
            departments,
            goals,
            goals_cut,
        })
    }

    /// The `#run-board` region of `company`'s top-level runs in the scope `ids` names (resolved
    /// company-scoped; an id outside it is not found), read now, with `selected` highlighted.
    async fn board_html(
        &self,
        company: Uuid,
        ids: ScopeIds,
        window: BoardWindow,
        selected: Option<Uuid>,
        read: BoardRead,
    ) -> AppResult<String> {
        self.board_html_at(company, ids, window, selected, read, chrono::Utc::now())
            .await
    }

    /// [`Self::board_html`] read as of `as_of`: the window's cutoff and the cards' ages count from
    /// it, so every read (each wake-up) recomputes them.
    async fn board_html_at(
        &self,
        company: Uuid,
        ids: ScopeIds,
        window: BoardWindow,
        selected: Option<Uuid>,
        read: BoardRead,
        as_of: chrono::DateTime<chrono::Utc>,
    ) -> AppResult<String> {
        let company_id = super::company(company);
        let actor = self.actor()?;
        let resolved = self.scope(company, ids).await?;
        let scope = RunBoardScope {
            binding: resolved.binding,
            workflow: resolved.workflow,
            agent: resolved.agent,
            department: resolved.department,
            goal: resolved.goal,
        };
        let board = visible_board(&self.engine, company_id, actor, &scope, window, as_of).await?;
        let workflows: Vec<Uuid> = board
            .columns
            .iter()
            .flat_map(|column| column.cards.iter().map(|card| card.workflow.as_uuid()))
            .collect();
        let titles = self
            .engine
            .run_views()
            .workflow_titles(company_id, &workflows)
            .await?;
        let options = match read {
            BoardRead::Region => self.scope_options(company).await?,
            BoardRead::Columns => pages::ScopeOptions::default(),
        };
        Ok(pages::run_board(&pages::RunBoardView {
            company_id: company,
            columns: &board.columns,
            children: &board.children,
            titles: &titles,
            window,
            scope: ids.view(None),
            options: &options,
            selected,
            as_of,
        }))
    }

    /// Up to `size` rows of the list after `after`, as the caller may see them.
    async fn run_page(
        &self,
        company: Uuid,
        filter: RunFilter,
        after: Option<Uuid>,
        size: i64,
    ) -> AppResult<RunPage> {
        let company_id = super::company(company);
        let page = self
            .engine
            .reads()
            .list_runs(company_id, &filter, PageRequest::new(after, Some(size))?)
            .await?;
        let next = page
            .more
            .then(|| page.items.last().map(|last| last.run.as_uuid()))
            .flatten();
        let mut visibility = Visibility::new(&self.engine, company_id, self.actor()?);
        let mut visible = Vec::new();
        let mut hidden = 0;
        for run in page.items {
            if visibility.allows(run.association).await? {
                visible.push(run);
            } else {
                hidden += 1;
            }
        }
        visibility.report("workflow-runs-ui");
        let workflows: Vec<Uuid> = visible.iter().map(|run| run.workflow.as_uuid()).collect();
        let titles = self
            .engine
            .run_views()
            .workflow_titles(company_id, &workflows)
            .await?;
        Ok(RunPage {
            items: visible,
            hidden,
            next,
            titles,
        })
    }
}

/// GET /ui/workflow-runs — the workspace, with `run_id` open when given: the list, or with
/// `view=board` the board.
async fn workspace(ui: Ui, Query(query): Query<WorkspaceQuery>) -> AppResult<Html<String>> {
    match pages::RunsView::parse(query.view.as_deref()) {
        pages::RunsView::Board => return board_workspace(ui, query).await,
        pages::RunsView::Waiting => return waiting_workspace(ui, query).await,
        pages::RunsView::List => {}
    }
    let frame = ui.frame(query.company_id).await?;
    let Some(company) = frame.company.as_ref().map(|access| &access.company) else {
        return Ok(Html(frame.render(&ui.config, |_, _| String::new())));
    };
    let company_id = company.id;
    let state = state_filter(query.state.as_deref());
    let ids = ScopeIds::of_workspace(&query);
    let scope = ui.scope(company_id, ids).await?;
    let page = ui
        .run_page(
            company_id,
            run_filter(scope, state.clone()),
            None,
            LIST_PAGE,
        )
        .await?;
    let options = ui.scope_options(company_id).await?;
    let list_html = pages::run_list(&pages::RunListView {
        company_id,
        items: &page.items,
        hidden: page.hidden,
        next: page.next,
        selected: query.run_id,
        read: page.read(),
        filter: ids.view(state.as_deref()),
        titles: &page.titles,
        options: &options,
    });
    let google_start = if let Some(binding) = scope.binding {
        let actor = ui.actor()?;
        let company = super::company(company_id);
        ui.engine
            .google_binding_evidence(company, actor, binding)
            .await?
            .map(|evidence| {
                let label = pages::google_workflow_start_label(&evidence.operations);
                format!(
                    r#"<p><a class="link" href="{}">{label}</a></p>"#,
                    pages::escape_html_attr(&gmail::initial_url(company_id, binding.as_uuid())),
                )
            })
            .unwrap_or_default()
    } else {
        String::new()
    };
    let list_html = format!("{google_start}{list_html}");
    let pane_html = match query.run_id {
        Some(run) => ui.run_pane_html(company_id, run, None).await?,
        None => pages::run_empty_pane("Choose a run to see what it did."),
    };
    Ok(Html(frame.render(&ui.config, |user, company| {
        pages::runs_workspace_page(&pages::RunsWorkspace {
            user,
            company,
            list_html: &list_html,
            pane_html: &pane_html,
        })
    })))
}

/// The board workspace, or with `part=columns` its `#run-board` region alone (a filter change
/// or a wake-up), for a company the caller manages.
async fn board_workspace(ui: Ui, query: WorkspaceQuery) -> AppResult<Html<String>> {
    let window = pages::board_window(query.window.as_deref());
    if query.part.as_deref() == Some("columns") {
        let requested = query
            .company_id
            .ok_or_else(|| AppError::NotFound("Company not found".into()))?;
        let company = ui.company(requested).await?.id;
        return Ok(Html(
            ui.board_html(
                company,
                ScopeIds::of_workspace(&query),
                window,
                query.run_id,
                BoardRead::of(&query),
            )
            .await?,
        ));
    }
    let frame = ui.frame(query.company_id).await?;
    let Some(company) = frame.company.as_ref().map(|access| &access.company) else {
        return Ok(Html(frame.render(&ui.config, |_, _| String::new())));
    };
    let company_id = company.id;
    let board_html = ui
        .board_html(
            company_id,
            ScopeIds::of_workspace(&query),
            window,
            query.run_id,
            BoardRead::Region,
        )
        .await?;
    let pane_html = match query.run_id {
        Some(run) => Some(ui.run_pane_html(company_id, run, None).await?),
        None => None,
    };
    Ok(Html(frame.render(&ui.config, |user, company| {
        pages::runs_board_page(&pages::RunsBoardPage {
            user,
            company,
            board_html: &board_html,
            pane_html: pane_html.as_deref(),
        })
    })))
}

/// "Waiting on a person" (01-departments 04B.4): the company's open work queue — parked human
/// decisions and the run problems escalated to a person — grouped by the department of the desk
/// it came from, narrowed to one department when one is chosen. A read over the attention queue;
/// it keeps no state of its own.
async fn waiting_workspace(ui: Ui, query: WorkspaceQuery) -> AppResult<Html<String>> {
    let frame = ui.frame(query.company_id).await?;
    let Some(company) = frame.company.as_ref().map(|access| &access.company) else {
        return Ok(Html(frame.render(&ui.config, |_, _| String::new())));
    };
    let company_id = company.id;
    let departments = ui.desk_departments(company_id).await?;
    let department =
        crate::adapters::http::routes::known_department(&departments, query.department_id)?;
    let viewer = frame.viewer();
    let listing = ui
        .attention
        .list(
            &viewer,
            company_id,
            crate::application::attention::AttentionListRequest {
                // The runs workspace is the managers': the team's whole queue.
                view: crate::entities::attention::AttentionView::TeamWork,
                cursor: None,
                limit: Some(crate::entities::attention::AttentionQuery::MAX_LIMIT),
                department,
            },
        )
        .await?;
    let scope = ScopeIds {
        department: query.department_id,
        ..ScopeIds::default()
    };
    let list_html = pages::runs_waiting(&pages::RunsWaitingView {
        company_id,
        scope: scope.view(None),
        departments: &departments,
        department,
        page: &listing.page,
    });
    Ok(Html(frame.render(&ui.config, |user, company| {
        pages::runs_workspace_page(&pages::RunsWorkspace {
            user,
            company,
            list_html: &list_html,
            pane_html: &pages::run_empty_pane(
                "Each item opens the decision or the run it is waiting on.",
            ),
        })
    })))
}

/// GET /ui/workflow-runs/list — the list region, its entries again, or the next page (see
/// [`ListPart`]).
async fn list(ui: Ui, Query(query): Query<ListQuery>) -> AppResult<Html<String>> {
    let company = ui.company(query.company_id).await?.id;
    let state = state_filter(query.state.as_deref());
    let shown = query.shown.unwrap_or(0).min(MAX_LISTED as usize);
    let (after, size) = match query.part {
        Some(ListPart::More) => (query.after, (MAX_LISTED - shown as i64).clamp(1, LIST_PAGE)),
        // As many rows as the list held, from the top, so a wake-up keeps what "Load more" added
        // (up to the bound of one read).
        Some(ListPart::Entries) => (
            None,
            i64::try_from(shown)
                .unwrap_or(MAX_LISTED)
                .clamp(LIST_PAGE, MAX_LISTED),
        ),
        None => (None, LIST_PAGE),
    };
    let ids = ScopeIds::of_list(&query);
    let scope = ui.scope(company, ids).await?;
    let page = ui
        .run_page(company, run_filter(scope, state.clone()), after, size)
        .await?;
    // Only the whole region shows the controls; a wake-up or "Load more" reads no options.
    let options = match query.part {
        None => ui.scope_options(company).await?,
        Some(_) => pages::ScopeOptions::default(),
    };
    let view = pages::RunListView {
        company_id: company,
        items: &page.items,
        hidden: page.hidden,
        next: page.next,
        selected: query.run_id,
        read: match query.part {
            Some(ListPart::More) => shown + page.read(),
            _ => page.read(),
        },
        filter: ids.view(state.as_deref()),
        titles: &page.titles,
        options: &options,
    };
    Ok(Html(match query.part {
        Some(ListPart::More | ListPart::Entries) => pages::run_list_update(&view),
        None => pages::run_list(&view),
    }))
}

fn run_filter(scope: Scope, state: Option<String>) -> RunFilter {
    RunFilter {
        binding: scope.binding,
        workflow: scope.workflow,
        state,
        agent: scope.agent,
        // The list is the forensic feed: children stay in it, labelled with their parent.
        lineage: RunLineage::Any,
        department: scope.department,
        goal: scope.goal,
        channels: None,
        open: false,
        finished_since: None,
    }
}

/// A run's pane, its graph with progress, and the people it names.
struct PaneParts {
    view: RunView,
    graph_html: String,
    people: HashMap<Uuid, String>,
    calls: pages::CallAccess,
}

impl PaneParts {
    fn view<'a>(
        &'a self,
        company: Uuid,
        viewer: Uuid,
        epoch: Uuid,
        banner: Option<pages::RunBanner<'a>>,
    ) -> pages::RunPaneView<'a> {
        pages::RunPaneView {
            company_id: company,
            viewer,
            epoch,
            run: &self.view,
            graph_html: &self.graph_html,
            people: &self.people,
            banner,
            calls: &self.calls,
        }
    }
}

/// Which part of the pane a GET answers: the whole pane, or the body its wake-ups reload.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PanePart {
    Body,
}

#[derive(Debug, Deserialize)]
struct PaneQuery {
    company_id: Uuid,
    part: Option<PanePart>,
    /// The pane's epoch, sent back by a body reload (see `pages::control_key`).
    epoch: Option<Uuid>,
}

/// GET /ui/workflow-runs/{run} — the run's pane, or with `part=body` its body alone (a
/// wake-up). Opening a run also tells the list to move its highlight.
async fn pane(
    ui: Ui,
    Path(run): Path<Uuid>,
    Query(query): Query<PaneQuery>,
) -> AppResult<Response> {
    let company = ui.company(query.company_id).await?.id;
    let parts = ui.pane_parts(company, run).await?;
    Ok(match query.part {
        Some(PanePart::Body) => {
            let epoch = query.epoch.unwrap_or_else(Uuid::new_v4);
            Html(pages::run_body(&parts.view(company, ui.user, epoch, None))).into_response()
        }
        None => selected(
            Html(pages::run_pane(&parts.view(
                company,
                ui.user,
                Uuid::new_v4(),
                None,
            )))
            .into_response(),
        ),
    })
}

/// `response`, telling the list once it has settled that another run is open
/// (`#run-selected` now names it).
pub(super) fn selected(mut response: Response) -> Response {
    response.headers_mut().insert(
        "HX-Trigger-After-Settle",
        axum::http::HeaderValue::from_static("run-selected"),
    );
    response
}

/// The step read already applied a fresh viewer check to its run-selected summary.
#[derive(Debug, Deserialize)]
struct StepQuery {
    company_id: Uuid,
    gmail_after: Option<Uuid>,
    calendar_after: Option<Uuid>,
}

/// GET /ui/workflow-runs/{run}/steps/{execution} — one step's body, when its row opens.
async fn step(
    ui: Ui,
    Path((run, execution)): Path<(Uuid, Uuid)>,
    Query(query): Query<StepQuery>,
) -> AppResult<Html<String>> {
    use crate::adapters::persistence::workflow::meta_financial_http::{STEP, VISIBILITY};
    let company = ui.company(query.company_id).await?.id;
    let fingerprint = serde_json::to_vec(&(execution, query.gmail_after, query.calendar_after))
        .map_err(|_| AppError::BadRequest("Invalid workflow step query".into()))?;
    let scoped = super::super::protect_read(
        &ui.engine,
        ui.run_read_scope(company, run)?,
        "html-run-step",
        &fingerprint,
        &[VISIBILITY[0], VISIBILITY[1], STEP[0], STEP[1]],
    )
    .await?;
    let mut ui = ui;
    ui.engine = scoped.engine.clone();
    let result = step_in_scope(ui, company, run, execution, query).await;
    let closed = scoped.finish().await;
    let result = result?;
    closed?;
    Ok(result)
}

async fn step_in_scope(
    ui: Ui,
    company: Uuid,
    run: Uuid,
    execution: Uuid,
    query: StepQuery,
) -> AppResult<Html<String>> {
    let authorized = ui.visible_run(company, run).await?;
    let company_id = super::company(company);
    let actor = ui.actor()?;
    let step = ui
        .engine
        .run_views()
        .step_view(
            crate::application::workflow::run_views::RunReadScope {
                company: company_id,
                run: RunId::new(run),
                viewer: actor,
            },
            execution,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Workflow step not found".into()))?;
    let can_select = !authorized.payload_restricted
        && !step.payload_restricted
        && gmail::can_select_from(&authorized.detail.summary, actor);
    let selection = match step.gmail.as_ref().filter(|_| can_select) {
        Some(result) if result.authorization().is_some() => Some(
            gmail::choose_target(
                &ui,
                company_id,
                &authorized.detail.summary,
                execution,
                result,
                query.gmail_after,
            )
            .await?,
        ),
        _ => None,
    };
    if query.gmail_after.is_some() {
        return Ok(Html(selection.unwrap_or_default()));
    }
    let calendar = match step.calendar.as_ref().filter(|_| can_select) {
        Some(result) => Some(
            gmail::calendar_choices(
                &ui,
                company_id,
                &authorized.detail.summary,
                execution,
                result,
                query.calendar_after,
            )
            .await?,
        ),
        None => None,
    };
    if query.calendar_after.is_some() {
        return Ok(Html(calendar.unwrap_or_default()));
    }
    let calls = ui
        .call_access(company, &step.channel_calls, None, &step.children)
        .await?;
    let mut body = pages::run_step_body(&pages::StepBodyView {
        company_id: company,
        run,
        step: &step,
        calls: &calls,
    });
    if let Some(selection) = selection {
        body.push_str(&selection);
    }
    if let Some(calendar) = calendar {
        body.push_str(&calendar);
    }
    if step.agent.is_some() || step.payload_restricted {
        body.push_str(&pages::agent_history_loader(pages::HistoryAnchor {
            company,
            run,
            execution,
        }));
    }
    Ok(Html(body))
}

/// A run's pane, or one step's body, as `user` sees it through the production handlers over
/// `persistence`: for persistence tests that build call state the route tests cannot reach.
#[cfg(test)]
pub(crate) async fn page_for_tests(
    persistence: &crate::adapters::persistence::PostgresPersistence,
    user: Uuid,
    company: Uuid,
    run: Uuid,
    execution: Option<Uuid>,
) -> AppResult<String> {
    let workers = crate::infra::workflow::WorkflowEngine::for_tests(persistence.clone());
    let ui = tests::ui_over(persistence, &workers.services(), user);
    match execution {
        None => tests::text(pane(ui, Path(run), tests::pane_query(company, None)).await).await,
        Some(execution) => Ok(step(
            ui,
            Path((run, execution)),
            Query(StepQuery {
                company_id: company,
                gmail_after: None,
                calendar_after: None,
            }),
        )
        .await?
        .0),
    }
}

/// Reruns `run` as `user` through the production rerun handler over `persistence`, and returns
/// the new run's id: for persistence tests whose rerun must start where the run page starts it.
#[cfg(test)]
pub(crate) async fn rerun_for_tests(
    persistence: &crate::adapters::persistence::PostgresPersistence,
    user: Uuid,
    company: Uuid,
    run: Uuid,
    command_key: &str,
) -> AppResult<Uuid> {
    let workers = crate::infra::workflow::WorkflowEngine::for_tests(persistence.clone());
    let ui = tests::ui_over(persistence, &workers.services(), user);
    let body = axum::body::Bytes::from(format!("command_key={command_key}"));
    let answer = controls::rerun(
        ui,
        Path(run),
        Query(CompanyQuery {
            company_id: company,
        }),
        body,
    )
    .await
    .map_err(|error| AppError::Internal(format!("{error:?}")))?;
    let pushed = answer
        .headers()
        .get("HX-Push-Url")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::Internal("the rerun was refused".into()))?;
    pushed
        .rsplit("run_id=")
        .next()
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| AppError::Internal(format!("no run in {pushed}")))
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;

#[cfg(test)]
pub(crate) async fn submit_gmail_selection_for_tests(
    persistence: &crate::adapters::persistence::PostgresPersistence,
    engine: &Engine,
    user: Uuid,
    company: Uuid,
    binding: Uuid,
    command: serde_json::Value,
) -> Response {
    let ui = tests::ui_over(persistence, engine, user);
    let uri = format!("{}?company_id={company}&binding_id={binding}", gmail::ROUTE)
        .parse()
        .unwrap();
    let target = Query::try_from_uri(&uri).unwrap();
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("command", &command.to_string())
        .append_pair("accept", "on")
        .finish();
    gmail::submit(ui, target, body.into()).await.into_response()
}

#[cfg(test)]
pub(crate) fn fixture_browser_routes(
    persistence: Arc<crate::adapters::persistence::PostgresPersistence>,
    engine: Engine,
) -> Router {
    use axum::{body::Bytes, extract::State};
    type FixtureState = (
        Arc<crate::adapters::persistence::PostgresPersistence>,
        Engine,
    );
    Router::new()
        .route(
            "/ui/workflow-runs",
            get(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 query| async move {
                    workspace(tests::ui_over(&persistence, &engine, user.id), query).await
                },
            ),
        )
        .route(
            "/ui/workflow-runs/{run_id}",
            get(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query| async move {
                    pane(tests::ui_over(&persistence, &engine, user.id), path, query).await
                },
            ),
        )
        .route(
            "/ui/workflow-runs/{run_id}/steps/{execution_id}",
            get(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query| async move {
                    step(tests::ui_over(&persistence, &engine, user.id), path, query).await
                },
            ),
        )
        .route(
            "/ui/workflow-runs/{run_id}/steps/{execution_id}/history",
            get(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query| async move {
                    history::history(tests::ui_over(&persistence, &engine, user.id), path, query)
                        .await
                },
            ),
        )
        .route(
            RECONCILE_ROUTE,
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 body: Bytes| async move {
                    controls::reconcile(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        body,
                    )
                    .await
                },
            ),
        )
        .route(
            gmail::ROUTE,
            get(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 query| async move {
                    gmail::page(tests::ui_over(&persistence, &engine, user.id), query).await
                },
            )
            .post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 query,
                 body: Bytes| async move {
                    gmail::submit(tests::ui_over(&persistence, &engine, user.id), query, body).await
                },
            ),
        )
        .route(
            CANCEL_ROUTE,
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 body: Bytes| async move {
                    controls::cancel(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        body,
                    )
                    .await
                },
            ),
        )
        .route(
            RETRY_ROUTE,
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 body: Bytes| async move {
                    controls::retry(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        body,
                    )
                    .await
                },
            ),
        )
        .route(
            RERUN_ROUTE,
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 body: Bytes| async move {
                    controls::rerun(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        body,
                    )
                    .await
                },
            ),
        )
        .route(
            "/ui/workflows/new",
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 query,
                 body: Bytes| async move {
                    super::authoring::create_for_fixture(
                        tests::ui_over(&persistence, &engine, user.id),
                        query,
                        body,
                    )
                    .await
                },
            ),
        )
        .route(
            "/ui/workflows/{workflow_id}/save",
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 body: Bytes| async move {
                    super::authoring::save_for_fixture(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        body,
                    )
                    .await
                },
            ),
        )
        .route(
            "/ui/workflows/{workflow_id}/sample",
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 body: Bytes| async move {
                    super::authoring::sample_for_fixture(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        body,
                    )
                    .await
                },
            ),
        )
        .route(
            "/ui/workflows/{workflow_id}/sheets-picker",
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 form| async move {
                    super::authoring::sheets_picker_for_fixture(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        form,
                    )
                    .await
                },
            ),
        )
        .route(
            "/ui/workflows/{workflow_id}/sheets-apply",
            post(
                |State((persistence, engine)): State<FixtureState>,
                 user: AuthenticatedUser,
                 path,
                 query,
                 form| async move {
                    super::authoring::sheets_apply_for_fixture(
                        tests::ui_over(&persistence, &engine, user.id),
                        path,
                        query,
                        form,
                    )
                    .await
                },
            ),
        )
        .with_state((persistence, engine.clone()))
        .merge(
            Router::new()
                .route(
                    "/ui/workflow-decisions/{decision_id}",
                    get(super::super::decisions::page),
                )
                .route(
                    "/ui/workflow-decisions/{decision_id}/submit",
                    post(super::super::decisions::ui_submit),
                )
                .with_state(engine),
        )
        .layer(axum::middleware::map_response(
            super::super::private_workflow_response,
        ))
}
