//! What a blueprint reads about desk workflows (plan 10 p04, gate `10B-P04-D1`): each desk's
//! bindings classified as the format states them (D1.2, r2.1, B1 refinement 1), the role holders
//! of the units a binding's roles resolve through (r2.4), the procedures bindings name, and the
//! units a `run_as` person manages (r2.3). Export and plan read the same rows.
use std::collections::{BTreeMap, HashMap};

use sqlx::PgConnection;
use uuid::Uuid;

use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::document::{
    HttpGrant, McpGrant, ProcedureOperationSpec, ProcedureOperationTarget, ReplySpec,
};
use crate::application::ports::blueprint::{
    LiveBindingForm, LiveBindingResource, MissingProcedureOperation, PersonManagement, PlanBinding,
    PlanProcedure, PublishedProcedure, UnitHolder,
};
use crate::application::workflow::provisioning::ReplyMode;
use crate::application::workflow::templates::{CustomStep, TemplateCatalogue};
use crate::domain::workflow::{
    CompanyId, MessageTrigger, ResourceName, TypeName, VersionId, WorkflowId,
};
use crate::entities::department::{DepartmentId, DepartmentRole};
use crate::entities::participant::PrincipalKind;
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{HttpConnectionSlug, McpConnectionSlug};

/// Bindings read per desk are bounded by the product's cap; more desks than this is refused.
const MAX_DESKS: usize = crate::application::ports::blueprint::MAX_PLAN_LIST_ROWS;

#[derive(sqlx::FromRow)]
struct BindingRow {
    desk: Uuid,
    id: Uuid,
    state_revision: i64,
    active: bool,
    version_id: Uuid,
    version_number: i64,
    workflow_id: Uuid,
    params: serde_json::Value,
    message_trigger: Option<String>,
    run_as: Option<Uuid>,
    resources: serde_json::Value,
    escalation: Option<serde_json::Value>,
    template_origin: Option<serde_json::Value>,
    source: String,
    responder_reply: Option<String>,
    responder_agent: Option<Uuid>,
    responder_slug: Option<String>,
    /// The custom steps a blueprint composed the responder with; desk provisioning records none.
    responder_steps: Option<serde_json::Value>,
    superseded: bool,
}

/// The non-automatic bindings of `desks` (D1.2): neither the lead-following binding of a unit's
/// own desk, nor one on a thread, nor a definition an agent owns.
pub(super) async fn desk_bindings(
    db: &mut PgConnection,
    company: Uuid,
    desks: &[Uuid],
    catalogue: &TemplateCatalogue,
) -> AppResult<Vec<PlanBinding>> {
    if desks.is_empty() {
        return Ok(Vec::new());
    }
    if desks.len() > MAX_DESKS {
        return Err(crate::application::blueprint::parse::too_large(
            "too many desks to read their bindings",
        ));
    }
    let rows: Vec<BindingRow> = sqlx::query_as(
        "SELECT binding.channel_id AS desk, binding.id, binding.state_revision, binding.active, \
                configuration.version_id, version.draft_revision AS version_number, version.workflow_id, configuration.params, \
                configuration.message_trigger, COALESCE(configuration.run_as_standin_principal_id,run_as.id) AS run_as, configuration.resources, \
                configuration.escalation, definition.template_origin, version.source, \
                responder.result ->> 'reply_mode' AS responder_reply, \
                agent_principal.id AS responder_agent, \
                responder.result -> 'agent' ->> 'slug' AS responder_slug, \
                responder.result -> 'steps' AS responder_steps, \
                latest.id IS DISTINCT FROM version.id AS superseded \
         FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration \
           ON configuration.company_id = binding.company_id \
          AND configuration.binding_id = binding.id \
          AND configuration.revision = binding.configuration_revision \
         JOIN workflow_versions AS version \
           ON version.company_id = configuration.company_id AND version.id = configuration.version_id \
         JOIN workflow_definitions AS definition \
           ON definition.company_id = version.company_id AND definition.id = version.workflow_id \
         LEFT JOIN LATERAL ( \
             SELECT published.id FROM workflow_versions AS published \
             WHERE published.company_id = definition.company_id \
               AND published.workflow_id = definition.id \
             ORDER BY published.draft_revision DESC, published.created_at DESC LIMIT 1 \
         ) AS latest ON TRUE \
         LEFT JOIN principals AS run_as \
           ON run_as.company_id = binding.company_id AND run_as.kind = 'person' \
          AND run_as.user_id = configuration.run_as_user_id \
         LEFT JOIN workflow_provisioning_commands AS responder \
           ON responder.company_id = binding.company_id \
          AND responder.command_key NOT LIKE 'department:%' \
          AND responder.result ->> 'binding_id' = binding.id::text \
          AND responder.result ? 'reply_mode' \
         LEFT JOIN principals AS agent_principal \
           ON agent_principal.company_id = binding.company_id AND agent_principal.kind = 'agent' \
          AND agent_principal.agent_id = (responder.result -> 'agent' ->> 'id')::uuid \
         WHERE binding.company_id = $1 AND binding.channel_id = ANY($2) \
           AND binding.thread_id IS NULL AND definition.owner_agent_id IS NULL \
           AND NOT EXISTS (SELECT 1 FROM departments AS unit \
                WHERE unit.company_id = binding.company_id AND unit.learning_pass_binding_id = binding.id) \
           AND NOT EXISTS (SELECT 1 FROM workflow_provisioning_commands AS lead \
                WHERE lead.company_id = binding.company_id \
                  AND lead.command_key LIKE 'department:%' \
                  AND lead.result ->> 'binding_id' = binding.id::text) \
         ORDER BY binding.channel_id, binding.id",
    )
    .bind(company)
    .bind(desks)
    .fetch_all(&mut *db)
    .await?;
    let resource_lookup = resolve_binding_resources(db, company, &rows).await?;
    rows.into_iter()
        .map(|row| binding(row, catalogue, &resource_lookup))
        .collect()
}

struct BindingResourceLookup {
    http: HashMap<Uuid, HttpConnectionSlug>,
    mcp: HashMap<Uuid, McpConnectionSlug>,
}

async fn resolve_binding_resources(
    db: &mut PgConnection,
    company: Uuid,
    rows: &[BindingRow],
) -> AppResult<BindingResourceLookup> {
    let mut ids: Vec<Uuid> = rows
        .iter()
        .filter_map(|row| row.resources.as_object())
        .flat_map(|map| map.values())
        .filter_map(|value| value.as_str().and_then(|s| Uuid::parse_str(s).ok()))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(BindingResourceLookup {
            http: HashMap::new(),
            mcp: HashMap::new(),
        });
    }
    let http_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, slug FROM workflow_http_connections \
         WHERE company_id = $1 AND id = ANY($2)",
    )
    .bind(company)
    .bind(&ids)
    .fetch_all(&mut *db)
    .await?;
    let mcp_rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, slug FROM company_mcp_connections \
         WHERE company_id = $1 AND deleted_at IS NULL AND id = ANY($2)",
    )
    .bind(company)
    .bind(&ids)
    .fetch_all(&mut *db)
    .await?;
    let mut http = HashMap::with_capacity(http_rows.len());
    for (id, slug) in http_rows {
        let slug = HttpConnectionSlug::parse(&slug)
            .map_err(|_| super::blueprint::malformed("HTTP connection slug"))?;
        http.insert(id, slug);
    }
    let mcp = mcp_rows
        .into_iter()
        .map(|(id, slug)| (id, McpConnectionSlug::from(slug)))
        .collect();
    Ok(BindingResourceLookup { http, mcp })
}

fn binding(
    row: BindingRow,
    catalogue: &TemplateCatalogue,
    lookup: &BindingResourceLookup,
) -> AppResult<PlanBinding> {
    let form = form(&row, catalogue)?;
    let trigger = row.message_trigger.as_deref().map(trigger).transpose()?;
    let mut resources = BTreeMap::new();
    if let Some(map) = row.resources.as_object() {
        for (slot_key, value) in map {
            let slot = ResourceName::parse(slot_key.clone())
                .map_err(|_| super::blueprint::malformed("binding resource slot"))?;
            let id = value
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(|| super::blueprint::malformed("binding resource id"))?;
            let resolved = if let Some(slug) = lookup.http.get(&id) {
                LiveBindingResource::Http {
                    id,
                    slug: slug.clone(),
                }
            } else if let Some(slug) = lookup.mcp.get(&id) {
                LiveBindingResource::Mcp {
                    id,
                    slug: slug.clone(),
                }
            } else {
                LiveBindingResource::Opaque { id }
            };
            resources.insert(slot, resolved);
        }
    }
    Ok(PlanBinding {
        desk: row.desk,
        id: row.id,
        state_revision: row.state_revision,
        form,
        active: row.active,
        version: row.version_id,
        version_number: u64::try_from(row.version_number).unwrap_or(1),
        definition: row.workflow_id,
        params: row.params,
        trigger,
        // A run-as who is no longer a person of the company reads as the nil principal: plan
        // treats any stated run-as as a change from it.
        run_as: PrincipalId::new(row.run_as.unwrap_or_default()),
        resources,
        escalation: row
            .escalation
            .as_ref()
            .is_some_and(|value| !value.is_null()),
        superseded: row.superseded,
    })
}

/// D1.2 classes 2 to 4: a provisioned responder that recomposes exactly, an edited one, an
/// unedited template copy, else a procedure.
fn form(row: &BindingRow, catalogue: &TemplateCatalogue) -> AppResult<LiveBindingForm> {
    if let (Some(reply), Some(agent)) = (&row.responder_reply, row.responder_agent) {
        let agent = PrincipalId::new(agent);
        let reply = match reply.as_str() {
            "autonomous" => ReplySpec::Autonomous,
            "reviewed" => ReplySpec::Reviewed,
            _ => return Ok(LiveBindingForm::EditedResponder { agent }),
        };
        let slug = row.responder_slug.as_deref().unwrap_or_default();
        let steps: Vec<CustomStep> = match &row.responder_steps {
            None => Vec::new(),
            Some(steps) => serde_json::from_value(steps.clone()).map_err(|error| {
                AppError::Internal(format!(
                    "workflow_provisioning_commands.result.steps: {error}"
                ))
            })?,
        };
        let recomposed = super::workflow::provisioning::reply_source(
            reply_mode(reply),
            &steps,
            slug,
            WorkflowId::new(row.workflow_id),
        );
        return Ok(match recomposed {
            Ok(source) if source == row.source => LiveBindingForm::Responder {
                agent,
                reply,
                steps,
            },
            _ => LiveBindingForm::EditedResponder { agent },
        });
    }
    if let Some(name) = unedited_template(row, catalogue)? {
        return Ok(LiveBindingForm::Template { name });
    }
    Ok(LiveBindingForm::Procedure)
}

pub(super) fn reply_mode(reply: ReplySpec) -> ReplyMode {
    match reply {
        ReplySpec::Autonomous => ReplyMode::Autonomous,
        ReplySpec::Reviewed => ReplyMode::Reviewed,
    }
}

/// r2.1: the copy's template, when the published source is that template's, rebased to the
/// definition, and the catalogue still ships it at the copied revision.
fn unedited_template(row: &BindingRow, catalogue: &TemplateCatalogue) -> AppResult<Option<String>> {
    let Some(origin) = &row.template_origin else {
        return Ok(None);
    };
    let (Some(name), Some(revision)) = (
        origin.get("template").and_then(serde_json::Value::as_str),
        origin.get("revision").and_then(serde_json::Value::as_u64),
    ) else {
        return Err(AppError::Internal(
            "workflow_definitions.template_origin".into(),
        ));
    };
    let Some(template) = catalogue.template(name) else {
        return Ok(None);
    };
    if template.revision().get() != revision {
        return Ok(None);
    }
    let rebased = crate::application::workflow::compiler::rebase_workflow_id(
        &crate::adapters::workflow_source::WorkflowSourceDecoder,
        template.source(),
        WorkflowId::new(row.workflow_id),
    );
    Ok(matches!(rebased, Ok(source) if source == row.source).then(|| name.to_owned()))
}

fn trigger(value: &str) -> AppResult<MessageTrigger> {
    Ok(match value {
        "direct" => MessageTrigger::Direct,
        "any" => MessageTrigger::Any,
        "mentioned" => MessageTrigger::Mentioned,
        "mentioned_or_reply" => MessageTrigger::MentionedOrReply,
        _ => {
            return Err(AppError::Internal(
                "workflow_binding_revisions.message_trigger".into(),
            ));
        }
    })
}

/// The role holders of `units`, with their kind (r2.4).
pub(super) async fn holders(
    db: &mut PgConnection,
    company: Uuid,
    units: &[Uuid],
) -> AppResult<Vec<UnitHolder>> {
    let rows: Vec<(Uuid, String, Uuid, String, bool)> = sqlx::query_as(
        "SELECT role.department_id, role.role, role.principal_id, principal.kind, role.decider \
         FROM department_roles AS role \
         JOIN principals AS principal \
           ON principal.company_id = role.company_id AND principal.id = role.principal_id \
         WHERE role.company_id = $1 AND role.department_id = ANY($2) \
         ORDER BY role.department_id, role.role, role.principal_id",
    )
    .bind(company)
    .bind(units)
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .map(|(unit, role, principal, kind, decider)| {
            Ok(UnitHolder {
                unit: DepartmentId::new(unit),
                role: role
                    .parse::<DepartmentRole>()
                    .map_err(|_| AppError::Internal("department_roles.role".into()))?,
                principal: PrincipalId::new(principal),
                kind: kind
                    .parse::<PrincipalKind>()
                    .map_err(|error| AppError::Internal(error.to_string()))?,
                decider,
            })
        })
        .collect()
}

/// A definition and its latest published version, if any.
#[derive(sqlx::FromRow)]
struct ProcedureRow {
    id: Uuid,
    archived: bool,
    agent_owned: bool,
    revision: i64,
    version: Option<Uuid>,
    draft_revision: Option<i64>,
    content_hash: Option<String>,
    title: Option<String>,
    description: Option<String>,
    source: Option<String>,
}

/// The definitions `ids` names that exist, with what plan checks of a binding to them.
pub(super) async fn procedures(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<PlanProcedure>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<ProcedureRow> = sqlx::query_as(
        "SELECT definition.id, definition.archived, \
                    definition.owner_agent_id IS NOT NULL AS agent_owned, \
                    definition.revision, latest.id AS version, latest.draft_revision, \
                    latest.content_hash, latest.title, latest.description, latest.source \
             FROM workflow_definitions AS definition \
             LEFT JOIN LATERAL ( \
                 SELECT version.id, version.draft_revision, version.content_hash, \
                        version.title, version.description, version.source \
                 FROM workflow_versions AS version \
                 WHERE version.company_id = definition.company_id \
                   AND version.workflow_id = definition.id \
                 ORDER BY version.draft_revision DESC, version.created_at DESC LIMIT 1 \
             ) AS latest ON TRUE \
             WHERE definition.company_id = $1 AND definition.id = ANY($2) \
             ORDER BY definition.id",
    )
    .bind(company)
    .bind(ids)
    .fetch_all(&mut *db)
    .await?;
    let version_ids: Vec<Uuid> = rows.iter().filter_map(|row| row.version).collect();
    let mut selections_by_version = version_selections_on(db, company, &version_ids).await?;
    let mut procedures = Vec::with_capacity(rows.len());
    for ProcedureRow {
        id,
        archived,
        agent_owned,
        revision,
        version,
        draft_revision,
        content_hash,
        title,
        description,
        source,
    } in rows
    {
        let published = match (version, content_hash, title, description, source) {
            (Some(version), Some(content_hash), Some(title), Some(description), Some(source)) => {
                let bundle = super::workflow::selectable_version_on(
                    db,
                    CompanyId::new(company),
                    VersionId::new(version),
                )
                .await?;
                let selections = selections_by_version.remove(&version).unwrap_or_default();
                let operations = selections
                    .missing
                    .is_empty()
                    .then_some(selections.operations);
                match bundle {
                    Some(bundle) => {
                        let audit =
                            super::workflow::provisioning::extract_published_procedure_audit_on(
                                db,
                                CompanyId::new(company),
                                &bundle,
                                version,
                            )
                            .await?;
                        Some(PublishedProcedure {
                            version,
                            content_hash,
                            title,
                            description,
                            source,
                            operations,
                            requirements:
                                crate::application::workflow::roles::bundle_role_requirements(
                                    &bundle,
                                ),
                            resource_requirements: bundle
                                .compiled()
                                .graph()
                                .definition()
                                .resources
                                .clone(),
                            audit: Some(audit),
                        })
                    }
                    None => None,
                }
            }
            _ => None,
        };
        procedures.push(PlanProcedure {
            id,
            archived,
            agent_owned,
            revision: u64::try_from(revision)
                .map_err(|_| super::blueprint::malformed("a definition revision"))?,
            unpublished_draft: draft_revision.is_none_or(|published| revision > published),
            published,
            managing_units: managing_units(db, company, id).await?,
        });
    }
    Ok(procedures)
}

/// `workflow_definition_management_role`'s units: those of its active desk bindings, else its
/// managing department. A company-wide or agent binding reads as the root.
async fn managing_units(
    db: &mut PgConnection,
    company: Uuid,
    definition: Uuid,
) -> AppResult<Vec<DepartmentId>> {
    let units: Vec<Uuid> = sqlx::query_scalar(
        "WITH active AS ( \
             SELECT binding.channel_id FROM workflow_bindings AS binding \
             JOIN workflow_binding_revisions AS configuration \
               ON configuration.company_id = binding.company_id \
              AND configuration.binding_id = binding.id \
              AND configuration.revision = binding.configuration_revision \
             JOIN workflow_versions AS version \
               ON version.company_id = configuration.company_id \
              AND version.id = configuration.version_id \
             WHERE binding.company_id = $1 AND binding.active AND version.workflow_id = $2 \
         ) \
         SELECT DISTINCT COALESCE(channel.department_id, root.id) \
         FROM active \
         LEFT JOIN channels AS channel \
           ON channel.company_id = $1 AND channel.id = active.channel_id \
         CROSS JOIN LATERAL (SELECT id FROM departments \
             WHERE company_id = $1 AND parent_id IS NULL) AS root \
         UNION \
         SELECT definition.managing_department_id FROM workflow_definitions AS definition \
         WHERE definition.company_id = $1 AND definition.id = $2 \
           AND NOT EXISTS (SELECT 1 FROM active)",
    )
    .bind(company)
    .bind(definition)
    .fetch_all(&mut *db)
    .await?;
    Ok(units.into_iter().map(DepartmentId::new).collect())
}

/// For each person `slugs` names, the units among `units` they manage (r2.3).
pub(super) async fn managers(
    db: &mut PgConnection,
    company: Uuid,
    slugs: &[String],
    units: &[Uuid],
) -> AppResult<Vec<PersonManagement>> {
    if slugs.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(Uuid, bool, Vec<Uuid>)> = sqlx::query_as(
        "SELECT principal.id, \
                COALESCE(membership.role IN ('owner', 'admin'), false), \
                COALESCE(ARRAY(SELECT unit FROM unnest($3::uuid[]) AS unit \
                    WHERE unit_management_role(principal.user_id, $1, unit) IS NOT NULL), '{}') \
         FROM addresses AS address \
         JOIN principals AS principal \
           ON principal.company_id = address.company_id AND principal.id = address.principal_id \
          AND principal.kind = 'person' \
         LEFT JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS membership \
           ON TRUE \
         WHERE address.company_id = $1 AND address.slug::text = ANY($2) \
         ORDER BY principal.id",
    )
    .bind(company)
    .bind(slugs)
    .bind(units)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(principal, owner_or_admin, units)| PersonManagement {
            principal: PrincipalId::new(principal),
            owner_or_admin,
            units: units.into_iter().map(DepartmentId::new).collect(),
        })
        .collect())
}

/// A setup plan resolves only stand-ins already installed by its creating transaction.
/// The sealed binding writer still checks the exact target association and live tenure.
pub(super) async fn setup_managers(
    db: &mut PgConnection,
    company: Uuid,
    slugs: &[String],
    units: &[Uuid],
) -> AppResult<Vec<PersonManagement>> {
    if slugs.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<(Uuid, bool, Vec<Uuid>)> = sqlx::query_as(
        "SELECT seat.principal_id, scope.role='admin', ARRAY(SELECT unit FROM unnest($3::uuid[]) AS unit
              WHERE unit_management_role_for_principal($1,unit,seat.principal_id,scope.role) IS NOT NULL)
         FROM sandbox_standins AS seat
         JOIN sandbox_companies AS setup ON setup.company_id=seat.company_id
         JOIN departments AS root ON root.company_id=seat.company_id AND root.is_root
         JOIN department_members AS member ON (member.company_id,member.department_id,member.principal_id)=
              (seat.company_id,root.id,seat.principal_id)
         CROSS JOIN LATERAL (SELECT CASE WHEN EXISTS (
           SELECT 1 FROM department_roles AS role WHERE (role.company_id,role.department_id,role.principal_id)=
             (seat.company_id,root.id,seat.principal_id) AND role.role='admin') THEN 'admin' ELSE '' END AS role) AS scope
         WHERE seat.company_id=$1 AND seat.address::text=ANY($2) AND member.access_level IS NOT NULL
           AND setup.status='creating' AND setup.creation_xact=pg_current_xact_id_if_assigned()
           AND setup.expires_at>clock_timestamp() ORDER BY seat.principal_id",
    ).bind(company).bind(slugs).bind(units).fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(principal, owner_or_admin, units)| PersonManagement {
            principal: PrincipalId::new(principal),
            owner_or_admin,
            units: units.into_iter().map(DepartmentId::new).collect(),
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct ScheduleRow {
    id: Uuid,
    channel_id: Uuid,
    binding_id: Uuid,
    binding_company_wide: bool,
    name: String,
    schedule_type: String,
    interval_seconds: Option<i64>,
    timezone: String,
    enabled: bool,
    next_run_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// The schedules on `desks` (plan 10 p04 B2, r2.5), up to the plan's list bound.
pub(super) async fn desk_schedules(
    db: &mut PgConnection,
    company: Uuid,
    desks: &[Uuid],
) -> AppResult<Vec<crate::application::ports::blueprint::PlanSchedule>> {
    use crate::application::blueprint::operation::LiveCadence;
    use crate::application::ports::blueprint::{MAX_PLAN_LIST_ROWS, PlanSchedule};
    use crate::domain::entities::schedule::{ScheduleTimezone, ScheduleType};
    if desks.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<ScheduleRow> = sqlx::query_as(
        "SELECT schedule.id, schedule.channel_id, schedule.binding_id, schedule.binding_company_wide, \
                schedule.name, schedule.schedule_type, schedule.interval_seconds, schedule.timezone, \
                schedule.enabled, schedule.next_run_at \
         FROM channel_schedules AS schedule \
         WHERE schedule.company_id = $1 AND schedule.channel_id = ANY($2) \
           AND NOT EXISTS (SELECT 1 FROM departments AS unit WHERE unit.company_id = schedule.company_id \
                AND (unit.learning_pass_schedule_id = schedule.id OR unit.learning_pass_binding_id = schedule.binding_id)) \
         ORDER BY schedule.channel_id, schedule.binding_id, schedule.name, schedule.id LIMIT $3",
    )
    .bind(company)
    .bind(desks)
    .bind(MAX_PLAN_LIST_ROWS as i64 + 1)
    .fetch_all(&mut *db)
    .await?;
    if rows.len() > MAX_PLAN_LIST_ROWS {
        return Err(crate::application::blueprint::parse::too_large(
            "too many schedules on these desks",
        ));
    }
    rows.into_iter()
        .map(|row| {
            let kind: ScheduleType = row
                .schedule_type
                .parse()
                .map_err(|_| super::blueprint::malformed("a schedule type"))?;
            let cadence = match (kind, row.interval_seconds, row.next_run_at) {
                (ScheduleType::Interval, Some(seconds), _) => LiveCadence::Every(
                    u64::try_from(seconds)
                        .map_err(|_| super::blueprint::malformed("a schedule interval"))?,
                ),
                (ScheduleType::OneOff, _, Some(at)) => LiveCadence::At(at),
                (ScheduleType::OneOff, _, None) => LiveCadence::Spent,
                (ScheduleType::Interval, None, _) => {
                    return Err(super::blueprint::malformed("a schedule interval"));
                }
            };
            Ok(PlanSchedule {
                id: row.id,
                desk: row.channel_id,
                binding: row.binding_id,
                company_wide: row.binding_company_wide,
                name: row.name,
                cadence,
                timezone: row
                    .timezone
                    .parse::<ScheduleTimezone>()
                    .map_err(|_| super::blueprint::malformed("a schedule timezone"))?,
                enabled: row.enabled,
            })
        })
        .collect()
}

#[derive(sqlx::FromRow)]
struct WebhookTriggerRow {
    id: Uuid,
    channel_id: Uuid,
    workflow_binding_id: Uuid,
    slug: String,
    verifier_kind: String,
    verifier_config: serde_json::Value,
    filter_rules: serde_json::Value,
    input_mapping: serde_json::Value,
    idempotency_key_path: Option<String>,
    max_payload_bytes: i32,
    max_runs_per_minute: i32,
    retention_days: i32,
    max_dedup_rows: i32,
}

/// Portable desk-scoped webhook triggers for Blueprint planning and export.
/// Explicitly omits `encrypted_primary_secret`, `encrypted_secondary_secret`,
/// `secondary_expires_at`, and `endpoint_key` so secrets never enter the Blueprint read path.
pub(super) async fn desk_webhooks(
    db: &mut PgConnection,
    company: Uuid,
    desks: &[Uuid],
) -> AppResult<Vec<crate::application::ports::blueprint::PlanWebhookTrigger>> {
    use crate::application::ports::blueprint::{MAX_PLAN_LIST_ROWS, PlanWebhookTrigger};
    use crate::domain::workflow::{TriggerSlug, WebhookVerifierKind};
    if desks.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<WebhookTriggerRow> = sqlx::query_as(
        "SELECT id, channel_id, workflow_binding_id, slug, verifier_kind, verifier_config, \
                filter_rules, input_mapping, idempotency_key_path, max_payload_bytes, \
                max_runs_per_minute, retention_days, max_dedup_rows \
         FROM workflow_webhook_triggers \
         WHERE company_id = $1 AND channel_id = ANY($2) \
         ORDER BY channel_id, workflow_binding_id, slug, id LIMIT $3",
    )
    .bind(company)
    .bind(desks)
    .bind(MAX_PLAN_LIST_ROWS as i64 + 1)
    .fetch_all(&mut *db)
    .await?;
    if rows.len() > MAX_PLAN_LIST_ROWS {
        return Err(crate::application::blueprint::parse::too_large(
            "too many webhook triggers on these desks",
        ));
    }
    rows.into_iter()
        .map(|row| {
            let filter_rules = row
                .filter_rules
                .as_array()
                .cloned()
                .ok_or_else(|| super::blueprint::malformed("webhook filter_rules"))?;
            Ok(PlanWebhookTrigger {
                id: row.id,
                desk: row.channel_id,
                binding: row.workflow_binding_id,
                slug: TriggerSlug::parse(row.slug)
                    .map_err(|_| super::blueprint::malformed("a webhook trigger slug"))?,
                verifier: row
                    .verifier_kind
                    .parse::<WebhookVerifierKind>()
                    .map_err(|_| super::blueprint::malformed("a webhook verifier kind"))?,
                verifier_config: row.verifier_config,
                filter_rules,
                input_mapping: row.input_mapping,
                idempotency_key_path: row.idempotency_key_path,
                max_payload_bytes: u32::try_from(row.max_payload_bytes)
                    .map_err(|_| super::blueprint::malformed("webhook max_payload_bytes"))?,
                max_runs_per_minute: u32::try_from(row.max_runs_per_minute)
                    .map_err(|_| super::blueprint::malformed("webhook max_runs_per_minute"))?,
                retention_days: u32::try_from(row.retention_days)
                    .map_err(|_| super::blueprint::malformed("webhook retention_days"))?,
                max_dedup_rows: u32::try_from(row.max_dedup_rows)
                    .map_err(|_| super::blueprint::malformed("webhook max_dedup_rows"))?,
            })
        })
        .collect()
}

#[derive(sqlx::FromRow)]
struct ChangeWatcherRow {
    id: Uuid,
    channel_id: Uuid,
    workflow_binding_id: Uuid,
    slug: String,
    source_kind: String,
    connection_slug: String,
    operation_name: String,
    query_template_json: serde_json::Value,
    timezone: String,
    check_interval_seconds: i32,
    diff_mode: String,
    diff_config: serde_json::Value,
    seed_without_firing: bool,
    emit_on_no_change: bool,
    max_runs_per_poll: i32,
    max_runs_per_minute: i32,
    retention_days: i32,
    max_seen_items: i32,
    status: String,
}

/// Portable desk-scoped change-watchers for Blueprint planning and export.
pub(super) async fn desk_watchers(
    db: &mut PgConnection,
    company: Uuid,
    desks: &[Uuid],
) -> AppResult<Vec<crate::application::ports::blueprint::PlanChangeWatcher>> {
    use crate::application::ports::blueprint::{MAX_PLAN_LIST_ROWS, PlanChangeWatcher};
    use crate::domain::entities::schedule::ScheduleTimezone;
    use crate::domain::workflow::{
        ChangeWatchDiffModeKind, ChangeWatchSourceKind, TriggerConnectionSlug,
        TriggerOperationName, TriggerSlug,
    };
    if desks.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<ChangeWatcherRow> = sqlx::query_as(
        "SELECT id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
                operation_name, query_template_json, timezone, check_interval_seconds, diff_mode, \
                diff_config, seed_without_firing, emit_on_no_change, max_runs_per_poll, \
                max_runs_per_minute, retention_days, max_seen_items, status \
         FROM workflow_change_watchers \
         WHERE company_id = $1 AND channel_id = ANY($2) \
         ORDER BY channel_id, workflow_binding_id, slug, id LIMIT $3",
    )
    .bind(company)
    .bind(desks)
    .bind(MAX_PLAN_LIST_ROWS as i64 + 1)
    .fetch_all(&mut *db)
    .await?;
    if rows.len() > MAX_PLAN_LIST_ROWS {
        return Err(crate::application::blueprint::parse::too_large(
            "too many change-watchers on these desks",
        ));
    }
    rows.into_iter()
        .map(|row| {
            Ok(PlanChangeWatcher {
                id: row.id,
                desk: row.channel_id,
                binding: row.workflow_binding_id,
                slug: TriggerSlug::parse(row.slug)
                    .map_err(|_| super::blueprint::malformed("a change-watcher slug"))?,
                source_kind: row
                    .source_kind
                    .parse::<ChangeWatchSourceKind>()
                    .map_err(|_| super::blueprint::malformed("a change-watcher source_kind"))?,
                connection_slug: TriggerConnectionSlug::parse(row.connection_slug)
                    .map_err(|_| super::blueprint::malformed("a change-watcher connection_slug"))?,
                operation_name: TriggerOperationName::parse(row.operation_name)
                    .map_err(|_| super::blueprint::malformed("a change-watcher operation_name"))?,
                query_template: row.query_template_json,
                timezone: row
                    .timezone
                    .parse::<ScheduleTimezone>()
                    .map_err(|_| super::blueprint::malformed("a change-watcher timezone"))?,
                check_interval_seconds: u32::try_from(row.check_interval_seconds)
                    .map_err(|_| super::blueprint::malformed("watcher check_interval_seconds"))?,
                diff_mode: row
                    .diff_mode
                    .parse::<ChangeWatchDiffModeKind>()
                    .map_err(|_| super::blueprint::malformed("a change-watcher diff_mode"))?,
                diff_config: row.diff_config,
                seed_without_firing: row.seed_without_firing,
                emit_on_no_change: row.emit_on_no_change,
                max_runs_per_poll: u32::try_from(row.max_runs_per_poll)
                    .map_err(|_| super::blueprint::malformed("watcher max_runs_per_poll"))?,
                max_runs_per_minute: u32::try_from(row.max_runs_per_minute)
                    .map_err(|_| super::blueprint::malformed("watcher max_runs_per_minute"))?,
                retention_days: u32::try_from(row.retention_days)
                    .map_err(|_| super::blueprint::malformed("watcher retention_days"))?,
                max_seen_items: u32::try_from(row.max_seen_items)
                    .map_err(|_| super::blueprint::malformed("watcher max_seen_items"))?,
                enabled: row.status != "paused",
            })
        })
        .collect()
}

/// Bounded company-wide live webhook trigger slug ownership (`slug -> workflow_binding_id`)
/// for the slugs named by the Blueprint, hitting `UNIQUE (company_id, slug)`. Never selects
/// secrets or endpoint keys.
pub(super) async fn company_webhook_slugs(
    db: &mut PgConnection,
    company: Uuid,
    slugs: &[String],
) -> AppResult<std::collections::BTreeMap<crate::domain::workflow::TriggerSlug, Uuid>> {
    use crate::domain::workflow::TriggerSlug;
    if slugs.is_empty() {
        return Ok(std::collections::BTreeMap::new());
    }
    let rows: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT slug, workflow_binding_id FROM workflow_webhook_triggers \
         WHERE company_id = $1 AND slug = ANY($2) ORDER BY slug",
    )
    .bind(company)
    .bind(slugs)
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .map(|(slug, binding)| {
            Ok((
                TriggerSlug::parse(slug)
                    .map_err(|_| super::blueprint::malformed("a webhook trigger slug"))?,
                binding,
            ))
        })
        .collect()
}

/// Bounded company-wide live change-watcher slug ownership (`slug -> workflow_binding_id`)
/// for the slugs named by the Blueprint, hitting `UNIQUE (company_id, slug)`.
pub(super) async fn company_watcher_slugs(
    db: &mut PgConnection,
    company: Uuid,
    slugs: &[String],
) -> AppResult<std::collections::BTreeMap<crate::domain::workflow::TriggerSlug, Uuid>> {
    use crate::domain::workflow::TriggerSlug;
    if slugs.is_empty() {
        return Ok(std::collections::BTreeMap::new());
    }
    let rows: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT slug, workflow_binding_id FROM workflow_change_watchers \
         WHERE company_id = $1 AND slug = ANY($2) ORDER BY slug",
    )
    .bind(company)
    .bind(slugs)
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .map(|(slug, binding)| {
            Ok((
                TriggerSlug::parse(slug)
                    .map_err(|_| super::blueprint::malformed("a change-watcher slug"))?,
                binding,
            ))
        })
        .collect()
}

#[derive(Default)]
pub(in crate::adapters::persistence) struct VersionSelections {
    pub operations: Vec<ProcedureOperationSpec>,
    pub missing: Vec<MissingProcedureOperation>,
}

/// Shared batched reader for normalized publish-time HTTP and MCP selections of `version_ids`,
/// joining live HTTP connections and non-deleted (`deleted_at IS NULL`) MCP connections.
pub(in crate::adapters::persistence) async fn version_selections_on(
    db: &mut PgConnection,
    company: Uuid,
    version_ids: &[Uuid],
) -> AppResult<HashMap<Uuid, VersionSelections>> {
    if version_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let http_rows: Vec<(Uuid, Option<String>, Option<String>, String)> = sqlx::query_as(
        "SELECT selection.version_id, selection.slot_name, connection.slug, selection.operation_name \
         FROM workflow_version_http_selections AS selection \
         LEFT JOIN workflow_http_connections AS connection \
           ON connection.company_id = selection.company_id AND connection.id = selection.connection_id \
         WHERE selection.company_id = $1 AND selection.version_id = ANY($2) \
         ORDER BY selection.version_id, selection.\"position\"",
    )
    .bind(company)
    .bind(version_ids)
    .fetch_all(&mut *db)
    .await?;
    let mcp_rows: Vec<(Uuid, String, Option<String>, String)> = sqlx::query_as(
        "SELECT selection.version_id, selection.slot_name, connection.slug, selection.tool_name \
         FROM workflow_version_mcp_selections AS selection \
         LEFT JOIN company_mcp_connections AS connection \
           ON connection.company_id = selection.company_id AND connection.id = selection.connection_id \
          AND connection.deleted_at IS NULL \
         WHERE selection.company_id = $1 AND selection.version_id = ANY($2) \
         ORDER BY selection.version_id, selection.\"position\"",
    )
    .bind(company)
    .bind(version_ids)
    .fetch_all(&mut *db)
    .await?;
    let mut by_version: HashMap<Uuid, VersionSelections> = HashMap::new();
    for (version_id, slot_name, slug, operation_name) in http_rows {
        let slot = slot_name
            .map(|name| {
                ResourceName::parse(name)
                    .map_err(|_| super::blueprint::malformed("HTTP selection slot"))
            })
            .transpose()?;
        let operation = TypeName::parse(operation_name)
            .map_err(|_| super::blueprint::malformed("HTTP selection operation"))?;
        let entry = by_version.entry(version_id).or_default();
        if let Some(slug) = slug {
            let connection = HttpConnectionSlug::parse(&slug)
                .map_err(|_| super::blueprint::malformed("HTTP connection slug"))?;
            entry.operations.push(ProcedureOperationSpec {
                slot,
                target: ProcedureOperationTarget::Http(HttpGrant {
                    connection,
                    operation,
                }),
            });
        } else {
            entry
                .missing
                .push(MissingProcedureOperation { slot, operation });
        }
    }
    for (version_id, slot_name, slug, tool_name) in mcp_rows {
        let slot = ResourceName::parse(slot_name)
            .map_err(|_| super::blueprint::malformed("MCP selection slot"))?;
        let operation = TypeName::parse(tool_name)
            .map_err(|_| super::blueprint::malformed("MCP selection tool"))?;
        let entry = by_version.entry(version_id).or_default();
        if let Some(slug) = slug {
            entry.operations.push(ProcedureOperationSpec {
                slot: Some(slot),
                target: ProcedureOperationTarget::Mcp(McpGrant {
                    connection: McpConnectionSlug::from(slug),
                    operation,
                }),
            });
        } else {
            entry.missing.push(MissingProcedureOperation {
                slot: Some(slot),
                operation,
            });
        }
    }
    for selections in by_version.values_mut() {
        selections
            .operations
            .sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
    }
    Ok(by_version)
}

#[derive(sqlx::FromRow)]
struct UnitProcedureRow {
    id: Uuid,
    unit: Uuid,
    revision: i64,
    version: Option<Uuid>,
    draft_revision: Option<i64>,
    title: Option<String>,
    description: Option<String>,
    source: Option<String>,
}

/// The procedures `units` manage that a document carries (D1.6): not archived, not an agent's
/// own, not a template copy, not a desk provisioning's or a native broker's definition. Each
/// with its latest publication, which is `None` when a newer draft exists, none was published, or
/// a captured operation connection was deleted / soft-deleted.
pub(super) async fn unit_procedures(
    db: &mut PgConnection,
    company: Uuid,
    units: &[Uuid],
) -> AppResult<Vec<crate::application::ports::blueprint::UnitProcedure>> {
    use crate::application::blueprint::document::ProcedureSpec;
    use crate::application::blueprint::parse::MAX_PROCEDURES;
    use crate::application::ports::blueprint::UnitProcedure;
    let rows: Vec<UnitProcedureRow> = sqlx::query_as(
        "SELECT definition.id, definition.managing_department_id AS unit, definition.revision, \
                latest.id AS version, latest.draft_revision, latest.title, latest.description, \
                latest.source \
         FROM workflow_definitions AS definition \
         LEFT JOIN LATERAL ( \
             SELECT version.id, version.draft_revision, version.title, version.description, \
                    version.source \
             FROM workflow_versions AS version \
             WHERE version.company_id = definition.company_id \
               AND version.workflow_id = definition.id \
             ORDER BY version.draft_revision DESC, version.created_at DESC LIMIT 1 \
         ) AS latest ON TRUE \
         WHERE definition.company_id = $1 AND definition.managing_department_id = ANY($2) \
           AND NOT definition.archived AND definition.owner_agent_id IS NULL \
           AND definition.template_origin IS NULL \
           AND NOT EXISTS (SELECT 1 FROM workflow_provisioning_commands AS command \
               WHERE command.company_id = definition.company_id \
                 AND command.result ->> 'workflow_id' = definition.id::text) \
           AND NOT EXISTS (SELECT 1 FROM native_mcp_brokers AS broker \
               WHERE broker.company_id = definition.company_id \
                 AND broker.workflow_id = definition.id) \
         ORDER BY definition.id LIMIT $3",
    )
    .bind(company)
    .bind(units)
    .bind(MAX_PROCEDURES as i64 + 1)
    .fetch_all(&mut *db)
    .await?;
    let current_versions: Vec<Uuid> = rows
        .iter()
        .filter(|row| row.draft_revision == Some(row.revision))
        .filter_map(|row| row.version)
        .collect();
    let mut selections_by_version = version_selections_on(db, company, &current_versions).await?;
    // One past the bound tells export the procedures do not fit; it lists them as left out
    // (B2-F4).
    Ok(rows
        .into_iter()
        .map(|row| {
            let current = row.draft_revision == Some(row.revision);
            let (published, missing_operations) =
                match (current, row.version, row.title, row.description, row.source) {
                    (true, Some(version), Some(title), Some(description), Some(source)) => {
                        let selections = selections_by_version.remove(&version).unwrap_or_default();
                        if !selections.missing.is_empty() {
                            (None, selections.missing)
                        } else {
                            let operations = (!selections.operations.is_empty())
                                .then_some(selections.operations);
                            (
                                Some(ProcedureSpec {
                                    id: row.id,
                                    title,
                                    description,
                                    source,
                                    operations,
                                }),
                                Vec::new(),
                            )
                        }
                    }
                    _ => (None, Vec::new()),
                };
            UnitProcedure {
                unit: crate::entities::department::DepartmentId::new(row.unit),
                id: row.id,
                published,
                missing_operations,
            }
        })
        .collect())
}
