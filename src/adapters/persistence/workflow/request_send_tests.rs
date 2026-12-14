//! `request_relay_` for `message.send` (plan 11 p03, gate 11A-P03-D1 R3-F1): a send to another
//! unit's members-only desk needs a request rule from the run's unit, whether a step (a system
//! author) or an agent's model tool sends it; a room takes only its roster; the rule is checked
//! again at publication. The run's own unit asks its own desks at the top level, which every
//! existing `send(&[To::Channel])` test exercises.
use super::agent_tests::{agent_runtime, published_message_agent};
use super::channel_call_support::{rederive_desk, request_rule};
use super::*;
use crate::application::workflow::{actions::ActionService, message::*};
use crate::entities::access_level::AccessLevel;
use crate::services::test_support::{LlmTurn, register_scripted_agent_base_url, scripted_llm};

/// Move `desk` into a new unit under the root, enabled and members-only; `ruled` lets the root
/// (the run channel's unit, so the run's asking unit) ask it at level 0.
async fn other_units_desk(fixture: &Fixture, desk: Uuid, ruled: bool) -> Uuid {
    let p = &fixture.persistence;
    let company = fixture.target.company;
    let unit = p.test_unit(company.as_uuid(), "elsewhere").await;
    sqlx::query(
        "UPDATE channels SET enabled=true, access_mode='members', department_id=$2 WHERE id=$1",
    )
    .bind(desk)
    .bind(unit)
    .execute(p.pool())
    .await
    .unwrap();
    rederive_desk(p, company, desk).await;
    if ruled {
        request_rule(p, company, unit, Some(AccessLevel::PUBLIC)).await;
    }
    unit
}

async fn destinations(pool: &sqlx::PgPool, run: RunId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM workflow_message_destinations WHERE run_id=$1")
        .bind(run.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A step's send (a system author) to another unit's members-only desk: refused before any write
/// without a rule from the run's unit, written with one.
#[tokio::test]
async fn request_relay_system_send_to_another_units_members_desk_needs_a_rule() {
    for ruled in [false, true] {
        let setup = Box::pin(send(&[To::Channel])).await;
        other_units_desk(&setup.fixture, setup.other, ruled).await;
        let outcome = setup.runtime().execute(&setup.kind, &setup.claim).await;
        let written = destinations(setup.pool(), setup.scope().run).await;
        if ruled {
            assert!(
                !matches!(outcome, WorkflowHandlerOutcome::Completed(Err(_))),
                "admitted with a rule"
            );
            assert_eq!(written, 1);
        } else {
            let WorkflowHandlerOutcome::Completed(Err(failure)) = outcome else {
                panic!("refused without a rule");
            };
            assert_eq!(failure.failure.code().as_str(), "message.rejected");
            assert_eq!(written, 0, "nothing is written");
        }
    }
}

/// The planned send is checked again at publication: a rule removed between planning and
/// publication refuses it on the real recheck seam (as a frozen approval plan would be).
#[tokio::test]
async fn request_relay_system_send_rechecks_the_rule_at_publication() {
    let setup = Box::pin(send(&[To::Channel])).await;
    let unit = other_units_desk(&setup.fixture, setup.other, true).await;
    let p = &setup.fixture.persistence;
    let request = p
        .message_step_request(&setup.claim, &setup.kind)
        .await
        .unwrap();
    let kind = MessageKind::parse(setup.kind.0.as_str()).unwrap();
    let arguments = MessageArguments::parse(kind, &request.arguments).unwrap();
    let intent = ActionService::new(p.clone())
        .prepare_step(request.clone())
        .await
        .unwrap();
    let routes = p.message_routes(&request, &arguments).await.unwrap();
    let plan = MessagePlanner::new(
        crate::adapters::persistence::workflow::tests::approval_test_support::composer(p),
        std::sync::Arc::new(p.clone()),
        APP_DOMAIN.into(),
    )
    .plan(
        MessagePublicationIdentity {
            company: request.scope.company,
            invocation: intent.approval_subject().invocation,
        },
        &arguments,
        &routes,
    )
    .await
    .unwrap();
    let recheck = async || {
        let mut tx = setup.pool().begin().await.unwrap();
        let result = crate::adapters::persistence::workflow::message::writer::recheck_routes_on(
            &mut tx,
            setup.scope().company,
            setup.scope().run.as_uuid(),
            &plan,
        )
        .await;
        tx.rollback().await.unwrap();
        result
    };
    recheck().await.expect("the rule still stands");
    request_rule(p, setup.scope().company, unit, None).await;
    let refused = recheck().await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("Workflow message destination changed before publication"),
        "{refused}"
    );
}

/// Plan 11 p05 (closing the p03 declared proof gap): end-to-end publication recheck through the
/// approval path. A protected `message.send` to another unit's members-only desk parks for
/// approval while a request rule stands; removing the rule before the reviewer approves makes
/// resumed publication refuse (`recheck_routes_on`) with zero destinations written.
#[tokio::test]
async fn request_relay_system_send_approval_rechecks_removed_rule_at_publication() {
    use super::approval_tests::{approval_runtime, suspended};
    use crate::adapters::persistence::workflow::tests::approval_test_support::command;
    use crate::application::workflow::decisions::WorkflowDecisions;

    let setup = Box::pin(setup_with_owner(
        |MessageSetup {
             other,
             owner_principal,
             ..
         }| {
            (
                "message.send",
                json!({
                    "content": {"literal": {"subject": "Approved cross-unit send", "body": "Recheck rule"}},
                    "destinations": {"literal": [{"kind": "channel", "id": other}]},
                    "approval": {"literal": {
                        "reviewers": [{"kind": "principal", "id": owner_principal}],
                        "deadline": (chrono::Utc::now() + chrono::Duration::minutes(20)).to_rfc3339()
                    }}
                }),
            )
        },
    ))
    .await;
    let unit = other_units_desk(&setup.fixture, setup.other, true).await;
    let p = &setup.fixture.persistence;
    let runtime = approval_runtime(p);

    // 1. First execution parks for approval while the request rule stands; nothing is published.
    let approval_wait = suspended(Box::pin(runtime.execute(&setup.kind, &setup.claim)).await);
    assert_eq!(destinations(setup.pool(), setup.scope().run).await, 0);

    // 2. Remove the request rule while the decision is waiting, then approve the parked decision.
    request_rule(p, setup.scope().company, unit, None).await;
    let vote = command(p, setup.scope(), setup.fixture.target.actor, "approve").await;
    p.submit_decision(vote).await.unwrap();

    // 3. Resume on the approved attempt: `publish_on` runs `recheck_routes_on` and refuses!
    let next = p
        .claim_io(setup.scope(), WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .unwrap();
    let outcome = Box::pin(runtime.execute(&setup.kind, &next)).await;
    assert!(
        p.confirm_suspension(setup.claim.fence, approval_wait)
            .await
            .unwrap()
    );
    let WorkflowHandlerOutcome::Completed(Err(failure)) = outcome else {
        panic!("expected publication recheck failure after rule removal: {outcome:?}");
    };
    assert_eq!(failure.failure.code().as_str(), "message.rejected");
    assert_eq!(
        destinations(setup.pool(), setup.scope().run).await,
        0,
        "refused publication after approval must write no message destinations"
    );
}

#[derive(Clone, Copy, Debug)]
enum AgentTo {
    /// Another unit's members-only desk, with or without a rule.
    Desk { ruled: bool },
    /// A room of the run's own unit (allowance at the top) whose roster lacks the agent.
    Room,
}

/// An agent's model-tool send (an agent author) follows the same rule: another unit's
/// members-only desk only with a rule, a room only on its roster. Admitted, the in-app post is
/// written; refused, the agent step fails before any write.
#[tokio::test]
async fn request_relay_agent_send_needs_a_rule_and_a_room_its_roster() {
    for to in [
        AgentTo::Desk { ruled: false },
        AgentTo::Desk { ruled: true },
        AgentTo::Room,
    ] {
        let fixture = Fixture::new().await;
        let channel = new_channel(&fixture, "runs").await;
        let user = member(&fixture, "member").await;
        let destination = match to {
            AgentTo::Desk { ruled } => {
                let desk = new_channel(&fixture, "finance").await;
                other_units_desk(&fixture, desk, ruled).await;
                desk
            }
            AgentTo::Room => Box::pin(new_room(&fixture, "huddle", &[user])).await,
        };
        let agent = Box::pin(published_message_agent(&fixture)).await;
        let p = fixture.persistence.clone();
        let definitions = DefinitionService::new(
            Preflight,
            p.clone(),
            WorkflowSourceDecoder,
            crate::adapters::persistence::workflow::agent_publication::AgentPublicationDirectory {
                persistence: p.clone(),
                inner: step_builtins::StepBuiltinPublicationDirectory {
                    persistence: p.clone(),
                },
            },
        );
        let mut draft = fixture.save(None);
        draft.content.source = registry::example("agent.run").unwrap().source;
        definitions.save(draft).await.unwrap();
        let publication = fixture.publish();
        definitions.publish(publication.clone()).await.unwrap();
        let target = Box::pin(bound(&fixture, publication.version)).await;
        let claim = Box::pin(claimed(&fixture, target, channel)).await;
        let llm = scripted_llm(vec![
            LlmTurn::tool_call(
                "message__send",
                json!({"content":{"subject":"Status","body":"Your request is in progress."},
                       "destinations":[{"kind":"channel","id":destination.to_string()}]}),
            ),
            LlmTurn::text("\"sent\""),
        ])
        .await;
        register_scripted_agent_base_url(agent, &llm.base_url);
        let kind = crate::application::workflow::polling::WorkflowStepKind("agent.run".into());
        let outcome = Box::pin(agent_runtime(&p).execute(&kind, &claim)).await;
        let written = destinations(p.pool(), claim.fence.scope.run).await;
        match to {
            AgentTo::Desk { ruled: true } => {
                assert!(
                    matches!(outcome, WorkflowHandlerOutcome::Completed(Ok(_))),
                    "admitted: the in-app post is written and the agent answers ({outcome:?})"
                );
                assert_eq!(written, 1);
            }
            refused => {
                let WorkflowHandlerOutcome::Completed(Err(failure)) = outcome else {
                    panic!("{refused:?} is refused ({outcome:?})");
                };
                assert_eq!(failure.failure.code().as_str(), "agent.rejected");
                assert_eq!(written, 0, "{refused:?}: nothing is written");
            }
        }
    }
}
