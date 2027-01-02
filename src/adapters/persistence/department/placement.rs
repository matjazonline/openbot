//! Agent placement construction and final grant/role synchronization.
use super::*;

/// Make `principal` a member of the department and, with `role`, its holder of that role, as
/// company-agent creation places a new agent (plan 01-departments 03C item 0). One write: the
/// rows, then a single grant sync over everything they reach, so the department's desk gates
/// are taken once, in order, with its neighbours' (01DEP-P03-B1-F1). The caller holds the company
/// write lock.
pub(crate) async fn place_in_department_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    company: CompanyId,
    actor: WorkflowActor,
    department: DepartmentId,
    principal: PrincipalId,
    role: Option<DepartmentRole>,
) -> AppResult<()> {
    let role_authority = match role {
        Some(role) => Some(root_role_authority_on(tx, company, actor, department, role).await?),
        None => None,
    };
    let assignment = role.map(|role| DepartmentRoleAssignment {
        role,
        principal,
        decider: false,
    });
    let placed = write_placement_on(
        tx,
        DepartmentScope { company, actor },
        department,
        principal,
        true,
        assignment,
        None,
    )
    .await?;
    if placed.member_added {
        // The caller authorized this placement; the history names the role the actor manages
        // the department with, read under the same company lock.
        let acting = super::super::administration::management_role_on(
            tx,
            actor.user_id(),
            company,
            crate::application::ports::administration::ManagementTarget::Unit(department),
        )
        .await?
        .ok_or_else(department_not_found)?;
        record_member_added_on(tx, company, actor, acting, department, principal, &placed).await?;
    }
    if let (Some(role), Some(acting)) = (role, role_authority) {
        audit::record_role_placement_on(
            tx, company, actor, acting, department, role, principal, &placed,
        )
        .await?;
    }
    if let Some(role) = role {
        follow_lead_on(
            tx,
            templates,
            company,
            actor,
            department,
            role,
            Some(principal),
        )
        .await?;
    }
    Box::pin(crate::adapters::persistence::workflow::follow_reviewers::refresh_on(tx, company))
        .await
}

/// A new agent's actual owning membership must precede its first publication: its home (plan 11
/// 02A.1), the chosen unit, or the root when none was chosen. Grant gates
/// and role/reviewer effects are finalized once construction is complete, in this transaction.
pub(crate) async fn prepare_new_agent_placement_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: DepartmentScope,
    principal: PrincipalId,
    placement: Option<crate::use_cases::agent::AgentPlacement>,
) -> AppResult<()> {
    let Some(placement) = placement else {
        let root = super::super::company::root_on(tx, scope.company).await?;
        let acting = require_department_management_on(tx, scope, Some(root)).await?;
        return home_new_agent_on(tx, scope, acting, root, principal).await;
    };
    let acting = require_department_management_on(tx, scope, Some(placement.department)).await?;
    if let Some(role) = placement.role {
        root_role_authority_on(tx, scope.company, scope.actor, placement.department, role).await?;
    }
    active(lock_department_on(tx, scope.company, placement.department).await?)?;
    check_principal_on(tx, scope.company, principal).await?;
    let added = department_member_insert(scope.company, placement.department, principal)
        .execute(&mut **tx)
        .await?
        .rows_affected()
        == 1;
    if added {
        audit::record_on(
            tx,
            scope.company,
            scope.actor,
            acting,
            placement.department,
            AdministrationEvent::MemberAdded(principal),
        )
        .await?;
    }
    Ok(())
}

/// An agent created with no unit chosen lives at the root (plan 11 02A.1, gate D1.2): a root
/// member, whose desk grants creation syncs last, as for a chosen unit. Only a root manager
/// creates one.
async fn home_new_agent_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: DepartmentScope,
    acting: crate::application::ports::administration::ManagementRole,
    root: DepartmentId,
    principal: PrincipalId,
) -> AppResult<()> {
    lock_department_on(tx, scope.company, root).await?;
    check_principal_on(tx, scope.company, principal).await?;
    let added = department_member_insert(scope.company, root, principal)
        .execute(&mut **tx)
        .await?
        .rows_affected()
        == 1;
    if added {
        audit::record_on(
            tx,
            scope.company,
            scope.actor,
            acting,
            root,
            AdministrationEvent::MemberAdded(principal),
        )
        .await?;
    }
    Ok(())
}
