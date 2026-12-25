use super::*;

#[test]
fn vault_authoring_gmail_mcp_examples_use_reviewed_tools_and_stop_without_scripts() {
    use crate::application::agent::{
        ActionEffect, ActionRecovery, ApprovedActionPolicy, ModelSettings, ResolvedAgentDefinition,
    };
    use crate::application::workflow::{
        gmail::PublishedTool,
        publication::{AgentReference, ToolSnapshot},
        registry::ToolContract,
    };
    use crate::domain::{
        integrations::AppId,
        workflow::{ResourceName, TypeName},
    };
    for (fixture, names) in [
        (
            include_str!("../../../../samples/gmail-mcp-read.json"),
            &["search_threads"][..],
        ),
        (
            include_str!("../../../../samples/gmail-mcp-thread.json"),
            &["get_thread"][..],
        ),
        (
            include_str!("../../../../samples/gmail-mcp-reply-draft.json"),
            &["get_message", "create_draft"][..],
        ),
    ] {
        let fixture: Value = serde_json::from_str(fixture).unwrap();
        let mut sample = fixture["sample"].clone();
        sample["agents"] = json!([]);
        let mut sample: SampleRequest = serde_json::from_value(sample).unwrap();
        let mut facts = DependencySnapshots::default();
        for name in names {
            let slot = ResourceName::parse("mail").unwrap();
            let operation = TypeName::parse(*name).unwrap();
            let entry = &fixture["reviewed_tools"][*name];
            let effect = if *name == "create_draft" {
                ActionEffect::Write
            } else {
                ActionEffect::Read
            };
            facts.tools.push(ToolSnapshot {
                company_id: company(),
                workflow: None,
                contract: ToolContract {
                    name: operation.clone(),
                    connection: Some(slot.clone()),
                    input_schema: entry["input_schema"].clone(),
                    output_schema: entry["output_schema"].clone(),
                },
                policy: ApprovedActionPolicy {
                    capability: TypeName::parse("mcp.approved").unwrap(),
                    policy_revision: 1,
                    effect,
                    recovery: ActionRecovery::Reconcile,
                },
            });
            facts.google_tools.push(PublishedTool {
                app: AppId::parse("gmail_mcp-reply_draft").unwrap(),
                slot,
                name: operation,
            });
        }
        if names.contains(&"create_draft") {
            let definition: ResolvedAgentDefinition = serde_json::from_value(json!({
                "company_id":company(),"agent_id":Uuid::from_u128(1),"key":"mail-preparer",
                "instructions":"Write a plain-text reply.","native_permissions":crate::domain::local_agents::LocalPermissions::default(),
                "tools":[],"skills":[],
                "model":ModelSettings{provider:TypeName::parse("test").unwrap(),model:"sample".into(),max_output_tokens:1000},
            })).unwrap();
            facts.agents.push(AgentReference {
                company_id: company(),
                agent_id: definition.agent_id,
                key: definition.key.clone(),
                uses: vec![],
            });
            sample.agents.push(definition);
        }
        let bundle = build(&fixture["source"], facts, vec![]);
        let report = super::super::execute(
            PreparedSample::new(bundle.clone(), sample.clone(), vec![]).unwrap(),
        )
        .unwrap();
        complete(&report);
        assert_eq!(report.effects.len(), names.len());
        if names.contains(&"search_threads") {
            assert_eq!(
                report.effects[0].input["arguments"],
                json!({
                    "query":"subject:Thursday","pageSize":10,
                    "includeTrash":false,"view":"THREAD_VIEW_MINIMAL"
                })
            );
        }
        if names.contains(&"create_draft") {
            assert_eq!(
                report.effects[1].input["arguments"],
                json!({
                    "replyToMessageId":"B","to":["ben@example.test"],"subject":"Re: Selected","body":"Thursday works for me."
                })
            );
            assert_eq!(
                report.output,
                Some(json!({"draft_id":"draft-1","thread_id":"T"}))
            );
        }
        sample.scripts.clear();
        let report =
            super::super::execute(PreparedSample::new(bundle, sample, vec![]).unwrap()).unwrap();
        assert_eq!(report.status, SampleStatus::Stopped);
    }
}

#[test]
fn calendar_mcp_availability_and_booking_samples_use_sealed_effects() {
    use crate::application::{
        agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy},
        workflow::{gmail::PublishedTool, publication::ToolSnapshot, registry::ToolContract},
    };
    use crate::domain::{
        integrations::AppId,
        workflow::{ResourceName, TypeName},
    };
    for (sample, app, writes, reads) in [
        (
            include_str!("../../../../samples/calendar-mcp-list.json"),
            "calendar_mcp-read_only",
            0,
            1,
        ),
        (
            include_str!("../../../../samples/calendar-mcp-availability.json"),
            "calendar_mcp-read_only",
            0,
            1,
        ),
        (
            include_str!("../../../../samples/calendar-mcp-create-event.json"),
            "calendar_mcp-create_event",
            1,
            2,
        ),
        (
            include_str!("../../../../samples/gmail-mcp-scheduling-reply.json"),
            "calendar_mcp-read_only",
            1,
            2,
        ),
    ] {
        let fixture: Value = serde_json::from_str(sample).unwrap();
        let mut facts = DependencySnapshots::default();
        for (name, entry) in fixture["reviewed_tools"].as_object().unwrap() {
            let (app, slot) = if matches!(name.as_str(), "get_message" | "create_draft") {
                ("gmail_mcp-reply_draft", "mail")
            } else {
                (app, "calendar")
            };
            let name = TypeName::parse(name).unwrap();
            let slot = ResourceName::parse(slot).unwrap();
            let effect = if matches!(name.as_str(), "create_event" | "create_draft") {
                ActionEffect::Write
            } else {
                ActionEffect::Read
            };
            facts.tools.push(ToolSnapshot {
                company_id: company(),
                workflow: None,
                contract: ToolContract {
                    name: name.clone(),
                    connection: Some(slot.clone()),
                    input_schema: entry["input_schema"].clone(),
                    output_schema: entry["output_schema"].clone(),
                },
                policy: ApprovedActionPolicy {
                    capability: TypeName::parse(format!("mcp.{name}")).unwrap(),
                    policy_revision: 1,
                    effect,
                    recovery: ActionRecovery::Reconcile,
                },
            });
            facts.google_tools.push(PublishedTool {
                app: AppId::parse(app).unwrap(),
                slot,
                name,
            });
        }
        let bundle = build(&fixture["source"], facts, vec![]);
        let mut sample: SampleRequest = serde_json::from_value(fixture["sample"].clone()).unwrap();
        let report = super::super::execute(
            PreparedSample::new(bundle.clone(), sample.clone(), vec![]).unwrap(),
        )
        .unwrap();
        complete(&report);
        assert_eq!(report.usage.model_calls, 0);
        assert_eq!(
            report
                .effects
                .iter()
                .filter(|effect| effect.kind == SampleEffectKind::FixtureRead)
                .count(),
            reads
        );
        assert_eq!(
            report
                .effects
                .iter()
                .filter(|effect| effect.kind == SampleEffectKind::InterceptedWrite)
                .count(),
            writes
        );
        let args = &fixture["sample"]["input"]["arguments"];
        let calendar_call = |tool: &str, arguments: &Value| json!({"connection":"calendar","tool":tool,"arguments":arguments});
        let effect_inputs = report
            .effects
            .iter()
            .map(|effect| effect.input.clone())
            .collect::<Vec<_>>();
        let output = report.output.as_ref().unwrap();
        match fixture["title"].as_str().unwrap() {
            "calendar-mcp-list" => {
                assert_eq!(effect_inputs, [calendar_call("list_events", args)]);
                let listed =
                    crate::application::integrations::calendar::list_result(output, args).unwrap();
                assert_eq!(listed["events"][0]["id"], "event-1");
                assert_eq!(
                    listed["events"][0]["range"][1]["local"],
                    "2027-01-12T10:30:00"
                );
                assert_eq!(listed["next_page_token"], "continue-page");
            }
            "calendar-mcp-availability" => {
                assert_eq!(effect_inputs, [calendar_call("suggest_time", args)]);
                assert_eq!(
                    output["_meta"]["openbot/calendarAvailability"],
                    json!({
                        "status":"verified", "time_zone":"Europe/Berlin",
                        "slots":[{"start":"2027-01-12T10:00:00","end":"2027-01-12T10:30:00"}]
                    })
                );
            }
            "calendar-mcp-create-event" => {
                assert_eq!(report.effects[1].operation.as_str(), "suggest_time");
                assert_eq!(effect_inputs[0], calendar_call("suggest_time", args));
                assert_eq!(effect_inputs[1], *args);
                assert_eq!(effect_inputs[2]["connection"], "calendar");
                assert_eq!(effect_inputs[2]["tool"], "create_event");
                assert_eq!(
                    effect_inputs[2]["arguments"],
                    fixture["sample"]["input"]["event"]
                );
                assert_eq!(output["_meta"]["openbot/calendarEvent"]["id"], "event-1");
                for mismatch in [false, true] {
                    let mut rejected = sample.clone();
                    let result = &mut rejected.scripts[1].responses[0].output;
                    if mismatch {
                        result["_meta"]["openbot/conditionalCheck"]["arguments"]["durationMinutes"] =
                            json!(15);
                    } else {
                        result["_meta"]
                            .as_object_mut()
                            .unwrap()
                            .remove("openbot/conditionalCheck");
                    }
                    let stopped = super::super::execute(
                        PreparedSample::new(bundle.clone(), rejected, vec![]).unwrap(),
                    )
                    .unwrap();
                    assert_eq!(stopped.status, SampleStatus::Stopped);
                    assert_eq!(stopped.effects.len(), 1);
                    assert_eq!(stopped.effects[0].kind, SampleEffectKind::FixtureRead);
                }
            }
            "gmail-mcp-scheduling-reply" => {
                assert_eq!(
                    effect_inputs[0],
                    json!({
                        "connection":"mail","tool":"get_message",
                        "arguments":{"messageId":"B","messageFormat":"PLAIN_TEXT"}
                    })
                );
                assert_eq!(effect_inputs[1], calendar_call("suggest_time", args));
                assert_eq!(effect_inputs[2]["connection"], "mail");
                assert_eq!(effect_inputs[2]["tool"], "create_draft");
                assert_eq!(
                    effect_inputs[2]["arguments"],
                    json!({
                        "replyToMessageId":"B","to":["ben@example.test"],"subject":"Re: Selected",
                        "body":"I can suggest these times (Europe/Berlin) for our meeting:\n- 2027-01-12T10:00:00 to 2027-01-12T10:30:00",
                    })
                );
                assert_eq!(output, &json!({"draft_id":"draft-1","thread_id":"T"}));
                let receipt = &report.effects[2].output;
                assert_eq!(
                    receipt,
                    &fixture["sample"]["scripts"][2]["responses"][0]["output"]
                );
                assert_eq!(output["draft_id"], receipt["structuredContent"]["id"]);
                assert_eq!(
                    output["thread_id"],
                    receipt["structuredContent"]["threadId"]
                );
            }
            title => panic!("missing assertions for {title}"),
        }
        sample.scripts.clear();
        let stopped =
            super::super::execute(PreparedSample::new(bundle, sample, vec![]).unwrap()).unwrap();
        assert_eq!(stopped.status, SampleStatus::Stopped);
        assert!(stopped.effects.is_empty());
    }
}
