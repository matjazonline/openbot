use super::*;
use crate::adapters::workflow_source::decode;
use crate::domain::workflow::Context;
use uuid::Uuid;

#[test]
fn meta_workflow_sources_compile_with_their_declared_child_contracts() {
    let names = [
        "meta-w1-scan",
        "meta-w1-existing-hooks",
        "meta-w1-idea-generation",
        "meta-w1-idea-generation-profit",
        "meta-w2-inspect-idea",
        "meta-w2-write-variants",
        "meta-w2-prepare-idea",
        "meta-w2-generate-variants",
        "meta-w3-file-variant",
        "meta-w3-file-page",
        "meta-w3-scheduled-pickup",
        "meta-w4-review-verdict",
    ];
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
    let uuid = |v: &Value| Uuid::parse_str(v.as_str().unwrap()).unwrap();
    let sources: Vec<(&str, Value)> = names
        .into_iter()
        .map(|name| {
            let file = std::fs::read(samples.join(format!("{name}.json"))).unwrap();
            let sample: Value = serde_json::from_slice(&file).unwrap();
            (name, sample["source"].clone())
        })
        .collect();
    let dependencies = sources
        .iter()
        .map(|(_, source)| {
            let children = source["steps"]
                .as_object()
                .unwrap()
                .values()
                .filter_map(|step| {
                    step.get("child_workflow_id")
                        .map(|id| WorkflowId::new(uuid(id)))
                })
                .collect();
            (WorkflowId::new(uuid(&source["workflow_id"])), children)
        })
        .collect();
    let mut failures = Vec::new();
    for (name, source) in &sources {
        let mut tools = BTreeMap::new();
        let mut children = BTreeMap::new();
        for step in source["steps"].as_object().unwrap().values() {
            if let Some(child) = step.get("child_workflow_id") {
                let version = VersionId::new(uuid(&step["child_version_id"]));
                let (_, saved) = sources
                    .iter()
                    .find(|(_, candidate)| &candidate["workflow_id"] == child)
                    .unwrap();
                children.entry(version).or_insert_with(|| ChildContract {
                    workflow_id: WorkflowId::new(uuid(child)),
                    version_id: version,
                    input_schema: saved["input_schema"].clone(),
                    output_schema: saved["output_schema"].clone(),
                    parameter_schema: saved["parameter_schema"].clone(),
                    resources: compiler::parse_workflow(
                        &decode(&saved.to_string()).unwrap(),
                        version,
                    )
                    .unwrap()
                    .definition
                    .resources,
                });
            } else if step["type"] == "mcp.call" {
                let name = step["with"]["tool"]["literal"].as_str().unwrap();
                let connection = step["with"]["connection"]["literal"].as_str().unwrap();
                tools
                    .entry((connection, name))
                    .or_insert_with(|| ToolContract {
                        name: TypeName::parse(name).unwrap(),
                        connection: Some(ResourceName::parse(connection).unwrap()),
                        input_schema: json!({"type":"object"}),
                        output_schema: json!({"type":"object"}),
                    });
            }
        }
        let facts = CatalogueFacts {
            tools: tools.into_values().collect(),
            children: children.into_values().collect(),
            ..Default::default()
        };
        if let Err(error) = compile(
            decode(&source.to_string()).unwrap(),
            VersionId::new(Uuid::new_v4()),
            &facts,
            &dependencies,
        ) {
            failures.push(format!(
                "{name}: {} {} {}",
                error.code, error.field_path, error.message
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
pub(super) fn compile_example(example: &AuthoringExample) -> Result<CompiledWorkflow, Diagnostic> {
    compile(
        decode(&example.source)?,
        VersionId::new(Uuid::nil()),
        &example.facts,
        &example.dependencies,
    )
}
pub(super) fn changed(example: &mut AuthoringExample, edit: impl FnOnce(&mut Value)) {
    let mut source: Value = serde_json::from_str(&example.source).unwrap();
    edit(&mut source);
    example.source = source.to_string();
}
pub(super) fn step() -> StepId {
    StepId::parse("start").unwrap()
}
pub(super) fn context<'a>(
    input: &'a Value,
    params: &'a Value,
    outputs: &'a BTreeMap<StepId, Value>,
    _run: &'a Value,
) -> Context<'a> {
    Context {
        input,
        params,
        step_outputs: outputs,
        run: crate::domain::workflow::RunMetadata {
            binding: None,
            run_id: crate::domain::workflow::RunId::new(Uuid::nil()),
            parent_run_id: None,
            deadline: None,
        },
    }
}
#[test]
fn workflow_registry_exact_catalogue_and_help_examples_compile() {
    let expected = "agent.run ai.classify channel.deny channel.hand_off channel.no_reply context.history context.meeting data.map data.url decision.agent decision.human decision.rule flow.repeat gmail.reply http.request integration.request_connect integration.request_secret jev.evaluate learning.apply learning.gather local_agent.run mcp.call memory.load memory.save message.ask message.reply message.send tool.call wait.event wait.timer watch.skip_item workflow.call";
    assert_eq!(
        TYPES.iter().copied().collect::<BTreeSet<_>>(),
        expected.split_whitespace().collect()
    );
    assert_eq!(TYPES.len(), 31);
    assert_eq!(TYPES.iter().collect::<BTreeSet<_>>().len(), 31);
    for name in TYPES {
        let example = example(name).unwrap();
        let compiled = compile_example(&example).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let help = authoring_help(
            decode(&example.source).unwrap(),
            VersionId::new(Uuid::nil()),
            &step(),
            &example.facts,
            &example.dependencies,
        )
        .unwrap();
        assert_eq!(help.type_name.as_str(), name);
        // 06-D6, 07-D1, p09: every kind executes except memory (out of this release), and the
        // editor's catalogue reference shows these notes to authors.
        assert!(!help.notes.contains("Execution unavailable"), "{name}");
        assert!(
            !help.notes.contains("Not available in this release"),
            "{name}"
        );
        assert_eq!(
            help.notes.contains("memory.not_enabled"),
            name.starts_with("memory."),
            "{name}"
        );
        if name.starts_with("message.") {
            if name == "message.ask" {
                assert!(help.notes.contains("sole respondent"));
                assert!(help.notes.contains("human reply"));
            } else {
                assert!(
                    help.notes.contains(&format!(
                        "at most {MAX_MESSAGE_DESTINATIONS} scoped destinations"
                    )),
                    "{name}"
                );
            }
        }
        assert!(help.input_schema.is_object());
        assert!(help.constraints["recovery"].is_string());
        assert!(
            help.constraints["frozen_inputs_required"]
                .as_bool()
                .unwrap()
        );
        assert_eq!(help.example, example.source);
        assert!(
            compiled.representation()["descriptors"]["start"]["registration"]["revision"]
                .is_string()
        );
        let input = json!({});
        let params = json!({});
        let run = json!({"id":"run","parent_id":null});
        let outputs = BTreeMap::new();
        compiled
            .prepare_step_inputs(&step(), &context(&input, &params, &outputs, &run))
            .unwrap();
        assert!(
            compiled
                .validate_step_output(&step(), &Value::Null)
                .is_err(),
            "{name}"
        );
    }
}
#[test]
fn workflow_registry_every_type_rejects_missing_invalid_and_unknown_fields() {
    for name in TYPES {
        let original = example(name).unwrap();
        let help = authoring_help(
            decode(&original.source).unwrap(),
            VersionId::new(Uuid::nil()),
            &step(),
            &original.facts,
            &original.dependencies,
        )
        .unwrap();
        let required = help.input_schema["required"].as_array().unwrap();
        for field in required {
            let field = field.as_str().unwrap();
            let mut example = example(name).unwrap();
            changed(&mut example, |v| {
                v["steps"]["start"]["with"]
                    .as_object_mut()
                    .unwrap()
                    .remove(field);
            });
            assert!(compile_example(&example).is_err(), "missing {name}.{field}");
        }
        for edit in 0..3 {
            let mut example = example(name).unwrap();
            changed(&mut example, |v| match edit {
                0 => {
                    v["steps"]["start"]["unknown"] = json!(true);
                }
                1 => {
                    v["steps"]["start"]["with"]["unknown"] = json!({"literal":true});
                }
                _ => {
                    let fields = v["steps"]["start"]["with"].as_object_mut().unwrap();
                    for binding in fields.values_mut() {
                        *binding = json!({"literal":null});
                    }
                }
            });
            assert!(
                compile_example(&example).is_err(),
                "invalid {name} edit {edit}"
            );
        }
    }
}

#[test]
fn workflow_registry_agent_action_approval_uses_shared_static_policy() {
    let mut sample = example("agent.run").unwrap();
    changed(&mut sample, |source| {
        source["steps"]["start"]["with"]["approval"] = json!({"literal":{
            "reviewers":[{"kind":"principal","id":Uuid::new_v4()}],
            "deadline":"2099-01-01T00:00:00Z"}});
    });
    compile_example(&sample).unwrap();
    changed(&mut sample, |source| {
        source["steps"]["start"]["with"]["approval"] = json!({"ref":"/input/approval"});
    });
    assert_eq!(
        compile_example(&sample).err().unwrap().code,
        "registry.static_reviewers"
    );
}

/// 06-D6 A: `context.load` is gone (no alias) and `context.history` takes only `max_tokens`.
#[test]
fn workflow_registry_context_history_replaces_context_load() {
    let mut renamed = example("context.history").unwrap();
    changed(&mut renamed, |source| {
        source["steps"]["start"]["type"] = json!("context.load");
    });
    assert!(compile_example(&renamed).is_err());
    let mut sources = example("context.history").unwrap();
    changed(&mut sources, |source| {
        source["steps"]["start"]["with"]["sources"] = json!({"literal":["conversation"]});
    });
    assert!(compile_example(&sources).is_err());
    let mut limit = example("context.history").unwrap();
    changed(&mut limit, |source| {
        source["steps"]["start"]["with"]["max_tokens"] = json!({"literal":131_073});
    });
    assert!(compile_example(&limit).is_err());
    assert!(compile_example(&example("context.history").unwrap()).is_ok());
}
#[test]
fn doop_agent_mcp_error_policy_requires_an_explicit_literal_enum() {
    for value in [json!("observe"), json!("fail_step")] {
        let mut sample = example("agent.run").unwrap();
        changed(&mut sample, |v| {
            v["steps"]["start"]["with"]["mcp_error_policy"] = json!({"literal":value})
        });
        compile_example(&sample).unwrap();
    }
    for binding in [
        json!({"ref":"/params/policy"}),
        json!({"ref":"/input/policy"}),
        json!({"literal":true}),
        json!({"literal":"ignore"}),
    ] {
        let mut sample = example("agent.run").unwrap();
        changed(&mut sample, |v| {
            v["steps"]["start"]["with"]["mcp_error_policy"] = binding
        });
        assert!(compile_example(&sample).is_err());
    }
}
