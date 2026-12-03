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
