use super::*;
use crate::application::workflow::decisions::*;
use crate::domain::workflow::{CompanyId, ExecutionId, RunId, StepId, VersionId};
use serde_json::json;

fn view() -> DecisionView {
    DecisionView {
        payload_restricted: false,
        subject: DecisionSubject::Business,
        context: DecisionContext {
            company: CompanyId::new(Uuid::new_v4()),
            workflow_title: "Review <draft>".into(),
            version: VersionId::new(Uuid::new_v4()),
            channel: None,
            thread: None,
            trigger_message: None,
            inspect_run: true,
        },
        data_schema: Some(
            json!({"type":"object","properties":{"body":{"type":"string","maxLength":32}},"required":["body"],"additionalProperties":false}),
        ),
        feedback_required: vec!["revise".into()],
        can_submit: true,
        history: vec![],
        history_truncated: false,
        decision: DecisionId(Uuid::new_v4()),
        run: RunId::new(Uuid::new_v4()),
        execution: ExecutionId::new(Uuid::new_v4()),
        step: StepId::parse("review").unwrap(),
        revision: 1,
        artifact_digest: "digest".into(),
        proposal: json!({"body":"Initial draft"}),
        deadline: chrono::Utc::now() + chrono::Duration::hours(1),
        state: "waiting".into(),
        reviewer_labels: Vec::new(),
        reviewers: vec![],
        choices: vec!["accept".into(), "revise".into()],
        submission: None,
        comments: vec![],
    }
}

#[test]
fn decision_data_forms_preserve_raw_errors_and_protected_requests_are_immutable() {
    let mut view = view();
    view.context.channel = Some(Uuid::new_v4());
    view.context.thread = Some(Uuid::new_v4());
    let message = Uuid::new_v4();
    view.context.trigger_message = Some(message);
    let linked = workflow_decision_section(&view, None, None, None);
    assert!(linked.contains("href=\"/ui/message?"));
    assert!(linked.contains(&format!("message_id={message}")));
    let inputs = DecisionFormInputs::Submission(DecisionInputs {
        values: [
            ("data_mode".into(), "json".into()),
            ("data".into(), "{ invalid <script>".into()),
            ("feedback".into(), "Keep\nthis".into()),
        ]
        .into_iter()
        .collect(),
    });
    let page = workflow_decision_section(
        &view,
        None,
        Some(DecisionOutcome::Refused("invalid")),
        Some(&inputs),
    );
    assert!(page.contains("{ invalid &lt;script&gt;"));
    assert!(page.contains("Keep\nthis"));
    assert!(!page.contains("<script>"));
    assert!(page.contains("Review &lt;draft&gt;"));
    for subject in [
        DecisionSubject::ProtectedAction,
        DecisionSubject::TokenAllowance,
    ] {
        view.subject = subject;
        view.proposal = json!({"secret_effect":"immutable <request>"});
        let page = workflow_decision_section(&view, None, None, None);
        assert!(page.contains(subject.label()));
        assert!(page.contains("immutable &lt;request&gt;"));
        assert!(page.contains("name=\"data\" value=\"{}\""));
        assert!(!page.contains("name=\"data:body\""));
    }
    view.can_submit = false;
    let page = workflow_decision_section(&view, None, None, None);
    assert!(!page.contains("/submit\""));
    assert!(page.contains("assigned reviewers"));
}

/// Optional rendered fixtures let the browser exercise the actual server markup with shipped HTMX.
#[test]
fn decision_browser_markup_and_closed_draft_recovery() {
    let view = view();
    let waiting = workflow_decision_page(&view, None);
    assert!(waiting.contains("id=\"decision-shell\""));
    assert!(waiting.contains("hx-sync=\"#decision-shell:queue all\""));
    let mut closed = view.clone();
    closed.state = "completed".into();
    closed.can_submit = false;
    closed.revision = 2;
    closed.submission = Some(DecisionSubmissionView {
        submitted_by: Uuid::new_v4(),
        submitted_at: chrono::Utc::now(),
        choice: "accept".into(),
        feedback: "Accepted".into(),
        data: json!({"body":"Final"}),
    });
    let inputs = DecisionFormInputs::Comment(DecisionInputs {
        values: [("body".into(), "Unposted <comment>".into())]
            .into_iter()
            .collect(),
    });
    let settled = workflow_decision_section(
        &closed,
        None,
        Some(DecisionOutcome::Done("Decision submitted")),
        Some(&inputs),
    );
    assert!(settled.contains("Unposted &lt;comment&gt;"));
    assert!(!settled.contains("<form"));
    if let Some(dir) = std::env::var_os("WORKFLOW_DECISION_BROWSER_FIXTURES") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("waiting.html"), waiting).unwrap();
        std::fs::write(
            dir.join("comment.html"),
            workflow_decision_section(
                &view,
                None,
                Some(DecisionOutcome::Done("Comment posted")),
                None,
            ),
        )
        .unwrap();
        std::fs::write(dir.join("closed.html"), settled).unwrap();
    }
}

#[test]
fn knowledge_view_decision_redaction_never_echoes_proposal_comments_or_form_input() {
    let mut view = view();
    view.proposal = json!({"private-proposal-canary":"secret"});
    view.comments.push(DecisionCommentView {
        sequence: 1,
        author_principal: Uuid::new_v4(),
        body: "private-comment-canary".into(),
        created_at: chrono::Utc::now(),
    });
    view.project(crate::application::knowledge::PayloadVisibility {
        viewer: crate::entities::access_level::AccessLevel::PUBLIC,
        content: crate::entities::access_level::AccessLevel::L5,
    });
    let html = workflow_decision_section(&view, None, None, None);
    assert!(html.contains("Restricted run content"));
    assert!(!html.contains("private-proposal-canary") && !html.contains("private-comment-canary"));
    assert!(!html.contains("<form") && !view.can_submit && view.comments.is_empty());
}

#[test]
fn knowledge_view_history_redaction_keeps_position_and_names_the_restriction() {
    let mut view = view();
    let mut entry = DecisionHistoryEntry {
        payload_restricted: false,
        decision: DecisionId(Uuid::new_v4()),
        run: RunId::new(Uuid::new_v4()),
        step: StepId::parse("earlier").unwrap(),
        round: Some(1),
        artifact_digest: "private-digest-canary".into(),
        subject: DecisionSubject::Business,
        state: "completed".into(),
        choice: Some("private-choice-canary".into()),
        feedback: Some("private-feedback-canary".into()),
        created_at: chrono::Utc::now(),
    };
    entry.redact_payload();
    view.history.push(entry);
    let html = workflow_decision_section(&view, None, None, None);
    assert!(html.contains("Restricted run content") && html.contains("earlier"));
    for secret in [
        "private-digest-canary",
        "private-choice-canary",
        "private-feedback-canary",
    ] {
        assert!(!html.contains(secret));
    }
    assert_eq!(view.history.len(), 1);
}

mod blueprint_plan {
    use super::*;
    use crate::application::workflow::provisioning::blueprint_review::{
        BlueprintReview, ReviewedOperation, ReviewedPlan, ReviewedUnit,
    };

    fn approval() -> DecisionView {
        let mut view = view();
        view.subject = DecisionSubject::ProtectedAction;
        view.data_schema = None;
        view.feedback_required = vec!["reject".into()];
        view.choices = vec!["approve".into(), "reject".into()];
        view.proposal = json!({"operation": "apply_blueprint"});
        view
    }

    fn operation(op: &str, permitted: bool, notes: &[&str]) -> ReviewedOperation {
        ReviewedOperation {
            op: op.into(),
            detail: json!({"slug": format!("{op}-<x>")}),
            permitted,
            notes: notes.iter().map(|note| (*note).to_owned()).collect(),
        }
    }

    fn plan(current: &str, units: Vec<ReviewedUnit>) -> BlueprintReview {
        let not_permitted = units
            .iter()
            .flat_map(|unit| &unit.operations)
            .filter(|operation| !operation.permitted)
            .count();
        BlueprintReview::Plan(ReviewedPlan {
            proposed_digest: "a".repeat(64),
            current_digest: Some(current.into()),
            units,
            refusals: Vec::new(),
            not_permitted,
            omitted: 0,
        })
    }

    fn approve_disabled(html: &str) -> bool {
        html.contains(r#"value="approve" class="btn btn-outline" disabled>"#)
    }

    /// 05C.3: operations grouped by unit, with tool grants, budgets, the agents an archive
    /// affects and run-as identities called out; a current plan the reviewer could perform in
    /// full leaves Approve enabled.
    #[test]
    fn blueprint_plan_groups_operations_by_unit_and_calls_out_grants_budgets_archives_run_as() {
        let review = plan(
            &"a".repeat(64),
            vec![
                ReviewedUnit {
                    unit: "ops".into(),
                    operations: vec![
                        operation("create_agent", true, &["Grants tools: read_unit_blueprint"]),
                        operation("set_budget", true, &["Budget (monthly): none → 500"]),
                    ],
                },
                ReviewedUnit {
                    unit: "old-<team>".into(),
                    operations: vec![
                        operation(
                            "archive_unit",
                            true,
                            &["Archives the unit; affects agents: Helper, Writer"],
                        ),
                        operation("create_binding", true, &["Runs as the approving person"]),
                    ],
                },
            ],
        );
        let html = workflow_decision_section(&approval(), Some(&review), None, None);
        let ops = html.find("Unit ops").unwrap();
        let old = html.find("Unit old-&lt;team&gt;").unwrap();
        assert!(ops < html.find("create_agent").unwrap() && html.find("set_budget").unwrap() < old);
        assert!(old < html.find("archive_unit").unwrap());
        for note in [
            "Grants tools: read_unit_blueprint",
            "Budget (monthly): none → 500",
            "Archives the unit; affects agents: Helper, Writer",
            "Runs as the approving person",
        ] {
            assert!(html.contains(note), "{note}");
        }
        assert!(html.contains("create_agent-&lt;x&gt;") && !html.contains("<x>"));
        assert!(!html.contains("stale") && !html.contains("Not permitted for you"));
        assert!(!approve_disabled(&html));
        assert!(html.contains(r#"value="reject" class="btn btn-outline">"#));
    }

    /// 05C.3: an operation the reviewer could not perform is marked, and Approve is disabled;
    /// Reject stays available.
    #[test]
    fn blueprint_plan_not_permitted_disables_approve() {
        let review = plan(
            &"a".repeat(64),
            vec![ReviewedUnit {
                unit: "ops".into(),
                operations: vec![
                    operation("update_unit", true, &[]),
                    operation("assign_role", false, &[]),
                ],
            }],
        );
        let html = workflow_decision_section(&approval(), Some(&review), None, None);
        assert_eq!(html.matches("Not permitted for you").count(), 1);
        assert!(html.contains(r#"data-op="assign_role" data-permitted="false""#));
        assert!(html.contains("You could not perform 1 of these operations"));
        assert!(approve_disabled(&html));
        assert!(html.contains(r#"value="reject" class="btn btn-outline">"#));
    }

    /// 05C.3: a plan whose digest moved since the proposal, a refused plan, and a plan that
    /// cannot be computed for this reviewer each say so and disable Approve.
    #[test]
    fn blueprint_plan_stale_or_unavailable_disables_approve() {
        let moved = plan(&"b".repeat(64), Vec::new());
        let html = workflow_decision_section(&approval(), Some(&moved), None, None);
        assert!(html.contains("This plan is stale") && html.contains(&"b".repeat(64)));
        assert!(approve_disabled(&html));

        let refused = BlueprintReview::Plan(ReviewedPlan {
            proposed_digest: "a".repeat(64),
            current_digest: None,
            units: Vec::new(),
            refusals: vec![json!({"code": "blueprint.conflict", "path": "/unit"})],
            not_permitted: 0,
            omitted: 0,
        });
        let html = workflow_decision_section(&approval(), Some(&refused), None, None);
        assert!(html.contains("This plan is stale") && html.contains("blueprint.conflict"));
        assert!(approve_disabled(&html));

        let unavailable = BlueprintReview::Unavailable {
            code: "blueprint.outside_run_unit".into(),
            message: "This run has no unit of its own".into(),
        };
        let html = workflow_decision_section(&approval(), Some(&unavailable), None, None);
        assert!(html.contains("cannot be computed for you (blueprint.outside_run_unit)"));
        assert!(approve_disabled(&html));
    }

    /// Without a blueprint review (any other protected action), Approve is as before; a settled
    /// decision shows no plan.
    #[test]
    fn blueprint_plan_absent_or_settled_leaves_the_page_as_before() {
        let html = workflow_decision_section(&approval(), None, None, None);
        assert!(!html.contains("blueprint-plan") && !approve_disabled(&html));
        let mut settled = approval();
        settled.state = "completed".into();
        let review = plan(&"b".repeat(64), Vec::new());
        let html = workflow_decision_section(&settled, Some(&review), None, None);
        assert!(!html.contains("blueprint-plan"));
    }

    /// B3-R1-F2: the review is computed only for an open protected action whose payload the
    /// viewer may read; a restricted viewer's page shows no plan even if one is passed.
    #[test]
    fn blueprint_plan_gate_is_open_protected_actions_the_viewer_may_read() {
        let open = approval();
        assert!(shows_blueprint_review(&open));
        let mut business = approval();
        business.subject = DecisionSubject::Business;
        assert!(!shows_blueprint_review(&business));
        let mut settled = approval();
        settled.state = "completed".into();
        assert!(!shows_blueprint_review(&settled));
        let mut restricted = approval();
        restricted.project(crate::application::knowledge::PayloadVisibility {
            viewer: crate::entities::access_level::AccessLevel::PUBLIC,
            content: crate::entities::access_level::AccessLevel::L5,
        });
        assert!(!shows_blueprint_review(&restricted));
        let review = plan(&"a".repeat(64), Vec::new());
        let html = workflow_decision_section(&restricted, Some(&review), None, None);
        assert!(!html.contains("blueprint-plan") && html.contains("Restricted run content"));
        let html = workflow_decision_section(&business, Some(&review), None, None);
        assert!(!html.contains("blueprint-plan"));
    }
}
