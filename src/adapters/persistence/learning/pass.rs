//! Department learning-pass lifecycle: analyst agent resolution (copying `learning-analyst` on
//! first use), `learning-review` workflow publishing, desk binding activation/deactivation,
//! `channel_schedules` 1h/6h/24h interval ownership, and status/overview loading
//! (`plan/.archive/feedback-learning/03` Batch B).
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::{
        persistence::{
            PostgresPersistence,
            agent_publication::{has_publication_history_on, publish_initial_on},
            company_agent::{
                AgentCreationPlacement, CompanyAgentCreation, create_company_agent_on,
                model_in_reach_on, refusal_error,
            },
            workflow::{
                association, binding_rows, definitions, management,
                provisioning::{
                    DeskBinding, ProvisioningDeployment, configure_binding_on, department_desk_key,
                    publish_learning_draft_on, set_binding_active_on,
                },
                schedules,
            },
        },
        workflow_source::WorkflowSourceDecoder,
    },
    app_error::{AppError, AppResult},
    application::{
        agent::AgentPublicationScope,
        learning::{ConfigureLearningPass, INTERVAL_UNSUPPORTED_CODE, limits},
        ports::administration::ManagementTarget,
        use_cases::{
            agent::AgentWrite,
            builtin_agent_library::{LEARNING_ANALYST_SLUG, learning_analyst_definition},
        },
        workflow::{
            IdempotencyKey, RelatedAssociation, RelatedChannelId, WorkflowActor,
            compiler::{rebase_workflow_id, retarget_agent},
            lifecycle::StatedConfiguration,
            templates::{LEARNING_REVIEW, LEARNING_REVIEW_SOURCE},
        },
    },
    domain::{
        entities::{
            agent_capability::AgentId,
            department::DepartmentId,
            learning::{
                AnalystAgentOption, DepartmentLearningSettings, DepartmentPassConfig,
                DepartmentPassSummary,
            },
            schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite},
        },
        workflow::{CompanyId, VersionId, WorkflowBindingId, WorkflowId},
    },
};

fn provisioning_deployment(persistence: &PostgresPersistence) -> AppResult<ProvisioningDeployment> {
    let catalogue = crate::adapters::workflow_source::shipped_catalogue()
        .map_err(|e| AppError::Internal(format!("Shipped workflow catalogue invalid: {e}")))?;
    Ok(ProvisioningDeployment::new(
        catalogue,
        crate::infra::workflow::UNHANDLED_STEP_KINDS,
        persistence
            .app_domain()
            .unwrap_or("openbots.local")
            .to_owned(),
    ))
}

/// Ensures the department's `learning-review` binding and interval schedule match whether any
/// learning is enabled on the department or its desks. Caller holds the company write lock and
/// the department lock (`departments FOR UPDATE`).
#[allow(clippy::too_many_arguments)]
pub(super) async fn reconcile_department_pass_on(
    persistence: &PostgresPersistence,
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    department: DepartmentId,
    preferred_desk: Option<Uuid>,
    requested_interval: Option<i64>,
    requested_analyst: Option<Uuid>,
) -> AppResult<()> {
    let any_enabled: bool = sqlx::query_scalar(
        "SELECT department.learning_mode <> 'off' \
             OR EXISTS ( \
                 SELECT 1 FROM channels AS channel \
                  WHERE channel.company_id = department.company_id \
                    AND channel.department_id = department.id \
                    AND channel.kind = 'desk' \
                    AND public.learning_mode_effective(channel.company_id, channel.id) <> 'off' \
             ) \
           FROM departments AS department \
          WHERE department.company_id = $1 AND department.id = $2",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await?;

    #[derive(sqlx::FromRow)]
    struct DeptPassRow {
        name: String,
        learning_pass_workflow_id: Option<Uuid>,
        learning_pass_binding_id: Option<Uuid>,
        learning_pass_schedule_id: Option<Uuid>,
        learning_analyst_agent_id: Option<Uuid>,
    }
    let dept: DeptPassRow = sqlx::query_as(
        "SELECT name, learning_pass_workflow_id, learning_pass_binding_id, \
                learning_pass_schedule_id, learning_analyst_agent_id \
           FROM departments \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await?;

    if !any_enabled {
        // Everything in this department is off: disable schedule & deactivate binding without
        // disturbing any pass already in progress.
        if let Some(schedule_id) = dept.learning_pass_schedule_id {
            sqlx::query(
                "UPDATE channel_schedules \
                    SET enabled = false, updated_at = CURRENT_TIMESTAMP \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(schedule_id)
            .execute(&mut **tx)
            .await?;
        }
        if let Some(binding_id) = dept.learning_pass_binding_id {
            let bid = WorkflowBindingId::new(binding_id);
            if let Some(state) = binding_rows::read_binding(tx, company, bid).await?
                && state.active
            {
                set_binding_active_on(tx, company, actor, bid, false).await?;
            }
        }
        return Ok(());
    }

    let templates = provisioning_deployment(persistence)?;

    // 1. Resolve and validate the pass desk + actor visibility.
    let pass_desk = resolve_pass_desk_on(
        tx,
        company,
        department,
        dept.learning_pass_binding_id,
        preferred_desk,
    )
    .await?;
    association::authorize_association(
        tx,
        company,
        actor,
        RelatedAssociation::Channel(RelatedChannelId::new(pass_desk)),
    )
    .await
    .map_err(|err| match err {
        AppError::NotFound(_) => AppError::BadRequest(
            "binding.run_as_cannot_see_desk: the enabling manager cannot see the department's own desk."
                .into(),
        ),
        other => other,
    })?;

    // 2. Resolve or instantiate the analyst agent (must have a keyed model connection in reach).
    let (analyst_id, analyst_slug) = resolve_analyst_agent_on(
        tx,
        &templates,
        company,
        actor,
        department,
        requested_analyst.or(dept.learning_analyst_agent_id),
    )
    .await?;

    // 3. Ensure workflow definition + published version pointing at `analyst_slug`.
    let (workflow_id, version_id) = ensure_learning_workflow_version_on(
        tx,
        &templates,
        company,
        actor,
        department,
        &dept.name,
        dept.learning_pass_workflow_id.map(WorkflowId::new),
        analyst_id,
        &analyst_slug,
    )
    .await?;

    // 4. Create or reconfigure & activate the pass binding on `pass_desk` with `run_as = actor`.
    let binding_id = dept
        .learning_pass_binding_id
        .map(WorkflowBindingId::new)
        .unwrap_or_else(|| WorkflowBindingId::new(Uuid::new_v4()));
    let existing_binding = binding_rows::read_binding(tx, company, binding_id).await?;
    let needs_configure = match &existing_binding {
        None => true,
        Some(state) => {
            state
                .configuration
                .bundle()
                .compiled()
                .graph()
                .definition()
                .version_id
                != version_id
                || state.configuration.run_as() != actor.into()
                || state.association
                    != RelatedAssociation::Channel(RelatedChannelId::new(pass_desk))
        }
    };
    if needs_configure {
        configure_binding_on(
            tx,
            DeskBinding {
                company,
                actor,
                desk: pass_desk,
                binding: binding_id,
                version: version_id,
                stated: StatedConfiguration {
                    params: serde_json::json!({}),
                    resources: Default::default(),
                    run_as: actor.into(),
                    message_trigger: None,
                },
            },
        )
        .await?;
    }
    let after_config = binding_rows::read_binding(tx, company, binding_id)
        .await?
        .ok_or_else(|| AppError::Internal("Learning pass binding disappeared".into()))?;
    if !after_config.active {
        set_binding_active_on(tx, company, actor, binding_id, true).await?;
    }

    // 5. Create or re-enable/update the interval schedule (`channel_schedules.interval_seconds`
    //    is the single source of truth for the interval).
    let schedule_id = match dept.learning_pass_schedule_id {
        Some(existing_id) => {
            let current_interval: Option<i64> = sqlx::query_scalar(
                "SELECT interval_seconds FROM channel_schedules \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(existing_id)
            .fetch_optional(&mut **tx)
            .await?
            .flatten();
            let interval = requested_interval
                .or(current_interval)
                .unwrap_or(limits::PASS_INTERVAL_1H_SECONDS);
            let next_run = Utc::now() + chrono::Duration::seconds(interval);
            sqlx::query(
                "UPDATE channel_schedules \
                    SET binding_id = $3, \
                        binding_channel_id = $4, \
                        interval_seconds = $5, \
                        enabled = true, \
                        next_run_at = $6, \
                        updated_at = CURRENT_TIMESTAMP \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(existing_id)
            .bind(binding_id.as_uuid())
            .bind(Some(pass_desk))
            .bind(interval)
            .bind(next_run)
            .execute(&mut **tx)
            .await?;
            existing_id
        }
        None => {
            let interval = requested_interval.unwrap_or(limits::PASS_INTERVAL_1H_SECONDS);
            let created = schedules::create_on(
                tx,
                company,
                actor,
                pass_desk,
                &ScheduleWrite {
                    name: format!("Learning pass · {}", dept.name),
                    schedule_type: ScheduleType::Interval,
                    interval_seconds: Some(interval),
                    scheduled_at: None,
                    timezone: ScheduleTimezone::utc(),
                    binding_id: binding_id.as_uuid(),
                    enabled: true,
                },
            )
            .await?;
            created.id
        }
    };

    sqlx::query(
        "UPDATE departments \
            SET learning_pass_workflow_id = $3, \
                learning_pass_version_id = $7, \
                learning_pass_binding_id = $4, \
                learning_pass_schedule_id = $5, \
                learning_analyst_agent_id = $6 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .bind(workflow_id.as_uuid())
    .bind(binding_id.as_uuid())
    .bind(schedule_id)
    .bind(analyst_id)
    .bind(version_id.as_uuid())
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// A live learning pass remains editable through its ordinary owner. A pass installed as
/// clone-only setup keeps its current configuration even when its local operator edits the unit.
pub(super) async fn require_editable_pass_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
) -> AppResult<()> {
    let protected: bool =
        sqlx::query_scalar("SELECT public.sandbox_setup_managed_pass_protects($1,'unit',$2)")
            .bind(company.as_uuid())
            .bind(department.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
    if protected {
        return Err(AppError::CloneOnlySetup);
    }
    Ok(())
}

/// Updates a department's learning pass interval (1h/6h/24h) and/or selected analyst agent under
/// `manages_unit`. Recomputes `next_run_at` without starting or cancelling any in-progress pass.
pub(super) async fn configure_pass(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    department: DepartmentId,
    input: ConfigureLearningPass,
) -> AppResult<DepartmentLearningSettings> {
    if let Some(interval) = input.interval_seconds
        && !limits::is_supported_pass_interval(interval)
    {
        return Err(AppError::BadRequest(format!(
            "{INTERVAL_UNSUPPORTED_CODE}: learning pass interval must be 1 hour (3600s), 6 hours (21600s), or 24 hours (86400s)."
        )));
    }
    let mut tx = management::begin(persistence, company, actor).await?;
    management::authorize_target_on(&mut tx, company, actor, ManagementTarget::Unit(department))
        .await?;
    #[derive(sqlx::FromRow)]
    struct DeptRow {
        archived: bool,
        learning_mode: String,
        learning_pass_schedule_id: Option<Uuid>,
        learning_pass_binding_id: Option<Uuid>,
    }
    let Some(dept) = sqlx::query_as::<_, DeptRow>(
        "SELECT (archived_at IS NOT NULL) AS archived, learning_mode, \
                learning_pass_schedule_id, learning_pass_binding_id \
           FROM departments \
          WHERE company_id = $1 AND id = $2 \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Err(AppError::NotFound("Learning scope not found".into()));
    };
    if dept.archived {
        return Err(AppError::BadRequest(
            "Archived departments cannot be changed.".into(),
        ));
    }

    require_editable_pass_on(&mut tx, company, department).await?;
    let any_enabled = dept.learning_mode != "off"
        || sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS ( \
                 SELECT 1 FROM channels \
                  WHERE company_id = $1 AND department_id = $2 AND kind = 'desk' \
                    AND public.learning_mode_effective(company_id, id) <> 'off' \
             )",
        )
        .bind(company.as_uuid())
        .bind(department.as_uuid())
        .fetch_one(&mut *tx)
        .await?;

    if any_enabled {
        reconcile_department_pass_on(
            persistence,
            &mut tx,
            company,
            actor,
            department,
            None,
            input.interval_seconds,
            input.analyst_agent_id,
        )
        .await?;
    } else {
        // Department is currently off: still allow updating stored analyst selection or existing
        // schedule interval so it is ready when re-enabled.
        if let Some(analyst_id) = input.analyst_agent_id {
            validate_selected_analyst_on(&mut tx, company, department, analyst_id).await?;
            sqlx::query(
                "UPDATE departments SET learning_analyst_agent_id = $3 \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(department.as_uuid())
            .bind(analyst_id)
            .execute(&mut *tx)
            .await?;
        }
        if let Some(interval) = input.interval_seconds {
            if let Some(schedule_id) = dept.learning_pass_schedule_id {
                let next_run = Utc::now() + chrono::Duration::seconds(interval);
                sqlx::query(
                    "UPDATE channel_schedules \
                        SET interval_seconds = $3, \
                            next_run_at = $4, \
                            updated_at = CURRENT_TIMESTAMP \
                      WHERE company_id = $1 AND id = $2",
                )
                .bind(company.as_uuid())
                .bind(schedule_id)
                .bind(interval)
                .bind(next_run)
                .execute(&mut *tx)
                .await?;
            } else if dept.learning_pass_binding_id.is_none() {
                return Err(AppError::BadRequest(
                    "Enable learning on this department or one of its desks before setting a pass interval."
                        .into(),
                ));
            }
        }
    }

    let updated = super::rows::department_settings_on(&mut tx, company, department)
        .await?
        .ok_or_else(|| AppError::NotFound("Learning scope not found".into()))?;
    tx.commit().await?;
    Ok(updated)
}

async fn resolve_pass_desk_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    existing_binding_id: Option<Uuid>,
    preferred_desk: Option<Uuid>,
) -> AppResult<Uuid> {
    if let Some(bid) = existing_binding_id {
        let existing_desk: Option<Uuid> = sqlx::query_scalar(
            "SELECT binding.channel_id \
               FROM workflow_bindings AS binding \
               JOIN channels AS channel \
                 ON channel.company_id = binding.company_id \
                AND channel.id = binding.channel_id \
              WHERE binding.company_id = $1 \
                AND binding.id = $2 \
                AND channel.department_id = $3 \
                AND channel.kind = 'desk'",
        )
        .bind(company.as_uuid())
        .bind(bid)
        .bind(department.as_uuid())
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
        if let Some(desk) = existing_desk {
            return Ok(desk);
        }
    }
    // Own desk recorded by department provisioning (`department:{id}`).
    let record: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT result FROM workflow_provisioning_commands \
          WHERE company_id = $1 AND command_key = $2",
    )
    .bind(company.as_uuid())
    .bind(department_desk_key(department))
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(record) = record
        && let Some(desk_id) = record["channel"]["id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
    {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS ( \
                 SELECT 1 FROM channels \
                  WHERE company_id = $1 AND id = $2 \
                    AND department_id = $3 AND kind = 'desk' \
             )",
        )
        .bind(company.as_uuid())
        .bind(desk_id)
        .bind(department.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
        if valid {
            return Ok(desk_id);
        }
    }
    // Company root (no `department:{root_id}` own desk) or test-created department: prefer the
    // desk being enabled if it belongs to D, else earliest non-public desk of D, else earliest desk.
    if let Some(desk_id) = preferred_desk {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS ( \
                 SELECT 1 FROM channels \
                  WHERE company_id = $1 AND id = $2 \
                    AND department_id = $3 AND kind = 'desk' \
             )",
        )
        .bind(company.as_uuid())
        .bind(desk_id)
        .bind(department.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
        if valid {
            return Ok(desk_id);
        }
    }
    let fallback: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM channels \
          WHERE company_id = $1 AND department_id = $2 AND kind = 'desk' \
          ORDER BY (access_mode = 'public') ASC, created_at ASC, id ASC \
          LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    fallback.ok_or_else(|| {
        AppError::BadRequest(
            "learning.scope_unavailable: department has no desk to host its learning pass; create a desk first."
                .into(),
        )
    })
}

async fn validate_selected_analyst_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    agent_id: Uuid,
) -> AppResult<String> {
    let row: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT slug::text, provider, model \
           FROM agents \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(agent_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((slug, provider, model)) = row else {
        return Err(AppError::BadRequest(
            "Selected analyst agent was not found in this company.".into(),
        ));
    };
    if slug == LEARNING_ANALYST_SLUG {
        check_shared_analyst_home_on(tx, company, agent_id).await?;
    }
    let (Some(provider), Some(model)) = (provider, model) else {
        return Err(AppError::BadRequest(
            "Selected analyst agent must have a provider and model with a keyed connection.".into(),
        ));
    };
    let keyed: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM company_model_connections \
              WHERE company_id = $1 \
                AND provider = lower(btrim($2)) \
                AND api_key IS NOT NULL \
                AND btrim(api_key) <> '' \
                AND $3 = ANY(models) \
         )",
    )
    .bind(company.as_uuid())
    .bind(&provider)
    .bind(&model)
    .fetch_one(&mut **tx)
    .await?;
    if !keyed || !model_in_reach_on(tx, company, Some(department.as_uuid()), &provider).await? {
        return Err(AppError::BadRequest(
            "Selected analyst agent does not have a keyed model connection in reach of this department."
                .into(),
        ));
    }
    Ok(slug)
}

async fn check_shared_analyst_home_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    agent: Uuid,
) -> AppResult<()> {
    let at_root: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM principals AS principal
            JOIN department_members AS member
              ON member.company_id = principal.company_id AND member.principal_id = principal.id
            JOIN departments AS unit
              ON unit.company_id = member.company_id AND unit.id = member.department_id
            WHERE principal.company_id = $1 AND principal.agent_id = $2 AND unit.is_root
         )",
    )
    .bind(company.as_uuid())
    .bind(agent)
    .fetch_one(&mut **tx)
    .await?;
    if !at_root {
        return Err(AppError::Conflict(
            "The shared learning-analyst agent must belong to the company root.".into(),
        ));
    }
    Ok(())
}

async fn resolve_analyst_agent_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    company: CompanyId,
    actor: WorkflowActor,
    department: DepartmentId,
    requested: Option<Uuid>,
) -> AppResult<(Uuid, String)> {
    if let Some(agent_id) = requested {
        let slug = validate_selected_analyst_on(tx, company, department, agent_id).await?;
        return Ok((agent_id, slug));
    }
    // Reuse an existing company copy of `learning-analyst` if present and runnable in reach.
    let existing: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM agents WHERE company_id = $1 AND slug = $2")
            .bind(company.as_uuid())
            .bind(LEARNING_ANALYST_SLUG)
            .fetch_optional(&mut **tx)
            .await?;
    if let Some(agent_id) = existing {
        let slug = validate_selected_analyst_on(tx, company, department, agent_id).await?;
        return Ok((agent_id, slug));
    }

    // Copy the built-in `learning-analyst` into this company on first use.
    let lib_prompt: Option<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT name, description, system_prompt FROM agents \
          WHERE company_id IS NULL AND slug = $1",
    )
    .bind(LEARNING_ANALYST_SLUG)
    .fetch_optional(&mut **tx)
    .await?;
    let mut write = learning_analyst_definition().write;
    if let Some((name, description, system_prompt)) = lib_prompt {
        write.name = name;
        write.description = description;
        write.system_prompt = system_prompt;
    }
    write.provider = None;
    write.model = None;
    write.normalize()?;

    let agent_id = Uuid::new_v4();
    // The company-wide analyst uses the root default and is placed under root management.
    Box::pin(create_company_agent_on(
        tx,
        templates,
        company,
        actor,
        CompanyAgentCreation {
            id: agent_id,
            write: AgentWrite {
                slug: LEARNING_ANALYST_SLUG.into(),
                ..write
            },
            placement: AgentCreationPlacement::Unplaced,
        },
    ))
    .await?;
    Ok((agent_id, LEARNING_ANALYST_SLUG.to_owned()))
}

#[allow(clippy::too_many_arguments)]
async fn ensure_learning_workflow_version_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    company: CompanyId,
    actor: WorkflowActor,
    department: DepartmentId,
    dept_name: &str,
    existing_workflow: Option<WorkflowId>,
    analyst_id: Uuid,
    analyst_slug: &str,
) -> AppResult<(WorkflowId, VersionId)> {
    let agent = AgentId::new(analyst_id);
    // Managing the pass does not require publishing an analyst that already has revisions.
    if !has_publication_history_on(tx, company, agent).await? {
        publish_initial_on(
            tx,
            AgentPublicationScope {
                company,
                actor,
                agent,
            },
        )
        .await?;
    }
    let decoder = WorkflowSourceDecoder;
    let workflow_id = existing_workflow.unwrap_or_else(|| WorkflowId::new(Uuid::new_v4()));
    let rebased =
        rebase_workflow_id(&decoder, LEARNING_REVIEW_SOURCE, workflow_id).map_err(|e| {
            AppError::Internal(format!("Could not rebase learning-review template: {e:?}"))
        })?;
    let source = retarget_agent(&decoder, &rebased, "propose", analyst_slug)
        .map_err(|e| AppError::Internal(format!("Could not target analyst agent: {e:?}")))?;

    let existing_draft = definitions::read_draft(tx, company, workflow_id).await?;
    if let Some(current) = existing_draft {
        if !current.archived && current.draft.source() == source {
            // Reuse the latest published version if it matches this exact source.
            let latest_version: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM workflow_versions \
                  WHERE company_id = $1 AND workflow_id = $2 AND source = $3 \
                  ORDER BY draft_revision DESC, created_at DESC, id DESC LIMIT 1",
            )
            .bind(company.as_uuid())
            .bind(workflow_id.as_uuid())
            .bind(&source)
            .fetch_optional(&mut **tx)
            .await?;
            if let Some(vid) = latest_version {
                return Ok((workflow_id, VersionId::new(vid)));
            }
        }
        let next_draft = current
            .draft
            .revised(source)
            .ok_or_else(|| AppError::Internal("Could not revise learning-review draft".into()))?;
        definitions::save_draft_on(
            tx,
            &next_draft,
            actor,
            Some(current.draft.revision()),
            false,
            None,
        )
        .await?;
        let version = VersionId::new(Uuid::new_v4());
        let key = IdempotencyKey::parse(format!("learning-pass:{}", version.as_uuid()))?;
        publish_learning_draft_on(tx, templates, &next_draft, actor, version, key)
            .await?
            .map_err(refusal_error)?;
        return Ok((workflow_id, version));
    }

    let template = templates
        .catalogue()
        .template(LEARNING_REVIEW)
        .ok_or_else(|| AppError::Internal("Shipped learning-review template missing".into()))?;
    let draft = crate::application::workflow::templates::CompanyWorkflowDraft::from_template(
        company,
        workflow_id,
        template,
        source,
    )
    .with_title(format!("Learning pass · {dept_name}"));
    definitions::insert_copy_on(tx, &draft, actor, department).await?;
    let version = VersionId::new(Uuid::new_v4());
    let key = IdempotencyKey::parse(format!("learning-pass:{}", version.as_uuid()))?;
    publish_learning_draft_on(tx, templates, &draft, actor, version, key)
        .await?
        .map_err(refusal_error)?;
    Ok((workflow_id, version))
}

/// Loads pass configuration, schedule next_run_at, and last pass summary for `department_settings_on`.
pub(super) async fn load_pass_details_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    pass_run_id: Option<Uuid>,
    pass_binding_id: Option<Uuid>,
    pass_schedule_id: Option<Uuid>,
    analyst_agent_id: Option<Uuid>,
) -> AppResult<(Option<DepartmentPassConfig>, Option<DepartmentPassSummary>)> {
    let pass_config = if pass_schedule_id.is_some()
        || pass_binding_id.is_some()
        || analyst_agent_id.is_some()
    {
        let analyst: Option<(String, String)> = if let Some(aid) = analyst_agent_id {
            sqlx::query_as("SELECT name, slug::text FROM agents WHERE company_id = $1 AND id = $2")
                .bind(company.as_uuid())
                .bind(aid)
                .fetch_optional(&mut **tx)
                .await?
        } else {
            None
        };
        let sched: Option<(Option<i64>, bool, Option<DateTime<Utc>>)> =
            if let Some(sid) = pass_schedule_id {
                sqlx::query_as(
                    "SELECT interval_seconds, enabled, next_run_at \
                       FROM channel_schedules \
                      WHERE company_id = $1 AND id = $2",
                )
                .bind(company.as_uuid())
                .bind(sid)
                .fetch_optional(&mut **tx)
                .await?
            } else {
                None
            };
        Some(DepartmentPassConfig {
            analyst_agent_id,
            analyst_agent_name: analyst.as_ref().map(|(n, _)| n.clone()),
            analyst_agent_slug: analyst.map(|(_, s)| s),
            schedule_id: pass_schedule_id,
            binding_id: pass_binding_id,
            interval_seconds: sched.as_ref().and_then(|(i, _, _)| *i),
            schedule_enabled: sched.as_ref().is_some_and(|(_, e, _)| *e),
            next_run_at: sched.and_then(|(_, _, n)| n),
        })
    } else {
        None
    };

    let last_pass = if let Some(run_id) = pass_run_id {
        #[derive(sqlx::FromRow)]
        struct RunSummaryRow {
            state: String,
            created_at: DateTime<Utc>,
            finished_at: Option<DateTime<Utc>>,
        }
        let run: Option<RunSummaryRow> = sqlx::query_as(
            "SELECT state, created_at, finished_at \
               FROM workflow_runs \
              WHERE company_id = $1 AND id = $2",
        )
        .bind(company.as_uuid())
        .bind(run_id)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(run) = run {
            let applied_learnings: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::bigint FROM learnings AS l \
                  WHERE l.company_id = $1 \
                    AND ( \
                        l.pass_run_id = $2 \
                        OR l.decision_id IN ( \
                            SELECT d.id FROM workflow_decisions AS d \
                             WHERE d.company_id = $1 AND d.run_id = $2 \
                        ) \
                    )",
            )
            .bind(company.as_uuid())
            .bind(run_id)
            .fetch_one(&mut **tx)
            .await?;
            let review_decision_id: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM workflow_decisions \
                  WHERE company_id = $1 AND run_id = $2 AND subject_kind = 'business' \
                  ORDER BY created_at DESC LIMIT 1",
            )
            .bind(company.as_uuid())
            .bind(run_id)
            .fetch_optional(&mut **tx)
            .await?;
            Some(DepartmentPassSummary {
                run_id,
                state: run.state,
                started_at: run.created_at,
                finished_at: run.finished_at,
                applied_count: usize::try_from(applied_learnings).unwrap_or(0),
                review_decision_id,
            })
        } else {
            None
        }
    } else {
        None
    };

    Ok((pass_config, last_pass))
}

/// Lists company agents with a keyed model connection in reach of `department`.
pub(super) async fn list_analyst_options_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
) -> AppResult<Vec<AnalystAgentOption>> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT agent.id, agent.name, agent.slug::text \
           FROM agents AS agent \
           JOIN company_model_connections AS conn \
             ON conn.company_id = agent.company_id \
            AND conn.provider = lower(btrim(agent.provider)) \
          WHERE agent.company_id = $1 \
            AND agent.provider IS NOT NULL \
            AND agent.model IS NOT NULL \
            AND conn.api_key IS NOT NULL \
            AND btrim(conn.api_key) <> '' \
            AND agent.model = ANY(conn.models) \
            AND unit_reaches($1, $2, conn.unit_id) \
          ORDER BY (agent.slug = $3) DESC, lower(agent.name) ASC, agent.id ASC",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .bind(LEARNING_ANALYST_SLUG)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, slug)| AnalystAgentOption { id, name, slug })
        .collect())
}
/// The already mapped parts of a managed pass. Every identity comes from the same staged setup.
pub(in crate::adapters::persistence) struct ManagedPassSetup {
    pub department: DepartmentId,
    pub desk: Uuid,
    pub analyst: Uuid,
    pub standin: crate::entities::transport::PrincipalId,
    pub mode: crate::entities::learning::LearningMode,
    pub desk_mode: Option<crate::entities::learning::LearningMode>,
    pub interval: i64,
}

pub(in crate::adapters::persistence) async fn install_setup_pass_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    proof: &crate::adapters::persistence::company::sandbox::BindingSetupAuthority,
    company: CompanyId,
    actor: WorkflowActor,
    setup: ManagedPassSetup,
) -> AppResult<WorkflowId> {
    proof
        .verify_unit_on(tx, company, actor, setup.department)
        .await?;
    if !limits::is_supported_pass_interval(setup.interval) {
        return Err(AppError::BadRequest(
            "Invalid copied learning interval".into(),
        ));
    }
    let (dept_name, analyst_slug): (String, String) = sqlx::query_as(
        "SELECT unit.name,agent.slug::text FROM departments AS unit
         JOIN channels AS desk ON (desk.company_id,desk.department_id)=(unit.company_id,unit.id)
         JOIN agents AS agent ON agent.company_id=unit.company_id
         JOIN agent_active_revisions AS active ON (active.company_id,active.agent_id)=(agent.company_id,agent.id)
         WHERE unit.company_id=$1 AND unit.id=$2 AND unit.learning_pass_workflow_id IS NULL
          AND desk.id=$3 AND desk.kind='desk' AND desk.enabled AND agent.id=$4
          AND (desk.access_mode<>'public' OR $5::text IS DISTINCT FROM 'auto')
          AND EXISTS (SELECT 1 FROM company_model_connections AS model WHERE model.company_id=agent.company_id
              AND model.sandbox_stub AND model.provider=agent.provider AND agent.model=ANY(model.models)
              AND public.unit_reaches($1,$2,model.unit_id)) FOR UPDATE OF unit,desk",
    ).bind(company.as_uuid()).bind(setup.department.as_uuid()).bind(setup.desk).bind(setup.analyst)
        .bind(setup.desk_mode.map(crate::entities::learning::LearningMode::as_str))
        .fetch_optional(&mut **tx).await?.ok_or_else(|| AppError::BadRequest("Copied learning pass has an unavailable desk or analyst".into()))?;
    let (workflow, version) = ensure_learning_workflow_version_on(
        tx,
        templates,
        company,
        actor,
        setup.department,
        &dept_name,
        None,
        setup.analyst,
        &analyst_slug,
    )
    .await?;
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    crate::adapters::persistence::workflow::provisioning::configure_setup_binding_on(
        tx,
        proof,
        DeskBinding {
            company,
            actor,
            desk: setup.desk,
            binding,
            version,
            stated: StatedConfiguration {
                params: serde_json::json!({}),
                resources: Default::default(),
                run_as: crate::application::workflow::binding::BindingRunAs::StandIn(setup.standin),
                message_trigger: None,
            },
        },
        true,
        None,
    )
    .await?;
    let schedule = schedules::create_setup_schedule_on(
        tx,
        proof,
        company,
        actor,
        setup.desk,
        &ScheduleWrite {
            name: format!("Learning pass · {dept_name}"),
            schedule_type: ScheduleType::Interval,
            interval_seconds: Some(setup.interval),
            scheduled_at: None,
            timezone: ScheduleTimezone::utc(),
            binding_id: binding.as_uuid(),
            enabled: true,
        },
    )
    .await?;
    sqlx::query("UPDATE departments SET learning_mode=$3,learning_revision=1,
                    learning_mode_changed_by=$4,learning_mode_changed_at=clock_timestamp(),
                    learning_mode_change_reason='Installed sandbox setup',learning_pass_workflow_id=$5,
                    learning_pass_version_id=$6,learning_pass_binding_id=$7,learning_pass_schedule_id=$8,
                    learning_analyst_agent_id=$9 WHERE company_id=$1 AND id=$2")
        .bind(company.as_uuid()).bind(setup.department.as_uuid()).bind(setup.mode.as_str()).bind(actor.user_id())
        .bind(workflow.as_uuid()).bind(version.as_uuid()).bind(binding.as_uuid()).bind(schedule.id).bind(setup.analyst)
        .execute(&mut **tx).await?;
    if let Some(mode) = setup.desk_mode {
        sqlx::query("UPDATE channels SET learning_mode=$3,learning_revision=1,
                         learning_mode_changed_by=$4,learning_mode_changed_at=clock_timestamp(),
                         learning_mode_change_reason='Installed sandbox setup' WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid()).bind(setup.desk).bind(mode.as_str()).bind(actor.user_id()).execute(&mut **tx).await?;
    }
    Ok(workflow)
}
