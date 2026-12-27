use super::*;
use crate::adapters::http::routes::workflows::ui::authoring;
use crate::domain::workflow::CompanyId;

#[tokio::test]
async fn an_edited_draft_changes_preview_while_the_run_map_stays_pinned() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let mut source = example("data.map", workflow);
    let version = f.published(workflow, "Pinned map", &source).await;
    let channel = f.channel("Private triage", "private-triage", true).await;
    let binding = f
        .bound(
            version,
            RelatedAssociation::Channel(RelatedChannelId::new(channel)),
        )
        .await;
    let run = f.start(binding, json!({})).await;
    f.run_until_done(&[run]).await;

    let before = f.pane(f.owner, run).await.unwrap();
    assert!(before.contains("<title>start (data.map)</title>"));
    let current = f
        .engine
        .reads()
        .definition(CompanyId::new(f.company), WorkflowId::new(workflow))
        .await
        .unwrap()
        .unwrap();
    source["entry"] = json!("edited");
    source["steps"] = json!({ "edited": source["steps"]["start"] });
    let Html(preview) = authoring::save_for_fixture(
        f.ui(f.owner),
        Path(workflow),
        Query(authoring::CompanyQuery {
            company_id: f.company,
        }),
        form(&[
            ("expected_revision", &current.summary.revision.to_string()),
            ("title", "Pinned map"),
            ("description", ""),
            ("source", &source.to_string()),
            ("intent", "validate"),
        ]),
    )
    .await
    .unwrap();
    assert!(
        preview.contains("<title>edited (data.map)</title>"),
        "{preview}"
    );
    assert!(!preview.contains("<title>start (data.map)</title>"));
    let while_editing = f.body(f.owner, run).await;
    assert!(while_editing.contains("<title>start (data.map)</title>"));
    assert!(!while_editing.contains("<title>edited (data.map)</title>"));

    let draft = f
        .engine
        .reads()
        .definition(CompanyId::new(f.company), WorkflowId::new(workflow))
        .await
        .unwrap()
        .unwrap();
    let (active, _) = publish_draft(
        &f.engine,
        f.company,
        f.actor(),
        workflow,
        PublishRequest {
            expected_revision: draft.summary.revision,
            command_key: "publish-edited-map",
            http: &[],
            mcp: &[],
            practice_moves: &[],
        },
    )
    .await
    .unwrap();
    assert_ne!(active.as_uuid(), version);

    assert_pinned_run_map_access(&f, run).await;
}

async fn assert_pinned_run_map_access(f: &Fixture, run: Uuid) {
    for part in [None, Some(PanePart::Body)] {
        for (ui, query) in [
            (f.ui(f.admin), pane_query(f.company, part)),
            (f.ui(f.stranger), pane_query(f.other, part)),
        ] {
            assert!(matches!(
                pane(ui, Path(run), query).await,
                Err(AppError::NotFound(_))
            ));
        }
    }
    for html in [
        f.pane(f.owner, run).await.unwrap(),
        f.body(f.owner, run).await,
    ] {
        assert!(html.contains("<title>start (data.map)</title>"));
        assert!(!html.contains("<title>edited (data.map)</title>"));
    }
}

#[tokio::test]
async fn a_missing_pinned_bundle_explains_the_absent_map_and_keeps_run_history() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let mut source = example("data.map", workflow);
    source["steps"]["start"]["with"]["value"]["literal"] = json!("retained-output");
    let version = f.published(workflow, "Missing map", &source).await;
    let binding = f.bound(version, RelatedAssociation::Company).await;
    let run = f.start(binding, json!({})).await;
    f.run_until_done(&[run]).await;
    assert_eq!(f.state(run).await.0, "succeeded");

    // Simulate a missing pinned row in this test's own database. The live schema guards it.
    let mut transaction = f.persistence.pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *transaction)
        .await
        .unwrap();
    let changed = sqlx::query("DELETE FROM workflow_bundles AS bundle USING workflow_runs AS run WHERE run.company_id = $1 AND run.id = $2 AND bundle.company_id = run.company_id AND bundle.digest = run.bundle_digest")
        .bind(f.company)
        .bind(run)
        .execute(&mut *transaction)
        .await
        .unwrap();
    assert_eq!(changed.rows_affected(), 1);
    transaction.commit().await.unwrap();

    let view = f.ui(f.owner).visible_run(f.company, run).await.unwrap();
    let execution = view.detail.executions[0].execution;
    for html in [
        f.pane(f.owner, run).await.unwrap(),
        f.body(f.owner, run).await,
    ] {
        assert!(html.contains("The workflow map is unavailable because this run's saved workflow bundle is missing."), "{html}");
        assert!(html.contains("Timeline"));
        assert!(html.contains("start</span> · activation 1 · finished"));
        assert!(html.contains(&format!("/ui/workflow-runs/{run}/steps/{execution}")));
        assert!(!html.contains("<title>start (data.map)</title>"));
    }
    let details = step(f.ui(f.owner), Path((run, execution)), step_query(f.company))
        .await
        .unwrap()
        .0;
    assert!(
        details.contains("Output") && details.contains("retained-output"),
        "{details}"
    );
}

#[tokio::test]
async fn a_failed_step_inside_a_collapsed_stage_can_be_revealed_from_the_run_map() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let mut source = example("data.map", workflow);
    let prototype = source["steps"]["start"].clone();
    let mut steps = serde_json::Map::new();
    for index in 0..7 {
        let mut step = prototype.clone();
        let next = if index == 6 {
            "$end".to_owned()
        } else {
            format!("step-{}", index + 1)
        };
        step["routes"] = json!({"success": next});
        if index == 2 {
            step["with"]["value"] = json!({"ref": "/input/value"});
            step["with"]["output_schema"] = json!({"literal": {"type": "integer"}});
        }
        steps.insert(format!("step-{index}"), step);
    }
    source["entry"] = json!("step-0");
    source["steps"] = Value::Object(steps);
    source["input_schema"] =
        json!({"type": "object", "properties": {"value": {}}, "required": ["value"]});
    let version = f.published(workflow, "Staged failure", &source).await;
    let binding = f.bound(version, RelatedAssociation::Company).await;
    let run = f.start(binding, json!({"value": "wrong type"})).await;
    f.run_until_done(&[run]).await;
    assert_eq!(f.state(run).await.0, "failed");
    let html = f.pane(f.owner, run).await.unwrap();
    assert!(html.contains(r#"<details data-workflow-stage="step-0" data-workflow-disclosure>"#));
    assert!(
        html.contains(r#"data-workflow-reveal="step-2">failed · Reveal"#),
        "{html}"
    );
    assert!(!html.contains(r#"data-workflow-reveal="step-1""#));
    assert!(!html.contains(r#"data-workflow-reveal="step-3""#));
    assert!(html.contains(r#"data-workflow-route="traversed"><span class="font-mono">success</span> → <span class="font-mono">step-2</span>"#));
}
