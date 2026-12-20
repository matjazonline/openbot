//! Comprehensive database-backed tests for immutable skill revisions, layer-attached skills,
//! inline vs on-demand (`read_skill`) preparation, frozen replay, and step inspection
//! (`plan/.archive/feedback-learning` 04 Batches A–D).

use super::*;
use crate::{
    adapters::http::pages::{
        CallAccess, StepBodyView, run_step_body, skill_revision_diff_fragment,
    },
    app_error::AppError,
    application::{
        agent::{AgentAuthoringReads, AgentPublicationKey, AgentPublications, PublishAgent},
        use_cases::skill::{SkillManagementPersistence, SkillUseCases, SkillWrite},
        workflow::{
            agent::{
                AgentPreparation, AgentPreparationResult, AgentToolTarget, PREPARED_AGENT_VERSION,
                SkillLayer, SkillRenderMode,
            },
            completion::WorkflowCompletion,
            lease::FencedWorkflowResult,
            run_views::{RunReadScope, RunViews},
        },
    },
    domain::workflow::{CompanyId, RunId, TypeName, WorkflowId},
    entities::{
        agent_capability::{AgentBuiltinTool, AgentId, AgentToolAlias, AgentToolBinding},
        creation::CreatorType,
        department::DepartmentId,
        skill::{
            INLINE_SKILL_BYTES, LayerSkillTarget, MAX_LAYER_SKILLS_PER_TARGET, SkillRevisionSource,
            TOOLS_ON_LAYER_CODE, UNIT_UNAVAILABLE_CODE,
        },
    },
};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::Barrier;

fn skill_uc(p: &PostgresPersistence) -> SkillUseCases {
    let arc = Arc::new(p.clone());
    SkillUseCases::new(arc.clone(), arc.clone(), arc)
}

async fn owner_of(pool: &sqlx::PgPool, company: CompanyId) -> Uuid {
    sqlx::query_scalar("SELECT user_id FROM companies WHERE id = $1")
        .bind(company.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn root_dept(pool: &sqlx::PgPool, company: CompanyId) -> DepartmentId {
    let id: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root")
            .bind(company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    DepartmentId::new(id)
}

async fn run_meta(
    pool: &sqlx::PgPool,
    company: CompanyId,
    run: RunId,
) -> (WorkflowId, Option<Uuid>) {
    let (wf, ch): (Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT workflow_id, channel_id FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    (WorkflowId::new(wf), ch)
}

async fn insert_child_dept(
    pool: &sqlx::PgPool,
    company: CompanyId,
    parent: DepartmentId,
    name: &str,
    slug: &str,
) -> DepartmentId {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO departments (id, company_id, parent_id, name, slug, created_by) \
         VALUES ($1, $2, $3, $4, $5, \
                 '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(id)
    .bind(company.as_uuid())
    .bind(parent.as_uuid())
    .bind(name)
    .bind(slug)
    .execute(pool)
    .await
    .unwrap();
    DepartmentId::new(id)
}

async fn create_dept_manager(
    p: &PostgresPersistence,
    company: CompanyId,
    level: crate::entities::access_level::AccessLevel,
    dept: DepartmentId,
    label: &str,
) -> Uuid {
    use crate::use_cases::user::UserPersistence;
    let suffix = Uuid::new_v4().simple().to_string();
    let user = p
        .create_user(
            &format!("mgr_{label}_{suffix}"),
            &format!("mgr_{label}_{suffix}@example.com"),
            "hash",
        )
        .await
        .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        p.pool(),
        company,
        user.id,
        "member".parse().unwrap(),
        level,
    )
    .await;
    let principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company.as_uuid())
    .bind(user.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members (company_id, department_id, principal_id) VALUES ($1, $2, $3)",
    )
    .bind(company.as_uuid())
    .bind(dept.as_uuid())
    .bind(principal)
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_roles (company_id, department_id, role, principal_id) \
         VALUES ($1, $2, 'lead', $3)",
    )
    .bind(company.as_uuid())
    .bind(dept.as_uuid())
    .bind(principal)
    .execute(p.pool())
    .await
    .unwrap();
    user.id
}

fn plain_skill(slug: &str, name: &str, instructions: &str) -> SkillWrite {
    SkillWrite {
        access_level: None,
        slug: slug.into(),
        name: name.into(),
        description: format!("Description for {slug}."),
        instructions: instructions.into(),
        files: None,
        required_tools: None,
        created_by: None,
    }
}

#[tokio::test]
async fn skill_revision_immutability_concurrent_edits_restore_and_diff() {
    let f = Box::pin(HistoryThread::new()).await;
    let company = f.s.fixture.target.company;
    let pool = f.s.pool();
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let uc = skill_uc(f.s.p());

    // 1. Create skill (Rev #1) and verify direct UPDATE and direct DELETE on skill_revisions fail.
    let v1 = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill(
                "triage-guide",
                "Triage Guide",
                "---\nname: triage-guide\ndescription: Description for triage-guide.\n---\nStep 1: Read carefully.\n",
            ),
        )
        .await
        .unwrap();
    assert_eq!(v1.revision_number, 1);

    let upd_err = sqlx::query("UPDATE skill_revisions SET instructions = 'Tampered' WHERE id = $1")
        .bind(v1.current_revision_id)
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        upd_err.as_database_error().unwrap().code().as_deref(),
        Some("23514"),
        "skill_revisions refuses UPDATE"
    );

    let del_err = sqlx::query("DELETE FROM skill_revisions WHERE id = $1")
        .bind(v1.current_revision_id)
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        del_err.as_database_error().unwrap().code().as_deref(),
        Some("23514"),
        "skill_revisions refuses direct DELETE while skill exists"
    );

    // 2. Two concurrent edits using the SAME expected_revision_id: one commits, one gets Conflict.
    let barrier = Arc::new(Barrier::new(2));
    let uc_a = Arc::new(skill_uc(f.s.p()));
    let uc_b = Arc::new(skill_uc(f.s.p()));
    let b_a = barrier.clone();
    let b_b = barrier.clone();
    let (res_a, res_b) = tokio::join!(
        async move {
            b_a.wait().await;
            uc_a.update_company(
                owner,
                company.as_uuid(),
                v1.id,
                v1.current_revision_id,
                plain_skill(
                    "renamed-triage",
                    "Triage Guide",
                    "---\nname: renamed-triage\ndescription: Description for renamed-triage.\n---\nStep 1: Edit A.\n",
                ),
            )
            .await
        },
        async move {
            b_b.wait().await;
            uc_b.update_company(
                owner,
                company.as_uuid(),
                v1.id,
                v1.current_revision_id,
                plain_skill(
                    "renamed-triage",
                    "Triage Guide",
                    "---\nname: renamed-triage\ndescription: Description for renamed-triage.\n---\nStep 1: Edit B.\n",
                ),
            )
            .await
        }
    );
    let (winner, loser) = match (res_a, res_b) {
        (Ok(w), Err(l)) | (Err(l), Ok(w)) => (w, l),
        (other_a, other_b) => {
            panic!("expected one Ok and one Conflict, got {other_a:?} / {other_b:?}")
        }
    };
    assert!(
        matches!(loser, AppError::Conflict(_)),
        "competing edit must get Conflict, got {loser:?}"
    );
    assert_eq!(winner.revision_number, 2);
    assert_ne!(winner.current_revision_id, v1.current_revision_id);

    // 3. Restore Rev #1 -> writes linear Rev #3 copying Rev #1 with restored_from_id = rev1.
    let v3 = uc
        .restore_company(
            owner,
            company.as_uuid(),
            v1.id,
            winner.current_revision_id,
            v1.current_revision_id,
        )
        .await
        .unwrap();
    assert_eq!(v3.revision_number, 3);
    assert_eq!(v3.instructions, v1.instructions);
    assert_eq!(v3.slug, v1.slug);

    let revs = uc
        .list_revisions(owner, company.as_uuid(), v1.id, None)
        .await
        .unwrap()
        .entries;
    assert_eq!(revs.len(), 3);
    assert_eq!(revs[0].number, 3);
    assert_eq!(revs[0].source, Some(SkillRevisionSource::Restore));
    assert_eq!(revs[0].restored_from_id, Some(v1.current_revision_id));
    assert_eq!(revs[0].restored_from_number, Some(1));
    assert_eq!(
        revs[0].created_by.as_ref().unwrap().actor_type,
        CreatorType::User
    );
    assert_eq!(revs[0].created_by.as_ref().unwrap().actor_id, Some(owner));
    assert_eq!(revs[1].number, 2);
    assert_eq!(revs[1].source, Some(SkillRevisionSource::Manual));
    assert_eq!(revs[1].created_by.as_ref().unwrap().actor_id, Some(owner));

    // 4. Diff between Rev #1 and Rev #2 reuses diff_block cleanly.
    let from = uc
        .get_revision(owner, company.as_uuid(), v1.id, revs[2].id)
        .await
        .unwrap();
    let to = uc
        .get_revision(owner, company.as_uuid(), v1.id, revs[1].id)
        .await
        .unwrap();
    let diff_html = skill_revision_diff_fragment(&from, &to);
    assert!(diff_html.contains("Rev #1") && diff_html.contains("Rev #2"));
    assert!(diff_html.contains("Read carefully"));
    assert!(diff_html.contains("Slug: renamed-triage"));
    verify_skill_revision_byte_diff(&from);

    // 5. Copying a library skill into the company starts at Rev #1.
    let lib = SkillManagementPersistence::create_library(
        f.s.p(),
        plain_skill("lib-starter", "Lib Starter", "Follow library rules.\n"),
    )
    .await
    .unwrap();
    assert_eq!(lib.revision_number, 1);
    let copied = uc
        .create_skill_from_library(owner, company.as_uuid(), Some(root.as_uuid()), lib.id)
        .await
        .unwrap();
    assert_eq!(copied.revision_number, 1);
    assert_ne!(copied.current_revision_id, lib.current_revision_id);
    let update = plain_skill("lib-starter", "Lib Starter", "New library instructions.");
    let changed = SkillManagementPersistence::update_library(
        f.s.p(),
        lib.id,
        lib.current_revision_id,
        update.clone(),
    )
    .await
    .unwrap();
    assert_eq!(changed.revision_number, 2);
    assert!(matches!(
        SkillManagementPersistence::update_library(
            f.s.p(),
            lib.id,
            lib.current_revision_id,
            update
        )
        .await,
        Err(AppError::Conflict(_))
    ));
}

fn verify_skill_revision_byte_diff(base: &crate::entities::skill::SkillRevision) {
    use crate::entities::skill_bundle::SkillFile;
    let mut before = base.clone();
    before.instructions = "Follow the label.\n".into();
    before.files = vec![SkillFile::from_bytes("check.py".into(), b"old", false).unwrap()];
    let mut after = before.clone();
    after.instructions = "Follow the label.".into();
    let html = skill_revision_diff_fragment(&before, &after);
    assert!(
        html.contains("Final instruction newline: present")
            && html.contains("Final instruction newline: absent")
    );
    after.instructions = "Follow the label.\r\n".into();
    let html = skill_revision_diff_fragment(&before, &after);
    assert!(html.contains(r"Follow the label.\r"));

    after.instructions = before.instructions.clone();
    after.description = "New description only.".into();
    after.files = vec![SkillFile::from_bytes("check.py".into(), b"new", true).unwrap()];
    let html = skill_revision_diff_fragment(&before, &after);
    assert!(html.contains("New description only."));
    assert!(html.contains("check.py (regular, SHA-256"));
    assert!(html.contains("check.py (executable, SHA-256"));
    use sha2::{Digest, Sha256};
    for data in [b"old", b"new"] {
        assert!(html.contains(&format!("{:x}", Sha256::digest(data))));
    }
}

#[tokio::test]
async fn skill_revision_history_masks_restricted_revisions_and_rejects_restore() {
    use crate::entities::access_level::AccessLevel;
    let f = Box::pin(HistoryThread::new()).await;
    let company = f.s.fixture.target.company;
    let pool = f.s.pool();
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let department = insert_child_dept(pool, company, root, "Restricted", "restricted").await;
    let lead = create_dept_manager(f.s.p(), company, AccessLevel::PUBLIC, department, "low").await;
    let uc = skill_uc(f.s.p());
    let mut write = plain_skill("checked-rule", "Checked rule", "Restricted input example.");
    write.access_level = Some(AccessLevel::L6);
    let protected = uc
        .create_company(owner, company.as_uuid(), Some(department.as_uuid()), write)
        .await
        .unwrap();
    let mut public = plain_skill("checked-rule", "Checked rule", "Visible replacement text.");
    public.access_level = Some(AccessLevel::PUBLIC);
    let current = uc
        .update_company(
            owner,
            company.as_uuid(),
            protected.id,
            protected.current_revision_id,
            public,
        )
        .await
        .unwrap();
    let history = uc
        .list_revisions(lead, company.as_uuid(), protected.id, None)
        .await
        .unwrap();
    assert!(history.entries[0].readable);
    assert_eq!(history.entries[1].id, protected.current_revision_id);
    assert!(!history.entries[1].readable);
    assert_eq!(history.entries[1].access_level, AccessLevel::L6);
    assert!(matches!(
        uc.get_revision(
            lead,
            company.as_uuid(),
            protected.id,
            protected.current_revision_id
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        uc.restore_company(
            lead,
            company.as_uuid(),
            protected.id,
            current.current_revision_id,
            protected.current_revision_id
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
    assert_eq!(
        uc.get_revision(
            owner,
            company.as_uuid(),
            protected.id,
            protected.current_revision_id
        )
        .await
        .unwrap()
        .instructions,
        "Restricted input example.",
    );

    let mut revision = current;
    for edit in 0..33 {
        revision = uc
            .update_company(
                owner,
                company.as_uuid(),
                revision.id,
                revision.current_revision_id,
                plain_skill(
                    "checked-rule",
                    "Checked rule",
                    &format!("Public edit {edit}."),
                ),
            )
            .await
            .unwrap();
    }
    let recent = uc
        .list_revisions(lead, company.as_uuid(), protected.id, None)
        .await
        .unwrap();
    assert_eq!(recent.entries.len(), 32);
    let boundary = recent.next_before.expect("older revisions");
    let older = uc
        .list_revisions(lead, company.as_uuid(), protected.id, Some(boundary))
        .await
        .unwrap();
    assert_eq!(older.entries.len(), 3);
    assert_eq!(
        older.entries.last().unwrap().id,
        protected.current_revision_id
    );
    assert!(!older.entries.last().unwrap().readable);
    assert!(older.entries.iter().all(|entry| entry.number < boundary));
}

#[tokio::test]
async fn skill_revision_agent_pins_revision_until_republished_and_where_used_scoping() {
    use crate::use_cases::agent::{AgentPersistence, AgentWrite};

    let f = Box::pin(HistoryThread::new()).await;
    let company = f.s.fixture.target.company;
    let pool = f.s.pool();
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let dept_a = insert_child_dept(pool, company, root, "Alpha", "alpha").await;
    let dept_b = insert_child_dept(pool, company, root, "Beta", "beta").await;
    let mgr_a = create_dept_manager(
        f.s.p(),
        company,
        crate::entities::access_level::AccessLevel::MAX,
        dept_a,
        "alpha",
    )
    .await;
    let uc = skill_uc(f.s.p());

    // Create skill in root, attach to Dept B (which mgr_a does NOT manage), then move to Dept A.
    let v1 = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("pinned-skill", "Pinned Skill", "Pinned v1 instructions.\n"),
        )
        .await
        .unwrap();
    uc.attach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Department {
            department_id: dept_b.as_uuid(),
        },
        v1.id,
    )
    .await
    .unwrap();

    // Attach skill to the fixture's agent (in root, which mgr_a does not manage) and publish Rev 1.
    let agent = AgentPersistence::get_by_id(f.s.p(), f.agent)
        .await
        .unwrap()
        .unwrap();
    AgentPersistence::update(
        f.s.p(),
        agent.id,
        AgentWrite {
            name: agent.name.clone(),
            slug: agent.slug.clone(),
            provider: agent.provider.clone(),
            model: agent.model.clone(),
            system_prompt: agent.system_prompt.clone(),
            skill_ids: vec![v1.id],
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let scope = crate::application::agent::AgentPublicationScope {
        company,
        actor: WorkflowActor::authenticated(owner).unwrap(),
        agent: AgentId::new(agent.id),
    };
    let authoring = f.s.p().authoring_state(scope).await.unwrap();
    let pub1 =
        f.s.p()
            .publish_agent(PublishAgent {
                scope,
                key: AgentPublicationKey::parse("pin-v1").unwrap(),
                expected_draft_revision: authoring.agent.draft_revision,
                expected_active_revision: authoring.active.as_ref().map(|a| a.id),
            })
            .await
            .unwrap();
    assert_eq!(pub1.definition.skills.len(), 1);
    assert_eq!(
        pub1.definition.skills[0].skill.revision_id,
        v1.current_revision_id
    );
    assert_eq!(pub1.definition.skills[0].skill.revision_number, 1);

    // Edit skill to Rev #2: agent's published revision STILL pins Rev #1.
    let v2 = uc
        .update_company(
            owner,
            company.as_uuid(),
            v1.id,
            v1.current_revision_id,
            plain_skill("pinned-skill", "Pinned Skill", "Updated v2 instructions.\n"),
        )
        .await
        .unwrap();
    assert_eq!(v2.revision_number, 2);

    let stored_pub1 =
        f.s.p()
            .published_agent_revision(scope, pub1.id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        stored_pub1.definition.skills[0].skill.revision_id,
        v1.current_revision_id
    );
    assert_eq!(
        stored_pub1.definition.skills[0].skill.instructions,
        "Pinned v1 instructions.\n"
    );

    let claim = f.next().await;
    let (_, desk) = run_meta(pool, company, claim.fence.scope.run).await;
    let desk_target = LayerSkillTarget::Desk {
        channel_id: desk.expect("history workflow runs on a desk"),
    };
    let attached = uc
        .attach_layer_skill(owner, company.as_uuid(), desk_target.clone(), v1.id)
        .await
        .unwrap();
    let policy = LeasePolicy::new(std::time::Duration::from_secs(60)).unwrap();
    let AgentPreparationResult::Ready(launch) =
        f.s.p().prepare_agent(&claim, policy).await.unwrap()
    else {
        panic!("expected prepared agent");
    };
    let prepared = launch
        .prepared
        .skills()
        .items
        .iter()
        .find(|skill| skill.skill_id == v1.id)
        .expect("pinned skill");
    assert_eq!(prepared.revision_id, v1.current_revision_id);
    assert_eq!(prepared.layer, SkillLayer::Agent);
    uc.detach_layer_skill(
        owner,
        company.as_uuid(),
        desk_target,
        attached.attachment.id,
    )
    .await
    .unwrap();

    // Republish agent -> now pins Rev #2.
    let authoring2 = f.s.p().authoring_state(scope).await.unwrap();
    let pub2 =
        f.s.p()
            .publish_agent(PublishAgent {
                scope,
                key: AgentPublicationKey::parse("pin-v2").unwrap(),
                expected_draft_revision: authoring2.agent.draft_revision,
                expected_active_revision: authoring2.active.as_ref().map(|a| a.id),
            })
            .await
            .unwrap();
    assert_eq!(
        pub2.definition.skills[0].skill.revision_id,
        v2.current_revision_id
    );
    assert_eq!(pub2.definition.skills[0].skill.revision_number, 2);

    // Move skill to Dept A, then check "Where used" for owner vs mgr_a (`FBL-P04-G1-F6`):
    // The owner sees the active pin and Dept B attachment, with the older pin counted separately.
    uc.move_company(owner, company.as_uuid(), v1.id, dept_a.as_uuid())
        .await
        .unwrap();
    let owner_used = uc
        .where_used(owner, company.as_uuid(), v1.id)
        .await
        .unwrap();
    assert_eq!(owner_used.layers.len(), 1);
    assert_eq!(owner_used.layers[0].target_label, "Beta");
    assert_eq!(owner_used.agent_revisions.len(), 1);
    assert_eq!(
        owner_used.agent_revisions[0].agent_revision_id,
        pub2.id.as_uuid()
    );
    assert_eq!(owner_used.hidden_count, 1);
    let usage = skill_usage_html(company, &v2, &owner_used);
    assert!(usage.contains("uses its pinned revision"));
    assert!(usage.contains("historical pins") && !usage.contains("units you do not manage"));

    let mgr_a_used = uc
        .where_used(mgr_a, company.as_uuid(), v1.id)
        .await
        .unwrap();
    assert!(
        mgr_a_used.layers.is_empty(),
        "Dept B name must not leak to Dept A manager"
    );
    assert!(
        mgr_a_used.agent_revisions.is_empty(),
        "Root agent name must not leak to Dept A manager"
    );
    assert_eq!(mgr_a_used.hidden_count, 3);
    let usage = skill_usage_html(company, &v2, &mgr_a_used);
    assert!(usage.contains("No visible active pins."));
    assert!(!usage.contains("Beta"));
}

fn skill_usage_html(
    company: CompanyId,
    skill: &crate::entities::skill::Skill,
    usage: &crate::entities::skill::SkillWhereUsed,
) -> String {
    use crate::adapters::http::pages::{
        SkillDetailPanels, SkillDraft, SkillSection, company_skills_section,
    };
    company_skills_section(&SkillSection {
        company_id: Some(company.as_uuid()),
        skills: &[],
        next_url: None,
        previous_url: None,
        draft: Some(&SkillDraft::stored(skill)),
        error: None,
        notice: None,
        editable: true,
        units: &[],
        default_unit: None,
        detail: SkillDetailPanels {
            where_used: Some(usage),
            ..Default::default()
        },
    })
}

#[tokio::test]
async fn layer_skill_required_tools_refused_visibility_and_position_compaction() {
    let f = Box::pin(HistoryThread::new()).await;
    let company = f.s.fixture.target.company;
    let pool = f.s.pool();
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let dept_a = insert_child_dept(pool, company, root, "Dept A", "dept-a").await;
    let dept_b = insert_child_dept(pool, company, root, "Dept B", "dept-b").await;
    let mgr_a = create_dept_manager(
        f.s.p(),
        company,
        crate::entities::access_level::AccessLevel::MAX,
        dept_a,
        "depta",
    )
    .await;
    let uc = skill_uc(f.s.p());

    // 1. Skill with required_tools refused on layer attach (`skill.tools_on_layer`).
    let mut with_tools = plain_skill("needs-tool", "Needs Tool", "Call message.reply.\n");
    with_tools.required_tools = Some(vec![TypeName::parse("message.reply").unwrap()]);
    let tool_skill = uc
        .create_company(owner, company.as_uuid(), Some(root.as_uuid()), with_tools)
        .await
        .unwrap();
    let err = uc
        .attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: root.as_uuid(),
            },
            tool_skill.id,
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains(TOOLS_ON_LAYER_CODE),
        "expected {TOOLS_ON_LAYER_CODE}, got {err}"
    );

    // 2. Editing an already-attached layer skill to add required_tools is refused until detached.
    let clean = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("clean-proc", "Clean Proc", "Follow policy.\n"),
        )
        .await
        .unwrap();
    let attached = uc
        .attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept_a.as_uuid(),
            },
            clean.id,
        )
        .await
        .unwrap();
    let mut adding_tools = plain_skill("clean-proc", "Clean Proc", "Follow policy.\n");
    adding_tools.required_tools = Some(vec![TypeName::parse("message.reply").unwrap()]);
    let edit_err = uc
        .update_company(
            owner,
            company.as_uuid(),
            clean.id,
            clean.current_revision_id,
            adding_tools.clone(),
        )
        .await
        .unwrap_err();
    assert!(
        edit_err.to_string().contains(TOOLS_ON_LAYER_CODE),
        "expected {TOOLS_ON_LAYER_CODE}, got {edit_err}"
    );

    // Detach -> now adding required_tools succeeds.
    uc.detach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Department {
            department_id: dept_a.as_uuid(),
        },
        attached.attachment.id,
    )
    .await
    .unwrap();
    let now_tooled = uc
        .update_company(
            owner,
            company.as_uuid(),
            clean.id,
            clean.current_revision_id,
            adding_tools,
        )
        .await
        .unwrap();
    assert_eq!(now_tooled.required_tools, vec!["message.reply"]);

    // 3. Cross-unit visibility (`FBL-P04-G1-F3`): Dept A manager cannot attach Dept B's skill.
    let secret_b = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(dept_b.as_uuid()),
            plain_skill("secret-b", "Secret B", "Dept B internal.\n"),
        )
        .await
        .unwrap();
    let cross_err = uc
        .attach_layer_skill(
            mgr_a,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept_a.as_uuid(),
            },
            secret_b.id,
        )
        .await
        .unwrap_err();
    assert!(matches!(cross_err, AppError::NotFound(_)), "{cross_err:?}");

    // 4. Position compaction after `DELETE FROM skills` cascade (`FBL-P04-G1-F4`):
    // Attach 8 skills (0..=7), delete skill #2 directly via delete_company (CASCADE), then attach
    // a 9th skill -> must compact cleanly and succeed instead of failing on position 8!
    let mut created_ids = Vec::new();
    for i in 0..MAX_LAYER_SKILLS_PER_TARGET {
        let s = uc
            .create_company(
                owner,
                company.as_uuid(),
                Some(dept_a.as_uuid()),
                plain_skill(&format!("slot-{i}"), &format!("Slot {i}"), "Do step.\n"),
            )
            .await
            .unwrap();
        uc.attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept_a.as_uuid(),
            },
            s.id,
        )
        .await
        .unwrap();
        created_ids.push(s.id);
    }
    // 9th attach fails while 8 are attached.
    let extra = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(dept_a.as_uuid()),
            plain_skill("slot-extra", "Slot Extra", "Extra step.\n"),
        )
        .await
        .unwrap();
    assert!(matches!(
        uc.attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept_a.as_uuid(),
            },
            extra.id,
        )
        .await,
        Err(AppError::Conflict(_))
    ));
    // Delete skill at position 2 (cascades its layer_skills row, leaving a gap while max position is 7).
    uc.delete_company(owner, company.as_uuid(), created_ids[2])
        .await
        .unwrap();
    // Attaching `extra` compacts 0..=6 and inserts at position 7 cleanly!
    let placed = uc
        .attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept_a.as_uuid(),
            },
            extra.id,
        )
        .await
        .unwrap();
    assert_eq!(placed.attachment.position, 7);

    // Reorder swaps positions in-place leveraging DEFERRABLE unique constraint.
    let listed = uc
        .list_layer_skills(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept_a.as_uuid(),
            },
        )
        .await
        .unwrap();
    let mut reversed: Vec<Uuid> = listed.iter().map(|a| a.id).collect();
    reversed.reverse();
    let reordered = uc
        .reorder_layer_skills(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: dept_a.as_uuid(),
            },
            &reversed,
        )
        .await
        .unwrap();
    assert_eq!(reordered[0].id, placed.attachment.id);
    assert_eq!(reordered[0].position, 0);
}

#[tokio::test]
async fn layer_skill_unit_unavailable_withheld_step_warning_and_room_isolation() {
    let f = Box::pin(HistoryThread::new()).await;
    let claim = f.next().await;
    let company = claim.fence.scope.company;
    let pool = f.s.pool();
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let dept_a = insert_child_dept(pool, company, root, "Support", "support").await;
    let dept_b = insert_child_dept(pool, company, root, "Billing", "billing").await;
    let (workflow_id, channel_id) = run_meta(pool, company, claim.fence.scope.run).await;
    let desk_id = channel_id.expect("desk channel");
    let uc = skill_uc(f.s.p());

    // Place the run's desk in Dept B; the workflow stays in root and attaches a Dept A skill.
    sqlx::query("UPDATE channels SET department_id = $1 WHERE company_id = $2 AND id = $3")
        .bind(dept_b.as_uuid())
        .bind(company.as_uuid())
        .bind(desk_id)
        .execute(pool)
        .await
        .unwrap();

    // Skill owned by Dept A attached to the step -> emits non-blocking warning for active binding
    // on Dept B's desk, and is withheld with `skill.unit_unavailable` when prepared on Dept B's desk!
    let dept_a_skill = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(dept_a.as_uuid()),
            plain_skill(
                "support-only",
                "Support Only",
                "Support secret procedure.\n",
            ),
        )
        .await
        .unwrap();
    let root_skill = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("company-wide", "Company Wide", "Shared root procedure.\n"),
        )
        .await
        .unwrap();

    let attached = uc
        .attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Step {
                workflow_id: workflow_id.as_uuid(),
                step_key: claim.activation.step.as_str().to_owned(),
            },
            dept_a_skill.id,
        )
        .await
        .unwrap();
    assert!(
        attached
            .warnings
            .iter()
            .any(|w| w.code == UNIT_UNAVAILABLE_CODE && w.channel_id == Some(desk_id)),
        "expected unit_unavailable warning for desk in Dept B, got {:?}",
        attached.warnings
    );

    // Attach root skill to root department (reachable by Dept B desk).
    uc.attach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Department {
            department_id: root.as_uuid(),
        },
        root_skill.id,
    )
    .await
    .unwrap();

    let AgentPreparationResult::Ready(launch) =
        f.s.p()
            .prepare_agent(
                &claim,
                LeasePolicy::new(std::time::Duration::from_secs(60)).unwrap(),
            )
            .await
            .unwrap()
    else {
        panic!("expected Ready launch");
    };
    let prepared = launch.prepared;
    assert_eq!(prepared.skills().mode, SkillRenderMode::Inline);
    assert!(
        prepared
            .skills()
            .items
            .iter()
            .any(|s| s.skill_id == root_skill.id && s.layer == SkillLayer::Department),
        "root department skill must reach child desk"
    );
    assert!(
        !prepared
            .skills()
            .items
            .iter()
            .any(|s| s.skill_id == dept_a_skill.id),
        "sibling Dept A skill must not be included on Dept B desk"
    );
    assert!(
        prepared.skills().withheld.iter().any(|w| {
            w.skill_id == dept_a_skill.id
                && w.revision_id == dept_a_skill.current_revision_id
                && w.reason == UNIT_UNAVAILABLE_CODE
        }),
        "withheld skill must record exact revision and {UNIT_UNAVAILABLE_CODE}"
    );
    assert!(
        prepared
            .preamble()
            .contains("Skill company-wide (department):")
    );
    assert!(!prepared.preamble().contains("Support secret procedure."));

    // Verify step record (`StepView` + `run_step_body`) displays exact revision IDs, layers,
    // and withheld `skill.unit_unavailable` entry, and hides them when restricted.
    let step_view =
        f.s.p()
            .step_view(
                RunReadScope {
                    company,
                    run: claim.fence.scope.run,
                    viewer: WorkflowActor::authenticated(owner).unwrap(),
                },
                claim.fence.scope.execution.as_uuid(),
            )
            .await
            .unwrap()
            .unwrap();
    assert_eq!(step_view.skills.items.len(), 1);
    assert_eq!(
        step_view.skills.items[0].revision_id,
        root_skill.current_revision_id
    );
    assert_eq!(step_view.skills.withheld.len(), 1);
    assert_eq!(step_view.skills.withheld[0].reason, UNIT_UNAVAILABLE_CODE);
    let html = run_step_body(&StepBodyView {
        company_id: company.as_uuid(),
        run: claim.fence.scope.run.as_uuid(),
        step: &step_view,
        calls: &CallAccess::default(),
    });
    assert!(html.contains(&root_skill.current_revision_id.to_string()));
    assert!(html.contains(UNIT_UNAVAILABLE_CODE));

    // Restricted view must not leak step skills.
    let mut restricted = step_view.clone();
    restricted.project(crate::application::knowledge::PayloadVisibility {
        viewer: crate::entities::access_level::AccessLevel::PUBLIC,
        content: crate::entities::access_level::AccessLevel::MAX,
    });
    assert!(restricted.skills.items.is_empty());
    assert!(restricted.skills.withheld.is_empty());
}

#[tokio::test]
async fn layer_skill_deduplication_inline_threshold_and_read_skill_frozen_replay() {
    // Verify `read_skill` cannot be bound manually in Rust or SQL.
    let mut binding = AgentToolBinding::builtin(AgentBuiltinTool::MessageReply);
    binding.alias = AgentToolAlias::parse("read_skill").unwrap();
    assert!(binding.validate().is_err());
    assert!(
        AgentToolBinding::builtin(AgentBuiltinTool::ReadSkill)
            .validate()
            .is_err()
    );

    let f = Box::pin(HistoryThread::new()).await;
    let claim1 = f.next().await;
    let company = claim1.fence.scope.company;
    let pool = f.s.pool();
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let (workflow_id, channel_id) = run_meta(pool, company, claim1.fence.scope.run).await;
    let desk_id = channel_id.expect("desk channel");
    let uc = skill_uc(f.s.p());

    // Direct SQL attempt to claim reserved alias `read_skill` is rejected by CHECK constraint.
    let sql_bind_err = sqlx::query(
        "INSERT INTO agent_capability_bindings (company_id, agent_id, id, alias, kind, builtin) \
         VALUES ($1, $2, $3, 'read_skill', 'builtin', 'read_skill')",
    )
    .bind(company.as_uuid())
    .bind(f.agent)
    .bind(Uuid::new_v4())
    .execute(pool)
    .await
    .unwrap_err();
    assert_eq!(
        sql_bind_err.as_database_error().unwrap().code().as_deref(),
        Some("23514"),
        "SQL refuses manual read_skill binding"
    );

    // 1. Total 8193 bytes (`skill_a` = 8192 bytes attached on dept + desk + step, deduplicated to
    // Step; plus `skill_b` = 1 byte on desk) -> OnDemand + `read_skill` injected, zero-DB frozen
    // replay returns Rev #1 text EVEN AFTER live skill is edited to Rev #2, and preserves
    // `workflow_runs.content_exact = true` (`FBL-P04-G1-F1`) on the fresh run!
    let exact_8k = "a".repeat(INLINE_SKILL_BYTES);
    let skill_a = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("exact-8k", "Exact 8K", &exact_8k),
        )
        .await
        .unwrap();
    let skill_b = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("overflow-1b", "Overflow", "Z"),
        )
        .await
        .unwrap();
    uc.attach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Department {
            department_id: root.as_uuid(),
        },
        skill_a.id,
    )
    .await
    .unwrap();
    uc.attach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Desk {
            channel_id: desk_id,
        },
        skill_a.id,
    )
    .await
    .unwrap();
    uc.attach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Step {
            workflow_id: workflow_id.as_uuid(),
            step_key: claim1.activation.step.as_str().to_owned(),
        },
        skill_a.id,
    )
    .await
    .unwrap();
    uc.attach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Desk {
            channel_id: desk_id,
        },
        skill_b.id,
    )
    .await
    .unwrap();

    let policy = LeasePolicy::new(std::time::Duration::from_secs(60)).unwrap();
    let AgentPreparationResult::Ready(launch1) =
        f.s.p().prepare_agent(&claim1, policy).await.unwrap()
    else {
        panic!("expected Ready");
    };
    assert_eq!(launch1.prepared.skills().mode, SkillRenderMode::OnDemand);
    assert_eq!(
        launch1.prepared.skills().items.len(),
        2,
        "duplicates of skill_a dropped"
    );
    assert_eq!(
        launch1
            .prepared
            .skills()
            .items
            .iter()
            .find(|s| s.skill_id == skill_a.id)
            .unwrap()
            .layer,
        SkillLayer::Step,
        "most specific layer wins"
    );
    let read_tool = launch1
        .prepared
        .tools()
        .iter()
        .find(|t| matches!(t.target, AgentToolTarget::ReadSkill))
        .expect("read_skill automatically injected above 8192 bytes");
    assert!(
        read_tool.origin.is_none(),
        "read_skill has no binding origin"
    );
    assert!(
        launch1
            .prepared
            .preamble()
            .contains("- exact-8k (step): Description for exact-8k.")
    );
    assert!(
        !launch1.prepared.preamble().contains(&exact_8k),
        "on-demand preamble must not inline full instructions"
    );

    // Verify frozen_preparation carries the current version and passed SQL `agent_history_preparation_valid`.
    let frozen_version: i64 = sqlx::query_scalar(
        "SELECT (frozen_preparation->>'version')::bigint FROM agent_history_exchanges \
          WHERE company_id = $1 AND run_id = $2 AND execution_id = $3",
    )
    .bind(company.as_uuid())
    .bind(claim1.fence.scope.run.as_uuid())
    .bind(claim1.fence.scope.execution.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(frozen_version, i64::from(PREPARED_AGENT_VERSION));

    // Edit `skill_b` live BEFORE executing the prepared step!
    // Resumed preparation must replay Rev #1 (`"Z"`), NEVER Rev #2 (`"LIVE-EDITED-V2"`)!
    let skill_b_v2 = uc
        .update_company(
            owner,
            company.as_uuid(),
            skill_b.id,
            skill_b.current_revision_id,
            plain_skill("overflow-1b", "Overflow", "LIVE-EDITED-V2"),
        )
        .await
        .unwrap();
    assert_eq!(skill_b_v2.revision_number, 2);

    // Record `content_exact` before `read_skill` and verify `read_skill` never lowers it
    // (`FBL-P04-G1-F1`: `AgentToolTarget::ReadSkill` is `ToolAccounting::Configuration`, exact).
    assert!(
        crate::application::workflow::exactness::tool_result_exact(Some(
            &AgentToolTarget::ReadSkill
        )),
        "read_skill must be exact under ToolAccounting::Configuration"
    );
    let exact_before: bool = sqlx::query_scalar(
        "SELECT content_exact FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(claim1.fence.scope.run.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();

    let mut llm1 = scripted_llm(vec![
        LlmTurn::tool_call(
            "read_skill",
            json!({"revision_id": skill_b.current_revision_id}),
        ),
        LlmTurn::text("\"read-frozen\""),
    ])
    .await;
    register_scripted_agent_base_url(f.agent, &llm1.base_url);
    let runtime1 = runtime(&f);
    let outcome1 = Box::pin(runtime1.execute(&WorkflowStepKind("agent.run".into()), &claim1)).await;
    let output1 = outcome1.completed_result().unwrap();
    assert_eq!(output1, json!("read-frozen"));
    complete_skill_run(&f, &claim1, output1, policy).await;
    let requests = llm1.observed();
    assert_eq!(requests.len(), 2);
    // Second LLM request carries the `read_skill` tool result with frozen Rev #1 ("Z"), NOT "LIVE-EDITED-V2"!
    let second_req_str = requests[1].to_string();
    assert!(
        second_req_str.contains(&skill_b.current_revision_id.to_string()),
        "read_skill returned frozen revision_id: {second_req_str}"
    );
    assert!(
        !second_req_str.contains("LIVE-EDITED-V2"),
        "read_skill must never read live edited text: {second_req_str}"
    );
    // Verify `read_skill` preserved `workflow_runs.content_exact` (`FBL-P04-G1-F1`).
    let exact_after: bool = sqlx::query_scalar(
        "SELECT content_exact FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(claim1.fence.scope.run.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        exact_after, exact_before,
        "read_skill must never lower workflow_runs.content_exact"
    );
    assert_eq!(llm1.finish().await.unwrap(), 2);

    // 2. The NEXT freshly prepared step on the same desk receives Rev #2 (`LIVE-EDITED-V2`)!
    let claim2 = f.next().await;
    let AgentPreparationResult::Ready(launch2) =
        f.s.p().prepare_agent(&claim2, policy).await.unwrap()
    else {
        panic!("expected Ready");
    };
    let fresh_b = launch2
        .prepared
        .skills()
        .items
        .iter()
        .find(|s| s.skill_id == skill_b.id)
        .expect("skill_b present on next step");
    assert_eq!(fresh_b.revision_id, skill_b_v2.current_revision_id);
    assert_eq!(fresh_b.instructions, "LIVE-EDITED-V2");
    let llm2 = scripted_llm(vec![LlmTurn::text("\"ok-v2\"")]).await;
    register_scripted_agent_base_url(f.agent, &llm2.base_url);
    let runtime2 = runtime(&f);
    let outcome2 = Box::pin(runtime2.execute(&WorkflowStepKind("agent.run".into()), &claim2)).await;
    let output2 = outcome2.completed_result().unwrap();
    assert_eq!(output2, json!("ok-v2"));
    complete_skill_run(&f, &claim2, output2, policy).await;
    assert_eq!(llm2.finish().await.unwrap(), 1);
    Box::pin(verify_duplicate_slug_skill_reads(&f, desk_id, &skill_b_v2)).await;

    // 3. Exact 8192-byte (`INLINE_SKILL_BYTES`) boundary on a fresh thread -> Inline mode,
    // no `read_skill` tool, single deduplicated `skill_a` on `Step`, full instructions in preamble!
    let f_inline = Box::pin(HistoryThread::new()).await;
    let claim3 = f_inline.next().await;
    let company3 = claim3.fence.scope.company;
    let pool3 = f_inline.s.pool();
    let owner3 = owner_of(pool3, company3).await;
    let root3 = root_dept(pool3, company3).await;
    let (workflow3, channel3) = run_meta(pool3, company3, claim3.fence.scope.run).await;
    let desk3 = channel3.expect("desk channel");
    let uc3 = skill_uc(f_inline.s.p());
    let inline_skill = uc3
        .create_company(
            owner3,
            company3.as_uuid(),
            Some(root3.as_uuid()),
            plain_skill("exact-8k", "Exact 8K", &exact_8k),
        )
        .await
        .unwrap();
    uc3.attach_layer_skill(
        owner3,
        company3.as_uuid(),
        LayerSkillTarget::Department {
            department_id: root3.as_uuid(),
        },
        inline_skill.id,
    )
    .await
    .unwrap();
    uc3.attach_layer_skill(
        owner3,
        company3.as_uuid(),
        LayerSkillTarget::Desk { channel_id: desk3 },
        inline_skill.id,
    )
    .await
    .unwrap();
    uc3.attach_layer_skill(
        owner3,
        company3.as_uuid(),
        LayerSkillTarget::Step {
            workflow_id: workflow3.as_uuid(),
            step_key: claim3.activation.step.as_str().to_owned(),
        },
        inline_skill.id,
    )
    .await
    .unwrap();
    let AgentPreparationResult::Ready(launch3) =
        f_inline.s.p().prepare_agent(&claim3, policy).await.unwrap()
    else {
        panic!("expected Ready");
    };
    assert_eq!(launch3.prepared.skills().mode, SkillRenderMode::Inline);
    assert_eq!(
        launch3.prepared.skills().items.len(),
        1,
        "duplicates dropped"
    );
    assert_eq!(
        launch3.prepared.skills().items[0].layer,
        SkillLayer::Step,
        "most specific layer wins"
    );
    assert!(
        !launch3
            .prepared
            .tools()
            .iter()
            .any(|t| matches!(t.target, AgentToolTarget::ReadSkill)),
        "8192 bytes stays inline without read_skill"
    );
    assert!(
        launch3
            .prepared
            .preamble()
            .contains("Skill exact-8k (step):")
    );
}

async fn complete_skill_run(
    f: &HistoryThread,
    claim: &ClaimedWorkflow,
    output: Value,
    policy: LeasePolicy,
) {
    f.s.p()
        .complete_io(FencedWorkflowResult {
            fence: claim.fence,
            output,
            policy,
        })
        .await
        .unwrap()
        .expect("completed skill step recorded");
}

async fn verify_duplicate_slug_skill_reads(
    f: &HistoryThread,
    desk: Uuid,
    pinned_skill: &crate::entities::skill::Skill,
) {
    use crate::use_cases::agent::{AgentPersistence, AgentWrite};
    let company = f.s.fixture.target.company;
    let pool = f.s.pool();
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let uc = skill_uc(f.s.p());
    let agent = AgentPersistence::get_by_id(f.s.p(), f.agent)
        .await
        .unwrap()
        .unwrap();
    AgentPersistence::update(
        f.s.p(),
        agent.id,
        AgentWrite {
            name: agent.name,
            slug: agent.slug,
            provider: agent.provider,
            model: agent.model,
            system_prompt: agent.system_prompt,
            skill_ids: vec![pinned_skill.id],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    f.s.fixture.publish_agent(agent.id).await;
    uc.update_company(
        owner,
        company.as_uuid(),
        pinned_skill.id,
        pinned_skill.current_revision_id,
        plain_skill("renamed-overflow", "Renamed guide", "Later pin source."),
    )
    .await
    .unwrap();

    let replacement = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("overflow-1b", "Replacement", "Separate frozen replacement."),
        )
        .await
        .unwrap();
    uc.attach_layer_skill(
        owner,
        company.as_uuid(),
        LayerSkillTarget::Desk { channel_id: desk },
        replacement.id,
    )
    .await
    .unwrap();
    let claim = f.next().await;
    let policy = LeasePolicy::new(std::time::Duration::from_secs(60)).unwrap();
    let AgentPreparationResult::Ready(launch) =
        f.s.p().prepare_agent(&claim, policy).await.unwrap()
    else {
        panic!("expected prepared agent")
    };
    assert_eq!(launch.prepared.skills().mode, SkillRenderMode::OnDemand);
    let overlapping = launch
        .prepared
        .skills()
        .items
        .iter()
        .filter(|skill| skill.slug == "overflow-1b")
        .map(|skill| skill.revision_id)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        overlapping,
        BTreeSet::from([
            pinned_skill.current_revision_id,
            replacement.current_revision_id
        ])
    );
    uc.update_company(
        owner,
        company.as_uuid(),
        replacement.id,
        replacement.current_revision_id,
        plain_skill(
            "overflow-1b",
            "Replacement",
            "Live replacement after freeze.",
        ),
    )
    .await
    .unwrap();
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            "read_skill",
            json!({"revision_id": pinned_skill.current_revision_id}),
        ),
        LlmTurn::tool_call(
            "read_skill",
            json!({"revision_id": replacement.current_revision_id}),
        ),
        LlmTurn::text("\"two-frozen-revisions\""),
    ])
    .await;
    register_scripted_agent_base_url(f.agent, &llm.base_url);
    let runtime = runtime(f);
    let outcome = Box::pin(runtime.execute(&WorkflowStepKind("agent.run".into()), &claim)).await;
    let output = outcome.completed_result().unwrap();
    assert_eq!(output, json!("two-frozen-revisions"));
    complete_skill_run(f, &claim, output, policy).await;
    let requests = llm.observed();
    assert_eq!(requests.len(), 3);
    let read = requests[2].to_string();
    assert!(read.contains("LIVE-EDITED-V2"));
    assert!(read.contains("Separate frozen replacement."));
    assert!(!read.contains("Live replacement after freeze."));
    assert_eq!(llm.finish().await.unwrap(), 3);
}
