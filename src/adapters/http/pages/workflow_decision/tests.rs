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
        sandbox_control: false,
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
        teach_options: None,
    }
}

#[test]
fn sandbox_identity_decision_form_has_explicit_standin_and_control_path() {
    let mut view = view();
    view.can_submit = false;
    view.sandbox_control = true;
    let principal = Uuid::new_v4();
    view.reviewer_labels = vec![DecisionReviewer {
        principal,
        label: "Review <lead>".into(),
    }];
    let page = workflow_decision_page(&view, None, None);
    assert!(page.contains("/sandbox-submit"));
    assert!(page.contains(&format!(r#"value="{principal}">Review &lt;lead&gt;"#)));
    assert!(page.contains("Simulate the decision as"));
    assert!(page.contains(r#"name="content_level""#));
    view.payload_restricted = true;
    assert!(!workflow_decision_page(&view, None, None).contains("/sandbox-submit"));
}

#[test]
fn decision_data_forms_preserve_raw_errors_and_protected_requests_are_immutable() {
    let mut view = view();
    view.context.channel = Some(Uuid::new_v4());
    view.context.thread = Some(Uuid::new_v4());
    let message = Uuid::new_v4();
    view.context.trigger_message = Some(message);
    let linked = workflow_decision_section(&view, None, None, None, None);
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
        let page = workflow_decision_section(&view, None, None, None, None);
        assert!(page.contains(subject.label()));
        assert!(page.contains("immutable &lt;request&gt;"));
        assert!(page.contains("name=\"data\" value=\"{}\""));
        assert!(!page.contains("name=\"data:body\""));
    }
    view.can_submit = false;
    let page = workflow_decision_section(&view, None, None, None, None);
    assert!(!page.contains("/submit\""));
    assert!(page.contains("assigned reviewers"));
}

/// Optional rendered fixtures let the browser exercise the actual server markup with shipped HTMX.
#[test]
fn decision_browser_markup_and_closed_draft_recovery() {
    let view = view();
    let waiting = workflow_decision_page(&view, None, None);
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
                None,
                Some(DecisionOutcome::Done("Comment posted")),
                None,
            ),
        )
        .unwrap();
        std::fs::write(dir.join("closed.html"), settled).unwrap();
        let mut teach_view = view.clone();
        teach_view.teach_options = Some(DecisionTeachOptions {
            model_steps: vec![
                DecisionModelStepOption {
                    step_key: "triage".into(),
                    step_type: "ai.classify".into(),
                    labels: vec!["billing".into(), "support".into()],
                },
                DecisionModelStepOption {
                    step_key: "draft".into(),
                    step_type: "agent.run".into(),
                    labels: vec![],
                },
            ],
        });
        std::fs::write(
            dir.join("teach-waiting.html"),
            workflow_decision_page(&teach_view, None, None),
        )
        .unwrap();
        let (lr_decision, lr_projection) = learning_review_fixture();
        std::fs::write(
            dir.join("learning-review.html"),
            workflow_decision_page(&lr_decision, None, Some(&lr_projection)),
        )
        .unwrap();
        let bp_fixtures = blueprint_plan::procedure_browser_fixtures();
        for (name, html) in bp_fixtures {
            std::fs::write(dir.join(format!("{name}.html")), html).unwrap();
        }
    }
}

fn learning_review_fixture() -> (
    DecisionView,
    crate::application::workflow::learning_steps::LearningReviewView,
) {
    use crate::application::workflow::learning_steps::{
        LearningReviewItem, LearningReviewSource, LearningReviewView, LearningScopeChoice,
    };
    let dept_id = Uuid::new_v4();
    let desk_id = Uuid::new_v4();
    let mut v = view();
    v.choices = vec!["approve".into(), "reject".into()];
    v.feedback_required = vec![];
    v.proposal = json!({
        "kind": "learning_review",
        "department_id": dept_id.to_string(),
        "department_name": "Support",
        "items": [],
        "notes": ["Step triage should ask for the order number."]
    });
    let lr = LearningReviewView {
        dismissals: vec![],
        refusals: vec![],
        department_name: "Support".into(),
        notes: vec![
            crate::application::workflow::learning_steps::LearningReviewNote {
                index: 0,
                text: "Step triage should ask for the order number.".into(),
                workflow_id: None,
                step_key: None,
                open_draft_href: None,
            },
        ],
        scope_choices: vec![
            LearningScopeChoice {
                value: format!("dept:{dept_id}"),
                label: "Department: Support".into(),
                is_step: false,
            },
            LearningScopeChoice {
                value: format!("desk:{desk_id}"),
                label: "Desk: Support Intake".into(),
                is_step: false,
            },
        ],
        items: vec![LearningReviewItem {
            index: 0,
            op: "add".into(),
            kind: "rule".into(),
            scope_value: format!("desk:{desk_id}"),
            scope_label: "Desk: Support Intake".into(),
            scope_editable: true,
            target: None,
            current_text: None,
            text: "Confirm the order number before checking shipping.".into(),
            label: None,
            level: 0,
            max_source_level: 0,
            content_exact: true,
            external: true,
            reason: None,
            rationale: "Repeated customer ticket corrections.".into(),
            sources: vec![LearningReviewSource::Restricted],
            runs_with: None,
            runs_with_feedback: None,
            idle: false,
        }],
        folds: Vec::new(),
    };
    (v, lr)
}

#[test]
fn learning_pass_decision_review_view_renders_items_outsider_restricted_sources_and_approve_gate() {
    let (lr_decision, mut lr_projection) = learning_review_fixture();
    assert!(shows_learning_review(&lr_decision));
    let html = workflow_decision_section(&lr_decision, None, Some(&lr_projection), None, None);
    assert!(html.contains("id=\"learning-review-header\""));
    assert!(html.contains("Outsider-influenced pass"));
    assert!(html.contains("source restricted"));
    assert!(html.contains("Step triage should ask for the order number."));
    assert!(
        !html.contains("Reviewed artifact"),
        "raw proposal pre must be replaced"
    );
    assert!(
        !html.contains(r#"value="approve" class="btn btn-outline" disabled"#),
        "valid item keeps Approve enabled"
    );

    // Invalid empty text disables Approve on initial render while Reject stays enabled.
    lr_projection.items[0].text = "".into();
    let invalid_html =
        workflow_decision_section(&lr_decision, None, Some(&lr_projection), None, None);
    assert!(invalid_html.contains(r#"value="approve" class="btn btn-outline" disabled"#));
    assert!(!invalid_html.contains(r#"value="reject" class="btn btn-outline" disabled"#));

    // Edit op locks scope (no <select name="lr:0:scope">).
    lr_projection.items[0].op = "edit".into();
    lr_projection.items[0].scope_editable = false;
    lr_projection.items[0].current_text = Some("Old wording.".into());
    lr_projection.items[0].text = "Updated wording.".into();
    let edit_html = workflow_decision_section(&lr_decision, None, Some(&lr_projection), None, None);
    assert!(edit_html.contains("Old wording."));
    assert!(edit_html.contains("(fixed for edit)"));
    assert!(!edit_html.contains(r#"<select id="lr-scope-0""#));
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
    let html = workflow_decision_section(&view, None, None, None, None);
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
    let html = workflow_decision_section(&view, None, None, None, None);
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
        BlueprintReview, ReviewedOperation, ReviewedPlan, ReviewedProcedure, ReviewedUnit,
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
            procedure: None,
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
        let html = workflow_decision_section(&approval(), Some(&review), None, None, None);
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
        let html = workflow_decision_section(&approval(), Some(&review), None, None, None);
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
        let html = workflow_decision_section(&approval(), Some(&moved), None, None, None);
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
        let html = workflow_decision_section(&approval(), Some(&refused), None, None, None);
        assert!(html.contains("This plan is stale") && html.contains("blueprint.conflict"));
        assert!(approve_disabled(&html));

        let unavailable = BlueprintReview::Unavailable {
            code: "blueprint.outside_run_unit".into(),
            message: "This run has no unit of its own".into(),
        };
        let html = workflow_decision_section(&approval(), Some(&unavailable), None, None, None);
        assert!(html.contains("cannot be computed for you (blueprint.outside_run_unit)"));
        assert!(approve_disabled(&html));
    }

    /// Without a blueprint review (any other protected action), Approve is as before; a settled
    /// decision shows no plan.
    #[test]
    fn blueprint_plan_absent_or_settled_leaves_the_page_as_before() {
        let html = workflow_decision_section(&approval(), None, None, None, None);
        assert!(!html.contains("blueprint-plan") && !approve_disabled(&html));
        let mut settled = approval();
        settled.state = "completed".into();
        let review = plan(&"b".repeat(64), Vec::new());
        let html = workflow_decision_section(&settled, Some(&review), None, None, None);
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
        let html = workflow_decision_section(&restricted, Some(&review), None, None, None);
        assert!(!html.contains("blueprint-plan") && html.contains("Restricted run content"));
        let html = workflow_decision_section(&business, Some(&review), None, None, None);
        assert!(!html.contains("blueprint-plan"));
    }

    pub(super) fn procedure_browser_fixtures() -> Vec<(&'static str, String)> {
        let proc_id = Uuid::from_u128(0x55);
        let v1_yaml =
            "format_version: 1\nentry: charge\nsteps:\n  charge:\n    type: http.request\n";
        let v2_yaml = "format_version: 1\nentry: charge\nsteps:\n  charge:\n    type: http.request\n    with:\n      path: {literal: /v2/charge}\n";
        let create_review = plan(
            &"a".repeat(64),
            vec![ReviewedUnit {
                unit: "billing".into(),
                operations: vec![ReviewedOperation {
                    op: "create_procedure".into(),
                    detail: json!({"id": proc_id}),
                    permitted: true,
                    notes: vec![
                        "Steps: http.request, mcp.call".into(),
                        "HTTP: stripe-eu (L2) → http.request (slot `billing`)".into(),
                        "MCP: hubspot (L1) → lookup_customer (slot `crm`)".into(),
                        "New bindings to this procedure start paused; a desk manager turns them on after the apply".into(),
                    ],
                    procedure: Some(ReviewedProcedure {
                        id: proc_id,
                        title: "Invoice Sync".into(),
                        source: v1_yaml.into(),
                        previous_source: None,
                    }),
                }],
            }],
        );
        let update_review = plan(
            &"a".repeat(64),
            vec![ReviewedUnit {
                unit: "billing".into(),
                operations: vec![
                    ReviewedOperation {
                        op: "update_procedure".into(),
                        detail: json!({"id": proc_id}),
                        permitted: true,
                        notes: vec!["Steps: http.request".into()],
                        procedure: Some(ReviewedProcedure {
                            id: proc_id,
                            title: "Invoice Sync v2".into(),
                            source: v2_yaml.into(),
                            previous_source: Some(v1_yaml.into()),
                        }),
                    },
                    ReviewedOperation {
                        op: "update_binding".into(),
                        detail: json!({"binding": Uuid::from_u128(0x77)}),
                        permitted: true,
                        notes: vec![
                            "Live desk `billing-eu` switches from version 1 to this change on approval".into(),
                        ],
                        procedure: None,
                    },
                ],
            }],
        );
        let too_large_review = BlueprintReview::Plan(ReviewedPlan {
            proposed_digest: "a".repeat(64),
            current_digest: Some("a".repeat(64)),
            units: Vec::new(),
            refusals: Vec::new(),
            not_permitted: 0,
            omitted: 1,
        });
        vec![
            (
                "blueprint-create",
                workflow_decision_page(&approval(), Some(&create_review), None),
            ),
            (
                "blueprint-update",
                workflow_decision_page(&approval(), Some(&update_review), None),
            ),
            (
                "blueprint-too-large",
                workflow_decision_page(&approval(), Some(&too_large_review), None),
            ),
        ]
    }

    /// Batch 03A (`blueprint_procedure_callouts_`): every audit callout (HTTP/MCP + L#, agents,
    /// `channel.call`, `message.send`, `workflow.call`, missing `decision.human` gate warning,
    /// bound resource slots, paused-binding notice, live-desk switch, unchanged-procedure
    /// activation audit) appears in callouts & escaped HTML; full YAML source and update diff
    /// render expanded without `{"bytes": ...}`; Approve disables when a carried procedure cannot
    /// be shown in full; hostile script payloads are strictly escaped.
    #[test]
    fn blueprint_procedure_callouts_render_full_source_diff_escaping_and_approve_gates() {
        use crate::application::blueprint::operation::{
            Authority, BindingChanges, BindingTarget, Change, ChangePlan, LiveDeskSwitch,
            Operation, ProcedureChanges, ProcedureContent, ProcedureVersion,
            ResolvedBindingResource, Step, UnitRef,
        };
        use crate::application::blueprint::plan::Viewer;
        use crate::application::blueprint::preview;
        use crate::application::ports::blueprint::{
            CarriedBundle, CarriedProcedure, DeskCallSummary, DeskCallTarget, HttpConnectionRecord,
            InvokedAgentSummary, McpConnectionRecord, OutboundDestinationKind,
            OutboundMessageSummary, PlanBinding, PlanInputs, PlanProcedure, ProcedureAuditSummary,
            PublishedProcedure, SelectedOperationSummary,
        };
        use crate::application::workflow::provisioning::blueprint_review::{
            MAX_REVIEW_PROCEDURE_BYTES, review,
        };
        use crate::domain::workflow::{ResourceName, TypeName};
        use crate::entities::access_level::AccessLevel;
        use crate::entities::department::DepartmentId;
        use crate::entities::transport::PrincipalId;
        use crate::entities::value_objects::{
            ChannelSlug, DepartmentSlug, HttpConnectionSlug, McpConnectionSlug,
        };
        use std::collections::{BTreeMap, BTreeSet, HashSet};

        let unit_id = DepartmentId::new(Uuid::from_u128(1));
        let proc_id = Uuid::from_u128(10);
        let unchanged_proc_id = Uuid::from_u128(11);
        let binding_id = Uuid::from_u128(20);
        let unchanged_binding_id = Uuid::from_u128(21);
        let http_id = Uuid::from_u128(30);
        let mcp_id = Uuid::from_u128(31);
        let child_wf = Uuid::from_u128(40);
        let run_as = PrincipalId::new(Uuid::from_u128(50));

        let hostile_title = concat!("Sync <script>", "alert('title')</script>");
        let v1_source = "format_version: 1\nentry: step1\n# old line\n";
        let v2_source = concat!(
            "format_version: 1\nentry: step1\n# <script>",
            "alert('yaml')</script>\n# new line\n"
        );

        let audit = ProcedureAuditSummary {
            step_kinds: BTreeSet::from([
                "agent.run".into(),
                "http.request".into(),
                "mcp.call".into(),
                "message.send".into(),
                "workflow.call".into(),
            ]),
            invoked_agents: vec![InvokedAgentSummary {
                slug: "billing-helper".into(),
                step_kinds: BTreeSet::from(["agent.run".into()]),
                uses_tools: true,
                existing: None,
            }],
            outbound_messages: vec![OutboundMessageSummary {
                step_id: "notify".into(),
                kind: "message.send".into(),
                destination_kind: OutboundDestinationKind::Dynamic,
            }],
            desk_calls: vec![DeskCallSummary {
                step_id: "call_legal".into(),
                via_agent: None,
                target: DeskCallTarget::Literal {
                    desk_slug: "legal-review".into(),
                },
            }],
            http_operations: vec![SelectedOperationSummary {
                slot: Some(ResourceName::parse("billing").unwrap()),
                connection_slug: "stripe-eu".into(),
                unit_slug: "billing".into(),
                access_level: AccessLevel::L2,
                operation: TypeName::parse("http.request").unwrap(),
            }],
            mcp_operations: vec![SelectedOperationSummary {
                slot: Some(ResourceName::parse("crm").unwrap()),
                connection_slug: "hubspot".into(),
                unit_slug: "billing".into(),
                access_level: AccessLevel::L1,
                operation: TypeName::parse("lookup_customer").unwrap(),
            }],
            child_workflows: vec![child_wf],
            has_human_gate: false,
            agent_role_steps: Vec::new(),
        };

        let unchanged_audit = ProcedureAuditSummary {
            step_kinds: BTreeSet::from(["http.request".into()]),
            http_operations: vec![SelectedOperationSummary {
                slot: Some(ResourceName::parse("billing").unwrap()),
                connection_slug: "stripe-eu".into(),
                unit_slug: "billing".into(),
                access_level: AccessLevel::L2,
                operation: TypeName::parse("http.request").unwrap(),
            }],
            has_human_gate: false,
            ..Default::default()
        };

        let mut inputs = PlanInputs {
            actor: Some(run_as),
            actor_level: AccessLevel::MAX,
            target: vec![crate::entities::department::Department {
                id: unit_id,
                company_id: Uuid::from_u128(99),
                parent_id: None,
                is_root: true,
                slug: DepartmentSlug::from("billing".to_owned()),
                name: "Billing".into(),
                description: None,
                icon: crate::entities::department::DepartmentIcon::default(),
                kind: crate::entities::department::DepartmentKind::Standing,
                target_date: None,
                charter: None,
                archived: None,
                escalation: None,
                created_by: crate::entities::creation::CreationProvenance::system(),
                created_at: chrono::Utc::now(),
            }],
            units: Vec::new(),
            addresses: Vec::new(),
            desk_learning_modes: Default::default(),
            managed_learning_procedures: Default::default(),
            principals: Vec::new(),
            agents: Vec::new(),
            skills: Vec::new(),
            channels: Vec::new(),
            bindings: vec![PlanBinding {
                desk: Uuid::from_u128(60),
                id: unchanged_binding_id,
                state_revision: 1,
                form: crate::application::ports::blueprint::LiveBindingForm::Procedure,
                active: false,
                version: Uuid::from_u128(61),
                version_number: 1,
                definition: unchanged_proc_id,
                params: json!({}),
                trigger: None,
                run_as,
                resources: BTreeMap::new(),
                escalation: false,
                superseded: false,
            }],
            procedures: vec![
                PlanProcedure {
                    id: proc_id,
                    archived: false,
                    agent_owned: false,
                    revision: 1,
                    published: Some(PublishedProcedure {
                        version: Uuid::from_u128(62),
                        content_hash: "old-hash".into(),
                        title: "Old Title".into(),
                        description: String::new(),
                        source: v1_source.into(),
                        operations: Some(Vec::new()),
                        requirements: Vec::new(),
                        resource_requirements: Vec::new(),
                        audit: Some(audit.clone()),
                    }),
                    unpublished_draft: false,
                    managing_units: vec![unit_id],
                },
                PlanProcedure {
                    id: unchanged_proc_id,
                    archived: false,
                    agent_owned: false,
                    revision: 1,
                    published: Some(PublishedProcedure {
                        version: Uuid::from_u128(61),
                        content_hash: "u-hash".into(),
                        title: "Unchanged Proc".into(),
                        description: String::new(),
                        source: v1_source.into(),
                        operations: Some(Vec::new()),
                        requirements: Vec::new(),
                        resource_requirements: Vec::new(),
                        audit: Some(unchanged_audit),
                    }),
                    unpublished_draft: false,
                    managing_units: vec![unit_id],
                },
            ],
            managers: Vec::new(),
            mcp_connections: vec![McpConnectionRecord {
                id: mcp_id,
                slug: McpConnectionSlug::from("hubspot"),
                unit: unit_id,
                access_level: AccessLevel::L1,
                ready: true,
                operations: Vec::new(),
            }],
            http_connections: vec![HttpConnectionRecord {
                id: http_id,
                slug: HttpConnectionSlug::from("stripe-eu"),
                origin: "https://eu.stripe.example.com".into(),
                unit: unit_id,
                access_level: AccessLevel::L2,
                enabled: true,
                ready: true,
                operations: Vec::new(),
            }],
            http_connection_operations: Vec::new(),
            models: Vec::new(),
            chains: Vec::new(),
            default_models: Vec::new(),
            holders: Vec::new(),
            request_units: Vec::new(),
            carried: vec![CarriedProcedure {
                id: proc_id,
                source: v2_source.into(),
                compiled: Ok(CarriedBundle {
                    step_skill_bytes: Default::default(),
                    requirements: Vec::new(),
                    resource_requirements: Vec::new(),
                    audit: audit.clone(),
                }),
            }],
            schedules: Vec::new(),
            webhooks: Vec::new(),
            watchers: Vec::new(),
            company_webhook_slugs: BTreeMap::new(),
            company_watcher_slugs: BTreeMap::new(),
            allow_agent_procedures: true,
            now: chrono::Utc::now(),
        };

        let digest = "a".repeat(64);
        let viewer = Viewer {
            managed: HashSet::from([unit_id]),
            owner: true,
            company_admin: true,
            principal: Some(run_as),
        };
        let steps = vec![
            Step {
                operation: Operation::UpdateProcedure {
                    procedure: proc_id,
                    revision: 1,
                    version: Uuid::from_u128(62),
                    content_hash: "old-hash".into(),
                    changes: ProcedureChanges {
                        title: Some(Change {
                            from: "Old Title".into(),
                            to: hostile_title.into(),
                        }),
                        description: None,
                        source: Some(Change {
                            from: v1_source.into(),
                            to: v2_source.into(),
                        }),
                        operations: None,
                    },
                },
                authority: Authority::Unit(UnitRef::Existing(unit_id.as_uuid())),
            },
            Step {
                operation: Operation::CreateBinding {
                    desk: crate::application::blueprint::operation::ChannelRef::Existing(
                        Uuid::from_u128(60),
                    ),
                    target: BindingTarget::Procedure {
                        id: proc_id,
                        version: ProcedureVersion::Carried,
                    },
                    active: false,
                    params: json!({}),
                    trigger: None,
                    run_as: None,
                    resources: BTreeMap::from([
                        (
                            ResourceName::parse("billing").unwrap(),
                            ResolvedBindingResource::Http {
                                id: crate::domain::workflow::RuntimeResourceId::new(http_id),
                                slug: HttpConnectionSlug::from("stripe-eu"),
                            },
                        ),
                        (
                            ResourceName::parse("crm").unwrap(),
                            ResolvedBindingResource::Mcp {
                                id: crate::domain::workflow::RuntimeResourceId::new(mcp_id),
                                slug: McpConnectionSlug::from("hubspot"),
                            },
                        ),
                    ]),
                },
                authority: Authority::Unit(UnitRef::Existing(unit_id.as_uuid())),
            },
            Step {
                operation: Operation::UpdateBinding {
                    binding: binding_id,
                    changes: BindingChanges {
                        version: Some(Change {
                            from: ProcedureVersion::Published(Uuid::from_u128(62)),
                            to: ProcedureVersion::Carried,
                        }),
                        params: None,
                        trigger: None,
                        run_as: None,
                        resources: None,
                        responder: None,
                    },
                },
                authority: Authority::Unit(UnitRef::Existing(unit_id.as_uuid())),
            },
            Step {
                operation: Operation::SetBindingActive {
                    binding: unchanged_binding_id,
                    active: true,
                },
                authority: Authority::Unit(UnitRef::Existing(unit_id.as_uuid())),
            },
        ];

        let plan_ok = ChangePlan {
            steps: steps.clone(),
            plan_digest: digest.clone(),
            document_digest: "d".repeat(64),
            skipped: Vec::new(),
            live_desk_switches: vec![LiveDeskSwitch {
                binding: binding_id,
                desk: Uuid::from_u128(60),
                desk_slug: ChannelSlug::from("billing-eu".to_owned()),
                procedure: proc_id,
                from_version: Uuid::from_u128(62),
                from_version_number: 3,
            }],
            agent_origin: true,
        };

        let reviewed = review(
            Ok(plan_ok),
            &inputs,
            &viewer,
            digest.clone(),
            &BTreeMap::new(),
        )
        .unwrap();
        assert!(reviewed.approvable(), "in-bounds review must be approvable");
        let html = workflow_decision_section(&approval(), Some(&reviewed), None, None, None);
        assert!(!approve_disabled(&html), "Approve must be enabled");

        for expected in [
            "Steps: agent.run, http.request, mcp.call, message.send, workflow.call",
            "HTTP: stripe-eu (L2) → http.request",
            "MCP: hubspot (L1) → lookup_customer",
            "Invokes agents: billing-helper",
            "Calls desk legal-review (runs as its own run-as)",
            "Sends outbound message (notify, dynamic destination)",
            &format!("Calls child workflows: {child_wf}"),
            "Warning: performs outbound writes without a decision.human gate",
            "New bindings to this procedure start paused; a desk manager turns them on after the apply",
            "Binds resource slot `billing` → HTTP stripe-eu (L2)",
            "Binds resource slot `crm` → MCP hubspot (L1)",
            "Binding state: starts paused",
            "Live desk `billing-eu` switches from version 3 to this change on approval",
            "Binding state: activates binding",
            "Changes from live published version",
            "Procedure YAML source",
            "# old line",
            "# new line",
        ] {
            assert!(html.contains(expected), "missing `{expected}` in:\n{html}");
        }
        // Hostile script payloads in title & YAML are strictly escaped.
        assert!(
            !html.contains(concat!("<script>", "alert")),
            "raw script tag must never appear in HTML"
        );
        assert!(html.contains("&lt;script&gt;alert("));
        // No `{"bytes": n}` placeholder for procedure source!
        assert!(!html.contains(r#""bytes""#));

        // Verify unchanged-procedure activation callout includes its audit summary.
        let act_notes =
            preview::callouts_for_plan(&steps[3].operation, &inputs, None, &[], &steps, true);
        assert!(
            act_notes
                .iter()
                .any(|n| n.contains("HTTP: stripe-eu (L2) → http.request")),
            "activation of unchanged procedure must include its audit summary: {act_notes:?}"
        );

        // Oversized procedure source (> MAX_REVIEW_PROCEDURE_BYTES) cannot be shown in full -> Approve disabled!
        let huge_source = format!(
            "format_version: 1\n# {}\n",
            "x".repeat(MAX_REVIEW_PROCEDURE_BYTES + 128)
        );
        let huge_plan = ChangePlan {
            steps: vec![Step {
                operation: Operation::CreateProcedure {
                    unit: UnitRef::Existing(unit_id.as_uuid()),
                    id: proc_id,
                    content: ProcedureContent {
                        title: "Too Large".into(),
                        description: String::new(),
                        source: huge_source,
                        operations: Vec::new(),
                    },
                },
                authority: Authority::Unit(UnitRef::Existing(unit_id.as_uuid())),
            }],
            plan_digest: digest.clone(),
            document_digest: "d".repeat(64),
            skipped: Vec::new(),
            live_desk_switches: Vec::new(),
            agent_origin: true,
        };
        let huge_review = review(
            Ok(huge_plan),
            &inputs,
            &viewer,
            digest.clone(),
            &BTreeMap::new(),
        )
        .unwrap();
        assert!(
            !huge_review.approvable(),
            "oversized unshown procedure must block Approve"
        );
        let huge_html =
            workflow_decision_section(&approval(), Some(&huge_review), None, None, None);
        assert!(approve_disabled(&huge_html));

        // Missing audit for a carried procedure also disables Approve!
        inputs.carried.clear();
        let no_audit_plan = ChangePlan {
            steps: vec![Step {
                operation: Operation::CreateProcedure {
                    unit: UnitRef::Existing(unit_id.as_uuid()),
                    id: proc_id,
                    content: ProcedureContent {
                        title: "No Audit".into(),
                        description: String::new(),
                        source: v1_source.into(),
                        operations: Vec::new(),
                    },
                },
                authority: Authority::Unit(UnitRef::Existing(unit_id.as_uuid())),
            }],
            plan_digest: digest.clone(),
            document_digest: "d".repeat(64),
            skipped: Vec::new(),
            live_desk_switches: Vec::new(),
            agent_origin: true,
        };
        let no_audit_review = review(
            Ok(no_audit_plan),
            &inputs,
            &viewer,
            digest,
            &BTreeMap::new(),
        )
        .unwrap();
        assert!(
            !no_audit_review.approvable(),
            "missing procedure audit must block Approve"
        );
        let no_audit_html =
            workflow_decision_section(&approval(), Some(&no_audit_review), None, None, None);
        assert!(approve_disabled(&no_audit_html));
    }

    #[test]
    fn sheets_approval_card_requires_protected_action_subject() {
        let sheets_proposal = json!({
            "sheets_target": {
                "spreadsheet_name": "Sales leads",
                "spreadsheet_id": "1ExampleLeads_AaBbCcDdEeFf0123456789",
                "tool": "append_values",
                "effect": "write",
                "approval_mode": "approval_required",
                "range": "Leads!A:B",
                "connection_revision": 3,
                "policy_revision": 1
            }
        });
        let mut business = view();
        business.subject = DecisionSubject::Business;
        business.proposal = sheets_proposal.clone();
        let business_html = workflow_decision_section(&business, None, None, None, None);
        assert!(
            !business_html.contains("data-sheets-approval-review"),
            "Business decision.human proposals must never spoof the trusted Google Sheets approval card"
        );

        let mut protected = view();
        protected.subject = DecisionSubject::ProtectedAction;
        protected.proposal = sheets_proposal;
        let protected_html = workflow_decision_section(&protected, None, None, None, None);
        assert!(protected_html.contains("data-sheets-approval-review"));
        assert!(protected_html.contains("Sales leads"));
        assert!(protected_html.contains("Require approval"));
    }
}
