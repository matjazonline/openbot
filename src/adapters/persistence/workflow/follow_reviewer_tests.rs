use super::*;
use crate::application::workflow::reviewer_assignment::ReviewerAssignment;
use std::collections::BTreeSet;

#[path = "follow_bound_tests.rs"]
mod bounds;
#[path = "follow_escalation_tests.rs"]
mod escalations;

struct FollowFixture {
    people: PeopleFixture,
    scope: ActivationRequest,
    decision: DecisionId,
}
impl FollowFixture {
    async fn new(count: usize) -> Self {
        let people = Box::pin(PeopleFixture::with_tracking(
            count,
            json!(["reviewer"]),
            ReviewerTracking::FollowRole,
        ))
        .await;
        let run = people.role.admitted("follow").await;
        Self::park(people, run).await
    }
    async fn park(people: PeopleFixture, run: RunId) -> Self {
        let scope = people.scope(run).await;
        assert!(
            people
                .role
                .p()
                .park_decision(scope, &notices(people.role.p()))
                .await
                .unwrap()
                .is_some()
        );
        let decision = DecisionId(
            sqlx::query_scalar(
                "SELECT id FROM workflow_decisions WHERE company_id=$1 AND run_id=$2",
            )
            .bind(scope.company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(people.role.p().pool())
            .await
            .unwrap(),
        );
        Self {
            people,
            scope,
            decision,
        }
    }
    async fn assignment(&self) -> ReviewerAssignment {
        let value:Value=sqlx::query_scalar("SELECT assignment.content FROM workflow_follow_decisions AS current \
            JOIN workflow_reviewer_assignments AS assignment USING(company_id,decision_id,assignment_revision) \
            WHERE current.company_id=$1 AND current.decision_id=$2")
            .bind(self.scope.company.as_uuid()).bind(self.decision.0).fetch_one(self.people.role.p().pool()).await.unwrap();
        ReviewerAssignment::decode(&serde_json::to_vec(&value).unwrap()).unwrap()
    }
    async fn proposal(&self) -> Value {
        sqlx::query_scalar("SELECT jsonb_build_object('digest',decision.proposal_digest,'revision',decision.revision, \
            'inputs',execution.frozen_inputs,'binding_revision',run.binding_revision,'bundle_digest',run.bundle_digest, \
            'wait',decision.wait_id,'deadline',wait.deadline) FROM workflow_decisions AS decision \
            JOIN workflow_executions AS execution ON execution.company_id=decision.company_id AND execution.id=decision.execution_id \
            JOIN workflow_runs AS run ON run.company_id=decision.company_id AND run.id=decision.run_id \
            JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id \
            WHERE decision.company_id=$1 AND decision.id=$2")
            .bind(self.scope.company.as_uuid()).bind(self.decision.0).fetch_one(self.people.role.p().pool()).await.unwrap()
    }
    async fn clear(&self, index: usize) {
        crate::adapters::persistence::test_support::department_use_cases(self.people.role.p())
            .clear_role(
                self.people.role.admission.binding.target.actor.user_id(),
                self.scope.company.as_uuid(),
                self.people.role.department,
                crate::application::ports::department::DepartmentRoleRemoval {
                    role: DepartmentRole::Reviewer,
                    principal: self.people.principals[index],
                    successor: None,
                },
            )
            .await
            .unwrap();
    }
    async fn assign(&self, index: usize) {
        crate::adapters::persistence::test_support::department_use_cases(self.people.role.p())
            .assign_role(
                self.people.role.admission.binding.target.actor.user_id(),
                self.scope.company.as_uuid(),
                self.people.role.department,
                crate::application::ports::department::DepartmentRoleAssignment {
                    role: DepartmentRole::Reviewer,
                    principal: self.people.principals[index],
                    decider: false,
                },
            )
            .await
            .unwrap();
    }
    async fn vote(&self, index: usize) -> SubmitDecision {
        let actor = WorkflowActor::authenticated(self.people.users[index]).unwrap();
        let view = self
            .people
            .role
            .p()
            .read_decision(self.scope.company, actor, self.decision)
            .await
            .unwrap();
        SubmitDecision {
            company: self.scope.company,
            actor,
            decision: self.decision,
            command_key: DecisionCommandKey::parse(format!("vote-{index}")).unwrap(),
            expected_revision: view.revision,
            expected_artifact: view.artifact_digest,
            choice: view.choices[0].clone(),
            feedback: String::new(),
            data: json!(null),
            teach: None,
        }
    }
}

#[tokio::test]
async fn workflow_reviewer_follow_real_role_writer_replaces_only_current_rows_and_preserves_proposal()
 {
    let f = Box::pin(FollowFixture::new(2)).await;
    let before = f.assignment().await;
    let proposal = f.proposal().await;
    assert_eq!(before.assignment_revision.get(), 1);
    assert!(
        before
            .roles
            .iter()
            .all(|reference| u64::from(reference.resolution_revision) == 0)
    );
    let retained = before
        .reviewers
        .iter()
        .find(|reviewer| reviewer.principal_id == f.people.principals[1])
        .unwrap();
    f.clear(0).await;
    let after = f.assignment().await;
    assert_eq!(after.assignment_revision.get(), 2);
    assert_eq!(after.reviewers, std::slice::from_ref(retained));
    assert_eq!(f.proposal().await, proposal);
    let view = f
        .people
        .role
        .p()
        .read_decision(
            f.scope.company,
            WorkflowActor::authenticated(f.people.users[0]).unwrap(),
            f.decision,
        )
        .await
        .unwrap();
    assert!(!view.can_submit);
    assert_eq!(view.reviewers, vec![f.people.principals[1].as_uuid()]);
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_reviewer_assignments WHERE company_id=$1 AND decision_id=$2",
    )
    .bind(f.scope.company.as_uuid())
    .bind(f.decision.0)
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(rows, 2);
    let notices: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_reviewer_notices WHERE company_id=$1 AND decision_id=$2",
    )
    .bind(f.scope.company.as_uuid())
    .bind(f.decision.0)
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(notices, 2, "unchanged reviewer is not notified twice");
    let members: BTreeSet<_> = after
        .reviewers
        .iter()
        .map(|reviewer| reviewer.principal_id)
        .collect();
    assert_eq!(members, BTreeSet::from([f.people.principals[1]]));
    let removed = f.vote(0).await;
    assert!(
        f.people.role.p().submit_decision(removed).await.is_err(),
        "removed current reviewer cannot vote"
    );
    assert_eq!(
        f.proposal().await,
        proposal,
        "the rejected vote changed nothing"
    );
    f.people
        .role
        .p()
        .submit_decision(f.vote(1).await)
        .await
        .unwrap();
    f.clear(1).await;
    assert_eq!(
        f.assignment().await,
        after,
        "settled decisions never follow later role writes"
    );
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_pending_follow_decisions WHERE company_id=$1",
    )
    .bind(f.scope.company.as_uuid())
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(pending, 0);
}

#[tokio::test]
async fn workflow_reviewer_follow_empty_role_stays_parked_and_repair_has_a_fresh_notice() {
    let f = Box::pin(FollowFixture::new(1)).await;
    let before = f.assignment().await;
    let proposal = f.proposal().await;
    f.clear(0).await;
    let empty = f.assignment().await;
    assert!(empty.reviewers.is_empty());
    assert_eq!(empty.refusal,Some(crate::application::workflow::reviewer_assignment::ReviewerAssignmentRefusal::RoleUnavailable));
    assert_eq!(f.proposal().await, proposal);
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(f.scope.company.as_uuid())
            .bind(f.scope.run.as_uuid())
            .fetch_one(f.people.role.p().pool())
            .await
            .unwrap();
    assert_eq!(state, "waiting");
    f.assign(0).await;
    let repaired = f.assignment().await;
    assert_eq!(repaired.assignment_revision.get(), 3);
    assert_eq!(repaired.reviewers.len(), 1);
    assert_ne!(
        repaired.reviewers[0].notice_event_id,
        before.reviewers[0].notice_event_id
    );
    assert_eq!(
        repaired.reviewers[0]
            .notice_assignment_revision
            .unwrap()
            .get(),
        3
    );
    assert_eq!(f.proposal().await, proposal);
    let facts:Vec<Value>=sqlx::query_scalar("SELECT content FROM workflow_people_role_resolutions WHERE company_id=$1 AND root_run_id=$2 ORDER BY resolution_revision")
        .bind(f.scope.company.as_uuid()).bind(f.scope.run.as_uuid()).fetch_all(f.people.role.p().pool()).await.unwrap();
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[0]["principals"], json!([]));
    assert_eq!(facts[0]["refusal"], "no_holder");
    assert_eq!(facts[1]["principals"], json!([f.people.principals[0]]));
}

impl FollowFixture {
    fn notification_worker(
        &self,
    ) -> crate::application::services::notification_worker::NotificationWorker {
        crate::adapters::persistence::test_support::notification_worker(
            self.people.role.p(),
            Default::default(),
        )
    }

    async fn set_email_preference(&self, index: usize, enabled: bool) {
        sqlx::query("INSERT INTO user_notification_preferences(user_id,decision_email_enabled) VALUES($1,$2) \
            ON CONFLICT(user_id) DO UPDATE SET decision_email_enabled=EXCLUDED.decision_email_enabled")
            .bind(self.people.users[index]).bind(enabled).execute(self.people.role.p().pool()).await.unwrap();
    }
    async fn receipt_outcomes(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT outcome FROM workflow_reviewer_notice_receipts WHERE company_id=$1 ORDER BY outcome")
            .bind(self.scope.company.as_uuid()).fetch_all(self.people.role.p().pool()).await.unwrap()
    }
}

#[tokio::test]
async fn workflow_reviewer_follow_real_notification_worker_proves_opt_out_open_and_withdrawal() {
    use crate::application::notification::NotificationPersistence;
    use crate::entities::notification::NotificationId;
    let f = Box::pin(FollowFixture::new(2)).await;
    f.set_email_preference(1, false).await;
    let worker = f.notification_worker();
    assert_eq!(worker.drain_once().await.unwrap(), 2);
    let errors: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT last_error_detail FROM notification_events WHERE company_id=$1 ORDER BY id",
    )
    .bind(f.scope.company.as_uuid())
    .fetch_all(f.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(
        f.receipt_outcomes().await,
        vec!["delivered", "opted_out"],
        "{errors:?}"
    );
    let in_app: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notifications WHERE company_id=$1 AND state='active'",
    )
    .bind(f.scope.company.as_uuid())
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(in_app, 2, "email opt-out keeps the in-app notice");
    let principal = f.people.principals[0];
    let user = f.people.users[0];
    let notification: Uuid = sqlx::query_scalar(
        "SELECT id FROM notifications WHERE company_id=$1 AND recipient_principal_id=$2",
    )
    .bind(f.scope.company.as_uuid())
    .bind(principal.as_uuid())
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap();
    let href = f
        .people
        .role
        .p()
        .open_notification(
            f.scope.company.as_uuid(),
            user,
            principal,
            &[f.people.role.channel],
            NotificationId::new(notification),
        )
        .await
        .unwrap();
    assert_eq!(href, format!("/ui/workflow-decisions/{}", f.decision.0));
    let read: bool = sqlx::query_scalar(
        "SELECT read_at IS NOT NULL FROM notifications WHERE company_id=$1 AND id=$2",
    )
    .bind(f.scope.company.as_uuid())
    .bind(notification)
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap();
    assert!(read);
    f.clear(0).await;
    let state: String =
        sqlx::query_scalar("SELECT state FROM notifications WHERE company_id=$1 AND id=$2")
            .bind(f.scope.company.as_uuid())
            .bind(notification)
            .fetch_one(f.people.role.p().pool())
            .await
            .unwrap();
    assert_eq!(state, "withdrawn");
    let cancelled:bool=sqlx::query_scalar("SELECT bool_and(cancellation_reason='recipient_revoked' AND cancellation_requested_at IS NOT NULL AND status='dead_letter') FROM message_deliveries WHERE company_id=$1 AND purpose='notification'")
        .bind(f.scope.company.as_uuid()).fetch_one(f.people.role.p().pool()).await.unwrap();
    let delivery_states:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'status',status,'reason',cancellation_reason,'requested',cancellation_requested_at IS NOT NULL) FROM message_deliveries WHERE company_id=$1 AND purpose='notification'")
        .bind(f.scope.company.as_uuid()).fetch_all(f.people.role.p().pool()).await.unwrap();
    assert!(
        cancelled,
        "a removed reviewer must not receive queued email: {delivery_states:?}"
    );
    assert!(
        f.people
            .role
            .p()
            .open_notification(
                f.scope.company.as_uuid(),
                user,
                principal,
                &[f.people.role.channel],
                NotificationId::new(notification)
            )
            .await
            .is_err()
    );
    assert_eq!(
        worker.drain_once().await.unwrap(),
        0,
        "no assignment notice is resent"
    );
    f.people
        .role
        .p()
        .submit_decision(f.vote(1).await)
        .await
        .unwrap();
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM notifications WHERE company_id=$1 AND state='active'",
    )
    .bind(f.scope.company.as_uuid())
    .fetch_one(f.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(active, 0, "settlement closes followed notices");
    assert_eq!(
        f.receipt_outcomes().await,
        vec!["delivered", "opted_out"],
        "immutable notice proofs survive withdrawal"
    );
}

#[path = "follow_retirement_tests.rs"]
mod retirement;

/// Plan 11 04F (`11A-P04-B1-F1`): `public.notification_source_thread_id` resolves the exact thread
/// for `decision_reviewer`, `decision_information`, `direct_message`, `room_mention`, and
/// multi-inbox `delivery` rows; a non-owner participant on an agent direct thread retains and lists
/// their active `decision_reviewer` notification through `list_notifications` and membership
/// recheck without spurious withdrawal.
#[tokio::test]
async fn agent_thread_view_notification_source_thread_id_and_decision_notifications() {
    use crate::adapters::persistence::test_support::{
        company_person, department_use_cases, notification_worker,
    };
    use crate::application::notification::NotificationPersistence;
    use crate::application::ports::department::{DepartmentRoleAssignment, DepartmentRoleRemoval};
    use crate::application::workflow::RelatedThreadId;
    use crate::entities::address::AddressTarget;
    use crate::entities::company_member::CompanyAccessRole;

    let people = Box::pin(PeopleFixture::with_tracking(
        1,
        json!(["sponsor"]),
        ReviewerTracking::FollowRole,
    ))
    .await;
    let p = people.role.p();
    let company = people.role.company().as_uuid();
    let owner = people.role.admission.binding.target.actor.user_id();
    let dept = people.role.department;
    let agent_principal = people.role.principal;
    let departments = department_use_cases(p);

    // Assign two plain non-owner `Member`s as `Sponsor` (one `decider: true` producing a real
    // `decision_reviewer` notice, one `decider: false` producing a real `decision_information`
    // notice), and keep a separate non-participant `Admin` to verify non-participants remain
    // blocked on agent direct threads.
    let (member, member_principal) = company_person(p, company, CompanyAccessRole::Member).await;
    let (informed_member, informed_principal) =
        company_person(p, company, CompanyAccessRole::Member).await;
    for uid in [member, informed_member] {
        sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
            .bind(uid)
            .execute(p.pool())
            .await
            .unwrap();
    }
    let (_non_participant_admin, non_participant_admin_principal) =
        company_person(p, company, CompanyAccessRole::Admin).await;
    for (principal, decider) in [(member_principal, true), (informed_principal, false)] {
        departments
            .add_member(owner, company, dept, principal)
            .await
            .unwrap();
        departments
            .assign_role(
                owner,
                company,
                dept,
                DepartmentRoleAssignment {
                    role: DepartmentRole::Sponsor,
                    principal,
                    decider,
                },
            )
            .await
            .unwrap();
    }
    departments
        .clear_role(
            owner,
            company,
            dept,
            DepartmentRoleRemoval {
                role: DepartmentRole::Reviewer,
                principal: people.principals[0],
                successor: None,
            },
        )
        .await
        .unwrap();

    // Create and activate a second binding on the agent's direct inbox, then admit a run on an
    // agent direct thread where `member_principal` is a participant.
    let agent_binding = WorkflowBindingId::new(Uuid::new_v4());
    let mut configuration = people.role.admission.binding.request(None);
    configuration.target.binding = agent_binding;
    configuration.association = RelatedAssociation::Principal(agent_principal);
    let configured = people
        .role
        .admission
        .binding
        .service()
        .configure(configuration)
        .await
        .unwrap();
    people
        .role
        .admission
        .binding
        .service()
        .activate(SetBindingActivity {
            target: BindingTarget {
                binding: agent_binding,
                ..people.role.admission.binding.target
            },
            expected: configured.revision,
        })
        .await
        .unwrap();

    let agent_thread = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads (id, company_id, principal_id, subject) \
         VALUES ($1, $2, $3, 'Agent direct follow decision')",
    )
    .bind(agent_thread)
    .bind(company)
    .bind(agent_principal.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    for participant in [member_principal, informed_principal] {
        sqlx::query(
            "INSERT INTO thread_principals \
             (company_id, target_principal_id, thread_id, principal_id, role) \
             VALUES ($1, $2, $3, $4, 'participant')",
        )
        .bind(company)
        .bind(agent_principal.as_uuid())
        .bind(agent_thread)
        .bind(participant.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    }

    let mut request = people
        .role
        .admission
        .request("agent-follow", people.role.admission.manual());
    request.binding_id = agent_binding;
    request.association = RelatedAssociation::Thread {
        target: AddressTarget::Principal(agent_principal),
        thread_id: RelatedThreadId::new(agent_thread),
    };
    let prepared = people.role.admission.prepare(request).await;
    let AdmissionResult::Created(run) = p.admit(&prepared).await.unwrap() else {
        panic!("expected agent-thread run admission");
    };
    let f = FollowFixture::park(people, run).await;

    let drained = notification_worker(f.people.role.p(), Default::default())
        .drain_once()
        .await
        .unwrap();
    assert!(drained >= 1, "expected decision_reviewer event to drain");

    let p = f.people.role.p();
    let notice_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_reviewer_notices \
         WHERE company_id = $1 AND decision_id = $2 AND principal_id = $3",
    )
    .bind(company)
    .bind(f.decision.0)
    .bind(member_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();

    // 1. `decision_reviewer` resolves via `workflow_reviewer_notices.id` -> `run.thread_id`.
    let resolved_reviewer: Option<Uuid> = sqlx::query_scalar(
        "SELECT public.notification_source_thread_id($1, 'decision_reviewer', $2)",
    )
    .bind(company)
    .bind(notice_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(resolved_reviewer, Some(agent_thread));

    // `notification_target_can_view(tenant, desk, target, thread, viewer)`:
    // non-participant admin is refused, while non-owner participants on `agent_thread` are admitted.
    let admin_can_view: bool =
        sqlx::query_scalar("SELECT public.notification_target_can_view($1, NULL, $2, $3, $4)")
            .bind(company)
            .bind(agent_principal.as_uuid())
            .bind(agent_thread)
            .bind(non_participant_admin_principal.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert!(
        !admin_can_view,
        "non-participant admin must not view agent direct-thread notification"
    );
    for participant in [member_principal, informed_principal] {
        let participant_can_view: bool =
            sqlx::query_scalar("SELECT public.notification_target_can_view($1, NULL, $2, $3, $4)")
                .bind(company)
                .bind(agent_principal.as_uuid())
                .bind(agent_thread)
                .bind(participant.as_uuid())
                .fetch_one(p.pool())
                .await
                .unwrap();
        assert!(
            participant_can_view,
            "non-owner participant must be able to view agent direct-thread notification"
        );
    }

    // 2. `decision_information` resolves via `workflow_decision_information_notices.id`.
    let info_notice_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decision_information_notices \
         WHERE company_id = $1 AND decision_id = $2 AND principal_id = $3 AND active",
    )
    .bind(company)
    .bind(f.decision.0)
    .bind(informed_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let resolved_info: Option<Uuid> = sqlx::query_scalar(
        "SELECT public.notification_source_thread_id($1, 'decision_information', $2)",
    )
    .bind(company)
    .bind(info_notice_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(resolved_info, Some(agent_thread));

    // Both non-owner participants list their active decision notifications before recheck.
    let before = p
        .list_notifications(company, member, member_principal, &[])
        .await
        .unwrap();
    assert!(
        before
            .items
            .iter()
            .any(|n| n.source_id == notice_id && n.state.as_str() == "active"),
        "participant must list active decision_reviewer notification: {:?}",
        before.items
    );
    let informed_before = p
        .list_notifications(company, informed_member, informed_principal, &[])
        .await
        .unwrap();
    assert!(
        informed_before
            .items
            .iter()
            .any(|n| n.source_id == info_notice_id && n.state.as_str() == "active"),
        "participant must list active decision_information notification: {:?}",
        informed_before.items
    );

    // Fire `notification_membership_recheck` (`AFTER UPDATE OF access_level ON department_members`)
    // on both root membership rows and confirm neither participant's notification is withdrawn.
    let rechecked = sqlx::query(
        "UPDATE department_members SET access_level = access_level \
         WHERE company_id = $1 AND root_user_id = ANY($2)",
    )
    .bind(company)
    .bind(vec![member, informed_member])
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(
        rechecked.rows_affected(),
        2,
        "recheck trigger must fire on both participants' root membership rows"
    );
    let after = p
        .list_notifications(company, member, member_principal, &[])
        .await
        .unwrap();
    assert!(
        after
            .items
            .iter()
            .any(|n| n.source_id == notice_id && n.state.as_str() == "active"),
        "notification_recheck_membership must not withdraw participant's decision_reviewer notification: {:?}",
        after.items
    );
    let informed_after = p
        .list_notifications(company, informed_member, informed_principal, &[])
        .await
        .unwrap();
    assert!(
        informed_after
            .items
            .iter()
            .any(|n| n.source_id == info_notice_id && n.state.as_str() == "active"),
        "notification_recheck_membership must not withdraw participant's decision_information notification: {:?}",
        informed_after.items
    );

    // Prove the trigger actually enforces `direct_thread_can_view`: once `informed_principal` is
    // no longer a thread participant, firing `notification_membership_recheck` withdraws their
    // notification while keeping `member`'s active.
    sqlx::query(
        "DELETE FROM thread_principals \
         WHERE company_id = $1 AND target_principal_id = $2 \
           AND thread_id = $3 AND principal_id = $4",
    )
    .bind(company)
    .bind(agent_principal.as_uuid())
    .bind(agent_thread)
    .bind(informed_principal.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    let rechecked_removed = sqlx::query(
        "UPDATE department_members SET access_level = access_level \
         WHERE company_id = $1 AND root_user_id = $2",
    )
    .bind(company)
    .bind(informed_member)
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(rechecked_removed.rows_affected(), 1);
    let informed_state: String = sqlx::query_scalar(
        "SELECT state FROM notifications \
         WHERE company_id = $1 AND source_kind = 'decision_information' AND source_id = $2",
    )
    .bind(company)
    .bind(info_notice_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        informed_state, "withdrawn",
        "notification_recheck_membership must withdraw notification once thread participation is lost"
    );

    // 3. `direct_message`, `room_mention`, and multi-inbox `delivery` resolution.
    let desk_id = f.people.role.channel;
    let desk_thread = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads (id, company_id, channel_id, subject) VALUES ($1, $2, $3, 'Desk')",
    )
    .bind(desk_thread)
    .bind(company)
    .bind(desk_id)
    .execute(p.pool())
    .await
    .unwrap();

    let message_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO messages \
         (id, company_id, author_principal_id, subject, clean_text_body, direction, role, \
          correlation_id, content_hash, audience, content_exact) \
         VALUES ($1, $2, $3, 'Multi', 'Body', 'outbound', 'agent', $4, $5, 'external_conversation', true)",
    )
    .bind(message_id)
    .bind(company)
    .bind(agent_principal.as_uuid())
    .bind(Uuid::new_v4())
    .bind(vec![1u8; 32])
    .execute(p.pool())
    .await
    .unwrap();

    // Link the SAME `message_id` to `desk_thread` FIRST (earlier timestamp) and `agent_thread` SECOND.
    let desk_assoc_id = Uuid::new_v4();
    let direct_assoc_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind, created_at) \
         VALUES ($1, $2, $3, $4, $5, 'conversation', clock_timestamp() - interval '10 seconds')",
    )
    .bind(desk_assoc_id)
    .bind(company)
    .bind(desk_id)
    .bind(desk_thread)
    .bind(message_id)
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, principal_id, thread_id, message_id, entry_kind, created_at) \
         VALUES ($1, $2, $3, $4, $5, 'conversation', clock_timestamp())",
    )
    .bind(direct_assoc_id)
    .bind(company)
    .bind(agent_principal.as_uuid())
    .bind(agent_thread)
    .bind(message_id)
    .execute(p.pool())
    .await
    .unwrap();

    // `direct_message` resolves `thread_messages.id` -> `agent_thread`.
    let resolved_direct: Option<Uuid> =
        sqlx::query_scalar("SELECT public.notification_source_thread_id($1, 'direct_message', $2)")
            .bind(company)
            .bind(direct_assoc_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(resolved_direct, Some(agent_thread));

    // Multi-inbox `delivery` targeting `principal_id = agent_principal` must resolve `agent_thread`,
    // NOT the earlier `desk_thread`.
    let agent_email_binding = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO channel_bindings \
         (id, company_id, principal_id, transport, namespace, external_endpoint_key, display_label, \
          access_policy, delivery_policy, status, created_by, access_snapshot) \
         VALUES ($1, $2, $3, 'email', 'test', $4, 'Agent email', 'target_acl', 'reply_only', 'active', \
          '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}', \
          '{\"version\":1,\"kind\":\"deployment_endpoint\"}')",
    )
    .bind(agent_email_binding)
    .bind(company)
    .bind(agent_principal.as_uuid())
    .bind(format!("agent-{}@example.test", agent_email_binding))
    .execute(p.pool())
    .await
    .unwrap();
    let delivery_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO message_deliveries \
         (id, company_id, principal_id, message_id, message_audience, source_binding_id, \
          destination_binding_id, correlation_id, transport, purpose, idempotency_key, status, max_attempts) \
         VALUES ($1, $2, $3, $4, 'external_conversation', $5, $5, $6, 'email', 'workflow_reply', \
          'multi-inbox-test', 'pending', 3)",
    )
    .bind(delivery_id)
    .bind(company)
    .bind(agent_principal.as_uuid())
    .bind(message_id)
    .bind(agent_email_binding)
    .bind(Uuid::new_v4())
    .execute(p.pool())
    .await
    .unwrap();
    let resolved_delivery: Option<Uuid> =
        sqlx::query_scalar("SELECT public.notification_source_thread_id($1, 'delivery', $2)")
            .bind(company)
            .bind(delivery_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(
        resolved_delivery,
        Some(agent_thread),
        "multi-inbox delivery must match its own inbox thread"
    );

    // `room_mention` resolves `room_message_addressees.id` -> `room_thread`.
    let root_unit = p.test_root_unit(company).await;
    let room_id = Uuid::new_v4();
    let room_thread = Uuid::new_v4();
    let addressee_id = Uuid::new_v4();
    let member_membership_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM department_members \
         WHERE company_id = $1 AND department_id = $2 AND principal_id = $3",
    )
    .bind(company)
    .bind(root_unit)
    .bind(member_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let mut room_tx = p.pool().begin().await.unwrap();
    sqlx::query("SET CONSTRAINTS ALL DEFERRED")
        .execute(&mut *room_tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channels (id, company_id, name, kind, access_mode, add_3rd_party, department_id, created_by) \
         VALUES ($1, $2, 'Notice Room', 'room', 'members', false, $3, \
         '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}')",
    )
    .bind(room_id)
    .bind(company)
    .bind(root_unit)
    .execute(&mut *room_tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO room_members (company_id, channel_id, principal_id, member_kind, root_membership_id, created_by) \
         VALUES ($1, $2, $3, 'person', $4, \
         '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}')",
    )
    .bind(company)
    .bind(room_id)
    .bind(member_principal.as_uuid())
    .bind(member_membership_id)
    .execute(&mut *room_tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO threads (id, company_id, channel_id, subject) VALUES ($1, $2, $3, 'Room thread')",
    )
    .bind(room_thread)
    .bind(company)
    .bind(room_id)
    .execute(&mut *room_tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) \
         VALUES ($1, $2, $3, $4, $5, 'conversation')",
    )
    .bind(Uuid::new_v4())
    .bind(company)
    .bind(room_id)
    .bind(room_thread)
    .bind(message_id)
    .execute(&mut *room_tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO room_message_addressing \
         (company_id, channel_id, thread_id, message_id, origin, mention_source) \
         VALUES ($1, $2, $3, $4, 'human', 'structured')",
    )
    .bind(company)
    .bind(room_id)
    .bind(room_thread)
    .bind(message_id)
    .execute(&mut *room_tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO room_message_addressees \
         (id, company_id, channel_id, thread_id, message_id, principal_id, position, reason) \
         VALUES ($1, $2, $3, $4, $5, $6, 0, 'mention')",
    )
    .bind(addressee_id)
    .bind(company)
    .bind(room_id)
    .bind(room_thread)
    .bind(message_id)
    .bind(member_principal.as_uuid())
    .execute(&mut *room_tx)
    .await
    .unwrap();
    room_tx.commit().await.unwrap();
    let resolved_mention: Option<Uuid> =
        sqlx::query_scalar("SELECT public.notification_source_thread_id($1, 'room_mention', $2)")
            .bind(company)
            .bind(addressee_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(resolved_mention, Some(room_thread));
}
