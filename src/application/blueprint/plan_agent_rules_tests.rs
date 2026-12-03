//! What an agent's plan may not do (plan 10 p05, gate `10B-P05-D1` D1.3 r2), in the pure plan:
//! each rule refuses the operation that breaks it, and a document restating live state unchanged
//! plans nothing and is not refused.
use super::*;

/// An agent's run at `own_unit` that froze `selected`.
fn run_at(own_unit: DepartmentId, selected: &[(&World, PrincipalId)]) -> Origin {
    Origin::Agent {
        own_unit,
        selected_agents: selected
            .iter()
            .map(|(world, principal)| {
                let record = &world
                    .inputs
                    .agents
                    .iter()
                    .find(|agent| agent.record.principal == *principal)
                    .unwrap()
                    .record;
                AgentKey {
                    agent: record.id,
                    principal: record.principal,
                }
            })
            .collect(),
    }
}

fn planned_by(
    yaml: &str,
    inputs: &PlanInputs,
    origin: &Origin,
) -> Result<ChangePlan, Vec<(RefusalCode, String)>> {
    let document = parse(yaml.as_bytes(), Encoding::Yaml).expect("the test document parses");
    plan(&document, inputs, origin, &catalogue())
        .expect("no serialization failure")
        .map_err(|refusals| {
            refusals
                .list
                .into_iter()
                .map(|refusal| (refusal.code, refusal.path))
                .collect()
        })
}

fn refused_by(yaml: &str, inputs: &PlanInputs, origin: &Origin) -> Vec<(RefusalCode, String)> {
    match planned_by(yaml, inputs, origin) {
        Ok(plan) => panic!("expected refusals, got {:#?}", plan.steps),
        Err(refusals) => refusals,
    }
}

#[test]
fn blueprint_plan_agent_rules_refuse_a_target_outside_the_run_unit() {
    let mut world = World::new();
    let lab = world.unit("lab", world.root);
    let yaml = "format_version: 1\nunit: {slug: team, charter: Ours.}\n";
    let inputs = world.inputs();
    assert_eq!(
        refused_by(yaml, &inputs, &run_at(lab, &[])),
        [(RefusalCode::OutsideRunUnit, "unit".to_owned())],
        "a sibling's run does not plan here"
    );
    // The run's own unit and every unit above the target's chain contain it.
    for own_unit in [world.team, world.root] {
        assert!(planned_by(yaml, &inputs, &run_at(own_unit, &[])).is_ok());
    }
}

#[test]
fn blueprint_plan_agent_rules_refuse_a_change_to_the_runs_own_agents() {
    let mut world = World::new();
    let team = world.team;
    let scout = world.agent("scout", team);
    world.agent("other", team);
    world.unit("lab", team);
    let inputs = world.inputs();
    let origin = run_at(team, &[(&world, scout)]);
    let renamed =
        "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: scout, name: Renamed}]\n";
    assert_eq!(
        refused_by(renamed, &inputs, &origin),
        [(RefusalCode::SelfChange, "operations[0]".to_owned())]
    );
    // Moving it to a unit below (one home, plan 11 02A) changes it too.
    let moved = "format_version: 1\nunit:\n  slug: team\n  members: [other]\n  units: [{slug: lab, members: [scout]}]\n";
    assert_eq!(
        refused_by(moved, &inputs, &origin),
        [(RefusalCode::SelfChange, "operations[0]".to_owned())]
    );
    // An agent the run did not freeze may be changed.
    let other_renamed =
        "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: other, name: Renamed}]\n";
    assert!(planned_by(other_renamed, &inputs, &origin).is_ok());
}

/// B1-R1-F3: a new unit led by one of the run's agents assigns it a role, and archiving the
/// run's own unit takes its agents' placements and desks; a child unit's archive is not refused.
#[test]
fn blueprint_plan_agent_rules_refuse_leading_a_new_unit_or_archiving_the_runs_unit() {
    let mut world = World::new();
    let team = world.team;
    let scout = world.agent("scout", team);
    world.unit("lab", team);
    let inputs = world.inputs();
    let origin = run_at(team, &[(&world, scout)]);
    let led = "format_version: 1\nunit:\n  slug: team\n  units: [{slug: crew, name: Crew, \
               roles: {lead: scout}}]\n";
    let refused = refused_by(led, &inputs, &origin);
    assert!(
        refused
            .iter()
            .any(|(code, path)| *code == RefusalCode::SelfChange && path.starts_with("operations[")),
        "{refused:?}"
    );
    assert!(planned_by(led, &inputs, &Origin::Person).is_ok());
    let own = "format_version: 1\nunit: {slug: team, archived: true}\n";
    assert!(
        refused_by(own, &inputs, &origin)
            .contains(&(RefusalCode::SelfChange, "operations[0]".to_owned()))
    );
    let child = "format_version: 1\nunit:\n  slug: team\n  units: [{slug: lab, archived: true}]\n";
    assert!(planned_by(child, &inputs, &origin).is_ok());
}

#[test]
fn blueprint_plan_agent_rules_refuse_opening_a_unit_to_outsiders() {
    let world = World::new();
    let inputs = world.inputs();
    let origin = run_at(world.team, &[]);
    for yaml in [
        "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: greeter, name: Greeter, \
         open_to_public: true}]\n",
        "format_version: 1\nunit:\n  slug: team\n  desks: [{slug: front, name: Front, access: \
         public}]\n",
        "format_version: 1\nunit:\n  slug: team\n  desks: [{slug: front, name: Front, \
         third_parties: true}]\n",
        "format_version: 1\nunit:\n  slug: team\n  desks: [{slug: front, name: Front, allowlist: \
         [guest@example.com]}]\n",
    ] {
        let refused = refused_by(yaml, &inputs, &origin);
        assert!(
            refused.contains(&(RefusalCode::PublicAccess, "operations[0]".to_owned())),
            "{yaml}: {refused:?}"
        );
        assert!(
            planned_by(yaml, &inputs, &Origin::Person).is_ok(),
            "a person may: {yaml}"
        );
    }
}

#[test]
fn blueprint_plan_agent_rules_refuse_granting_a_provisioning_tool() {
    let world = World::new();
    let inputs = world.inputs();
    let yaml = "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: maker, name: Maker, \
                tools: [{builtin: create_agent}]}]\n";
    assert_eq!(
        refused_by(yaml, &inputs, &run_at(world.team, &[])),
        [(RefusalCode::ProvisioningGrant, "operations[0]".to_owned())]
    );
    // A person's plan refuses it too, as the product's agent save would at apply (p07,
    // 10B-C007 item 15).
    assert_eq!(
        refused_by(yaml, &inputs, &Origin::Person),
        [(RefusalCode::ProvisioningGrant, "operations[0]".to_owned())]
    );
}

/// A held provisioning tool is kept under its alias and refused under another, which the agent
/// save would take as a new binding (10B-P07-B1-R1-S1).
#[test]
fn blueprint_plan_agent_rules_a_held_provisioning_tool_keeps_its_alias() {
    let mut world = World::new();
    let team = world.team;
    let maker = world.agent("maker", team);
    world.agent_mut(maker).record.bindings = vec![BindingRecord::Builtin {
        alias: crate::application::blueprint::export_tests::alias("apply_blueprint"),
        tool: crate::entities::agent_capability::AgentBuiltinTool::ApplyBlueprint,
    }];
    let inputs = world.inputs();
    let kept = "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: maker, tools: \
                [{builtin: apply_blueprint}]}]\n";
    assert_eq!(
        planned_by(kept, &inputs, &Origin::Person).unwrap().steps,
        Vec::new()
    );
    let renamed = "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: maker, tools: \
                   [{builtin: apply_blueprint, alias: propose_setup}]}]\n";
    assert_eq!(
        refused_by(renamed, &inputs, &Origin::Person),
        [(RefusalCode::ProvisioningGrant, "operations[0]".to_owned())]
    );
}

/// The rules look at planned operations, not stated fields: restating the run's own agent, an
/// agent already open to the public and the live member list plans nothing and is accepted.
#[test]
fn blueprint_plan_agent_rules_accept_an_unchanged_restatement() {
    let mut world = World::new();
    let team = world.team;
    let scout = world.agent("scout", team);
    world.agent_mut(scout).record.open_to_public = true;
    let inputs = world.inputs();
    let yaml = "format_version: 1\nunit:\n  slug: team\n  members: [scout]\n  agents: [{slug: \
                scout, open_to_public: true}]\n";
    let plan = planned_by(yaml, &inputs, &run_at(team, &[(&world, scout)])).unwrap();
    assert_eq!(plan.steps, Vec::new());
}

/// D1.9 r7: an archive costs its weight plus the contents the read counted under it, and one
/// too large for any apply is refused with where it is done instead.
#[test]
fn blueprint_plan_an_archive_costs_its_subtree() {
    let archive =
        "format_version: 1\nunit:\n  slug: team\n  units:\n    - {slug: lab, archived: true}\n";
    let lab_holding = |contents: u32| {
        let mut world = World::new();
        let lab = world.unit("lab", world.team);
        world.unit_mut(lab).contents = Some(contents);
        world.inputs()
    };
    let cost = |inputs: &PlanInputs| {
        let plan = planned_by(archive, inputs, &Origin::Person).unwrap();
        super::super::cost::cost(&plan.steps, inputs)
    };
    assert_eq!(cost(&lab_holding(0)), 12);
    assert_eq!(cost(&lab_holding(5)), 12 + 3 * 5);
    // The names say which units the read counts: an archived one.
    let document = parse(archive.as_bytes(), Encoding::Yaml).unwrap();
    assert!(names(&document).units.iter().any(|unit| unit.archived));
    let refused = plan(&document, &lab_holding(125), &Origin::Person, &catalogue())
        .unwrap()
        .unwrap_err();
    assert_eq!(refused.list.len(), 1, "{refused:?}");
    assert_eq!(refused.list[0].code, RefusalCode::TooLarge);
    assert!(
        refused.list[0].message.contains("its own archive action"),
        "{}",
        refused.list[0].message
    );
}
