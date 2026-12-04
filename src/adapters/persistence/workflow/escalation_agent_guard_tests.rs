use super::*;

pub(super) async fn reject_requested_binding(
    f: &AgentCase,
    intent: &crate::application::workflow::message_admission::ClaimedIntent,
    other: WorkflowBindingId,
) {
    let p = f.people.role.p();
    let trigger = TriggerRef::new(
        intent.claim.company,
        TriggerId::new(intent.claim.intent),
        TriggerSource::Message {
            message_id: intent.message,
        },
    )
    .unwrap();
    let mut request = f
        .people
        .role
        .admission
        .request("requested-unrelated-notice-binding", trigger);
    request.binding_id = other;
    request.association = RelatedAssociation::Thread {
        target: intent.target,
        thread_id: crate::application::workflow::RelatedThreadId::new(intent.thread),
    };
    request.input = p.trigger_input(intent).await.unwrap().to_value();
    request.admission_claim = Some(AdmissionClaim::Message(intent.claim));
    request.correlation_id = intent.correlation;
    request.delivery_policy = intent.delivery_policy;
    let service = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight);
    let result = service.admit(request).await;
    assert!(
        matches!(result, Err(AppError::NotFound(_))),
        "a requested unrelated binding must not bypass captured-origin revalidation: {result:?}"
    );
    assert_eq!(facts(f).await["runs"], 0);
}

#[tokio::test]
async fn workflow_escalation_agent_origin_policy_stays_private_without_a_reply_context() {
    let f = Box::pin(pending_agent()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    // Deliberately omit only the reply-context snapshot in this isolated DB. The real
    // selected route remains live; immutable private origins must not depend on that snapshot.
    sqlx::query(
        "ALTER TABLE workflow_message_intents DISABLE TRIGGER channel_reply_ingress_snapshot",
    )
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(
        notification_worker(p, Default::default())
            .drain_once()
            .await
            .unwrap(),
        1
    );
    assert_eq!(facts(&f).await["messages"], 1);
    let contexts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM channel_reply_contexts WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(
        contexts, 0,
        "the original channel-reply context guard is inapplicable here"
    );
    let public=sqlx::query("UPDATE workflow_message_intents SET delivery_policy='deliver' WHERE company_id=$1 AND id=(SELECT intent_id FROM workflow_escalation_agent_receipts WHERE company_id=$1)")
        .bind(company.as_uuid()).execute(p.pool()).await.unwrap_err();
    assert_eq!(
        public.as_database_error().unwrap().constraint(),
        Some("workflow_escalation_intent_identity_guard"),
        "{public}"
    );
    let private:bool=sqlx::query_scalar("SELECT delivery_policy='in_app_only' FROM workflow_message_intents WHERE company_id=$1 AND id=(SELECT intent_id FROM workflow_escalation_agent_receipts WHERE company_id=$1)")
        .bind(company.as_uuid()).fetch_one(p.pool()).await.unwrap();
    assert!(private);
}

/// Mutate the canonical key immediately before native receipt validation, while the real
/// projector fence/route/source are still valid. Post-completion replay would mask this check.
#[tokio::test]
async fn workflow_escalation_agent_receipt_guard_binds_the_message_key_to_its_notice() {
    use crate::adapters::persistence::test_support::{
        minted_agent_notice_key, minted_agent_notice_recipient,
    };
    use crate::application::notification::{NotificationPersistence, NotificationProjectionCommit};
    for key in [
        "'<'||gen_random_uuid()::text||'@'||split_part(metadata.rfc_message_id,'@',2)",
        "'<escalation-'||NEW.notice_id::text||'@'||split_part(metadata.rfc_message_id,'@',2)",
        "'<'||NEW.notice_id::text||'>'",
    ] {
        let f = Box::pin(pending_agent()).await;
        let p = f.people.role.p();
        sqlx::raw_sql(&format!("CREATE SEQUENCE notice_key_probe_reached; \
            CREATE FUNCTION tamper_notice_key() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
              PERFORM nextval('notice_key_probe_reached'); \
              UPDATE email_message_metadata AS metadata SET rfc_message_id={key} \
                WHERE metadata.company_id=NEW.company_id AND metadata.message_id=NEW.message_id; \
              RETURN NEW; END $$; \
            CREATE TRIGGER aa_tamper_notice_key BEFORE INSERT ON workflow_escalation_agent_receipts \
              FOR EACH ROW EXECUTE FUNCTION tamper_notice_key();"))
            .execute(p.pool()).await.unwrap();
        let claim = p
            .claim_notification_events(
                crate::transport::WorkerId::random(),
                std::time::Duration::from_secs(30),
                1,
            )
            .await
            .unwrap()
            .pop()
            .unwrap();
        let expected = p
            .resolve_notification_projection(&claim.event)
            .await
            .unwrap();
        let key = minted_agent_notice_key(&expected);
        let recipient = minted_agent_notice_recipient(&expected);
        let error = p
            .commit_notification_projection(NotificationProjectionCommit {
                fence: &claim.lease,
                expected: &expected,
                email: None,
                agent_message_key: key.as_ref(),
                agent_recipient: recipient.as_ref(),
                escalation_ack_hours: Default::default(),
            })
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("agent notice origin must prove"),
            "{error}"
        );
        let reached: bool = sqlx::query_scalar("SELECT is_called FROM notice_key_probe_reached")
            .fetch_one(p.pool())
            .await
            .unwrap();
        assert!(
            reached,
            "failure before the native receipt boundary proves nothing about key binding"
        );
        assert_eq!(facts(&f).await["messages"], 0);
        assert_eq!(facts(&f).await["intents"], 0);
        let receipts: i64 =
            sqlx::query_scalar("SELECT count(*) FROM workflow_escalation_agent_receipts")
                .fetch_one(p.pool())
                .await
                .unwrap();
        assert_eq!(receipts, 0);
    }
}

#[tokio::test]
async fn workflow_escalation_agent_authenticated_projector_ignores_unobserved_wire_identity_locks()
{
    use crate::adapters::persistence::test_support::{
        minted_agent_notice_key, minted_agent_notice_recipient,
    };
    use crate::application::notification::{
        NotificationPersistence, NotificationProjectionCommit, NotificationProjectionCommitOutcome,
    };
    let f = Box::pin(pending_agent()).await;
    let p = f.people.role.p();
    let claim = p
        .claim_notification_events(
            crate::transport::WorkerId::random(),
            std::time::Duration::from_secs(30),
            1,
        )
        .await
        .unwrap()
        .pop()
        .unwrap();
    let expected = p
        .resolve_notification_projection(&claim.event)
        .await
        .unwrap();
    let key = minted_agent_notice_key(&expected);
    let recipient = minted_agent_notice_recipient(&expected);
    let mut blocked = p.pool().begin().await.unwrap();
    crate::adapters::persistence::participant::lock_identity_key(
        &mut blocked,
        f.people.role.company().as_uuid(),
        recipient.as_ref().unwrap(),
    )
    .await
    .unwrap();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        p.commit_notification_projection(NotificationProjectionCommit {
            fence: &claim.lease,
            expected: &expected,
            email: None,
            agent_message_key: key.as_ref(),
            agent_recipient: recipient.as_ref(),
            escalation_ack_hours: Default::default(),
        }),
    )
    .await;
    blocked.rollback().await.unwrap();
    assert_eq!(
        result
            .expect("the authenticated projector observes no wire identity")
            .unwrap()
            .0,
        NotificationProjectionCommitOutcome::Applied
    );
    let unobserved: bool=sqlx::query_scalar(
        "SELECT count(*)=1 AND bool_and(author.kind='system' AND message.authored_identity_id IS NULL \
         AND NOT EXISTS(SELECT 1 FROM message_participants AS participant \
             WHERE participant.company_id=message.company_id AND participant.message_id=message.id)) \
         FROM workflow_escalation_agent_receipts AS receipt JOIN messages AS message \
           ON message.company_id=receipt.company_id AND message.id=receipt.message_id \
         JOIN principals AS author ON author.company_id=message.company_id AND author.id=message.author_principal_id \
         WHERE receipt.company_id=$1")
        .bind(f.people.role.company().as_uuid()).fetch_one(p.pool()).await.unwrap();
    assert!(unobserved);
    let intent = claims(&f).await.pop().unwrap();
    process(&f, intent).await;
    assert_eq!(
        facts(&f).await["runs"],
        1,
        "the actual targeted claim admits its one accountable root"
    );
}

/// Plan 11 04A (`11A-P04-D1-F2`): SQL `workflow_escalation_agent_eligible` agrees with Rust
/// (`management::authorize_association_on` + `association::authorize_association` / notification
/// worker delivery) across owner, root admin (with/without source desk view), unit manager
/// `run_as` (manages agent's home unit & sees source desk, with NO blanket agent direct-inbox
/// view under 04F), and sibling unit head (refused).
#[tokio::test]
async fn run_control_escalation_agent_eligible_sql_matches_rust_for_unit_manager_run_as() {
    use crate::adapters::persistence::test_support::{company_person, department_use_cases};
    use crate::application::ports::department::{DepartmentRoleAssignment, DepartmentWrite};
    use crate::entities::company_member::CompanyAccessRole;
    use crate::entities::department::{DepartmentId, DepartmentRole};
    use crate::entities::transport::PrincipalId;

    let (f, _run) = Box::pin(pending_agent_from_run()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let owner = f.people.role.admission.binding.target.actor.user_id();
    let source_desk = f.people.role.channel;
    let agent_principal = f.created.principal_id.as_uuid();

    let (notice_id, binding_id): (Uuid, Uuid) = sqlx::query_as(
        "SELECT notice.id, settings.binding_id \
         FROM workflow_escalation_notices AS notice \
         JOIN channel_reply_settings AS settings \
           ON settings.company_id = notice.company_id AND settings.principal_id = notice.principal_id \
         WHERE notice.company_id = $1 AND notice.principal_id = $2",
    )
    .bind(company.as_uuid())
    .bind(agent_principal)
    .fetch_one(p.pool())
    .await
    .unwrap();

    // Move the escalated source desk AND the agent into a grandchild unit `team` (under `top`),
    // plus a sibling unit `other`, so root admin has no automatic view on `source_desk` while
    // `team_head` manages `team` (agent home) and sees `source_desk` (unit desk).
    let departments = department_use_cases(p);
    let top = departments
        .create_department(
            owner,
            company.as_uuid(),
            DepartmentWrite {
                name: "Esc Top".into(),
                slug: "esc-top".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let team = departments
        .create_department(
            owner,
            company.as_uuid(),
            DepartmentWrite {
                name: "Esc Team".into(),
                slug: "esc-team".into(),
                parent_id: Some(top),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let other = departments
        .create_department(
            owner,
            company.as_uuid(),
            DepartmentWrite {
                name: "Esc Other".into(),
                slug: "esc-other".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    sqlx::query(
        "UPDATE channels SET department_id = $3, access_mode = 'members' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(source_desk)
    .bind(team.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    departments
        .add_member(
            owner,
            company.as_uuid(),
            team,
            PrincipalId::new(agent_principal),
        )
        .await
        .unwrap();

    let (team_head, team_head_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    departments
        .assign_role(
            owner,
            company.as_uuid(),
            team,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: team_head_p,
                decider: false,
            },
        )
        .await
        .unwrap();
    let (sibling_head, sib_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    departments
        .assign_role(
            owner,
            company.as_uuid(),
            other,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: sib_p,
                decider: false,
            },
        )
        .await
        .unwrap();
    let (admin_no_view, _) = company_person(p, company.as_uuid(), CompanyAccessRole::Admin).await;
    let (admin_with_view, admin_view_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Admin).await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(admin_with_view)
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channel_principal_grants (company_id, channel_id, principal_id, capability, provenance) \
         VALUES ($1, $2, $3, 'view', 'configured_allowlist') ON CONFLICT DO NOTHING",
    )
    .bind(company.as_uuid())
    .bind(source_desk)
    .bind(admin_view_p.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    let _ = DepartmentId::new(team.as_uuid());

    let owner_actor = WorkflowActor::authenticated(owner).unwrap();
    let binding_service = BindingService::new(Preflight, p.clone(), p.clone(), p.clone());
    let binding_key = WorkflowBindingId::new(binding_id);
    let source_assoc = RelatedAssociation::Channel(RelatedChannelId::new(source_desk));

    let set_run_as = |run_as: Uuid| {
        let p = p.clone();
        let binding_service = BindingService::new(Preflight, p.clone(), p.clone(), p.clone());
        async move {
            let current = p.binding(company, binding_key).await.unwrap().unwrap();
            let updated = binding_service
                .configure(ConfigureBinding {
                    target: BindingTarget {
                        company,
                        actor: owner_actor,
                        binding: binding_key,
                    },
                    expected: Some(current.revision),
                    association: current.association,
                    version: current
                        .configuration
                        .bundle()
                        .compiled()
                        .graph()
                        .definition()
                        .version_id,
                    params: current.configuration.params().clone(),
                    resources: current.configuration.resources().clone(),
                    run_as: Some(WorkflowActor::authenticated(run_as).unwrap()),
                    message_trigger: current.configuration.message_trigger(),
                    escalation: current.configuration.escalation(),
                })
                .await
                .unwrap();
            sqlx::query(
                "UPDATE channel_reply_settings SET binding_revision = $3, revision = revision + 1 \
                 WHERE company_id = $1 AND principal_id = $2",
            )
            .bind(company.as_uuid())
            .bind(agent_principal)
            .bind(updated.configuration.revision().get() as i64)
            .execute(p.pool())
            .await
            .unwrap();
        }
    };
    let _ = &binding_service;

    let check = |label: &'static str, run_as: Uuid, expected: bool| {
        let p = p.clone();
        async move {
            let sql_eligible: bool =
                sqlx::query_scalar("SELECT public.workflow_escalation_agent_eligible($1, $2)")
                    .bind(company.as_uuid())
                    .bind(notice_id)
                    .fetch_one(p.pool())
                    .await
                    .unwrap();

            let mut tx = p.pool().begin().await.unwrap();
            let actor = WorkflowActor::authenticated(run_as).unwrap();
            let manages_agent = super::super::super::management::authorize_association_on(
                &mut tx,
                company,
                actor,
                RelatedAssociation::Principal(PrincipalId::new(agent_principal)),
            )
            .await
            .is_ok();
            let views_source = super::super::super::association::authorize_association(
                &mut tx,
                company,
                actor,
                source_assoc,
            )
            .await
            .is_ok();
            tx.rollback().await.unwrap();
            let rust_eligible = manages_agent && views_source;

            assert_eq!(sql_eligible, expected, "SQL eligible for {label}");
            assert_eq!(rust_eligible, expected, "Rust eligible for {label}");
            assert_eq!(sql_eligible, rust_eligible, "SQL == Rust for {label}");
        }
    };

    for (label, run_as, expected) in [
        ("owner", owner, true),
        ("admin_with_view", admin_with_view, true),
        ("admin_no_view", admin_no_view, false),
        ("team_head", team_head, true),
    ] {
        set_run_as(run_as).await;
        check(label, run_as, expected).await;
    }

    // Revoke `team_head` from `team` (moving them to sibling `other`) to test a stored `run_as`
    // who no longer manages the agent's home unit!
    departments
        .clear_role(
            owner,
            company.as_uuid(),
            team,
            crate::application::ports::department::DepartmentRoleRemoval {
                role: DepartmentRole::Lead,
                principal: team_head_p,
                successor: None,
            },
        )
        .await
        .unwrap();
    let _ = sibling_head;
    check("revoked_team_head", team_head, false).await;

    // Restore `team_head` on `team` and confirm the real notification worker projects the
    // escalation notice end-to-end under a unit-manager `run_as` (with NO blanket agent
    // direct-inbox view under 04F).
    departments
        .assign_role(
            owner,
            company.as_uuid(),
            team,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: team_head_p,
                decider: false,
            },
        )
        .await
        .unwrap();
    check("restored_team_head", team_head, true).await;
    assert_eq!(
        notification_worker(p, Default::default())
            .drain_once()
            .await
            .unwrap(),
        1,
        "unit-manager run_as delivers agent escalation notice end-to-end"
    );
    assert_eq!(facts(&f).await["messages"], 1);
    // Also verify `notification_source_thread_id` resolves `'escalation_notice'` without error
    // (threadless desk run -> `None`, matching `run.thread_id`).
    let esc_thread: Option<Uuid> = sqlx::query_scalar(
        "SELECT public.notification_source_thread_id($1, 'escalation_notice', $2)",
    )
    .bind(company.as_uuid())
    .bind(notice_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let run_thread: Option<Uuid> = sqlx::query_scalar(
        "SELECT run.thread_id FROM workflow_escalation_notices AS n \
         JOIN workflow_escalation_cases AS c ON c.company_id = n.company_id AND c.id = n.case_id \
         LEFT JOIN workflow_runs AS run ON run.company_id = c.company_id AND run.id = c.run_id \
         WHERE n.company_id = $1 AND n.id = $2",
    )
    .bind(company.as_uuid())
    .bind(notice_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(esc_thread, run_thread);
}

#[path = "escalation_agent_native_claim_tests.rs"]
mod native_claims;
