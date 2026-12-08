//! `blueprint_docs_fields_` (plan 10, 06C.2): `docs/blueprints.md`'s field reference lists exactly
//! the fields the parser accepts, both ways, and exactly the kinds export writes in `omitted`.
//!
//! The parser's schema is read from the parser itself: every document type denies unknown fields,
//! and serde's refusal of one names every field the type accepts.
use std::collections::BTreeSet;

use serde::de::DeserializeOwned;

use super::document::{
    AgentSpec, BindingSpec, Blueprint, BudgetSpec, ChangeWatcherSpec, ConnectionRef, DeskSpec,
    HttpConnectionOperationSpec, HttpGrant, McpGrant, Omission, PinnedModel, ProcedureBindingSpec,
    ProcedureOperationSpec, ProcedureSpec, RequestSpec, ResponderSpec, RolesSpec, RoomSpec,
    ScheduleSpec, SkillSpec, SponsorsSpec, TemplateBindingSpec, ToolGrant, UnitSpec,
    WebhookTriggerSpec,
};
use crate::entities::workflow_escalation::EscalationPolicy;

const DOCUMENT: &str = include_str!("../../../docs/blueprints.md");
const UNKNOWN: &str = "zz_not_a_field";

/// The backticked names after "expected" in a serde refusal.
fn expected(error: &str) -> BTreeSet<String> {
    let Some((_, list)) = error.split_once("expected") else {
        panic!("no expected list in {error}");
    };
    if list.trim_start().starts_with("there are no") {
        return BTreeSet::new();
    }
    list.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The fields `T` accepts.
fn accepted<T: DeserializeOwned + std::fmt::Debug>() -> BTreeSet<String> {
    let error = serde_json::from_str::<T>(&format!(r#"{{"{UNKNOWN}": 0}}"#))
        .expect_err("a document type refuses an unknown field")
        .to_string();
    assert!(
        error.contains(&format!("unknown field `{UNKNOWN}`")),
        "{error}"
    );
    expected(&error)
}

/// The first-column names of the table under `marker`, up to the next heading.
fn documented(marker: &str) -> BTreeSet<String> {
    let at = DOCUMENT
        .find(marker)
        .unwrap_or_else(|| panic!("docs/blueprints.md has no {marker}"));
    DOCUMENT[at..]
        .lines()
        .skip(1)
        .take_while(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("| `"))
        .map(|cell| cell[..cell.find('`').unwrap()].to_owned())
        .collect()
}

fn tables() -> Vec<(&'static str, BTreeSet<String>)> {
    vec![
        ("document", accepted::<Blueprint>()),
        ("unit", accepted::<UnitSpec>()),
        ("escalation", accepted::<EscalationPolicy>()),
        ("budget", accepted::<BudgetSpec>()),
        ("request", accepted::<RequestSpec>()),
        ("roles", accepted::<RolesSpec>()),
        ("sponsors", accepted::<SponsorsSpec>()),
        ("agent", accepted::<AgentSpec>()),
        ("model", accepted::<PinnedModel>()),
        ("tool", accepted::<ToolGrant>()),
        ("mcp", accepted::<McpGrant>()),
        ("http", accepted::<HttpGrant>()),
        ("skill", accepted::<SkillSpec>()),
        ("desk", accepted::<DeskSpec>()),
        ("room", accepted::<RoomSpec>()),
        ("binding", accepted::<BindingSpec>()),
        ("binding_resource", accepted::<ConnectionRef>()),
        ("responder", accepted::<ResponderSpec>()),
        ("template", accepted::<TemplateBindingSpec>()),
        ("procedure_binding", accepted::<ProcedureBindingSpec>()),
        ("schedule", accepted::<ScheduleSpec>()),
        ("webhook_trigger", accepted::<WebhookTriggerSpec>()),
        ("change_watcher", accepted::<ChangeWatcherSpec>()),
        ("procedure", accepted::<ProcedureSpec>()),
        ("procedure_operation", accepted::<ProcedureOperationSpec>()),
        ("http_operation", accepted::<HttpConnectionOperationSpec>()),
    ]
}

#[test]
fn blueprint_docs_fields_match_the_parser_both_ways() {
    let tables = tables();
    for (name, parser) in &tables {
        assert!(!parser.is_empty(), "{name}: no fields read from the parser");
        let docs = documented(&format!("<!-- blueprint-fields: {name} -->"));
        let undocumented: Vec<_> = parser.difference(&docs).collect();
        let unparsed: Vec<_> = docs.difference(parser).collect();
        assert!(
            undocumented.is_empty() && unparsed.is_empty(),
            "{name}: the parser accepts {undocumented:?} the docs do not list; the docs list {unparsed:?} the parser refuses"
        );
    }
    // Every field table in the docs is one of these, so none is left unchecked.
    let markers: BTreeSet<&str> = DOCUMENT
        .match_indices("<!-- blueprint-fields: ")
        .map(|(at, marker)| {
            let rest = &DOCUMENT[at + marker.len()..];
            &rest[..rest.find(" -->").unwrap()]
        })
        .collect();
    let checked: BTreeSet<&str> = tables.iter().map(|(name, _)| *name).collect();
    assert_eq!(markers, checked);
}

#[test]
fn blueprint_docs_fields_list_every_omission_kind() {
    let error = serde_json::from_str::<Omission>(&format!(r#"{{"kind": "{UNKNOWN}"}}"#))
        .expect_err("an unknown kind is refused")
        .to_string();
    assert!(error.contains("unknown variant"), "{error}");
    assert_eq!(documented("<!-- blueprint-omissions -->"), expected(&error));
}
