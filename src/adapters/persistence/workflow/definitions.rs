use super::{authority::*, rows::*, *};
use crate::application::ports::administration::ManagementTarget;
use crate::entities::department::DepartmentId;

pub(in crate::adapters::persistence) async fn read_draft(
    db: &mut PgConnection,
    company: CompanyId,
    workflow: WorkflowId,
) -> AppResult<Option<DraftState>> {
    sqlx::query_as::<_, DraftRow>(&format!(
        "SELECT {DRAFT_COLUMNS} FROM workflow_definitions \
        WHERE company_id = $1 AND id = $2 AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=workflow_definitions.company_id AND broker.workflow_id=workflow_definitions.id)"
    ))
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .fetch_optional(db)
    .await?
    .map(DraftRow::restore)
    .transpose()
}
async fn read_publication(
    db: &mut PgConnection,
    company: CompanyId,
    key: &IdempotencyKey,
) -> AppResult<Option<PublishedCommand>> {
    sqlx::query_as::<_, VersionRow>(&format!(
        "SELECT {VERSION_COLUMNS} FROM workflow_versions \
        WHERE company_id = $1 AND command_key = $2 AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=workflow_versions.company_id AND broker.version_id=workflow_versions.id)"
    ))
    .bind(company.as_uuid())
    .bind(key.as_str())
    .fetch_optional(db)
    .await?
    .map(VersionRow::restore)
    .transpose()
}

async fn event(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    actor: WorkflowActor,
    kind: &str,
    version: Option<VersionId>,
) -> AppResult<()> {
    // The role the definition is managed with as it now stands (Plan06 02B).
    let acting = super::super::administration::management_role_on(
        tx,
        actor.user_id(),
        draft.company(),
        crate::application::ports::administration::ManagementTarget::DefinitionCreation(
            draft.workflow(),
        ),
    )
    .await?;
    sqlx::query(
        "INSERT INTO workflow_definition_events \
        (company_id, workflow_id, id, revision, event_kind, actor_id, version_id, acting_role) \
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(draft.company().as_uuid())
    .bind(draft.workflow().as_uuid())
    .bind(Uuid::new_v4())
    .bind(revision(draft.revision().get())?)
    .bind(kind)
    .bind(actor.user_id())
    .bind(version.map(VersionId::as_uuid))
    .bind(acting.map(|role| role.to_string()))
    .execute(&mut **tx)
    .await?;
    Ok(())
}
async fn insert_draft(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    owner_agent: Option<Uuid>,
    managing_department: Option<DepartmentId>,
) -> AppResult<()> {
    let company_template = company_origin_columns(draft)?;
    sqlx::query(
        "INSERT INTO workflow_definitions \
        (company_id, id, revision, title, description, source, template_origin, owner_agent_id, \
         managing_department_id, company_template_id, company_template_revision) \
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(draft.company().as_uuid())
    .bind(draft.workflow().as_uuid())
    .bind(revision(draft.revision().get())?)
    .bind(draft.title())
    .bind(draft.description())
    .bind(draft.source())
    .bind(origin_json(draft)?)
    .bind(owner_agent)
    .bind(managing_department.map(DepartmentId::as_uuid))
    .bind(company_template.0)
    .bind(company_template.1)
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;
    Ok(())
}

#[async_trait]
impl WorkflowDraftCopies for PostgresPersistence {
    async fn insert_copy(&self, copy: PreparedTemplateCopy) -> AppResult<()> {
        let draft = copy.draft();
        let mut tx = management::begin(self, draft.company(), copy.actor()).await?;
        management::authorize_target_on(
            &mut tx,
            draft.company(),
            copy.actor(),
            ManagementTarget::DefinitionCreation(draft.workflow()),
        )
        .await?;
        let department = super::super::administration::creating_department_on(
            &mut tx,
            copy.actor().user_id(),
            draft.company(),
        )
        .await?;
        insert_copy_on(&mut tx, draft, copy.actor(), department).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// A template copy managed by `department`, with its event, under the caller's company lock: the
/// product's copy and a blueprint's per-binding copy (plan 10 p04, gate r2.1).
pub(in crate::adapters::persistence) async fn insert_copy_on(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    actor: WorkflowActor,
    department: DepartmentId,
) -> AppResult<()> {
    insert_draft(tx, draft, None, Some(department)).await?;
    event(tx, draft, actor, "copied", None).await
}

#[async_trait]
impl WorkflowDefinitions for PostgresPersistence {
    async fn draft(
        &self,
        company: CompanyId,
        workflow: WorkflowId,
    ) -> AppResult<Option<DraftState>> {
        read_draft(&mut *self.pool.acquire().await?, company, workflow).await
    }
    async fn publication(
        &self,
        company: CompanyId,
        key: &IdempotencyKey,
    ) -> AppResult<Option<PublishedCommand>> {
        read_publication(&mut *self.pool.acquire().await?, company, key).await
    }
    async fn selectable_version(
        &self,
        company: CompanyId,
        version: VersionId,
    ) -> AppResult<Option<Arc<PublishedBundle>>> {
        selectable_version_on(&mut *self.pool.acquire().await?, company, version).await
    }
    async fn save_draft(&self, command: PreparedDraft) -> AppResult<()> {
        let state = command.state();
        let company = state.draft.company();
        let mut tx = management::begin(self, company, command.actor()).await?;
        let target = if command.expected().is_none() {
            ManagementTarget::DefinitionCreation(state.draft.workflow())
        } else {
            ManagementTarget::Definition(state.draft.workflow())
        };
        management::authorize_target_on(&mut tx, company, command.actor(), target).await?;
        let creating_department = if command.expected().is_none() {
            Some(
                super::super::administration::creating_department_on(
                    &mut tx,
                    command.actor().user_id(),
                    company,
                )
                .await?,
            )
        } else {
            None
        };
        save_draft_on(
            &mut tx,
            &state.draft,
            command.actor(),
            command.expected(),
            state.archived,
            creating_department,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    async fn publish(&self, prepared: PreparedPublication) -> AppResult<Arc<PublishedBundle>> {
        let request = &prepared.command().request;
        let source = prepared.command().draft.source();
        let steps =
            crate::application::workflow::authoring::extract_model_step_labels_from_str(source);
        let bindings = if request.practice_moves.is_empty() {
            super::source_metadata::BoundModelSteps::default()
        } else {
            super::source_metadata::BoundModelSteps::load_on(
                &mut *self.pool.acquire().await?,
                request.target.company,
                request.target.workflow.as_uuid(),
            )
            .await?
        };
        let mut tx = management::begin(self, request.target.company, request.target.actor).await?;
        management::authorize_target_on(
            &mut tx,
            request.target.company,
            request.target.actor,
            ManagementTarget::Definition(request.target.workflow),
        )
        .await?;
        let bundle = publish_with_steps_on(&mut tx, &prepared, &steps, &bindings).await?;
        tx.commit().await?;
        Ok(bundle)
    }
}

/// Publish under the company lock the caller holds: replay by key, the draft comparison, the
/// publication checks (`supported_publication` at Publish, `verify_on`, `verify_children`), the
/// version and its event. `publish` and assistant provisioning (p08 D2.3) both use it.
pub(super) async fn publish_on(
    tx: &mut Transaction<'_, Postgres>,
    prepared: &PreparedPublication,
) -> AppResult<Arc<PublishedBundle>> {
    let command = prepared.command();
    let steps = crate::application::workflow::authoring::extract_model_step_labels_from_str(
        command.draft.source(),
    );
    let bindings = if command.request.practice_moves.is_empty() {
        super::source_metadata::BoundModelSteps::default()
    } else {
        super::source_metadata::BoundModelSteps::load_on(
            tx,
            command.draft.company(),
            command.draft.workflow().as_uuid(),
        )
        .await?
    };
    publish_with_steps_on(tx, prepared, &steps, &bindings).await
}

async fn publish_with_steps_on(
    tx: &mut Transaction<'_, Postgres>,
    prepared: &PreparedPublication,
    steps: &std::collections::BTreeMap<
        String,
        crate::application::workflow::authoring::ModelStepDescriptor,
    >,
    bindings: &super::source_metadata::BoundModelSteps,
) -> AppResult<Arc<PublishedBundle>> {
    let command = prepared.command();
    let request = &command.request;
    if let Some(saved) = read_publication(tx, request.target.company, &request.key).await? {
        if !saved.request.equivalent(request) {
            return Err(conflict());
        }
        return Ok(saved.bundle);
    }
    let current = read_draft(tx, request.target.company, request.target.workflow)
        .await?
        .ok_or_else(missing)?;
    if current.archived
        || current.draft != command.draft
        || current.draft.revision() != request.expected
    {
        return Err(conflict());
    }
    supported_publication(
        tx,
        &command.bundle,
        super::workflow_tools::ToolCheck::Publish,
    )
    .await?;
    // Agent/skill snapshots are compared with their durable rows at publish only (06-D5).
    super::agent_publication::verify_on(tx, &command.bundle, request.target.actor).await?;
    verify_children(tx, &command.bundle).await?;
    verify_selections_on(tx, command).await?;
    insert_version(tx, command, steps, bindings).await?;
    event(
        tx,
        &command.draft,
        request.target.actor,
        "published",
        Some(request.version),
    )
    .await?;
    Ok(command.bundle.clone())
}

/// One draft write and its event under the company lock the caller holds: a new draft, or the
/// next revision of the one at `expected`. `save_draft` and a department desk following its lead
/// (01DEP-P03-D9) both write through it.
pub(in crate::adapters::persistence) async fn save_draft_on(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    actor: WorkflowActor,
    expected: Option<DraftRevision>,
    archived: bool,
    managing_department: Option<DepartmentId>,
) -> AppResult<()> {
    match expected {
        None => insert_draft(tx, draft, None, managing_department).await?,
        Some(expected) => {
            let count = sqlx::query(
                "UPDATE workflow_definitions SET revision = $3, title = $4, \
                description = $5, source = $6, archived = $7 \
                WHERE company_id = $1 AND id = $2 AND revision = $8 AND NOT archived \
                  AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker \
                    WHERE broker.company_id=workflow_definitions.company_id \
                      AND broker.workflow_id=workflow_definitions.id)",
            )
            .bind(draft.company().as_uuid())
            .bind(draft.workflow().as_uuid())
            .bind(revision(draft.revision().get())?)
            .bind(draft.title())
            .bind(draft.description())
            .bind(draft.source())
            .bind(archived)
            .bind(revision(expected.get())?)
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if count != 1 {
                return Err(conflict());
            }
        }
    }
    event(
        tx,
        draft,
        actor,
        if archived { "archived" } else { "saved" },
        None,
    )
    .await
}

/// The draft write a template copy makes, with its event, under the caller's company lock.
pub(super) async fn insert_draft_on(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    actor: WorkflowActor,
    kind: &str,
    owner_agent: Option<Uuid>,
) -> AppResult<()> {
    insert_draft(tx, draft, owner_agent, None).await?;
    event(tx, draft, actor, kind, None).await
}

/// A checked installation already bound the new definition to its actual owning unit.
pub(super) async fn insert_setup_draft_on(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    actor: WorkflowActor,
    managing: DepartmentId,
    owner_agent: Option<Uuid>,
) -> AppResult<()> {
    insert_draft(tx, draft, owner_agent, Some(managing)).await?;
    event(tx, draft, actor, "saved", None).await
}

async fn verify_children(
    tx: &mut Transaction<'_, Postgres>,
    bundle: &PublishedBundle,
) -> AppResult<()> {
    // The bounded immutable closure was checked by the bundle codec. Each direct
    // child must already be a real selectable publication, not caller-created facts.
    for child in bundle.children().values() {
        let hash: Option<String> = sqlx::query_scalar(
            "SELECT version.content_hash FROM workflow_versions AS version \
            JOIN workflow_definitions AS definition ON definition.company_id = version.company_id \
                AND definition.id = version.workflow_id \
            WHERE version.company_id = $1 AND version.id = $2 AND NOT definition.archived",
        )
        .bind(bundle.company_id().as_uuid())
        .bind(child.compiled().graph().definition().version_id.as_uuid())
        .fetch_optional(&mut **tx)
        .await?;
        if hash.as_deref() != Some(child.content_hash().as_str()) {
            return Err(conflict());
        }
    }
    Ok(())
}
async fn verify_selections_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PublishedCommand,
) -> AppResult<()> {
    if command.selections.http.is_empty() && command.selections.mcp.is_empty() {
        return Ok(());
    }
    let company = command.draft.company();
    let reach = crate::adapters::persistence::unit_resources::DefinitionReachTarget::Workflow(
        crate::application::workflow::reads::PublicationReach {
            workflow: command.draft.workflow(),
            author: command.request.target.actor.user_id(),
        },
    );
    let http_requests: Vec<super::http::HttpPublicationSelection> = command
        .selections
        .http
        .iter()
        .map(|sel| super::http::HttpPublicationSelection {
            connection: sel.connection_id,
            slot: sel.slot.clone(),
            operation: sel.operation_name.clone(),
        })
        .collect();
    let mcp_requests: Vec<super::mcp::McpPublicationSelection> = command
        .selections
        .mcp
        .iter()
        .map(|sel| super::mcp::McpPublicationSelection {
            connection: sel.connection_id,
            slot: sel.slot.clone(),
            tool: sel.tool_name.clone(),
        })
        .collect();
    let map_drift = |error: AppError| match error {
        AppError::NotFound(_)
        | AppError::BadRequest(_)
        | AppError::Conflict(_)
        | AppError::ResourceOutsideUnit(_) => {
            AppError::Conflict("Workflow publication selections changed during publication".into())
        }
        other => other,
    };
    let (http_tools, _) = super::http::capture_publication_on(
        tx,
        company,
        reach,
        command.draft.source(),
        &http_requests,
        super::CaptureLockMode::ForShare,
    )
    .await
    .map_err(map_drift)?;
    let (mcp_tools, mcp_selections) = super::mcp::capture_publication_on(
        tx,
        company,
        reach,
        command.draft.source(),
        &mcp_requests,
        super::CaptureLockMode::ForShare,
    )
    .await
    .map_err(map_drift)?;
    if mcp_selections != command.selections.mcp {
        return Err(AppError::Conflict(
            "Workflow publication selections changed during publication".into(),
        ));
    }
    let frozen: Vec<serde_json::Value> = command
        .bundle
        .snapshots()
        .tools
        .iter()
        .map(|tool| serde_json::to_value(tool).map_err(|_| invalid()))
        .collect::<AppResult<_>>()?;
    for current in http_tools.into_iter().chain(mcp_tools) {
        let value = serde_json::to_value(&current).map_err(|_| invalid())?;
        if !frozen.iter().any(|tool| tool == &value) {
            return Err(AppError::Conflict(
                "Workflow publication selections changed during publication".into(),
            ));
        }
    }
    Ok(())
}

async fn insert_version(
    tx: &mut Transaction<'_, Postgres>,
    command: &PublishedCommand,
    steps: &std::collections::BTreeMap<
        String,
        crate::application::workflow::authoring::ModelStepDescriptor,
    >,
    bindings: &super::source_metadata::BoundModelSteps,
) -> AppResult<()> {
    let request = &command.request;
    let draft = &command.draft;
    let canonical_moves = crate::application::workflow::lifecycle::canonicalize_practice_moves(
        &request.practice_moves,
    );
    crate::adapters::persistence::learning::fold::apply_publish_practice_moves_on(
        tx,
        draft.company(),
        draft.workflow(),
        request.target.actor,
        steps,
        bindings,
        &canonical_moves,
    )
    .await?;
    crate::adapters::persistence::skill::revisions::check_workflow_publish_step_skills_on(
        tx,
        draft.company(),
        draft.workflow().as_uuid(),
        steps,
    )
    .await?;
    let practice_moves_json = serde_json::to_value(&canonical_moves).map_err(|_| invalid())?;
    sqlx::query(
        "INSERT INTO workflow_versions (company_id, workflow_id, id, draft_revision, command_key, \
        actor_id, title, description, source, template_origin, bundle, content_hash, agent_ids, \
        max_context_bytes, practice_moves, google_tools) \
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(draft.company().as_uuid())
    .bind(draft.workflow().as_uuid())
    .bind(request.version.as_uuid())
    .bind(revision(draft.revision().get())?)
    .bind(request.key.as_str())
    .bind(request.target.actor.user_id())
    .bind(draft.title())
    .bind(draft.description())
    .bind(draft.source())
    .bind(origin_json(draft)?)
    .bind(store_bundle(&command.bundle)?)
    .bind(command.bundle.content_hash().as_str())
    .bind(
        command
            .bundle
            .frozen_agent_ids()
            .into_iter()
            .collect::<Vec<Uuid>>(),
    )
    // Finding 03 #7: the version's input limit, which webhook ingress checks against.
    .bind(crate::application::workflow::publication::version_context_limit(&command.bundle)?)
    .bind(practice_moves_json)
    .bind(super::rows::project_google_tools(&command.bundle)?)
    .execute(&mut **tx)
    .await
    .map_err(write_error)?;
    let mut selections = command.selections.clone();
    selections.sort_canonical();
    for (index, selection) in selections.http.iter().enumerate() {
        let position = i16::try_from(index).map_err(|_| invalid())?;
        sqlx::query(
            "INSERT INTO workflow_version_http_selections \
             (company_id, version_id, \"position\", slot_name, connection_id, operation_name) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(draft.company().as_uuid())
        .bind(request.version.as_uuid())
        .bind(position)
        .bind(selection.slot.as_ref().map(|slot| slot.as_str()))
        .bind(selection.connection_id)
        .bind(selection.operation_name.as_str())
        .execute(&mut **tx)
        .await
        .map_err(write_error)?;
    }
    for (index, selection) in selections.mcp.iter().enumerate() {
        let position = i16::try_from(index).map_err(|_| invalid())?;
        sqlx::query(
            "INSERT INTO workflow_version_mcp_selections \
             (company_id, version_id, \"position\", slot_name, connection_id, tool_name, google_evidence) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(draft.company().as_uuid())
        .bind(request.version.as_uuid())
        .bind(position)
        .bind(selection.slot.as_str())
        .bind(selection.connection_id)
        .bind(selection.tool_name.as_str())
        .bind(selection.google_evidence.as_ref().map(sqlx::types::Json))
        .execute(&mut **tx)
        .await
        .map_err(write_error)?;
    }
    Ok(())
}

/// A version a binding may select: of a definition that is not archived, and not a native MCP
/// broker's. The binding lifecycle's check, on the caller's connection so a blueprint apply runs
/// it in its transaction (plan 10 p04, gate r2.2).
pub(in crate::adapters::persistence) async fn selectable_version_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    version: VersionId,
) -> AppResult<Option<Arc<PublishedBundle>>> {
    let query = format!(
        "SELECT {VERSION_COLUMNS} FROM workflow_versions \
        WHERE company_id = $1 AND id = $2 AND EXISTS \
        (SELECT 1 FROM workflow_definitions AS definition \
         WHERE definition.company_id = workflow_versions.company_id \
           AND definition.id = workflow_versions.workflow_id AND NOT definition.archived) AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=workflow_versions.company_id AND broker.version_id=workflow_versions.id)"
    );
    sqlx::query_as::<_, VersionRow>(&query)
        .bind(company.as_uuid())
        .bind(version.as_uuid())
        .fetch_optional(&mut *db)
        .await?
        .map(|row| row.restore().map(|command| command.bundle))
        .transpose()
}
