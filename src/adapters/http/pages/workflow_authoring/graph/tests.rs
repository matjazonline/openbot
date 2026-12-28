use super::*;
use crate::adapters::workflow_source::decode;
use crate::application::workflow::authoring::workflow_graph;
use crate::application::workflow::publication::{DependencySnapshots, PublishedBundle, freeze};
use crate::application::workflow::registry;
use crate::domain::workflow::{CompanyId, VersionId};
use serde_json::{Value, json};
use uuid::Uuid;

fn bundle(source: &Value) -> PublishedBundle {
    freeze(
        decode(&source.to_string()).unwrap(),
        CompanyId::new(Uuid::new_v4()),
        VersionId::new(Uuid::new_v4()),
        DependencySnapshots::default(),
        vec![],
    )
    .unwrap()
}

#[test]
fn triage_shows_responsibility_and_inclusive_checks_with_the_original_units() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../../../samples/jev-triage.json")).unwrap();
    let bundle = bundle(&fixture["source"]);
    let compiled = bundle.compiled();
    let graph = workflow_graph(compiled.graph().definition());
    let html = workflow_graph_view(&graph, &BTreeMap::new(), Some(compiled));
    let (map, outline) = html.split_once("</svg>").unwrap();
    assert!(!html.contains("data-workflow-stage"));
    let (_, details) = outline.split_once("Rule for Route").unwrap();
    assert!(outline.contains(r#"<section hx-history="false" class="space-y-1 text-sm">"#));
    assert!(map.contains(">Check conditions</div>"));
    assert!(map.contains(">Ask for review</div>") && map.contains(">Person</text>"));
    assert!(map.contains(">▶&nbsp;</span>Evaluate</div>") && map.contains(">AI</text>"));
    assert!(map.contains(">Automatic</div>") && map.contains(">System · data.map</text>"));
    assert!(outline.contains("<code>automatic</code> · <code>data.map</code>"));
    assert!(map.contains(">automatic → automatic</text>"));
    assert!(!map.contains("is at least") && !map.contains("is at most"));
    assert!(details.contains("If (evaluate output · department confidence is at least 0.8 and evaluate output · urgent probability is at most 0.75 and evaluate output · severity score is at most 1.5) → automatic"), "{details}");
    assert!(details.contains("Otherwise → uncertain"));
    assert!(!html.contains("Does this need immediate attention?"));
    assert!(!html.contains("00000000-0000-0000-0000-000000000006"));

    let restricted = workflow_graph_view(&graph, &BTreeMap::new(), None);
    assert!(restricted.contains(">Ask for review</div>"));
    assert!(!restricted.contains("Rule for Route") && !restricted.contains("is at least"));
}

fn example_source(kind: &str) -> Value {
    serde_json::from_str(&registry::example(kind).unwrap().source).unwrap()
}

fn assert_outline_keeps_steps_and_routes(html: &str, graph: &WorkflowGraph) {
    let (_, outline) = html.split_once("Steps and routes as a list").unwrap();
    for node in graph.nodes.iter().filter(|node| node.id != END_NODE) {
        let id = format!("<code>{}</code>", node.id);
        assert_eq!(outline.matches(&id).count(), 1, "{id}");
        let (_, row) = outline.split_once(&id).unwrap();
        let (row, _) = row.split_once("</ul></li>").unwrap();
        let edges: Vec<_> = graph
            .edges
            .iter()
            .filter(|edge| edge.from == node.id)
            .collect();
        assert_eq!(row.matches("<li>").count(), edges.len(), "{id}");
        for edge in edges {
            let label = if edge.kind == GraphEdgeKind::Error {
                "Final error after retries"
            } else {
                &edge.label
            };
            let target = &edge.to;
            assert!(
                row.contains(&format!(
                    r#"<li><span class="font-mono">{label}</span> → <span class="font-mono">{target}</span></li>"#
                )),
                "missing {edge:?} in {row}"
            );
        }
    }
}

#[test]
fn long_stage_discloses_fifty_original_steps_and_keeps_marks_by_id() {
    let mut source = example_source("data.map");
    let template = source["steps"]["start"].clone();
    source["entry"] = json!("step-1");
    source["steps"] = json!({});
    for index in 1..=50 {
        let id = format!("step-{index}");
        let target = if index == 50 {
            "$end".to_owned()
        } else {
            format!("step-{}", index + 1)
        };
        source["steps"][&id] = template.clone();
        source["steps"][&id]["routes"]["success"] = json!(target);
    }
    let bundle = bundle(&source);
    let graph = workflow_graph(bundle.compiled().graph().definition());
    let stage_marker = r#"<details data-workflow-stage="step-1" data-workflow-disclosure>"#;
    let preview = workflow_graph_view(&graph, &BTreeMap::new(), None);
    let run = workflow_graph_view(
        &graph,
        &BTreeMap::from([("step-21".to_owned(), NodeMark::Current)]),
        None,
    );
    for rendered in [&preview, &run] {
        let (drawing, _) = rendered.split_once("</svg>").unwrap();
        assert_eq!(drawing.matches("<g><title>").count(), 1);
        assert!(drawing.contains("Map data (50 steps)"));
        let (_, expansion) = rendered.split_once(stage_marker).unwrap();
        let (expansion, boundary) = expansion.split_once("</ol></details>").unwrap();
        assert!(expansion.contains("(50 steps)"));
        assert!(boundary.starts_with(r#"<p class="text-xs opacity-70">success → $end</p>"#));
        let mut rows = expansion;
        for index in 1..=50 {
            let (_, remainder) = rows
                .split_once(&format!("<code>step-{index}</code>"))
                .unwrap();
            rows = remainder;
        }
        assert_outline_keeps_steps_and_routes(rendered, &graph);
        assert!(!rendered.contains("hx-get") && !rendered.contains("hx-post"));
    }
    let (_, stage) = run.split_once(stage_marker).unwrap();
    let (summary, rows) = stage.split_once("</summary>").unwrap();
    assert!(summary.contains(">current</span>"));
    let (before_21, _) = rows.split_once("<code>step-21</code>").unwrap();
    let (_, marked_step) = before_21.rsplit_once(r#"<li class="py-1">"#).unwrap();
    assert!(marked_step.contains(">current</span>"));
    assert_eq!(rows.matches(">current</span>").count(), 1);
}

fn staged_fork_source(branches: usize, waits: usize) -> Value {
    let mut source = example_source("decision.rule");
    source["input_schema"] = json!({
        "type": "object", "properties": {"branch": {"type": "integer"}}, "required": ["branch"]
    });
    source["steps"]["start"]["routes"] = json!({"choices": {}});
    source["steps"]["start"]["rule"] = json!({"cases": [], "default": "choose-0"});
    source["steps"]["review"] = example_source("decision.human")["steps"]["start"].clone();
    let kinds = ["data.url", "data.map", "gmail.reply"];
    let mut templates: Vec<_> = kinds
        .into_iter()
        .map(|kind| example_source(kind)["steps"]["start"].clone())
        .collect();
    templates.extend(std::iter::repeat_n(
        example_source("wait.timer")["steps"]["start"].clone(),
        waits,
    ));
    for branch in 0..branches {
        let choice = format!("choose-{branch}");
        source["steps"]["start"]["routes"]["choices"][&choice] = json!(format!("path-{branch}-0"));
        source["steps"]["start"]["rule"]["cases"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "when": {"eq": [{"ref": "/input/branch"}, {"literal": branch}]},
                "choice": choice
            }));
        for (index, template) in templates.iter().enumerate() {
            let id = format!("path-{branch}-{index}");
            let target = if index + 1 == templates.len() {
                "review".to_owned()
            } else {
                format!("path-{branch}-{}", index + 1)
            };
            source["steps"][&id] = template.clone();
            source["steps"][&id]["routes"]["success"] = json!(target);
        }
    }
    source
}

#[test]
fn wide_and_oversized_forks_keep_labelled_routes_and_the_shared_review_visible() {
    struct Fork {
        branches: usize,
        waits: usize,
        draws: bool,
    }
    for Fork {
        branches,
        waits,
        draws,
    } in [
        Fork {
            branches: 12,
            waits: 0,
            draws: true,
        },
        Fork {
            branches: 8,
            waits: 8,
            draws: false,
        },
    ] {
        let bundle = bundle(&staged_fork_source(branches, waits));
        let graph = workflow_graph(bundle.compiled().graph().definition());
        let html = workflow_graph_view(&graph, &BTreeMap::new(), None);
        assert_eq!(html.contains(r#"<svg role="img""#), draws);
        assert_eq!(html.contains("This map exceeds the drawing limit"), !draws);
        let (_, outline) = html
            .split_once(r#"<details open class="text-sm" data-workflow-disclosure>"#)
            .unwrap();
        assert_eq!(outline.matches("data-workflow-stage=").count(), branches);
        assert!(outline.contains("Build a URL to Prepare Gmail reply"));
        for branch in 0..branches {
            let stage = format!(
                r#"<details data-workflow-stage="path-{branch}-0" data-workflow-disclosure>"#
            );
            let (_, expansion) = outline.split_once(&stage).unwrap();
            let (expansion, boundary) = expansion.split_once("</ol></details>").unwrap();
            let (summary, mut rows) = expansion.split_once("</summary>").unwrap();
            assert!(summary.contains(&format!(
                r#"Starts at <span class="font-mono">path-{branch}-0</span>"#
            )));
            for step in 0..3 {
                let (_, remainder) = rows
                    .split_once(&format!("<code>path-{branch}-{step}</code>"))
                    .unwrap();
                rows = remainder;
            }
            assert!(!expansion.contains("<code>review</code>"));
            let destination = if waits == 0 {
                "review".to_owned()
            } else {
                format!("path-{branch}-3")
            };
            assert!(boundary.starts_with(&format!(
                r#"<p class="text-xs opacity-70">success → {destination}</p>"#
            )));
        }
        assert!(
            outline.contains("Ask for review</span> <span class=\"text-xs opacity-85\">Person")
        );
        assert_outline_keeps_steps_and_routes(&html, &graph);
    }
}

#[test]
fn gmail_preparation_is_labelled_as_system_work() {
    let bundle = bundle(&example_source("gmail.reply"));
    let graph = workflow_graph(bundle.compiled().graph().definition());
    let html = workflow_graph_view(&graph, &BTreeMap::new(), None);
    assert!(html.contains(">▶&nbsp;</span>Prepare Gmail reply</div>"));
    assert!(html.contains(">System</text>"));
    assert!(html.contains("<code>start</code> · <code>gmail.reply</code>"));
    assert!(!html.contains("Reply with Gmail") && !html.contains(">Integration</text>"));
}

fn branching_rule_source(parallel_choices: &[String]) -> Value {
    let mut source = example_source("decision.rule");
    source["input_schema"] = json!({
        "type": "object",
        "properties": {"duration_ms": {"type": "number"}, "marker": {"type": "string"}},
        "required": ["duration_ms", "marker"],
        "additionalProperties": false
    });
    let mut work = example_source("data.map")["steps"]["start"].clone();
    work["routes"]["success"] = json!("join");
    source["steps"]["work"] = work;
    source["steps"]["join"] = example_source("data.map")["steps"]["start"].clone();
    let step = &mut source["steps"]["start"];
    step["routes"] = json!({
        "choices": {"continue": "work", "revise": "work", "bypass": "join"},
        "error": "join"
    });
    step["rule"] = json!({
        "cases": [
            {"when": {"or": [
                {"lt": [{"ref": "/input/duration_ms"}, {"literal": 5}]},
                {"and": [
                    {"ge": [{"ref": "/input/duration_ms"}, {"literal": 90}]},
                    {"le": [{"ref": "/input/duration_ms"}, {"literal": 99}]}
                ]}
            ]}, "choice": "continue"},
            {"when": {"eq": [{"ref": "/input/marker"}, {"literal": "<script>private-marker</script>"}]}, "choice": "revise"},
            {"when": {"eq": [{"ref": "/input/duration_ms"}, {"literal": 100}]}, "choice": "bypass"}
        ],
        "default": "revise"
    });
    for (index, choice) in parallel_choices.iter().enumerate() {
        step["routes"]["choices"][choice] = json!("work");
        step["rule"]["cases"].as_array_mut().unwrap().push(json!({
            "when": {"eq": [{"ref": "/input/duration_ms"}, {"literal": 110 + index}]},
            "choice": choice
        }));
    }
    source
}

#[test]
fn parallel_choices_final_error_grouping_and_default_remain_distinct() {
    let prefix = "review_".repeat(12);
    let parallel_choices: Vec<_> = (0..10).map(|index| format!("{prefix}{index}")).collect();
    let bundle = bundle(&branching_rule_source(&parallel_choices));
    let compiled = bundle.compiled();
    let graph = workflow_graph(compiled.graph().definition());
    assert_eq!(graph.node("start").unwrap().layer, 0);
    assert_eq!(graph.node("work").unwrap().layer, 1);
    assert_eq!(graph.node("join").unwrap().layer, 2);
    let html = workflow_graph_view(&graph, &BTreeMap::new(), Some(compiled));
    let (svg, outline) = html.split_once("</svg>").unwrap();
    assert!(svg.contains(r#"stroke-dasharray="5 4""#));
    assert!(!svg.contains(">Final error</text>") && !svg.contains(&prefix));
    assert!(svg.contains(">Branches in outline</text>"));
    assert!(outline.contains(r#"<details open class="text-sm" data-workflow-disclosure>"#));
    let (_, start) = outline.split_once("<code>start</code>").unwrap();
    let (start, _) = start.split_once("</ul></li>").unwrap();
    for label in ["continue", "revise"]
        .into_iter()
        .chain(parallel_choices.iter().map(String::as_str))
    {
        assert!(start.contains(&format!(
            r#"<span class="font-mono">{label}</span> → <span class="font-mono">work</span>"#
        )));
    }
    assert_eq!(
        start
            .matches(r#"→ <span class="font-mono">work</span>"#)
            .count(),
        12
    );
    for label in ["bypass", "Final error after retries"] {
        assert!(start.contains(&format!(
            r#"<span class="font-mono">{label}</span> → <span class="font-mono">join</span>"#
        )));
    }
    let (_, details) = outline.split_once("Rule for Start").unwrap();
    let (_, after_first) = details.split_once(
        "If (Input · duration_ms is less than 5 or (Input · duration_ms is at least 90 and Input · duration_ms is at most 99)) → continue"
    ).unwrap();
    let (_, after_second) = after_first.split_once("<li>revise</li>").unwrap();
    assert!(after_second.contains("Otherwise → revise"));
    assert!(!html.contains("private-marker"));
}

#[test]
fn compiled_comparison_keeps_similar_operand_names_distinct() {
    let mut source = example_source("decision.rule");
    source["entry"] = json!("score-raw");
    source["input_schema"] = json!({
        "type": "object",
        "properties": {"duration-ms": {"type": "number"}, "duration_ms": {"type": "number"}},
        "required": ["duration-ms", "duration_ms"],
        "additionalProperties": false
    });
    for id in ["score-raw", "score_raw"] {
        let mut step = example_source("data.map")["steps"]["start"].clone();
        step["with"]["output_schema"]["literal"] = json!({"type": "number"});
        if id == "score-raw" {
            step["with"]["value"]["literal"] = json!(1);
            step["routes"]["success"] = json!("score_raw");
        } else {
            step["with"]["value"]["literal"] = json!(2);
            step["routes"]["success"] = json!("start");
        }
        source["steps"][id] = step;
    }
    source["steps"]["start"]["rule"]["cases"][0]["when"] = json!({
        "and": [
            {"lt": [{"ref": "/input/duration-ms"}, {"ref": "/input/duration_ms"}]},
            {"lt": [{"ref": "/steps/score-raw/output"}, {"ref": "/steps/score_raw/output"}]}
        ]
    });
    let bundle = bundle(&source);
    let compiled = bundle.compiled();
    let graph = workflow_graph(compiled.graph().definition());
    let html = workflow_graph_view(&graph, &BTreeMap::new(), Some(compiled));
    assert!(
        html.contains("If (Input · duration-ms is less than Input · duration_ms and score-raw output is less than score_raw output) → continue"),
        "{html}"
    );
}

#[test]
fn hostile_identifiers_are_escaped_and_long_branch_labels_are_bounded() {
    let mut graph = WorkflowGraph {
        nodes: vec![
            GraphNode {
                id: "<img>".into(),
                kind: "data.map".into(),
                entry: true,
                layer: 0,
                slot: 0,
            },
            GraphNode {
                id: END_NODE.into(),
                kind: String::new(),
                entry: false,
                layer: 1,
                slot: 0,
            },
        ],
        edges: vec![
            GraphEdge {
                from: "<img>".into(),
                to: END_NODE.into(),
                label: "<script>".into(),
                kind: GraphEdgeKind::Choice,
            },
            GraphEdge {
                from: "<img>".into(),
                to: END_NODE.into(),
                label: format!("{}overflow-marker", "x".repeat(MAX_IDENTIFIER_LABEL)),
                kind: GraphEdgeKind::Choice,
            },
        ],
        layers: 2,
        width: 1,
    };
    let shared_prefix = "review_".repeat(12);
    let long_choices = [
        format!("{shared_prefix}first"),
        format!("{shared_prefix}second"),
    ];
    graph
        .edges
        .extend(long_choices.iter().map(|label| GraphEdge {
            from: "<img>".into(),
            to: END_NODE.into(),
            label: label.clone(),
            kind: GraphEdgeKind::Choice,
        }));
    let html = workflow_graph_view(&graph, &BTreeMap::new(), None);
    assert!(html.contains("<code>&lt;img&gt;</code> · <code>data.map</code>"));
    assert!(html.contains(">System · data.map</text>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<img>") && !html.contains("<script>"));
    assert!(html.contains(&format!("{}…", "x".repeat(MAX_IDENTIFIER_LABEL - 1))));
    assert!(!html.contains("overflow-marker"));
    for choice in long_choices {
        assert!(html.contains(&format!(">{choice}</span> → ")));
    }
    assert_eq!(
        StepPresentation::for_kind("http.request").actor.label(),
        "Integration"
    );
}

/// C8: the editor names every terminal response step.
#[test]
fn channel_call_authoring_response_step_labels() {
    assert_eq!(
        StepPresentation::for_kind("channel.deny").label("deny"),
        "Deny request"
    );
    assert_eq!(
        StepPresentation::for_kind("channel.hand_off").label("handoff"),
        "Hand off to another run"
    );
    assert_eq!(
        StepPresentation::for_kind("channel.no_reply").label("finish"),
        "Finish without reply"
    );
    assert_eq!(
        StepPresentation::for_kind("data.map").cue("data.map"),
        "System · data.map"
    );
}
