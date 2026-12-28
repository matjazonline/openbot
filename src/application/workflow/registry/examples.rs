use super::*;
use uuid::Uuid;

/// A complete v1 source and the explicit illustrative contracts it requires.
/// Resource declarations/facts here are examples, never authorization grants.
pub struct AuthoringExample {
    pub source: String,
    pub facts: CatalogueFacts,
    pub dependencies: BTreeMap<WorkflowId, BTreeSet<WorkflowId>>,
}
pub fn example(name: &str) -> Option<AuthoringExample> {
    if !TYPES.contains(&name) {
        return None;
    }
    let workflow = WorkflowId::new(Uuid::from_u128(1));
    let child = WorkflowId::new(Uuid::from_u128(2));
    let version = VersionId::new(Uuid::from_u128(3));
    let mut facts = CatalogueFacts::default();
    let mut dependencies = BTreeMap::from([(workflow, BTreeSet::new())]);
    let mut resources = json!([]);
    let mut step = json!({"type":name,"with":{},"routes":{"success":"$end"}});
    let values = values(name);
    for (field, value) in values.as_object().expect("example fields") {
        step["with"][field] = json!({"literal":value});
    }
    if name.starts_with("decision.") {
        step["routes"] = json!({"choices":{"continue":"$end","revise":"$end"}});
    }
    if name == "decision.rule" {
        step["rule"] =
            json!({"cases":[{"when":{"literal":true},"choice":"continue"}],"default":"revise"});
    }
    if name == "jev.evaluate" {
        resources = json!([{"slot":"service","kind":"typesafe"}]);
    }
    if ["http.request", "mcp.call"].contains(&name) {
        resources =
            json!([{"slot":"service","kind":if name == "http.request" { "http" } else { "mcp" }}]);
    }
    if ["tool.call", "mcp.call"].contains(&name) {
        facts.tools.push(ToolContract {
            name: TypeName::parse("lookup").expect("example name"),
            connection: if name == "mcp.call" {
                Some(ResourceName::parse("service").expect("example slot"))
            } else {
                None
            },
            input_schema: object(json!({"key":text(128)}), &["key"]),
            output_schema: object(json!({"result":text(128)}), &["result"]),
        });
    }
    if ["workflow.call", "flow.repeat"].contains(&name) {
        step["child_workflow_id"] = json!(child.to_string());
        step["child_version_id"] = json!(version.to_string());
        if name == "flow.repeat" {
            step["max_iterations"] = json!(3);
            step["repeat"] = json!({
                "next_input": {"object": {"text": {"ref": "/steps/start/output/result"}}},
                "exit_when": {"ne": [{"ref": "/steps/start/output/result"}, {"literal": "revise"}]}
            });
            step["routes"] = json!({"choices": {"done": "$end", "exhausted": "$end"}});
        }
        facts.children.push(ChildContract {
            workflow_id: child,
            version_id: version,
            input_schema: object(json!({"text":text(128)}), &["text"]),
            output_schema: text(128),
            parameter_schema: json!(true),
            resources: Vec::new(),
        });
        dependencies.insert(workflow, BTreeSet::from([child]));
        dependencies.insert(child, BTreeSet::new());
    }
    let source = json!({"format_version":1,"workflow_id":workflow.to_string(),"input_schema":true,"parameter_schema":true,"output_schema":true,"resources":resources,"entry":"start","steps":{"start":step},"limits":{"max_steps":100,"max_context_bytes":65536}}).to_string();
    Some(AuthoringExample {
        source,
        facts,
        dependencies,
    })
}
fn values(name: &str) -> Value {
    let schema = json!({"type":"string","maxLength":128});
    let deadline = "2030-01-01T00:00:00Z";
    match name {
        "context.history" => json!({"max_tokens":1000}),
        "context.meeting" => json!({}),
        "memory.load" => json!({"scope":{"unit":"root"},"query":"preferences","limit":10}),
        "memory.save" => {
            json!({"scope":{"unit":"root"},"facts":["Prefers concise replies"]})
        }
        "learning.gather" => json!({"max_signals": 25}),
        "learning.apply" => json!({"changes": [], "handled": []}),
        "jev.evaluate" => {
            json!({"connection":"service","model":"jev-1.14.0","state":{"ticket":"Payment failed"},"questions":{
                "department":{"type":"choice","instructions":"Which team should handle this ticket?","criteria":{"billing":"Payment issues","technical":"Bugs or integrations"}},
                "urgent":{"type":"noul","instructions":"Does the ticket need immediate attention?"},
                "severity":{"type":"score","instructions":"How severe is the issue?","criteria":["Cosmetic","Workaround available","Blocking"]}
            }})
        }
        "ai.classify" => {
            json!({"agent":"assistant","context":{"message":"hello"},"output_schema":{"type":"string","enum":["support","sales"]}})
        }
        "agent.run" => {
            // Supply the current task only. Native history is selected independently of business JSON.
            json!({"agent":"assistant","context":{"message":"hello","task":"Answer the current request using the retained conversation context"},"output_schema":schema})
        }
        "local_agent.run" => {
            json!({"profile_id":"00000000-0000-0000-0000-000000000006","prompt":"Inspect the selected local project and summarize its current state."})
        }
        "decision.rule" => json!({"data":"review","data_schema":schema}),
        "decision.human" => {
            json!({"proposal":{"summary":"review"},"reviewers":[{"kind":"principal","id":"00000000-0000-0000-0000-000000000006"}],"deadline":deadline,"data_schema":schema,"feedback_required":["revise"]})
        }
        "decision.agent" => {
            json!({"agent":"reviewer","context":{"message":"hello"},"data_schema":schema})
        }
        "data.map" | "channel.no_reply" => json!({"value":"hello","output_schema":schema}),
        "gmail.reply" => json!({
            "selected":{"content":[],"isError":false,"structuredContent":{
                "id":"example","threadId":"thread","sender":"sender@example.test",
                "subject":"Update","plaintextBody":"The report is ready."
            }},
            "message_id":"example","reply":"Thank you."
        }),
        "data.url" => json!({"origin":"https://example.test","segments":["c","canvas-a"]}),
        "channel.deny" => json!({"reason":"This desk does not handle refunds"}),
        "channel.hand_off" => json!({"run_id":"00000000-0000-0000-0000-000000000007"}),
        "http.request" => {
            json!({"connection":"service","method":"POST","path":"/messages","headers":{"Accept":"application/json"},"body":{"message":"hello"}})
        }
        "tool.call" => json!({"tool":"lookup","arguments":{"key":"hello"}}),
        "mcp.call" => json!({"connection":"service","tool":"lookup","arguments":{"key":"hello"}}),
        "message.send" => {
            json!({"content":{"subject":"Hello","body":"hello"},"destinations":[{"kind":"channel","id":"00000000-0000-0000-0000-000000000004"}]})
        }
        "message.reply" => {
            json!({"content":{"body":"hello"},"source_message":"00000000-0000-0000-0000-000000000005"})
        }
        "message.ask" => {
            json!({"content":{"body":"Which option would you prefer?"},
                "source_message":"00000000-0000-0000-0000-000000000005",
                "deadline":deadline,"payload_schema":super::super::triggers::MessageTriggerInput::schema()})
        }
        "integration.request_connect" => {
            json!({
                "app": "gmail_mcp-read_only",
                "destination": "https://gmailmcp.googleapis.com/mcp/v1self",
                "recipient_user_id": "00000000-0000-4000-8000-000000000006",
                "proposal_id": "00000000-0000-4000-8000-000000000007",
                "deadline": deadline
            })
        }
        "integration.request_secret" => {
            json!({
                "app": "static-api-key",
                "secret_key": "stripe-billing-key",
                "credential_label": "Stripe Billing API Key",
                "destination": "https://api.stripe.com",
                "recipient_user_id": "00000000-0000-4000-8000-000000000006",
                "deadline": deadline
            })
        }
        "watch.skip_item" => {
            json!({
                "item_key": "item-1",
                "content_digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"
            })
        }
        "workflow.call" | "flow.repeat" => json!({"input":{"text":"hello"}}),
        "wait.event" => {
            json!({"event":"review.completed","correlation":"request-1","deadline":deadline,"payload_schema":schema})
        }
        "wait.timer" => json!({"deadline":deadline}),
        _ => unreachable!("registered example"),
    }
}
