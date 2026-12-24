//! The ordinary public binding service reuses captured messaging, without root catalog access.
use super::*;
use crate::adapters::persistence::test_support::{delegated_unit, insert_root_member};
use crate::application::ports::channel::{ChannelPersistence, ChannelWrite};
use crate::application::workflow::{LifecycleAuthorizer, WorkflowAuthorization, WorkflowOperation};
use crate::entities::company_member::CompanyAccessRole;
use crate::use_cases::user::UserPersistence;

async fn lead(f: &Fixture) -> WorkflowActor {
    let suffix = Uuid::new_v4().simple().to_string();
    let person = f
        .persistence
        .create_user(&suffix, &format!("{suffix}@example.test"), "hash")
        .await
        .unwrap();
    insert_root_member(
        f.persistence.pool(),
        f.target.company,
        person.id,
        CompanyAccessRole::Member,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    WorkflowActor::authenticated(person.id).unwrap()
}

async fn message_version(f: &Fixture, desk: Uuid) -> VersionId {
    let mut body: serde_json::Value =
        serde_json::from_str(&registry::example("message.send").unwrap().source).unwrap();
    body["workflow_id"] = json!(f.target.workflow.to_string());
    body["steps"]["start"]["with"] = json!({
        "content":{"literal":{"subject":"Unit status","body":"Scoped work"}},
        "destinations":{"literal":[{"kind":"channel","id":desk.to_string()}]}
    });
    let p = &f.persistence;
    let service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        super::super::super::step_builtins::StepBuiltinPublicationDirectory {
            persistence: p.clone(),
        },
    );
    let mut draft = f.save(None);
    draft.content.source = body.to_string();
    service.save(draft).await.unwrap();
    let publish = f.publish();
    service.publish(publish.clone()).await.unwrap();
    publish.version
}

async fn managed_desk(f: &Fixture, actor: WorkflowActor) -> Uuid {
    let unit = delegated_unit(&f.persistence, f.target.company, f.target.actor, actor).await;
    ChannelPersistence::create(
        &f.persistence,
        actor,
        f.target.company.as_uuid(),
        ChannelWrite {
            name: "Delegated binding".into(),
            slug: "delegated-binding".into(),
            department_id: Some(unit),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id
}

#[tokio::test]
async fn delegated_admin_binding_service_configures_activates_and_pauses_captured_messaging() {
    let f = Fixture::new().await;
    let p = &f.persistence;
    let actor = lead(&f).await;
    let desk = managed_desk(&f, actor).await;
    let version = message_version(&f, desk).await;
    let association = RelatedAssociation::Channel(RelatedChannelId::new(desk));
    let authorizer = LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone());
    assert!(matches!(
        authorizer
            .authorize(
                f.target.company,
                actor,
                association,
                WorkflowOperation::Inspect
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    // Plan 11 04A #15: built-in messaging resource (`id == company`) admits any unit manager.
    assert!(
        p.inspect(
            f.target.company,
            actor,
            RuntimeResourceId::new(f.target.company.as_uuid())
        )
        .await
        .unwrap()
        .is_some()
    );
    let service = BindingService::new(authorizer, p.clone(), p.clone(), p.clone());
    let target = BindingTarget {
        company: f.target.company,
        actor,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    // Plan 11 04D: configuring a desk binding with a run-as person lacking desk view is refused.
    let blind = service
        .configure(ConfigureBinding {
            target,
            expected: None,
            association,
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await;
    assert!(
        matches!(
            &blind,
            Err(crate::application::workflow::lifecycle::LifecycleError::Application(
                AppError::BadRequest(msg)
            )) if msg.contains("binding.run_as_cannot_see_desk")
        ),
        "blind run_as must be refused at save: {:?}",
        blind.as_ref().err()
    );
    // Grant `actor` view on `desk` (with verified email for allowlist grant) so configure/activate
    // succeed and record the lead's role.
    let actor_principal = f.principal(actor.user_id()).await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(actor.user_id())
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channel_principal_grants (company_id, channel_id, principal_id, capability, provenance) \
         VALUES ($1, $2, $3, 'view', 'configured_allowlist') ON CONFLICT DO NOTHING",
    )
    .bind(f.target.company.as_uuid())
    .bind(desk)
    .bind(actor_principal)
    .execute(p.pool())
    .await
    .unwrap();
    let state = service
        .configure(ConfigureBinding {
            target,
            expected: None,
            association,
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    assert!(
        state
            .configuration
            .bundle()
            .snapshots()
            .tools
            .iter()
            .any(|tool| tool.kind() == crate::application::workflow::publication::ToolKind::Message)
    );
    let active = service
        .activate(SetBindingActivity {
            target,
            expected: state.revision,
        })
        .await
        .unwrap();
    assert!(active.active);
    let paused = service
        .deactivate(SetBindingActivity {
            target,
            expected: active.revision,
        })
        .await
        .unwrap();
    assert!(!paused.active);
    assert_eq!(
        p.binding(target.company, target.binding)
            .await
            .unwrap()
            .unwrap()
            .revision,
        paused.revision
    );
    // Plan06 02B: configure, activate and pause each record the lead's role over the desk.
    let roles: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT acting_role FROM workflow_binding_events WHERE company_id=$1 AND binding_id=$2 \
         ORDER BY state_revision",
    )
    .bind(target.company.as_uuid())
    .bind(target.binding.as_uuid())
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(roles.len(), 3, "{roles:?}");
    assert!(
        roles.iter().all(|role| role
            .as_deref()
            .is_some_and(|role| role.starts_with("lead:"))),
        "{roles:?}"
    );
}

#[tokio::test]
async fn delegated_admin_binding_activity_hides_current_and_stale_revisions_from_other_units() {
    use crate::application::workflow::lifecycle::LifecycleError;
    let f = BindingFixture::new(json!([])).await;
    let p = &f.fixture.persistence;
    let state = f.service().configure(f.request(None)).await.unwrap();
    let stranger = lead(&f.fixture).await;
    delegated_unit(p, f.target.company, f.target.actor, stranger).await;
    let real = BindingService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let stale = BindingStateRevision::new(state.revision.get() + 1).unwrap();
    for binding in [f.target.binding, WorkflowBindingId::new(Uuid::new_v4())] {
        for expected in [state.revision, stale] {
            let request = SetBindingActivity {
                target: BindingTarget {
                    actor: stranger,
                    binding,
                    ..f.target
                },
                expected,
            };
            assert!(matches!(
                real.activate(request).await,
                Err(LifecycleError::Application(AppError::NotFound(_)))
            ));
            assert!(matches!(
                real.deactivate(request).await,
                Err(LifecycleError::Application(AppError::NotFound(_)))
            ));
        }
    }
    let authorized_stale = SetBindingActivity {
        target: f.target,
        expected: stale,
    };
    assert!(matches!(
        real.activate(authorized_stale).await,
        Err(LifecycleError::Application(AppError::Conflict(_)))
    ));
    assert!(matches!(
        real.deactivate(authorized_stale).await,
        Err(LifecycleError::Application(AppError::Conflict(_)))
    ));
    assert_eq!(
        p.binding(f.target.company, f.target.binding)
            .await
            .unwrap()
            .unwrap()
            .revision,
        state.revision
    );
}

#[tokio::test]
async fn delegated_admin_competing_binding_activity_locks_the_actor_before_the_company() {
    use crate::adapters::persistence::test_support::assert_actor_before_company;
    let f = BindingFixture::new(json!([])).await;
    let state = f.service().configure(f.request(None)).await.unwrap();
    let p = &f.fixture.persistence;
    let real = BindingService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let command = f.activity(state.revision).await;
    assert_actor_before_company(
        p.pool(),
        f.target.company.as_uuid(),
        f.target.actor.user_id(),
        p.save_binding(command),
    )
    .await
    .unwrap();
    let active = p
        .binding(f.target.company, f.target.binding)
        .await
        .unwrap()
        .unwrap();
    let paused = real
        .deactivate(SetBindingActivity {
            target: f.target,
            expected: active.revision,
        })
        .await
        .unwrap();
    assert!(!paused.active);
}

/// Plan 11 04D: saving a desk binding or schedule refuses a `run_as` who cannot see the desk with
/// `binding.run_as_cannot_see_desk` (while the configuring actor still needs no desk view); accepts
/// after view is granted; company-wide & agent-direct bindings remain exempt; disabling/deactivating
/// stays allowed even after view loss, and losing view later still refuses occurrence admission.
#[tokio::test]
async fn binding_run_as_view_refuses_blind_run_as_at_save_allows_after_grant_and_refuses_occurrence_if_lost()
 {
    use crate::application::use_cases::schedule::SchedulePersistence;
    use crate::application::workflow::lifecycle::LifecycleError;
    use crate::domain::entities::schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite};

    let f = Fixture::new().await;
    let p = &f.persistence;
    let company = f.target.company;
    let owner = f.target.actor;
    let actor = lead(&f).await;
    let desk = managed_desk(&f, actor).await;
    let version = message_version(&f, desk).await;
    let association = RelatedAssociation::Channel(RelatedChannelId::new(desk));
    let authorizer = LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone());
    let service = BindingService::new(authorizer, p.clone(), p.clone(), p.clone());

    // 1. Blind `run_as` (defaults to `actor`, who has no desk view) is refused at save.
    let target = BindingTarget {
        company,
        actor,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    let blind = service
        .configure(ConfigureBinding {
            target,
            expected: None,
            association,
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await;
    assert!(
        matches!(
            &blind,
            Err(LifecycleError::Application(AppError::BadRequest(msg)))
                if msg.contains("binding.run_as_cannot_see_desk")
        ),
        "blind run_as refused at save: {:?}",
        blind.as_ref().err()
    );

    // 2. Company-wide binding with blind `actor` is exempt from desk view.
    let company_target = BindingTarget {
        company,
        actor: owner,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    service
        .configure(ConfigureBinding {
            target: company_target,
            expected: None,
            association: RelatedAssociation::Company,
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();

    // 3. Granting view to `actor` lets `actor` save and activate the desk binding.
    let actor_principal = f.principal(actor.user_id()).await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(actor.user_id())
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channel_principal_grants (company_id, channel_id, principal_id, capability, provenance) \
         VALUES ($1, $2, $3, 'view', 'configured_allowlist') ON CONFLICT DO NOTHING",
    )
    .bind(company.as_uuid())
    .bind(desk)
    .bind(actor_principal)
    .execute(p.pool())
    .await
    .unwrap();
    let state = service
        .configure(ConfigureBinding {
            target,
            expected: None,
            association,
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    let active = service
        .activate(SetBindingActivity {
            target,
            expected: state.revision,
        })
        .await
        .unwrap();

    // 4. Schedule save succeeds while `run_as` sees the desk.
    let schedule = SchedulePersistence::create(
        p,
        actor,
        company,
        desk,
        ScheduleWrite {
            binding_id: target.binding.as_uuid(),
            name: "Daily check".into(),
            schedule_type: ScheduleType::Interval,
            scheduled_at: None,
            interval_seconds: Some(3600),
            timezone: ScheduleTimezone::utc(),
            enabled: true,
        },
    )
    .await
    .unwrap();

    // 5. Revoke `actor`'s view after save:
    //    - disabling the schedule and deactivating the binding STILL succeed;
    //    - re-enabling the schedule is refused with `binding.run_as_cannot_see_desk`;
    //    - runtime occurrence admission is refused.
    sqlx::query(
        "DELETE FROM channel_principal_grants WHERE company_id = $1 AND channel_id = $2 \
         AND principal_id = $3 AND capability = 'view'",
    )
    .bind(company.as_uuid())
    .bind(desk)
    .bind(actor_principal)
    .execute(p.pool())
    .await
    .unwrap();

    SchedulePersistence::set_enabled(p, actor, company, schedule.id, false)
        .await
        .unwrap();
    assert!(
        !SchedulePersistence::get(p, company, schedule.id)
            .await
            .unwrap()
            .unwrap()
            .enabled
    );

    let reenable = SchedulePersistence::set_enabled(p, actor, company, schedule.id, true).await;
    assert!(
        matches!(&reenable, Err(AppError::BadRequest(msg)) if msg.contains("binding.run_as_cannot_see_desk")),
        "re-enabling schedule with blind run_as must be refused: {reenable:?}"
    );

    // Runtime admission with blind run_as is refused.
    let admit = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight)
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: company,
            actor,
            association,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            binding_id: target.binding,
            idempotency_key: IdempotencyKey::parse("blind-after-revoke").unwrap(),
            input: json!({}),
            rerun_of: None,
            delivery_policy: crate::application::workflow::DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await;
    assert!(
        matches!(admit, Err(AppError::NotFound(_))),
        "runtime occurrence admission must refuse blind run_as: {admit:?}"
    );

    // Deactivating the binding stays allowed even after view loss!
    let deactivated = service
        .deactivate(SetBindingActivity {
            target,
            expected: active.revision,
        })
        .await
        .unwrap();
    assert!(!deactivated.active);
}

/// Plan 11 04D (`11A-P04-B1-F2`): competing-claimant lock-order proof for `run_as != actor`.
/// A concurrent transaction holding `users(run_as) FOR UPDATE` (as `user_lifecycle::lock_account_on`
/// does) and then taking `companies(company) FOR NO KEY UPDATE` must not deadlock against
/// `BindingLifecycle::save_binding` or `SchedulePersistence::set_enabled(..., true)`.
#[tokio::test]
async fn binding_run_as_view_competing_run_as_user_lock_precedes_company() {
    use crate::adapters::persistence::test_support::wait_until_backends_are_blocked;
    use crate::application::use_cases::schedule::SchedulePersistence;
    use crate::domain::entities::schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite};

    let f = Fixture::new().await;
    let p = &f.persistence;
    let company = f.target.company;
    let owner = f.target.actor;
    let run_as_actor = lead(&f).await;
    let desk = managed_desk(&f, run_as_actor).await;
    let version = message_version(&f, desk).await;
    let association = RelatedAssociation::Channel(RelatedChannelId::new(desk));

    // Give `run_as_actor` verified email + view grant on `desk` so `authorize_channel` locks
    // `users(run_as)` when `owner` saves a binding / enables a schedule with `run_as = run_as_actor`.
    let run_as_principal = f.principal(run_as_actor.user_id()).await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(run_as_actor.user_id())
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO channel_principal_grants (company_id, channel_id, principal_id, capability, provenance) \
         VALUES ($1, $2, $3, 'view', 'configured_allowlist') ON CONFLICT DO NOTHING",
    )
    .bind(company.as_uuid())
    .bind(desk)
    .bind(run_as_principal)
    .execute(p.pool())
    .await
    .unwrap();

    // 1. Competing `BindingLifecycle::save_binding` with `actor = owner != run_as = run_as_actor`.
    let target = BindingTarget {
        company,
        actor: owner,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    let mut blocker = p.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(run_as_actor.user_id())
        .execute(&mut *blocker)
        .await
        .unwrap();

    let p_clone = p.clone();
    let save_task = tokio::spawn(async move {
        let authorizer =
            LifecycleAuthorizer::new(p_clone.clone(), p_clone.clone(), p_clone.clone());
        let service = BindingService::new(
            authorizer,
            p_clone.clone(),
            p_clone.clone(),
            p_clone.clone(),
        );
        service
            .configure(ConfigureBinding {
                target,
                expected: None,
                association,
                version,
                params: json!({}),
                resources: Default::default(),
                run_as: Some(run_as_actor),
                message_trigger: None,
                escalation: None,
            })
            .await
    });
    wait_until_backends_are_blocked(p.pool(), 1).await;
    // If `save_binding` had acquired `companies` before `users(run_as)`, this would deadlock!
    sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .execute(&mut *blocker)
        .await
        .unwrap();
    blocker.commit().await.unwrap();
    let configured = save_task.await.unwrap().unwrap();

    let authorizer = LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone());
    let service = BindingService::new(authorizer, p.clone(), p.clone(), p.clone());
    service
        .activate(SetBindingActivity {
            target,
            expected: configured.revision,
        })
        .await
        .unwrap();

    // 2. Competing `SchedulePersistence::set_enabled(..., true)` with `actor = owner != run_as`.
    let schedule = SchedulePersistence::create(
        p,
        owner,
        company,
        desk,
        ScheduleWrite {
            binding_id: target.binding.as_uuid(),
            name: "Lock order schedule".into(),
            schedule_type: ScheduleType::Interval,
            scheduled_at: None,
            interval_seconds: Some(3600),
            timezone: ScheduleTimezone::utc(),
            enabled: false,
        },
    )
    .await
    .unwrap();

    let mut blocker = p.pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id = $1 FOR UPDATE")
        .bind(run_as_actor.user_id())
        .execute(&mut *blocker)
        .await
        .unwrap();

    let p_clone = p.clone();
    let schedule_id = schedule.id;
    let enable_task = tokio::spawn(async move {
        SchedulePersistence::set_enabled(&p_clone, owner, company, schedule_id, true).await
    });
    wait_until_backends_are_blocked(p.pool(), 1).await;
    sqlx::query("SELECT id FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .execute(&mut *blocker)
        .await
        .unwrap();
    blocker.commit().await.unwrap();
    enable_task.await.unwrap().unwrap();
}
