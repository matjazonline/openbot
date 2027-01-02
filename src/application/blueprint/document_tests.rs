//! `blueprint_document_` (plan 10, 01A/01B focused checks): the format, its bounds, its two
//! encodings and its digest, without a database.
use serde_json::{Value, json};

use super::canonical::{canonical_json, document_digest};
use super::document::{
    AgentModel, Blueprint, EscalationSpec, GrantSource, Holder, Omission, TargetDate,
};
use super::parse::{
    Encoding, MAX_AGENTS, MAX_DOCUMENT_BYTES, MAX_DOCUMENT_NESTING, MAX_OMITTED, MAX_UNITS, parse,
};
use crate::app_error::AppError;

const YAML: &str = r#"
format_version: 1
unit:
  slug: launch-x
  name: Launch X
  kind: goal
  target_date: 2027-03-01
  charter: "Ship X to fifty pilot customers by March: *all* of them & on time."
  escalation: {notify: sponsor, hops: 2}
  roles:
    lead: launch-pm
    reviewers: [marko, ana]
    sponsors: {decider: ana, informed: [marko]}
  members: [launch-pm, ana, marko]
  budgets: [{period: month, cap_micros: 400000000}, {period: day, cap_micros: 20000000}]
  skills:
    - slug: launch-checklist
      name: Launch checklist
      description: Steps every launch task follows.
      instructions: |
        1. Check the list.
        2. Ship it.
      required_tools: [crm.lookup, calendar.find]
  agents:
    - slug: launch-pm
      name: Launch PM
      model: {provider: openai, model: gpt-4o}
      prompt: |
        Run the launch.
      skills: [launch-checklist, shared-style]
      tools:
        - {builtin: message.send}
        - {mcp: {connection: crm, operation: lookup}, alias: crm_lookup}
        - {existing: weather}
      open_to_public: false
      native_permissions: auto
  desk:
    slug: launch-x
    name: Launch X
    access: members
  desks:
    - slug: launch-x-reports
      name: Launch reports
      aliases: [reports, launch-reports]
      allowlist: [partner@example.com]
      access: public
      enabled: true
      third_parties: false
  rooms:
    - slug: launch-war-room
      name: War room
      roster: [marko, launch-pm]
  units:
    - slug: launch-x-research
      name: Research
      description: ""
"#;

/// The same document in JSON, with keys and every set in another order.
fn same_in_json() -> Value {
    json!({
        "unit": {
            "units": [{"description": "", "name": "Research", "slug": "launch-x-research"}],
            "rooms": [{"roster": ["launch-pm", "marko"], "name": "War room", "slug": "launch-war-room"}],
            "desks": [{
                "third_parties": false, "enabled": true, "access": "public",
                "allowlist": ["partner@example.com"], "aliases": ["launch-reports", "reports"],
                "name": "Launch reports", "slug": "launch-x-reports"
            }],
            "desk": {"access": "members", "name": "Launch X", "slug": "launch-x"},
            "agents": [{
                "native_permissions": "auto", "open_to_public": false,
                "tools": [
                    {"builtin": "message.send"},
                    {"alias": "crm_lookup", "mcp": {"operation": "lookup", "connection": "crm"}},
                    {"existing": "weather"}
                ],
                "skills": ["launch-checklist", "shared-style"],
                "prompt": "Run the launch.\n",
                "model": {"model": "gpt-4o", "provider": "openai"},
                "name": "Launch PM", "slug": "launch-pm"
            }],
            "skills": [{
                "required_tools": ["calendar.find", "crm.lookup"],
                "instructions": "1. Check the list.\n2. Ship it.\n",
                "description": "Steps every launch task follows.",
                "name": "Launch checklist", "slug": "launch-checklist"
            }],
            "budgets": [{"cap_micros": 20000000_u64, "period": "day"}, {"period": "month", "cap_micros": 400000000_u64}],
            "members": ["marko", "ana", "launch-pm"],
            "roles": {
                "sponsors": {"informed": ["marko"], "decider": "ana"},
                "reviewers": ["ana", "marko"],
                "lead": "launch-pm"
            },
            "escalation": {"hops": 2, "notify": "sponsor"},
            "charter": "Ship X to fifty pilot customers by March: *all* of them & on time.",
            "target_date": "2027-03-01",
            "kind": "goal",
            "name": "Launch X",
            "slug": "launch-x"
        },
        "format_version": 1
    })
}

fn yaml() -> Blueprint {
    parse(YAML.as_bytes(), Encoding::Yaml).expect("the sample parses")
}

fn json_doc(value: &Value) -> Result<Blueprint, AppError> {
    parse(&serde_json::to_vec(value).unwrap(), Encoding::Json)
}

fn refusal(result: Result<Blueprint, AppError>) -> String {
    match result {
        Err(AppError::BadRequest(message)) => message,
        other => panic!("expected a bad request, got {other:?}"),
    }
}

fn assert_invalid(result: Result<Blueprint, AppError>, path: &str, needle: &str) {
    let message = refusal(result);
    assert!(
        message.starts_with(&format!("blueprint.invalid: {path}")),
        "expected blueprint.invalid at {path}, got {message}"
    );
    assert!(message.contains(needle), "expected {needle:?} in {message}");
}

fn minimal() -> Value {
    json!({"format_version": 1, "unit": {"slug": "team"}})
}

#[test]
fn blueprint_document_yaml_and_json_parse_to_equal_values_and_one_digest() {
    let from_yaml = yaml();
    let from_json = json_doc(&same_in_json()).expect("the JSON form parses");
    assert_eq!(from_yaml, from_json);
    assert_eq!(
        document_digest(&from_yaml).unwrap(),
        document_digest(&from_json).unwrap()
    );
    assert_eq!(
        canonical_json(&from_yaml).unwrap(),
        canonical_json(&from_json).unwrap()
    );
    // Values the clearing words and the typed fields carry.
    let unit = &from_yaml.unit;
    assert_eq!(unit.units[0].description.as_deref(), Some(""));
    assert!(matches!(unit.target_date, Some(TargetDate::Date(_))));
    assert!(matches!(unit.escalation, Some(EscalationSpec::Policy(_))));
    let agent = &unit.agents[0];
    assert!(matches!(agent.model, Some(AgentModel::Pinned(_))));
    let tools = agent.tools.as_ref().unwrap();
    assert!(matches!(tools[0].source, GrantSource::Builtin(_)));
    assert!(matches!(tools[1].source, GrantSource::Mcp(_)));
    assert!(matches!(tools[2].source, GrantSource::Existing(_)));
    // Ordered lists keep their order; sets are sorted.
    assert_eq!(
        agent.skills.as_ref().unwrap()[0].as_str(),
        "launch-checklist"
    );
    assert_eq!(
        unit.members.as_ref().unwrap(),
        &["ana", "launch-pm", "marko"]
            .map(crate::entities::value_objects::PrincipalSlug::from)
            .to_vec()
    );
}

#[test]
fn blueprint_document_digest_is_stable_under_order_and_changes_with_any_stated_value() {
    let base = document_digest(&yaml()).unwrap();
    // Reordering an ordered list is a change.
    let mut reordered = same_in_json();
    reordered["unit"]["agents"][0]["tools"]
        .as_array_mut()
        .unwrap()
        .swap(0, 2);
    assert_ne!(
        document_digest(&json_doc(&reordered).unwrap()).unwrap(),
        base
    );
    let mut skills = same_in_json();
    skills["unit"]["agents"][0]["skills"]
        .as_array_mut()
        .unwrap()
        .reverse();
    assert_ne!(document_digest(&json_doc(&skills).unwrap()).unwrap(), base);
    // Every kind of stated value changes it.
    for (pointer, value) in [
        ("/unit/name", json!("Launch Y")),
        ("/unit/charter", json!("Different.")),
        ("/unit/members/0", json!("someone")),
        ("/unit/budgets/0/cap_micros", json!(21000000)),
        ("/unit/agents/0/prompt", json!("Run it differently.")),
        ("/unit/agents/0/open_to_public", json!(true)),
        ("/unit/desks/0/enabled", json!(false)),
        ("/unit/rooms/0/roster/0", json!("ana")),
        ("/unit/skills/0/instructions", json!("Other.")),
        ("/unit/units/0/name", json!("Studies")),
    ] {
        let mut changed = same_in_json();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert_ne!(
            document_digest(&json_doc(&changed).unwrap()).unwrap(),
            base,
            "{pointer}"
        );
    }
    // Stating a field that was absent is a change too: absent means "leave it".
    let mut stated = same_in_json();
    stated["unit"]["units"][0]["charter"] = json!("Research the market.");
    assert_ne!(document_digest(&json_doc(&stated).unwrap()).unwrap(), base);
    // `omitted` is informational.
    let mut informational = same_in_json();
    informational["omitted"] =
        json!([{"kind": "knowledge_documents", "unit": "launch-x", "count": 3}]);
    let with_omitted = json_doc(&informational).unwrap();
    assert_eq!(
        with_omitted.omitted,
        vec![Omission::KnowledgeDocuments {
            unit: "launch-x".into(),
            count: 3
        }]
    );
    assert_eq!(document_digest(&with_omitted).unwrap(), base);
}

/// Pins the digest's construction (canonical compact JSON with ordered keys, no `omitted`), so a
/// change to it is a visible decision rather than a silent one.
#[test]
fn blueprint_document_digest_of_a_fixed_document_is_pinned() {
    let document = json_doc(&json!({
        "format_version": 1,
        "unit": {"slug": "team", "name": "Team", "members": ["b", "a"]},
        "omitted": [{"kind": "archived_unit", "unit": "old"}]
    }))
    .unwrap();
    let canonical =
        r#"{"format_version":1,"unit":{"members":["a","b"],"name":"Team","slug":"team"}}"#;
    use sha2::{Digest, Sha256};
    assert_eq!(
        document_digest(&document).unwrap(),
        format!("{:x}", Sha256::digest(canonical.as_bytes()))
    );
    assert_eq!(document_digest(&document).unwrap(), PINNED_DIGEST);
}

const PINNED_DIGEST: &str = "d24b145319bdee954e15bc6add22555fde32c470373a7bf2f6652c29f7093d53";

#[test]
fn blueprint_document_refuses_unknown_fields_and_other_versions_with_the_path() {
    let mut unknown = same_in_json();
    unknown["unit"]["agents"][0]["temperature"] = json!(0.2);
    assert_invalid(json_doc(&unknown), "unit.agents[0]", "temperature");
    let mut top = minimal();
    top["procedures"] = json!([]);
    assert_invalid(json_doc(&top), "procedures", "unknown field");
    // `procedures` is a unit's field since plan 10 p04 (04C); a unit has no `workflows`.
    let mut unit_workflows = minimal();
    unit_workflows["unit"]["workflows"] = json!([]);
    assert_invalid(json_doc(&unit_workflows), "unit.workflows", "unknown field");
    // `default_model` is not a v1 field (gate r2, F2).
    let mut model = minimal();
    model["unit"]["default_model"] = json!({"provider": "openai", "model": "gpt-4o"});
    assert_invalid(json_doc(&model), "unit.default_model", "unknown field");
    let mut grant = same_in_json();
    grant["unit"]["agents"][0]["tools"][0]["http"] = json!({"connection": "x", "operation": "y"});
    assert_invalid(json_doc(&grant), "unit.agents[0].tools[0]", "http");
    for version in [json!(2), json!(0), json!("1")] {
        let mut other = minimal();
        other["format_version"] = version;
        assert_invalid(json_doc(&other), "format_version", "");
    }
    let mut missing = minimal();
    missing.as_object_mut().unwrap().remove("format_version");
    assert_invalid(json_doc(&missing), "$", "format_version");
    // YAML gets the same paths.
    let yaml = YAML.replace(
        "      native_permissions: auto",
        "      native_permissions: auto\n      color: red",
    );
    assert_invalid(
        parse(yaml.as_bytes(), Encoding::Yaml),
        "unit.agents[0]",
        "color",
    );
}

#[test]
fn blueprint_document_refuses_explicit_null_including_yaml_empty_and_tilde() {
    for pointer in [
        "/unit/name",
        "/unit/escalation",
        "/unit/members",
        "/unit/roles/lead",
        "/unit/agents/0/model",
        "/unit/agents/0/tools",
        "/unit/desk",
        "/unit/units",
    ] {
        let mut nulled = same_in_json();
        *nulled.pointer_mut(pointer).unwrap() = Value::Null;
        let message = refusal(json_doc(&nulled));
        assert!(
            message.starts_with("blueprint.invalid: unit"),
            "{pointer}: {message}"
        );
    }
    for nulled in ["  charter:\n", "  charter: ~\n", "  charter: null\n"] {
        let yaml = YAML.replace(
            "  charter: \"Ship X to fifty pilot customers by March: *all* of them & on time.\"\n",
            nulled,
        );
        let message = refusal(parse(yaml.as_bytes(), Encoding::Yaml));
        assert!(
            message.contains("line 8: an empty value, `~` or `null` is refused"),
            "{message}"
        );
    }
    let item = "format_version: 1\nunit:\n  slug: team\n  members:\n    -\n";
    assert!(refusal(parse(item.as_bytes(), Encoding::Yaml)).contains("`null` is refused"));
    // Quoted, they are text.
    let quoted = "format_version: 1\nunit:\n  slug: team\n  description: \"~\"\n";
    assert_eq!(
        parse(quoted.as_bytes(), Encoding::Yaml)
            .unwrap()
            .unit
            .description
            .as_deref(),
        Some("~")
    );
}

#[test]
fn blueprint_document_states_clearing_with_values() {
    let document = json_doc(&json!({"format_version": 1, "unit": {
        "slug": "team", "description": "  ", "escalation": "inherit", "target_date": "none",
        "roles": {"lead": "", "sponsors": {"decider": ""}},
        "agents": [{"slug": "helper", "model": "default", "prompt": ""}]
    }}))
    .unwrap();
    let unit = &document.unit;
    assert_eq!(unit.description.as_deref(), Some(""));
    assert_eq!(unit.escalation, Some(EscalationSpec::Inherit));
    assert_eq!(unit.target_date, Some(TargetDate::None));
    let roles = unit.roles.as_ref().unwrap();
    assert_eq!(roles.lead, Some(Holder(None)));
    assert_eq!(unit.agents[0].model, Some(AgentModel::Default));
    assert_eq!(unit.agents[0].prompt.as_deref(), Some(""));
    for (pointer, value) in [
        ("/unit/escalation", json!("none")),
        ("/unit/target_date", json!("2027-13-01")),
        ("/unit/agents/0/model", json!("unit")),
    ] {
        let mut wrong = document_json(&document);
        *wrong.pointer_mut(pointer).unwrap() = value;
        assert!(
            refusal(json_doc(&wrong)).starts_with("blueprint.invalid: unit"),
            "{pointer}"
        );
    }
}

fn document_json(document: &Blueprint) -> Value {
    serde_json::to_value(document).unwrap()
}

#[test]
fn blueprint_document_grants_state_one_kind_and_reserved_aliases_stay_built_in() {
    let grant = |tool: Value| {
        let mut document = minimal();
        document["unit"]["agents"] = json!([{"slug": "helper", "tools": [tool]}]);
        json_doc(&document)
    };
    assert_invalid(
        grant(json!({"builtin": "message.send", "existing": "weather"})),
        "unit.agents[0].tools[0]",
        "exactly one",
    );
    assert_invalid(
        grant(json!({"alias": "x"})),
        "unit.agents[0].tools[0]",
        "exactly one",
    );
    assert_invalid(
        grant(json!({"existing": "weather", "alias": "w"})),
        "unit.agents[0].tools[0]",
        "existing",
    );
    assert_invalid(
        grant(json!({"builtin": "rm.rf"})),
        "unit.agents[0].tools[0]",
        "rm.rf",
    );
    assert_invalid(
        grant(
            json!({"mcp": {"connection": "crm", "operation": "lookup"}, "alias": "message.send"}),
        ),
        "unit.agents[0].tools[0].alias",
        "reserved",
    );
    grant(json!({"builtin": "message.send", "alias": "message.send"})).expect("its own name");
    let mut twice = minimal();
    twice["unit"]["agents"] = json!([{"slug": "helper", "tools": [
        {"builtin": "message.send"}, {"existing": "message.send"}
    ]}]);
    assert_invalid(json_doc(&twice), "unit.agents[0].tools[1]", "twice");
}

#[test]
fn blueprint_document_refuses_duplicates_and_shared_addresses() {
    let mut unit_twice = minimal();
    unit_twice["unit"]["units"] = json!([{"slug": "a"}, {"slug": "b", "units": [{"slug": "a"}]}]);
    assert_invalid(
        json_doc(&unit_twice),
        "unit.units[1].units[0].slug",
        "twice",
    );
    let mut skill_twice = minimal();
    skill_twice["unit"]["skills"] = json!([{"slug": "s"}]);
    skill_twice["unit"]["units"] = json!([{"slug": "a", "skills": [{"slug": "s"}]}]);
    assert_invalid(
        json_doc(&skill_twice),
        "unit.units[0].skills[0].slug",
        "twice",
    );
    let mut agent_and_room = minimal();
    agent_and_room["unit"]["agents"] = json!([{"slug": "helper"}]);
    agent_and_room["unit"]["units"] = json!([{"slug": "a", "rooms": [{"slug": "helper"}]}]);
    assert_invalid(
        json_doc(&agent_and_room),
        "unit.units[0].rooms[0].slug",
        "two things",
    );
    let mut alias_and_desk = minimal();
    alias_and_desk["unit"]["desks"] = json!([{"slug": "one", "aliases": ["two"]}, {"slug": "two"}]);
    assert_invalid(
        json_doc(&alias_and_desk),
        "unit.desks[1].slug",
        "two things",
    );
    // A created unit's own desk is at the unit's slug.
    let mut own = minimal();
    own["unit"]["desk"] = json!({"name": "Team desk"});
    own["unit"]["desks"] = json!([{"slug": "team"}]);
    assert_invalid(json_doc(&own), "unit.desks[0].slug", "two things");
    let mut no_slug = minimal();
    no_slug["unit"]["desks"] = json!([{"name": "Nameless"}]);
    assert_invalid(json_doc(&no_slug), "unit.desks[0]", "slug");
    for (pointer, value) in [
        ("/unit/members", json!(["ana", "ana"])),
        ("/unit/roles", json!({"reviewers": ["ana", "ana"]})),
        (
            "/unit/roles",
            json!({"sponsors": {"decider": "ana", "informed": ["ana"]}}),
        ),
        (
            "/unit/budgets",
            json!([{"period": "day", "cap_micros": 1}, {"period": "day", "cap_micros": 2}]),
        ),
        (
            "/unit/rooms",
            json!([{"slug": "room", "roster": ["ana", "ana"]}]),
        ),
        (
            "/unit/desks",
            json!([{"slug": "desk", "aliases": ["x", "x"]}]),
        ),
        (
            "/unit/desks",
            json!([{"slug": "desk", "allowlist": ["a@example.com", "a@example.com"]}]),
        ),
        (
            "/unit/skills",
            json!([{"slug": "s", "required_tools": ["t", "t"]}]),
        ),
        (
            "/unit/agents",
            json!([{"slug": "helper", "skills": ["s", "s"]}]),
        ),
    ] {
        let mut document = minimal();
        document["unit"][pointer.trim_start_matches("/unit/")] = value;
        let message = refusal(json_doc(&document));
        assert!(
            message.starts_with("blueprint.invalid: unit."),
            "{pointer}: {message}"
        );
    }
}

#[test]
fn blueprint_document_refuses_bad_shapes_with_the_path() {
    for (pointer, value, path) in [
        ("/unit/slug", json!("Not A Slug"), "unit.slug"),
        ("/unit/slug", json!("team-"), "unit.slug"),
        ("/unit/name", json!("   "), "unit.name"),
        ("/unit/members", json!(["an_a"]), "unit.members[0]"),
        (
            "/unit/agents",
            json!([{"slug": "under_score"}]),
            "unit.agents[0].slug",
        ),
        (
            "/unit/skills",
            json!([{"slug": "s", "instructions": " \n"}]),
            "unit.skills[0].instructions",
        ),
        (
            "/unit/desks",
            json!([{"slug": "d", "allowlist": ["@public"]}]),
            "unit.desks[0].allowlist[0]",
        ),
        (
            "/unit/desks",
            json!([{"slug": "d", "aliases": ["d"]}]),
            "unit.desks[0].aliases[0]",
        ),
        (
            "/unit/budgets",
            json!([{"period": "week", "cap_micros": 1}]),
            "unit.budgets[0].period",
        ),
        (
            "/unit/budgets",
            json!([{"period": "day", "cap_micros": 0}]),
            "unit.budgets[0].cap_micros",
        ),
        (
            "/unit/escalation",
            json!({"notify": "lead", "hops": 3}),
            "unit.escalation",
        ),
    ] {
        let mut document = minimal();
        document["unit"][pointer.trim_start_matches("/unit/")] = value;
        assert_invalid(json_doc(&document), path, "");
    }
    let mut standing = minimal();
    standing["unit"]["kind"] = json!("standing");
    standing["unit"]["target_date"] = json!("2027-01-01");
    assert_invalid(json_doc(&standing), "unit.target_date", "goal");
}

fn nested_units(depth: usize) -> Value {
    let mut unit = json!({"slug": format!("u{depth}")});
    for level in (1..depth).rev() {
        unit = json!({"slug": format!("u{level}"), "units": [unit]});
    }
    json!({"format_version": 1, "unit": unit})
}

#[test]
fn blueprint_document_enforces_each_count_and_text_bound() {
    json_doc(&nested_units(8)).expect("eight levels");
    assert_invalid(
        json_doc(&nested_units(9)),
        "unit.units[0]",
        "at most 8 deep",
    );

    let mut units = minimal();
    units["unit"]["units"] = Value::Array(
        (0..MAX_UNITS - 1)
            .map(|i| json!({"slug": format!("c{i}")}))
            .collect(),
    );
    let at_limit = json_doc(&units).expect("the root plus 31 children fit");
    assert_eq!(at_limit.unit.units.len() + 1, MAX_UNITS);
    units["unit"]["units"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slug": "over-limit"}));
    assert_invalid(json_doc(&units), "unit.units[31]", "at most 32 units");

    let mut agents = minimal();
    agents["unit"]["agents"] = Value::Array(
        (0..MAX_AGENTS)
            .map(|i| json!({"slug": format!("a{i}")}))
            .collect(),
    );
    let at_limit = json_doc(&agents).expect("64 agents fit");
    assert_eq!(at_limit.unit.agents.len(), MAX_AGENTS);
    agents["unit"]["agents"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slug": "over-limit"}));
    assert_invalid(json_doc(&agents), "unit.agents[64]", "at most 64 agents");

    let mut skills = minimal();
    skills["unit"]["skills"] =
        Value::Array((0..=64).map(|i| json!({"slug": format!("s{i}")})).collect());
    assert_invalid(json_doc(&skills), "unit.skills[64]", "at most 64 skills");

    let mut channels = minimal();
    channels["unit"]["desks"] =
        Value::Array((0..40).map(|i| json!({"slug": format!("d{i}")})).collect());
    channels["unit"]["rooms"] =
        Value::Array((0..25).map(|i| json!({"slug": format!("r{i}")})).collect());
    assert_invalid(
        json_doc(&channels),
        "unit.rooms[24]",
        "at most 64 desks and rooms",
    );

    let principals = |count: usize| -> Value {
        Value::Array((0..count).map(|i| json!(format!("p{i}"))).collect())
    };
    for (pointer, value, path, needle) in [
        ("members", principals(129), "unit.members", "at most 128"),
        (
            "roles",
            json!({"sponsors": {"decider": "ana", "informed": principals(16)}}),
            "unit.roles.sponsors",
            "16",
        ),
        (
            "rooms",
            json!([{"slug": "r", "roster": principals(65)}]),
            "unit.rooms[0].roster",
            "at most 64",
        ),
        ("charter", json!("x".repeat(4097)), "unit.charter", "4096"),
        (
            "skills",
            json!([{"slug": "s", "instructions": "x".repeat(16_385)}]),
            "unit.skills[0].instructions",
            "16384",
        ),
        (
            "skills",
            json!([{"slug": "s", "name": "é".repeat(121)}]),
            "unit.skills[0].name",
            "120",
        ),
        (
            "skills",
            json!([{"slug": "s", "description": "é".repeat(501)}]),
            "unit.skills[0].description",
            "500",
        ),
        (
            "agents",
            json!([{"slug": "a", "prompt": "x".repeat(16_385)}]),
            "unit.agents[0].prompt",
            "16384",
        ),
        (
            "agents",
            json!([{"slug": "a", "tools": (0..33).map(|i| json!({"existing": format!("t{i}")})).collect::<Vec<_>>()}]),
            "unit.agents[0].tools",
            "32",
        ),
        (
            "agents",
            json!([{"slug": "a", "skills": (0..17).map(|i| format!("s{i}")).collect::<Vec<_>>()}]),
            "unit.agents[0].skills",
            "16",
        ),
    ] {
        let mut document = minimal();
        document["unit"][pointer] = value;
        assert_invalid(json_doc(&document), path, needle);
    }
    let mut omitted = minimal();
    omitted["omitted"] = Value::Array(
        (0..=MAX_OMITTED)
            .map(|i| json!({"kind": "archived_unit", "unit": format!("old{i}")}))
            .collect(),
    );
    assert_invalid(json_doc(&omitted), "omitted", "256");
}

#[test]
fn blueprint_document_bounds_raw_and_canonical_bytes() {
    let mut raw = serde_json::to_vec(&minimal()).unwrap();
    raw.resize(MAX_DOCUMENT_BYTES, b' ');
    parse(&raw, Encoding::Json).expect("exactly the raw byte limit fits");
    raw.push(b' ');
    let message = refusal(parse(&raw, Encoding::Json));
    assert!(
        message.starts_with("blueprint.too_large: the document is"),
        "{message}"
    );

    // Quotes in a YAML block occupy two bytes per character in canonical JSON.
    let yaml_with_payload = |bytes| {
        let mut yaml = String::from("format_version: 1\nunit:\n  slug: team\n  agents:\n");
        for i in 0..MAX_AGENTS {
            let share = bytes / MAX_AGENTS + usize::from(i < bytes % MAX_AGENTS);
            let quotes = "\"".repeat(share / 2);
            let remainder = "x".repeat(share % 2);
            yaml.push_str(&format!(
                "    - slug: a{i}\n      prompt: |\n        x{quotes}{remainder}\n"
            ));
        }
        yaml
    };
    let baseline = parse(yaml_with_payload(0).as_bytes(), Encoding::Yaml).unwrap();
    let remaining = MAX_DOCUMENT_BYTES - canonical_json(&baseline).unwrap().len();
    let at_limit = parse(yaml_with_payload(remaining).as_bytes(), Encoding::Yaml)
        .expect("exactly the canonical byte limit fits");
    assert_eq!(canonical_json(&at_limit).unwrap().len(), MAX_DOCUMENT_BYTES);
    let one_over = yaml_with_payload(remaining + 1);
    assert!(one_over.len() < MAX_DOCUMENT_BYTES);
    let message = refusal(parse(one_over.as_bytes(), Encoding::Yaml));
    assert!(
        message.starts_with("blueprint.too_large: the canonical document is"),
        "{message}"
    );
}

#[test]
fn blueprint_document_bounds_nesting_before_the_typed_parse() {
    let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    let message = refusal(parse(
        nested(MAX_DOCUMENT_NESTING + 1).as_bytes(),
        Encoding::Json,
    ));
    assert!(message.contains("nesting deeper than 48"), "{message}");
    // At the limit the pre-scan passes and the typed parse refuses the shape instead.
    let message = refusal(parse(
        nested(MAX_DOCUMENT_NESTING).as_bytes(),
        Encoding::Json,
    ));
    assert!(!message.contains("nesting"), "{message}");
    // Brackets inside strings do not count.
    let mut text = minimal();
    text["unit"]["description"] = json!("[{".repeat(100) + "\\\"");
    json_doc(&text).expect("brackets in text");
    // A far deeper input than serde's recursion limit is refused without recursing.
    let message = refusal(parse(nested(100_000).as_bytes(), Encoding::Json));
    assert!(message.contains("nesting deeper"), "{message}");
    let yaml = format!("format_version: 1\nunit: {}\n", nested(100_000));
    assert!(refusal(parse(yaml.as_bytes(), Encoding::Yaml)).contains("nesting deeper than 48"));
    let flow = format!(
        "a: {}{}",
        "{b: ".repeat(MAX_DOCUMENT_NESTING),
        "}".repeat(MAX_DOCUMENT_NESTING)
    );
    assert!(refusal(parse(flow.as_bytes(), Encoding::Yaml)).contains("nesting deeper than 48"));
}

#[test]
fn blueprint_document_yaml_refuses_aliases_anchors_tags_and_streams() {
    let anchored = "format_version: 1\nunit: &u\n  slug: team\n";
    assert!(refusal(parse(anchored.as_bytes(), Encoding::Yaml)).contains("anchors"));
    let aliased = "format_version: 1\nunit:\n  slug: team\n  name: &n Team\n  description: *n\n";
    assert!(refusal(parse(aliased.as_bytes(), Encoding::Yaml)).contains("anchors"));
    let alias_only = "format_version: 1\nunit:\n  slug: team\n  description: *n\n";
    let message = refusal(parse(alias_only.as_bytes(), Encoding::Yaml));
    assert!(
        message.contains("aliases") || message.contains("line"),
        "{message}"
    );
    let bomb = "a: &a [x, x]\nb: &b [*a, *a]\nc: [*b, *b]\n";
    assert!(refusal(parse(bomb.as_bytes(), Encoding::Yaml)).contains("anchors"));
    let tagged = "format_version: 1\nunit:\n  slug: team\n  name: !!str Team\n";
    assert!(refusal(parse(tagged.as_bytes(), Encoding::Yaml)).contains("tags"));
    let custom = "format_version: 1\nunit: !thing\n  slug: team\n";
    assert!(refusal(parse(custom.as_bytes(), Encoding::Yaml)).contains("tags"));
    let stream =
        "format_version: 1\nunit:\n  slug: team\n---\nformat_version: 1\nunit:\n  slug: two\n";
    assert!(refusal(parse(stream.as_bytes(), Encoding::Yaml)).contains("one YAML document"));
    let merge = "format_version: 1\nunit:\n  slug: team\n  <<: {name: Team}\n";
    assert_invalid(parse(merge.as_bytes(), Encoding::Yaml), "unit", "<<");
    let broken = "format_version: 1\nunit: [slug: team\n";
    assert!(refusal(parse(broken.as_bytes(), Encoding::Yaml)).starts_with("blueprint.invalid: $"));
    // `&` and `*` inside scalars are text (the sample's charter has both).
    assert!(yaml().unit.charter.unwrap().contains("*all* of them &"));
    let block = "format_version: 1\nunit:\n  slug: team\n  description: |\n    &a *b !c\n";
    assert_eq!(
        parse(block.as_bytes(), Encoding::Yaml)
            .unwrap()
            .unit
            .description
            .as_deref(),
        Some("&a *b !c")
    );
}

#[test]
fn blueprint_document_trims_text_as_the_write_normalizers_do() {
    let document = json_doc(&json!({"format_version": 1, "unit": {
        "slug": " Team ", "name": "  Team  ", "members": [" Ana "],
        "skills": [{"slug": "s", "instructions": "  keep me  \n"}],
        "agents": [{"slug": "helper", "model": {"provider": " OpenAI ", "model": " gpt-4o "}}],
        "desks": [{"slug": "d", "allowlist": [" Partner@Example.com "]}]
    }}))
    .unwrap();
    let unit = &document.unit;
    assert_eq!(unit.slug.as_str(), "team");
    assert_eq!(unit.name.as_deref(), Some("Team"));
    assert_eq!(unit.members.as_ref().unwrap()[0].as_str(), "ana");
    assert_eq!(
        unit.skills[0].instructions.as_deref(),
        Some("  keep me  \n")
    );
    let Some(AgentModel::Pinned(model)) = &unit.agents[0].model else {
        panic!("a pinned model")
    };
    assert_eq!(
        (model.provider.as_str(), model.model.as_str()),
        ("openai", "gpt-4o")
    );
    assert_eq!(
        unit.desks[0].allowlist.as_ref().unwrap()[0].as_str(),
        "partner@example.com"
    );
}

/// 01A.8: every field of the write types a document feeds is carried or excluded with a reason.
/// Destructured without `..`, so a field added later fails to compile until it is classified.
#[test]
fn blueprint_document_classifies_every_write_field() {
    use crate::application::ports::channel::ChannelWrite;
    use crate::application::ports::department::{DepartmentEdit, DepartmentWrite, GoalWrite};
    use crate::use_cases::agent::AgentWrite;
    use crate::use_cases::skill::SkillWrite;

    let AgentWrite {
        name: _,                  // AgentSpec.name
        slug: _,                  // AgentSpec.slug
        open_to_public: _,        // AgentSpec.open_to_public
        confirm_spam_disabled: _, // excluded: a write-time confirmation, not state
        provider: _,              // AgentSpec.model.provider
        model: _,                 // AgentSpec.model.model
        system_prompt: _,         // AgentSpec.prompt
        native_permissions: _,    // AgentSpec.native_permissions
        description: _,           // AgentSpec.description
        tool_bindings: _,         // AgentSpec.tools (ids and MCP reviewed_version excluded)
        skill_ids: _,             // AgentSpec.skills, by slug
        avatar_url: _,            // excluded: an uploaded asset, not configuration text
        created_by: _,            // excluded: provenance
    } = AgentWrite::default();
    let ChannelWrite {
        name: _,               // DeskSpec.name / RoomSpec.name
        description: _,        // DeskSpec.description / RoomSpec.description
        slug: _,               // DeskSpec.slug / RoomSpec.slug
        alias_slugs: _,        // DeskSpec.aliases / RoomSpec.aliases
        participant_emails: _, // DeskSpec.access (`@public`) and DeskSpec.allowlist
        enabled: _,            // DeskSpec.enabled / RoomSpec.enabled
        add_3rd_party: _,      // DeskSpec.third_parties
        created_by: _,         // excluded: provenance
        department_id: _,      // excluded: the enclosing unit states it
    } = ChannelWrite::default();
    let SkillWrite {
        access_level: _,   // restricted revisions cannot be exported to a blueprint
        slug: _,           // SkillSpec.slug
        name: _,           // SkillSpec.name
        description: _,    // SkillSpec.description
        instructions: _,   // SkillSpec.instructions
        files: _,          // excluded: attached files; counted in `omitted` (skill_files)
        required_tools: _, // SkillSpec.required_tools
        created_by: _,     // excluded: provenance
    } = SkillWrite {
        access_level: None,
        slug: String::new(),
        name: String::new(),
        description: String::new(),
        instructions: String::new(),
        files: None,
        required_tools: None,
        created_by: None,
    };
    let DepartmentWrite {
        name: _,        // UnitSpec.name
        slug: _,        // UnitSpec.slug
        description: _, // UnitSpec.description
        charter: _,     // UnitSpec.charter
        parent_id: _,   // the document's nesting (moves are refused, proposal 5)
        escalation: _,  // UnitSpec.escalation
        created_by: _,  // excluded: provenance
        goal: _,        // UnitSpec.kind, target_date and roles.sponsors
        icon: _,        // excluded: not in the document (the default icon on create)
    } = DepartmentWrite::default();
    let GoalWrite {
        target_date: _, // UnitSpec.target_date
        sponsors: _,    // UnitSpec.roles.sponsors
    } = GoalWrite::default();
    let DepartmentEdit {
        name: _,        // UnitSpec.name
        slug: _,        // UnitSpec.slug
        description: _, // UnitSpec.description
        charter: _,     // UnitSpec.charter
        parent_id: _,   // the document's nesting
        escalation: _,  // UnitSpec.escalation (`inherit` clears)
        kind: _,        // UnitSpec.kind
        target_date: _, // UnitSpec.target_date (`none` clears)
        icon: _,        // excluded: not in the document (an edit keeps the icon)
    } = DepartmentEdit::default();
}

/// The stack-budget case (01B.5): the deepest document the format allows -- eight units, the last
/// holding the most nested fields -- parses in both encodings and renders back. Run at 2 MiB by
/// `scripts/stack-budget.sh -- blueprint_`.
#[test]
fn blueprint_document_deepest_tree_parses_in_both_encodings() {
    let mut document = nested_units(8);
    let mut deepest = &mut document["unit"];
    while deepest.get("units").is_some() {
        deepest = &mut deepest["units"][0];
    }
    deepest["roles"] = json!({"sponsors": {"decider": "ana", "informed": ["marko"]}});
    deepest["escalation"] = json!({"notify": "lead", "hops": 1});
    deepest["agents"] = json!([{"slug": "deep", "model": {"provider": "openai", "model": "m"},
        "tools": [{"mcp": {"connection": "crm", "operation": "lookup"}, "alias": "crm_lookup"}]}]);
    let parsed = json_doc(&document).expect("the deepest document parses");
    let yaml = serde_yaml::to_string(&parsed).unwrap();
    assert_eq!(parse(yaml.as_bytes(), Encoding::Yaml).unwrap(), parsed);
    let json = canonical_json(&parsed).unwrap();
    assert_eq!(parse(&json, Encoding::Json).unwrap(), parsed);
}

/// The deepest recursion an untrusted document can cause (B1-R1-F1): the unit tree as deep as the
/// structural pre-scan admits (unit `k` sits at nesting `2k`, so 24 units) goes through the typed
/// parse in both encodings and is then refused by the unit-depth rule; one level more is refused by
/// the pre-scan. In the `scripts/stack-budget.sh -- blueprint_` run at 2 MiB; if it overflows,
/// lower `MAX_DOCUMENT_NESTING` rather than raise the budget.
#[test]
fn blueprint_document_deepest_admitted_unit_tree_reaches_the_depth_rule_in_both_encodings() {
    let deepest = MAX_DOCUMENT_NESTING / 2;
    for (depth, refusal_text) in [
        (deepest, "at most 8 deep"),
        (deepest + 1, "nesting deeper than 48"),
    ] {
        let document = nested_units(depth);
        let json = serde_json::to_vec(&document).unwrap();
        let yaml = serde_yaml::to_string(&document).unwrap();
        for (encoding, bytes) in [(Encoding::Json, json), (Encoding::Yaml, yaml.into_bytes())] {
            let message = refusal(parse(&bytes, encoding));
            assert!(
                message.contains(refusal_text),
                "{depth} units as {encoding:?}: {message}"
            );
        }
    }
}

#[path = "document_bindings_tests.rs"]
mod bindings;

/// A document with one generated operation per named connection, from a one-operation spec.
fn with_http_operations(connections: usize, origin: &str, method: &str) -> Value {
    use crate::application::integrations::spec_import::parse_spec;
    let spec = r#"{"openapi": "3.0.3", "info": {"title": "T", "version": "1"},
      "paths": {"/users": {"get": {"operationId": "users.list", "responses": {"200": {
        "description": "ok"}}}}}}"#;
    let generated = parse_spec(spec.as_bytes(), None, "https://api.example.com", None)
        .unwrap()
        .operations
        .remove(0);
    let operations: Vec<Value> = (0..connections)
        .map(|index| {
            let mut op = serde_json::to_value(
                super::document::HttpConnectionOperationSpec::from_generated(
                    crate::entities::value_objects::HttpConnectionSlug::parse(&format!(
                        "api-{index}"
                    ))
                    .unwrap(),
                    origin.into(),
                    &generated,
                )
                .unwrap(),
            )
            .unwrap();
            op["method"] = json!(method);
            op
        })
        .collect();
    let mut document = minimal();
    document["unit"]["http_operations"] = json!(operations);
    document
}

/// Finding 02 #10: an operation's origin and method are stored canonical, so a trailing slash,
/// an upper-case host, `:443` or a lower-case method is the same document, not a change the
/// plan would apply again.
#[test]
fn blueprint_document_http_operation_origin_and_method_are_canonical() {
    let canonical = json_doc(&with_http_operations(1, "https://api.example.com", "GET")).unwrap();
    let loose = json_doc(&with_http_operations(
        1,
        "https://API.Example.com:443/",
        "get",
    ))
    .unwrap();
    assert_eq!(
        loose.unit.http_operations[0].origin,
        "https://api.example.com"
    );
    assert_eq!(loose.unit.http_operations[0].method, "GET");
    assert_eq!(
        document_digest(&loose).unwrap(),
        document_digest(&canonical).unwrap()
    );
}

/// Finding 02 #11: a document names at most `MAX_HTTP_CONNECTIONS` connections.
#[test]
fn blueprint_document_caps_distinct_http_connections() {
    use super::parse::MAX_HTTP_CONNECTIONS;
    json_doc(&with_http_operations(
        MAX_HTTP_CONNECTIONS,
        "https://api.example.com",
        "GET",
    ))
    .expect("the cap itself is accepted");
    assert_invalid(
        json_doc(&with_http_operations(
            MAX_HTTP_CONNECTIONS + 1,
            "https://api.example.com",
            "GET",
        )),
        "unit.http_operations[32]",
        "at most 32 HTTP connections per document",
    );
}
