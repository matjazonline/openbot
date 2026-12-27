use crate::domain::workflow::{Routes, StepId, TransitionTarget, WorkflowDefinition};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The node every `$end` route points at.
pub const END_NODE: &str = "$end";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    /// The step id, or [`END_NODE`].
    pub id: String,
    /// The step type (`agent.run`, …); empty for the end node.
    pub kind: String,
    pub entry: bool,
    /// Distance from the entry along the longest route path, so every edge points down.
    pub layer: usize,
    /// Position within the layer, in first-reached order.
    pub slot: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphEdgeKind {
    Success,
    Choice,
    /// `final_error`: taken only after retries are exhausted.
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    /// `success`, the choice name, or `error`.
    pub label: String,
    pub kind: GraphEdgeKind,
}

/// The layered drawing of one validated definition: the same steps and routes the compiler
/// froze, never a second parse of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    /// Layers including the end node's.
    pub layers: usize,
    /// The widest layer's node count.
    pub width: usize,
}

impl WorkflowGraph {
    pub fn node(&self, id: &str) -> Option<&GraphNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn routes_by_step(&self) -> BTreeMap<&str, Vec<&GraphEdge>> {
        routes_by_step(&self.edges)
    }
}

fn target_id(target: &TransitionTarget) -> String {
    match target {
        TransitionTarget::Step(step) => step.as_str().to_owned(),
        TransitionTarget::End => END_NODE.to_owned(),
    }
}

fn edges_of(id: &StepId, definition: &WorkflowDefinition) -> Vec<GraphEdge> {
    let step = &definition.steps[id];
    let mut edges = match &step.routes {
        Routes::Success(target) => vec![GraphEdge {
            from: id.as_str().to_owned(),
            to: target_id(target),
            label: "success".to_owned(),
            kind: GraphEdgeKind::Success,
        }],
        Routes::Choices(choices) => choices
            .iter()
            .map(|(choice, target)| GraphEdge {
                from: id.as_str().to_owned(),
                to: target_id(target),
                label: choice.as_str().to_owned(),
                kind: GraphEdgeKind::Choice,
            })
            .collect(),
    };
    if let Some(target) = &step.final_error {
        edges.push(GraphEdge {
            from: id.as_str().to_owned(),
            to: target_id(target),
            label: "error".to_owned(),
            kind: GraphEdgeKind::Error,
        });
    }
    edges
}

/// Lay a validated (acyclic, fully reachable) definition out in layers: a node's layer is its
/// longest route distance from the entry, and the end node sits below every step.
pub fn workflow_graph(definition: &WorkflowDefinition) -> WorkflowGraph {
    let edges = definition
        .steps
        .keys()
        .flat_map(|id| edges_of(id, definition))
        .collect();
    let kinds = definition
        .steps
        .iter()
        .map(|(id, step)| (id.as_str(), step.step_type.as_str()))
        .collect();
    layout_graph(definition.entry.as_str(), &kinds, edges)
}

fn routes_by_step(edges: &[GraphEdge]) -> BTreeMap<&str, Vec<&GraphEdge>> {
    let mut routes: BTreeMap<&str, Vec<&GraphEdge>> = BTreeMap::new();
    for edge in edges {
        routes.entry(edge.from.as_str()).or_default().push(edge);
    }
    routes
}

fn layout_graph(entry: &str, kinds: &BTreeMap<&str, &str>, edges: Vec<GraphEdge>) -> WorkflowGraph {
    let outgoing = routes_by_step(&edges);
    // First-reached order from the entry, breadth first: the order nodes take within a layer.
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([entry]);
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        for edge in outgoing.get(id).into_iter().flatten() {
            queue.push_back(&edge.to);
        }
        order.push(id);
    }
    let layer = route_layers(&order, &outgoing, &edges);
    let bottom = order
        .iter()
        .copied()
        .filter(|id| *id != END_NODE)
        .filter_map(|id| layer.get(id))
        .copied()
        .max()
        .unwrap_or(0);
    let mut slots: BTreeMap<usize, usize> = BTreeMap::new();
    let nodes: Vec<GraphNode> = order
        .into_iter()
        .map(|id| {
            let depth = if id == END_NODE {
                bottom + 1
            } else {
                layer[id]
            };
            let slot = slots.entry(depth).or_default();
            let node = GraphNode {
                id: id.to_owned(),
                kind: kinds.get(id).copied().unwrap_or("").to_owned(),
                entry: id == entry,
                layer: depth,
                slot: *slot,
            };
            *slot += 1;
            node
        })
        .collect();
    WorkflowGraph {
        layers: nodes.iter().map(|node| node.layer + 1).max().unwrap_or(0),
        width: slots.values().copied().max().unwrap_or(0),
        nodes,
        edges,
    }
}

fn incoming_counts(edges: &[GraphEdge]) -> BTreeMap<&str, usize> {
    let mut counts = BTreeMap::new();
    for edge in edges {
        *counts.entry(edge.to.as_str()).or_default() += 1;
    }
    counts
}

fn route_layers<'a>(
    order: &[&'a str],
    outgoing: &BTreeMap<&str, Vec<&'a GraphEdge>>,
    edges: &'a [GraphEdge],
) -> BTreeMap<&'a str, usize> {
    // Longest path by relaxation in topological order (Kahn), which a DAG always has.
    let mut indegree = incoming_counts(edges);
    let mut layer: BTreeMap<&str, usize> = BTreeMap::new();
    let mut ready: VecDeque<&str> = order
        .iter()
        .copied()
        .filter(|id| !indegree.contains_key(id))
        .collect();
    while let Some(id) = ready.pop_front() {
        let depth = *layer.entry(id).or_insert(0);
        for edge in outgoing.get(id).into_iter().flatten() {
            let next = layer.entry(edge.to.as_str()).or_insert(0);
            *next = (*next).max(depth + 1);
            let remaining = indegree.get_mut(edge.to.as_str()).expect("edge target");
            *remaining -= 1;
            if *remaining == 0 {
                ready.push_back(edge.to.as_str());
            }
        }
    }
    layer
}

/// A drawing projection. Stage keys are the original first step IDs, and each expansion
/// lists original nodes in success-route order. The caller retains the original routes.
pub struct WorkflowStages<'a> {
    pub overview: Cow<'a, WorkflowGraph>,
    pub groups: BTreeMap<&'a str, Vec<&'a GraphNode>>,
}

const MIN_STAGE_STEPS: usize = 3;
const KEEP_EXPANDED_STEPS: usize = 6;

pub fn workflow_stages(graph: &WorkflowGraph) -> WorkflowStages<'_> {
    let groups = if graph.nodes.len().saturating_sub(1) > KEEP_EXPANDED_STEPS {
        stage_groups(graph)
    } else {
        BTreeMap::new()
    };
    let overview = if groups.is_empty() {
        Cow::Borrowed(graph)
    } else {
        Cow::Owned(stage_overview(graph, &groups))
    };
    WorkflowStages { overview, groups }
}

fn stage_groups(graph: &WorkflowGraph) -> BTreeMap<&str, Vec<&GraphNode>> {
    let outgoing = graph.routes_by_step();
    let incoming = incoming_counts(&graph.edges);
    let error_targets: BTreeSet<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == GraphEdgeKind::Error)
        .map(|edge| edge.to.as_str())
        .collect();
    let eligible: BTreeMap<_, _> = graph
        .nodes
        .iter()
        .filter(|node| {
            let id = node.id.as_str();
            incoming.get(id).copied().unwrap_or(0) <= 1
                && !error_targets.contains(id)
                && stage_activity(&node.kind)
                && matches!(outgoing.get(id).map(Vec::as_slice),
                    Some([edge]) if edge.kind == GraphEdgeKind::Success)
        })
        .map(|node| (node.id.as_str(), node))
        .collect();
    let mut groups = BTreeMap::new();
    let mut visited = BTreeSet::new();
    // The raw graph is in breadth-first order. With only one entrance to a following
    // step we encounter the beginning of each chain before any of its later members.
    for first in &graph.nodes {
        let id = first.id.as_str();
        if visited.contains(id) || !eligible.contains_key(id) {
            continue;
        }
        let mut members = vec![first];
        let mut next = outgoing[id][0].to.as_str();
        while let Some(&node) = eligible.get(next) {
            members.push(node);
            visited.insert(next);
            next = outgoing[next][0].to.as_str();
        }
        if members.len() >= MIN_STAGE_STEPS {
            groups.insert(id, members);
        }
    }
    groups
}

fn stage_activity(kind: &str) -> bool {
    // Preparations, bounded reads and model-only classification from the step catalogue.
    // Outcome steps and kinds with unknown or context-dependent effects stay visible.
    matches!(
        kind,
        "data.map" | "data.url" | "gmail.reply" | "context.history" | "memory.load" | "ai.classify"
    )
}

fn stage_overview(
    graph: &WorkflowGraph,
    groups: &BTreeMap<&str, Vec<&GraphNode>>,
) -> WorkflowGraph {
    let first_steps: BTreeMap<_, _> = groups
        .iter()
        .flat_map(|(&first, members)| {
            members
                .iter()
                .map(move |member| (member.id.as_str(), first))
        })
        .collect();
    let first_step = |id| first_steps.get(id).copied().unwrap_or(id);
    let edges = graph
        .edges
        .iter()
        .filter_map(|edge| {
            let from = first_step(edge.from.as_str());
            let to = first_step(edge.to.as_str());
            (from != to).then(|| GraphEdge {
                from: from.to_owned(),
                to: to.to_owned(),
                kind: edge.kind,
                label: edge.label.clone(),
            })
        })
        .collect();
    let kinds = graph
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node.kind.as_str()))
        .collect();
    let entry = graph.nodes.iter().find(|node| node.entry).expect("entry");
    layout_graph(&entry.id, &kinds, edges)
}
