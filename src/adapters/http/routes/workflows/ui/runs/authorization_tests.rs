//! Reconciliation and execution reads with real inaccessible identities.
use super::*;

#[tokio::test]
async fn pinned_rule_details_follow_current_run_payload_clearance() {
    use crate::adapters::persistence::workflow::knowledge::raise_content_level_on;
    use crate::domain::workflow::CompanyId;
    use crate::entities::access_level::AccessLevel;

    let Some(f) = Fixture::new().await else {
        return;
    };
    let workflow = Uuid::new_v4();
    let mut source = example("decision.rule", workflow);
    source["input_schema"] = json!({
        "type": "object",
        "properties": {"renewal_seconds": {"type": "number"}, "marker": {"type": "string"}},
        "required": ["renewal_seconds", "marker"],
        "additionalProperties": false
    });
    source["steps"]["start"]["rule"] = json!({
        "cases": [
            {"when": {"ge": [{"ref": "/input/renewal_seconds"}, {"literal": 987654.321}]}, "choice": "continue"},
            {"when": {"eq": [{"ref": "/input/marker"}, {"literal": "private-rule-literal"}]}, "choice": "revise"}
        ],
        "default": "revise"
    });
    let version = f.published(workflow, "Rule clearance", &source).await;
    let binding = f.bound(version, RelatedAssociation::Company).await;
    let run = f
        .start(
            binding,
            json!({"renewal_seconds": 987655, "marker": "ordinary"}),
        )
        .await;
    assert_eq!(f.state(run).await.0, "queued");

    let detail = "Input · renewal_seconds is at least 987654.321";
    let before = f.pane(f.admin, run).await.unwrap();
    assert!(before.contains(detail));
    assert!(!before.contains("private-rule-literal"));

    // Both readers can open the run. Raise its classification before starting the
    // workers, while the run can still accumulate classified content.
    let mut tx = f.persistence.pool().begin().await.unwrap();
    raise_content_level_on(
        &mut tx,
        CompanyId::new(f.company),
        RunId::new(run),
        AccessLevel::L1,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    f.run_until_done(&[run]).await;
    assert_eq!(f.state(run).await.0, "succeeded");
    for (reader, shows_details) in [(f.owner, true), (f.admin, false)] {
        for html in [
            f.pane(reader, run).await.unwrap(),
            f.body(reader, run).await,
        ] {
            assert!(html.contains("Check conditions"));
            assert!(html.contains(r#"<details open class="text-sm" data-workflow-disclosure data-run-disclosure="outline">"#));
            for choice in ["continue", "revise"] {
                assert!(html.contains(&format!(
                    r#"<span class="font-mono">{choice}</span> → <span class="font-mono">$end</span>"#
                )));
            }
            assert_eq!(html.contains(detail), shows_details, "{html}");
            assert_eq!(html.contains("987654.321"), shows_details, "{html}");
            assert!(!html.contains("private-rule-literal"));
            assert_eq!(
                html.contains(r#"data-workflow-route="traversed""#),
                shows_details,
                "{html}"
            );
            assert_eq!(
                html.contains(r#"data-workflow-route="bypassed""#),
                shows_details,
                "{html}"
            );
            assert_eq!(html.contains("Restricted run content"), !shows_details);
        }
    }
}

/// Valid action/execution identities remain inaccessible through foreign company paths and a
/// private channel. The owner then uses the very same fields successfully as a positive control.
#[tokio::test]
async fn reconciliation_and_step_refuse_foreign_and_hidden_channel_identities() {
    use crate::adapters::persistence::workflow::reconciliation_fixture::{
        HttpForm, uncertain_http,
    };
    for kind in [HttpForm::Slot, HttpForm::PrivateChannelSlot] {
        let action = uncertain_http(kind).await;
        let engine: Engine =
            crate::infra::workflow::WorkflowEngine::for_tests(action.persistence.clone())
                .services();
        let owner_ui = || ui_over(&action.persistence, &engine, action.owner);
        let shown = text(
            pane(
                owner_ui(),
                Path(action.run),
                pane_query(action.company, None),
            )
            .await,
        )
        .await
        .unwrap();
        let fields = [
            "execution_id",
            "invocation_id",
            "argument_digest",
            "marker_id",
            "target",
            "expected_revision",
            "command_key",
        ]
        .map(|name| (name, field_value(&shown, name)));
        let mut submitted: Vec<(&str, &str)> = fields
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        submitted.push(("note", "No confirmation from vendor yet."));
        let (stranger, other) = owner_and_company(&action.persistence, "Foreign annotation").await;
        // A unit lead manages configuration, not the company-wide run views (Plan06 U4).
        let lead = teammate(&action.persistence, action.company, "member").await;
        let principal: Uuid = sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
        )
        .bind(action.company)
        .bind(lead)
        .fetch_one(action.persistence.pool())
        .await
        .unwrap();
        crate::adapters::persistence::test_support::department_use_cases(&action.persistence)
            .create_department(
                action.owner,
                action.company,
                crate::application::ports::department::DepartmentWrite {
                    name: "Led".into(),
                    slug: "led".into(),
                    ..Default::default()
                },
                Some(crate::entities::transport::PrincipalId::new(principal)),
            )
            .await
            .unwrap();
        let mut denied = vec![
            (stranger, other),
            (stranger, action.company),
            (lead, action.company),
        ];
        if matches!(kind, HttpForm::PrivateChannelSlot) {
            denied.push((
                teammate(&action.persistence, action.company, "admin").await,
                action.company,
            ));
        }
        for (viewer, company_id) in denied {
            let ui = || ui_over(&action.persistence, &engine, viewer);
            let refused = reconcile(
                ui(),
                Path(action.run),
                Query(CompanyQuery { company_id }),
                form(&submitted),
            )
            .await;
            assert!(
                matches!(refused, Err(WorkflowError::App(AppError::NotFound(_)))),
                "{refused:?}"
            );
            let refused = step(
                ui(),
                Path((action.run, action.execution)),
                Query(StepQuery {
                    company_id,
                    gmail_after: None,
                    calendar_after: None,
                }),
            )
            .await;
            assert!(matches!(refused, Err(AppError::NotFound(_))), "{refused:?}");
        }
        let count = || async {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workflow_action_evidence WHERE company_id = $1 AND run_id = $2")
                .bind(action.company).bind(action.run).fetch_one(action.persistence.pool()).await.unwrap()
        };
        assert_eq!(count().await, 0);
        let accepted = reconcile(
            owner_ui(),
            Path(action.run),
            Query(CompanyQuery {
                company_id: action.company,
            }),
            form(&submitted),
        )
        .await
        .unwrap();
        assert!(accepted.0.contains("Recorded:"));
        assert_eq!(count().await, 1);
    }
}
