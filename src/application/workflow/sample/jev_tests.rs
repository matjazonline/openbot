use super::*;
use crate::application::workflow::authoring::{
    END_NODE, GraphEdge, GraphEdgeKind, WorkflowGraph, workflow_graph,
};
use crate::application::workflow::jev::assets::tests as images;
#[test]
fn jev_box_sample_uses_only_scripted_answers_and_inert_metadata() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../samples/jev-image.json")).unwrap();
    let bundle = build(&fixture["source"], DependencySnapshots::default(), vec![]);
    let frozen = crate::application::workflow::publication::store_bundle(&bundle).unwrap();
    let report = execute(
        bundle,
        serde_json::from_value(fixture["sample"].clone()).unwrap(),
    )
    .unwrap();
    complete(&report);
    assert_eq!(report.usage.model_calls, 1);
    assert_eq!(report.usage.scripted_tokens, 220);
    assert!(report.effects.is_empty());
    assert_eq!(report.output.as_ref().unwrap(), &images::output());
    let serialized = serde_json::to_string(&report).unwrap();
    assert!(!serialized.contains("data_base64"));
    assert!(!String::from_utf8_lossy(&frozen).contains("data_base64"));
}

fn assert_triage_topology(graph: &WorkflowGraph) {
    use GraphEdgeKind::{Choice, Success};
    assert!(graph.node("evaluate").unwrap().entry);
    assert_eq!(graph.nodes.len(), 5);
    assert_eq!(
        graph.edges,
        [
            GraphEdge {
                from: "automatic".into(),
                to: END_NODE.into(),
                label: "success".into(),
                kind: Success,
            },
            GraphEdge {
                from: "evaluate".into(),
                to: "route".into(),
                label: "success".into(),
                kind: Success,
            },
            GraphEdge {
                from: "review".into(),
                to: END_NODE.into(),
                label: "accept".into(),
                kind: Choice,
            },
            GraphEdge {
                from: "review".into(),
                to: END_NODE.into(),
                label: "reject".into(),
                kind: Choice,
            },
            GraphEdge {
                from: "route".into(),
                to: "automatic".into(),
                label: "automatic".into(),
                kind: Choice,
            },
            GraphEdge {
                from: "route".into(),
                to: "review".into(),
                label: "uncertain".into(),
                kind: Choice,
            },
        ]
    );
}

#[test]
fn workflow_sample_jev_mixed_thresholds_automatic_and_human_paths() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../samples/jev-triage.json")).unwrap();
    let bundle = build(&fixture["source"], DependencySnapshots::default(), vec![]);
    assert_triage_topology(&workflow_graph(bundle.compiled().graph().definition()));
    let mut needs_review = fixture["sample"].clone();
    needs_review["scripts"][0]["responses"][0]["output"]["answers"]["urgent"]["noul"] = json!(0.90);
    needs_review["scripts"]
        .as_array_mut()
        .unwrap()
        .push(fixture["uncertain_sample"]["scripts"][1].clone());
    for (sample, human) in [
        (fixture["sample"].clone(), false),
        (fixture["uncertain_sample"].clone(), true),
        (needs_review, true),
    ] {
        let report = execute(bundle.clone(), serde_json::from_value(sample).unwrap()).unwrap();
        complete(&report);
        assert_eq!(report.usage.model_calls, 1);
        assert_eq!(report.usage.scripted_tokens, 132);
        assert!(report.effects.is_empty());
        assert_eq!(
            report
                .steps
                .iter()
                .any(|step| step.kind.as_str() == "decision.human"),
            human
        );
        assert_eq!(
            report
                .steps
                .iter()
                .map(|step| step.step.as_str())
                .collect::<Vec<_>>(),
            [
                "evaluate",
                "route",
                if human { "review" } else { "automatic" }
            ]
        );
        assert_eq!(
            report.steps[1].output["choice"],
            if human { "uncertain" } else { "automatic" }
        );
        let output = report.output.unwrap();
        if human {
            assert_eq!(output["choice"], "accept");
        } else {
            assert_eq!(output["path"], "automatic");
        }
    }
    let mut over_budget = fixture["sample"].clone();
    over_budget["scripts"][0]["responses"][0]["output"]["usage"]["input_tokens"] = json!(1_000_001);
    let report = execute(bundle, serde_json::from_value(over_budget).unwrap()).unwrap();
    assert_eq!(report.status, SampleStatus::Stopped);
}

#[test]
fn jev_box_sample_rejects_tools_tokens_and_invalid_box() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../../samples/jev-image.json")).unwrap();
    let bundle = build(&fixture["source"], DependencySnapshots::default(), vec![]);
    for edit in 0..3 {
        let mut request = fixture["sample"].clone();
        match edit {
            0 => {
                request["scripts"][0]["responses"][0]["tools"] =
                    json!([{"name":"anything","input":{},"output":{}}])
            }
            1 => request["scripts"][0]["responses"][0]["tokens"] = json!(1_000_001),
            _ => {
                request["scripts"][0]["responses"][0]["output"]["answers"]["mug"]["box"]["left"] =
                    json!(0.9)
            }
        }
        let report = execute(bundle.clone(), serde_json::from_value(request).unwrap()).unwrap();
        assert_eq!(report.status, SampleStatus::Stopped);
        assert!(report.effects.is_empty());
    }
}
