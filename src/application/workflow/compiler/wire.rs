use super::syntax::child;
use super::{
    DecodedSource, Diagnostic, LocatedNode, NodeValue, SourceSpan, fields, json_value,
    parse_binding, required, scalar_string, sequence,
};
use crate::domain::integrations::SpreadsheetId;
use crate::domain::workflow::{
    BudgetResource, ChoiceName, ExecutionLimits, GOOGLE_SHEETS_CONTRACT, MAX_SLOT_SPREADSHEETS,
    OrderedRule, ResolvedSheetTarget, ResourceName, ResourceRequirement, RootBudgetLimits, Routes,
    RuleCase, SpreadsheetName, StepDefinition, StepId, TokenAllowance, TransitionTarget, TypeName,
    VersionId, WorkflowDefinition, WorkflowId,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(crate) struct ParsedWorkflow {
    pub definition: WorkflowDefinition,
    pub controls: BTreeMap<StepId, StepControl>,
    pub rules: BTreeMap<StepId, OrderedRule>,
    pub locations: BTreeMap<String, SourceSpan>,
    pub sheet_targets: Vec<ResolvedSheetTarget>,
}

#[derive(Debug, Clone)]
pub struct StepControl {
    pub child_workflow_id: WorkflowId,
    pub child_version_id: VersionId,
    pub max_iterations: Option<u32>,
    /// `flow.repeat` only: evaluated after each successful round, never frozen at activation.
    pub repeat: Option<RepeatBindings>,
}

/// Deferred `flow.repeat` bindings (07-D1 §D1.1). Inside them `/steps/<self>/output` is the
/// provisional `{result, rounds}` of the round that just completed.
#[derive(Debug, Clone)]
pub struct RepeatBindings {
    pub next_input: crate::domain::workflow::Binding,
    pub exit_when: crate::domain::workflow::Binding,
}

fn name<T>(
    node: &LocatedNode,
    path: &str,
    parse: impl FnOnce(&str) -> Option<T>,
) -> Result<T, Diagnostic> {
    let raw = scalar_string(node, path)?;
    parse(raw).ok_or_else(|| Diagnostic::at("syntax.name", "Invalid checked name", path, node.span))
}

fn uuid(node: &LocatedNode, path: &str) -> Result<Uuid, Diagnostic> {
    name(node, path, |s| Uuid::parse_str(s).ok())
}

fn positive_u32(node: &LocatedNode, path: &str, max: u32) -> Result<u32, Diagnostic> {
    let NodeValue::Scalar(Value::Number(value)) = &node.value else {
        return Err(Diagnostic::at(
            "syntax.integer",
            "Expected a positive integer",
            path,
            node.span,
        ));
    };
    match value.as_u64().and_then(|n| u32::try_from(n).ok()) {
        Some(value) if value > 0 && value <= max => Ok(value),
        _ => Err(Diagnostic::at(
            "syntax.integer",
            "Positive integer is outside the permitted range",
            path,
            node.span,
        )),
    }
}

fn target(node: &LocatedNode, path: &str) -> Result<TransitionTarget, Diagnostic> {
    let raw = scalar_string(node, path)?;
    if raw == "$end" {
        return Ok(TransitionTarget::End);
    }
    StepId::parse(raw)
        .map(TransitionTarget::Step)
        .map_err(|_| Diagnostic::at("route.target", "Invalid route target", path, node.span))
}

fn routes(
    node: &LocatedNode,
    path: &str,
) -> Result<(Routes, Option<TransitionTarget>), Diagnostic> {
    let map = fields(node, path, &["success", "choices", "error"])?;
    let success = map.get("success");
    let choices = map.get("choices");
    let route = match (success, choices) {
        (Some(to), None) => Routes::Success(target(to, &child(path, "success"))?),
        (None, Some(choices)) => {
            let choice_path = child(path, "choices");
            let entries = fields(choices, &choice_path, &[])?;
            if entries.is_empty() {
                return Err(Diagnostic::at(
                    "route.choices",
                    "At least one choice is required",
                    &choice_path,
                    choices.span,
                ));
            }
            Routes::Choices(
                entries
                    .into_iter()
                    .map(|(name, to)| {
                        let at = child(&choice_path, &name);
                        Ok((
                            ChoiceName::parse(&name).map_err(|_| {
                                Diagnostic::at("route.choice", "Invalid choice name", &at, to.span)
                            })?,
                            target(to, &at)?,
                        ))
                    })
                    .collect::<Result<_, Diagnostic>>()?,
            )
        }
        _ => {
            return Err(Diagnostic::at(
                "route.shape",
                "Declare exactly one of success or choices",
                path,
                node.span,
            ));
        }
    };
    let error = map
        .get("error")
        .map(|node| target(node, &child(path, "error")))
        .transpose()?;
    Ok((route, error))
}

fn inputs(
    node: &LocatedNode,
    path: &str,
) -> Result<BTreeMap<String, crate::domain::workflow::Binding>, Diagnostic> {
    fields(node, path, &[])?
        .into_iter()
        .map(|(key, value)| Ok((key.clone(), parse_binding(value, &child(path, &key))?)))
        .collect()
}

fn rule(node: &LocatedNode, path: &str) -> Result<OrderedRule, Diagnostic> {
    let map = fields(node, path, &["cases", "default"])?;
    let cases_node = required(&map, "cases", path, node)?;
    let cases_path = child(path, "cases");
    let cases = sequence(cases_node, &cases_path)?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let at = child(&cases_path, &i.to_string());
            let fields = fields(item, &at, &["when", "choice"])?;
            let when = parse_binding(required(&fields, "when", &at, item)?, &child(&at, "when"))?;
            let choice = name(
                required(&fields, "choice", &at, item)?,
                &child(&at, "choice"),
                |s| ChoiceName::parse(s).ok(),
            )?;
            Ok(RuleCase { when, choice })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let default = name(
        required(&map, "default", path, node)?,
        &child(path, "default"),
        |s| ChoiceName::parse(s).ok(),
    )?;
    Ok(OrderedRule { cases, default })
}

fn control(
    map: &BTreeMap<String, &LocatedNode>,
    step: &LocatedNode,
    path: &str,
) -> Result<Option<StepControl>, Diagnostic> {
    let child_id = map.get("child_workflow_id");
    let version_id = map.get("child_version_id");
    let iterations = map.get("max_iterations");
    let repeat = map.get("repeat");
    match (child_id, version_id) {
        (None, None) if iterations.is_none() && repeat.is_none() => Ok(None),
        (Some(workflow), Some(version)) => Ok(Some(StepControl {
            child_workflow_id: WorkflowId::new(uuid(workflow, &child(path, "child_workflow_id"))?),
            child_version_id: VersionId::new(uuid(version, &child(path, "child_version_id"))?),
            max_iterations: iterations
                .map(|node| {
                    positive_u32(
                        node,
                        &child(path, "max_iterations"),
                        crate::domain::workflow::MAX_ROOT_REPETITIONS,
                    )
                })
                .transpose()?,
            repeat: repeat
                .map(|node| repeat_bindings(node, &child(path, "repeat")))
                .transpose()?,
        })),
        _ => Err(Diagnostic::at(
            "step.child",
            "Child workflow and pinned version must both be declared",
            path,
            step.span,
        )),
    }
}

fn repeat_bindings(node: &LocatedNode, path: &str) -> Result<RepeatBindings, Diagnostic> {
    let map = fields(node, path, &["next_input", "exit_when"])?;
    Ok(RepeatBindings {
        next_input: parse_binding(
            required(&map, "next_input", path, node)?,
            &child(path, "next_input"),
        )?,
        exit_when: parse_binding(
            required(&map, "exit_when", path, node)?,
            &child(path, "exit_when"),
        )?,
    })
}

struct ParsedSteps {
    steps: BTreeMap<StepId, StepDefinition>,
    controls: BTreeMap<StepId, StepControl>,
    rules: BTreeMap<StepId, OrderedRule>,
}

fn steps(node: &LocatedNode, path: &str) -> Result<ParsedSteps, Diagnostic> {
    let mut steps = BTreeMap::new();
    let mut controls = BTreeMap::new();
    let mut rules = BTreeMap::new();
    for (raw, item) in fields(node, path, &[])? {
        let at = child(path, &raw);
        let id = StepId::parse(&raw)
            .map_err(|_| Diagnostic::at("step.id", "Invalid step ID", &at, item.span))?;
        let map = fields(
            item,
            &at,
            &[
                "type",
                "with",
                "routes",
                "rule",
                "child_workflow_id",
                "child_version_id",
                "max_iterations",
                "repeat",
            ],
        )?;
        let kind = name(
            required(&map, "type", &at, item)?,
            &child(&at, "type"),
            |s| TypeName::parse(s).ok(),
        )?;
        let (routes, final_error) =
            routes(required(&map, "routes", &at, item)?, &child(&at, "routes"))?;
        let values = inputs(required(&map, "with", &at, item)?, &child(&at, "with"))?;
        if let Some(control) = control(&map, item, &at)? {
            controls.insert(id.clone(), control);
        }
        if let Some(rule_node) = map.get("rule") {
            rules.insert(id.clone(), rule(rule_node, &child(&at, "rule"))?);
        }
        steps.insert(
            id,
            StepDefinition {
                step_type: kind,
                inputs: values,
                routes,
                final_error,
            },
        );
    }
    Ok(ParsedSteps {
        steps,
        controls,
        rules,
    })
}

fn parse_spreadsheets(
    node: &LocatedNode,
    path: &str,
) -> Result<BTreeMap<SpreadsheetName, SpreadsheetId>, Diagnostic> {
    let NodeValue::Mapping(entries) = &node.value else {
        return Err(Diagnostic::at(
            "syntax.mapping",
            "Expected a spreadsheets mapping of local names to Google spreadsheet IDs",
            path,
            node.span,
        ));
    };
    if entries.is_empty() || entries.len() > MAX_SLOT_SPREADSHEETS {
        return Err(Diagnostic::at(
            "sheets.declaration_count",
            "A google-sheets-v1 slot must declare between 1 and 32 spreadsheets",
            path,
            node.span,
        ));
    }
    let mut result = BTreeMap::new();
    let mut seen_ids = BTreeSet::new();
    for (key_node, val_node) in entries {
        let key_raw = scalar_string(key_node, path)?;
        let entry_path = child(path, key_raw);
        let name = SpreadsheetName::parse(key_raw).map_err(|_| {
            Diagnostic::at(
                "sheets.invalid_name",
                "Spreadsheet name must be 1–80 UTF-8 bytes with no control characters or surrounding whitespace",
                &entry_path,
                key_node.span,
            )
        })?;
        if result.contains_key(&name) {
            return Err(Diagnostic::at(
                "syntax.duplicate",
                "Duplicate spreadsheet name in slot",
                &entry_path,
                key_node.span,
            ));
        }
        let id_raw = scalar_string(val_node, &entry_path)?;
        let id = SpreadsheetId::parse(id_raw).map_err(|_| {
            Diagnostic::at(
                "sheets.invalid_id",
                "Spreadsheet ID must be 1–256 ASCII letters, digits, underscores, or hyphens (not a URL or gid)",
                &entry_path,
                val_node.span,
            )
        })?;
        if !seen_ids.insert(id.clone()) {
            return Err(Diagnostic::at(
                "sheets.duplicate_id",
                "Duplicate spreadsheet ID within the same slot",
                &entry_path,
                val_node.span,
            ));
        }
        result.insert(name, id);
    }
    Ok(result)
}

fn resources(node: &LocatedNode, path: &str) -> Result<Vec<ResourceRequirement>, Diagnostic> {
    let mut seen_slots = BTreeSet::new();
    sequence(node, path)?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let at = child(path, &i.to_string());
            let map = fields(item, &at, &["slot", "kind", "contract", "spreadsheets", "optional"])?;
            let slot_node = required(&map, "slot", &at, item)?;
            let slot_path = child(&at, "slot");
            let slot = name(slot_node, &slot_path, |s| ResourceName::parse(s).ok())?;
            if !seen_slots.insert(slot.clone()) {
                return Err(Diagnostic::at(
                    "resource.duplicate_slot",
                    "Duplicate resource slot name",
                    &slot_path,
                    slot_node.span,
                ));
            }
            let kind = name(
                required(&map, "kind", &at, item)?,
                &child(&at, "kind"),
                |s| TypeName::parse(s).ok(),
            )?;
            let contract = map
                .get("contract")
                .map(|node| name(node, &child(&at, "contract"), |s| TypeName::parse(s).ok()))
                .transpose()?;
            let optional = match map.get("optional") {
                None => false,
                Some(flag) => match &flag.value {
                    NodeValue::Scalar(Value::Bool(value)) if !*value || kind.as_str()=="http" => *value,
                    _ => return Err(Diagnostic::at("resource.optional_http", "Optional resource declarations must be booleans. Only HTTP slots may be optional.", &child(&at,"optional"),flag.span)),
                },
            };
            let is_sheets = kind.as_str() == "mcp"
                && contract.as_ref().map(TypeName::as_str) == Some(GOOGLE_SHEETS_CONTRACT);
            let sheets_path = child(&at, "spreadsheets");
            let spreadsheets = match (is_sheets, map.get("spreadsheets")) {
                (true, Some(sheets_node)) => parse_spreadsheets(sheets_node, &sheets_path)?,
                (true, None) => {
                    return Err(Diagnostic::at(
                        "sheets.declaration_required",
                        "A google-sheets-v1 MCP resource must declare a non-empty spreadsheets map",
                        &at,
                        item.span,
                    ));
                }
                (false, Some(sheets_node)) => {
                    return Err(Diagnostic::at(
                        "sheets.unexpected_declaration",
                        "spreadsheets declarations are only permitted on kind: mcp with contract: google-sheets-v1",
                        &sheets_path,
                        sheets_node.span,
                    ));
                }
                (false, None) => BTreeMap::new(),
            };
            Ok(ResourceRequirement {
                slot,
                kind,
                contract,
                optional,
                spreadsheets,
            })
        })
        .collect()
}

fn locations(node: &LocatedNode, path: &str, output: &mut BTreeMap<String, SourceSpan>) {
    output.insert(path.to_owned(), node.span);
    match &node.value {
        NodeValue::Sequence(items) => {
            for (i, child_node) in items.iter().enumerate() {
                locations(child_node, &child(path, &i.to_string()), output);
            }
        }
        NodeValue::Mapping(entries) => {
            for (key, child_node) in entries {
                if let NodeValue::Scalar(Value::String(name)) = &key.value {
                    locations(child_node, &child(path, name), output);
                }
            }
        }
        NodeValue::Scalar(_) => {}
    }
}

pub(crate) fn parse_workflow(
    decoded: &DecodedSource,
    version_id: VersionId,
) -> Result<ParsedWorkflow, Diagnostic> {
    let root = &decoded.root;
    let map = fields(
        root,
        "",
        &[
            "format_version",
            "workflow_id",
            "input_schema",
            "parameter_schema",
            "output_schema",
            "resources",
            "entry",
            "steps",
            "limits",
        ],
    )?;
    let format = required(&map, "format_version", "", root)?;
    if format.value_as_u64() != Some(1) {
        return Err(Diagnostic::at(
            "format.version",
            "Only format_version 1 is supported",
            "/format_version",
            format.span,
        ));
    }
    let workflow_id = WorkflowId::new(uuid(
        required(&map, "workflow_id", "", root)?,
        "/workflow_id",
    )?);
    let input_schema = json_value(required(&map, "input_schema", "", root)?, "/input_schema")?;
    let parameter_schema = json_value(
        required(&map, "parameter_schema", "", root)?,
        "/parameter_schema",
    )?;
    let output_schema = json_value(required(&map, "output_schema", "", root)?, "/output_schema")?;
    let resources = resources(required(&map, "resources", "", root)?, "/resources")?;
    let entry = name(required(&map, "entry", "", root)?, "/entry", |s| {
        StepId::parse(s).ok()
    })?;
    let parsed_steps = steps(required(&map, "steps", "", root)?, "/steps")?;
    let limits_node = required(&map, "limits", "", root)?;
    let limits = execution_limits(limits_node)?;
    let mut spans = BTreeMap::new();
    locations(root, "", &mut spans);
    let mut parsed = ParsedWorkflow {
        definition: WorkflowDefinition {
            format_version: 1,
            workflow_id,
            version_id,
            input_schema: Some(input_schema),
            parameter_schema: Some(parameter_schema),
            output_schema: Some(output_schema),
            resources,
            entry,
            steps: parsed_steps.steps,
            limits,
        },
        controls: parsed_steps.controls,
        rules: parsed_steps.rules,
        locations: spans,
        sheet_targets: Vec::new(),
    };
    parsed.sheet_targets = super::sheets::resolve_and_lower(&mut parsed)?;
    Ok(parsed)
}

fn execution_limits(limits_node: &LocatedNode) -> Result<ExecutionLimits, Diagnostic> {
    let limit_fields = fields(
        limits_node,
        "/limits",
        &["max_steps", "max_context_bytes", "root_budget"],
    )?;
    let max_steps = positive_u32(
        required(&limit_fields, "max_steps", "/limits", limits_node)?,
        "/limits/max_steps",
        100_000,
    )?;
    let max_context_bytes = positive_u32(
        required(&limit_fields, "max_context_bytes", "/limits", limits_node)?,
        "/limits/max_context_bytes",
        1_048_576,
    )? as usize;
    let root_budget = limit_fields
        .get("root_budget")
        .map(|node| root_budget_limits(node))
        .transpose()?
        .unwrap_or_default();
    Ok(ExecutionLimits {
        max_steps,
        max_context_bytes,
        root_budget,
    })
}

fn root_budget_limits(node: &LocatedNode) -> Result<RootBudgetLimits, Diagnostic> {
    let path = "/limits/root_budget";
    let values = fields(
        node,
        path,
        &["activations", "model_calls", "repetitions", "tokens"],
    )?;
    let read = |field: &str, resource: BudgetResource| {
        positive_u32(
            required(&values, field, path, node)?,
            &format!("{path}/{field}"),
            resource.maximum(),
        )
    };
    let limits = RootBudgetLimits::new(
        read("activations", BudgetResource::Activation)?,
        read("model_calls", BudgetResource::ModelCall)?,
        read("repetitions", BudgetResource::Repetition)?,
    )
    .map_err(|_| Diagnostic::at("syntax.integer", "Invalid root budget", path, node.span))?;
    match values.get("tokens") {
        Some(tokens) => Ok(limits.with_tokens(token_allowance(tokens)?)),
        None => Ok(limits),
    }
}

fn token_allowance(node: &LocatedNode) -> Result<TokenAllowance, Diagnostic> {
    let path = "/limits/root_budget/tokens";
    let values = fields(node, path, &["max_tokens", "reviewers"])?;
    let max_tokens = positive_u32(
        required(&values, "max_tokens", path, node)?,
        &child(path, "max_tokens"),
        TokenAllowance::MAX_TOKENS,
    )?;
    let reviewer_path = child(path, "reviewers");
    let reviewer_node = required(&values, "reviewers", path, node)?;
    let items = sequence(reviewer_node, &reviewer_path)?;
    if items.is_empty() || items.len() > TokenAllowance::MAX_REVIEWERS {
        return Err(Diagnostic::at(
            "budget.reviewers",
            "Token allowance requires 1..16 distinct principal reviewers",
            &reviewer_path,
            reviewer_node.span,
        ));
    }
    let mut reviewers = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let item_path = child(&reviewer_path, &index.to_string());
        let fields = fields(item, &item_path, &["kind", "id"])?;
        if scalar_string(
            required(&fields, "kind", &item_path, item)?,
            &child(&item_path, "kind"),
        )? != "principal"
        {
            return Err(Diagnostic::at(
                "budget.reviewers",
                "Token reviewers must be explicit person principals",
                &item_path,
                item.span,
            ));
        }
        reviewers.push(uuid(
            required(&fields, "id", &item_path, item)?,
            &child(&item_path, "id"),
        )?);
    }
    TokenAllowance::new(max_tokens, reviewers).map_err(|_| {
        Diagnostic::at(
            "budget.reviewers",
            "Token allowance requires 1..16 distinct principal reviewers",
            &reviewer_path,
            reviewer_node.span,
        )
    })
}

trait NumericNode {
    fn value_as_u64(&self) -> Option<u64>;
}
impl NumericNode for LocatedNode {
    fn value_as_u64(&self) -> Option<u64> {
        match &self.value {
            NodeValue::Scalar(Value::Number(n)) => n.as_u64(),
            _ => None,
        }
    }
}
