use super::*;
use crate::adapters::workflow_source::decode;
use crate::application::workflow::{fixtures::Fixture, publication::*, registry};
use crate::domain::workflow::{CompanyId, TypeName, VersionId};
use serde_json::json;

#[path = "channel_call_sample_tests.rs"]
mod channel_call_sample_tests;
#[path = "channel_reply_preview_tests.rs"]
mod channel_reply_preview_tests;
#[path = "channel_reply_terminal_tests.rs"]
mod channel_reply_terminal_tests;
#[path = "gmail_tests.rs"]
mod gmail_tests;
#[path = "history_tests.rs"]
mod history_tests;
#[path = "meeting_tests.rs"]
mod meeting_tests;
#[path = "tools_tests.rs"]
mod tools_tests;
fn company() -> CompanyId {
    CompanyId::new(Uuid::from_u128(800))
}
fn name(value: &str) -> TypeName {
    TypeName::parse(value).unwrap()
}
fn fixture(kind: Fixture) -> Arc<PublishedBundle> {
    let children = kind.child().map(fixture).into_iter().collect();
    Arc::new(
        freeze(
            decode(kind.source()).unwrap(),
            company(),
            kind.version_id(),
            kind.snapshots(company()),
            children,
        )
        .unwrap(),
    )
}
fn source(kind: &str) -> Value {
    serde_json::from_str(&registry::example(kind).unwrap().source).unwrap()
}
fn build(
    source: &Value,
    mut facts: DependencySnapshots,
    children: Vec<Arc<PublishedBundle>>,
) -> Arc<PublishedBundle> {
    let uses = agent_reference_uses(&decode(&source.to_string()).unwrap()).unwrap();
    for reference in &mut facts.agents {
        if let Some(usage) = uses.get(&reference.key) {
            reference.uses = usage.clone();
        }
    }
    Arc::new(
        freeze(
            decode(&source.to_string()).unwrap(),
            company(),
            VersionId::new(Uuid::new_v4()),
            facts,
            children,
        )
        .unwrap(),
    )
}
// Explicit inert definitions for the legacy sample scenarios; production never derives
// agent grants from workflow STEP tools.
fn execute(bundle: Arc<PublishedBundle>, mut request: SampleRequest) -> AppResult<SampleReport> {
    use crate::application::agent::{ModelSettings, ResolvedAgentDefinition, ResolvedAgentTool};
    use crate::entities::agent_capability::{
        AgentBindingId, AgentBindingSource, AgentToolAlias, AgentToolBinding,
    };
    if request.agents.is_empty() {
        let mut seen = std::collections::BTreeSet::new();
        let mut pending = vec![bundle.clone()];
        while let Some(next) = pending.pop() {
            for reference in &next.snapshots().agents {
                if !seen.insert(reference.agent_id) {
                    continue;
                }
                let tools = next
                    .snapshots()
                    .tools
                    .iter()
                    .enumerate()
                    .map(|(index, tool)| {
                        let source = if let Some(pin) = &tool.workflow {
                            AgentBindingSource::Workflow {
                                registration: tool.contract.name.clone(),
                                workflow: pin.workflow_id,
                                version: pin.version_id,
                                params: pin.params.clone(),
                            }
                        } else if tool.contract.connection.is_some() {
                            AgentBindingSource::Mcp {
                                connection: Uuid::from_u128(7),
                                operation: tool.contract.name.clone(),
                                reviewed_version: Uuid::from_u128(8),
                                remote_name: tool
                                    .contract
                                    .name
                                    .as_str()
                                    .to_owned()
                                    .try_into()
                                    .unwrap(),
                            }
                        } else {
                            AgentBindingSource::Http {
                                connection: Uuid::from_u128(7),
                                operation: tool.contract.name.clone(),
                            }
                        };
                        // A connection tool records its unit (Plan07); others have none.
                        let unit_id = matches!(
                            source,
                            AgentBindingSource::Http { .. } | AgentBindingSource::Mcp { .. }
                        )
                        .then(Uuid::nil);
                        ResolvedAgentTool {
                            unit_id,
                            binding: AgentToolBinding {
                                id: AgentBindingId::new(Uuid::from_u128(100 + index as u128)),
                                alias: AgentToolAlias::parse(tool.contract.name.as_str()).unwrap(),
                                source,
                            },
                            input_schema: tool.contract.input_schema.clone(),
                            output_schema: tool.contract.output_schema.clone(),
                            policy: tool.policy.clone(),
                            approval_required: false,
                        }
                    })
                    .collect();
                request.agents.push(ResolvedAgentDefinition {
                    native_permissions: Default::default(),
                    company_id: next.company_id(),
                    agent_id: reference.agent_id,
                    key: reference.key.clone(),
                    instructions: "Sample instructions".into(),
                    model: Some(ModelSettings {
                        provider: name("test"),
                        model: "sample".into(),
                        max_output_tokens: 1000,
                    }),
                    tools,
                    skills: vec![],
                });
            }
            pending.extend(next.children().values().cloned());
        }
    }
    super::execute(PreparedSample::new(bundle, request, vec![])?)
}

fn response(output: Value) -> ScriptedResponse {
    ScriptedResponse {
        output,
        tools: vec![],
        tokens: 0,
        approval: None,
    }
}
fn script(workflow: u128, step: &str, outputs: Vec<Value>) -> StepScript {
    StepScript {
        workflow_id: WorkflowId::new(Uuid::from_u128(workflow)),
        step: StepId::parse(step).unwrap(),
        responses: outputs.into_iter().map(response).collect(),
    }
}
fn request(scripts: Vec<StepScript>) -> SampleRequest {
    SampleRequest {
        response_contract: None,
        response_approval_policy: None,
        call_targets: vec![],
        agents: vec![],
        input: json!({}),
        params: json!({}),
        scripts,
    }
}
fn message_result() -> Value {
    json!({"status":"accepted","messages":[{"destination":{"kind":"reply","id":Uuid::from_u128(700)},"message_id":Uuid::from_u128(701),"status":"accepted"}]})
}
fn complete(report: &SampleReport) {
    assert_eq!(report.status, SampleStatus::Completed, "{report:?}");
}

#[test]
fn pure_and_scripted_routing_share_compiled_validation() {
    let bundle = build(
        &source("decision.rule"),
        DependencySnapshots::default(),
        vec![],
    );
    let report = execute(bundle, request(vec![])).unwrap();
    complete(&report);
    assert_eq!(report.output.unwrap()["choice"], "continue");
    let bundle = build(
        &source("decision.human"),
        DependencySnapshots::default(),
        vec![],
    );
    let report = execute(
        bundle.clone(),
        request(vec![script(
            1,
            "start",
            vec![json!({"choice":"revise","data":"edited","feedback":""})],
        )]),
    )
    .unwrap();
    assert_eq!(report.status, SampleStatus::Stopped);
    assert!(report.diagnostic.unwrap().contains("schema"));
    let report = execute(
        bundle.clone(),
        request(vec![script(
            1,
            "start",
            vec![json!({"choice":"revise","data":"edited","feedback":"fix"})],
        )]),
    )
    .unwrap();
    complete(&report);
    assert_eq!(report.output.unwrap()["data"], "edited");
    let report = execute(
        bundle,
        request(vec![script(
            1,
            "start",
            vec![json!({"choice":"invalid","data":"edited","feedback":"fix"})],
        )]),
    )
    .unwrap();
    assert_eq!(report.status, SampleStatus::Stopped);
}
#[test]
fn repeated_human_revision_carries_edited_artifact_feedback_and_captures_reply() {
    let mut req = request(vec![
        script(
            4,
            "context",
            vec![json!({"items":[],"token_count":0,"omitted":0})],
        ),
        script(
            5,
            "draft",
            vec![json!({"body":"first"}), json!({"body":"second"})],
        ),
        script(
            5,
            "review",
            vec![
                json!({"choice":"revise","data":{"body":"edited first"},"feedback":"shorter"}),
                json!({"choice":"accept","data":{"body":"approved second"},"feedback":""}),
            ],
        ),
        script(4, "reply", vec![message_result()]),
    ]);
    req.input = json!({"message":"help","source_message":Uuid::from_u128(700)});
    req.params = json!({"reviewer":Uuid::from_u128(6),"recipient":Uuid::from_u128(7),"deadline":"2030-01-01T00:00:00Z"});
    let report = execute(fixture(Fixture::RepeatedHumanRevision), req).unwrap();
    complete(&report);
    assert_eq!(report.usage.repetitions, 2);
    assert_eq!(report.usage.model_calls, 2);
    assert_eq!(report.unused_responses, 0);
    let drafts: Vec<_> = report
        .steps
        .iter()
        .filter(|step| step.step.as_str() == "draft")
        .collect();
    assert_eq!(drafts[1].inputs["context"]["previous_body"], "edited first");
    assert_eq!(drafts[1].inputs["context"]["feedback"], "shorter");
    assert!(drafts[1].path.as_str().contains("round-2"));
    let writes: Vec<_> = report
        .effects
        .iter()
        .filter(|effect| effect.kind == SampleEffectKind::InterceptedWrite)
        .collect();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].input["content"]["body"], "approved second");
}
#[test]
fn missing_invalid_unused_and_oversized_scripts_fail_explicitly() {
    let bundle = fixture(Fixture::AutonomousResponse);
    let mut req = request(vec![]);
    req.input = json!({"message":"hi","source_message":Uuid::from_u128(700)});
    assert!(
        execute(bundle.clone(), req.clone())
            .unwrap()
            .diagnostic
            .unwrap()
            .contains("Missing scripted")
    );
    req.scripts = vec![script(2, "draft", vec![json!({"wrong":true})])];
    assert_eq!(execute(bundle, req).unwrap().status, SampleStatus::Stopped);
    let pure = build(&source("data.map"), DependencySnapshots::default(), vec![]);
    let report = execute(
        pure.clone(),
        request(vec![script(1, "unused", vec![json!(null)])]),
    )
    .unwrap();
    complete(&report);
    assert_eq!(report.unused_responses, 1);
    assert!(
        execute(
            pure.clone(),
            request(vec![script(1, "x", vec![]), script(1, "x", vec![])])
        )
        .is_err()
    );
    let mut req = request(vec![]);
    req.input = json!("x".repeat(MAX_SAMPLE_BYTES));
    assert!(execute(pure, req).is_err());
}
#[test]
fn bounded_root_budget_and_external_kinds_never_fall_back() {
    for (kind, output) in [
        (
            "context.history",
            json!({"items":[],"token_count":0,"omitted":0}),
        ),
        (
            "memory.load",
            json!({"items":[],"exposed_level":0,"omitted":0}),
        ),
        (
            "memory.save",
            json!({"saved":[{"id":"00000000-0000-4000-8000-000000000002","revision":1}],"access_level":0,"replayed":false}),
        ),
        ("http.request", json!({"status":200,"headers":{},"body":{}})),
        ("message.reply", message_result()),
        (
            "message.ask",
            crate::application::workflow::triggers::MessageTriggerInput::representative(),
        ),
        ("wait.timer", json!({"deadline":"2030-01-01T00:00:00Z"})),
        ("wait.event", json!("event")),
        (
            "integration.request_connect",
            json!({
                "status": "connected",
                "app": "github-read_only",
                "account_id": "00000000-0000-4000-8000-000000000010",
                "destination": "https://api.github.com"
            }),
        ),
        (
            "integration.request_secret",
            json!({
                "status": "saved",
                "key": "stripe-billing-key",
                "app": "static-api-key",
                "account_id": "00000000-0000-4000-8000-000000000011",
                "destination": "https://api.stripe.com"
            }),
        ),
    ] {
        let bundle = build(&source(kind), DependencySnapshots::default(), vec![]);
        let report = execute(bundle, request(vec![script(1, "start", vec![output])])).unwrap();
        complete(&report);
        if !kind.starts_with("wait.") && !kind.starts_with("integration.") {
            assert_eq!(report.effects.len(), 1, "{kind}");
        }
    }
    let mut raw = source("agent.run");
    raw["limits"]["root_budget"] = json!({"activations":1,"model_calls":1,"repetitions":1});
    let facts = Fixture::AutonomousResponse.snapshots(company());
    let bundle = build(&raw, facts, vec![]);
    let mut req = request(vec![script(1, "start", vec![json!("done")])]);
    req.scripts[0].responses[0].tools = vec![ScriptedToolCall {
        approval: None,
        name: name("knowledge.search"),
        input: json!({"query":"q"}),
        output: Some(json!([])),
    }];
    let report = execute(bundle, req).unwrap();
    assert_eq!(report.status, SampleStatus::Stopped);
    assert!(report.diagnostic.unwrap().contains("ModelCall budget"));
}

#[test]
fn descendants_cannot_replenish_root_budgets_and_report_size_is_bounded() {
    let child = fixture(Fixture::HumanRevisionRound);
    let mut parent: Value = serde_yaml::from_str(Fixture::RepeatedHumanRevision.source()).unwrap();
    parent["limits"]["root_budget"] = json!({"activations":2,"model_calls":100,"repetitions":100});
    let bundle = build(
        &parent,
        Fixture::RepeatedHumanRevision.snapshots(company()),
        vec![child],
    );
    let mut req = request(vec![script(
        4,
        "context",
        vec![json!({"items":[],"token_count":0,"omitted":0})],
    )]);
    req.input = json!({"message":"help","source_message":Uuid::from_u128(700)});
    req.params = json!({"reviewer":Uuid::from_u128(6),"recipient":Uuid::from_u128(7),"deadline":"2030-01-01T00:00:00Z"});
    let report = execute(bundle, req).unwrap();
    assert_eq!(report.usage.activations, 2);
    assert!(
        report
            .diagnostic
            .unwrap()
            .contains("Activation budget exhausted")
    );
    let mut raw = source("data.map");
    raw["input_schema"] = json!({"type":"object","properties":{"value":{"type":"string","maxLength":10000}},"required":["value"]});
    raw["entry"] = json!("s0");
    raw["steps"] = json!({});
    for index in 0..70 {
        let target = if index == 69 {
            "$end".to_string()
        } else {
            format!("s{}", index + 1)
        };
        raw["steps"][format!("s{index}")] = json!({"type":"data.map","with":{"value":{"ref":"/input/value"},"output_schema":{"literal":{"type":"string","maxLength":10000}}},"routes":{"success":target}});
    }
    let report = execute(
        build(&raw, DependencySnapshots::default(), vec![]),
        SampleRequest {
            response_contract: None,
            response_approval_policy: None,
            call_targets: vec![],
            input: json!({"value":"x".repeat(8192)}),
            ..request(vec![])
        },
    )
    .unwrap();
    assert_eq!(report.status, SampleStatus::Stopped);
    assert!(
        report
            .diagnostic
            .as_ref()
            .unwrap()
            .contains("report exceeds"),
        "{report:?}"
    );
    assert!(serde_json::to_vec(&report).unwrap().len() <= MAX_REPORT_BYTES);
}

#[path = "jev_tests.rs"]
mod jev_tests;
/// 01DEP-P03-D12: the department lead fixture runs as a sample: its history read and its lead's
/// answer are scripted, and the reply maps the answer.
#[test]
fn department_lead_fixture_runs_as_a_sample() {
    let bundle = fixture(Fixture::DepartmentLead);
    let mut req = request(vec![
        script(
            8,
            "context",
            vec![json!({"items": [], "token_count": 0, "omitted": 0})],
        ),
        script(8, "lead", vec![json!({"body": "On it."})]),
    ]);
    req.input = json!({"message":"Who handles refunds?","source_message":Uuid::from_u128(701)});
    let report = execute(bundle, req).unwrap();
    complete(&report);
    assert_eq!(report.output, Some(json!({"body": "On it."})));
    assert_eq!(report.usage.model_calls, 1);
}
