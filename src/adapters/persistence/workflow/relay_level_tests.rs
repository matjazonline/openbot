//! Plan 12 (`12R-P01`, gate `12R-P01-D1` r2): carried access levels on internal relays.
//!
//! Test families:
//! - `relay_level_send_`: send/release ceiling `min(sender_ceiling, allowance)` for desks and
//!   agent addresses, `request.above_level` naming both levels (unrecoverable via error route),
//!   spoofed `app_domain` / external / low-cleared human on both desk and direct-agent threads
//!   retaining `knowledge.audience_below_content`, public desk / open agent without a rule capped
//!   at 0, rooms excluded from request rules.
//! - `relay_level_carry_`: `message_internal_relays` carries `content_level`, `content_exact`,
//!   `sender_ceiling`, `allowance`; inbound `messages` stamped and lower-cleared viewer restricted;
//!   SQL row/target guards reject forged levels/exactness/ceiling/allowance; system relay NULL/0.
//! - `relay_level_run_`: asked run admission ceiling `min(sender_ceiling, allowance, run_as,
//!   thread humans)`, `request.above_level` permanent refusal when `run_as` is below content,
//!   history `audience_on` and memory `destination_level_on` honor carried ceiling (including
//!   static children) and drop when a lower human joins, same-unit agents exchange above 0
//!   without an explicit rule.
//! - `relay_level_competing_`: concurrent rule lowering/removal during relay commit fails the
//!   deferred target guard (`AppError::Superseded`), commits nothing, and worker retry settles
//!   against the live rule without SMTP fallback.
use super::*;
use crate::adapters::persistence::workflow::{agent_history, knowledge, knowledge_release};
use crate::application::ports::department::DepartmentPersistence;
use crate::application::workflow::actions::*;
use crate::application::workflow::message::{MessageKind, builtin_message_snapshot};
use crate::entities::access_level::AccessLevel;
use crate::entities::address::AddressTarget;
use crate::entities::company_member::CompanyAccessRole;
use crate::entities::department::DepartmentId;
use crate::entities::transport::PrincipalId;
use crate::entities::user::Viewer;
use crate::entities::value_objects::EmailAddress;

fn departments(f: &AgentCase) -> PostgresDepartments {
    PostgresDepartments::new(
        f.people.role.p().clone(),
        crate::adapters::persistence::test_support::provisioning_templates(),
    )
}

fn scope(f: &AgentCase) -> DepartmentScope {
    DepartmentScope {
        actor: f.people.role.admission.binding.target.actor,
        company: f.people.role.company(),
    }
}

async fn root_unit(f: &AgentCase) -> DepartmentId {
    DepartmentId::new(
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.people.role.company().as_uuid())
            .fetch_one(f.people.role.p().pool())
            .await
            .unwrap(),
    )
}

async fn set_rule(f: &AgentCase, asked: Uuid, asking: DepartmentId, level: AccessLevel) {
    departments(f)
        .set_request_rule(scope(f), DepartmentId::new(asked), asking, level)
        .await
        .unwrap();
}

async fn primary_address(f: &AgentCase, target: AddressTarget) -> String {
    sqlx::query_scalar(
        "SELECT address.slug || '@' || company.slug || '.agents.test' FROM addresses AS address \
         JOIN companies AS company ON company.id=address.company_id WHERE address.company_id=$1 \
         AND address.is_primary AND address.channel_id IS NOT DISTINCT FROM $2 \
         AND address.principal_id IS NOT DISTINCT FROM $3",
    )
    .bind(f.people.role.company().as_uuid())
    .bind(target.desk_id())
    .bind(target.principal_id().map(PrincipalId::as_uuid))
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap()
}

/// Remove the synthetic external principal that `spoofed_from_department` attached to the thread
/// so the thread represents a genuine agent-only thread (zero human/external participants).
async fn strip_non_agent_thread_principals(f: &AgentCase, thread: Uuid) {
    sqlx::query(
        "DELETE FROM thread_principals AS party USING principals AS principal \
         WHERE party.company_id=$1 AND party.thread_id=$2 \
           AND principal.company_id=party.company_id AND principal.id=party.principal_id \
           AND principal.kind IN ('person', 'external')",
    )
    .bind(f.people.role.company().as_uuid())
    .bind(thread)
    .execute(f.people.role.p().pool())
    .await
    .unwrap();
}

/// Like `deliver_rerun`, with a fresh command key so one test can admit multiple reruns.
async fn deliver_rerun_unique(f: &AgentCase, root: RunId, thread: Uuid) -> RunId {
    let p = f.people.role.p();
    let (binding, input): (Uuid, Value) =
        sqlx::query_as("SELECT binding_id, input FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(f.people.role.company().as_uuid())
            .bind(root.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    let key = format!("relay-rerun-{}", Uuid::new_v4().simple());
    let mut request = f
        .people
        .role
        .admission
        .request(&key, f.people.role.admission.manual());
    request.binding_id = WorkflowBindingId::new(binding);
    request.association = RelatedAssociation::Thread {
        target: AddressTarget::Principal(f.created.principal_id),
        thread_id: RelatedThreadId::new(thread),
    };
    request.input = input;
    request.rerun_of = Some(root);
    request.delivery_policy = crate::application::workflow::DeliveryPolicy::Deliver;
    let prepared = f.people.role.admission.prepare(request).await;
    let AdmissionResult::Created(rerun) = p.admit(&prepared).await.unwrap() else {
        panic!("the authorized deliver rerun was not created")
    };
    rerun
}

/// Set a run's `knowledge_ceiling`, `content_level`, and `content_exact` for a release test.
async fn set_run_levels(
    f: &AgentCase,
    run: RunId,
    ceiling: AccessLevel,
    content: AccessLevel,
    exact: bool,
) {
    let mut tx = f.people.role.p().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_runs SET knowledge_ceiling=$3::smallint, content_level=$4::smallint, \
           content_exact=$5 WHERE company_id=$1 AND id=$2",
    )
    .bind(f.people.role.company().as_uuid())
    .bind(run.as_uuid())
    .bind(ceiling.as_i16())
    .bind(content.as_i16())
    .bind(exact)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// Build a `FrozenAction` for `message.reply` or `message.send` on `run`'s first execution
/// owned by the agent `f.created.agent.id`, without needing an LLM round-trip.
async fn frozen_message_action(
    f: &AgentCase,
    run: RunId,
    kind: MessageKind,
    arguments: Value,
) -> FrozenAction {
    let p = f.people.role.p();
    let company = f.people.role.company();
    let execution: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 ORDER BY activation LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let actor: Uuid =
        sqlx::query_scalar("SELECT actor_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    let scope = ActionScope {
        company,
        run,
        execution: ExecutionId::new(execution),
    };
    let name = crate::domain::workflow::TypeName::parse(kind.name()).unwrap();
    let request = ActionRequest {
        scope,
        operation_key: name.clone(),
        target: ActionTarget::Local {
            resource: company.as_uuid(),
            resource_kind: crate::domain::workflow::TypeName::parse("messaging").unwrap(),
        },
        contract: builtin_message_snapshot(company, kind).unwrap(),
        arguments,
        idempotency: None,
        context: ActionPolicyContext {
            calendar: None,
            sheets: None,
            gmail: None,
            integration: None,
            sandbox_integration: false,
            actor: actor.into(),
            capability_ceiling: vec![name],
            approval_required: false,
            origin: crate::application::agent::ToolCallOrigin::Agent(
                crate::application::agent::AgentToolOrigin {
                    manifest: crate::entities::agent_capability::DependencyManifestId::new(
                        Uuid::new_v4(),
                    ),
                    agent: crate::entities::agent_capability::AgentId::new(f.created.agent.id),
                    revision: crate::entities::agent_capability::AgentRevisionId::new(
                        Uuid::new_v4(),
                    ),
                    binding: crate::entities::agent_capability::AgentBindingId::new(Uuid::new_v4()),
                },
            ),
        },
    };
    FrozenAction::restore(serde_json::to_value(request).unwrap()).unwrap()
}

struct QueuedLevelHop<'a> {
    case: &'a AgentCase,
    delivery: DeliveryId,
    email: OutboundEmailV1,
    target: AddressTarget,
}

async fn received_hops(q: &QueuedLevelHop<'_>) -> Vec<ReceivedHop> {
    sqlx::query_as(
        "SELECT message.author_principal_id AS author_principal, relay.sender_principal_id AS sender_principal \
         FROM message_internal_relays AS relay JOIN messages AS message \
           ON message.company_id=relay.company_id AND message.id=relay.message_id \
         JOIN thread_messages AS membership \
           ON membership.company_id=message.company_id AND membership.message_id=message.id \
         WHERE relay.company_id=$1 AND relay.delivery_id=$2 AND membership.channel_id IS NOT DISTINCT FROM $3 \
           AND membership.principal_id IS NOT DISTINCT FROM $4 \
           AND message.role='agent' AND message.direction='inbound'",
    )
    .bind(q.case.people.role.company().as_uuid())
    .bind(q.delivery.as_uuid())
    .bind(q.target.desk_id())
    .bind(q.target.principal_id().map(PrincipalId::as_uuid))
    .fetch_all(q.case.people.role.p().pool())
    .await
    .unwrap()
}

/// Queue a real relayed delivery from `f.created.agent` at (`ceiling`, `content`, `exact`)
/// targeting `target`, on an agent-only thread so release permits up to `min(ceiling, allowance)`.
async fn queued_at_level<'a>(
    f: &'a AgentCase,
    target: AddressTarget,
    ceiling: AccessLevel,
    content: AccessLevel,
    exact: bool,
    body: &str,
) -> (QueuedLevelHop<'a>, RunId, Uuid) {
    let address = primary_address(f, target).await;
    let (root, _) = Box::pin(settle_root(f)).await;
    let (source, thread) = spoofed_from_department(f, &address).await;
    strip_non_agent_thread_principals(f, thread).await;
    let rerun = Box::pin(deliver_rerun(f, root, thread)).await;
    set_run_levels(f, rerun, ceiling, content, exact).await;
    let delivery = Box::pin(queued_reply_saying(f, rerun, source, body)).await;
    let email = frozen(f, delivery).await;
    (
        QueuedLevelHop {
            case: f,
            delivery,
            email,
            target,
        },
        rerun,
        thread,
    )
}

/// Create an agent in `department` as `actor` and return `(agent_id, principal_id)`.
async fn create_unit_agent_as(
    f: &AgentCase,
    actor: WorkflowActor,
    department: DepartmentId,
    slug: &str,
    open_to_public: bool,
) -> (Uuid, PrincipalId) {
    use crate::adapters::persistence::{
        company_agent::CompanyAgentService, test_support::provisioning_templates,
    };
    use crate::application::use_cases::agent::{AgentPlacement, AgentWrite, CompanyAgents};
    use crate::services::test_support::{SCRIPTED_MODEL, SCRIPTED_PROVIDER};
    let p = f.people.role.p();
    let company = f.people.role.company();
    let service = CompanyAgentService::new(p.clone(), provisioning_templates());
    let created = Box::pin(service.create(
        actor,
        company,
        AgentWrite {
            name: format!("Agent {slug}"),
            slug: slug.into(),
            tool_bindings: Some(vec![
                crate::entities::agent_capability::AgentToolBinding::builtin(
                    AgentBuiltinTool::MessageReply,
                ),
            ]),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            ..Default::default()
        },
        Some(AgentPlacement {
            department,
            role: None,
        }),
    ))
    .await
    .unwrap();
    if open_to_public {
        sqlx::query("UPDATE principals SET open_to_public=true WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(created.principal_id.as_uuid())
            .execute(p.pool())
            .await
            .unwrap();
    }
    (created.agent.id, created.principal_id)
}

/// Create an agent in `department` and return `(agent_id, principal_id)`.
async fn create_unit_agent(
    f: &AgentCase,
    department: DepartmentId,
    slug: &str,
    open_to_public: bool,
) -> (Uuid, PrincipalId) {
    create_unit_agent_as(
        f,
        f.people.role.admission.binding.target.actor,
        department,
        slug,
        open_to_public,
    )
    .await
}

/// Create a desk in `department` with explicit `public` (`access_mode = 'public'` vs `'members'`).
async fn create_unit_desk(
    f: &AgentCase,
    department: DepartmentId,
    slug: &str,
    public: bool,
) -> Uuid {
    let p = f.people.role.p();
    let company = f.people.role.company().as_uuid();
    let desk = crate::adapters::persistence::test_support::create_channel(
        p,
        company,
        ChannelWrite {
            name: format!("Desk {slug}"),
            slug: slug.into(),
            enabled: true,
            department_id: Some(department),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    if public {
        sqlx::query("UPDATE channels SET access_mode='public' WHERE company_id=$1 AND id=$2")
            .bind(company)
            .bind(desk.id)
            .execute(p.pool())
            .await
            .unwrap();
    }
    desk.id
}

/// Add a verified company member at `level` and return `(user_id, principal_id, Viewer)`.
async fn add_member_at_level(
    f: &AgentCase,
    email: &str,
    level: AccessLevel,
) -> (Uuid, PrincipalId, Viewer) {
    let p = f.people.role.p();
    let company = f.people.role.company();
    let user = p
        .create_user(&Uuid::new_v4().simple().to_string(), email, "hash")
        .await
        .unwrap();
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(user.id)
        .execute(p.pool())
        .await
        .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        p.pool(),
        company,
        user.id,
        CompanyAccessRole::Member,
        level,
    )
    .await;
    let principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
    )
    .bind(company.as_uuid())
    .bind(user.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let viewer = Viewer {
        user_id: user.id,
        email: EmailAddress::from(email),
        email_verified_at: Some(chrono::Utc::now()),
    };
    (user.id, PrincipalId::new(principal), viewer)
}

/// 01A.1 + 01A.2: release ceiling for desks and agent addresses is `min(sender_ceiling, allowance)`;
/// refusing above that limit emits `request.above_level` naming both levels; public desks and open
/// agents without a rule cap at 0; same-unit targets need no rule; rooms do not use request rules.
#[tokio::test]
async fn relay_level_send_reply_to_other_unit_desk_and_agent_enforces_rule_ceiling_and_code() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Finance".into(),
                slug: "finance".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let other_desk = create_unit_desk(&f, other_unit, "finance-desk", false).await;
    let other_public_desk = create_unit_desk(&f, other_unit, "finance-public", true).await;
    let (_, other_agent) = create_unit_agent(&f, other_unit, "finance-agent", true).await;
    let same_desk = create_unit_desk(&f, f.people.role.department, "same-unit-desk", false).await;
    let room_target = receiving_target(&f, Receiver::Room).await;

    let (root, _) = Box::pin(settle_root(&f)).await;

    // Helper: evaluate `message.reply` to `target` at `(ceiling, content)` on an agent-only thread.
    let eval_reply = |target: AddressTarget, ceiling: AccessLevel, content: AccessLevel| {
        let f = &f;
        let p = p.clone();
        async move {
            let addr = primary_address(f, target).await;
            let (source, thread) = spoofed_from_department(f, &addr).await;
            strip_non_agent_thread_principals(f, thread).await;
            let rerun = Box::pin(deliver_rerun_unique(f, root, thread)).await;
            set_run_levels(f, rerun, ceiling, content, true).await;
            let action = frozen_message_action(
                f,
                rerun,
                MessageKind::Reply,
                json!({"source_message": source, "content": {"body": "confidential quote"}}),
            )
            .await;
            let mut tx = p.pool().begin().await.unwrap();
            let res = knowledge_release::evaluate_on(
                &mut tx,
                Some(DOMAIN),
                &action,
                knowledge_release::MessageRecipients::Current,
            )
            .await;
            tx.rollback().await.unwrap();
            res
        }
    };

    // 1. Public desk & open agent in another unit with NO rule: cap at 0, refuse level 1 with `request.above_level`.
    for target in [
        AddressTarget::Desk(other_public_desk),
        AddressTarget::Principal(other_agent),
    ] {
        let ok0 = eval_reply(target, AccessLevel::L5, AccessLevel::L0)
            .await
            .expect("level 0 allowed without a rule");
        assert_eq!(ok0.destination, AccessLevel::L0);
        let err1 = eval_reply(target, AccessLevel::L5, AccessLevel::L1)
            .await
            .expect_err("level 1 above 0 must refuse");
        assert!(
            matches!(
                err1,
                AppError::RequestAboveLevel {
                    content: AccessLevel::L1,
                    limit: AccessLevel::L0
                }
            ),
            "expected RequestAboveLevel(1, 0), got {err1:?}"
        );
        assert_eq!(
            err1.knowledge_code(),
            Some(crate::app_error::REQUEST_ABOVE_LEVEL)
        );
        let msg = err1.to_string();
        assert!(msg.contains('1') && msg.contains('0'), "{msg}");
        assert!(!msg.contains("confidential") && !msg.contains('@'), "{msg}");
    }

    // 2. Add Sales -> Finance rule at level 3: both Finance's desk and Finance's agent allow 3 and refuse 4.
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L3,
    )
    .await;
    for target in [
        AddressTarget::Desk(other_desk),
        AddressTarget::Principal(other_agent),
    ] {
        let ok3 = eval_reply(target, AccessLevel::L5, AccessLevel::L3)
            .await
            .expect("level 3 matches rule");
        assert_eq!(ok3.destination, AccessLevel::L3);
        let err4 = eval_reply(target, AccessLevel::L5, AccessLevel::L4)
            .await
            .expect_err("level 4 exceeds rule 3");
        assert!(
            matches!(
                err4,
                AppError::RequestAboveLevel {
                    content: AccessLevel::L4,
                    limit: AccessLevel::L3
                }
            ),
            "expected RequestAboveLevel(4, 3), got {err4:?}"
        );
    }

    // 3. Sender ceiling lower than rule (`ceiling = 2, rule = 5`): destination capped at min(2, 5) = 2.
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L5,
    )
    .await;
    let capped = eval_reply(
        AddressTarget::Desk(other_desk),
        AccessLevel::L2,
        AccessLevel::L2,
    )
    .await
    .expect("content 2 within min(ceiling 2, rule 5)");
    assert_eq!(capped.destination, AccessLevel::L2);

    // 4. Same-unit desk with NO explicit rule: level 5 allowed (allowance 9, capped at ceiling 5).
    let same = eval_reply(
        AddressTarget::Desk(same_desk),
        AccessLevel::L5,
        AccessLevel::L5,
    )
    .await
    .expect("same-unit desk allows up to sender ceiling");
    assert_eq!(same.destination, AccessLevel::L5);

    // 5. Room target does NOT use request rules: reply email stays level 0 with `knowledge.audience_below_content`.
    let room_err = eval_reply(room_target, AccessLevel::L5, AccessLevel::L1)
        .await
        .expect_err("room email release does not apply request rules");
    assert!(
        matches!(
            room_err,
            AppError::KnowledgeRelease {
                content: AccessLevel::L1,
                destination: AccessLevel::L0
            }
        ),
        "expected KnowledgeRelease on room address, got {room_err:?}"
    );
}

/// 01A.1 + 01A.2 + F2: `message.send` (`DestinationKind::Channel`) to another unit's desk enforces
/// the request allowance, refuses with `request.above_level` (unrecoverable via `fails_run()`),
/// and maps `AppError::RequestAboveLevel` to HTTP 403 FORBIDDEN naming both levels.
#[tokio::test]
async fn relay_level_send_message_send_to_other_unit_desk_refuses_above_allowance_and_cannot_recover()
 {
    use axum::response::IntoResponse;

    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Legal".into(),
                slug: "legal".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let legal_desk = create_unit_desk(&f, other_unit, "legal-desk", false).await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L3,
    )
    .await;

    let (root, _) = Box::pin(settle_root(&f)).await;
    let addr = primary_address(&f, AddressTarget::Desk(legal_desk)).await;
    let (_, thread) = spoofed_from_department(&f, &addr).await;
    let rerun = Box::pin(deliver_rerun(&f, root, thread)).await;

    let send_action = frozen_message_action(
        &f,
        rerun,
        MessageKind::Send,
        json!({
            "destinations": [{"kind": "channel", "id": legal_desk}],
            "content": {"subject": "Review", "body": "Deal terms"}
        }),
    )
    .await;

    // Level 3 allowed.
    set_run_levels(&f, rerun, AccessLevel::L5, AccessLevel::L3, true).await;
    {
        let mut tx = p.pool().begin().await.unwrap();
        let ok = knowledge_release::evaluate_on(
            &mut tx,
            p.app_domain(),
            &send_action,
            knowledge_release::MessageRecipients::Current,
        )
        .await
        .expect("level 3 message.send within rule 3");
        assert_eq!(ok.destination, AccessLevel::L3);
        tx.rollback().await.unwrap();
    }

    // Level 4 refused with `request.above_level`.
    set_run_levels(&f, rerun, AccessLevel::L5, AccessLevel::L4, true).await;
    let err = {
        let mut tx = p.pool().begin().await.unwrap();
        let res = knowledge_release::evaluate_on(
            &mut tx,
            p.app_domain(),
            &send_action,
            knowledge_release::MessageRecipients::Current,
        )
        .await
        .expect_err("level 4 message.send above rule 3 must refuse");
        tx.rollback().await.unwrap();
        res
    };
    assert!(matches!(
        err,
        AppError::RequestAboveLevel {
            content: AccessLevel::L4,
            limit: AccessLevel::L3
        }
    ));

    // Step failure mapping: terminal, `request.above_level`, carries both levels, `fails_run() == true`.
    let wf_failure = action_step_failure(ActionFamily::Message, ActionStepOutcome::Dispatch(&err));
    assert_eq!(wf_failure.failure.code().as_str(), "request.above_level");
    assert_eq!(wf_failure.failure.class(), FailureClass::Terminal);
    assert!(
        wf_failure.failure.fails_run(),
        "request.above_level must not be recoverable by an authored error route"
    );
    assert_eq!(
        wf_failure.failure.knowledge_refusal(),
        Some(crate::domain::workflow::KnowledgeRefusal {
            content: AccessLevel::L4,
            destination: AccessLevel::L3,
        })
    );

    // HTTP mapping: 403 FORBIDDEN with code `request.above_level` and both levels.
    let response = err.into_response();
    assert_eq!(response.status(), axum::http::StatusCode::FORBIDDEN);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["code"], "request.above_level");
    let text = payload["error"].as_str().unwrap();
    assert!(text.contains('4') && text.contains('3'), "{text}");
}

/// 01A.1 + F1: a spoofed external domain (`treasury-desk@<company>.evil.com`) is NEVER matched as
/// an internal relay target, and a lower-cleared human participant on a direct-agent inbox thread
/// (where `channel_id IS NULL`) lowers the release audience and emits
/// `knowledge.audience_below_content`.
#[tokio::test]
async fn relay_level_send_spoofed_domain_and_thread_humans_keep_audience_below_content() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company().as_uuid();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Treasury".into(),
                slug: "treasury".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let treasury_desk = create_unit_desk(&f, other_unit, "treasury-desk", false).await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L5,
    )
    .await;
    let (root, _) = Box::pin(settle_root(&f)).await;

    // 1. Spoofed external domain: same local part + company slug, wrong domain (`evil.com`).
    let company_slug: String = sqlx::query_scalar("SELECT slug::text FROM companies WHERE id=$1")
        .bind(company)
        .fetch_one(p.pool())
        .await
        .unwrap();
    let spoofed = format!("treasury-desk@{company_slug}.evil.com");
    let (spoofed_source, spoofed_thread) = spoofed_from_department(&f, &spoofed).await;
    strip_non_agent_thread_principals(&f, spoofed_thread).await;
    let spoofed_rerun = Box::pin(deliver_rerun_unique(&f, root, spoofed_thread)).await;
    set_run_levels(&f, spoofed_rerun, AccessLevel::L5, AccessLevel::L3, true).await;
    let spoofed_action = frozen_message_action(
        &f,
        spoofed_rerun,
        MessageKind::Reply,
        json!({"source_message": spoofed_source, "content": {"body": "secret"}}),
    )
    .await;
    {
        let mut tx = p.pool().begin().await.unwrap();
        let err = knowledge_release::evaluate_on(
            &mut tx,
            Some(DOMAIN),
            &spoofed_action,
            knowledge_release::MessageRecipients::Current,
        )
        .await
        .expect_err("spoofed domain must never be treated as an internal relay");
        assert!(
            matches!(
                err,
                AppError::KnowledgeRelease {
                    content: AccessLevel::L3,
                    destination: AccessLevel::L0
                }
            ),
            "expected KnowledgeRelease(3, 0), got {err:?}"
        );
        tx.rollback().await.unwrap();
    }

    // 2. F1 check: direct-agent inbox thread (`channel_id IS NULL`, `target_principal_id = agent`)
    // replying to a level-5 internal relay target, with a level-1 person on the thread!
    let real_addr = primary_address(&f, AddressTarget::Desk(treasury_desk)).await;
    let (source, direct_thread) = spoofed_from_department(&f, &real_addr).await;
    strip_non_agent_thread_principals(&f, direct_thread).await;
    let rerun = Box::pin(deliver_rerun_unique(&f, root, direct_thread)).await;
    set_run_levels(&f, rerun, AccessLevel::L5, AccessLevel::L3, true).await;
    let action = frozen_message_action(
        &f,
        rerun,
        MessageKind::Reply,
        json!({"source_message": source, "content": {"body": "secret"}}),
    )
    .await;
    // Before adding the person: agent-only direct thread allows level 3 (rule 5) when app_domain is set,
    // and fails closed to KnowledgeRelease when app_domain is None.
    {
        let mut tx = p.pool().begin().await.unwrap();
        let no_domain_err = knowledge_release::evaluate_on(
            &mut tx,
            None,
            &action,
            knowledge_release::MessageRecipients::Current,
        )
        .await
        .expect_err("missing app_domain must fail closed and never match internal relay");
        assert!(matches!(
            no_domain_err,
            AppError::KnowledgeRelease {
                content: AccessLevel::L3,
                destination: AccessLevel::L0
            }
        ));
        let ok = knowledge_release::evaluate_on(
            &mut tx,
            Some(DOMAIN),
            &action,
            knowledge_release::MessageRecipients::Current,
        )
        .await
        .expect("agent-only direct thread succeeds up to rule 5");
        assert_eq!(ok.destination, AccessLevel::L5);
        tx.rollback().await.unwrap();
    }
    // Add a level-1 person to `thread_principals` on that direct-agent thread (`channel_id IS NULL`).
    let (_, low_person, _) =
        add_member_at_level(&f, "low-direct@company.test", AccessLevel::L1).await;
    sqlx::query(
        "INSERT INTO thread_principals (company_id, channel_id, thread_id, principal_id, role, target_principal_id) \
         VALUES ($1, NULL, $2, $3, 'participant', $4)",
    )
    .bind(company)
    .bind(direct_thread)
    .bind(low_person.as_uuid())
    .bind(f.created.principal_id.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    {
        let mut tx = p.pool().begin().await.unwrap();
        let err = knowledge_release::evaluate_on(
            &mut tx,
            Some(DOMAIN),
            &action,
            knowledge_release::MessageRecipients::Current,
        )
        .await
        .expect_err("level-1 human on direct-agent thread must block level-3 relay");
        assert!(
            matches!(
                err,
                AppError::KnowledgeRelease {
                    content: AccessLevel::L3,
                    destination: AccessLevel::L1
                }
            ),
            "expected KnowledgeRelease(3, 1) on direct-agent thread, got {err:?}"
        );
        tx.rollback().await.unwrap();
    }
}

/// 01A.2 + 12R-P01-B1-R1-F1: a single multi-destination `message.send` mixing another unit's desk
/// (`channel`) and an email `user` destination reports `knowledge.audience_below_content` when the
/// user audience is tighter (or tied at the tightest bound), and `request.above_level` when the
/// desk's request allowance is strictly tighter.
#[tokio::test]
async fn relay_level_send_mixed_relay_and_user_destinations_report_strictest_limit_code() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Tax".into(),
                slug: "tax".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let tax_desk = create_unit_desk(&f, other_unit, "tax-desk", false).await;
    let (low_user, _, _) =
        add_member_at_level(&f, "tax-low-user@company.test", AccessLevel::L1).await;
    let (high_user, _, _) =
        add_member_at_level(&f, "tax-high-user@company.test", AccessLevel::L5).await;
    let (tied_user, _, _) =
        add_member_at_level(&f, "tax-tied-user@company.test", AccessLevel::L2).await;

    let (root, _) = Box::pin(settle_root(&f)).await;
    let addr = primary_address(&f, AddressTarget::Desk(tax_desk)).await;
    let (_, thread) = spoofed_from_department(&f, &addr).await;
    let rerun = Box::pin(deliver_rerun_unique(&f, root, thread)).await;
    set_run_levels(&f, rerun, AccessLevel::L5, AccessLevel::L3, true).await;

    let eval_mixed = |user_id: Uuid| {
        let f = &f;
        let p = p.clone();
        async move {
            let action = frozen_message_action(
                f,
                rerun,
                MessageKind::Send,
                json!({
                    "destinations": [
                        {"kind": "channel", "id": tax_desk},
                        {"kind": "user", "id": user_id}
                    ],
                    "content": {"subject": "Mixed fanout", "body": "Level 3 memo"}
                }),
            )
            .await;
            let mut tx = p.pool().begin().await.unwrap();
            let res = knowledge_release::evaluate_on(
                &mut tx,
                Some(DOMAIN),
                &action,
                knowledge_release::MessageRecipients::Current,
            )
            .await;
            tx.rollback().await.unwrap();
            res
        }
    };

    // 1. User tighter than desk (`user = 1 < desk rule = 4`, `content = 3`):
    //    audience bound wins -> `knowledge.audience_below_content`.
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L4,
    )
    .await;
    let user_tighter = eval_mixed(low_user)
        .await
        .expect_err("low user in mixed send must refuse");
    assert!(
        matches!(
            user_tighter,
            AppError::KnowledgeRelease {
                content: AccessLevel::L3,
                destination: AccessLevel::L1
            }
        ),
        "expected KnowledgeRelease(3, 1), got {user_tighter:?}"
    );

    // 2. Desk tighter than user (`desk rule = 2 < user = 5`, `content = 3`):
    //    relay request bound is strictly tightest -> `request.above_level`.
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L2,
    )
    .await;
    let desk_tighter = eval_mixed(high_user)
        .await
        .expect_err("tighter desk rule in mixed send must refuse");
    assert!(
        matches!(
            desk_tighter,
            AppError::RequestAboveLevel {
                content: AccessLevel::L3,
                limit: AccessLevel::L2
            }
        ),
        "expected RequestAboveLevel(3, 2), got {desk_tighter:?}"
    );

    // 3. Tied at the tightest level (`desk rule = 2 == user = 2`, `content = 3`):
    //    audience bound is at destination -> `knowledge.audience_below_content`.
    let tied = eval_mixed(tied_user)
        .await
        .expect_err("tied mixed send must refuse");
    assert!(
        matches!(
            tied,
            AppError::KnowledgeRelease {
                content: AccessLevel::L3,
                destination: AccessLevel::L2
            }
        ),
        "expected KnowledgeRelease(3, 2) on equal tie, got {tied:?}"
    );

    // 4. Both satisfy `content = 3` (`desk rule = 4`, `user = 5`): succeeds with destination 4.
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L4,
    )
    .await;
    let ok = eval_mixed(high_user)
        .await
        .expect("mixed send within both bounds succeeds");
    assert_eq!(ok.destination, AccessLevel::L4);
}

#[path = "relay_level_carry_tests.rs"]
mod carry_and_run;
#[path = "relay_level_competing_tests.rs"]
mod competing;
#[path = "relay_level_integration_tests.rs"]
mod integration;
