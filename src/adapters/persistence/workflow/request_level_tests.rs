//! `request_level_` (plan 11 p03, gate 11A-P03-D1 D1.5): a call child reads no higher than the
//! lowest of the caller's ceiling, the request allowance and its `run_as` person; a request whose
//! content is above that is refused before any write; the answer raises the caller's content.
//! Beside them, the `channel_call_authority_` rule cases that need the same level fixtures.
use super::channel_call_support::*;
use super::*;
use crate::adapters::persistence::workflow::channel_call_target::CallStart;
use crate::application::workflow::channel_call::{
    ChannelCallDispatch, REQUEST_ABOVE_LEVEL, REVOKED, TARGET_UNAVAILABLE,
};
use crate::entities::access_level::AccessLevel;

fn level(value: i16) -> AccessLevel {
    AccessLevel::try_from(value).unwrap()
}

/// The desk's `run_as` person reads at `value`.
async fn run_as_reads(s: &CallSetup, value: i16) {
    sqlx::query(
        "UPDATE department_members SET access_level=$3 WHERE company_id=$1 AND root_user_id=$2",
    )
    .bind(s.company().as_uuid())
    .bind(s.run_as)
    .bind(value)
    .execute(s.pool())
    .await
    .unwrap();
}

/// The calling run's stored ceiling and content, set directly (the run's own level writers have
/// their tests).
async fn caller_reads(s: &CallSetup, run: RunId, ceiling: i16, content: i16) {
    let mut tx = s.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE workflow_runs SET knowledge_ceiling=$2, content_level=$3 WHERE id=$1")
        .bind(run.as_uuid())
        .bind(ceiling)
        .bind(content)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn ceiling_of(s: &CallSetup, run: RunId) -> i16 {
    sqlx::query_scalar("SELECT knowledge_ceiling::smallint FROM workflow_runs WHERE id=$1")
        .bind(run.as_uuid())
        .fetch_one(s.pool())
        .await
        .unwrap()
}

/// Each of the three bounds is the one that binds in turn.
#[tokio::test]
async fn request_level_child_ceiling_is_the_lowest_of_caller_rule_and_run_as() {
    for (caller, rule, run_as, expected) in [(5, 3, 5, 3), (5, 9, 2, 2), (1, 9, 5, 1)] {
        let s = CallSetup::new().await;
        s.ask_rule(Some(level(rule))).await;
        run_as_reads(&s, run_as).await;
        let claim = s.claim(&format!("level-{caller}-{rule}-{run_as}")).await;
        caller_reads(&s, claim.fence.scope.run, caller, 0).await;
        let child = started(s.start(&claim, &s.arguments("Levels")).await.unwrap());
        assert_eq!(
            ceiling_of(&s, child).await,
            expected,
            "caller {caller}, rule {rule}, run_as {run_as}"
        );
    }
}

/// Content above the child's ceiling (here the rule's level) is refused before any write; at the
/// ceiling it starts. The message names both levels.
#[tokio::test]
async fn request_level_content_above_the_allowance_is_refused() {
    let s = CallSetup::new().await;
    s.ask_rule(Some(level(3))).await;
    run_as_reads(&s, 5).await;
    let claim = s.claim("level-above").await;
    caller_reads(&s, claim.fence.scope.run, 5, 4).await;
    let CallStart::Answered(value) = s.start(&claim, &s.arguments("Above")).await.unwrap() else {
        panic!("refused before any write");
    };
    assert_eq!(value["error"]["code"], REQUEST_ABOVE_LEVEL);
    let message = value["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("level 4") && message.contains("up to level 3"),
        "{message}"
    );
    assert_no_call_rows(&s).await;
    let claim = s.claim("level-at").await;
    caller_reads(&s, claim.fence.scope.run, 5, 3).await;
    let child = started(s.start(&claim, &s.arguments("At")).await.unwrap());
    assert_eq!(ceiling_of(&s, child).await, 3);
}

/// The child's answer carries its content level back: the caller's content rises to it.
#[tokio::test]
async fn request_level_the_answer_raises_the_callers_content() {
    let s = CallSetup::new().await;
    s.ask_rule(Some(level(3))).await;
    run_as_reads(&s, 5).await;
    let claim = s.claim("level-answer").await;
    let scope = claim.fence.scope;
    caller_reads(&s, scope.run, 5, 0).await;
    let arguments = s.arguments("Read at three");
    assert!(matches!(
        s.call(&claim, &arguments).await.unwrap(),
        crate::application::workflow::agent::AgentToolObservation::Parked(_)
    ));
    let child = s.tool.finish_child(scope).await;
    assert_eq!(ceiling_of(&s, child.run).await, 3);
    caller_reads(&s, child.run, 3, 3).await;
    let resumed = continued(&s, scope).await;
    let saved = s.tool.channel_call(&arguments, &resumed).await;
    let answer = result(s.p().call_channel(resumed.fence, saved).await.unwrap());
    assert_eq!(answer, done(child.run));
    assert_eq!(levels(&s, scope.run).await.0, 3, "the caller read level 3");
}

/// A public desk needs no rule: the call starts and its child reads at level 0, however high the
/// caller and `run_as` read (gate r5). A members-only desk needs one: the owner's own run and an
/// explicit `participate` grant are refused without it, and the rule alone admits the call.
#[tokio::test]
async fn channel_call_authority_public_desk_at_level_zero_members_desk_needs_a_rule() {
    for (public, granted, ruled) in [
        (true, false, false),
        (false, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let s = CallSetup::new().await;
        s.public(public).await;
        if !ruled {
            s.ask_rule(None).await;
        }
        s.participate(granted).await;
        run_as_reads(&s, 5).await;
        let claim = s.claim("authority").await;
        let actor: Uuid = sqlx::query_scalar("SELECT actor_id FROM workflow_runs WHERE id=$1")
            .bind(claim.fence.scope.run.as_uuid())
            .fetch_one(s.pool())
            .await
            .unwrap();
        assert_eq!(actor, s.owner().user_id(), "the owner's own run");
        caller_reads(&s, claim.fence.scope.run, 5, 0).await;
        let start = s.start(&claim, &s.arguments("Ask")).await.unwrap();
        let case = format!("public {public}, granted {granted}, ruled {ruled}");
        if public || ruled {
            let child = started(start);
            assert_eq!(ceiling_of(&s, child).await, 0, "{case}");
        } else {
            assert_eq!(answered(start), TARGET_UNAVAILABLE, "{case}");
            assert_no_call_rows(&s).await;
        }
    }
}

/// A desk switched from public to members-only while a call waits, with no rule, revokes it; a
/// rule removed from a public desk does not, since its child reads at level 0 (gate r5).
#[tokio::test]
async fn channel_call_authority_public_to_members_revokes_a_waiting_call() {
    for switched in [true, false] {
        let s = CallSetup::new().await;
        let arguments = s.arguments("Switched");
        let (scope, child) =
            finished(&s, &format!("authority-switch-{switched}"), &arguments).await;
        assert_eq!(ceiling_of(&s, child).await, 0);
        s.ask_rule(None).await;
        if switched {
            s.public(false).await;
        }
        let resumed = continued(&s, scope).await;
        let answer = result(s.call(&resumed, &arguments).await.unwrap());
        if switched {
            assert_eq!(code(&answer), REVOKED, "{answer}");
        } else {
            assert_eq!(answer, done(child));
        }
    }
}

/// A rule lowered while the call waits revokes it only below the child's frozen ceiling: at or
/// above it the answer is consumed; below it the call settles revoked.
#[tokio::test]
async fn channel_call_authority_lowered_rule_revokes_only_below_the_child_ceiling() {
    for (lowered, revoked) in [(3, false), (2, false), (1, true)] {
        let s = CallSetup::new().await;
        s.ask_rule(Some(level(5))).await;
        run_as_reads(&s, 2).await;
        let arguments = s.arguments("Lowered");
        let (scope, child) =
            finished(&s, &format!("authority-lowered-{lowered}"), &arguments).await;
        assert_eq!(ceiling_of(&s, child).await, 2);
        s.ask_rule(Some(level(lowered))).await;
        let resumed = continued(&s, scope).await;
        let answer = result(s.call(&resumed, &arguments).await.unwrap());
        if revoked {
            assert_eq!(code(&answer), REVOKED, "lowered to {lowered}: {answer}");
        } else {
            assert_eq!(answer, done(child), "lowered to {lowered}");
        }
    }
}

/// Plan 12 p02 Check 2: `channel.call` and internal relays apply the exact same request allowance
/// (`request_allowance` / `relay_target_allowance`) to the same caller-desk pair across every rule
/// state (cross-unit rule 3, lowered rule 1, public desk without rule -> 0, same-unit desk -> 9).
#[tokio::test]
async fn relay_level_integration_channel_call_and_relay_apply_the_same_allowance_to_the_same_pair()
{
    use crate::adapters::persistence::workflow::knowledge_release;
    use crate::application::workflow::actions::{
        ActionPolicyContext, ActionRequest, ActionScope, ActionTarget, FrozenAction,
    };
    use crate::application::workflow::message::{MessageKind, builtin_message_snapshot};
    use crate::entities::address::AddressTarget;
    use crate::entities::transport::PrincipalId;
    use serde_json::json;

    let cases = [
        // (public, same_unit, rule_level, expected_limit, expected_sql_allowance)
        (false, false, Some(3i16), 3i16, Some(3i16)),
        (false, false, Some(1i16), 1i16, Some(1i16)),
        (true, false, None, 0i16, None),
        (false, true, None, 5i16, Some(9i16)),
    ];

    for (public, same_unit, rule_level, expected_limit, expected_sql_allowance) in cases {
        let s = CallSetup::new().await;
        s.public(public).await;
        if same_unit {
            let root: Uuid =
                sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
                    .bind(s.company().as_uuid())
                    .fetch_one(s.pool())
                    .await
                    .unwrap();
            sqlx::query("UPDATE channels SET department_id=$2 WHERE company_id=$1 AND id=$3")
                .bind(s.company().as_uuid())
                .bind(root)
                .bind(s.desk)
                .execute(s.pool())
                .await
                .unwrap();
            s.ask_rule(None).await;
        } else {
            s.ask_rule(rule_level.map(level)).await;
        }
        run_as_reads(&s, 5).await;

        // Resolve the caller agent's principal & asking unit from the same `CallSetup`.
        let caller_agent = s.tool.agent;
        let caller_principal: Uuid = sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2 AND kind='agent'",
        )
        .bind(s.company().as_uuid())
        .bind(caller_agent)
        .fetch_one(s.pool())
        .await
        .unwrap();

        // 1. At `content = expected_limit`: BOTH `channel.call` and relay release succeed at `expected_limit`.
        let ok_claim = s
            .claim(&format!(
                "same-pair-ok-{public}-{same_unit}-{expected_limit}"
            ))
            .await;
        caller_reads(&s, ok_claim.fence.scope.run, 5, expected_limit).await;

        let asking_unit: Option<Uuid> = sqlx::query_scalar("SELECT run_asking_unit($1, $2, $3)")
            .bind(s.company().as_uuid())
            .bind(ok_claim.fence.scope.run.as_uuid())
            .bind(caller_agent)
            .fetch_one(s.pool())
            .await
            .unwrap();
        let relay_allowance: Option<i16> =
            sqlx::query_scalar("SELECT relay_target_allowance($1, $2, NULL, $3, $4)")
                .bind(s.company().as_uuid())
                .bind(s.desk)
                .bind(caller_principal)
                .bind(asking_unit)
                .fetch_one(s.pool())
                .await
                .unwrap();
        assert_eq!(
            relay_allowance, expected_sql_allowance,
            "SQL relay_target_allowance mismatch for public={public}, same_unit={same_unit}, rule={rule_level:?}"
        );
        let call_child = started(s.start(&ok_claim, &s.arguments("At limit")).await.unwrap());
        assert_eq!(ceiling_of(&s, call_child).await, expected_limit);

        let make_send_action = |run: RunId, execution: ExecutionId| {
            let company = s.company();
            let name = crate::domain::workflow::TypeName::parse("message.send").unwrap();
            let req = ActionRequest {
                scope: ActionScope {
                    company,
                    run,
                    execution,
                },
                operation_key: name.clone(),
                target: ActionTarget::Local {
                    resource: company.as_uuid(),
                    resource_kind: crate::domain::workflow::TypeName::parse("messaging").unwrap(),
                },
                contract: builtin_message_snapshot(company, MessageKind::Send).unwrap(),
                arguments: json!({
                    "destinations": [{"kind": "channel", "id": s.desk}],
                    "content": {"subject": "Parity", "body": "Same pair"}
                }),
                idempotency: None,
                context: ActionPolicyContext {
                    calendar: None,
                    sheets: None,
                    gmail: None,
                    integration: None,
                    sandbox_integration: false,
                    actor: s.owner().user_id().into(),
                    capability_ceiling: vec![name],
                    approval_required: false,
                    origin: crate::application::agent::ToolCallOrigin::Agent(
                        crate::application::agent::AgentToolOrigin {
                            manifest: crate::entities::agent_capability::DependencyManifestId::new(
                                Uuid::new_v4(),
                            ),
                            agent: crate::entities::agent_capability::AgentId::new(caller_agent),
                            revision: crate::entities::agent_capability::AgentRevisionId::new(
                                Uuid::new_v4(),
                            ),
                            binding: crate::entities::agent_capability::AgentBindingId::new(
                                Uuid::new_v4(),
                            ),
                        },
                    ),
                },
            };
            FrozenAction::restore(serde_json::to_value(req).unwrap()).unwrap()
        };

        let ok_action = make_send_action(ok_claim.fence.scope.run, ok_claim.fence.scope.execution);
        {
            let mut tx = s.pool().begin().await.unwrap();
            let ok_release = knowledge_release::evaluate_on(
                &mut tx,
                s.p().app_domain(),
                &ok_action,
                knowledge_release::MessageRecipients::Current,
            )
            .await
            .expect("relay release must agree with channel.call at expected_limit");
            assert_eq!(ok_release.destination.as_i16(), expected_limit);
            tx.rollback().await.unwrap();
        }

        // 2. When `expected_limit < 5`: at `content = expected_limit + 1`, BOTH `channel.call` and
        //    relay release refuse with `request.above_level` naming `(expected_limit + 1, expected_limit)`.
        if expected_limit < 5 {
            let over = expected_limit + 1;
            let err_claim = s
                .claim(&format!("same-pair-over-{public}-{same_unit}-{over}"))
                .await;
            caller_reads(&s, err_claim.fence.scope.run, 5, over).await;

            let CallStart::Answered(call_err) = s
                .start(&err_claim, &s.arguments("Above limit"))
                .await
                .unwrap()
            else {
                panic!("channel.call must refuse content {over} > {expected_limit}");
            };
            assert_eq!(call_err["error"]["code"], REQUEST_ABOVE_LEVEL);

            let err_action =
                make_send_action(err_claim.fence.scope.run, err_claim.fence.scope.execution);
            let mut tx = s.pool().begin().await.unwrap();
            let relay_err = knowledge_release::evaluate_on(
                &mut tx,
                s.p().app_domain(),
                &err_action,
                knowledge_release::MessageRecipients::Current,
            )
            .await
            .expect_err("relay release must refuse content above expected_limit");
            assert_eq!(relay_err.knowledge_code(), Some(REQUEST_ABOVE_LEVEL));
            assert!(
                matches!(
                    relay_err,
                    AppError::RequestAboveLevel { content, limit }
                        if content.as_i16() == over && limit.as_i16() == expected_limit
                ),
                "expected RequestAboveLevel({over}, {expected_limit}), got {relay_err:?}"
            );
            // Also verify the SQL target allowance port directly matches the same pair!
            let port_allowance = crate::application::transport::ports::InboundMessageCommitter::relay_target_allowance(
                s.p(),
                s.company().as_uuid(),
                PrincipalId::new(caller_principal),
                asking_unit,
                AddressTarget::Desk(s.desk),
            )
            .await
            .unwrap()
            .map(AccessLevel::as_i16);
            assert_eq!(port_allowance, expected_sql_allowance);
            tx.rollback().await.unwrap();
        }
    }
}
