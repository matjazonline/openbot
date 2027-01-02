use super::*;
use crate::application::workflow::actions::FrozenAction;
use crate::application::workflow::{gmail::PublishedTool, reads::RunRerun};
use crate::{
    application::{
        integrations::{
            manifests::{CALENDAR_MCP_ENDPOINT, GMAIL_MCP_ENDPOINT, GoogleMcpTool},
            screening,
        },
        workflow::{
            decisions::hex_digest, google_selection::GoogleSelection,
            lifecycle::GoogleMcpSelectionEvidence,
        },
    },
    domain::integrations::{AppPolicyDigest, authority::AuthorizationSnapshot},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Serialize)]
struct Operation {
    slot_name: String,
    tool_name: String,
    connection_id: Uuid,
    google_evidence: sqlx::types::Json<GoogleMcpSelectionEvidence>,
}

async fn operations_on(
    db: &mut PgConnection,
    company: CompanyId,
    version: VersionId,
) -> AppResult<Vec<Operation>> {
    #[derive(sqlx::FromRow)]
    struct EvidenceRow {
        slot_name: String,
        tool_name: String,
        connection_id: Option<Uuid>,
        google_evidence: Value,
    }

    // Keep storage decoding separate so malformed reviewed evidence is stale, while a
    // failed database fetch still surfaces as a database error.
    let rows = sqlx::query_as::<_, EvidenceRow>(
        "SELECT slot_name,tool_name,connection_id,google_evidence
         FROM workflow_version_mcp_selections
         WHERE company_id=$1 AND version_id=$2 AND google_evidence IS NOT NULL
         ORDER BY connection_id,tool_name,slot_name LIMIT 65",
    )
    .bind(company.as_uuid())
    .bind(version.as_uuid())
    .fetch_all(db)
    .await?;
    if rows.len() > 64 {
        return Err(stale());
    }
    rows.into_iter()
        .map(|row| {
            let evidence = serde_json::from_value(row.google_evidence).map_err(|_| stale())?;
            Ok(Operation {
                slot_name: row.slot_name,
                tool_name: row.tool_name,
                connection_id: row.connection_id.ok_or_else(stale)?,
                google_evidence: sqlx::types::Json(evidence),
            })
        })
        .collect()
}

async fn matching_bundle_operations_on(
    db: &mut PgConnection,
    bundle: &PublishedBundle,
) -> AppResult<Vec<Operation>> {
    matching_operations_on(
        db,
        bundle.company_id(),
        bundle.compiled().graph().definition().version_id,
        &bundle.snapshots().google_tools,
    )
    .await
}

async fn matching_operations_on(
    db: &mut PgConnection,
    company: CompanyId,
    version: VersionId,
    tools: &[PublishedTool],
) -> AppResult<Vec<Operation>> {
    let rows = operations_on(db, company, version).await?;
    let mut expected: BTreeMap<_, _> = tools
        .iter()
        .map(|tool| ((tool.slot.as_str(), tool.name.as_str()), &tool.app))
        .collect();
    if expected.len() != tools.len() || rows.len() != tools.len() {
        return Err(stale());
    }
    for row in &rows {
        let auth = &row.google_evidence.authorization;
        if expected.remove(&(row.slot_name.as_str(), row.tool_name.as_str())) != Some(&auth.app)
            || GoogleMcpTool::for_app(&auth.app, &row.tool_name)
                .map_err(|_| stale())?
                .endpoint()
                != auth.destination.as_str()
        {
            return Err(stale());
        }
    }
    Ok(rows)
}

#[derive(Clone, Copy)]
pub(super) struct GoogleRerun {
    pub(super) mode: RunRerun,
    pub(super) is_write: bool,
}

impl GoogleRerun {
    const BLOCKED: Self = Self {
        mode: RunRerun::Blocked,
        is_write: false,
    };
}

pub(super) const VERSION_GOOGLE_TOOLS: &str =
    "SELECT google_tools FROM workflow_versions WHERE company_id=$1 AND id=$2";

pub(super) async fn version_google_rerun_on(
    db: &mut PgConnection,
    company: CompanyId,
    version: VersionId,
    has_pin: Option<bool>,
) -> AppResult<GoogleRerun> {
    let projection = sqlx::query_scalar(VERSION_GOOGLE_TOOLS)
        .bind(company.as_uuid())
        .bind(version.as_uuid())
        .fetch_optional(&mut *db)
        .await?;
    stored_google_rerun_on(db, company, version, projection, has_pin).await
}

#[cfg(test)]
pub(crate) async fn original_rerun_mode_for_test(
    db: &mut PgConnection,
    company: CompanyId,
    version: VersionId,
    has_pin: bool,
) -> AppResult<RunRerun> {
    Ok(version_google_rerun_on(db, company, version, Some(has_pin))
        .await?
        .mode)
}

pub(super) async fn stored_google_rerun_on(
    db: &mut PgConnection,
    company: CompanyId,
    version: VersionId,
    projection: Option<Value>,
    has_pin: Option<bool>,
) -> AppResult<GoogleRerun> {
    let Some(Value::Array(items)) = projection else {
        return Ok(GoogleRerun::BLOCKED);
    };
    if !items.iter().all(Value::is_object) {
        return Ok(GoogleRerun::BLOCKED);
    }
    let Ok(tools) = serde_json::from_value::<Vec<PublishedTool>>(Value::Array(items)) else {
        return Ok(GoogleRerun::BLOCKED);
    };
    google_rerun_on(db, company, version, &tools, has_pin).await
}

pub(super) async fn google_rerun_on(
    db: &mut PgConnection,
    company: CompanyId,
    version: VersionId,
    tools: &[PublishedTool],
    has_pin: Option<bool>,
) -> AppResult<GoogleRerun> {
    let mut result = GoogleRerun::BLOCKED;
    let mut unknown = false;
    let mut calendar_read = false;
    let mut calendar_event = false;
    for tool in tools {
        match GoogleMcpTool::for_app(&tool.app, tool.name.as_str()) {
            Ok(operation) => {
                result.is_write |= !operation.read_only();
                calendar_event |= operation == GoogleMcpTool::GetEvent;
                calendar_read |= operation.endpoint() == CALENDAR_MCP_ENDPOINT;
            }
            Err(_) => unknown = true,
        }
    }
    let sheets_only = !tools.is_empty()
        && tools
            .iter()
            .all(|tool| crate::application::integrations::manifests::is_sheets_mcp_app(&tool.app));
    // A stored write stays a write even when its review row or selection pin has gone missing.
    // Sheets read-only workflows have no dynamic mailbox selection pin (`has_pin == Some(false)`).
    if result.is_write
        || unknown
        || (!sheets_only && has_pin.is_some_and(|present| present == tools.is_empty()))
    {
        return Ok(result);
    }
    result.mode = match matching_operations_on(db, company, version, tools).await {
        Ok(_) if tools.is_empty() || sheets_only => RunRerun::Standard,
        Ok(_) if calendar_event => RunRerun::CalendarEventSelection,
        Ok(_) if calendar_read => RunRerun::CalendarRead(version),
        Ok(_) => RunRerun::GoogleRead(version),
        Err(AppError::Conflict(_) | AppError::BadRequest(_)) => RunRerun::Blocked,
        Err(error) => return Err(error),
    };
    Ok(result)
}

pub(super) async fn validate_graph_on(
    db: &mut PgConnection,
    bundle: &PublishedBundle,
) -> AppResult<()> {
    let rows = matching_bundle_operations_on(db, bundle).await?;
    let selections = rows
        .into_iter()
        .map(|row| {
            Ok(
                crate::application::workflow::lifecycle::PublishedMcpSelection {
                    slot: crate::domain::workflow::ResourceName::parse(row.slot_name)
                        .map_err(|_| invalid())?,
                    connection_id: row.connection_id,
                    tool_name: TypeName::parse(row.tool_name).map_err(|_| invalid())?,
                    google_evidence: Some(row.google_evidence.0),
                },
            )
        })
        .collect::<AppResult<Vec<_>>>()?;
    crate::application::workflow::calendar::validate_graph(bundle, &selections)?;
    crate::application::workflow::gmail::validate_graph(bundle, &selections)
}

pub(super) fn command_pin(command: &PreparedAdmission) -> AppResult<Option<Value>> {
    command
        .selection()
        .map(|selection| {
            let revision = command.expected_binding_revision().ok_or_else(stale)?;
            Ok(json!({"version":1,"binding_revision":revision.get(),"selection":selection}))
        })
        .transpose()
}

fn stale() -> AppError {
    AppError::Conflict(
        "Mail selection changed. Open the binding and select the message again".into(),
    )
}

pub(super) struct Predecessor {
    authorization: AuthorizationSnapshot,
    tool: GoogleMcpTool,
    output: Value,
    arguments: Value,
    input: Value,
}

pub(super) async fn predecessor_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
) -> AppResult<Option<Predecessor>> {
    let Some((run, execution)) = command.selection().and_then(GoogleSelection::predecessor) else {
        return Ok(None);
    };
    let association = association_columns(command.association());
    let saved: Option<(Value, Value, Value, Value)> = sqlx::query_as(
        "SELECT execution.committed_output,intent.operation,receipt.result,run.input
         FROM workflow_runs AS run
         JOIN workflow_executions AS execution ON execution.company_id=run.company_id AND execution.run_id=run.id
         JOIN workflow_action_intents AS intent ON intent.company_id=execution.company_id AND intent.run_id=run.id
              AND intent.execution_id=execution.id
         JOIN workflow_action_receipts AS receipt ON receipt.company_id=intent.company_id AND receipt.run_id=run.id
              AND receipt.execution_id=execution.id AND receipt.invocation_id=intent.id AND receipt.argument_digest=intent.argument_digest
         WHERE run.company_id=$1 AND run.id=$2 AND execution.id=$3 AND run.actor_id=$4
           AND run.channel_id IS NOT DISTINCT FROM $5 AND run.principal_id IS NOT DISTINCT FROM $6
           AND run.thread_id IS NOT DISTINCT FROM $7 AND run.state='succeeded' AND execution.committed_route='success'
           AND run.google_selection IS NOT NULL AND NOT run.requires_meta_financial_scope
           AND run.meta_financial_scope IS NULL
         FOR SHARE OF run,execution",
    ).bind(command.company_id().as_uuid()).bind(run.as_uuid()).bind(execution.as_uuid())
        .bind(command.actor().user_id()).bind(association.channel_id).bind(association.principal_id)
        .bind(association.thread_id).fetch_optional(&mut **tx).await?;
    let (output, operation, receipt, input) = saved.ok_or_else(stale)?;
    // Admission holds company authority and the predecessor run lock here.
    let visibility = super::super::view_visibility::run_levels_on(
        &mut **tx,
        command.company_id(),
        command.actor(),
        &[run.as_uuid()],
    )
    .await?;
    if !visibility
        .get(&run.as_uuid())
        .is_some_and(|levels| levels.is_visible())
    {
        return Err(stale());
    }
    let frozen = FrozenAction::restore(operation)?;
    let authorization = frozen
        .request()
        .context
        .integration
        .clone()
        .ok_or_else(stale)?;
    let tool = GoogleMcpTool::for_app(&authorization.app, frozen.operation_key().as_str())?;
    if receipt != output {
        return Err(stale());
    }
    Ok(Some(Predecessor {
        authorization,
        tool,
        output,
        arguments: frozen.request().arguments.clone(),
        input,
    }))
}

pub(super) async fn verify_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    predecessor: Option<Predecessor>,
) -> AppResult<()> {
    let operations = matching_bundle_operations_on(tx, command.binding().bundle()).await?;
    if operations.is_empty() {
        return if command.selection().is_none() {
            Ok(())
        } else {
            Err(stale())
        };
    }
    let has_gmail_or_calendar = operations.iter().any(|row| {
        matches!(
            row.google_evidence.authorization.destination.as_str(),
            GMAIL_MCP_ENDPOINT | CALENDAR_MCP_ENDPOINT
        )
    });
    if !has_gmail_or_calendar {
        // Sheets workflows pin their files and tools in the published version and connection
        // policy, and may start manually or on schedule without a dynamic mailbox selection.
        if command.selection().is_none() {
            return Ok(());
        }
        let selection = command.selection().ok_or_else(stale)?;
        if command.expected_binding_revision() != Some(command.binding().revision()) {
            return Err(stale());
        }
        let (accepted, shown) = selection.digests();
        if !screening::current_acceptance(Some(accepted.as_str())) {
            return Err(stale());
        }
        let evidence =
            evidence_on(tx, command.binding(), command.association(), &operations).await?;
        if shown != &evidence.digest {
            return Err(stale());
        }
        return Ok(());
    }
    if !matches!(command.trigger().source(), TriggerSource::Manual)
        || command.history_session().is_some()
    {
        return Err(stale());
    }
    let selection = command.selection().ok_or_else(stale)?;
    if command.expected_binding_revision() != Some(command.binding().revision()) {
        return Err(stale());
    }
    let (accepted, shown) = selection.digests();
    if !screening::current_acceptance(Some(accepted.as_str())) {
        return Err(stale());
    }
    let evidence = evidence_on(tx, command.binding(), command.association(), &operations).await?;
    if shown != &evidence.digest {
        return Err(stale());
    }
    if let Some(calendar) = operations
        .iter()
        .find(|row| row.google_evidence.authorization.destination.as_str() == CALENDAR_MCP_ENDPOINT)
    {
        verify_calendar_selection(command, &operations, calendar, predecessor.as_ref())?;
        if !operations.iter().any(|row| row.slot_name == "mail") {
            return Ok(());
        }
    }
    let mail = operations
        .iter()
        .find(|row| row.google_evidence.authorization.destination.as_str() == GMAIL_MCP_ENDPOINT);
    if let Some(mail) = mail {
        use crate::application::workflow::gmail;
        let has_tool = |name| operations.iter().any(|row| row.tool_name == name);
        let input = command.input();
        let correct = match (selection, predecessor) {
            (GoogleSelection::Search { .. }, None) => {
                has_tool("search_threads") && input["page_token"].is_null()
            }
            (GoogleSelection::Direct { .. }, None) if has_tool("get_thread") => {
                gmail::identifier(&input["thread_id"]).is_ok()
            }
            (GoogleSelection::Direct { .. }, None) if has_tool("get_message") => {
                gmail::identifier(&input["message_id"]).is_ok()
                    && gmail::optional_thread(&input["thread_id"]).is_ok()
                    && (!has_tool("create_draft") || gmail::recipient(&input["recipient"]).is_ok())
            }
            (selection, Some(prior))
                if prior.authorization == mail.google_evidence.authorization =>
            {
                match (selection, prior.tool) {
                    (GoogleSelection::Page { .. }, GoogleMcpTool::SearchThreads)
                        if has_tool("search_threads") =>
                    {
                        let found = gmail::search(&prior.output)?;
                        !found["next_page_token"].is_null()
                            && input["page_token"] == found["next_page_token"]
                            && input["query"] == prior.arguments["query"]
                    }
                    (GoogleSelection::SearchResult { .. }, GoogleMcpTool::SearchThreads)
                        if has_tool("get_thread") =>
                    {
                        let found = gmail::search(&prior.output)?;
                        found["threads"].as_array().is_some_and(|threads| {
                            threads
                                .iter()
                                .any(|thread| thread["id"] == input["thread_id"])
                        })
                    }
                    (GoogleSelection::Thread { .. }, GoogleMcpTool::GetThread)
                        if has_tool("get_message") =>
                    {
                        let found = gmail::thread(&prior.output, &input["thread_id"])?;
                        found["messages"].as_array().is_some_and(|messages| {
                            messages.iter().any(|message| {
                                message["id"] == input["message_id"]
                                    && (!has_tool("create_draft")
                                        || message["sender"] == input["recipient"]
                                            && gmail::recipient(&input["recipient"]).is_ok())
                            })
                        })
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        if !correct {
            return Err(stale());
        }
    }
    Ok(())
}

fn calendar_selection_changed() -> AppError {
    AppError::Conflict(
        "Calendar selection changed. Open the binding and select the input again".into(),
    )
}

fn verify_calendar_selection(
    command: &PreparedAdmission,
    operations: &[Operation],
    calendar: &Operation,
    prior: Option<&Predecessor>,
) -> AppResult<()> {
    use crate::application::integrations::calendar::{Booking, Suggestion, Window, list_result};
    use crate::application::integrations::manifests::GoogleMailboxAddress;

    let input = command.input();
    let args = &input["arguments"];
    let selection = command.selection().ok_or_else(calendar_selection_changed)?;
    let auth = &calendar.google_evidence.authorization;
    let has = |tool: &str| operations.iter().any(|row| row.tool_name == tool);
    let operation = GoogleMcpTool::for_app(&auth.app, &calendar.tool_name)?;
    let correct = match (selection, prior) {
        (GoogleSelection::Direct { .. } | GoogleSelection::Search { .. }, None)
            if operation == GoogleMcpTool::ListEvents =>
        {
            Window::parse_for_input(args)?;
            operation.validate_arguments(args)?;
            args.get("pageToken").is_none()
                && input
                    .get("cursor_history")
                    .is_none_or(|value| value == &json!([]))
        }
        (GoogleSelection::Direct { .. }, None) if has("suggest_time") => {
            Window::parse_for_input(args)?;
            if has("create_event") {
                Window::parse_for_input(&input["event"])?;
            }
            GoogleMcpTool::SuggestTime.validate_arguments(args)?;
            let owner = GoogleMailboxAddress::parse(
                input["calendar_owner"]
                    .as_str()
                    .ok_or_else(calendar_selection_changed)?,
            )?;
            Suggestion::parse(args)?.check_owner(&owner)?;
            !has("create_event") || Booking::parse(&input["event"])?.guard(owner)? == *args
        }
        (GoogleSelection::Page { .. }, Some(prior))
            if operation == GoogleMcpTool::ListEvents
                && prior.tool == GoogleMcpTool::ListEvents
                && &prior.authorization == auth =>
        {
            Window::parse_for_input(args)?;
            operation.validate_arguments(args)?;
            let result = list_result(&prior.output, &prior.arguments)?;
            calendar_continuation(&result, &prior.arguments, &prior.input)?.is_some_and(
                |expected| {
                    *args == expected["arguments"]
                        && input["cursor_history"] == expected["cursor_history"]
                },
            )
        }
        (GoogleSelection::SearchResult { .. }, Some(prior))
            if operation == GoogleMcpTool::GetEvent
                && prior.tool == GoogleMcpTool::ListEvents
                && &prior.authorization == auth =>
        {
            operation.validate_arguments(args)?;
            let result = list_result(&prior.output, &prior.arguments)?;
            result["events"]
                .as_array()
                .is_some_and(|events| events.iter().any(|event| event["id"] == args["eventId"]))
                && input["display_window"] == prior.arguments
        }
        _ => false,
    };
    if correct {
        Ok(())
    } else {
        Err(calendar_selection_changed())
    }
}

fn calendar_cursor_history(input: &Value) -> AppResult<&[Value]> {
    match input.get("cursor_history") {
        None => Ok(&[]),
        Some(value) => value.as_array().map(Vec::as_slice).ok_or_else(stale),
    }
}

pub(super) fn calendar_continuation(
    projection: &Value,
    arguments: &Value,
    input: &Value,
) -> AppResult<Option<Value>> {
    let history = calendar_cursor_history(input)?;
    let Some(token) = projection["next_page_token"].as_str() else {
        return Ok(None);
    };
    if history.len() >= 9 || history.iter().any(|cursor| cursor == token) {
        return Ok(None);
    }
    let mut arguments = arguments.clone();
    arguments["pageToken"] = json!(token);
    let mut history = history.to_vec();
    history.push(json!(token));
    Ok(Some(
        json!({"arguments":arguments,"cursor_history":history}),
    ))
}

#[derive(Serialize)]
pub(crate) struct BindingEvidence {
    pub(crate) revision: u64,
    pub(crate) binding_id: WorkflowBindingId,
    pub(crate) digest: AppPolicyDigest,
    pub(crate) accounts: Vec<String>,
    pub(crate) accounts_by_slot: std::collections::BTreeMap<String, String>,
    #[serde(skip)]
    pub(crate) gmail_authorization: Option<AuthorizationSnapshot>,
    #[serde(skip)]
    pub(crate) calendar_authorization: Option<AuthorizationSnapshot>,
    pub(crate) operations: Vec<String>,
    pub(crate) screening_policy_digest: String,
    pub(crate) screening_disclosure: &'static str,
}

async fn evidence_on(
    tx: &mut Transaction<'_, Postgres>,
    binding: &crate::application::workflow::binding::ConfiguredBinding,
    association: RelatedAssociation,
    operations: &[Operation],
) -> AppResult<BindingEvidence> {
    let company = binding.company_id();
    let version = binding.bundle().compiled().graph().definition().version_id;
    let mut accounts = std::collections::BTreeMap::new();
    let mut accounts_by_slot = std::collections::BTreeMap::new();
    let mut gmail_authorization = None;
    for row in operations {
        let id = binding
            .resources()
            .iter()
            .find(|(slot, _)| slot.as_str() == row.slot_name)
            .map(|(_, resource)| resource.as_uuid())
            .ok_or_else(stale)?;
        if id != row.connection_id {
            return Err(stale());
        }
        let connection = mcp::connection_on(tx, company, id)
            .await?
            .ok_or_else(stale)?;
        let tool = binding
            .bundle()
            .snapshots()
            .tools
            .iter()
            .find(|tool| {
                tool.contract
                    .connection
                    .as_ref()
                    .is_some_and(|slot| slot.as_str() == row.slot_name)
                    && tool.contract.name.as_str() == row.tool_name
            })
            .ok_or_else(stale)?;
        mcp::check_selection_on(tx, &connection, version, tool).await?;
        let authorization = &row.google_evidence.authorization;
        crate::adapters::persistence::integrations::PostgresVault::lock_google_selection_on(
            tx,
            authorization,
        )
        .await?;
        let label =
            crate::adapters::persistence::integrations::PostgresVault::google_mailbox_label_on(
                tx,
                authorization,
            )
            .await?;
        accounts.insert(authorization.account.as_uuid(), label.clone());
        accounts_by_slot.insert(row.slot_name.clone(), label);
        if authorization.destination.as_str() == GMAIL_MCP_ENDPOINT {
            if gmail_authorization.is_some_and(|previous| previous != authorization) {
                return Err(stale());
            }
            gmail_authorization = Some(authorization);
        }
    }
    let digest = selection_digest(
        version,
        binding.id(),
        binding.revision().get(),
        association_columns(association),
        operations,
    )?;
    Ok(BindingEvidence {
        revision: binding.revision().get(),
        binding_id: binding.id(),
        digest,
        accounts: accounts.into_values().collect(),
        accounts_by_slot,
        gmail_authorization: gmail_authorization.cloned(),
        calendar_authorization: operations.iter().find_map(|operation| {
            let authorization = &operation.google_evidence.authorization;
            (authorization.destination.as_str() == CALENDAR_MCP_ENDPOINT)
                .then(|| authorization.clone())
        }),
        operations: operations.iter().map(|row| row.tool_name.clone()).collect(),
        screening_policy_digest: screening::disclosure_digest(),
        screening_disclosure: screening::DISCLOSURE,
    })
}

fn selection_digest(
    version: VersionId,
    binding: WorkflowBindingId,
    revision: u64,
    columns: association::AssociationColumns,
    operations: &[Operation],
) -> AppResult<AppPolicyDigest> {
    Ok(AppPolicyDigest::parse(hex_digest(&json!({
        "version_id":version,"binding_id":binding,"binding_revision":revision,
        "channel_id":columns.channel_id,"principal_id":columns.principal_id,"thread_id":columns.thread_id,
        "operations":operations,
    }))?)?)
}

pub(super) async fn check_saved_pin_on(
    db: &mut PgConnection,
    scope: crate::application::workflow::actions::ActionScope,
    pin: &Value,
) -> AppResult<()> {
    let selection: GoogleSelection =
        serde_json::from_value(pin.get("selection").cloned().ok_or_else(stale)?)
            .map_err(|_| stale())?;
    if pin["version"].as_u64() != Some(1)
        || !screening::current_acceptance(Some(selection.digests().0.as_str()))
    {
        return Err(stale());
    }
    let (version, binding, revision, channel_id, principal_id, thread_id): (
        Uuid,
        Uuid,
        i64,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
    ) = sqlx::query_as(
        "SELECT version_id,binding_id,binding_revision,channel_id,principal_id,thread_id
         FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    let revision = u64::try_from(revision).map_err(|_| invalid())?;
    let version = VersionId::new(version);
    let operations = operations_on(db, scope.company, version).await?;
    let digest = selection_digest(
        version,
        WorkflowBindingId::new(binding),
        revision,
        association::AssociationColumns {
            channel_id,
            principal_id,
            thread_id,
        },
        &operations,
    )?;
    if operations.is_empty()
        || pin["binding_revision"].as_u64() != Some(revision)
        || pin
            .pointer("/selection/binding_digest")
            .and_then(Value::as_str)
            != Some(digest.as_str())
    {
        return Err(stale());
    }
    Ok(())
}

impl PostgresPersistence {
    pub(crate) async fn google_binding_evidence(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        binding: WorkflowBindingId,
    ) -> AppResult<Option<BindingEvidence>> {
        let mut tx = self.pool.begin().await?;
        let revision: Option<i64> = sqlx::query_scalar(
            "SELECT c.revision FROM workflow_bindings b JOIN workflow_binding_revisions c
               ON (c.company_id,c.binding_id,c.revision)=(b.company_id,b.id,b.configuration_revision)
             WHERE (b.company_id,b.id)=($1,$2) AND NOT c.requires_meta_financial_scope
               AND NOT EXISTS(SELECT FROM workflow_meta_financial_scopes s WHERE (s.company_id,s.binding_id,s.binding_revision)=(c.company_id,c.binding_id,c.revision))",
        )
        .bind(company.as_uuid()).bind(binding.as_uuid()).fetch_optional(&mut *tx).await?;
        let Some(revision) = revision else {
            return Ok(None);
        };
        let revision = u64::try_from(revision)
            .ok()
            .and_then(BindingRevision::new)
            .ok_or_else(missing)?;
        let state = binding_rows::read_binding_at(&mut tx, company, binding, Some(revision))
            .await?
            .ok_or_else(missing)?;
        association::authorize_association(&mut tx, company, actor, state.association).await?;
        if !super::admission_binding::binding_is_selectable(&mut tx, &state).await? {
            return Ok(None);
        }
        let operations =
            matching_bundle_operations_on(&mut tx, state.configuration.bundle()).await?;
        if operations.is_empty() {
            return Ok(None);
        }
        let evidence = evidence_on(
            &mut tx,
            &state.configuration,
            state.association,
            &operations,
        )
        .await?;
        tx.commit().await?;
        Ok(Some(evidence))
    }
}
