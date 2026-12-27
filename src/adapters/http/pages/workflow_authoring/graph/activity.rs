//! Execution annotations for the already authorised, pinned workflow map.
use super::{GraphEdge, GraphEdgeKind, NodeMark, escape_html_attr, escape_html_text};
use crate::adapters::http::pages::run_ended;
use crate::application::workflow::reads::ExecutionSummary;
use crate::application::workflow::run_views::RunView;
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) struct RunActivity<'a> {
    pub(super) marks: BTreeMap<String, NodeMark>,
    executions: BTreeMap<&'a str, Vec<&'a ExecutionSummary>>,
    company: Uuid,
    run: Uuid,
    truncated: bool,
}

impl<'a> RunActivity<'a> {
    pub(super) fn new(view: &'a RunView, company: Uuid) -> Self {
        let mut executions: BTreeMap<&str, Vec<_>> = BTreeMap::new();
        // The read returns newest first. The first activation determines the step badge.
        for execution in &view.detail.executions {
            executions
                .entry(&execution.step)
                .or_default()
                .push(execution);
        }
        Self {
            marks: run_graph_marks(view),
            executions,
            company,
            run: view.detail.summary.run.as_uuid(),
            truncated: view.detail.executions_truncated,
        }
    }

    pub(super) fn route(&self, edge: &GraphEdge, source: &str) -> RouteMark {
        let Some(executions) = self.executions.get(source) else {
            return RouteMark::Possible;
        };
        let latest = executions[0];
        if executions.iter().any(|execution| {
            execution.completed_at.is_some()
                && execution
                    .route
                    .as_deref()
                    .is_some_and(|route| matches_route(route, edge))
        }) {
            return RouteMark::Traversed;
        }
        if self.marks.get(source) == Some(&NodeMark::Decision) && edge.kind == GraphEdgeKind::Choice
        {
            return RouteMark::Pending;
        }
        // A redacted, uncommitted or truncated record cannot establish a bypass.
        if latest.completed_at.is_some() && latest.route.is_some() && !self.truncated {
            return RouteMark::Bypassed;
        }
        RouteMark::Possible
    }

    pub(super) fn activation_links(&self, step: &str) -> String {
        let Some(executions) = self.executions.get(step) else {
            return String::new();
        };
        let rows: String = executions.iter().enumerate().map(|(index, execution)| {
            let id = execution.execution;
            let position = if index == 0 { " · latest" } else { "" };
            let route = execution.route.as_deref()
                .map(|route| format!(" · {}", escape_html_text(route)))
                .unwrap_or_default();
            format!(
                r#"<li><a class="link" data-workflow-activation="{id}" href="/ui/workflow-runs/{run}/steps/{id}?company_id={company}">Activation {ordinal}{position}</a>{route}</li>"#,
                run = self.run,
                company = self.company,
                ordinal = execution.activation,
            )
        }).collect();
        format!(r#"<ul class="space-y-1 py-1 text-xs">{rows}</ul>"#)
    }
}

pub(in crate::adapters::http) fn run_graph_marks(view: &RunView) -> BTreeMap<String, NodeMark> {
    let mut marks = BTreeMap::new();
    for execution in &view.detail.executions {
        marks
            .entry(execution.step.clone())
            .or_insert_with(|| execution_mark(view, execution));
    }
    marks
}

fn execution_mark(view: &RunView, execution: &ExecutionSummary) -> NodeMark {
    let summary = &view.detail.summary;
    if execution.route.as_deref() == Some("final_error")
        || (summary.state == "failed" && view.terminal_execution == Some(execution.execution))
    {
        return NodeMark::Failed;
    }
    if execution.completed_at.is_some() {
        return NodeMark::Done;
    }
    if run_ended(&summary.state) {
        return NodeMark::Stopped;
    }
    if summary.state != "waiting" {
        return NodeMark::Current;
    }
    let wait = view
        .detail
        .waits
        .iter()
        .find(|wait| wait.execution == execution.execution && wait.state == "waiting");
    match wait.map(|wait| wait.reason.as_str()) {
        Some("decision") => NodeMark::Decision,
        Some("reconciliation") => NodeMark::Blocked,
        Some(_) => NodeMark::Waiting,
        None if summary.waiting_reason.as_deref() == Some("reconciliation")
            && view
                .detail
                .executions
                .first()
                .is_some_and(|latest| latest.execution == execution.execution) =>
        {
            NodeMark::Blocked
        }
        None => NodeMark::Current,
    }
}

fn matches_route(route: &str, edge: &GraphEdge) -> bool {
    match edge.kind {
        GraphEdgeKind::Success => route == "success",
        GraphEdgeKind::Error => route == "final_error",
        GraphEdgeKind::Choice => route.strip_prefix("choice:") == Some(edge.label.as_str()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RouteMark {
    Traversed,
    Bypassed,
    Pending,
    Possible,
}

impl RouteMark {
    pub(super) fn attribute(self) -> &'static str {
        match self {
            Self::Traversed => r#" data-workflow-route="traversed""#,
            Self::Bypassed => r#" data-workflow-route="bypassed""#,
            Self::Pending => r#" data-workflow-route="pending""#,
            Self::Possible => r#" data-workflow-route="possible""#,
        }
    }

    pub(super) fn badge(self) -> &'static str {
        match self {
            Self::Traversed => r#" <span class="workflow-route-badge">✓ Taken</span>"#,
            Self::Bypassed => r#" <span class="workflow-route-badge">Bypassed</span>"#,
            Self::Pending => r#" <span class="workflow-route-badge">Pending decision</span>"#,
            Self::Possible => "",
        }
    }
}

pub(super) fn reveal_step(step: &str, status: NodeMark) -> String {
    format!(
        r#"<li><button type="button" class="link text-xs" data-workflow-reveal="{step_attr}">{status} · Reveal <span class="font-mono">{step}</span></button></li>"#,
        status = status.label(),
        step = escape_html_text(step),
        step_attr = escape_html_attr(step),
    )
}
