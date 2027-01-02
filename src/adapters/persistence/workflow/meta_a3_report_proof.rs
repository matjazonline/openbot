use super::*;
use std::path::Path;

pub(super) async fn hold_before_admission(
    p: &PostgresPersistence,
    directory: &Path,
    company: CompanyId,
    enrollment: &enrollment_charge::Enrollment,
) {
    let enrollment_debit = Box::pin(enrollment.verify_before_hold(p)).await;
    std::fs::write(directory.join("r52-capture-active"), b"OK").unwrap();
    let receipt_path = directory.join("r52-capture-control.json");
    let cutoff = tokio::time::Instant::now() + Duration::from_secs(700);
    let received = a3_receive_by(cutoff, async {
        loop {
            match std::fs::read(&receipt_path) {
                Ok(bytes) => break bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("R52 capture diagnostic: {error}"),
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("native same-input capture diagnostic did not finish");
    let received: Value = serde_json::from_slice(&received).unwrap();
    assert_eq!(received["state"], "verified");
    let counts = Box::pin(enrollment.verify_no_work(p)).await;
    a3_peer_json(
        directory,
        "r52-capture-openbot.json",
        &json!({
            "company":company.as_uuid(), "admitted":counts.0,"jobs":counts.1,
            "worker_debits":counts.2,"request_uses":counts.3,
        "other_debits":counts.4,"enrollment_debit":enrollment_debit,
        }),
    );
    std::fs::write(directory.join("complete"), b"OK").unwrap();
}

#[derive(sqlx::FromRow)]
struct Execution {
    id: Uuid,
    step_id: String,
    frozen_inputs: Option<Value>,
    committed_output: Option<Value>,
    route_target: Option<String>,
    committed_route: Option<String>,
    frozen_choice: Option<String>,
    successor_execution_id: Option<Uuid>,
    scope: Value,
    financial_id: Uuid,
    scheduled: String,
}

impl Execution {
    fn data(&self) -> &Value {
        &self.committed_output.as_ref().unwrap()["structuredContent"]["data"]
    }

    fn routes_to(&self, next: &Self) {
        assert_eq!(self.route_target.as_deref(), Some(next.step_id.as_str()));
        assert_eq!(self.successor_execution_id, Some(next.id));
    }
}

pub(super) struct Report {
    fields: Value,
}

pub(super) async fn committed_report(
    p: &PostgresPersistence,
    directory: &Path,
    company: CompanyId,
    root: RunId,
    peer: &Value,
    rank: bool,
) -> Report {
    let executions: Vec<Execution> = sqlx::query_as(
        "SELECT e.id,e.step_id,e.frozen_inputs,e.committed_output,e.route_target,e.successor_execution_id,
                e.committed_route,e.frozen_choice,
                f.scope,f.id AS financial_id,(r.input->>'scheduled_for') AS scheduled
         FROM workflow_runs r
         JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
         JOIN workflow_meta_financial_scopes f ON (f.company_id,f.id)=(r.company_id,r.meta_financial_scope)
         WHERE (r.company_id,r.id)=($1,$2)
           AND e.step_id=ANY(ARRAY['winners','winner_evidence','rank_1','rank_2','rank_3','ranked_winner','rank_eligible','performance','model'])
         ORDER BY e.activation"
    ).bind(company.as_uuid()).bind(root.as_uuid()).fetch_all(p.pool()).await.unwrap();
    let step = |name| {
        let mut found = executions.iter().filter(|e| e.step_id == name);
        let row = found.next().unwrap_or_else(|| {
            panic!("R52 required committed report route is missing step {name}")
        });
        assert!(found.next().is_none(), "R52 repeated {name} execution");
        row
    };
    let winners = winner_inputs(step("winners").data());
    let performance = step("performance");
    performance.routes_to(step("model"));
    assert!(step("model").committed_output.is_none() && step("model").frozen_inputs.is_none());
    let idea: Uuid = serde_json::from_value(peer["report_idea"].clone()).unwrap();
    let listing: Uuid = serde_json::from_value(peer["expected_listing"].clone()).unwrap();
    let variant = select_rank(winners.len());
    let choice = step("winner_evidence");
    let winner = if rank {
        assert_eq!(executions.len(), 7);
        let action = step(variant.expect("required rank has no current results"));
        choice.routes_to(action);
        let mapped = step("ranked_winner");
        action.routes_to(mapped);
        let eligible = step("rank_eligible");
        mapped.routes_to(eligible);
        eligible.routes_to(performance);
        assert_eq!(eligible.frozen_choice.as_deref(), Some("current"));
        assert_eq!(eligible.committed_route.as_deref(), Some("choice:current"));
        let wire = verify_wire(
            directory,
            company,
            action,
            "rank_idea_profit",
            listing,
            &winners,
        );
        assert_eq!(wire["data"]["ranked"][0]["idea"], json!(idea));
        assert_eq!(wire["data"]["ranked"][0].get("reason"), Some(&Value::Null));
        assert_eq!(
            mapped.committed_output,
            Some(json!({"id":idea,"reason":null}))
        );
        Some(
            json!({"execution":action.id,"step":action.step_id,"candidate_ideas":winners,
            "ranked_winner":mapped.committed_output,"choice":"current"}),
        )
    } else {
        assert_eq!(executions.len(), 4);
        assert_eq!(winners.first(), Some(&idea));
        choice.routes_to(performance);
        assert_eq!(choice.frozen_choice.as_deref(), Some("winner"));
        assert_eq!(choice.committed_route.as_deref(), Some("choice:winner"));
        None
    };
    let wire = verify_wire(
        directory,
        company,
        performance,
        "get_performance",
        listing,
        &[idea],
    );
    let fields = model_fields(&wire["data"], idea);
    a3_peer_json(
        directory,
        "r52-committed-report.json",
        &json!({
            "root":root.as_uuid(),"financial_scope":performance.financial_id,"idea":idea,
            "listing":listing,"rank":winner,"performance":performance.id,"model":step("model").id,
            "fields":fields,
        }),
    );
    Report { fields }
}

fn winner_inputs(data: &Value) -> Vec<Uuid> {
    data["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| serde_json::from_value(item["id"].clone()).unwrap())
        .collect()
}

fn select_rank(winners: usize) -> Option<&'static str> {
    match winners {
        0 => None,
        1 => Some("rank_1"),
        2 => Some("rank_2"),
        3 => Some("rank_3"),
        _ => panic!("winner references exceeded the authored limit"),
    }
}

fn verify_wire(
    directory: &Path,
    company: CompanyId,
    source: &Execution,
    method: &str,
    listing: Uuid,
    expected_ideas: &[Uuid],
) -> Value {
    let wire: Value = serde_json::from_slice(
        &std::fs::read(directory.join(format!("r52-native-worker-{method}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(wire["status"], 200);
    assert_eq!(wire["method"], method);
    assert_eq!(wire["rpc_error"], false);
    assert_eq!(wire["tool_error"], false);
    assert_eq!(wire["authority_matches"], true);
    assert_eq!(wire["capture_current"], true);
    assert_eq!(wire["scope"]["company"], json!(company.as_uuid()));
    for key in ["installation", "native", "site", "audience"] {
        assert_eq!(wire["scope"][key], source.scope[key]);
    }
    let expected_request = json!({
        "ideas":expected_ideas, "reference_listing_id":listing, "occurrence":source.scheduled,
        "group_by":"idea", "basis":"click_time",
    });
    assert_eq!(wire["listing"], json!(listing));
    assert_eq!(wire["request"], expected_request);
    assert_eq!(
        source.frozen_inputs.as_ref().unwrap()["arguments"],
        expected_request
    );
    assert_eq!(source.frozen_inputs.as_ref().unwrap()["tool"], method);
    assert_eq!(wire["data"], *source.data());
    assert_eq!(wire["data"]["window"]["until"], wire["expected_until"]);
    let window = &wire["data"]["window"];
    let from: chrono::NaiveDate = serde_json::from_value(window["from"].clone()).unwrap();
    let until: chrono::NaiveDate = serde_json::from_value(window["until"].clone()).unwrap();
    assert_eq!((until - from).num_days(), 60);
    wire
}

fn model_fields(data: &Value, idea: Uuid) -> Value {
    let item = &data["items"][0];
    assert_eq!(data["items"].as_array().unwrap().len(), 1);
    assert_eq!(item["idea"], json!(idea));
    assert_eq!(item["complete"], true);
    assert_eq!(item.get("reason"), Some(&Value::Null));
    json!({"winner_id":item["idea"],"winner_complete":item["complete"],
        "winner_capture_reason":item["reason"],"winner_window":data["window"],
        "winner_spend_minor":item["spend_minor"],"winner_paid_orders":item["paid_orders"],
        "winner_net_revenue_minor":item["net_revenue_minor"],
    })
}

pub(super) fn model_report(request: &Value, expected: &Report, directory: &Path, root: RunId) {
    let messages = request["messages"].as_array().unwrap();
    let mut contexts = messages
        .iter()
        .filter(|msg| msg["role"] == "user")
        .filter_map(|msg| msg["content"].as_str())
        .filter_map(|text| text.split_once("<context>\n"))
        .filter_map(|(_, text)| text.split_once("\n</context>"));
    let (context, _) = contexts
        .next()
        .expect("actual provider input must contain its untrusted context");
    assert!(contexts.next().is_none());
    let value: Value = serde_json::from_str(context).unwrap();
    for (field, expected) in expected.fields.as_object().unwrap() {
        assert_eq!(
            value.get(field),
            Some(expected),
            "R52 provider context field {field}"
        );
    }
    a3_peer_json(
        directory,
        "r52-model-report.json",
        &json!({"root":root.as_uuid(),"fields":expected.fields}),
    );
}

#[test]
fn r52_winner_count_selects_exactly_one_authored_rank_or_none() {
    use crate::domain::workflow::{Context, ContextLimits, Routes, RunMetadata, TransitionTarget};
    use crate::{adapters::workflow_source, application::workflow::compiler::parse_workflow};

    let asset: Value = serde_json::from_slice(include_bytes!(
        "../../../../samples/meta-w1-idea-generation-profit.json"
    ))
    .unwrap();
    let decoded = workflow_source::decode(&asset["source"].to_string()).unwrap();
    let graph = parse_workflow(&decoded, VersionId::new(Uuid::new_v4())).unwrap();
    fn id(name: &str) -> StepId {
        StepId::parse(name).unwrap()
    }
    let resolve = |step: &str, step_outputs: &BTreeMap<StepId, Value>| {
        let step = id(step);
        let empty = json!({});
        let context = Context {
            input: &empty,
            params: &empty,
            step_outputs,
            run: RunMetadata {
                binding: None,
                run_id: RunId::new(Uuid::new_v4()),
                parent_run_id: None,
                deadline: None,
            },
        };
        let selected = graph.rules[&step]
            .decide(&context, ContextLimits::default())
            .unwrap();
        let Routes::Choices(routes) = &graph.definition.steps[&step].routes else {
            panic!("expected authored choices")
        };
        routes
            .iter()
            .find(|(choice, _)| *choice == selected)
            .unwrap()
            .1
            .clone()
    };
    for count in 0..=3 {
        let items: Vec<Value> = (0..count).map(|_| json!({"id":Uuid::new_v4()})).collect();
        let outputs = BTreeMap::from([(
            id("winners"),
            json!({"structuredContent":{"data":{"items":items}}}),
        )]);
        assert_eq!(
            resolve("winner_evidence", &outputs),
            TransitionTarget::Step(id(select_rank(count).unwrap_or("model")))
        );
    }
    let winner = Uuid::new_v4();
    for (winner, reason, step) in [
        (winner, Value::Null, "performance"),
        (winner, json!("capture_incomplete"), "model"),
        (Uuid::nil(), Value::Null, "model"),
    ] {
        let outputs = BTreeMap::from([(id("ranked_winner"), json!({"id":winner,"reason":reason}))]);
        assert_eq!(
            resolve("rank_eligible", &outputs),
            TransitionTarget::Step(id(step))
        );
    }
    assert!(std::panic::catch_unwind(|| select_rank(4)).is_err());
}

#[test]
fn r52_unavailable_report_does_not_qualify_model_inputs() {
    let idea = Uuid::new_v4();
    let mut report =
        json!({"items":[{"idea":idea,"complete":false,"reason":"capture_incomplete"}]});
    assert!(std::panic::catch_unwind(|| model_fields(&report, idea)).is_err());
    report["items"][0]["complete"] = json!(true);
    assert!(std::panic::catch_unwind(|| model_fields(&report, idea)).is_err());
    report["items"][0]["reason"] = Value::Null;
    report["items"][0]["idea"] = json!(Uuid::new_v4());
    assert!(std::panic::catch_unwind(|| model_fields(&report, idea)).is_err());
}
