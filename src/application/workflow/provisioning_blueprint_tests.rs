use super::*;
use crate::application::blueprint::operation::{Refusal, RefusalCode};

fn preview(operations: Vec<Value>) -> Preview {
    Preview {
        plan_digest: Some("p".into()),
        document_digest: "d".into(),
        operations,
        skipped: Vec::new(),
        refusals: Vec::new(),
        truncated: false,
        cost: 3,
        max_cost: 384,
        principals: Default::default(),
    }
}

#[test]
fn blueprint_tool_plan_result_gives_long_texts_as_byte_counts() {
    let long = "x".repeat(MAX_PLANNED_TEXT_BYTES + 1);
    let result = plan_result(preview(vec![
        json!({"op": "update_agent", "prompt": {"before": "short", "after": long}}),
    ]))
    .unwrap();
    assert_eq!(
        result["operations"][0]["prompt"],
        json!({"before": "short", "after": {"bytes": MAX_PLANNED_TEXT_BYTES + 1}})
    );
    assert_eq!(result["truncated"], json!(false));
    assert_eq!(result["plan_digest"], json!("p"));
}

#[test]
fn blueprint_tool_plan_result_stays_within_the_listing_bound() {
    let operation = json!({"op": "add_member", "unit": "u".repeat(200)});
    let operations = vec![operation; 2_000];
    let result = plan_result(preview(operations)).unwrap();
    let bytes = serde_json::to_vec(&result).unwrap().len();
    assert!(bytes <= crate::application::workflow::provisioning::MAX_LISTING_BYTES);
    assert_eq!(result["truncated"], json!(true));
    assert!(!result["operations"].as_array().unwrap().is_empty());
}

#[test]
fn blueprint_tool_read_result_names_child_units_when_too_large() {
    let document = json!({"text": "x".repeat(MAX_BLUEPRINT_RESULT_BYTES)});
    let result = read_result(document, json!({}), vec!["sales".into(), "support".into()]).unwrap();
    assert_eq!(result["too_large"]["units"], json!(["sales", "support"]));
    let small = read_result(json!({"version": 1}), json!({"models": []}), Vec::new()).unwrap();
    assert_eq!(small["document"], json!({"version": 1}));
}

#[test]
fn blueprint_tool_refusals_keep_their_code_and_other_errors_propagate() {
    let refused = refusal_error(AppError::BadRequest(
        "blueprint.invalid: units[0]: bad".into(),
    ))
    .unwrap();
    assert_eq!(refused["error"]["code"], json!("blueprint.invalid"));
    assert_eq!(refused["error"]["message"], json!("units[0]: bad"));
    assert!(refusal_error(AppError::BadRequest("Invalid request".into())).is_err());
    assert!(refusal_error(AppError::Internal("db".into())).is_err());
}

#[test]
fn blueprint_tool_results_match_their_output_schemas() {
    use crate::application::workflow::compiler::{Schema, SourceSpan};
    use crate::application::workflow::provisioning::{ProvisioningKind, provisioning_tool_schemas};
    let span = SourceSpan {
        start: 0,
        end: 0,
        line: 1,
        column: 1,
    };
    let valid = |kind: ProvisioningKind, value: &Value| {
        let (_, output) = provisioning_tool_schemas(kind);
        Schema::compile(output, "/output", span)
            .and_then(|schema| schema.validate(value, "/output", span))
            .is_ok()
    };
    let refusals = crate::application::blueprint::operation::Refusals {
        list: vec![Refusal {
            code: RefusalCode::SelfChange,
            path: "units[0]".into(),
            message: "no".into(),
        }],
        truncated: false,
    };
    let cases = [
        (
            ProvisioningKind::PlanBlueprint,
            plan_result(preview(vec![json!({"op": "create_unit"})])).unwrap(),
        ),
        (
            ProvisioningKind::ReadUnitBlueprint,
            read_result(json!({}), json!({}), Vec::new()).unwrap(),
        ),
        (
            ProvisioningKind::ApplyBlueprint,
            apply_result(Err(ApplyRefusal::Refused(refusals))).unwrap(),
        ),
        (
            ProvisioningKind::ApplyBlueprint,
            apply_result(Err(ApplyRefusal::Stale {
                plan_digest: "q".into(),
            }))
            .unwrap(),
        ),
        (
            ProvisioningKind::ApplyBlueprint,
            approval_rejected("add a budget"),
        ),
        (ProvisioningKind::ApplyBlueprint, approval_unavailable()),
        (
            ProvisioningKind::ApplyBlueprint,
            apply_result(Ok(Application {
                id: uuid::Uuid::new_v4(),
                operations: Vec::new(),
                replayed: false,
            }))
            .unwrap(),
        ),
    ];
    for (kind, value) in cases {
        assert!(valid(kind, &value), "{kind:?}: {value}");
    }
}
