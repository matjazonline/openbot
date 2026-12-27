//! The read-only workflow map projects a compiled graph into a drawing and an outline.
//! Expanding a stage reveals the original steps and routes from that graph.
use super::*;
use crate::adapters::http::pages::layout::escape_html_attr;
use crate::application::workflow::authoring::{
    END_NODE, GraphEdge, GraphEdgeKind, GraphNode, WorkflowGraph, WorkflowStages, workflow_stages,
};
use crate::application::workflow::compiler::CompiledWorkflow;
use crate::domain::workflow::{Binding, Comparison, ContextReference, StepId};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

mod activity;
#[cfg(test)]
pub(in crate::adapters::http) use activity::run_graph_marks;
use activity::{RunActivity, reveal_step};

/// Past this many nodes the drawing would not be readable; the list still shows every step.
pub const MAX_DRAWN_NODES: usize = 60;

const NODE_WIDTH: usize = 216;
const NODE_HEIGHT: usize = 74;
const ACTION_INSET: usize = 8;
const ACTION_HEIGHT: usize = 32;
const GAP_X: usize = 28;
const GAP_Y: usize = 64;
const MARGIN: usize = 16;
const BRANCH_LINE_HEIGHT: usize = 21;
const MAX_BRANCH_LABELS: usize = 4;
const MAX_DRAWN_BRANCH_LABEL: usize = 28;
const END_RADIUS: usize = 17;
const MAX_DISPLAY_LABEL: usize = 64;
// Compiled step IDs, step types and choice names allow up to 128 ASCII bytes.
const MAX_IDENTIFIER_LABEL: usize = 128;
const MAX_RULE_TEXT_BYTES: usize = 320;
const MAX_RULE_DETAIL_DEPTH: usize = 8;

/// How a run marks a step on its graph (p09 B2); authoring draws every step plain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeMark {
    Done,
    Current,
    Waiting,
    Blocked,
    Decision,
    Failed,
    /// Started but never finished, in a run that has ended.
    Stopped,
}

impl NodeMark {
    fn style(self) -> &'static str {
        match self {
            Self::Done => {
                "fill: var(--color-base-200); stroke: var(--color-success); stroke-width: 2"
            }
            Self::Current => {
                "fill: var(--color-base-200); stroke: var(--color-primary); stroke-width: 3"
            }
            Self::Waiting | Self::Blocked | Self::Decision => {
                "fill: var(--color-base-200); stroke: var(--color-warning); stroke-width: 3"
            }
            Self::Failed => {
                "fill: var(--color-base-200); stroke: var(--color-error); stroke-width: 3"
            }
            Self::Stopped => {
                "fill: var(--color-base-200); stroke: var(--color-warning); stroke-width: 2; stroke-dasharray: 5 3"
            }
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Current => "current",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
            Self::Decision => "decision needed",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }

    fn needs_attention(self) -> bool {
        matches!(self, Self::Blocked | Self::Decision | Self::Failed)
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Done => "✓",
            Self::Current => "▶",
            Self::Waiting => "Ⅱ",
            Self::Blocked => "!",
            Self::Decision => "?",
            Self::Failed => "×",
            Self::Stopped => "■",
        }
    }
}

fn truncated(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(limit - 1).collect::<String>())
    }
}

#[derive(Clone, Copy)]
struct Point {
    x: usize,
    y: usize,
}

fn centre(graph: &WorkflowGraph, node: &GraphNode, y: usize) -> Point {
    let in_layer = graph
        .nodes
        .iter()
        .filter(|peer| peer.layer == node.layer)
        .count()
        .max(1);
    let total = graph.width.max(1) * (NODE_WIDTH + GAP_X);
    let used = in_layer * (NODE_WIDTH + GAP_X);
    let x = MARGIN + (total - used) / 2 + node.slot * (NODE_WIDTH + GAP_X) + NODE_WIDTH / 2;
    Point { x, y }
}

/// The drawing and the list. `marks` highlights steps of a run; empty for authoring.
/// `rules` is supplied only for a viewer authorised to read rule details.
pub fn workflow_graph_view(
    graph: &WorkflowGraph,
    marks: &BTreeMap<String, NodeMark>,
    rules: Option<&CompiledWorkflow>,
) -> String {
    render_graph(
        graph,
        &GraphView {
            marks,
            rules,
            activity: None,
        },
    )
}

pub fn workflow_run_graph(
    graph: &WorkflowGraph,
    run: &crate::application::workflow::run_views::RunView,
    company: uuid::Uuid,
    rules: Option<&CompiledWorkflow>,
) -> String {
    let activity = RunActivity::new(run, company);
    render_graph(
        graph,
        &GraphView {
            marks: &activity.marks,
            rules,
            activity: Some(&activity),
        },
    )
}

struct GraphView<'a> {
    marks: &'a BTreeMap<String, NodeMark>,
    rules: Option<&'a CompiledWorkflow>,
    activity: Option<&'a RunActivity<'a>>,
}

fn render_graph(graph: &WorkflowGraph, view: &GraphView<'_>) -> String {
    let stages = workflow_stages(graph);
    let count = graph.nodes.len().saturating_sub(1);
    let too_large = stages.overview.nodes.len() > MAX_DRAWN_NODES;
    let drawing = if too_large {
        r#"<p class="text-sm opacity-70">This map exceeds the drawing limit. The outline shows every step and route.</p>"#.to_owned()
    } else {
        format!(
            r#"<div class="workflow-map-drawing overflow-x-auto rounded-box border border-base-300 bg-base-100">
                <p class="px-3 pt-2 text-xs opacity-70">Open steps and stages in the list below for details.</p>{}</div>"#,
            graph_svg(&stages, view, count)
        )
    };
    let (mode, controls) = if view.activity.is_some() {
        (
            r#" data-workflow-view="run""#,
            r#"<div class="join" role="group" aria-label="Map view">
            <button type="button" class="btn btn-sm join-item" data-workflow-mode="run" aria-pressed="true">This run</button>
            <button type="button" class="btn btn-sm join-item" data-workflow-mode="workflow" aria-pressed="false">Workflow</button>
        </div>"#,
        )
    } else {
        ("", "")
    };
    format!(
        r#"<div class="workflow-map space-y-3" data-workflow-map{mode}>
            {controls}
            {drawing}
            {list}
        </div>"#,
        list = graph_list(graph, &stages, view),
    )
}

fn graph_svg(stages: &WorkflowStages<'_>, view: &GraphView<'_>, count: usize) -> String {
    let graph = &stages.overview;
    let node_width = 2 * MARGIN + graph.width.max(1) * (NODE_WIDTH + GAP_X) - GAP_X;
    let lanes = DrawingLanes::new(graph, node_width);
    let width = node_width + lanes.bypass.len() * GAP_X;
    let branch_labels = drawing_branch_labels(stages, view);
    let mut layer_labels = vec![0; graph.layers];
    for node in &graph.nodes {
        if let Some(labels) = branch_labels.get(node.id.as_str()) {
            layer_labels[node.layer] = layer_labels[node.layer].max(labels.len());
        }
    }
    let mut y = MARGIN + NODE_HEIGHT / 2;
    let layer_centres: Vec<_> = layer_labels
        .into_iter()
        .map(|labels| {
            let centre = y;
            y += NODE_HEIGHT + GAP_Y + labels * BRANCH_LINE_HEIGHT;
            centre
        })
        .collect();
    let height = y + MARGIN - NODE_HEIGHT / 2 - GAP_Y;
    let position: BTreeMap<&str, Point> = graph
        .nodes
        .iter()
        .map(|node| {
            (
                node.id.as_str(),
                centre(graph, node, layer_centres[node.layer]),
            )
        })
        .collect();
    let edges = svg_edges(stages, &position, &lanes, view);
    let labels: String = branch_labels
        .iter()
        .map(|(source, labels)| svg_branch_labels(position[source], labels))
        .collect();
    let nodes: String = graph
        .nodes
        .iter()
        .map(|node| {
            let members = stages.groups.get(node.id.as_str()).map(Vec::as_slice);
            let mark = match members {
                Some(steps) => stage_mark(steps, view.marks),
                None => view.marks.get(&node.id).copied(),
            };
            svg_node(node, position[node.id.as_str()], members, mark)
        })
        .collect();
    format!(
        r#"<svg role="img" aria-label="Workflow graph: {count} steps; the list below has the same steps and routes" width="{width}" height="{height}" viewBox="0 0 {width} {height}">
            <defs><marker id="workflow-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0 L10 5 L0 10 z" style="fill: var(--color-base-content); opacity: 0.6"/></marker></defs>
            {edges}{labels}{nodes}
        </svg>"#,
    )
}

struct BranchLabel {
    text: String,
    route: &'static str,
}

fn drawing_branch_labels<'a>(
    stages: &'a WorkflowStages<'_>,
    view: &GraphView<'_>,
) -> BTreeMap<&'a str, Vec<BranchLabel>> {
    stages
        .overview
        .routes_by_step()
        .into_iter()
        .filter_map(|(id, routes)| {
            let branches: Vec<_> = routes
                .iter()
                .filter(|edge| edge.kind != GraphEdgeKind::Success)
                .map(|edge| {
                    let label = if edge.kind == GraphEdgeKind::Error {
                        "On error"
                    } else {
                        &edge.label
                    };
                    BranchLabel {
                        text: format!("{label} → {}", edge.to),
                        route: route_attribute(edge, stages, view),
                    }
                })
                .collect();
            if branches.is_empty() {
                return None;
            }
            let fits = branches.len() <= MAX_BRANCH_LABELS
                && branches
                    .iter()
                    .all(|label| label.text.chars().count() <= MAX_DRAWN_BRANCH_LABEL);
            Some((
                id,
                if fits {
                    branches
                } else {
                    vec![BranchLabel {
                        text: "Branches in outline".to_owned(),
                        route: "",
                    }]
                },
            ))
        })
        .collect()
}

fn svg_branch_labels(Point { x, y }: Point, labels: &[BranchLabel]) -> String {
    labels.iter().enumerate().map(|(index, label)| {
        let top = y + NODE_HEIGHT / 2 + 5 + index * BRANCH_LINE_HEIGHT;
        format!(
            r#"<g data-workflow-branch-label{route}><rect x="{left}" y="{top}" width="{NODE_WIDTH}" height="19" rx="4" style="fill: var(--color-base-100); stroke: var(--color-base-content); stroke-opacity: 0.22"/><text x="{x}" y="{line}" text-anchor="middle" font-family="monospace" font-size="12" style="fill: var(--color-base-content)">{label}</text></g>"#,
            left = x - NODE_WIDTH / 2,
            line = top + 14,
            label = escape_html_text(&label.text),
            route = label.route,
        )
    }).collect()
}

struct DrawingLanes<'a> {
    layers: BTreeMap<&'a str, usize>,
    bypass: BTreeMap<&'a str, usize>,
}

impl<'a> DrawingLanes<'a> {
    fn new(graph: &'a WorkflowGraph, node_width: usize) -> Self {
        let layers = graph
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node.layer))
            .collect();
        let mut lanes = Self {
            layers,
            bypass: BTreeMap::new(),
        };
        // A route that skips a layer must pass outside its cards. Paths to the same
        // destination can converge there, while different destinations keep distinct lanes.
        let destinations: BTreeSet<_> = graph
            .edges
            .iter()
            .filter(|edge| lanes.spans_layer(edge))
            .map(|edge| edge.to.as_str())
            .collect();
        lanes.bypass = destinations
            .into_iter()
            .enumerate()
            .map(|(index, id)| (id, node_width + index * GAP_X))
            .collect();
        lanes
    }

    fn spans_layer(&self, edge: &GraphEdge) -> bool {
        self.layers[edge.to.as_str()] > self.layers[edge.from.as_str()] + 1
    }
}

fn route_attribute(
    edge: &GraphEdge,
    stages: &WorkflowStages<'_>,
    view: &GraphView<'_>,
) -> &'static str {
    let source = stages
        .groups
        .get(edge.from.as_str())
        .and_then(|steps| steps.last())
        .map_or(edge.from.as_str(), |step| step.id.as_str());
    view.activity
        .map_or("", |run| run.route(edge, source).attribute())
}

fn svg_edges(
    stages: &WorkflowStages<'_>,
    position: &BTreeMap<&str, Point>,
    lanes: &DrawingLanes<'_>,
    view: &GraphView<'_>,
) -> String {
    stages.overview.edges.iter().map(|edge| {
            let start = position[edge.from.as_str()];
            let end = position[edge.to.as_str()];
            let x1 = start.x;
            let x2 = end.x;
            let y1 = start.y + NODE_HEIGHT / 2;
            let y2 = end.y - if edge.to == END_NODE { END_RADIUS } else { NODE_HEIGHT / 2 };
            let (path, bypass) = if lanes.spans_layer(edge) {
                let lane = lanes.bypass[edge.to.as_str()];
                let exit = y1 + GAP_Y / 4;
                let enter = y2 - GAP_Y / 4;
                let top = exit + GAP_Y / 4;
                let bottom = enter - GAP_Y / 4;
                (
                    format!("M{x1} {y1} C{x1} {exit}, {lane} {exit}, {lane} {top} L{lane} {bottom} C{lane} {enter}, {x2} {enter}, {x2} {y2}"),
                    " data-workflow-bypass",
                )
            } else {
                let middle = (y1 + y2) / 2;
                (format!("M{x1} {y1} C{x1} {middle}, {x2} {middle}, {x2} {y2}"), "")
            };
            let dash = if edge.kind == GraphEdgeKind::Error {
                r#" stroke-dasharray="5 4""#
            } else {
                ""
            };
            format!(
                r#"<path d="{path}" fill="none" style="stroke: var(--color-base-content); opacity: 0.45" stroke-width="1.5"{dash}{bypass}{route} marker-end="url(#workflow-arrow)"/>"#,
                route = route_attribute(edge, stages, view),
            )
        }).collect()
}

fn svg_node(
    node: &GraphNode,
    Point { x, y }: Point,
    members: Option<&[&GraphNode]>,
    mark: Option<NodeMark>,
) -> String {
    if node.id == END_NODE {
        return format!(
            r#"<circle cx="{x}" cy="{y}" r="{END_RADIUS}" style="fill: var(--color-base-300); stroke: var(--color-base-content)" stroke-width="1"/><text x="{x}" y="{ty}" text-anchor="middle" font-size="11" style="fill: var(--color-base-content)">{END_NODE}</text>"#,
            ty = y + 4,
        );
    }
    let style = mark
        .map(NodeMark::style)
        .unwrap_or("fill: var(--color-base-200); stroke: var(--color-base-content); stroke-opacity: 0.35; stroke-width: 1");
    let entry = if node.entry {
        r#"<span aria-hidden="true">▶&nbsp;</span>"#
    } else {
        ""
    };
    let label;
    let detail;
    let title;
    if let Some(steps) = members {
        label = stage_label(steps);
        detail = format!("{} steps", steps.len());
        title = format!("{label} ({detail})");
    } else {
        let presentation = StepPresentation::for_kind(&node.kind);
        label = presentation.label(&node.id).into_owned();
        detail = presentation.cue(&node.kind).into_owned();
        title = format!("{} ({})", node.id, node.kind);
    }
    let status = mark.map(|mark| format!(
        r#"<text x="{}" y="{}" text-anchor="end" font-size="12" font-weight="700" fill="currentColor"><title>{}</title>{}</text>"#,
        x + NODE_WIDTH / 2 - 7,
        y + 29,
        mark.label(),
        mark.glyph(),
    )).unwrap_or_default();
    format!(
        r#"<g><title>{title}</title><rect x="{rx}" y="{ry}" width="{NODE_WIDTH}" height="{NODE_HEIGHT}" rx="8" style="{style}"/>
            <foreignObject x="{ax}" y="{ay}" width="{aw}" height="{ACTION_HEIGHT}"><div xmlns="http://www.w3.org/1999/xhtml" class="workflow-map-action-box"><div class="workflow-map-action">{entry}{label}</div></div></foreignObject>
            <text x="{x}" y="{t2}" text-anchor="middle" font-family="monospace" font-size="11" style="fill: var(--color-base-content); opacity: 0.85">{detail}</text>
            <text x="{x}" y="{t3}" text-anchor="middle" font-family="monospace" font-size="10" style="fill: var(--color-base-content); opacity: 0.8">{step_id}</text>{status}</g>"#,
        rx = x - NODE_WIDTH / 2,
        ry = y - NODE_HEIGHT / 2,
        ax = x - NODE_WIDTH / 2 + ACTION_INSET,
        ay = y - NODE_HEIGHT / 2 + 5,
        aw = NODE_WIDTH - 2 * ACTION_INSET,
        t2 = y + 13,
        t3 = y + 28,
        label = escape_html_text(&label),
        detail = escape_html_text(&truncated(&detail, 27)),
        title = escape_html_text(&title),
        step_id = escape_html_text(&truncated(&node.id, 30)),
    )
}

fn stage_label(steps: &[&GraphNode]) -> String {
    fn action(node: &GraphNode) -> Cow<'static, str> {
        if node.kind == "data.map" {
            return Cow::Borrowed("Map data");
        }
        StepPresentation::for_kind(&node.kind).label(&node.id)
    }
    let first = steps[0];
    if steps.iter().all(|node| node.kind == first.kind) {
        action(first).into_owned()
    } else {
        let last = steps[steps.len() - 1];
        format!("{} to {}", action(first), action(last))
    }
}

fn stage_mark(steps: &[&GraphNode], marks: &BTreeMap<String, NodeMark>) -> Option<NodeMark> {
    let step_marks = || steps.iter().filter_map(|step| marks.get(&step.id).copied());
    [
        NodeMark::Failed,
        NodeMark::Blocked,
        NodeMark::Decision,
        NodeMark::Waiting,
        NodeMark::Current,
        NodeMark::Stopped,
    ]
    .into_iter()
    .find(|mark| step_marks().any(|step| step == *mark))
    .or_else(|| {
        steps
            .iter()
            .all(|step| marks.get(&step.id) == Some(&NodeMark::Done))
            .then_some(NodeMark::Done)
    })
}

fn graph_list(graph: &WorkflowGraph, stages: &WorkflowStages<'_>, view: &GraphView<'_>) -> String {
    let outgoing = graph.routes_by_step();
    let items: String = stages
        .overview
        .nodes
        .iter()
        .filter(|node| node.id != END_NODE)
        .map(|node| match stages.groups.get(node.id.as_str()) {
            Some(steps) => stage_list(steps, &outgoing, view),
            None => graph_step(node, outgoing.get(node.id.as_str()), view),
        })
        .collect();
    format!(
        r#"<details open class="text-sm" data-workflow-disclosure{run_outline}><summary>Steps and routes as a list</summary><ol class="mt-2 divide-y divide-base-300">{items}</ol></details>"#,
        run_outline = if view.activity.is_some() {
            r#" data-run-disclosure="outline""#
        } else {
            ""
        },
    )
}

fn stage_list(
    steps: &[&GraphNode],
    outgoing: &BTreeMap<&str, Vec<&GraphEdge>>,
    view: &GraphView<'_>,
) -> String {
    let first = steps[0];
    let last = steps[steps.len() - 1];
    let exit = outgoing[last.id.as_str()][0];
    let items: String = steps
        .iter()
        .map(|step| graph_step(step, outgoing.get(step.id.as_str()), view))
        .collect();
    let alerts = stage_alerts(steps, view);
    let exit_mark = view.activity.map(|run| run.route(exit, &last.id));
    format!(
        r#"<li class="py-1"><details data-workflow-stage="{id}" data-workflow-disclosure><summary><span class="font-semibold">{label}</span> <span class="text-xs opacity-85">({count} steps)</span> <span class="workflow-stage-start text-xs opacity-85">Starts at <span class="font-mono">{start}</span></span>{entry}{mark}</summary><ol class="ml-4 divide-y divide-base-300">{items}</ol></details>{alerts}<p class="text-xs opacity-70"{route_attr}>success → {target}{route_badge}</p></li>"#,
        id = escape_html_attr(&first.id),
        start = escape_html_text(&first.id),
        label = escape_html_text(&stage_label(steps)),
        count = steps.len(),
        entry = entry_badge(first),
        mark = mark_badge(stage_mark(steps, view.marks)),
        target = route_target(exit),
        route_attr = exit_mark.map_or("", |route| route.attribute()),
        route_badge = exit_mark.map_or("", |route| route.badge()),
    )
}

fn stage_alerts(steps: &[&GraphNode], view: &GraphView<'_>) -> String {
    if view.activity.is_none() {
        return String::new();
    }
    let alerts: String = steps
        .iter()
        .filter_map(|step| {
            let mark = view.marks.get(&step.id).copied()?;
            mark.needs_attention().then(|| reveal_step(&step.id, mark))
        })
        .collect();
    if alerts.is_empty() {
        alerts
    } else {
        format!(r#"<ul class="pl-4">{alerts}</ul>"#)
    }
}

fn graph_step(
    node: &GraphNode,
    outgoing: Option<&Vec<&GraphEdge>>,
    view: &GraphView<'_>,
) -> String {
    let routes: String = outgoing
        .into_iter()
        .flatten()
        .map(|edge| {
            let route = view.activity.map(|run| run.route(edge, &edge.from));
            format!(
                r#"<li{route_attr}><span class="font-mono">{label}</span> → <span class="font-mono">{target}</span>{route_badge}</li>"#,
                route_attr = route.map_or("", |route| route.attribute()),
                route_badge = route.map_or("", |route| route.badge()),
                label = escape_html_text(&truncated(route_label(edge), MAX_IDENTIFIER_LABEL)),
                target = route_target(edge),
            )
        })
        .collect();
    let presentation = StepPresentation::for_kind(&node.kind);
    format!(
        r#"<li class="py-1"><details data-workflow-step="{step}" data-workflow-disclosure>
            <summary><span class="font-semibold">{label}</span> <span class="text-xs opacity-85">{actor}</span>{entry}{mark} <span class="font-mono text-xs opacity-85">{id}</span></summary>
            <div class="ml-4 space-y-1">
                {activations}
                {rule}
                <details data-workflow-disclosure data-run-disclosure="technical:{step}"><summary>Technical details</summary>
                    <p class="pt-1 text-xs"><code>{id}</code> · <code>{kind}</code></p>
                </details>
            </div></details>
            <ul class="ml-4 list-disc text-xs">{routes}</ul></li>"#,
        step = escape_html_attr(&node.id),
        label = escape_html_text(&truncated(&presentation.label(&node.id), MAX_DISPLAY_LABEL)),
        actor = presentation.actor.label(),
        id = escape_html_text(&truncated(&node.id, MAX_IDENTIFIER_LABEL)),
        kind = escape_html_text(&truncated(&node.kind, MAX_IDENTIFIER_LABEL)),
        entry = entry_badge(node),
        mark = mark_badge(view.marks.get(&node.id).copied()),
        activations = view
            .activity
            .map_or_else(String::new, |run| run.activation_links(&node.id)),
        rule = view
            .rules
            .map_or_else(String::new, |compiled| rule_details(node, compiled)),
    )
}

fn route_target(edge: &GraphEdge) -> String {
    escape_html_text(&truncated(&edge.to, MAX_IDENTIFIER_LABEL))
}

fn route_label(edge: &GraphEdge) -> &str {
    if edge.kind == GraphEdgeKind::Error {
        "Final error after retries"
    } else {
        &edge.label
    }
}

fn entry_badge(node: &GraphNode) -> &'static str {
    if node.entry {
        r#" <span class="badge badge-sm badge-ghost"><span aria-hidden="true">▶</span>entry</span>"#
    } else {
        ""
    }
}

fn mark_badge(mark: Option<NodeMark>) -> String {
    mark.map(|mark| {
        format!(
            r#" <span class="badge badge-sm badge-outline"><span aria-hidden="true">{}</span>{}</span>"#,
            mark.glyph(),
            mark.label()
        )
    })
    .unwrap_or_default()
}

#[derive(Clone, Copy)]
enum StepActor {
    Person,
    Ai,
    System,
    Integration,
}

impl StepActor {
    fn label(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Ai => "AI",
            Self::System => "System",
            Self::Integration => "Integration",
        }
    }
}

struct StepPresentation {
    actor: StepActor,
    action: Option<&'static str>,
}

impl StepPresentation {
    fn for_kind(kind: &str) -> Self {
        use StepActor::{Ai, Integration, Person, System};
        let (actor, action) = match kind {
            "context.history" => (System, Some("Read thread history")),
            "memory.load" => (System, Some("Recall memory")),
            "memory.save" => (System, Some("Save to memory")),
            "learning.gather" => (System, Some("Gather learning context")),
            "learning.apply" => (System, Some("Apply learnings")),
            "ai.classify" => (Ai, Some("Classify")),
            "jev.evaluate" => (Ai, Some("Evaluate")),
            "agent.run" => (Ai, Some("Run an agent")),
            "local_agent.run" => (Ai, Some("Run a local agent")),
            "decision.rule" => (System, Some("Check conditions")),
            "decision.human" => (Person, Some("Ask for review")),
            "decision.agent" => (Ai, Some("Ask an agent to decide")),
            "data.url" => (System, Some("Build a URL")),
            "gmail.reply" => (System, Some("Prepare Gmail reply")),
            "http.request" => (Integration, Some("Make an HTTP request")),
            "tool.call" | "mcp.call" => (Integration, Some("Call a tool")),
            "message.send" => (System, Some("Send a message")),
            "message.reply" => (System, Some("Reply to a message")),
            "message.ask" => (Person, Some("Ask for a reply")),
            "integration.request_connect" => (Person, Some("Ask to connect a service")),
            "integration.request_secret" => (Person, Some("Ask to provide a secret")),
            "watch.skip_item" => (System, Some("Skip the item")),
            "workflow.call" => (System, Some("Run a child workflow")),
            "flow.repeat" => (System, Some("Repeat a child workflow")),
            "wait.event" => (System, Some("Wait for an event")),
            "wait.timer" => (System, Some("Wait for a timer")),
            _ => (System, response_step_label(kind)),
        };
        Self { actor, action }
    }

    fn label(&self, id: &str) -> Cow<'static, str> {
        self.action
            .map_or_else(|| Cow::Owned(readable_name(id)), Cow::Borrowed)
    }

    fn cue(&self, kind: &str) -> Cow<'static, str> {
        if self.action.is_some() {
            Cow::Borrowed(self.actor.label())
        } else {
            Cow::Owned(format!("{} · {}", self.actor.label(), kind))
        }
    }
}

fn readable_name(name: &str) -> String {
    let words = name
        .split(['_', '-'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = words.chars();
    let Some(initial) = chars.next() else {
        return name.to_owned();
    };
    initial.to_uppercase().chain(chars).collect()
}

fn rule_details(node: &GraphNode, compiled: &CompiledWorkflow) -> String {
    let Some(rule) = StepId::parse(&node.id)
        .ok()
        .and_then(|id| compiled.rule(&id))
    else {
        return String::new();
    };
    let mut cases = String::new();
    for case in &rule.cases {
        let choice = escape_html_text(&truncated(case.choice.as_str(), MAX_IDENTIFIER_LABEL));
        match condition_text(&case.when, compiled, 0) {
            Some(condition) => cases.push_str(&format!(
                "<li>If {} → {choice}</li>",
                escape_html_text(&condition)
            )),
            None => cases.push_str(&format!("<li>{choice}</li>")),
        }
    }
    format!(
        r#"<section hx-history="false" class="space-y-1 text-sm"><h5 class="font-semibold">Rule for {name}</h5>
            <ol class="ml-4" style="list-style-type: decimal">{cases}</ol><p>Otherwise → {default}</p></section>"#,
        name = escape_html_text(&truncated(&readable_name(&node.id), MAX_DISPLAY_LABEL)),
        default = escape_html_text(&truncated(rule.default.as_str(), MAX_IDENTIFIER_LABEL)),
    )
}

fn condition_text(binding: &Binding, compiled: &CompiledWorkflow, depth: usize) -> Option<String> {
    if depth >= MAX_RULE_DETAIL_DEPTH {
        return None;
    }
    let text = match binding {
        Binding::Literal(serde_json::Value::Bool(value)) => value.to_string(),
        Binding::Compare { op, left, right } => {
            let left = comparison_value(left, compiled)?;
            let right = comparison_value(right, compiled)?;
            let comparison = match op {
                Comparison::Eq => "equals",
                Comparison::Ne => "does not equal",
                Comparison::Lt => "is less than",
                Comparison::Le => "is at most",
                Comparison::Gt => "is greater than",
                Comparison::Ge => "is at least",
            };
            format!("{left} {comparison} {right}")
        }
        Binding::Exists(reference) => format!("{} exists", reference_text(reference, compiled)?),
        Binding::Not(inner) => format!("not ({})", condition_text(inner, compiled, depth + 1)?),
        Binding::And(terms) => condition_group(terms, " and ", compiled, depth + 1)?,
        Binding::Or(terms) => condition_group(terms, " or ", compiled, depth + 1)?,
        _ => return None,
    };
    (text.len() <= MAX_RULE_TEXT_BYTES).then_some(text)
}

fn condition_group(
    terms: &[Binding],
    joiner: &str,
    compiled: &CompiledWorkflow,
    depth: usize,
) -> Option<String> {
    let (first, rest) = terms.split_first()?;
    let mut group = format!("({}", condition_text(first, compiled, depth)?);
    for term in rest {
        let text = condition_text(term, compiled, depth)?;
        if group.len() + joiner.len() + text.len() >= MAX_RULE_TEXT_BYTES {
            return None;
        }
        group.push_str(joiner);
        group.push_str(&text);
    }
    group.push(')');
    Some(group)
}

fn comparison_value(binding: &Binding, compiled: &CompiledWorkflow) -> Option<String> {
    match binding {
        Binding::Reference(reference) => reference_text(reference, compiled),
        Binding::Literal(serde_json::Value::Number(number)) => Some(number.to_string()),
        Binding::Literal(serde_json::Value::Bool(value)) => Some(value.to_string()),
        _ => None,
    }
}

fn reference_text(reference: &ContextReference, compiled: &CompiledWorkflow) -> Option<String> {
    let tail = reference.tail();
    if tail.iter().any(|segment| {
        segment.is_empty()
            || segment.len() > MAX_DISPLAY_LABEL
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }) {
        return None;
    }
    let root = match reference.root_name() {
        "input" => "Input".to_owned(),
        "params" => "Binding parameters".to_owned(),
        "steps" => format!("{} output", reference.step_id()?.as_str()),
        "run.id" => "Run ID".to_owned(),
        "run.parent_id" => "Parent run ID".to_owned(),
        "run.deadline" => "Run deadline".to_owned(),
        _ => return None,
    };
    let jev_output = reference.step_id().is_some_and(|id| {
        compiled
            .graph()
            .definition()
            .steps
            .get(id)
            .is_some_and(|step| step.step_type.as_str() == "jev.evaluate")
    });
    if jev_output
        && let [answers, question, unit] = tail
        && answers == "answers"
    {
        let unit = match unit.as_str() {
            "noul" => Some("probability"),
            "confidence" => Some("confidence"),
            "score" => Some("score"),
            _ => None,
        };
        if let Some(unit) = unit {
            return Some(format!("{root} · {question} {unit}"));
        }
    }
    let text = std::iter::once(root)
        .chain(tail.iter().cloned())
        .collect::<Vec<_>>()
        .join(" · ");
    (text.len() <= MAX_RULE_TEXT_BYTES).then_some(text)
}

/// The editor's name for a terminal channel-response step, shared by the graph and the step
/// catalogue.
pub(super) fn response_step_label(kind: &str) -> Option<&'static str> {
    match kind {
        "channel.no_reply" => Some("Finish without reply"),
        "channel.deny" => Some("Deny request"),
        "channel.hand_off" => Some("Hand off to another run"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
