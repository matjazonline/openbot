//! Carried procedures in the pure plan (plan 10 p04 B2): who may change one, and that an
//! entry equal to its publication plans nothing whatever its compile says (B2-F1).
use super::*;

const SOURCE: &str = "format_version: 1\n";

fn live(id: Uuid, managing: DepartmentId) -> PlanProcedure {
    PlanProcedure {
        id,
        archived: false,
        agent_owned: false,
        revision: 1,
        published: Some(PublishedProcedure {
            version: Uuid::new_v4(),
            content_hash: "hash".into(),
            title: "Acknowledge".into(),
            description: String::new(),
            source: SOURCE.into(),
            operations: Some(Vec::new()),
            requirements: Vec::new(),
            resource_requirements: Vec::new(),
            audit: None,
        }),
        unpublished_draft: false,
        managing_units: vec![managing],
    }
}

fn carrying(id: Uuid, title: &str) -> String {
    format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {id}\n      title: \
         {title}\n      source: |\n        format_version: 1\n"
    )
}

/// An export writes every procedure its units manage, including one this build's read cannot
/// compile (an HTTP, MCP or memory step). Equal to its publication, it plans nothing; changed,
/// the compile's diagnostic refuses it.
#[test]
fn blueprint_procedure_an_unchanged_entry_plans_nothing_even_when_its_compile_refuses() {
    let world = World::new();
    let mut inputs = world.against(world.team);
    let id = Uuid::new_v4();
    inputs.procedures.push(live(id, world.team));
    inputs.carried.push(CarriedProcedure {
        id,
        source: SOURCE.into(),
        compiled: Err(CarriedDiagnostic {
            code: "compile.step_kind".into(),
            message: "this deployment does not run memory steps".into(),
            field: None,
            path: None,
        }),
    });
    assert_eq!(operations(&carrying(id, "Acknowledge"), &inputs), vec![]);
    assert_eq!(
        refusals(&carrying(id, "Answer"), &inputs),
        vec![(
            RefusalCode::Invalid,
            format!("unit.procedures[{id}].source")
        )],
    );
}

/// A carried procedure that exists is its management set's to change (gate r2.3): the preview
/// marks it for a manager of one of those units, and for no one else.
#[test]
fn blueprint_procedure_permitted_follows_the_definitions_management_set() {
    let world = World::new();
    let mut inputs = world.against(world.team);
    let id = Uuid::new_v4();
    inputs
        .procedures
        .push(crate::application::ports::blueprint::PlanProcedure {
            id,
            archived: false,
            agent_owned: false,
            revision: 1,
            published: None,
            unpublished_draft: false,
            managing_units: vec![world.team],
        });
    let step = crate::application::blueprint::operation::Step {
        operation: Operation::SetScheduleEnabled {
            schedule: Uuid::new_v4(),
            enabled: false,
        },
        authority: Authority::Definition(id),
    };
    let viewer = |managed: &[DepartmentId]| super::super::Viewer {
        managed: managed.iter().copied().collect(),
        owner: false,
        company_admin: false,
        principal: None,
    };
    assert!(super::super::permitted(
        &step,
        &viewer(&[world.team]),
        &inputs
    ));
    assert!(!super::super::permitted(
        &step,
        &viewer(&[world.root]),
        &inputs
    ));
    let unknown = crate::application::blueprint::operation::Step {
        authority: Authority::Definition(Uuid::new_v4()),
        ..step
    };
    assert!(!super::super::permitted(
        &unknown,
        &viewer(&[world.team]),
        &inputs
    ));
}
