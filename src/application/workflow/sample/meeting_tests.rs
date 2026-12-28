use super::*;
use crate::adapters::workflow_source::WorkflowSourceDecoder;

fn shipped() -> (Arc<PublishedBundle>, SampleRequest) {
    let source: Value = serde_json::from_str(include_str!(
        "../../../../samples/meeting-followup-review.json"
    ))
    .unwrap();
    let bundle = fixture(Fixture::MeetingFollowupReview);
    let restored = restore_bundle(&store_bundle(&bundle).unwrap(), &WorkflowSourceDecoder).unwrap();
    assert_eq!(bundle.content_hash(), restored.content_hash());
    let request = serde_json::from_value(source["sample"].clone()).unwrap();
    (restored, request)
}

#[test]
fn meeting_workflow_handoff_sample_exact_approval_both_sources_and_optional_crm() {
    let (bundle, remote) = shipped();
    for in_person in [false, true] {
        let mut sample = remote.clone();
        let recording = &mut sample.scripts[0].responses[0].output;
        if in_person {
            recording["source"] = json!("in_person");
            recording["platform"] = Value::Null;
            recording["speakers"] = json!(["Unattributed"]);
            sample.params["crm_note_path"] = json!("/records/Deal42/notes");
            sample.scripts.push(StepScript {
                workflow_id: sample.scripts[0].workflow_id,
                step: crate::domain::workflow::StepId::parse("crm").unwrap(),
                responses: vec![ScriptedResponse {
                    output: json!({"status":201,"headers":{},"body":{"id":"note-1"}}),
                    tools: vec![],
                    tokens: 0,
                    approval: None,
                }],
            });
        }
        let recipient = sample.params["recipient_user_id"].clone();
        let report = execute(bundle.clone(), sample).unwrap();
        complete(&report);
        assert_eq!(report.output, Some(json!({"outcome":"sent"})));
        let review = report
            .steps
            .iter()
            .find(|step| step.step.as_str() == "review")
            .unwrap();
        assert_eq!(review.inputs["proposal"]["transcript_truncated"], true);
        assert!(
            review.inputs["proposal"]["transcript_excerpt"]
                .as_str()
                .unwrap()
                .contains("revised schedule")
        );
        let sent = report.effects.last().unwrap();
        assert_eq!(sent.operation.as_str(), "message.send");
        assert_eq!(
            sent.input["destinations"],
            json!([{"kind":"user","id":recipient}])
        );
        assert_eq!(sent.input["content"]["subject"], "Thursday follow-up");
        assert_eq!(
            sent.input["content"]["body"],
            "I'll send the revised schedule."
        );
        assert_eq!(report.effects.len(), if in_person { 3 } else { 2 });
        if in_person {
            let note = &report.effects[1];
            assert_eq!(note.operation.as_str(), "http.request");
            assert_eq!(note.input["connection"], "crm");
            assert_eq!(note.input["path"], "/records/Deal42/notes");
            assert_eq!(
                note.input["body"]["action_items"],
                json!(["Send the revised schedule"])
            );
        }
    }
}

#[test]
fn meeting_workflow_handoff_sample_refuses_edited_rejected_and_invalid_drafts() {
    let (bundle, sample) = shipped();
    for (field, value) in [
        ("recipient_user_id", json!(Uuid::from_u128(99))),
        (
            "draft",
            json!({
                "subject":"Thursday follow-up", "body":"Different body.", "action_items":[]
            }),
        ),
    ] {
        let mut changed = sample.clone();
        changed.scripts[2].responses[0].output["data"][field] = value;
        let report = execute(bundle.clone(), changed).unwrap();
        complete(&report);
        assert_eq!(report.output, Some(json!({"outcome":"changed"})));
        assert_eq!(report.effects.len(), 1);
    }
    let mut rejected = sample.clone();
    rejected.scripts[2].responses[0].output["choice"] = json!("reject");
    let missing_feedback = execute(bundle.clone(), rejected.clone()).unwrap();
    assert_eq!(missing_feedback.status, SampleStatus::Stopped);
    assert_eq!(missing_feedback.effects.len(), 1);
    rejected.scripts[2].responses[0].output["feedback"] = json!("Confirm the schedule first.");
    let report = execute(bundle.clone(), rejected).unwrap();
    complete(&report);
    assert_eq!(report.output, Some(json!({"outcome":"rejected"})));
    assert_eq!(report.effects.len(), 1);
    let mut invalid = sample;
    invalid.scripts[1].responses[0].output["recipient_user_id"] = json!(Uuid::from_u128(99));
    let report = execute(bundle, invalid).unwrap();
    assert_eq!(report.status, SampleStatus::Stopped);
    assert_eq!(report.effects.len(), 1);
    assert!(
        report
            .steps
            .iter()
            .all(|step| step.step.as_str() != "review")
    );
}

#[test]
fn meeting_workflow_handoff_sample_rejects_configured_and_scripted_draft_tools() {
    use crate::application::{
        agent::{ModelSettings, ResolvedAgentDefinition, ResolvedAgentTool},
        workflow::message::{MessageKind, builtin_message_snapshot},
    };
    use crate::entities::agent_capability::{AgentBuiltinTool, AgentToolBinding};

    let (bundle, base) = shipped();
    let mut configured = base.clone();
    let reference = &bundle.snapshots().agents[0];
    let snapshot = builtin_message_snapshot(company(), MessageKind::Send).unwrap();
    configured.agents = vec![ResolvedAgentDefinition {
        company_id: company(),
        agent_id: reference.agent_id,
        key: reference.key.clone(),
        instructions: "Test draft agent".into(),
        native_permissions: Default::default(),
        model: Some(ModelSettings {
            provider: name("test"),
            model: "sample".into(),
            max_output_tokens: 1000,
        }),
        tools: vec![ResolvedAgentTool {
            unit_id: None,
            binding: AgentToolBinding::builtin(AgentBuiltinTool::MessageSend),
            input_schema: snapshot.contract.input_schema,
            output_schema: snapshot.contract.output_schema,
            policy: snapshot.policy,
            approval_required: false,
        }],
        skills: Vec::new(),
    }];
    let refused = execute(bundle.clone(), configured).unwrap();
    assert_eq!(refused.status, SampleStatus::Stopped);
    assert_eq!(refused.effects.len(), 1);
    assert!(
        refused
            .diagnostic
            .unwrap()
            .contains("requires a tool-free agent")
    );

    let mut scripted = base;
    scripted.scripts[1].responses[0]
        .tools
        .push(ScriptedToolCall {
            name: name("message.send"),
            input: json!({}),
            output: Some(json!({})),
            approval: None,
        });
    let refused = execute(bundle, scripted).unwrap();
    assert_eq!(refused.status, SampleStatus::Stopped);
    assert_eq!(refused.effects.len(), 1);
    assert!(
        refused
            .diagnostic
            .unwrap()
            .contains("requires a tool-free agent")
    );
}

#[test]
fn meeting_workflow_handoff_tool_free_option_must_be_boolean_and_literal() {
    let source: serde_json::Value =
        serde_json::from_str(Fixture::MeetingFollowupReview.source()).unwrap();
    for (binding, code) in [
        (json!({"literal":"true"}), "registry.tool_free"),
        (json!({"ref":"/params/reviewer"}), "registry.literal"),
    ] {
        let mut source = source.clone();
        source["steps"]["draft"]["with"]["require_tool_free"] = binding;
        let error = freeze(
            decode(&source.to_string()).unwrap(),
            company(),
            Fixture::MeetingFollowupReview.version_id(),
            Fixture::MeetingFollowupReview.snapshots(company()),
            vec![],
        )
        .err()
        .unwrap();
        assert_eq!(error.code, code, "{error:?}");
    }
}
