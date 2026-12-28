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

#[test]
fn blueprint_procedure_optional_http_plan_preserves_or_removes_exact_named_resources() {
    use crate::application::ports::blueprint::LiveBindingResource;
    use crate::domain::workflow::{ResourceName, ResourceRequirement};
    use crate::entities::value_objects::HttpConnectionSlug;

    let codes = |source: &str, inputs: &PlanInputs| -> Vec<RefusalCode> {
        refusals(source, inputs)
            .into_iter()
            .map(|(code, _)| code)
            .collect()
    };
    let procedure = Uuid::new_v4();
    let mut inputs = binding_world(|_, _, _, _| Vec::new());
    let owning = inputs
        .units
        .iter()
        .find(|unit| unit.department.slug.as_str() == "team")
        .unwrap();
    let desk = owning.own_desk.unwrap();
    let team = owning.department.id;
    let mut existing = live(procedure, team);
    let version = existing.published.as_ref().unwrap().version;
    let name = |slot: &str| ResourceName::parse(slot).unwrap();
    let optional = ResourceRequirement {
        slot: name("crm"),
        kind: TypeName::parse("http").unwrap(),
        optional: true,
        contract: None,
        spreadsheets: Default::default(),
    };
    existing
        .published
        .as_mut()
        .unwrap()
        .resource_requirements
        .push(optional.clone());
    inputs.procedures.push(existing);
    let stated = own_desk_bindings(&format!("      - procedure: {{id: {procedure}}}\n"));
    let create = operations(&stated, &inputs);
    assert!(
        create
            .iter()
            .any(|op| matches!(op,Operation::CreateBinding {resources,..} if resources.is_empty()))
    );
    let mut pinned = crate::application::blueprint::export_tests::live_binding(
        desk,
        LiveBindingForm::Procedure,
        inputs.actor.unwrap(),
    );
    pinned.definition = procedure;
    pinned.version = version;
    inputs.bindings.push(pinned);
    assert_eq!(operations(&stated, &inputs), vec![]);

    let crm = LiveBindingResource::Http {
        id: Uuid::new_v4(),
        slug: HttpConnectionSlug::from("crm"),
    };
    inputs.bindings[0]
        .resources
        .insert(name("crm"), crm.clone());
    assert_eq!(operations(&stated, &inputs), vec![]);
    let remove = format!("{stated}        resources: {{}}\n");
    assert!(operations(&remove,&inputs).iter().any(|op| matches!(op,Operation::UpdateBinding {changes,..}
        if changes.resources.as_ref().is_some_and(|change| change.from.len()==1 && change.to.is_empty()))));
    inputs.bindings[0].resources.clear();
    inputs.bindings[0].resources.insert(name("unrelated"), crm);
    assert_eq!(codes(&stated, &inputs), [RefusalCode::BindingResources]);
    let wrong = format!("{stated}        resources: {{unrelated: {{http: crm}}}}\n");
    assert_eq!(codes(&wrong, &inputs), [RefusalCode::Invalid]);
    inputs.bindings[0].resources.clear();
    inputs.procedures[0]
        .published
        .as_mut()
        .unwrap()
        .resource_requirements[0]
        .optional = false;
    assert_eq!(codes(&remove, &inputs), [RefusalCode::BindingResources]);
}
