//! The workflow writes a blueprint apply makes (plan 10 p04, gate `10B-P04-D1` D1.4), each on
//! the apply's transaction under the company lock the department-write prefix took, through the
//! owners desk provisioning and the binding lifecycle use.
use super::native::{NativeWorkflow, WorkflowProvisioning, WorkflowTarget, provision_workflow_on};
use super::*;
use crate::application::agent::AgentKey;
use crate::application::ports::administration::ManagementTarget;
use crate::application::workflow::lifecycle::{
    StatedConfiguration, prepared_configuration, provisioned_activation,
};
use crate::application::workflow::templates::CustomStep;
use crate::entities::agent_capability::AgentId;
use crate::entities::department::DepartmentId;
use std::collections::{BTreeSet, HashMap};

/// An agent answering a desk, as `create_desk_for_agent` composes it.
pub(in crate::adapters::persistence) struct Responder<'a> {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub agent: Uuid,
    pub agent_slug: &'a str,
    pub reply_mode: ReplyMode,
    pub steps: &'a [CustomStep],
}

/// The responder's reply workflow and binding on desk `desk`, configured and active as desk
/// provisioning leaves them. The desk's reply selection is bootstrapped when it has none and kept
/// otherwise (gate r2.7). A provisioning record under `command_key`, shaped like desk
/// provisioning's, names the binding, so it reads back as a responder (B1 refinement 1).
pub(in crate::adapters::persistence) async fn provision_responder_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    responder: Responder<'_>,
    desk: Uuid,
    command_key: &str,
) -> AppResult<Provisioned<WorkflowBindingId>> {
    let selected: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channel_reply_settings \
         WHERE company_id = $1 AND channel_id = $2)",
    )
    .bind(responder.company.as_uuid())
    .bind(desk)
    .fetch_one(&mut **tx)
    .await?;
    let target = if selected {
        WorkflowTarget::ExistingDesk(desk)
    } else {
        WorkflowTarget::NewDesk(desk)
    };
    let key = ProvisioningKey::command(responder.company, command_key);
    let provisioned = provision_workflow_on(
        tx,
        templates,
        WorkflowProvisioning {
            company: responder.company,
            requester: responder.actor,
            agent_slug: responder.agent_slug,
            reply_mode: responder.reply_mode,
            steps: responder.steps,
            key: &key,
            approving: false,
        },
        target,
    )
    .await?;
    let NativeWorkflow {
        workflow,
        version,
        binding,
    } = match provisioned {
        Ok(native) => native,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let result = json!({
        "agent": {"id": responder.agent.to_string(), "slug": responder.agent_slug},
        "channel": {"id": desk.to_string()},
        "workflow_id": workflow.as_uuid().to_string(),
        "version_id": version.as_uuid().to_string(),
        "binding_id": binding.as_uuid().to_string(),
        "reply_mode": responder.reply_mode.as_str(),
        "steps": responder.steps,
    });
    let bytes: i32 = sqlx::query_scalar("SELECT octet_length(($1::jsonb)::text)")
        .bind(&result)
        .fetch_one(&mut **tx)
        .await?;
    if let Some(refusal) = oversized(bytes) {
        return Ok(Err(refusal));
    }
    // Nothing replays this record by digest: the blueprint application is the apply's replay.
    let digest = format!("{:x}", Sha256::digest(command_key.as_bytes()));
    sqlx::query(
        "INSERT INTO workflow_provisioning_commands \
         (company_id, command_key, request_digest, actor_id, result) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(responder.company.as_uuid())
    .bind(command_key)
    .bind(&digest)
    .bind(responder.actor.user_id())
    .bind(&result)
    .execute(&mut **tx)
    .await?;
    Ok(Ok(binding))
}

/// Binding `binding`'s responder recomposed with a new reply mode or steps: its definition's next
/// draft, authorized as the product's save and publish authorize it (R1-F4), compiled and
/// published. The provisioning record follows the reply mode and steps; the caller configures the
/// binding onto the returned version.
pub(in crate::adapters::persistence) async fn republish_responder_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    responder: Responder<'_>,
    binding: WorkflowBindingId,
) -> AppResult<Provisioned<VersionId>> {
    let company = responder.company;
    let current = super::binding_rows::read_binding_at(tx, company, binding, None)
        .await?
        .ok_or_else(missing)?;
    let bound = current.configuration.bundle();
    let workflow = bound.compiled().graph().definition().workflow_id;
    let draft = super::definitions::read_draft(tx, company, workflow)
        .await?
        .ok_or_else(missing)?;
    if draft.archived || draft.draft.source() != bound.compiled().source() {
        return Ok(Err(ProvisioningRefusal::Conflict(
            "this responder's workflow has edits its desk does not run; plan again".into(),
        )));
    }
    let source = match reply_source(
        responder.reply_mode,
        responder.steps,
        responder.agent_slug,
        workflow,
    ) {
        Ok(source) => source,
        Err(diagnostic) => {
            return Ok(Err(ProvisioningRefusal::Invalid(
                diagnostic.message.to_string(),
            )));
        }
    };
    management::authorize_target_on(
        tx,
        company,
        responder.actor,
        ManagementTarget::Definition(workflow),
    )
    .await?;
    let previous = draft.draft;
    let draft = previous.revised(source).ok_or_else(missing)?;
    super::definitions::save_draft_on(
        tx,
        &draft,
        responder.actor,
        Some(previous.revision()),
        false,
        None,
    )
    .await?;
    let version = VersionId::new(Uuid::new_v4());
    let key = IdempotencyKey::parse(format!("blueprint:{}", version.as_uuid()))?;
    if let Err(refusal) =
        publish_draft_on(tx, templates, &draft, responder.actor, version, key).await?
    {
        return Ok(Err(refusal));
    }
    const RECORD: &str = "WHERE company_id = $1 AND command_key NOT LIKE 'department:%' \
           AND result ->> 'binding_id' = $2";
    const CHANGED: &str =
        "result || jsonb_build_object('reply_mode', $3::text, 'steps', $4::jsonb)";
    let bytes: Option<i32> = sqlx::query_scalar(&format!(
        "SELECT octet_length(({CHANGED})::text) FROM workflow_provisioning_commands {RECORD}"
    ))
    .bind(company.as_uuid())
    .bind(binding.as_uuid().to_string())
    .bind(responder.reply_mode.as_str())
    .bind(json!(responder.steps))
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(refusal) = bytes.and_then(oversized) {
        return Ok(Err(refusal));
    }
    sqlx::query(&format!(
        "UPDATE workflow_provisioning_commands SET result = {CHANGED} {RECORD}"
    ))
    .bind(company.as_uuid())
    .bind(binding.as_uuid().to_string())
    .bind(responder.reply_mode.as_str())
    .bind(json!(responder.steps))
    .execute(&mut **tx)
    .await?;
    Ok(Ok(version))
}

/// `workflow_provisioning_commands_result_check`'s bound on the record, as `jsonb` text.
const MAX_RECORD_BYTES: i32 = 4096;

/// A record over its bound, refused before the write rather than failing its check. The
/// database's own rendering is the measure: `jsonb` text expands separators and renders numbers
/// in full (`1e300` is 303 bytes), so no compact bound stands in for it (R3-F1).
pub(in crate::adapters::persistence) fn oversized(bytes: i32) -> Option<ProvisioningRefusal> {
    (bytes > MAX_RECORD_BYTES).then(|| {
        ProvisioningRefusal::Invalid(format!(
            "the responder's steps are too large to record: {bytes} bytes of at most \
             {MAX_RECORD_BYTES}"
        ))
    })
}

/// A copy of a shipped template for one binding (gate r2.1): a new definition managed by the
/// desk's unit, recording the template as its origin, compiled and published.
pub(in crate::adapters::persistence) struct TemplateCopy<'a> {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub template: &'a str,
    /// The revision the plan named; another one means the catalogue changed since.
    pub revision: u64,
    pub managing: DepartmentId,
}

pub(in crate::adapters::persistence) async fn publish_template_copy_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    copy: TemplateCopy<'_>,
) -> AppResult<Provisioned<VersionId>> {
    let workflow = WorkflowId::new(Uuid::new_v4());
    // The copy is the desk unit's (r2.1), so it is that unit's manager who may make it; the
    // product's creating-department rule names one unit per actor (R1-F2).
    management::authorize_target_on(
        tx,
        copy.company,
        copy.actor,
        ManagementTarget::Unit(copy.managing),
    )
    .await?;
    let Some(template) = templates
        .catalogue
        .template(copy.template)
        .filter(|template| template.revision().get() == copy.revision)
    else {
        return Ok(Err(ProvisioningRefusal::Conflict(format!(
            "the template {} changed since the plan; plan again",
            copy.template
        ))));
    };
    let decoder = crate::adapters::workflow_source::WorkflowSourceDecoder;
    let source = match rebase_workflow_id(&decoder, template.source(), workflow) {
        Ok(source) => source,
        Err(diagnostic) => {
            return Ok(Err(ProvisioningRefusal::Invalid(
                diagnostic.message.to_string(),
            )));
        }
    };
    let draft = CompanyWorkflowDraft::from_template(copy.company, workflow, template, source);
    super::definitions::insert_copy_on(tx, &draft, copy.actor, copy.managing).await?;
    let version = VersionId::new(Uuid::new_v4());
    let key = IdempotencyKey::parse(format!("blueprint:{}", version.as_uuid()))?;
    Ok(
        publish_draft_on(tx, templates, &draft, copy.actor, version, key)
            .await?
            .map(|_| version),
    )
}

/// Compile `draft` as provisioning compiles it and publish it as `version`.
pub(super) async fn publish_draft_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    draft: &CompanyWorkflowDraft,
    actor: WorkflowActor,
    version: VersionId,
    key: IdempotencyKey,
) -> AppResult<Provisioned<Arc<PublishedBundle>>> {
    let decoder = crate::adapters::workflow_source::WorkflowSourceDecoder;
    let bundle = match compiled(tx, templates, &decoder, draft, version).await? {
        Ok(bundle) => Arc::new(bundle),
        Err(refusal) => return Ok(Err(refusal)),
    };
    let publication = provisioned_publication(
        PublishDraft {
            target: DefinitionTarget {
                company: draft.company(),
                actor,
                workflow: draft.workflow(),
            },
            expected: draft.revision(),
            version,
            key,
        },
        draft.clone(),
        bundle,
        Default::default(),
    )
    .map_err(lifecycle_error)?;
    Ok(Ok(super::definitions::publish_on(tx, &publication).await?))
}

/// A desk binding a blueprint configures (D1.4): the version it binds and its stated settings.
pub(in crate::adapters::persistence) struct DeskBinding {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub desk: Uuid,
    pub binding: WorkflowBindingId,
    pub version: VersionId,
    pub stated: StatedConfiguration,
}

/// Configure `binding` (new, and inactive, when it has no state) through the lifecycle's prepared
/// change and the binding owner, after the selectable-version check `BindingService::configure`
/// makes.
pub(in crate::adapters::persistence) async fn configure_binding_on(
    tx: &mut Transaction<'_, Postgres>,
    binding: DeskBinding,
) -> AppResult<()> {
    let bundle = super::definitions::selectable_version_on(tx, binding.company, binding.version)
        .await?
        .ok_or_else(|| AppError::Conflict("binding.version_unavailable".into()))?;
    let current =
        super::binding_rows::read_binding_at(tx, binding.company, binding.binding, None).await?;
    let change = prepared_configuration(
        BindingTarget {
            company: binding.company,
            actor: binding.actor,
            binding: binding.binding,
        },
        RelatedAssociation::Channel(RelatedChannelId::new(binding.desk)),
        current.as_ref(),
        bundle,
        binding.stated,
    )
    .map_err(lifecycle_error)?;
    super::bindings::save_binding_on(tx, &change).await
}

/// Activate or pause `binding` as it is configured.
pub(in crate::adapters::persistence) async fn set_binding_active_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    binding: WorkflowBindingId,
    active: bool,
) -> AppResult<()> {
    let current = super::binding_rows::read_binding_at(tx, company, binding, None)
        .await?
        .ok_or_else(missing)?;
    if current.active == active {
        return Ok(());
    }
    if active {
        // `BindingService::activate`'s re-read: the bound version must still be selectable.
        let version = current
            .configuration
            .bundle()
            .compiled()
            .graph()
            .definition()
            .version_id;
        super::definitions::selectable_version_on(tx, company, version)
            .await?
            .ok_or_else(|| AppError::Conflict("binding.version_unavailable".into()))?;
    }
    let change = provisioned_activation(actor, &current, active).map_err(lifecycle_error)?;
    super::bindings::save_binding_on(tx, &change).await
}

/// The binding as it is configured, for a caller restating part of it.
pub(in crate::adapters::persistence) async fn binding_state_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    binding: WorkflowBindingId,
) -> AppResult<BindingState> {
    super::binding_rows::read_binding_at(tx, company, binding, None)
        .await?
        .ok_or_else(missing)
}

/// A carried procedure as the plan read sees it (plan 10 p04 B2;
/// `blueprint-integration-portability` p02): its source rebased to its id (D1.4), compiled as
/// [`procedure_bundle_on`] compiles it with its stated HTTP/MCP operations captured under
/// `CaptureLockMode::ReadOnly` against `managing_unit`.
pub(in crate::adapters::persistence) async fn carried_procedure_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    carried: &crate::application::ports::blueprint::CarriedSource,
    managing_unit: DepartmentId,
    refused_kinds: &[&str],
    assumed: &BTreeSet<AgentKey>,
) -> AppResult<crate::application::ports::blueprint::CarriedProcedure> {
    use crate::application::ports::blueprint::{CarriedBundle, CarriedProcedure};
    let workflow = WorkflowId::new(carried.id);
    let decoder = crate::adapters::workflow_source::WorkflowSourceDecoder;
    let source = match stored_source(&decoder, &carried.source, workflow) {
        Ok(source) => source,
        Err(diagnostic) => {
            return Ok(CarriedProcedure {
                id: carried.id,
                source: carried.source.clone(),
                compiled: Err(carried_diagnostic(&diagnostic)),
            });
        }
    };
    let draft = carried_draft(company, workflow, carried, &source)?;
    // This identity is a preview only, as the editor's validation uses it.
    let compiled = procedure_bundle_on(
        db,
        &draft,
        VersionId::new(Uuid::nil()),
        refused_kinds,
        assumed,
        &carried.operations,
        crate::adapters::persistence::unit_resources::DefinitionReachTarget::ExplicitUnit(
            managing_unit,
        ),
        super::CaptureLockMode::ReadOnly,
    )
    .await?
    .map(|(bundle, _)| CarriedBundle {
        requirements: crate::application::workflow::roles::bundle_role_requirements(&bundle),
        resource_requirements: bundle.compiled().graph().definition().resources.clone(),
    });
    Ok(CarriedProcedure {
        id: carried.id,
        source,
        compiled,
    })
}

/// The text a carried procedure's draft stores: the stated source when it names `workflow`,
/// else that source with its `workflow_id` rebased to it (D1.4).
fn stored_source(
    decoder: &crate::adapters::workflow_source::WorkflowSourceDecoder,
    source: &str,
    workflow: WorkflowId,
) -> Result<String, crate::application::workflow::compiler::Diagnostic> {
    let decoded = decoder.decode(source)?;
    let named = crate::application::workflow::compiler::parse_workflow(
        &decoded,
        VersionId::new(Uuid::nil()),
    )?
    .definition
    .workflow_id;
    if named == workflow {
        return Ok(source.to_owned());
    }
    rebase_workflow_id(decoder, source, workflow)
}

/// How a carried procedure is written: a new definition the stating unit manages, or the next
/// revision of the one the plan read.
pub(in crate::adapters::persistence) enum ProcedureWrite {
    Create { managing: DepartmentId },
    Update { revision: u64 },
}

pub(in crate::adapters::persistence) struct CarriedWrite<'a> {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub id: Uuid,
    pub content: &'a crate::application::blueprint::operation::ProcedureContent,
    pub write: ProcedureWrite,
    pub refused_kinds: &'a [&'a str],
    /// The agents this apply created, by slug: published before the source that names one is
    /// compiled, as a responder's agent is (B2-F2).
    pub created: &'a HashMap<String, (AgentId, crate::entities::transport::PrincipalId)>,
}

/// Save a carried procedure's draft, compile it and publish it, through the definition owners
/// the editor's save and publish use (04C.2): returns the published version.
pub(in crate::adapters::persistence) async fn publish_procedure_on(
    tx: &mut Transaction<'_, Postgres>,
    carried: CarriedWrite<'_>,
) -> AppResult<VersionId> {
    let (company, actor) = (carried.company, carried.actor);
    let workflow = WorkflowId::new(carried.id);
    let content = crate::application::workflow::lifecycle::DraftContent {
        title: carried.content.title.clone(),
        description: carried.content.description.clone(),
        source: carried.content.source.clone(),
    };
    content.check()?;
    let (draft, expected, managing) = match carried.write {
        ProcedureWrite::Create { managing } => {
            // The definition is the stating unit's (04C.1), so it is that unit's manager who may
            // make it; the editor's creating-department rule names one unit per actor (R1-F2).
            management::authorize_target_on(tx, company, actor, ManagementTarget::Unit(managing))
                .await?;
            let draft =
                CompanyWorkflowDraft::saved(company, workflow, first_revision()?, content, None);
            (draft, None, Some(managing))
        }
        ProcedureWrite::Update { revision } => {
            management::authorize_target_on(
                tx,
                company,
                actor,
                ManagementTarget::Definition(workflow),
            )
            .await?;
            let current = super::definitions::read_draft(tx, company, workflow)
                .await?
                .filter(|current| !current.archived && current.draft.revision().get() == revision)
                .ok_or_else(|| {
                    AppError::Conflict(
                        "a carried procedure changed since the plan; plan again".into(),
                    )
                })?;
            let next = DraftRevision::new(revision + 1).ok_or_else(missing)?;
            let origin = current.draft.origin().cloned();
            let draft = CompanyWorkflowDraft::saved(company, workflow, next, content, origin);
            (draft, Some(current.draft.revision()), None)
        }
    };
    super::definitions::save_draft_on(tx, &draft, actor, expected, false, managing).await?;
    let managing_unit = match managing {
        Some(unit) => unit,
        None => sqlx::query_scalar::<_, Uuid>(
            "SELECT managing_department_id FROM workflow_definitions \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(company.as_uuid())
        .bind(workflow.as_uuid())
        .fetch_one(&mut **tx)
        .await
        .map(DepartmentId::new)?,
    };
    publish_created_agents_on(tx, &draft, &carried).await?;
    let version = VersionId::new(Uuid::new_v4());
    let assumed = BTreeSet::new();
    let (bundle, selections) = match procedure_bundle_on(
        tx,
        &draft,
        version,
        carried.refused_kinds,
        &assumed,
        &carried.content.operations,
        crate::adapters::persistence::unit_resources::DefinitionReachTarget::ExplicitUnit(
            managing_unit,
        ),
        super::CaptureLockMode::ForShare,
    )
    .await?
    {
        Ok((bundle, selections)) => (Arc::new(bundle), selections),
        Err(diagnostic) => {
            return Err(AppError::BadRequest(format!(
                "{}: {}",
                diagnostic.code, diagnostic.message
            )));
        }
    };
    let key = IdempotencyKey::parse(format!("blueprint:{}", version.as_uuid()))?;
    let publication = provisioned_publication(
        PublishDraft {
            target: DefinitionTarget {
                company,
                actor,
                workflow,
            },
            expected: draft.revision(),
            version,
            key,
        },
        draft,
        bundle,
        selections,
    )
    .map_err(lifecycle_error)?;
    super::definitions::publish_on(tx, &publication).await?;
    Ok(version)
}

/// Publish the agents `draft` names that this apply created, so its compile captures them.
async fn publish_created_agents_on(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    carried: &CarriedWrite<'_>,
) -> AppResult<()> {
    // A source that does not decode publishes nothing; its compile reports the diagnostic.
    let Ok(Some(selection)) = super::agent_publication::agent_selection(draft) else {
        return Ok(());
    };
    for key in selection.keys() {
        if let Some((agent, _)) = carried.created.get(key.as_str()) {
            crate::adapters::persistence::agent_publication::publish_initial_on(
                tx,
                crate::application::agent::AgentPublicationScope {
                    company: carried.company,
                    actor: carried.actor,
                    agent: *agent,
                },
            )
            .await?;
        }
    }
    Ok(())
}

/// Compile `draft` as the editor's publication compiles it (`DefinitionService::compile` with
/// the production directory): trusted step built-ins, stated HTTP/MCP operations captured by slug,
/// named agents, pinned children, and the deployment's refused step kinds.
#[allow(clippy::too_many_arguments)]
async fn procedure_bundle_on(
    db: &mut sqlx::PgConnection,
    draft: &CompanyWorkflowDraft,
    version: VersionId,
    refused_kinds: &[&str],
    assumed: &BTreeSet<AgentKey>,
    operations: &[crate::application::blueprint::document::ProcedureOperationSpec],
    reach: crate::adapters::persistence::unit_resources::DefinitionReachTarget,
    locks: super::CaptureLockMode,
) -> AppResult<
    Result<
        (
            PublishedBundle,
            crate::application::workflow::lifecycle::PublicationSelections,
        ),
        crate::application::ports::blueprint::CarriedDiagnostic,
    >,
> {
    let decoder = crate::adapters::workflow_source::WorkflowSourceDecoder;
    let decoded = match decoder.decode(draft.source()) {
        Ok(decoded) => decoded,
        Err(diagnostic) => return Ok(Err(carried_diagnostic(&diagnostic))),
    };
    let mut captured = super::step_builtins::dependencies(draft.company())?;
    if let Err(diagnostic) =
        capture_procedure_operations_on(db, draft, operations, reach, locks, &mut captured).await?
    {
        return Ok(Err(diagnostic));
    }
    let agents = match super::agent_publication::agent_selection(draft) {
        Ok(selection) => selection,
        Err(AppError::BadRequest(message)) => return Ok(Err(publication_refusal(message))),
        Err(error) => return Err(error),
    };
    if let Some(selection) = agents {
        match super::agent_publication::capture_agents_on(
            db,
            draft.company(),
            &selection,
            assumed,
            &mut captured,
        )
        .await
        {
            Ok(()) => {}
            Err(AppError::BadRequest(message)) => return Ok(Err(publication_refusal(message))),
            Err(error) => return Err(error),
        }
    }
    let captured = super::child_publication::capture_on(db, draft, captured).await?;
    let selections = captured.selections.clone();
    match compile_bundle(decoded, draft, version, captured, refused_kinds) {
        Ok(bundle) => Ok(Ok((bundle, selections))),
        Err(LifecycleError::Validation(diagnostic)) => Ok(Err(carried_diagnostic(&diagnostic))),
        Err(LifecycleError::Application(error)) => Err(error),
    }
}

async fn capture_procedure_operations_on(
    db: &mut sqlx::PgConnection,
    draft: &CompanyWorkflowDraft,
    operations: &[crate::application::blueprint::document::ProcedureOperationSpec],
    reach: crate::adapters::persistence::unit_resources::DefinitionReachTarget,
    locks: super::CaptureLockMode,
    captured: &mut crate::application::workflow::lifecycle::PublicationDependencies,
) -> AppResult<Result<(), crate::application::ports::blueprint::CarriedDiagnostic>> {
    use crate::application::blueprint::document::ProcedureOperationTarget;
    let company = draft.company();
    for (index, operation) in operations.iter().enumerate() {
        match &operation.target {
            ProcedureOperationTarget::Http(http) => {
                let id: Option<Uuid> = sqlx::query_scalar(
                    "SELECT id FROM workflow_http_connections \
                     WHERE company_id = $1 AND slug = $2",
                )
                .bind(company.as_uuid())
                .bind(http.connection.as_str())
                .fetch_optional(&mut *db)
                .await?;
                let Some(connection) = id else {
                    return Ok(Err(operation_diagnostic(
                        index,
                        ".http.connection",
                        "procedure.unknown_connection",
                        format!("no HTTP connection has slug `{}`", http.connection),
                    )));
                };
                let selection = super::http::HttpPublicationSelection {
                    connection,
                    slot: operation.slot.clone(),
                    operation: http.operation.clone(),
                };
                match super::http::capture_publication_on(
                    db,
                    company,
                    reach,
                    draft.source(),
                    &[selection],
                    locks,
                )
                .await
                {
                    Ok((tools, published)) => {
                        captured.snapshots.tools.extend(tools);
                        captured.selections.http.extend(published);
                    }
                    Err(AppError::NotFound(_)) => {
                        return Ok(Err(operation_diagnostic(
                            index,
                            "",
                            "procedure.operation_unavailable",
                            format!(
                                "HTTP connection `{}` or operation `{}` is disabled, unready, or revoked",
                                http.connection, http.operation
                            ),
                        )));
                    }
                    Err(AppError::ResourceOutsideUnit(outside)) => {
                        return Ok(Err(operation_diagnostic(
                            index,
                            ".http.connection",
                            "procedure.outside_unit",
                            format!(
                                "HTTP connection `{}` is outside the procedure's managing unit reach ({})",
                                http.connection, outside.name
                            ),
                        )));
                    }
                    Err(AppError::BadRequest(message)) => {
                        return Ok(Err(operation_diagnostic(
                            index,
                            "",
                            "procedure.invalid_operation",
                            message,
                        )));
                    }
                    Err(other) => return Err(other),
                }
            }
            ProcedureOperationTarget::Mcp(mcp) => {
                let Some(slot) = &operation.slot else {
                    return Ok(Err(operation_diagnostic(
                        index,
                        ".slot",
                        "procedure.invalid_operation",
                        "an MCP procedure operation requires `slot`".into(),
                    )));
                };
                let id: Option<Uuid> = sqlx::query_scalar(
                    "SELECT id FROM company_mcp_connections \
                     WHERE company_id = $1 AND slug = $2 AND deleted_at IS NULL",
                )
                .bind(company.as_uuid())
                .bind(mcp.connection.as_str())
                .fetch_optional(&mut *db)
                .await?;
                let Some(connection) = id else {
                    return Ok(Err(operation_diagnostic(
                        index,
                        ".mcp.connection",
                        "procedure.unknown_connection",
                        format!("no MCP connection has slug `{}`", mcp.connection),
                    )));
                };
                let selection = super::mcp::McpPublicationSelection {
                    connection,
                    slot: slot.clone(),
                    tool: mcp.operation.clone(),
                };
                match super::mcp::capture_publication_on(
                    db,
                    company,
                    reach,
                    draft.source(),
                    &[selection],
                    locks,
                )
                .await
                {
                    Ok((tools, published)) => {
                        captured.snapshots.tools.extend(tools);
                        captured.selections.mcp.extend(published);
                    }
                    Err(AppError::NotFound(_)) => {
                        return Ok(Err(operation_diagnostic(
                            index,
                            "",
                            "procedure.operation_unavailable",
                            format!(
                                "MCP connection `{}` or tool `{}` is disabled, unready, ungranted, or revoked",
                                mcp.connection, mcp.operation
                            ),
                        )));
                    }
                    Err(AppError::ResourceOutsideUnit(outside)) => {
                        return Ok(Err(operation_diagnostic(
                            index,
                            ".mcp.connection",
                            "procedure.outside_unit",
                            format!(
                                "MCP connection `{}` is outside the procedure's managing unit reach ({})",
                                mcp.connection, outside.name
                            ),
                        )));
                    }
                    Err(AppError::BadRequest(message)) => {
                        return Ok(Err(operation_diagnostic(
                            index,
                            "",
                            "procedure.invalid_operation",
                            message,
                        )));
                    }
                    Err(other) => return Err(other),
                }
            }
        }
    }
    Ok(Ok(()))
}

fn operation_diagnostic(
    index: usize,
    subpath: &str,
    code: &str,
    message: String,
) -> crate::application::ports::blueprint::CarriedDiagnostic {
    crate::application::ports::blueprint::CarriedDiagnostic {
        code: code.to_owned(),
        message,
        field: Some(format!(".operations[{index}]{subpath}")),
        path: None,
    }
}

fn carried_draft(
    company: CompanyId,
    workflow: WorkflowId,
    carried: &crate::application::ports::blueprint::CarriedSource,
    source: &str,
) -> AppResult<CompanyWorkflowDraft> {
    Ok(CompanyWorkflowDraft::saved(
        company,
        workflow,
        first_revision()?,
        crate::application::workflow::lifecycle::DraftContent {
            title: carried.title.clone(),
            description: carried.description.clone(),
            source: source.to_owned(),
        },
        None,
    ))
}

fn first_revision() -> AppResult<DraftRevision> {
    DraftRevision::new(1).ok_or_else(missing)
}

fn carried_diagnostic(
    diagnostic: &crate::application::workflow::compiler::Diagnostic,
) -> crate::application::ports::blueprint::CarriedDiagnostic {
    crate::application::ports::blueprint::CarriedDiagnostic {
        code: diagnostic.code.to_owned(),
        message: diagnostic.message.to_string(),
        field: None,
        path: (!diagnostic.field_path.is_empty()).then(|| diagnostic.field_path.to_string()),
    }
}

/// A dependency the editor's capture refuses (an unpublished agent): its message, as publication
/// reports it.
fn publication_refusal(message: String) -> crate::application::ports::blueprint::CarriedDiagnostic {
    crate::application::ports::blueprint::CarriedDiagnostic {
        code: "publication.dependency".into(),
        message,
        field: None,
        path: None,
    }
}
