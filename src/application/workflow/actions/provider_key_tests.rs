use super::*;
use crate::application::agent::{AgentToolOrigin, ToolCallOrigin};
use crate::application::workflow::actions::{ActionScope, ActionTarget, tests::request};
use crate::domain::workflow::{CompanyId, ExecutionId, TypeName};
use crate::entities::agent_capability::{
    AgentBindingId, AgentId, AgentRevisionId, DependencyManifestId,
};
use serde_json::json;
use uuid::Uuid;

fn scope() -> ProviderKeyScope {
    ProviderKeyScope {
        child_path: Vec::new(),
        lineage_root: RunId::new(Uuid::from_u128(10)),
        workflow: WorkflowId::new(Uuid::from_u128(11)),
        step: "publish".into(),
    }
}

fn action_scope(run: u128, execution: u128) -> ActionScope {
    ActionScope {
        company: CompanyId::new(Uuid::from_u128(1)),
        run: RunId::new(Uuid::from_u128(run)),
        execution: ExecutionId::new(Uuid::from_u128(execution)),
    }
}

fn frozen(request: crate::application::workflow::actions::ActionRequest) -> FrozenAction {
    super::super::freeze::freeze(request).unwrap()
}

fn base() -> crate::application::workflow::actions::ActionRequest {
    let mut request = request(action_scope(2, 3));
    // The fixture targets its own execution; a provider target is fixed across runs.
    request.target = ActionTarget::Connection {
        resource: Uuid::from_u128(4),
        resource_kind: TypeName::parse("mcp").unwrap(),
    };
    request
}

fn key(
    scope: &ProviderKeyScope,
    request: crate::application::workflow::actions::ActionRequest,
) -> String {
    provider_key(scope, &frozen(request))
        .unwrap()
        .unwrap()
        .as_str()
        .to_owned()
}

#[test]
fn provider_key_is_shared_by_every_run_and_execution_of_one_lineage() {
    let first = key(&scope(), base());
    assert!(first.starts_with("openbot-write:v1:"));
    assert_eq!(first.len(), "openbot-write:v1:".len() + 64);
    // A rerun or a retried execution: new run and execution ids, same lineage root.
    let mut rerun = base();
    rerun.scope = action_scope(20, 30);
    assert_eq!(key(&scope(), rerun), first);
    // Policy and agent revisions change between attempts without making a new write.
    let mut reviewed = base();
    reviewed.contract.policy.policy_revision = 7;
    assert_eq!(key(&scope(), reviewed), first);
}

#[test]
fn provider_key_changes_with_each_part_of_the_logical_write() {
    let first = key(&scope(), base());
    let mut changed = Vec::new();
    let mut lineage = scope();
    lineage.lineage_root = RunId::new(Uuid::from_u128(99));
    changed.push(("lineage", key(&lineage, base())));
    let mut workflow = scope();
    workflow.workflow = WorkflowId::new(Uuid::from_u128(99));
    changed.push(("workflow", key(&workflow, base())));
    let mut step = scope();
    step.step = "other".into();
    changed.push(("step", key(&step, base())));
    let mut arguments = base();
    arguments.arguments = json!({"value":2});
    changed.push(("arguments", key(&scope(), arguments)));
    let mut target = base();
    target.target = ActionTarget::Connection {
        resource: Uuid::from_u128(99),
        resource_kind: TypeName::parse("mcp").unwrap(),
    };
    changed.push(("target", key(&scope(), target)));
    let mut company = base();
    company.scope.company = CompanyId::new(Uuid::from_u128(99));
    company.contract.company_id = company.scope.company;
    changed.push(("company", key(&scope(), company)));
    let mut agent = base();
    agent.context.origin = ToolCallOrigin::Agent(AgentToolOrigin {
        manifest: DependencyManifestId::new(Uuid::from_u128(5)),
        agent: AgentId::new(Uuid::from_u128(6)),
        revision: AgentRevisionId::new(Uuid::from_u128(7)),
        binding: AgentBindingId::new(Uuid::from_u128(8)),
    });
    let by_agent = key(&scope(), agent.clone());
    changed.push(("origin", by_agent.clone()));
    for (part, value) in &changed {
        assert_ne!(value, &first, "{part}");
    }
    // Only the agent identifies an agent call; a republished revision is the same write.
    if let ToolCallOrigin::Agent(origin) = &mut agent.context.origin {
        origin.revision = AgentRevisionId::new(Uuid::from_u128(70));
        origin.manifest = DependencyManifestId::new(Uuid::from_u128(50));
    }
    assert_eq!(key(&scope(), agent), by_agent);
}

#[test]
fn provider_key_is_absent_for_reads_and_refuses_an_invalid_step() {
    let mut read = base();
    read.contract.policy.effect = ActionEffect::Read;
    assert!(provider_key(&scope(), &frozen(read)).unwrap().is_none());
    for step in [String::new(), "s".repeat(129)] {
        let mut invalid = scope();
        invalid.step = step;
        assert!(provider_key(&invalid, &frozen(base())).is_err());
    }
}

#[test]
fn author_key_replaces_the_lineage_key_and_stays_scoped_to_company_target_and_tool() {
    use crate::application::workflow::actions::AuthorIdempotencyKey;
    let authored = |request: &mut crate::application::workflow::actions::ActionRequest| {
        request.idempotency = Some(AuthorIdempotencyKey::parse("ad-42:2026-12-15T10").unwrap());
    };
    let mut first = base();
    authored(&mut first);
    let first_key = key(&scope(), first);
    assert_ne!(first_key, key(&scope(), base()));
    // Another lineage, step and arguments: the same business write.
    let mut elsewhere = scope();
    elsewhere.lineage_root = RunId::new(Uuid::from_u128(77));
    elsewhere.step = "other".into();
    let mut other = base();
    authored(&mut other);
    other.arguments = json!({"value":9});
    assert_eq!(key(&elsewhere, other), first_key);
    let mut company = base();
    authored(&mut company);
    company.scope.company = CompanyId::new(Uuid::from_u128(99));
    company.contract.company_id = company.scope.company;
    assert_ne!(
        key(&scope(), company),
        first_key,
        "keys never collide across companies"
    );
    let mut different = base();
    different.idempotency = Some(AuthorIdempotencyKey::parse("ad-43").unwrap());
    assert_ne!(key(&scope(), different), first_key);
    for invalid in ["", "has space", &"x".repeat(129)] {
        assert!(AuthorIdempotencyKey::parse(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn provider_key_uses_each_ancestor_step_call_kind_and_position() {
    let segment = |step: &str, kind, position| ProviderChildPosition {
        parent_workflow: WorkflowId::new(Uuid::from_u128(100)),
        parent_step: StepId::parse(step).unwrap(),
        kind,
        position,
    };
    let inner = segment("draft", ProviderChildKind::Round, 1);
    let mut original = scope();
    original.child_path = vec![
        segment("review", ProviderChildKind::Round, 1),
        inner.clone(),
    ];
    let first = key(&original, base());
    let mut rerun = base();
    rerun.scope = action_scope(50, 51);
    assert_eq!(first, key(&original, rerun));

    for outer in [
        segment("review", ProviderChildKind::Round, 2),
        segment("another-review", ProviderChildKind::Round, 1),
        segment("review", ProviderChildKind::WorkflowTool, 1),
        segment("review", ProviderChildKind::ChannelCall, 1),
    ] {
        let mut other = scope();
        other.child_path = vec![outer, inner.clone()];
        assert_ne!(first, key(&other, base()));
    }
}
