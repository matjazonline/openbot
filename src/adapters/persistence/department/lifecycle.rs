//! Department creation, editing and retained-history deletion guards.
use super::*;

/// Create a department with its desk, and its lead when one is named (01DEP-P03-D8). The caller
/// holds the company write lock and `actor`'s account row, and authorized the create as `acting`.
pub(crate) async fn create_department_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    company: CompanyId,
    actor: WorkflowActor,
    acting: ManagementRole,
    write: &DepartmentWrite,
    lead: Option<PrincipalId>,
) -> AppResult<Department> {
    create_department_with_id_on(
        tx,
        templates,
        company,
        actor,
        acting,
        DepartmentId::random(),
        write,
        lead,
    )
    .await
}

/// [`create_department_on`] under a caller-chosen id, for a creator that replays by id
/// (onboarding's first department, 01DEP-P03-D4).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_department_with_id_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    company: CompanyId,
    actor: WorkflowActor,
    acting: ManagementRole,
    id: DepartmentId,
    write: &DepartmentWrite,
    lead: Option<PrincipalId>,
) -> AppResult<Department> {
    let parent_id = Some(match write.parent_id {
        Some(parent) => parent,
        None => super::super::company::root_on(tx, company).await?,
    });
    if let Some(parent) = parent_id {
        let parent = active(lock_parent_on(tx, company, parent).await?)?;
        check_shape_on(tx, company, id, &write.name, &parent).await?;
    }
    let department = insert_department_on(tx, company, id, write, parent_id).await?;
    // First, so the department's history starts with its creation; a named lead follows.
    super::audit::record_on(
        tx,
        company,
        actor,
        acting,
        department.id,
        super::AdministrationEvent::Created,
    )
    .await?;
    if let Some(lead) = lead {
        assign_department_role_on(
            tx,
            templates,
            company,
            actor,
            department.id,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: lead,
                decider: false,
            },
        )
        .await?;
    }
    // A goal's sponsors, in the creating transaction (Plan08 03A.4): the first one decides.
    if let Some(goal) = &write.goal {
        for (index, sponsor) in goal.sponsors.iter().enumerate() {
            assign_department_role_on(
                tx,
                templates,
                company,
                actor,
                department.id,
                DepartmentRoleAssignment {
                    role: DepartmentRole::Sponsor,
                    principal: *sponsor,
                    decider: index == 0,
                },
            )
            .await?;
        }
    }
    // Boxed: an agent lead's desk descends into template compilation and publication.
    Box::pin(provision_department_desk_on(
        tx,
        templates,
        company,
        actor,
        &department,
        lead,
    ))
    .await?;
    Ok(department)
}

async fn insert_department_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    id: DepartmentId,
    write: &DepartmentWrite,
    parent_id: Option<DepartmentId>,
) -> AppResult<Department> {
    let created_by = serde_json::to_value(
        write
            .created_by
            .clone()
            .unwrap_or_else(CreationProvenance::system),
    )
    .map_err(|error| AppError::Internal(error.to_string()))?;
    let department = sqlx::query_as::<_, DepartmentDb>(&format!(
        "INSERT INTO departments AS department \
             (id, company_id, name, slug, description, charter, parent_id, icon, created_by, \
              escalation, kind, target_date) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING {DEPARTMENT_COLUMNS}"
    ))
    .bind(id.as_uuid())
    .bind(company.as_uuid())
    .bind(&write.name)
    .bind(&write.slug)
    .bind(&write.description)
    .bind(&write.charter)
    .bind(parent_id.map(DepartmentId::as_uuid))
    .bind(write.icon.unwrap_or_default().as_str())
    .bind(created_by)
    .bind(
        write
            .escalation
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| AppError::Internal(error.to_string()))?,
    )
    .bind(
        match write.goal {
            Some(_) => DepartmentKind::Goal,
            None => DepartmentKind::Standing,
        }
        .as_str(),
    )
    .bind(write.goal.as_ref().and_then(|goal| goal.target_date))
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| slug_conflict(error, &write.slug))?;
    let department = Department::try_from(department)?;
    super::super::memory::ensure_on(
        tx,
        company.as_uuid(),
        crate::application::memory::NamespaceOwner::Unit(department.id),
    )
    .await?;
    Ok(department)
}

/// Apply an edit to a department under its row lock. The caller holds the company write lock.
pub(crate) async fn update_department_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    edit: &DepartmentEdit,
) -> AppResult<Department> {
    let current = active(lock_department_on(tx, company, department).await?)?;
    let name = edit.name.clone().unwrap_or_else(|| current.name.clone());
    let slug = edit
        .slug
        .clone()
        .unwrap_or_else(|| current.slug.to_string());
    let description = edit
        .description
        .clone()
        .unwrap_or_else(|| current.description.clone());
    let charter = edit
        .charter
        .clone()
        .unwrap_or_else(|| current.charter.clone());
    let icon = edit.icon.unwrap_or(current.icon);
    if current.is_root
        && (edit.parent_id.unwrap_or(current.parent_id) != current.parent_id
            || slug != current.slug.as_str())
    {
        return Err(AppError::BadRequest(
            "The company root cannot be reparented or renamed independently.".into(),
        ));
    }
    let parent_id = if current.is_root {
        None
    } else {
        Some(match edit.parent_id.unwrap_or(current.parent_id) {
            Some(parent) => parent,
            None => super::super::company::root_on(tx, company).await?,
        })
    };
    let escalation = edit.escalation.unwrap_or(current.escalation);
    let kind = edit.kind.unwrap_or(current.kind);
    let target_date = edit.target_date.unwrap_or(current.target_date);
    unit_kind_shape(current.is_root, kind, target_date)?;
    // Plan08 03C.1 (gate 08G-P03-D2 D2.1): a `total` cap belongs to a goal; the trigger
    // `departments_goal_budget` refuses the same under this row's lock.
    if current.kind == DepartmentKind::Goal && kind == DepartmentKind::Standing {
        let capped: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM unit_budgets \
                             WHERE company_id = $1 AND unit_id = $2 AND period = 'total')",
        )
        .bind(company.as_uuid())
        .bind(department.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
        if capped {
            return Err(AppError::BadRequest(
                "department.goal_budget_on_standing: clear the goal's total cap first.".into(),
            ));
        }
    }
    if parent_id != current.parent_id
        && let Some(parent) = parent_id
    {
        let parent = active(lock_parent_on(tx, company, parent).await?)?;
        check_shape_on(tx, company, department, &name, &parent).await?;
        super::super::learning::check_reparent_chain_cap_on(tx, company, department, parent.id)
            .await?;
    }
    let updated = sqlx::query_as::<_, DepartmentDb>(&format!(
        "UPDATE departments AS department \
            SET name = $3, slug = $4, description = $5, charter = $6, parent_id = $7, escalation = $8, \
                kind = $9, target_date = $10, icon = $11 \
          WHERE department.company_id = $1 AND department.id = $2 \
         RETURNING {DEPARTMENT_COLUMNS}"
    ))
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .bind(&name)
    .bind(&slug)
    .bind(&description)
    .bind(&charter)
    .bind(parent_id.map(DepartmentId::as_uuid))
    .bind(escalation.map(serde_json::to_value).transpose().map_err(|error| AppError::Internal(error.to_string()))?)
    .bind(kind.as_str())
    .bind(target_date)
    .bind(icon.as_str())
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| slug_conflict(error, &slug))?;
    let updated = Department::try_from(updated)?;
    // The moved department's desks gain a new parent head; the old and the new parent's desks
    // lose and gain its heads as a child's (01DEP-C002; `heads_unit`, plan 11 01B).
    if updated.parent_id != current.parent_id {
        let mut reach = vec![department];
        reach.extend(current.parent_id);
        reach.extend(updated.parent_id);
        sync_department_grants_on(tx, company, &reach).await?;
        Box::pin(super::super::workflow::follow_reviewers::refresh_on(
            tx, company,
        ))
        .await?;
    }
    Ok(updated)
}

/// Delete a department that has no child departments; its members and roles go with it. The
/// caller holds the company write lock.
async fn guard_department_delete_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: DepartmentScope,
    current: &Department,
) -> AppResult<()> {
    let company = scope.company;
    if current.is_root {
        return Err(AppError::BadRequest(
            "The company root cannot be deleted.".into(),
        ));
    }
    let department = current.id;
    let has_children: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM departments AS child \
                         WHERE child.company_id = $1 AND child.parent_id = $2)",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    if has_children {
        return Err(AppError::Conflict(format!(
            "Department '{}' still has child departments. Move or delete them first.",
            current.name
        )));
    }
    // A goal with recorded work keeps it (Plan08 03B.1); the foreign keys refuse the same.
    let recorded_goal: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workflow_runs WHERE company_id = $1 AND goal_unit_id = $2) \
             OR EXISTS (SELECT 1 FROM threads WHERE company_id = $1 AND goal_unit_id = $2) \
             OR EXISTS (SELECT 1 FROM room_discussions WHERE company_id = $1 AND goal_unit_id = $2)",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    if recorded_goal {
        return Err(AppError::Conflict(format!(
            "Department '{}' has work recorded for it as a goal and cannot be deleted. Archive it instead.",
            current.name
        )));
    }
    let owns_desks: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM channels AS desk \
                         WHERE desk.company_id = $1 AND desk.department_id = $2)",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    if owns_desks {
        return Err(AppError::Conflict(format!(
            "Department '{}' still owns desks. Move them to another department or delete them first.",
            current.name
        )));
    }
    // Skills and connections belong to a unit (Plan07); the foreign keys enforce this and the
    // message names what to move first.
    let (owned, total) = crate::adapters::persistence::unit_resources::owned_resources_on(
        tx,
        scope.actor.user_id(),
        company.as_uuid(),
        department.as_uuid(),
        10,
    )
    .await?;
    if total > 0 {
        let more = total - owned.len() as i64;
        let more = if more > 0 {
            format!(" (and {more} more)")
        } else {
            String::new()
        };
        return Err(AppError::Conflict(format!(
            "Department '{}' still owns skills or connections: {}{more}. Move them first.",
            current.name,
            owned.join(", "),
        )));
    }
    let owns_definitions: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_definitions WHERE company_id=$1 AND managing_department_id=$2)",
    ).bind(company.as_uuid()).bind(department.as_uuid()).fetch_one(&mut **tx).await?;
    if owns_definitions {
        return Err(AppError::Conflict(format!(
            "Department '{}' still owns workflow definitions and cannot be deleted.",
            current.name,
        )));
    }
    let captured: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workflow_run_role_bindings WHERE company_id=$1 AND department_id=$2)",
    ).bind(company.as_uuid()).bind(department.as_uuid()).fetch_one(&mut **tx).await?;
    if captured {
        return Err(AppError::Conflict(format!(
            "Department '{}' is retained by workflow role history and cannot be deleted.",
            current.name
        )));
    }
    Ok(())
}

pub(crate) async fn delete_department_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: DepartmentScope,
    department: DepartmentId,
) -> AppResult<()> {
    let company = scope.company;
    let current = lock_department_on(tx, company, department).await?;
    guard_department_delete_on(tx, scope, &current).await?;
    // Its member and role rows cascade with it: lock their principals first, as row deletes do.
    let placed = super::archive::placed_principals_on(tx, company, &[department.as_uuid()]).await?;
    lock_principals_on(tx, company, &placed).await?;
    rehome_agents_on(tx, company, &current).await?;
    super::super::memory::retire_namespaces_on(
        tx,
        company.as_uuid(),
        crate::application::memory::NamespaceOwner::Unit(department),
    )
    .await?;
    sqlx::query("DELETE FROM departments WHERE company_id = $1 AND id = $2")
        .bind(company.as_uuid())
        .bind(department.as_uuid())
        .execute(&mut **tx)
        .await
        .map_err(delete_error)?;
    super::super::workflow::role_binding::check_principals_on(tx, company, &placed).await?;
    // Its heads were a child's heads on the parent's desks.
    if let Some(parent) = current.parent_id {
        sync_department_grants_on(tx, company, &[parent]).await?;
    }
    // Its desk is gone or detached by now (it owned none); so goes the record of it.
    sqlx::query(
        "DELETE FROM workflow_provisioning_commands WHERE company_id = $1 AND command_key = $2",
    )
    .bind(company.as_uuid())
    .bind(department_desk_key(department))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Plan 11 02A.1 (gate D1.4): an agent always has one home, so the agents homed in a unit being
/// deleted move to its parent, whose manager is the one deleting. The parent's grants are synced
/// after the delete. An archived parent takes no members: the deletion is refused until they move.
async fn rehome_agents_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    current: &Department,
) -> AppResult<()> {
    let agents: Vec<Uuid> = sqlx::query_scalar(
        "DELETE FROM department_members \
          WHERE company_id = $1 AND department_id = $2 AND agent_id IS NOT NULL \
         RETURNING principal_id",
    )
    .bind(company.as_uuid())
    .bind(current.id.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    let Some(parent) = current.parent_id.filter(|_| !agents.is_empty()) else {
        return Ok(());
    };
    if lock_department_on(tx, company, parent).await?.is_archived() {
        return Err(AppError::Conflict(format!(
            "Department '{}' is home to agents and its parent is archived. Move the agents first.",
            current.name
        )));
    }
    for agent in agents {
        department_member_insert(company, parent, PrincipalId::new(agent))
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

pub(super) fn delete_error(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .is_some_and(|database| database.is_foreign_key_violation())
    {
        AppError::Conflict("The department is still referenced and cannot be deleted.".into())
    } else {
        AppError::from(error)
    }
}

/// A unit's kind and target date (Plan08 03A.1, 03A.3): the root is standing, and only a goal
/// carries a target date. The schema checks the same; this gives the refusal a name.
pub(crate) fn unit_kind_shape(
    is_root: bool,
    kind: DepartmentKind,
    target_date: Option<chrono::NaiveDate>,
) -> AppResult<()> {
    if is_root && kind == DepartmentKind::Goal {
        return Err(AppError::BadRequest(
            "department.root_is_standing: the company root cannot be a goal.".into(),
        ));
    }
    if kind == DepartmentKind::Standing && target_date.is_some() {
        return Err(AppError::BadRequest(
            "department.target_date_goal_only: only a goal has a target date.".into(),
        ));
    }
    Ok(())
}
