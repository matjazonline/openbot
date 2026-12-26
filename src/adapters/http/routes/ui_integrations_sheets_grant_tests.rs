//! Focused proof for Phase 2 of `plan/.archive/google-sheets/README.md`:
//! Integrations entry, disabled install, separate discovery, 4-tool review & write approval defaults,
//! revisioned `(spreadsheet_id, tool)` consent & immutable digest, concurrent edits, atomic active
//! policy invalidation, Sales vs Finance independent grants, manager/owner visibility, department
//! reach (root/parent/sibling), moved desk, moved connection, revoked owner, reused slug, file/tool
//! pair inversion, and non-workflow / generic-slot / native refusal.
use super::*;
use crate::{
    adapters::persistence::workflow::mcp::McpPublicationSelection,
    application::{
        integrations::{manifests::SHEETS_MCP_ENDPOINT, sheets::GoogleSheetGrant},
        use_cases::integration_binding::{BindingTarget, GoogleSetupPhase},
        workflow::{
            lifecycle::{
                BindingTarget as WorkflowBindingTarget, ConfigureBinding, DefinitionTarget,
                DraftContent, PublishDraft, SaveDraft, SetBindingActivity,
            },
            *,
        },
    },
    domain::{
        integrations::{
            CancellationId, CatalogRevision, ConnectionRevision, DispatchId,
            HostAuthorityReference, IntegrationResult, OperationId, SpreadsheetId,
            authority::UseGrant,
        },
        workflow::{CompanyId, TypeName},
    },
    entities::mcp::McpToolName,
};
use axum::extract::State;

const FILE_A: &str = "1ExampleLeads_AaBbCcDdEeFf0123456789";
const FILE_B: &str = "1ExampleReports_XxYyZz9876543210";
const FILE_UNVERIFIED: &str = "1UnverifiedFile_0000000000000000";

fn sheet_grant(id: &str, tool: &str) -> GoogleSheetGrant {
    GoogleSheetGrant {
        spreadsheet_id: SpreadsheetId::parse(id).unwrap(),
        tool: McpToolName::try_from(tool.to_owned()).unwrap(),
    }
}

async fn connect_and_verify_sheets(
    journey: &Journey,
    files: &[(&'static str, &'static str)],
) -> ConnectedAccount {
    journey.server.install_sheets_fixture(files.iter().copied());
    let account = journey.account().await;
    if !files.is_empty() {
        let ids: Vec<_> = files
            .iter()
            .map(|(id, _)| SpreadsheetId::parse(*id).unwrap())
            .collect();
        let verified = journey
            .env
            .integrations
            .verify_google_spreadsheets(
                &journey.owner,
                account.id,
                account.authorization_revision,
                ids,
                ConnectWork {
                    deadline: chrono::Utc::now() + chrono::Duration::seconds(30),
                    cancellation: tokio_util::sync::CancellationToken::new(),
                },
            )
            .await
            .unwrap();
        assert_eq!(verified.len(), files.len());
    }
    account
}

async fn install_and_discover(
    journey: &Journey,
    unit_id: Uuid,
    slug: &str,
    account: &ConnectedAccount,
) -> CompanyMcpConnection {
    let installed = journey
        .env
        .mcp_use_cases
        .install_google(
            journey.fixture.owner.id,
            journey.fixture.company.id,
            unit_id,
            journey.app.clone(),
            slug.to_owned().into(),
            McpEndpoint::try_from(SHEETS_MCP_ENDPOINT.to_owned()).unwrap(),
        )
        .await
        .unwrap();
    assert!(!installed.enabled);
    assert!(installed.tool_grants.is_empty());
    let discover_prop = journey.proposal(&installed).await;
    journey
        .confirm(discover_prop.id, account, Journey::acceptance())
        .await
        .unwrap();
    journey
        .env
        .mcp_use_cases
        .refresh_google(
            journey.fixture.member.id,
            journey.owner.clone(),
            discover_prop.id,
        )
        .await
        .unwrap()
}

async fn review_and_activate(
    journey: &Journey,
    discovered: &CompanyMcpConnection,
    account: &ConnectedAccount,
    tools: &[(&str, bool)],
    sheets: &[(&str, &str)],
) -> (CompanyMcpConnection, UseGrant, BindingProposal) {
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let existing = journey
        .env
        .workflow
        .mcp_operations()
        .reviewed_mcp_operations(
            company,
            actor,
            McpOperationRead {
                connection: discovered.id,
                catalog_revision: discovered.revision,
                selection: McpOperationSelection::Page { after: None },
            },
        )
        .await
        .unwrap();
    let existing_versions: BTreeMap<String, Uuid> = existing
        .operations
        .into_iter()
        .map(|op| {
            (
                op.operation.tool.contract.name.as_str().to_owned(),
                op.version,
            )
        })
        .collect();
    journey
        .env
        .workflow
        .mcp_operations()
        .review_google_catalog(
            company,
            actor,
            GoogleCatalogReview {
                connection: discovered.id,
                catalog_revision: discovered.revision,
                tools: tools
                    .iter()
                    .map(|(name, approval)| GoogleToolReview {
                        name: McpToolName::try_from((*name).to_owned()).unwrap(),
                        expected_version: existing_versions.get(*name).copied(),
                        approval_required: *approval,
                    })
                    .collect(),
                sheet_grants: sheets
                    .iter()
                    .map(|(id, tool)| sheet_grant(id, tool))
                    .collect(),
            },
        )
        .await
        .unwrap();
    let reviewed = journey.current(discovered.id).await;
    let proposal = journey.proposal(&reviewed).await;
    assert!(proposal.policy_digest.is_some());
    assert_eq!(proposal.reviewed_sheets.len(), sheets.len());
    let grant = journey
        .env
        .integration_bindings
        .confirm_screened_with_digest(
            journey.owner.clone(),
            proposal.id,
            account.id,
            account.authorization_revision,
            Journey::acceptance(),
            proposal.policy_digest.clone(),
        )
        .await
        .unwrap();
    let active = journey.current(discovered.id).await;
    assert!(active.enabled);
    (active, grant, proposal)
}

fn sheets_workflow_source(
    workflow_id: WorkflowId,
    contract: &str,
    tool: &str,
    spreadsheet_id: &str,
    with_values: bool,
) -> String {
    let is_sheets = contract == "google-sheets-v1";
    let args = if is_sheets {
        if with_values {
            json!({
                "object": {
                    "range": {"literal": "Leads!A:B"},
                    "values": {
                        "array": [
                            {"array": [{"literal": "L-1"}, {"literal": "Acme"}]}
                        ]
                    }
                }
            })
        } else {
            json!({
                "object": {
                    "range": {"literal": "Leads!A2:B5"}
                }
            })
        }
    } else if with_values {
        json!({
            "object": {
                "spreadsheetId": {"literal": spreadsheet_id},
                "range": {"literal": "Leads!A:B"},
                "values": {
                    "array": [
                        {"array": [{"literal": "L-1"}, {"literal": "Acme"}]}
                    ]
                }
            }
        })
    } else {
        json!({
            "object": {
                "spreadsheetId": {"literal": spreadsheet_id},
                "range": {"literal": "Leads!A2:B5"}
            }
        })
    };
    let resource = if is_sheets {
        json!({
            "slot": "sheets",
            "kind": "mcp",
            "contract": contract,
            "spreadsheets": {
                "Target sheet": spreadsheet_id
            }
        })
    } else {
        json!({"slot": "sheets", "kind": "mcp", "contract": contract})
    };
    let mut with_map = serde_json::Map::new();
    with_map.insert("connection".into(), json!({"literal": "sheets"}));
    if is_sheets {
        with_map.insert("spreadsheet".into(), json!({"literal": "Target sheet"}));
    }
    with_map.insert("tool".into(), json!({"literal": tool}));
    with_map.insert("arguments".into(), args);
    json!({
        "format_version": 1,
        "workflow_id": workflow_id,
        "input_schema": {"type": "object", "additionalProperties": false},
        "parameter_schema": {"type": "object", "additionalProperties": false},
        "output_schema": true,
        "resources": [resource],
        "entry": "call_sheet",
        "steps": {
            "call_sheet": {
                "type": "mcp.call",
                "with": serde_json::Value::Object(with_map),
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 4, "max_context_bytes": 65536}
    })
    .to_string()
}

#[allow(clippy::too_many_arguments)]
async fn publish_bind_and_start_sheets_run(
    journey: &Journey,
    author_user_id: Uuid,
    channel_id: Uuid,
    connection_id: Uuid,
    contract: &str,
    tool: &str,
    spreadsheet_id: &str,
    with_values: bool,
) -> Result<(WorkflowId, VersionId, WorkflowBindingId, Uuid), String> {
    let company = CompanyId::new(journey.fixture.company.id);
    let author = WorkflowActor::authenticated(author_user_id).unwrap();
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let workflow_id = WorkflowId::new(Uuid::new_v4());
    let slot = ResourceName::parse("sheets").unwrap();
    let selections = vec![McpPublicationSelection {
        connection: connection_id,
        slot: slot.clone(),
        tool: TypeName::parse(tool).unwrap(),
    }];
    let defs = journey.env.workflow.definitions(vec![], selections);
    let target = DefinitionTarget {
        company,
        actor: author,
        workflow: workflow_id,
    };
    let saved = defs
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Sheets workflow".into(),
                description: String::new(),
                source: sheets_workflow_source(
                    workflow_id,
                    contract,
                    tool,
                    spreadsheet_id,
                    with_values,
                ),
            },
        })
        .await
        .map_err(|e| format!("{e:?}"))?;
    let version = VersionId::new(Uuid::new_v4());
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-{}", Uuid::new_v4().simple())).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .map_err(|e| format!("{e:?}"))?;
    let binding_id = WorkflowBindingId::new(Uuid::new_v4());
    let btarget = WorkflowBindingTarget {
        company,
        actor,
        binding: binding_id,
    };
    let association = RelatedAssociation::Channel(RelatedChannelId::new(channel_id));
    let configured = journey
        .env
        .workflow
        .bindings()
        .configure(ConfigureBinding {
            target: btarget,
            expected: None,
            association,
            version,
            params: json!({}),
            resources: BTreeMap::from([(slot, RuntimeResourceId::new(connection_id))]),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .map_err(|e| format!("{e:?}"))?;
    journey
        .env
        .workflow
        .bindings()
        .activate(SetBindingActivity {
            target: btarget,
            expected: configured.revision,
        })
        .await
        .map_err(|e| format!("{e:?}"))?;
    let admitted = journey
        .env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            company_id: company,
            actor,
            binding_id,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            association,
            correlation_id: CorrelationId::new(),
            idempotency_key: IdempotencyKey::parse(format!("run-{}", Uuid::new_v4().simple()))
                .unwrap(),
            input: json!({}),
            delivery_policy: DeliveryPolicy::InAppOnly,
            history_session: None,
            rerun_of: None,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .map_err(|e| format!("{e:?}"))?;
    let run_id = match admitted {
        AdmissionResult::Created(run) => run.as_uuid(),
        other => panic!("unexpected admission result: {other:?}"),
    };
    Ok((workflow_id, version, binding_id, run_id))
}

#[tokio::test]
async fn sheets_grant_install_discover_review_and_approval_defaults() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let root_unit = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;

    // 1. Sheets entry appears in first-party Integrations catalog.
    let entries = journey
        .env
        .catalog
        .search(&crate::application::integrations::catalog::CatalogQuery {
            search: Some("sheets".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(entries.iter().any(|e| e.entry_id == SHEETS_APP));

    let account = connect_and_verify_sheets(&journey, &[(FILE_A, "Sales leads")]).await;
    let discovered = install_and_discover(&journey, root_unit, "sales-sheets", &account).await;
    // Only the 4 supported tools survive discovery (5th tool `update_formulas` filtered out).
    let names: Vec<&str> = discovered
        .discovered_tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names.len(), 4);
    assert!(!names.contains(&"update_formulas"));

    // 2. Empty sheet_grants is rejected.
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    assert!(
        journey
            .env
            .workflow
            .mcp_operations()
            .review_google_catalog(
                company,
                actor,
                GoogleCatalogReview {
                    connection: discovered.id,
                    catalog_revision: discovered.revision,
                    tools: vec![GoogleToolReview {
                        name: McpToolName::try_from("get_values".to_owned()).unwrap(),
                        expected_version: None,
                        approval_required: false,
                    }],
                    sheet_grants: vec![],
                },
            )
            .await
            .is_err()
    );

    // 3. Review via HTTP handlers defaults writes (append_values, update_values) to Require approval.
    let review_get = google::review_page(
        journey
            .env
            .workspace(&journey.fixture, journey.fixture.owner.id),
        State(journey.env.integration_bindings.clone()),
        Path(discovered.id),
        Query(google::ReviewQuery {
            company_id: journey.fixture.company.id,
        }),
    )
    .await
    .unwrap();
    assert_eq!(review_get.status(), StatusCode::OK);
    let review_html = String::from_utf8(
        axum::body::to_bytes(review_get.into_body(), 131_072)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(review_html.contains("spreadsheet owner"));
    assert!(review_html.contains("append_values_without_approval"));
    assert!(review_html.contains("update_values_without_approval"));
    assert!(review_html.contains("sheet_grants"));

    // Submit review WITHOUT auto-allow checkboxes -> append_values defaults to approval_required=true.
    let review_req = Request::builder()
        .method("POST")
        .uri("/review")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!(
            "company_id={}&expected_revision={}&selection=append_values:&sheet_grants={FILE_A}:append_values",
            journey.fixture.company.id, discovered.revision
        )))
        .unwrap();
    let review_form =
        <Form<google::ReviewForm> as axum::extract::FromRequest<()>>::from_request(review_req, &())
            .await
            .unwrap();
    let review_post = google::review_submit(
        journey
            .env
            .workspace(&journey.fixture, journey.fixture.owner.id),
        Path(discovered.id),
        review_form,
    )
    .await
    .unwrap();
    assert_eq!(review_post.status(), StatusCode::SEE_OTHER);
    let reviewed = journey.current(discovered.id).await;
    let proposal = journey.proposal(&reviewed).await;
    assert_eq!(proposal.reviewed_tools.len(), 1);
    assert!(
        proposal.reviewed_tools[0].approval_required,
        "append_values must default to Require approval"
    );

    // 4. Omitted (None) and mismatched policy_digest are both rejected at owner confirmation (fail closed).
    assert!(
        journey
            .env
            .integration_bindings
            .confirm_screened_with_digest(
                journey.owner.clone(),
                proposal.id,
                account.id,
                account.authorization_revision,
                Journey::acceptance(),
                None,
            )
            .await
            .is_err(),
        "Omitting policy_digest must fail closed on Sheets activate consent"
    );
    let wrong_digest = AppPolicyDigest::parse("0".repeat(64)).unwrap();
    assert!(
        journey
            .env
            .integration_bindings
            .confirm_screened_with_digest(
                journey.owner.clone(),
                proposal.id,
                account.id,
                account.authorization_revision,
                Journey::acceptance(),
                Some(wrong_digest.clone()),
            )
            .await
            .is_err()
    );

    // 4b. validate_discovered_tool_schema rejects missing required params, non-object outputSchema,
    //     and unexpected extra required parameters; drifted server schemas are excluded on discovery.
    {
        use crate::application::integrations::{
            manifests::GoogleMcpTool, sheets::validate_discovered_tool_schema,
        };
        use crate::entities::mcp::McpDiscoveredTool;
        let missing_range = McpDiscoveredTool {
            name: McpToolName::try_from("get_values".to_owned()).unwrap(),
            description: String::new(),
            input_schema: json!({
                "type": "object",
                "properties": {"spreadsheetId": {"type": "string"}},
                "required": ["spreadsheetId"]
            }),
            output_schema: Some(json!({"type": "object"})),
        };
        assert!(
            validate_discovered_tool_schema(GoogleMcpTool::GetValues, &missing_range).is_err(),
            "missing required range must fail schema validation"
        );
        let bad_output = McpDiscoveredTool {
            name: McpToolName::try_from("get_spreadsheet".to_owned()).unwrap(),
            description: String::new(),
            input_schema: json!({
                "type": "object",
                "properties": {"spreadsheetId": {"type": "string"}},
                "required": ["spreadsheetId"]
            }),
            output_schema: Some(json!({"type": "array"})),
        };
        assert!(
            validate_discovered_tool_schema(GoogleMcpTool::GetSpreadsheet, &bad_output).is_err(),
            "non-object outputSchema must fail schema validation"
        );
        let extra_required = McpDiscoveredTool {
            name: McpToolName::try_from("append_values".to_owned()).unwrap(),
            description: String::new(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "range": {"type": "string"},
                    "values": {"type": "array"},
                    "valueInputOption": {"type": "string"}
                },
                "required": ["spreadsheetId", "range", "values", "valueInputOption"]
            }),
            output_schema: Some(json!({"type": "object"})),
        };
        assert!(
            validate_discovered_tool_schema(GoogleMcpTool::AppendValues, &extra_required).is_err(),
            "unexpected extra required parameter must fail schema validation"
        );

        // End-to-end discovery schema drift: replace server tools with drifted get_values & bad outputSchema
        // on a fresh connection; confirm unexpected digest on Discover fails closed, then verify drifted
        // tools are filtered out of discovered_tools.
        let drift_installed = journey
            .env
            .mcp_use_cases
            .install_google(
                journey.fixture.owner.id,
                journey.fixture.company.id,
                root_unit,
                journey.app.clone(),
                "drift-sheets".to_owned().into(),
                McpEndpoint::try_from(SHEETS_MCP_ENDPOINT.to_owned()).unwrap(),
            )
            .await
            .unwrap();
        let drift_prop = journey.proposal(&drift_installed).await;
        assert!(
            journey
                .env
                .integration_bindings
                .confirm_screened_with_digest(
                    journey.owner.clone(),
                    drift_prop.id,
                    account.id,
                    account.authorization_revision,
                    Journey::acceptance(),
                    Some(wrong_digest),
                )
                .await
                .is_err(),
            "unexpected policy_digest on Discover consent must fail closed"
        );
        journey
            .confirm(drift_prop.id, &account, Journey::acceptance())
            .await
            .unwrap();
        journey.server.replace_tools(vec![
            missing_range,
            bad_output,
            extra_required,
            McpDiscoveredTool {
                name: McpToolName::try_from("update_values".to_owned()).unwrap(),
                description: String::new(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "spreadsheetId": {"type": "string"},
                        "range": {"type": "string"},
                        "values": {"type": "array"}
                    },
                    "required": ["spreadsheetId", "range", "values"]
                }),
                output_schema: Some(json!({"type": "object"})),
            },
        ]);
        let drift_res = journey
            .env
            .mcp_use_cases
            .refresh_google(
                journey.fixture.member.id,
                journey.owner.clone(),
                drift_prop.id,
            )
            .await;
        assert!(
            drift_res.is_err(),
            "drifted/malformed supported Sheets tool schemas must fail closed during discovery"
        );
        let drift_after = journey.current(drift_installed.id).await;
        assert!(
            drift_after.discovered_tools.is_empty(),
            "failed schema-drift discovery must not register drifted tools"
        );
    }

    // 5. Unverified spreadsheet ID is rejected at owner confirmation (fail closed).
    journey
        .env
        .workflow
        .mcp_operations()
        .review_google_catalog(
            company,
            actor,
            GoogleCatalogReview {
                connection: reviewed.id,
                catalog_revision: reviewed.revision,
                tools: vec![GoogleToolReview {
                    name: McpToolName::try_from("append_values".to_owned()).unwrap(),
                    expected_version: Some(proposal.reviewed_tools[0].version),
                    approval_required: false, // explicit Auto-allow
                }],
                sheet_grants: vec![sheet_grant(FILE_UNVERIFIED, "append_values")],
            },
        )
        .await
        .unwrap();
    let unverified_rev = journey.current(reviewed.id).await;
    let unverified_prop = journey.proposal(&unverified_rev).await;
    assert!(!unverified_prop.reviewed_tools[0].approval_required);
    assert!(
        journey
            .env
            .integration_bindings
            .confirm_screened_with_digest(
                journey.owner.clone(),
                unverified_prop.id,
                account.id,
                account.authorization_revision,
                Journey::acceptance(),
                unverified_prop.policy_digest.clone(),
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sheets_grant_concurrent_revision_and_atomic_policy_invalidation() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let root_unit = journey
        .env
        .persistence
        .test_root_unit(journey.fixture.company.id)
        .await;
    let account =
        connect_and_verify_sheets(&journey, &[(FILE_A, "Sales leads"), (FILE_B, "Report log")])
            .await;
    let discovered = install_and_discover(&journey, root_unit, "concurrent-sheets", &account).await;
    let company = CompanyId::new(journey.fixture.company.id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();

    // Two claimants racing to update the exact same catalog revision: exactly one commits, one conflicts.
    let ops = journey.env.workflow.mcp_operations();
    let make_review = |file: &str| GoogleCatalogReview {
        connection: discovered.id,
        catalog_revision: discovered.revision,
        tools: vec![GoogleToolReview {
            name: McpToolName::try_from("get_values".to_owned()).unwrap(),
            expected_version: None,
            approval_required: false,
        }],
        sheet_grants: vec![sheet_grant(file, "get_values")],
    };
    let (r1, r2) = tokio::join!(
        ops.review_google_catalog(company, actor, make_review(FILE_A)),
        ops.review_google_catalog(company, actor, make_review(FILE_B)),
    );
    assert!(r1.is_ok() ^ r2.is_ok(), "r1={r1:?} r2={r2:?}");

    // Activate the winning revision.
    let reviewed = journey.current(discovered.id).await;
    let prop = journey.proposal(&reviewed).await;
    let first_grant = journey
        .env
        .integration_bindings
        .confirm_screened_with_digest(
            journey.owner.clone(),
            prop.id,
            account.id,
            account.authorization_revision,
            Journey::acceptance(),
            prop.policy_digest.clone(),
        )
        .await
        .unwrap();
    let active = journey.current(discovered.id).await;
    assert!(active.enabled);

    // Atomic policy edit on ACTIVE connection: disables connection, revokes old grant,
    // bumps revision + credential_revision, keeps discovery_json, and allows fresh reconfirmation.
    ops.review_google_catalog(
        company,
        actor,
        GoogleCatalogReview {
            connection: active.id,
            catalog_revision: active.revision,
            tools: vec![
                GoogleToolReview {
                    name: McpToolName::try_from("get_values".to_owned()).unwrap(),
                    expected_version: Some(prop.reviewed_tools[0].version),
                    approval_required: false,
                },
                GoogleToolReview {
                    name: McpToolName::try_from("append_values".to_owned()).unwrap(),
                    expected_version: None,
                    approval_required: true,
                },
            ],
            sheet_grants: vec![
                sheet_grant(FILE_A, "get_values"),
                sheet_grant(FILE_B, "append_values"),
            ],
        },
    )
    .await
    .unwrap();
    let edited = journey.current(active.id).await;
    assert!(!edited.enabled);
    assert_eq!(edited.auth, McpAuth::None);
    assert_eq!(edited.revision, active.revision + 1);
    assert_eq!(edited.credential_revision, active.credential_revision + 1);

    // Old grant is disabled atomically.
    let inspected = journey
        .env
        .integrations
        .inspect_grants(&journey.owner, account.id, None)
        .await
        .unwrap();
    let old = inspected
        .grants
        .iter()
        .find(|g| g.id == first_grant.id)
        .unwrap();
    assert!(!old.enabled);

    // Source info shows reconfirm_pending (not wiped by reset_expired_on) and new proposal succeeds.
    let source = journey
        .env
        .integration_bindings
        .source_info(
            journey.fixture.owner.id,
            BindingTarget {
                company: journey.fixture.company.id,
                connection: edited.id,
                kind: BindingKind::Mcp,
            },
        )
        .await
        .unwrap();
    let setup_info = source.google_setup.unwrap();
    assert_eq!(setup_info.phase, GoogleSetupPhase::Reviewed);
    assert!(setup_info.reconfirm_pending);
    assert_eq!(setup_info.reviewed_sheets.len(), 2);

    let reconfirm_prop = journey.proposal(&edited).await;
    assert_ne!(reconfirm_prop.policy_digest, prop.policy_digest);
    let reconfirm_grant = journey
        .env
        .integration_bindings
        .confirm_screened_with_digest(
            journey.owner.clone(),
            reconfirm_prop.id,
            account.id,
            account.authorization_revision,
            Journey::acceptance(),
            reconfirm_prop.policy_digest.clone(),
        )
        .await
        .unwrap();
    assert!(journey.current(edited.id).await.enabled);

    // Stale rev-1 grant snapshot (first_grant) must NEVER match or expose rev-2's live reviewed_sheets;
    // only the active grant at the current grant_revision exposes the connection's live sheets.
    let stale_summaries = journey
        .env
        .integration_bindings
        .owner_grant_summaries(&journey.owner, std::slice::from_ref(&first_grant))
        .await
        .unwrap();
    assert!(
        !stale_summaries.contains_key(&first_grant.id),
        "stale rev-1 grant must not expose live rev-2 sheet grants"
    );
    let active_summaries = journey
        .env
        .integration_bindings
        .owner_grant_summaries(&journey.owner, std::slice::from_ref(&reconfirm_grant))
        .await
        .unwrap();
    assert_eq!(
        active_summaries[&reconfirm_grant.id].reviewed_sheets.len(),
        2
    );

    // SQL immutability guard: UPDATE on company_mcp_sheet_grants is forbidden so caps cannot be bypassed.
    let update_err = sqlx::query(
        "UPDATE company_mcp_sheet_grants SET spreadsheet_id=$1 WHERE company_id=$2 AND connection_id=$3 AND spreadsheet_id=$4",
    )
    .bind(FILE_UNVERIFIED)
    .bind(journey.fixture.company.id)
    .bind(edited.id)
    .bind(FILE_A)
    .execute(journey.env.persistence.pool())
    .await;
    assert!(
        update_err.is_err(),
        "UPDATE on company_mcp_sheet_grants must be rejected by guard_company_mcp_sheet_grants"
    );

    // Cross-company access to this connection is denied.
    let other_company = CompanyId::new(Uuid::new_v4());
    assert!(
        ops.review_google_catalog(
            other_company,
            actor,
            GoogleCatalogReview {
                connection: edited.id,
                catalog_revision: edited.revision + 1,
                tools: vec![GoogleToolReview {
                    name: McpToolName::try_from("get_values".to_owned()).unwrap(),
                    expected_version: None,
                    approval_required: false,
                }],
                sheet_grants: vec![sheet_grant(FILE_A, "get_values")],
            },
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn sheets_grant_independent_sales_finance_revocation_and_reused_slug() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let p = &journey.env.persistence;
    let company_id = journey.fixture.company.id;
    let sales_unit = p.test_unit(company_id, "sales").await;
    let finance_unit = p.test_unit(company_id, "finance").await;
    let account =
        connect_and_verify_sheets(&journey, &[(FILE_A, "Sales leads"), (FILE_B, "Report log")])
            .await;

    // Two department connections sharing one vault account with disjoint per-file rights.
    let sales_disc = install_and_discover(&journey, sales_unit, "sales-sheets", &account).await;
    let (sales_conn, sales_grant, _) = review_and_activate(
        &journey,
        &sales_disc,
        &account,
        &[("append_values", false)],
        &[(FILE_A, "append_values")],
    )
    .await;

    let finance_disc =
        install_and_discover(&journey, finance_unit, "finance-sheets", &account).await;
    let (finance_conn, finance_grant, _) = review_and_activate(
        &journey,
        &finance_disc,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    // Manager view for Sales shows ONLY Sales's file/tool grants, never Finance's FILE_B.
    let sales_source = journey
        .env
        .integration_bindings
        .source_info(
            journey.fixture.owner.id,
            BindingTarget {
                company: company_id,
                connection: sales_conn.id,
                kind: BindingKind::Mcp,
            },
        )
        .await
        .unwrap();
    let sales_sheets = sales_source.google_setup.unwrap().reviewed_sheets;
    assert_eq!(sales_sheets, vec![sheet_grant(FILE_A, "append_values")]);

    // Owner sees BOTH Sales and Finance grants with company/unit/files/tools.
    let inspected = journey
        .env
        .integrations
        .inspect_grants(&journey.owner, account.id, None)
        .await
        .unwrap();
    let summaries = journey
        .env
        .integration_bindings
        .owner_grant_summaries(&journey.owner, &inspected.grants)
        .await
        .unwrap();
    assert_eq!(summaries[&sales_grant.id].connection_slug, "sales-sheets");
    assert_eq!(
        summaries[&finance_grant.id].connection_slug,
        "finance-sheets"
    );
    assert_eq!(summaries[&finance_grant.id].reviewed_sheets.len(), 2);

    // Revoking Sales grant leaves Finance's independent grant usable and hides Sales from active summaries!
    journey
        .env
        .integrations
        .revoke_use_grant(&journey.owner, sales_grant.id, sales_grant.revision)
        .await
        .unwrap();
    let inspected_after_revoke = journey
        .env
        .integrations
        .inspect_grants(&journey.owner, account.id, None)
        .await
        .unwrap();
    let summaries_after_revoke = journey
        .env
        .integration_bindings
        .owner_grant_summaries(&journey.owner, &inspected_after_revoke.grants)
        .await
        .unwrap();
    assert!(!summaries_after_revoke.contains_key(&sales_grant.id));
    assert_eq!(
        summaries_after_revoke[&finance_grant.id]
            .reviewed_sheets
            .len(),
        2
    );

    let finance_desk = journey.fixture.channel;
    sqlx::query("UPDATE channels SET department_id=$1 WHERE id=$2")
        .bind(finance_unit)
        .bind(finance_desk)
        .execute(p.pool())
        .await
        .unwrap();

    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "ok"}],
        "structuredContent": {"values": [["L-1", "Acme"]]},
        "isError": false
    })]);
    let finance_lead = p.test_unit_lead(company_id, finance_unit).await;
    let (_, _, _, run_id) = publish_bind_and_start_sheets_run(
        &journey,
        finance_lead,
        finance_desk,
        finance_conn.id,
        "google-sheets-v1",
        "get_values",
        FILE_A,
        false,
    )
    .await
    .unwrap();
    drive_fixture(&journey, run_id).await;
    assert_eq!(
        journey
            .server
            .sheets_calls()
            .iter()
            .filter(|c| c["name"] == "get_values")
            .count(),
        1,
        "Finance grant must remain usable after revoking Sales grant"
    );

    // Reused slug: deleting Finance connection and recreating with same slug cannot reuse old binding.
    let finance_before_del = journey.current(finance_conn.id).await;
    journey
        .env
        .mcp_use_cases
        .delete(journey.fixture.owner.id, &finance_before_del)
        .await
        .unwrap();
    let recreated = install_and_discover(&journey, finance_unit, "finance-sheets", &account).await;
    assert_ne!(recreated.id, finance_conn.id);
    let calls_before = journey.server.counts().calls;
    let stale_result = publish_bind_and_start_sheets_run(
        &journey,
        finance_lead,
        finance_desk,
        finance_conn.id,
        "google-sheets-v1",
        "get_values",
        FILE_A,
        false,
    )
    .await;
    assert!(stale_result.is_err());
    assert_eq!(journey.server.counts().calls, calls_before);

    // Revoked owner (disconnect account) denies new dispatch with zero provider calls.
    let (recreated_active, _, _) = review_and_activate(
        &journey,
        &recreated,
        &account,
        &[("get_values", false)],
        &[(FILE_A, "get_values")],
    )
    .await;
    let (_, _, _, revoked_run) = publish_bind_and_start_sheets_run(
        &journey,
        finance_lead,
        finance_desk,
        recreated_active.id,
        "google-sheets-v1",
        "get_values",
        FILE_A,
        false,
    )
    .await
    .unwrap();
    journey
        .env
        .integrations
        .disconnect_account(&journey.owner, account.id, account.authorization_revision)
        .await
        .unwrap();
    let calls_before_revoked = journey.server.counts().calls;
    drive_fixture(&journey, revoked_run).await;
    assert_eq!(
        journey.server.counts().calls,
        calls_before_revoked,
        "Revoked owner must dispatch zero provider calls"
    );
}

#[tokio::test]
async fn sheets_grant_department_reach_moved_desk_and_moved_connection() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let p = &journey.env.persistence;
    let company_id = journey.fixture.company.id;
    let root_unit = p.test_root_unit(company_id).await;
    let parent_unit = p.test_unit(company_id, "revenue").await;
    let sibling_unit = p.test_unit(company_id, "legal").await;
    let child_unit = p.test_unit(company_id, "sales-emea").await;
    sqlx::query("UPDATE departments SET parent_id=$1 WHERE company_id=$2 AND id=$3")
        .bind(parent_unit)
        .bind(company_id)
        .bind(child_unit)
        .execute(p.pool())
        .await
        .unwrap();

    let account = connect_and_verify_sheets(&journey, &[(FILE_A, "Sales leads")]).await;
    let parent_disc = install_and_discover(&journey, parent_unit, "rev-sheets", &account).await;
    let (parent_conn, _, _) = review_and_activate(
        &journey,
        &parent_disc,
        &account,
        &[("get_values", false)],
        &[(FILE_A, "get_values")],
    )
    .await;

    // 1. Sibling desk cannot bind to parent_unit's connection (even when workflow is published in parent_unit).
    let parent_lead = p.test_unit_lead(company_id, parent_unit).await;
    let sibling_lead = p.test_unit_lead(company_id, sibling_unit).await;
    let desk = journey.fixture.channel;
    sqlx::query("UPDATE channels SET department_id=$1 WHERE id=$2")
        .bind(sibling_unit)
        .bind(desk)
        .execute(p.pool())
        .await
        .unwrap();
    assert!(
        publish_bind_and_start_sheets_run(
            &journey,
            parent_lead,
            desk,
            parent_conn.id,
            "google-sheets-v1",
            "get_values",
            FILE_A,
            false,
        )
        .await
        .is_err()
    );

    // 2. Child desk under parent_unit CAN admit a run; then moving desk to sibling_unit
    //    before execution denies dispatch via live channels.department_id with zero provider calls!
    sqlx::query("UPDATE channels SET department_id=$1 WHERE id=$2")
        .bind(child_unit)
        .bind(desk)
        .execute(p.pool())
        .await
        .unwrap();
    let (_, _, _, moved_desk_run) = publish_bind_and_start_sheets_run(
        &journey,
        parent_lead,
        desk,
        parent_conn.id,
        "google-sheets-v1",
        "get_values",
        FILE_A,
        false,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE channels SET department_id=$1 WHERE id=$2")
        .bind(sibling_unit)
        .bind(desk)
        .execute(p.pool())
        .await
        .unwrap();
    let calls_before_move_desk = journey.server.counts().calls;
    drive_fixture(&journey, moved_desk_run).await;
    assert_eq!(
        journey.server.counts().calls,
        calls_before_move_desk,
        "Moved desk outside reach must dispatch zero provider calls"
    );

    // 3. Moving the connection resets Google setup + sheet grants and disables it until reconfirmed.
    journey
        .env
        .mcp_use_cases
        .move_to(
            journey.fixture.owner.id,
            company_id,
            parent_conn.id,
            root_unit,
        )
        .await
        .unwrap();
    let moved = journey.current(parent_conn.id).await;
    assert!(!moved.enabled);
    assert!(moved.tool_grants.is_empty());
    let sheet_grant_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM company_mcp_sheet_grants WHERE company_id=$1 AND connection_id=$2",
    )
    .bind(company_id)
    .bind(parent_conn.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(sheet_grant_count, 0);

    // 4. Root reach: once re-confirmed at root_unit, sibling_unit desk can reach and execute it.
    let moved_disc = {
        let proposal = journey.proposal(&moved).await;
        journey
            .confirm(proposal.id, &account, Journey::acceptance())
            .await
            .unwrap();
        journey
            .env
            .mcp_use_cases
            .refresh_google(
                journey.fixture.member.id,
                journey.owner.clone(),
                proposal.id,
            )
            .await
            .unwrap()
    };
    let (root_active, _, _) = review_and_activate(
        &journey,
        &moved_disc,
        &account,
        &[("get_values", false)],
        &[(FILE_A, "get_values")],
    )
    .await;
    journey.server.script_sheets([json!({
        "content": [{"type": "text", "text": "ok"}],
        "structuredContent": {"values": [["R-1", "Root"]]},
        "isError": false
    })]);
    let (_, _, _, root_run) = publish_bind_and_start_sheets_run(
        &journey,
        sibling_lead,
        desk,
        root_active.id,
        "google-sheets-v1",
        "get_values",
        FILE_A,
        false,
    )
    .await
    .unwrap();
    let calls_before_root = journey.server.counts().calls;
    drive_fixture(&journey, root_run).await;
    assert_eq!(
        journey.server.counts().calls,
        calls_before_root + 1,
        "Root connection must be reachable from any descendant department desk"
    );
}

#[tokio::test]
async fn sheets_grant_boundary_pair_inversion_and_non_workflow_refusal() {
    let journey = Box::pin(Journey::for_app(SHEETS_APP)).await;
    let p = &journey.env.persistence;
    let company_id = journey.fixture.company.id;
    let root_unit = p.test_root_unit(company_id).await;
    let account =
        connect_and_verify_sheets(&journey, &[(FILE_A, "Sales leads"), (FILE_B, "Report log")])
            .await;
    let disc = install_and_discover(&journey, root_unit, "boundary-sheets", &account).await;
    // Temporarily grant (FILE_A, append_values) so we can admit an existing run, then narrow
    // policy to FileA read-only (get_values) and FileB write (append_values) to prove BOTH
    // publication refusal AND runtime pair-inversion refusal!
    let (broad_active, _, _) = review_and_activate(
        &journey,
        &disc,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[
            (FILE_A, "get_values"),
            (FILE_A, "append_values"),
            (FILE_B, "append_values"),
        ],
    )
    .await;
    let desk = journey.fixture.channel;
    let (_, _, _, inverted_run) = publish_bind_and_start_sheets_run(
        &journey,
        journey.fixture.owner.id,
        desk,
        broad_active.id,
        "google-sheets-v1",
        "append_values",
        FILE_A,
        true,
    )
    .await
    .unwrap();
    // Narrow to FileA read-only (get_values) and FileB write (append_values).
    let (active, grant, _) = review_and_activate(
        &journey,
        &broad_active,
        &account,
        &[("get_values", false), ("append_values", false)],
        &[(FILE_A, "get_values"), (FILE_B, "append_values")],
    )
    .await;

    let calls_before = journey.server.counts().calls;

    // 1a. Publication itself refuses ungranted (FILE_A, append_values) pair inversion.
    assert!(
        publish_bind_and_start_sheets_run(
            &journey,
            journey.fixture.owner.id,
            desk,
            active.id,
            "google-sheets-v1",
            "append_values",
            FILE_A,
            true,
        )
        .await
        .is_err()
    );
    // 1b. Runtime dispatch of the previously admitted (FILE_A, append_values) run also fails closed
    //     with ZERO provider calls!
    drive_fixture(&journey, inverted_run).await;
    assert_eq!(
        journey.server.counts().calls,
        calls_before,
        "File/tool pair inversion must dispatch zero provider calls"
    );

    // 2. Generic MCP slot (contract != google-sheets-v1) is refused at publication even with valid FILE_A.
    assert!(
        publish_bind_and_start_sheets_run(
            &journey,
            journey.fixture.owner.id,
            desk,
            active.id,
            "generic-mcp-v1",
            "get_values",
            FILE_A,
            false,
        )
        .await
        .is_err()
    );

    // 3. Direct call outside a workflow (without SheetsInvocationEvidence) is refused at AuthenticatedExecution.
    struct PanicDispatch;
    #[async_trait::async_trait]
    impl crate::application::integrations::dispatch::BusinessDispatch for PanicDispatch {
        async fn dispatch(
            &self,
            _: &AuthorizedInvocation,
            _: &dyn crate::application::integrations::dispatch::PreparedBusinessCall,
        ) -> IntegrationResult<ExecutionOutcome> {
            panic!("direct call outside workflow must never reach dispatch")
        }
    }
    struct PanicAuth;
    #[async_trait::async_trait]
    impl crate::application::integrations::execution::DispatchAuthority for PanicAuth {
        async fn check(
            &self,
            _: &AuthorizedInvocation,
            _: &dyn crate::application::integrations::execution::CredentialDispatchGate,
        ) -> IntegrationResult<()> {
            panic!("direct call outside workflow must fail at validate")
        }
    }
    let outcome = journey
        .env
        .integrations
        .call_mcp(
            AuthorizedInvocation {
                calendar: None,
                sheets: None,
                authorization: crate::domain::integrations::authority::AuthorizationSnapshot {
                    account: account.id,
                    grant: grant.id,
                    client: grant.client.clone(),
                    binding: grant.binding.clone(),
                    app: grant.app.clone(),
                    app_policy: grant.app_policy.clone(),
                    destination: grant.destination.clone(),
                    account_authorization: account.authorization_revision,
                    grant_revision: grant.revision,
                    connection_revision: ConnectionRevision::new(active.revision).unwrap(),
                    catalog_revision: CatalogRevision::new(active.revision).unwrap(),
                },
                operation: OperationId::parse("get_values").unwrap(),
                target: OperationTarget::Mcp {
                    tool: McpToolName::try_from("get_values".to_owned()).unwrap(),
                    input_schema: active.discovered_tools[1].input_schema.clone(),
                    output_schema: active.discovered_tools[1].output_schema.clone(),
                },
                arguments: OperationArguments::new(json!({
                    "spreadsheetId": FILE_A,
                    "range": "Leads!A2:B5"
                }))
                .unwrap(),
                request_digest: [0u8; 32],
                correlation: crate::domain::integrations::CorrelationId::parse("direct-call")
                    .unwrap(),
                dispatch: DispatchId::new(Uuid::new_v4()),
                deadline: chrono::Utc::now() + chrono::Duration::seconds(30),
                cancellation: CancellationId::parse("direct-cancel").unwrap(),
                host_authority: HostAuthorityReference::parse("direct-host").unwrap(),
            },
            ExecutionContext {
                authority: Arc::new(PanicAuth),
                dispatch: Arc::new(PanicDispatch),
                cancellation: tokio_util::sync::CancellationToken::new(),
                response_bound: ResponseBound::Standard,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        outcome,
        ExecutionOutcome::PreDispatch {
            failure: PreDispatchFailure::Denied
        }
    ));
    assert_eq!(journey.server.counts().calls, calls_before);

    // 4. Native MCP SQL liveness (`native_mcp_tool_source_live`) refuses active sheets_mcp connection.
    let op_version: Uuid = sqlx::query_scalar(
        "SELECT version FROM workflow_mcp_operations WHERE company_id=$1 AND connection_id=$2 AND name='get_values' AND revoked_at IS NULL",
    )
    .bind(company_id)
    .bind(active.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let native_live: bool = sqlx::query_scalar("SELECT public.native_mcp_tool_source_live($1, $2)")
        .bind(company_id)
        .bind(json!({
            "binding": {
                "source": {
                    "kind": "mcp",
                    "connection": active.id,
                    "operation": "get_values",
                    "remote_name": "get_values",
                    "reviewed_version": op_version
                }
            },
            "input_schema": active.discovered_tools[1].input_schema,
            "output_schema": active.discovered_tools[1].output_schema,
            "policy": {"capability": "mcp.get_values", "policy_revision": active.revision, "effect": "read", "recovery": "reconcile"},
            "approval_required": false
        }))
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert!(
        !native_live,
        "native MCP must refuse Google Sheets connections"
    );

    // 4b. Direct agent/tool call path (`mcp_tool_request`) refuses active sheets_mcp connection with zero calls.
    {
        use crate::application::workflow::mcp::{McpActionPreparation, McpToolCall, McpToolTarget};
        let tool_req = journey
            .env
            .persistence
            .mcp_tool_request(
                crate::application::workflow::actions::ActionScope {
                    company: CompanyId::new(company_id),
                    run: RunId::new(inverted_run),
                    execution: ExecutionId::new(Uuid::new_v4()),
                },
                &McpToolCall {
                    target: McpToolTarget::Workflow {
                        slot: ResourceName::parse("sheets").unwrap(),
                    },
                    tool: TypeName::parse("get_values").unwrap(),
                    call: crate::application::workflow::actions::ModelToolCallId::parse("call-1")
                        .unwrap(),
                    arguments: json!({
                        "spreadsheetId": FILE_A,
                        "range": "Leads!A2:B5"
                    }),
                },
            )
            .await;
        assert!(
            tool_req.is_err(),
            "mcp_tool_request must refuse active sheets_mcp connections"
        );
        assert_eq!(journey.server.counts().calls, calls_before);
    }

    // 5. Permitted (FILE_A, get_values) and (FILE_B, append_values) DO succeed through google-sheets-v1 workflow!
    journey.server.script_sheets([
        json!({
            "content": [{"type": "text", "text": "read ok"}],
            "structuredContent": {"values": [["L-1", "Acme"]]},
            "isError": false
        }),
        json!({
            "content": [{"type": "text", "text": "append ok"}],
            "structuredContent": {"content": {"spreadsheetId": FILE_B, "updates": {"spreadsheetId": FILE_B, "updatedRows": 1}}},
            "isError": false
        }),
    ]);
    let (_, _, _, ok_read) = publish_bind_and_start_sheets_run(
        &journey,
        journey.fixture.owner.id,
        desk,
        active.id,
        "google-sheets-v1",
        "get_values",
        FILE_A,
        false,
    )
    .await
    .unwrap();
    drive_fixture(&journey, ok_read).await;

    let (_, _, _, ok_append) = publish_bind_and_start_sheets_run(
        &journey,
        journey.fixture.owner.id,
        desk,
        active.id,
        "google-sheets-v1",
        "append_values",
        FILE_B,
        true,
    )
    .await
    .unwrap();
    drive_fixture(&journey, ok_append).await;

    let calls = journey.server.sheets_calls();
    assert!(
        calls
            .iter()
            .any(|c| c["name"] == "get_values" && c["arguments"]["spreadsheetId"] == FILE_A)
    );
    assert!(
        calls
            .iter()
            .any(|c| c["name"] == "append_values" && c["arguments"]["spreadsheetId"] == FILE_B)
    );
}
