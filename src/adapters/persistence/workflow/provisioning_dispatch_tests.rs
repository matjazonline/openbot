//! p08 D2.2a/D2.4 against PostgreSQL: the provisioning tool's local action through the production
//! authority and effect, on a claimed job, and the "Create assistant channel" command; with
//! competing claimants, the requester rule, committed refusals, and transient faults (F043,
//! F046).
use super::*;
use crate::adapters::persistence::channel::{insert_channel_row_on, insert_desk_addresses};
use crate::adapters::persistence::workflow::action_dispatch::PostgresActionDispatch;
use crate::adapters::persistence::workflow::provisioning::{
    AssistantChannelService, ProvisioningActionAuthority, ProvisioningDeployment,
    ProvisioningEffects,
};
use crate::adapters::workflow_source::WorkflowSourceDecoder;
use crate::application::ports::channel::ChannelWrite;
use crate::application::use_cases::agent::{AgentPersistence, AgentWrite};
use crate::application::use_cases::company::{CompanyModelConnectionWrite, CompanyPersistence};
use crate::application::workflow::actions::*;
use crate::application::workflow::provisioning::*;

type Dispatch = PostgresActionDispatch<ProvisioningActionAuthority, ProvisioningEffects>;

fn templates() -> ProvisioningDeployment {
    ProvisioningDeployment::new(
        crate::adapters::persistence::test_support::shipped_catalogue(),
        &[],
        "agents.test",
    )
}

fn dispatch(f: &AdmissionFixture) -> ActionService<Dispatch> {
    ActionService::new(PostgresActionDispatch::new(
        f.persistence().clone(),
        ProvisioningActionAuthority,
        ProvisioningEffects::new(templates(), f.persistence().pool().clone()),
    ))
}

fn owner(f: &AdmissionFixture) -> WorkflowActor {
    f.binding.target.actor
}

fn company(f: &AdmissionFixture) -> CompanyId {
    f.binding.target.company
}

/// A company that can run `openai/gpt-4o-mini` (with a key).
async fn enable_model(f: &AdmissionFixture) {
    CompanyPersistence::replace_model_connections_for_user(
        f.persistence(),
        owner(f).user_id(),
        company(f).as_uuid(),
        vec![CompanyModelConnectionWrite {
            provider: "openai".into(),
            api_key: Some("test-key".into()),
            models: vec!["gpt-4o-mini".into()],
            is_default: true,
        }],
    )
    .await
    .unwrap();
}

/// Freeze built-ins and model configuration before starting a worker lease.
async fn prepare_provisioning(f: &AdmissionFixture, scope: ActivationRequest) {
    // The run's frozen bundle carries the trusted built-ins, as a Builder's publication would.
    let bundle: Vec<u8> = sqlx::query_scalar("SELECT (SELECT stored.bundle FROM workflow_bundles stored WHERE stored.company_id=workflow_runs.company_id AND stored.digest=workflow_runs.bundle_digest) AS bundle FROM workflow_runs WHERE id = $1")
        .bind(scope.run.as_uuid())
        .fetch_one(f.persistence().pool())
        .await
        .unwrap();
    let bundle = publication::restore_bundle(&bundle, &WorkflowSourceDecoder).unwrap();
    let frozen = publication::freeze(
        crate::adapters::workflow_source::decode(bundle.compiled().source()).unwrap(),
        company(f),
        bundle.compiled().graph().definition().version_id,
        DependencySnapshots {
            google_tools: vec![],
            tools: [
                ProvisioningKind::ListAgents,
                ProvisioningKind::CreateAgent,
                ProvisioningKind::CreateDeskForAgent,
            ]
            .into_iter()
            .map(|kind| builtin_provisioning_snapshot(company(f), kind).unwrap())
            .collect(),
            ..Default::default()
        },
        vec![],
    )
    .unwrap();
    replace_run_bundle(
        f.persistence().pool(),
        scope.run.as_uuid(),
        &store_bundle(&frozen).unwrap(),
    )
    .await;
    enable_model(f).await;
}

async fn provisioning_fixture() -> (AdmissionFixture, ActivationRequest) {
    let (f, scope) = fixture().await;
    prepare_provisioning(&f, scope).await;
    (f, scope)
}

async fn claimed(child: bool) -> (AdmissionFixture, ClaimedWorkflow) {
    let (f, scope) = if child {
        child_fixture().await
    } else {
        fixture().await
    };
    prepare_provisioning(&f, scope).await;
    let claim = f
        .persistence()
        .settled()
        .claim_io(scope, worker(), policy())
        .await
        .unwrap()
        .unwrap();
    (f, claim)
}

/// One saved model call of `kind` on the claimed execution, frozen and prepared.
async fn call(
    f: &AdmissionFixture,
    claim: &ClaimedWorkflow,
    kind: ProvisioningKind,
    arguments: Value,
) -> ActionDispatchRequest {
    let request = provisioning_action(f, claim, kind, arguments);
    let intent = ActionService::new(f.persistence().clone())
        .prepare_tool(
            request,
            ModelToolCallId::parse(Uuid::new_v4().to_string()).unwrap(),
        )
        .await
        .unwrap();
    ActionDispatchRequest {
        subject: intent.approval_subject(),
        fence: claim.fence,
        lease: policy(),
    }
}

fn provisioning_action(
    f: &AdmissionFixture,
    claim: &ClaimedWorkflow,
    kind: ProvisioningKind,
    arguments: Value,
) -> ActionRequest {
    let scope = ActionScope {
        company: claim.fence.scope.company,
        run: claim.fence.scope.run,
        execution: claim.fence.scope.execution,
    };
    let contract = builtin_provisioning_snapshot(scope.company, kind).unwrap();
    ActionRequest {
        scope,
        operation_key: contract.contract.name.clone(),
        target: ActionTarget::Local {
            resource: scope.company.as_uuid(),
            resource_kind: TypeName::parse(PROVISIONING).unwrap(),
        },
        arguments,
        idempotency: None,
        context: ActionPolicyContext {
            calendar: None,
            sheets: None,
            gmail: None,
            integration: None,
            sandbox_integration: false,
            origin: crate::application::agent::ToolCallOrigin::Workflow,
            actor: owner(f).user_id().into(),
            capability_ceiling: vec![contract.policy.capability.clone()],
            approval_required: false,
        },
        contract,
    }
}

fn spec(slug: &str) -> Value {
    json!({
        "name": "Helper", "slug": slug, "system_prompt": "Help the team.",
        "provider": "openai", "model": "gpt-4o-mini"
    })
}

async fn committed(service: &ActionService<Dispatch>, request: &ActionDispatchRequest) -> Value {
    match service.dispatch_local(request).await.unwrap() {
        LocalDispatchResult::Committed(receipt) => receipt.result,
        _ => panic!("the call commits a receipt"),
    }
}

/// What provisioning wrote in the company: markers, receipts, agents, channel addresses,
/// provisioned workflows and channel bindings.
async fn written(f: &AdmissionFixture) -> Value {
    sqlx::query_scalar(
        "SELECT jsonb_build_object( \
           'markers', (SELECT count(*) FROM workflow_action_dispatches WHERE company_id = $1), \
           'receipts', (SELECT count(*) FROM workflow_action_receipts WHERE company_id = $1), \
           'agents', (SELECT count(*) FROM agents WHERE company_id = $1), \
           'channels', (SELECT count(*) FROM addresses WHERE company_id = $1 AND target_kind = 'desk'), \
           'workflows', (SELECT count(*) FROM workflow_definitions \
             WHERE company_id = $1 AND template_origin IS NOT NULL), \
           'bindings', (SELECT count(*) FROM workflow_bindings \
             WHERE company_id = $1))",
    )
    .bind(company(f).as_uuid())
    .fetch_one(f.persistence().pool())
    .await
    .unwrap()
}

/// How much each count grew from `before` to `after`.
fn grew(before: &Value, after: &Value) -> Value {
    Value::Object(
        before
            .as_object()
            .unwrap()
            .iter()
            .map(|(kind, count)| {
                (
                    kind.clone(),
                    json!(after[kind].as_i64().unwrap() - count.as_i64().unwrap()),
                )
            })
            .collect(),
    )
}

/// A company member with `role` and a person principal.
async fn person(f: &AdmissionFixture, role: &str) -> WorkflowActor {
    let user = Uuid::new_v4();
    let pool = f.persistence().pool();
    sqlx::query("INSERT INTO users(id,username,email,password_hash) VALUES($1,$2,$3,'test')")
        .bind(user)
        .bind(user.simple().to_string())
        .bind(format!("{}@example.test", user.simple()))
        .execute(pool)
        .await
        .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        pool,
        crate::domain::workflow::CompanyId::new(company(f).as_uuid()),
        user,
        (role).parse().expect("fixture role"),
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;

    WorkflowActor::authenticated(user).unwrap()
}

const ONE_ASSISTANT: &str =
    r#"{"markers": 1, "receipts": 1, "agents": 1, "channels": 0, "workflows": 1, "bindings": 1}"#;

/// F043: two holders of the same current fence dispatch one call at once; one assistant is
/// provisioned, and both (and a later restart) observe its one receipt.
#[tokio::test]
async fn provisioning_competing_claimants_create_one_assistant() {
    let (f, claim) = claimed(false).await;
    let request = call(&f, &claim, ProvisioningKind::CreateAgent, spec("helper")).await;
    let before = written(&f).await;
    let (left, right) = (dispatch(&f), dispatch(&f));
    let barrier = Barrier::new(2);
    let (a, b) = tokio::join!(
        async {
            barrier.wait().await;
            committed(&left, &request).await
        },
        async {
            barrier.wait().await;
            committed(&right, &request).await
        }
    );
    assert_eq!(a, b);
    assert_eq!(a["agent"]["slug"], "helper");
    assert!(a.get("channel").is_none());
    let company_slug: String = sqlx::query_scalar("SELECT slug::text FROM companies WHERE id = $1")
        .bind(company(&f).as_uuid())
        .fetch_one(f.persistence().pool())
        .await
        .unwrap();
    assert_eq!(
        a["address"],
        format!("helper@{company_slug}.agents.test"),
        "F051: the principal's real address"
    );
    let expected: Value = serde_json::from_str(ONE_ASSISTANT).unwrap();
    assert_eq!(grew(&before, &written(&f).await), expected);
    assert_eq!(committed(&dispatch(&f), &request).await, a);
    assert_eq!(grew(&before, &written(&f).await), expected);

    // Everything is configured by the requester (the manual root's actor) and runs as them.
    let principal = Uuid::parse_str(a["principal_id"].as_str().unwrap()).unwrap();
    let binding = Uuid::parse_str(a["binding_id"].as_str().unwrap()).unwrap();
    let (target, channel): (Uuid, Option<Uuid>) =
        sqlx::query_as("SELECT principal_id, channel_id FROM workflow_bindings WHERE id=$1")
            .bind(binding)
            .fetch_one(f.persistence().pool())
            .await
            .unwrap();
    assert_eq!(target, principal);
    assert!(channel.is_none());
    let (active, run_as, configured_by): (bool, Uuid, Uuid) = sqlx::query_as(
        "SELECT binding.active, revision.run_as_user_id, revision.actor_id \
         FROM workflow_bindings AS binding JOIN workflow_binding_revisions AS revision \
           ON revision.company_id = binding.company_id AND revision.binding_id = binding.id \
         WHERE binding.id = $1",
    )
    .bind(binding)
    .fetch_one(f.persistence().pool())
    .await
    .unwrap();
    assert!(active);
    assert_eq!(
        (run_as, configured_by),
        (owner(&f).user_id(), owner(&f).user_id())
    );
    let events: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT event_kind, actor_id FROM workflow_binding_events WHERE binding_id = $1 \
         ORDER BY state_revision",
    )
    .bind(binding)
    .fetch_all(f.persistence().pool())
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            ("configured".into(), owner(&f).user_id()),
            ("activated".into(), owner(&f).user_id())
        ]
    );
    #[derive(sqlx::FromRow)]
    struct CreatedAgent {
        provider: Option<String>,
        model: Option<String>,
        bindings: i64,
    }
    let created: CreatedAgent =
        sqlx::query_as("SELECT agent.provider,agent.model,(SELECT count(*) FROM agent_draft_bindings AS binding WHERE binding.company_id=agent.company_id AND binding.agent_id=agent.id) AS bindings FROM agents AS agent WHERE agent.slug='helper' AND agent.company_id=$1")
            .bind(company(&f).as_uuid())
            .fetch_one(f.persistence().pool())
            .await
            .unwrap();
    assert_eq!(
        (
            created.provider.as_deref(),
            created.model.as_deref(),
            created.bindings
        ),
        (Some("openai"), Some("gpt-4o-mini"), 0)
    );
}

/// A stale holder (another worker, generation or attempt) writes nothing; the current one
/// provisions.
#[tokio::test]
async fn provisioning_stale_fences_write_nothing() {
    let (f, claim) = claimed(false).await;
    let request = call(&f, &claim, ProvisioningKind::CreateAgent, spec("helper")).await;
    let before = written(&f).await;
    for mode in 0..3 {
        let mut stale = request.clone();
        match mode {
            0 => stale.fence.worker = worker(),
            1 => stale.fence.generation = WorkflowGeneration(Uuid::new_v4()),
            _ => stale.fence.attempt = WorkflowAttempt(99),
        }
        assert!(dispatch(&f).dispatch_local(&stale).await.is_err());
        assert_eq!(written(&f).await, before);
    }
    assert_eq!(
        committed(&dispatch(&f), &request).await["agent"]["slug"],
        "helper"
    );
}

/// D2.2a: a refusal commits its typed error as the receipt and provisions nothing; replaying the
/// call answers the same refusal.
#[tokio::test]
async fn provisioning_refusals_commit_a_receipt_and_no_effect() {
    let (f, claim) = claimed(false).await;
    AgentPersistence::create(
        f.persistence(),
        company(&f).as_uuid(),
        AgentWrite {
            name: "Taken".into(),
            slug: "taken".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut unknown_model = spec("fresh");
    unknown_model["model"] = json!("gpt-5");
    let mut provisioning_tool = spec("fresh");
    provisioning_tool["tools"] = json!([CREATE_AGENT]);
    let mut unknown_skill = spec("fresh");
    unknown_skill["skills"] = json!(["missing"]);
    let mut bad_agent = spec("fresh");
    bad_agent["slug"] = json!("-edge");
    for (arguments, code) in [
        (spec("taken"), PROVISIONING_CONFLICT),
        (unknown_model, PROVISIONING_INVALID),
        (provisioning_tool, PROVISIONING_INVALID),
        (unknown_skill, PROVISIONING_INVALID),
        (bad_agent, PROVISIONING_INVALID),
    ] {
        let before = written(&f).await;
        let request = call(&f, &claim, ProvisioningKind::CreateAgent, arguments).await;
        let refused = committed(&dispatch(&f), &request).await;
        assert_eq!(refused["error"]["code"], code, "{refused}");
        assert_eq!(committed(&dispatch(&f), &request).await, refused);
        assert_eq!(
            grew(&before, &written(&f).await),
            json!({"markers": 1, "receipts": 1, "agents": 0, "channels": 0, "workflows": 0,
                "bindings": 0}),
            "{code}"
        );
    }
}

/// F046: an error inside the effect that is not a refusal rolls the whole action back, with no
/// marker, receipt or effect; the same call then provisions once.
#[tokio::test]
async fn provisioning_transient_fault_leaves_no_marker_receipt_or_effect() {
    let (f, claim) = claimed(false).await;
    let mut faulty = spec("faulty");
    faulty["name"] = json!("Faulty provisioning target");
    let request = call(&f, &claim, ProvisioningKind::CreateAgent, faulty).await;
    let pool = f.persistence().pool();
    sqlx::raw_sql(
        "CREATE FUNCTION provisioning_fault() RETURNS trigger LANGUAGE plpgsql AS $$ \
           BEGIN RAISE EXCEPTION 'injected provisioning fault'; END $$; \
         CREATE TRIGGER provisioning_fault BEFORE INSERT ON agents FOR EACH ROW \
           WHEN (NEW.name = 'Faulty provisioning target') EXECUTE FUNCTION provisioning_fault();",
    )
    .execute(pool)
    .await
    .unwrap();
    let before = written(&f).await;
    let failed = dispatch(&f).dispatch_local(&request).await;
    sqlx::raw_sql("DROP TRIGGER provisioning_fault ON agents; DROP FUNCTION provisioning_fault();")
        .execute(pool)
        .await
        .unwrap();
    assert!(failed.is_err(), "a fault is not a refusal");
    assert_eq!(written(&f).await, before);
    assert_eq!(
        committed(&dispatch(&f), &request).await["agent"]["slug"],
        "faulty"
    );
}

/// F043/F046: a channel creation that does not take the company lock claims the address after
/// the pre-check; the provisioning insert waits on it, and its unique violation becomes the
/// conflict refusal with nothing provisioned.
#[tokio::test]
async fn provisioning_losing_an_address_race_is_a_conflict_refusal() {
    let (f, claim) = claimed(false).await;
    let request = call(&f, &claim, ProvisioningKind::CreateAgent, spec("raced")).await;
    let before = written(&f).await;
    let pool = f.persistence().pool();
    // The rival's desk sits in a unit of its own: the unplaced agent is homed at the root
    // (plan 11 02A.1), whose row lock would otherwise wait on the rival's reference to it before
    // the address pre-check is reached.
    let rival_unit = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO departments (id, company_id, parent_id, name, slug, created_by) \
         VALUES ($1, $2, (SELECT id FROM departments WHERE company_id = $2 AND is_root), \
           'Rival', 'rival', '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(rival_unit)
    .bind(company(&f).as_uuid())
    .execute(pool)
    .await
    .unwrap();
    let mut rival = pool.begin().await.unwrap();
    let rival_channel = Uuid::new_v4();
    // The production creator now takes the company lock. Deliberate direct SQL models
    // a namespace competitor outside that protocol, so this still reaches the unique
    // constraint after the service's pre-check instead of merely waiting before it.
    sqlx::query("INSERT INTO channels(id,company_id,name,enabled,created_by,department_id) VALUES($1,$2,'Rival',false,$3,$4)")
        .bind(rival_channel).bind(company(&f).as_uuid())
        .bind(serde_json::to_value(crate::entities::creation::CreationProvenance::system()).unwrap())
        .bind(rival_unit)
        .execute(&mut *rival).await.unwrap();
    insert_desk_addresses(
        &mut rival,
        company(&f).as_uuid(),
        rival_channel,
        "raced",
        &[],
    )
    .await
    .unwrap();
    let service = dispatch(&f);
    let provisioning = tokio::spawn({
        let request = request.clone();
        async move { service.dispatch_local(&request).await }
    });
    // Wait for this INSERT itself: the suite shares the database, so counting every waiting
    // backend can be satisfied by another test's lock wait before this one blocks.
    let mut waiting = 0_i64;
    for _ in 0..500 {
        waiting = sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE wait_event_type='Lock' AND query LIKE '%INSERT INTO addresses%' AND datname=current_database()")
            .fetch_one(pool).await.unwrap();
        if waiting > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    rival.commit().await.unwrap();
    let LocalDispatchResult::Committed(receipt) = provisioning.await.unwrap().unwrap() else {
        panic!("the refusal is committed")
    };
    assert!(
        waiting > 0,
        "the actual address INSERT must have competed after pre-check"
    );
    assert_eq!(receipt.result["error"]["code"], PROVISIONING_CONFLICT);
    // Only the rival's address is new.
    assert_eq!(
        grew(&before, &written(&f).await),
        json!({"markers": 1, "receipts": 1, "agents": 0, "channels": 1, "workflows": 0,
            "bindings": 0})
    );
}

/// F048: a child's requester is its root's, found through the stored lineage.
#[tokio::test]
async fn provisioning_in_a_child_run_acts_for_the_roots_requester() {
    let (f, claim) = claimed(true).await;
    let request = call(&f, &claim, ProvisioningKind::CreateAgent, spec("helper")).await;
    let created = committed(&dispatch(&f), &request).await;
    let binding = Uuid::parse_str(created["binding_id"].as_str().unwrap()).unwrap();
    let run_as: Uuid = sqlx::query_scalar(
        "SELECT run_as_user_id FROM workflow_binding_revisions WHERE binding_id = $1",
    )
    .bind(binding)
    .fetch_one(f.persistence().pool())
    .await
    .unwrap();
    assert_eq!(run_as, owner(&f).user_id());
}

/// `list_company_agents` lists the company's agents by slug and its keyed models.
#[tokio::test]
async fn provisioning_lists_agents_and_models() {
    let (f, claim) = claimed(false).await;
    AgentPersistence::create(
        f.persistence(),
        company(&f).as_uuid(),
        AgentWrite {
            name: "Support".into(),
            slug: "support".into(),
            provider: Some("openai".into()),
            model: Some("gpt-4o-mini".into()),
            description: Some("Answers customers.".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let request = call(&f, &claim, ProvisioningKind::ListAgents, json!({})).await;
    let listed = committed(&dispatch(&f), &request).await;
    assert_eq!(
        listed["agents"],
        json!([{"slug": "support", "name": "Support", "description": "Answers customers.",
            "provider": "openai", "model": "gpt-4o-mini",
            // Placed in no unit, so it lives at the root (plan 11 02A.1).
            "departments": [{"slug": "workflow-tests", "name": "Workflow tests", "roles": []}],
            "address": null}])
    );
    let root_name: String =
        sqlx::query_scalar("SELECT name FROM departments WHERE company_id = $1 AND is_root")
            .bind(company(&f).as_uuid())
            .fetch_one(f.persistence().pool())
            .await
            .unwrap();
    assert_eq!(
        listed["models"],
        json!([{"provider": "openai", "model": "gpt-4o-mini", "department": root_name}])
    );
    assert_eq!(listed["truncated"], false);
    // P08-D3 §D3.4: the local provisioning marker exists but no reconciliation names it, so the
    // run detail lists no action.
    let scope = claim.fence.scope;
    let kinds: Vec<String> = sqlx::query_scalar(
        "SELECT effect_kind FROM workflow_action_dispatches WHERE company_id = $1 AND run_id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_all(f.persistence().pool())
    .await
    .unwrap();
    assert_eq!(kinds, ["local"]);
    use crate::application::workflow::reads::WorkflowReads;
    let detail = f
        .persistence()
        .run_detail(scope.company, scope.run)
        .await
        .unwrap()
        .unwrap();
    assert!(detail.actions.is_empty(), "{:?}", detail.actions);
}

/// F050: a directory larger than a receipt may hold is listed within its bound, cut names and
/// descriptions, and says it was truncated; the call still commits.
#[tokio::test]
async fn provisioning_lists_an_oversized_directory_within_its_bound() {
    let (f, claim) = claimed(false).await;
    for index in 0..(MAX_LISTED_AGENTS + 5) {
        AgentPersistence::create(
            f.persistence(),
            company(&f).as_uuid(),
            AgentWrite {
                name: format!("Agent {index} {}", "n".repeat(200)),
                slug: format!("agent-{index:03}"),
                description: Some("d".repeat(600)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    let request = call(&f, &claim, ProvisioningKind::ListAgents, json!({})).await;
    let listed = committed(&dispatch(&f), &request).await;
    assert_eq!(listed["truncated"], true);
    let agents = listed["agents"].as_array().unwrap();
    assert!(
        !agents.is_empty() && agents.len() < MAX_LISTED_AGENTS,
        "{}",
        agents.len()
    );
    assert_eq!(agents[0]["slug"], "agent-000");
    for agent in agents {
        assert!(agent["name"].as_str().unwrap().chars().count() <= MAX_LISTED_NAME_CHARS);
        assert_eq!(
            agent["description"].as_str().unwrap().chars().count(),
            MAX_LISTED_DESCRIPTION_CHARS
        );
    }
    assert!(listed.to_string().len() <= MAX_LISTING_BYTES + 64);
    assert_eq!(listed["models"].as_array().unwrap().len(), 1);
}

fn command(key: &str, channel: &str) -> AssistantChannelRequest {
    AssistantChannelRequest {
        agent_slug: "support".into(),
        channel_slug: channel.into(),
        channel_name: "Support desk".into(),
        reply_mode: ReplyMode::Reviewed,
        command_key: key.into(),
    }
}

/// A company with the `support` agent on an explicit model, for the UI command.
async fn command_fixture() -> AdmissionFixture {
    let (f, _) = fixture().await;
    enable_model(&f).await;
    AgentPersistence::create(
        f.persistence(),
        company(&f).as_uuid(),
        AgentWrite {
            name: "Support".into(),
            slug: "support".into(),
            provider: Some("openai".into()),
            model: Some("gpt-4o-mini".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    f
}

fn service(f: &AdmissionFixture) -> AssistantChannelService {
    AssistantChannelService::new(f.persistence().clone(), templates())
}

#[tokio::test]
async fn access_mode_provisioned_assistant_has_root_audience_from_initial_commit() {
    use crate::application::ports::channel::ChannelPersistence;
    use crate::application::ports::participant::PrincipalAccessPersistence;

    let f = command_fixture().await;
    let member = person(&f, "member").await;
    let created = service(&f)
        .create_assistant_channel(company(&f), owner(&f), command("root-audience", "desk"))
        .await
        .unwrap()
        .unwrap();
    let binding = Uuid::parse_str(created["binding_id"].as_str().unwrap()).unwrap();
    let desk = sqlx::query_scalar("SELECT channel_id FROM workflow_bindings WHERE id=$1")
        .bind(binding)
        .fetch_one(f.persistence().pool())
        .await
        .unwrap();
    let desk = ChannelPersistence::get_by_id(f.persistence(), desk)
        .await
        .unwrap()
        .unwrap();
    let root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(company(&f).as_uuid())
            .fetch_one(f.persistence().pool())
            .await
            .unwrap();
    assert_eq!(desk.department_id.as_uuid(), root);
    let viewer = f
        .persistence()
        .access_context_for_user(company(&f).as_uuid(), member.user_id())
        .await
        .unwrap()
        .unwrap();
    assert!(desk.viewer_access(viewer));
    assert!(desk.participant_access(viewer).authorized);
    for capability in ["participate", "view"] {
        assert!(desk.principal_grants.iter().any(|grant| {
            Some(grant.principal_id) == viewer.principal_id
                && grant.capability.as_str() == capability
                && grant.provenance.as_str() == "department_membership"
        }));
    }
}

/// D2.4, F041: the command record decides replay and conflict; a retry returns the stored result
/// and writes nothing.
#[tokio::test]
async fn assistant_channel_command_replays_by_key_and_refuses_a_changed_request() {
    let f = command_fixture().await;
    let before = written(&f).await;
    let created = service(&f)
        .create_assistant_channel(company(&f), owner(&f), command("desk-1", "desk"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(created["reply_mode"], "reviewed");
    let after = written(&f).await;
    assert_eq!(
        service(&f)
            .create_assistant_channel(company(&f), owner(&f), command("desk-1", "desk"))
            .await
            .unwrap()
            .unwrap(),
        created
    );
    assert_eq!(written(&f).await, after);
    assert!(matches!(
        service(&f)
            .create_assistant_channel(company(&f), owner(&f), command("desk-1", "other"))
            .await,
        Err(AppError::Conflict(_))
    ));
    // The reviewed binding's reviewer is the caller.
    let binding = Uuid::parse_str(created["binding_id"].as_str().unwrap()).unwrap();
    let params: Value =
        sqlx::query_scalar("SELECT params FROM workflow_binding_revisions WHERE binding_id = $1")
            .bind(binding)
            .fetch_one(f.persistence().pool())
            .await
            .unwrap();
    let principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
    )
    .bind(company(&f).as_uuid())
    .bind(owner(&f).user_id())
    .fetch_one(f.persistence().pool())
    .await
    .unwrap();
    assert_eq!(params, json!({"reviewer": principal.to_string()}));
    // A member may not; an agent without an explicit model cannot answer a workflow.
    let member = person(&f, "member").await;
    assert!(matches!(
        service(&f)
            .create_assistant_channel(company(&f), member, command("desk-2", "desk-2"))
            .await,
        Err(AppError::NotFound(_))
    ));
    AgentPersistence::create(
        f.persistence(),
        company(&f).as_uuid(),
        AgentWrite {
            name: "Inherits".into(),
            slug: "inherits".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut inherits = command("desk-3", "desk-3");
    inherits.agent_slug = "inherits".into();
    let refused = service(&f)
        .create_assistant_channel(company(&f), owner(&f), inherits)
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        matches!(refused, ProvisioningRefusal::Invalid(_)),
        "{refused:?}"
    );
    assert_eq!(
        grew(&after, &written(&f).await),
        json!({"markers": 0, "receipts": 0, "agents": 1, "channels": 0, "workflows": 0,
            "bindings": 0}),
        "only the inheriting agent created above"
    );
    assert_eq!(
        grew(&before, &after),
        json!({"markers": 0, "receipts": 0, "agents": 0, "channels": 1, "workflows": 1,
            "bindings": 1}),
        "one assistant channel for the existing agent"
    );
}

/// F043: commands racing on one key make one assistant and one replay; commands racing on one
/// address under different keys serialize on the company, and the second is the conflict.
#[tokio::test]
async fn assistant_channel_commands_race_to_one_assistant() {
    let f = command_fixture().await;
    let before = written(&f).await;
    let barrier = Barrier::new(2);
    let (a, b) = tokio::join!(
        async {
            barrier.wait().await;
            service(&f)
                .create_assistant_channel(company(&f), owner(&f), command("same", "same"))
                .await
        },
        async {
            barrier.wait().await;
            service(&f)
                .create_assistant_channel(company(&f), owner(&f), command("same", "same"))
                .await
        }
    );
    assert_eq!(a.unwrap().unwrap(), b.unwrap().unwrap());
    assert_eq!(grew(&before, &written(&f).await)["bindings"], 1);

    let (c, d) = tokio::join!(
        async {
            barrier.wait().await;
            service(&f)
                .create_assistant_channel(company(&f), owner(&f), command("one", "contested"))
                .await
        },
        async {
            barrier.wait().await;
            service(&f)
                .create_assistant_channel(company(&f), owner(&f), command("two", "contested"))
                .await
        }
    );
    let outcomes = [c.unwrap(), d.unwrap()];
    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    assert!(
        outcomes
            .iter()
            .any(|outcome| matches!(outcome, Err(ProvisioningRefusal::Conflict(_))))
    );
    assert_eq!(grew(&before, &written(&f).await)["bindings"], 2);
    let records: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_provisioning_commands WHERE company_id = $1",
    )
    .bind(company(&f).as_uuid())
    .fetch_one(f.persistence().pool())
    .await
    .unwrap();
    assert_eq!(records, 2, "a refused command records nothing");
}

/// Agent references cannot acquire or redirect capabilities through same-named STEP tools.
#[tokio::test]
async fn provisioning_agent_reference_keeps_its_own_published_binding() {
    use crate::adapters::persistence::workflow::agent_publication::{
        agent_selection, capture_agents_on,
    };
    use crate::application::agent::{
        AgentPublicationKey, AgentPublicationScope, AgentPublications, PublishAgent,
    };
    use crate::application::workflow::compiler::{rebase_workflow_id, retarget_agent};
    let f = command_fixture().await;
    let agent = AgentPersistence::create(
        f.persistence(),
        company(&f).as_uuid(),
        AgentWrite {
            name: "Builder".into(),
            slug: "builder".into(),
            provider: Some("openai".into()),
            model: Some("gpt-4o-mini".into()),
            tool_bindings: Some(vec![
                crate::entities::agent_capability::AgentToolBinding::builtin(
                    crate::entities::agent_capability::AgentBuiltinTool::CreateAgent,
                ),
            ]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let catalogue = crate::adapters::persistence::test_support::shipped_catalogue();
    let template = catalogue.template(AUTONOMOUS_RESPONSE).unwrap();
    let workflow = WorkflowId::new(Uuid::new_v4());
    let source = retarget_agent(
        &WorkflowSourceDecoder,
        template.source(),
        REPLY_AGENT_STEP,
        "builder",
    )
    .and_then(|source| rebase_workflow_id(&WorkflowSourceDecoder, &source, workflow))
    .unwrap();
    let draft = CompanyWorkflowDraft::from_template(company(&f), workflow, template, source);
    let selection = agent_selection(&draft).unwrap().unwrap();
    let capture = async |tools: Vec<ToolSnapshot>| {
        let mut captured = PublicationDependencies {
            snapshots: DependencySnapshots {
                tools,
                ..Default::default()
            },
            children: vec![],
            selections: Default::default(),
        };
        let mut tx = f.persistence().pool().begin().await.unwrap();
        let result = capture_agents_on(
            &mut tx,
            company(&f),
            &selection,
            &std::collections::BTreeSet::new(),
            &mut captured,
        )
        .await;
        tx.rollback().await.unwrap();
        result.map(|()| captured.snapshots)
    };
    assert!(
        capture(vec![]).await.is_err(),
        "ordinary drafts are not executable references"
    );
    let scope = AgentPublicationScope {
        company: company(&f),
        actor: owner(&f),
        agent: crate::entities::agent_capability::AgentId::new(agent.id),
    };
    let preview = AgentPublications::preview_agent(f.persistence(), scope)
        .await
        .unwrap();
    let published = AgentPublications::publish_agent(
        f.persistence(),
        PublishAgent {
            scope,
            expected_draft_revision: preview.draft_revision,
            expected_active_revision: preview.active_revision,
            key: AgentPublicationKey::parse("reference-fixture").unwrap(),
        },
    )
    .await
    .unwrap();
    assert_eq!(published.definition.tools.len(), 1);
    assert!(matches!(
        published.definition.tools[0].binding.source,
        crate::entities::agent_capability::AgentBindingSource::Builtin {
            tool: crate::entities::agent_capability::AgentBuiltinTool::CreateAgent
        }
    ));
    let snapshots = capture(vec![]).await.unwrap();
    assert!(snapshots.tools.is_empty());
    assert_eq!(snapshots.agents.len(), 1);
    assert_eq!(snapshots.agents[0].agent_id, scope.agent);

    let mut mcp =
        builtin_provisioning_snapshot(company(&f), ProvisioningKind::CreateAgent).unwrap();
    mcp.contract.connection = Some(ResourceName::parse("crm").unwrap());
    let snapshots = capture(vec![mcp.clone()]).await.unwrap();
    assert_eq!(
        serde_json::to_value(&snapshots.tools).unwrap(),
        json!([mcp])
    );
    assert_eq!(snapshots.agents[0].agent_id, scope.agent);
}

#[path = "knowledge_provisioning_tests.rs"]
mod knowledge_provisioning_tests;

#[path = "autonomous_agent_provisioning_atomic_tests.rs"]
mod autonomous_provisioning;

#[path = "channel_reply_native_tests.rs"]
mod channel_reply_native_tests;

#[path = "provisioning_builder_tests.rs"]
mod builder;

#[path = "provisioning_directory_tests.rs"]
mod directory;

/// Plan07 decision d: the Agent Builder resolves a spec's skills within the reach of the
/// department the agent joins (the root's when none), so another unit's skill reads as absent.
#[tokio::test]
async fn unit_resource_selection_agent_builder_skills_follow_the_placement_reach() {
    let (f, claim) = claimed(false).await;
    let pool = f.persistence().pool();
    let tenant = company(&f).as_uuid();
    let billing = f.persistence().test_unit(tenant, "billing").await;
    // A sibling the agent could join instead.
    f.persistence().test_unit(tenant, "support").await;
    crate::adapters::persistence::test_support::insert_raw_company_skill(
        pool,
        Uuid::new_v4(),
        tenant,
        billing,
        "billing-policy",
        "Billing",
        "Billing policy",
        "Bill politely.",
        json!([]),
        &[],
    )
    .await;
    let with = |slug: &str, department: Option<&str>| {
        let mut arguments = spec(slug);
        arguments["skills"] = json!(["billing-policy"]);
        if let Some(department) = department {
            arguments["department"] = json!(department);
        }
        arguments
    };
    for (slug, department) in [("rooted", None), ("sibling", Some("support"))] {
        let before = written(&f).await;
        let request = call(
            &f,
            &claim,
            ProvisioningKind::CreateAgent,
            with(slug, department),
        )
        .await;
        let refused = committed(&dispatch(&f), &request).await;
        assert_eq!(refused["error"]["code"], PROVISIONING_INVALID, "{refused}");
        assert_eq!(grew(&before, &written(&f).await)["agents"], 0, "{slug}");
    }
    let request = call(
        &f,
        &claim,
        ProvisioningKind::CreateAgent,
        with("billed", Some("billing")),
    )
    .await;
    let created = committed(&dispatch(&f), &request).await;
    assert_eq!(created["agent"]["slug"], "billed", "{created}");
    let linked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_skills AS link JOIN agents AS agent \
         ON agent.company_id=link.company_id AND agent.id=link.agent_id \
         JOIN skills AS skill ON skill.company_id=link.company_id AND skill.id=link.skill_id \
         WHERE agent.company_id=$1 AND agent.slug='billed' AND skill.slug='billing-policy'",
    )
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(linked, 1);
}

/// Plan07 02A (B1-F1): the Agent Builder refuses an explicit model whose connection belongs
/// outside the created agent's department, and provisions it inside.
#[tokio::test]
async fn unit_model_default_agent_builder_model_follows_the_placement_reach() {
    let (f, claim) = claimed(false).await;
    let tenant = company(&f).as_uuid();
    let billing = f.persistence().test_unit(tenant, "billing").await;
    CompanyPersistence::replace_unit_model_connections_for_user(
        f.persistence(),
        owner(&f).user_id(),
        tenant,
        billing,
        vec![CompanyModelConnectionWrite {
            provider: "anthropic".into(),
            api_key: Some("billing-key".into()),
            models: vec!["claude-billing".into()],
            is_default: true,
        }],
    )
    .await
    .unwrap();
    let mut outside = spec("outside");
    outside["provider"] = json!("anthropic");
    outside["model"] = json!("claude-billing");
    let request = call(&f, &claim, ProvisioningKind::CreateAgent, outside).await;
    let refused = committed(&dispatch(&f), &request).await;
    assert_eq!(refused["error"]["code"], PROVISIONING_INVALID, "{refused}");
    let mut inside = spec("inside");
    inside["provider"] = json!("anthropic");
    inside["model"] = json!("claude-billing");
    inside["department"] = json!("billing");
    let request = call(&f, &claim, ProvisioningKind::CreateAgent, inside).await;
    let created = committed(&dispatch(&f), &request).await;
    assert_eq!(created["agent"]["slug"], "inside", "{created}");
}
