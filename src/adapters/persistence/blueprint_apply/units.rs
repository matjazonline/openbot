//! Unit, membership, role and budget steps, each through the department owner.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context};
use crate::adapters::persistence::department::{
    add_member_on, archive_unit_on, assign_department_role_on, clear_department_role_on,
    create_unit_on, remove_member_on, restore_unit_on, update_unit_on,
};
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::document::BudgetPeriod;
use crate::application::blueprint::operation::{NewUnit, PrincipalRef, UnitChanges, UnitRef};
use crate::application::ports::department::{
    DepartmentEdit, DepartmentRoleAssignment, DepartmentRoleRemoval, DepartmentWrite, GoalWrite,
    OpenWork,
};
use crate::application::workflow::WorkflowActor;
use crate::entities::creation::CreationProvenance;
use crate::entities::department::{DepartmentId, DepartmentKind, DepartmentRole};
use crate::entities::transport::PrincipalId;

pub(super) async fn restore(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    unit: Uuid,
) -> AppResult<()> {
    restore_unit_on(tx, context.scope(), DepartmentId::new(unit)).await?;
    Ok(())
}

pub(super) async fn create(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    unit: &NewUnit,
) -> AppResult<()> {
    let write = unit_write(unit, bound, context.actor())?;
    // Boxed: creation provisions the unit's desk and follows its lead.
    let created = if let Some(setup) = context.setup {
        let created = Box::pin(
            crate::adapters::persistence::department::create_setup_unit_on(
                tx,
                setup.authority,
                context.templates,
                context.scope(),
                &write,
            ),
        )
        .await?;
        if let Some(principal) = unit.lead {
            crate::adapters::persistence::department::setup_placement_on(
                tx,
                setup.authority,
                context.scope(),
                created.id,
                principal,
                Some(DepartmentRoleAssignment {
                    role: DepartmentRole::Lead,
                    principal,
                    decider: false,
                }),
            )
            .await?;
        }
        created
    } else {
        Box::pin(create_unit_on(
            tx,
            context.templates,
            context.scope(),
            &write,
            unit.lead,
        ))
        .await?
    };
    bound.units.insert(unit.slug.to_string(), created.id);
    Ok(())
}

pub(super) async fn update(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    unit: Uuid,
    changes: &UnitChanges,
) -> AppResult<()> {
    if let Some(setup) = context.setup {
        return crate::adapters::persistence::department::update_setup_unit_on(
            tx,
            setup.authority,
            context.scope(),
            DepartmentId::new(unit),
            &unit_edit(changes),
        )
        .await;
    }
    update_unit_on(
        tx,
        context.scope(),
        DepartmentId::new(unit),
        &unit_edit(changes),
    )
    .await?;
    Ok(())
}

pub(super) async fn archive(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    unit: Uuid,
) -> AppResult<()> {
    archive_unit_on(
        tx,
        context.scope(),
        DepartmentId::new(unit),
        OpenWork::Refuse,
    )
    .await?;
    Ok(())
}

pub(super) async fn add_member(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    unit: &UnitRef,
    principal: &PrincipalRef,
) -> AppResult<()> {
    let (unit, principal) = (bound.unit(unit)?, bound.principal(principal)?);
    if let Some(setup) = context.setup {
        return crate::adapters::persistence::department::setup_placement_on(
            tx,
            setup.authority,
            context.scope(),
            unit,
            principal,
            None,
        )
        .await;
    }
    add_member_on(tx, context.scope(), unit, principal).await?;
    Ok(())
}

pub(super) async fn remove_member(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    unit: &UnitRef,
    principal: PrincipalId,
) -> AppResult<()> {
    remove_member_on(tx, context.scope(), bound.unit(unit)?, principal).await?;
    Ok(())
}

/// Who an assignment gives which role, in which unit.
pub(super) struct Holder<'a> {
    pub(super) unit: &'a UnitRef,
    pub(super) role: DepartmentRole,
    pub(super) principal: &'a PrincipalRef,
}

pub(super) async fn assign_role(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    holder: Holder<'_>,
    decider: bool,
) -> AppResult<()> {
    let assignment = DepartmentRoleAssignment {
        role: holder.role,
        principal: bound.principal(holder.principal)?,
        decider,
    };
    if let Some(setup) = context.setup {
        return crate::adapters::persistence::department::setup_placement_on(
            tx,
            setup.authority,
            context.scope(),
            bound.unit(holder.unit)?,
            assignment.principal,
            Some(assignment),
        )
        .await;
    }
    // Boxed: an assignment follows the lead and refreshes reviewer routing.
    Box::pin(assign_department_role_on(
        tx,
        context.templates,
        context.company(),
        context.actor(),
        bound.unit(holder.unit)?,
        assignment,
    ))
    .await?;
    Ok(())
}

pub(super) async fn clear_role(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    unit: &UnitRef,
    role: DepartmentRole,
    principal: PrincipalId,
) -> AppResult<()> {
    // The plan's order never removes a decider who still has sponsors to decide for.
    let removal = DepartmentRoleRemoval {
        role,
        principal,
        successor: None,
    };
    Box::pin(clear_department_role_on(
        tx,
        context.templates,
        context.company(),
        context.actor(),
        bound.unit(unit)?,
        removal,
    ))
    .await?;
    Ok(())
}

pub(super) async fn set_budget(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    unit: &UnitRef,
    period: &BudgetPeriod,
    to: Option<u64>,
) -> AppResult<()> {
    let (actor, company, unit) = (context.actor(), context.company(), bound.unit(unit)?);
    match to {
        Some(cap) => {
            let cap = i64::try_from(cap)
                .map_err(|_| AppError::BadRequest("budget.out_of_range".into()))?;
            crate::adapters::persistence::unit_budgets::set_on(
                tx,
                actor,
                company,
                unit,
                period.as_str(),
                cap,
            )
            .await
        }
        None => {
            crate::adapters::persistence::unit_budgets::clear_on(
                tx,
                actor,
                company,
                unit,
                period.as_str(),
            )
            .await
        }
    }
}

/// Set or remove a request rule through the unit page's writer (plan 11 D1.2, D1.8), which
/// checks the asked unit's management, both units active and the actor's level.
pub(super) async fn set_request_rule(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    unit: &UnitRef,
    asking: &UnitRef,
    to: Option<crate::entities::access_level::AccessLevel>,
) -> AppResult<()> {
    use crate::adapters::persistence::department::request_rules;
    let (asked, asking) = (bound.unit(unit)?, bound.unit(asking)?);
    match to {
        Some(level) => {
            request_rules::set_request_rule_on(tx, context.scope(), asked, asking, level).await
        }
        None => request_rules::remove_request_rule_on(tx, context.scope(), asked, asking).await,
    }
}

fn unit_write(unit: &NewUnit, bound: &Bound, actor: WorkflowActor) -> AppResult<DepartmentWrite> {
    Ok(DepartmentWrite {
        name: unit.name.clone(),
        slug: unit.slug.to_string(),
        description: unit.description.clone(),
        charter: unit.charter.clone(),
        parent_id: Some(bound.unit(&unit.parent)?),
        escalation: unit.escalation,
        // The blueprint document carries no icon: a new unit takes the default one.
        icon: None,
        created_by: Some(CreationProvenance::user(actor.user_id())),
        goal: (unit.kind == DepartmentKind::Goal).then(|| GoalWrite {
            target_date: unit.target_date,
            sponsors: Vec::new(),
        }),
    })
}

fn unit_edit(changes: &UnitChanges) -> DepartmentEdit {
    DepartmentEdit {
        name: changes.name.as_ref().map(|change| change.to.clone()),
        slug: None,
        description: changes.description.as_ref().map(|change| change.to.clone()),
        charter: changes.charter.as_ref().map(|change| change.to.clone()),
        parent_id: None,
        // Not in the blueprint document: an applied edit leaves the icon as it is.
        icon: None,
        escalation: changes.escalation.as_ref().map(|change| change.to),
        kind: changes.kind.as_ref().map(|change| change.to),
        target_date: changes.target_date.as_ref().map(|change| change.to),
    }
}
