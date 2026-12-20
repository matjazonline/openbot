//! Classifier (`ai.classify`) and `decision.agent` (`ModelOnly`) step-skill 4 KiB cap,
//! layer isolation, attach/revision/publish enforcement, and frozen restore
//! (`plan/.archive/feedback-learning` 04 Batch B7 & C).

use super::*;
use crate::{
    application::{
        use_cases::skill::{SkillUseCases, SkillWrite},
        workflow::agent::{AgentPreparation, AgentPreparationResult, SkillLayer, SkillRenderMode},
    },
    domain::workflow::{CompanyId, RunId, WorkflowId},
    entities::{
        department::DepartmentId,
        skill::{LayerSkillTarget, MAX_MODEL_ONLY_STEP_SKILL_BYTES, TOO_LARGE_FOR_STEP_CODE},
    },
};
use std::sync::Arc;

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

async fn workflow_of(pool: &sqlx::PgPool, company: CompanyId, run: RunId) -> WorkflowId {
    let wf: Uuid = sqlx::query_scalar(
        "SELECT workflow_id FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    WorkflowId::new(wf)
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
async fn layer_skill_classifier_and_decision_step_4kib_cap_and_isolation() {
    for is_decide in [false, true] {
        let setup = Box::pin(agent_setup_source(
            "http://127.0.0.1:1",
            None,
            false,
            move |source, _| {
                if is_decide {
                    source["steps"]["start"] = json!({"type":"decision.agent","with":{
                        "agent":{"literal":"assistant"},
                        "context":{"literal":{"draft":"Thanks."}},
                        "data_schema":{"literal":{"type":"string","maxLength":128}}},
                        "routes":{"choices":{"approve":"$end","revise":"$end"}}});
                } else {
                    source["steps"]["start"] = json!({"type":"ai.classify","with":{
                        "agent":{"literal":"assistant"},
                        "context":{"literal":{"message":"I was charged twice"}},
                        "output_schema":{"literal":{"type":"string","enum":["billing","sales"]}}},
                        "routes":{"success":"$end"}});
                }
            },
        ))
        .await;
        let p = &setup.fixture.persistence;
        let company = setup.fixture.target.company;
        let owner = owner_of(p.pool(), company).await;
        let root = root_dept(p.pool(), company).await;
        let claim = setup.claim.clone();
        let wf = workflow_of(p.pool(), company, claim.fence.scope.run).await;
        let uc = skill_uc(p);

        // Attach a department skill (must be ignored by model-only step!).
        let dept_skill = uc
            .create_company(
                owner,
                company.as_uuid(),
                Some(root.as_uuid()),
                plain_skill("dept-only", "Dept Only", "DEPT_IGNORED_ON_MODEL_ONLY"),
            )
            .await
            .unwrap();
        uc.attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Department {
                department_id: root.as_uuid(),
            },
            dept_skill.id,
        )
        .await
        .unwrap();

        // Attach a 4000-byte step skill (fits under 4096).
        let s1 = uc
            .create_company(
                owner,
                company.as_uuid(),
                Some(root.as_uuid()),
                plain_skill("step-4000", "Step 4000", &"x".repeat(4000)),
            )
            .await
            .unwrap();
        uc.attach_layer_skill(
            owner,
            company.as_uuid(),
            LayerSkillTarget::Step {
                workflow_id: wf.as_uuid(),
                step_key: "start".into(),
            },
            s1.id,
        )
        .await
        .unwrap();

        // Attaching another 97-byte skill pushes total to 4097 -> refused with `skill.too_large_for_step`!
        let s_overflow = uc
            .create_company(
                owner,
                company.as_uuid(),
                Some(root.as_uuid()),
                plain_skill("step-97", "Step 97", &"y".repeat(97)),
            )
            .await
            .unwrap();
        let attach_err = uc
            .attach_layer_skill(
                owner,
                company.as_uuid(),
                LayerSkillTarget::Step {
                    workflow_id: wf.as_uuid(),
                    step_key: "start".into(),
                },
                s_overflow.id,
            )
            .await
            .unwrap_err();
        assert!(
            attach_err.to_string().contains(TOO_LARGE_FOR_STEP_CODE),
            "expected {TOO_LARGE_FOR_STEP_CODE} on attach, got {attach_err}"
        );

        // Editing `s1` to 4097 bytes is also refused with `skill.too_large_for_step`!
        let edit_err = uc
            .update_company(
                owner,
                company.as_uuid(),
                s1.id,
                s1.current_revision_id,
                plain_skill(
                    "step-4000",
                    "Step 4000",
                    &"x".repeat(MAX_MODEL_ONLY_STEP_SKILL_BYTES + 1),
                ),
            )
            .await
            .unwrap_err();
        assert!(
            edit_err.to_string().contains(TOO_LARGE_FOR_STEP_CODE),
            "expected {TOO_LARGE_FOR_STEP_CODE} on revision edit, got {edit_err}"
        );

        // Exact 4096 bytes succeeds and prepares inline with zero tools and no dept skill!
        let s1_exact = uc
            .update_company(
                owner,
                company.as_uuid(),
                s1.id,
                s1.current_revision_id,
                plain_skill(
                    "step-4000",
                    "Step 4000",
                    &"x".repeat(MAX_MODEL_ONLY_STEP_SKILL_BYTES),
                ),
            )
            .await
            .unwrap();
        let policy = LeasePolicy::new(std::time::Duration::from_secs(60)).unwrap();
        let AgentPreparationResult::Ready(launch) = p.prepare_agent(&claim, policy).await.unwrap()
        else {
            panic!("expected Ready");
        };
        assert_eq!(launch.prepared.skills().mode, SkillRenderMode::Inline);
        assert!(
            launch.prepared.tools().is_empty(),
            "model-only step has no tools"
        );
        assert_eq!(launch.prepared.skills().items.len(), 1);
        assert_eq!(launch.prepared.skills().items[0].layer, SkillLayer::Step);
        assert_eq!(
            launch.prepared.skills().items[0].revision_id,
            s1_exact.current_revision_id
        );
        assert!(
            launch
                .prepared
                .preamble()
                .contains("Skill step-4000 (step):")
        );
        assert!(
            !launch
                .prepared
                .preamble()
                .contains("DEPT_IGNORED_ON_MODEL_ONLY"),
            "department skills must not reach classifier/decision steps"
        );
    }
}

/// Proves `FBL-P04-R1-F1`: two concurrent `update_company` transactions expanding distinct step
/// skills attached to the same `ai.classify` step serialize via `companies FOR NO KEY UPDATE`,
/// so at most one commits and the combined step skill bytes never exceed 4 KiB.
#[tokio::test]
async fn layer_skill_concurrent_step_skill_edits_serialize_against_4kib_write_skew() {
    let setup = Box::pin(agent_setup_source(
        "http://127.0.0.1:1",
        None,
        false,
        |source, _| {
            source["steps"]["start"] = json!({"type":"ai.classify","with":{
                "agent":{"literal":"assistant"},
                "context":{"literal":{"message":"I was charged twice"}},
                "output_schema":{"literal":{"type":"string","enum":["billing","sales"]}}},
                "routes":{"success":"$end"}});
        },
    ))
    .await;
    let p = &setup.fixture.persistence;
    let pool = p.pool();
    let company = setup.fixture.target.company;
    let owner = owner_of(pool, company).await;
    let root = root_dept(pool, company).await;
    let claim = setup.claim.clone();
    let workflow_id = workflow_of(pool, company, claim.fence.scope.run).await;
    let step_key = claim.activation.step.as_str().to_owned();
    let uc = skill_uc(p);

    // S1 = 2500 B, S2 = 1000 B (combined 3500 <= 4096 B).
    let s1 = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("skew-a", "Skew A", &"a".repeat(2500)),
        )
        .await
        .unwrap();
    let s2 = uc
        .create_company(
            owner,
            company.as_uuid(),
            Some(root.as_uuid()),
            plain_skill("skew-b", "Skew B", &"b".repeat(1000)),
        )
        .await
        .unwrap();
    let target = LayerSkillTarget::Step {
        workflow_id: workflow_id.as_uuid(),
        step_key: step_key.clone(),
    };
    uc.attach_layer_skill(owner, company.as_uuid(), target.clone(), s1.id)
        .await
        .unwrap();
    uc.attach_layer_skill(owner, company.as_uuid(), target.clone(), s2.id)
        .await
        .unwrap();

    // Concurrently expand S1 -> 3000 B and S2 -> 1500 B (combined 4500 > 4096 B).
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let (uc1, uc2) = (skill_uc(p), skill_uc(p));
    let (b1, b2) = (barrier.clone(), barrier);
    let (r1, r2) = tokio::join!(
        async move {
            b1.wait().await;
            uc1.update_company(
                owner,
                company.as_uuid(),
                s1.id,
                s1.current_revision_id,
                plain_skill("skew-a", "Skew A", &"a".repeat(3000)),
            )
            .await
        },
        async move {
            b2.wait().await;
            uc2.update_company(
                owner,
                company.as_uuid(),
                s2.id,
                s2.current_revision_id,
                plain_skill("skew-b", "Skew B", &"b".repeat(1500)),
            )
            .await
        },
    );
    let (ok_count, err_msg) = match (r1, r2) {
        (Ok(_), Err(e)) | (Err(e), Ok(_)) => (1, e.to_string()),
        (Ok(_), Ok(_)) => panic!("4 KiB write skew: both concurrent edits committed!"),
        (Err(e1), Err(e2)) => panic!("unexpected double error: {e1} / {e2}"),
    };
    assert_eq!(ok_count, 1);
    assert!(
        err_msg.contains(TOO_LARGE_FOR_STEP_CODE),
        "loser must fail with {TOO_LARGE_FOR_STEP_CODE}, got {err_msg}"
    );
    // Resulting step preparation must still succeed and obey the 4 KiB invariant.
    let policy = LeasePolicy::new(std::time::Duration::from_secs(60)).unwrap();
    let AgentPreparationResult::Ready(launch) = p.prepare_agent(&claim, policy).await.unwrap()
    else {
        panic!("expected Ready");
    };
    let total_bytes: usize = launch
        .prepared
        .skills()
        .items
        .iter()
        .map(|s| s.instructions.len())
        .sum();
    assert!(total_bytes <= MAX_MODEL_ONLY_STEP_SKILL_BYTES);
}
