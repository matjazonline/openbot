use super::*;
impl Registration<'_> {
    pub(super) fn basic(&mut self) -> Result<Contract, Diagnostic> {
        match self.name() {
            "data.url" => Ok(contract(
                json!({"origin":text(MAX_PATH),"segments":array(text(super::super::data_url::MAX_SEGMENT_BYTES),0,super::super::data_url::MAX_SEGMENTS)}),
                &["origin", "segments"],
                text(super::super::data_url::MAX_URL_BYTES),
            )),
            "gmail.reply" => Ok(contract(
                json!({"selected":true,"message_id":text(MAX_IDENTIFIER),"reply":text(4096)}),
                &["selected", "message_id", "reply"],
                object(
                    json!({
                        "replyToMessageId":text(MAX_IDENTIFIER),"to":array(text(254),1,1),
                        "subject":text(1024),"body":text(4096)
                    }),
                    &["replyToMessageId", "to", "subject", "body"],
                ),
            )),
            "jev.evaluate" => self.jev(),
            // A declined response: its reason and the version's result fields (AWC-P04-D1 D2).
            "channel.deny" => {
                let fields = embedded(self.result_fields(), "fields");
                let reason = text(crate::application::transport::ingress::MAX_SUBJECT_BYTES);
                Ok(contract(
                    json!({"reason":reason.clone(),"fields":fields.clone()}),
                    &["reason"],
                    object(json!({"reason":reason,"fields":fields}), &["reason"]),
                ))
            }
            // A response handed to a nested call this run made and consumed as `done`.
            "channel.hand_off" => Ok(contract(
                json!({"run_id":uuid()}),
                &["run_id"],
                object(json!({"run_id":uuid()}), &["run_id"]),
            )),
            "context.meeting" => Ok(contract(
                json!({}),
                &[],
                object(
                    json!({
                        "meeting_session_id":uuid(),
                        "source":{"enum":["remote_bot","in_person"]},
                        "title":text(2048),
                        "platform":{"enum":["zoom","google_meet","microsoft_teams",null]},
                        "duration_seconds":{"type":["integer","null"],"minimum":0},
                        "speakers":array(text(256),1,256),
                        "transcript_attachment_ref":transcript_attachment_ref(),
                        "transcript_excerpt":text(crate::application::meetings::transcript::MAX_EXCERPT_BYTES),
                        "transcript_truncated":{"type":"boolean"}
                    }),
                    &[
                        "meeting_session_id",
                        "source",
                        "title",
                        "platform",
                        "duration_seconds",
                        "speakers",
                        "transcript_attachment_ref",
                        "transcript_excerpt",
                        "transcript_truncated",
                    ],
                ),
            )),
            "context.history" => Ok(contract(
                json!({"max_tokens":integer(MAX_CONTEXT_TOKENS)}),
                &["max_tokens"],
                object(
                    json!({"items":array(history_item(),0,MAX_ITEMS),"token_count":{"type":"integer","minimum":0,"maximum":MAX_CONTEXT_TOKENS},"omitted":{"type":"integer","minimum":0}}),
                    &["items", "token_count", "omitted"],
                ),
            )),
            "memory.load" => {
                // A literal scope, so publication resolves its agent against the bundle (E4).
                self.literal("scope")?;
                Ok(contract(
                    json!({"scope":scope(),"query":text(MAX_MEMORY_QUERY),"limit":integer(MAX_MEMORY_LOAD)}),
                    &["scope", "query", "limit"],
                    object(
                        json!({"items":array(memory_item(),0,MAX_MEMORY_LOAD),
                            "exposed_level":{"type":"integer","minimum":0,"maximum":9},
                            "omitted":{"type":"integer","minimum":0}}),
                        &["items", "exposed_level", "omitted"],
                    ),
                ))
            }
            "memory.save" => {
                self.literal("scope")?;
                let saved = object(
                    json!({"id":uuid(),"revision":{"type":"integer","minimum":1}}),
                    &["id", "revision"],
                );
                Ok(contract(
                    json!({"scope":scope(),"facts":array(text(MAX_TEXT),1,MAX_MEMORY_FACTS)}),
                    &["scope", "facts"],
                    object(
                        json!({"saved":array(saved,1,MAX_MEMORY_FACTS),
                            "access_level":{"type":"integer","minimum":0,"maximum":9},
                            "replayed":{"type":"boolean"}}),
                        &["saved", "access_level", "replayed"],
                    ),
                ))
            }
            "learning.gather" => {
                self.literal("max_signals")?;
                Ok(learning::gather_contract())
            }
            "learning.apply" => {
                if self.parsed.definition.steps[self.id]
                    .inputs
                    .contains_key("approval_step")
                {
                    self.literal("approval_step")?;
                }
                Ok(learning::apply_contract())
            }
            "ai.classify" | "agent.run" | "data.map" | "channel.no_reply" => self.schema_output(),
            "decision.rule" | "decision.human" | "decision.agent" => self.decision(),
            "integration.request_connect" | "integration.request_secret" => self.integration_card(),
            "watch.skip_item" => {
                let item_key =
                    text(crate::domain::workflow::change_watch::MAX_WATCHER_ITEM_KEY_BYTES);
                let content_digest = json!({
                    "type": "string",
                    "minLength": 71,
                    "maxLength": 71,
                    "pattern": "^sha256:[0-9a-f]{64}$"
                });
                Ok(contract(
                    json!({
                        "item_key": item_key.clone(),
                        "content_digest": content_digest.clone()
                    }),
                    &["item_key", "content_digest"],
                    object(
                        json!({
                            "skipped": {"type": "boolean"},
                            "reason": {"type": "string", "enum": ["digest_mismatch", "item_not_found"]},
                            "item_key": item_key,
                            "content_digest": content_digest
                        }),
                        &["skipped", "item_key", "content_digest"],
                    ),
                ))
            }
            "wait.event" | "wait.timer" => self.wait(),
            _ => unreachable!("basic registration family"),
        }
    }
    fn schema_output(&mut self) -> Result<Contract, Diagnostic> {
        let schema = self.declared_schema("output_schema")?;
        let declaration = json!({"const":schema});
        let mut result = match self.name() {
            "data.map" | "channel.no_reply" => contract(
                json!({"value":embedded(schema.clone(),"mapped"),"output_schema":declaration}),
                &["value", "output_schema"],
                schema,
            ),
            "ai.classify" => {
                if !finite_labels(&schema) {
                    return Err(self.error(
                        "registry.labels",
                        "Declare a finite scalar enum or a label enum property",
                        "output_schema",
                    ));
                }
                contract(
                    json!({"agent":identifier(),"context":true,"output_schema":declaration}),
                    &["agent", "context", "output_schema"],
                    schema,
                )
            }
            "agent.run" => contract(
                json!({"agent":identifier(),"context":true,"output_schema":declaration}),
                &["agent", "context", "output_schema"],
                schema,
            ),
            _ => unreachable!("schema output family"),
        };
        if self.name() == "agent.run" {
            self.approval(&mut result)?;
            let inputs = &self.parsed.definition.steps[self.id].inputs;
            if inputs.contains_key("require_tool_free")
                && !self.literal("require_tool_free")?.is_boolean()
            {
                return Err(self.error(
                    "registry.tool_free",
                    "Choose a literal Boolean for require_tool_free",
                    "require_tool_free",
                ));
            }
            result.input["properties"]["require_tool_free"] = json!({"type":"boolean"});
            result.input["properties"]["mcp_error_policy"] =
                json!({"enum":["observe","fail_step"]});
            if self.parsed.definition.steps[self.id]
                .inputs
                .contains_key("mcp_error_policy")
            {
                let value = self.literal("mcp_error_policy")?;
                if !matches!(value.as_str(), Some("observe" | "fail_step")) {
                    return Err(self.error(
                        "registry.mcp_error_policy",
                        "Choose observe or fail_step",
                        "mcp_error_policy",
                    ));
                }
            }
        }
        Ok(result)
    }
    fn decision(&mut self) -> Result<Contract, Diagnostic> {
        let schema = self.declared_schema("data_schema")?;
        let choices = self.choices()?;
        let choice = json!({"type":"string","enum":choices});
        let data = embedded(schema.clone(), "decision-data");
        let mut output = object(json!({"choice":choice,"data":data}), &["choice", "data"]);
        let declaration = json!({"const":schema});
        let result = match self.name() {
            "decision.rule" => contract(
                json!({"data":data,"data_schema":declaration}),
                &["data", "data_schema"],
                output,
            ),
            "decision.agent" => contract(
                json!({"agent":identifier(),"context":true,"data_schema":declaration}),
                &["agent", "context", "data_schema"],
                output,
            ),
            "decision.human" => {
                let feedback = array(choice, 0, MAX_SELECTIONS);
                if self.parsed.definition.steps[self.id]
                    .inputs
                    .contains_key("feedback_required")
                {
                    let value = self.literal("feedback_required")?;
                    Schema::compile(
                        feedback.clone(),
                        &self.path("feedback_required"),
                        self.parsed.locations[""],
                    )?
                    .validate(
                        &value,
                        &self.path("feedback_required"),
                        self.parsed.locations[""],
                    )?;
                    output["allOf"] = json!([{"if":{"properties":{"choice":{"enum":value}},"required":["choice"]},"then":{"properties":{"feedback":{"minLength":1}}}}]);
                }
                output["properties"]["feedback"] = json!({"type":"string","maxLength":MAX_TEXT});
                output["required"] = json!(["choice", "data", "feedback"]);
                self.check(InputCheck::Deadline)?;
                self.static_roots("reviewers", STATIC_REVIEWERS)?;
                contract(
                    json!({"proposal":true,"reviewers":reviewers(),"reviewers_follow_role":{"type":"boolean"},"deadline":text(MAX_DEADLINE),"data_schema":declaration,"feedback_required":feedback}),
                    &["proposal", "reviewers", "deadline", "data_schema"],
                    output,
                )
            }
            _ => unreachable!("decision family"),
        };
        Ok(result)
    }
    fn wait(&mut self) -> Result<Contract, Diagnostic> {
        self.check(InputCheck::Deadline)?;
        if self.name() == "wait.timer" {
            return Ok(contract(
                json!({"deadline":text(MAX_DEADLINE)}),
                &["deadline"],
                object(
                    json!({"deadline":{"type":"string","format":"date-time","maxLength":MAX_DEADLINE}}),
                    &["deadline"],
                ),
            ));
        }
        let schema = self.declared_schema("payload_schema")?;
        self.event_identity(&schema)?;
        self.message_reply_wait(&schema)?;
        Ok(contract(
            json!({"event":identifier(),"correlation":text(MAX_CORRELATION),"deadline":text(MAX_DEADLINE),"payload_schema":{"const":schema}}),
            &["event", "correlation", "deadline", "payload_schema"],
            schema,
        ))
    }
    fn integration_card(&mut self) -> Result<Contract, Diagnostic> {
        self.check(InputCheck::Deadline)?;
        let (event_name, output) = match self.name() {
            "integration.request_connect" => (
                super::super::waits::INTEGRATION_CONNECTED_EVENT,
                super::super::waits::integration_connect_output_schema(),
            ),
            "integration.request_secret" => (
                super::super::waits::INTEGRATION_SECRET_SAVED_EVENT,
                super::super::waits::integration_secret_output_schema(),
            ),
            _ => unreachable!("integration card family"),
        };
        let conflicting = self.parsed.definition.steps.iter().any(|(id, step)| {
            id != self.id
                && step.step_type.as_str() == "wait.event"
                && matches!(step.inputs.get("event"), Some(Binding::Literal(other)) if other.as_str() == Some(event_name))
                && !matches!(step.inputs.get("payload_schema"), Some(Binding::Literal(other)) if *other == output)
        });
        if conflicting {
            return Err(self.error(
                "registry.event_schema",
                "Every wait for one event name must declare the same payload_schema",
                "app",
            ));
        }
        if self.name() == "integration.request_connect" {
            Ok(contract(
                json!({
                    "app": text(MAX_IDENTIFIER),
                    "destination": text(MAX_PATH),
                    "recipient_user_id": uuid(),
                    "proposal_id": uuid(),
                    "scopes": array(text(MAX_IDENTIFIER), 0, 32),
                    "deadline": text(MAX_DEADLINE),
                }),
                &["app", "destination", "recipient_user_id", "proposal_id"],
                output,
            ))
        } else {
            Ok(contract(
                json!({
                    "app": { "type": "string", "enum": ["static-bearer", "static-api-key"] },
                    "secret_key": text(MAX_IDENTIFIER),
                    "credential_label": text(256),
                    "destination": text(MAX_PATH),
                    "recipient_user_id": uuid(),
                    "proposal_id": uuid(),
                    "deadline": text(MAX_DEADLINE),
                }),
                &[
                    "app",
                    "secret_key",
                    "credential_label",
                    "destination",
                    "recipient_user_id",
                ],
                output,
            ))
        }
    }
    pub(super) fn child(&mut self) -> Result<Contract, Diagnostic> {
        let control = self.parsed.controls.get(self.id).ok_or_else(|| {
            self.error(
                "registry.child",
                "Supply pinned child workflow and version identifiers",
                "input",
            )
        })?;
        let child = self
            .facts
            .children
            .iter()
            .find(|child| {
                child.workflow_id == control.child_workflow_id
                    && child.version_id == control.child_version_id
            })
            .ok_or_else(|| {
                self.error(
                    "registry.child",
                    "Supply the matching pinned child contract",
                    "input",
                )
            })?;
        self.static_roots("params", STATIC_PARAMS)?;
        self.default_params(child)?;
        self.child_resources(child)?;
        self.effective = json!({"child_workflow_id":child.workflow_id.to_string(),"child_version_id":child.version_id.to_string(),"input_schema":child.input_schema,"output_schema":child.output_schema,"parameter_schema":child.parameter_schema});
        let input =
            json!({"allOf":[{"type":"object"},embedded(child.input_schema.clone(),"child-input")]});
        let params = json!({"allOf":[{"type":"object"},embedded(child.parameter_schema.clone(),"child-params")]});
        let output = if self.name() == "flow.repeat" {
            object(
                json!({"result":embedded(child.output_schema.clone(),"child-output"),"rounds":integer(control.max_iterations.unwrap_or(0) as usize)}),
                &["result", "rounds"],
            )
        } else {
            child.output_schema.clone()
        };
        Ok(contract(
            json!({"input":input,"params":params}),
            &["input"],
            output,
        ))
    }
    /// A step without `with.params` runs its child with `{}`; a child whose parameter schema
    /// refuses that is reported here rather than failing every run at park (07-D1 §D1.1).
    fn default_params(&self, child: &ChildContract) -> Result<(), Diagnostic> {
        if self.parsed.definition.steps[self.id]
            .inputs
            .contains_key("params")
        {
            return Ok(());
        }
        let span = self.parsed.locations[""];
        let accepted = Schema::compile(child.parameter_schema.clone(), &self.path("params"), span)?
            .validate(&json!({}), &self.path("params"), span)
            .is_ok();
        if accepted {
            Ok(())
        } else {
            Err(self.error(
                "registry.child_params",
                "Supply with.params: the child's parameter schema requires parameters",
                "params",
            ))
        }
    }
    /// A child receives the parent's bound resources by slot name only, so each slot it declares
    /// must exist on the parent with the same kind and contract (07-D1 §D1.1).
    /// Pinned children keep and use their own `spreadsheets` declarations.
    fn child_resources(&self, child: &ChildContract) -> Result<(), Diagnostic> {
        let parent = &self.parsed.definition.resources;
        for slot in &child.resources {
            if !parent.iter().any(|p| p.matches_slot_contract(slot)) {
                return Err(self.error(
                    "registry.child_resources",
                    &format!(
                        "Declare the child's resource slot {} with the same kind and contract",
                        slot.slot
                    ),
                    "input",
                ));
            }
        }
        Ok(())
    }
}
fn finite_labels(schema: &Value) -> bool {
    fn finite(value: &Value) -> bool {
        value
            .get("enum")
            .and_then(Value::as_array)
            .is_some_and(|values| {
                !values.is_empty()
                    && values.len() <= MAX_SELECTIONS
                    && values.iter().all(|v| {
                        v.as_str()
                            .is_some_and(|s| !s.is_empty() && s.len() <= MAX_IDENTIFIER)
                    })
            })
    }
    finite(schema)
        || ((matches!(schema.get("type"), Some(Value::String(kind)) if kind == "object")
            || schema.get("type") == Some(&json!(["object"])))
            && ["label"].iter().any(|name| {
                schema
                    .get("properties")
                    .and_then(|p| p.get(name))
                    .is_some_and(finite)
                    && schema
                        .get("required")
                        .and_then(Value::as_array)
                        .is_some_and(|required| required.contains(&json!(name)))
            }))
}

impl Registration<'_> {
    /// The version's result fields (`output_schema.properties.fields`, p01 D3), or any object.
    fn result_fields(&self) -> Value {
        self.parsed
            .definition
            .output_schema
            .as_ref()
            .and_then(|schema| schema.pointer("/properties/fields"))
            .cloned()
            .unwrap_or_else(|| json!({"type":"object"}))
    }
}
