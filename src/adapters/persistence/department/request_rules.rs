//! Plan 11 03A: a unit's request rules, written by its own manager under the department write
//! locks (gate 11A-P03-D1 D1.2) and recorded in the administration history.
use super::*;
use crate::application::ports::department::{MAX_REQUEST_RULES, UnitRequestRule};
use crate::entities::access_level::AccessLevel;

/// Both units live, active and the company's; an archived one refuses, a missing or foreign one
/// is not found. Read after the company write lock, so neither changes under the write.
async fn require_active_pair_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    asked: DepartmentId,
    asking: DepartmentId,
) -> AppResult<()> {
    if asked == asking {
        return Err(AppError::BadRequest(
            "A unit's request rules name other units".into(),
        ));
    }
    let archived: Vec<bool> = sqlx::query_scalar(
        "SELECT archived_at IS NOT NULL FROM departments WHERE company_id = $1 AND id = ANY($2) \
         FOR KEY SHARE",
    )
    .bind(company.as_uuid())
    .bind([asked.as_uuid(), asking.as_uuid()])
    .fetch_all(&mut **tx)
    .await?;
    if archived.len() != 2 {
        return Err(department_not_found());
    }
    if archived.iter().any(|archived| *archived) {
        return Err(AppError::BadRequest("unit.archived".into()));
    }
    Ok(())
}

/// Set (add or change) the rule letting `asking` ask `asked` up to `level`. The requested level
/// is at most the actor's own, the owner excepted, whatever the rule's current level (r3).
pub(crate) async fn set_request_rule_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: DepartmentScope,
    asked: DepartmentId,
    asking: DepartmentId,
    level: AccessLevel,
) -> AppResult<()> {
    let acting = require_department_management_on(tx, scope, Some(asked)).await?;
    require_active_pair_on(tx, scope.company, asked, asking).await?;
    let actor = crate::adapters::persistence::workflow::authority::authorize_person_with_locks(
        tx,
        scope.company,
        scope.actor,
        crate::adapters::persistence::workflow::row_locks::RowLocks::Wait,
    )
    .await?;
    if !actor.membership.is_owner() && level > actor.access_level {
        return Err(AppError::BadRequest(format!(
            "A request rule's level cannot be above your own ({}).",
            actor.access_level.as_i16()
        )));
    }
    let existing: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM unit_request_rules WHERE company_id = $1 AND asked_unit_id = $2 \
           AND asking_unit_id <> $3",
    )
    .bind(scope.company.as_uuid())
    .bind(asked.as_uuid())
    .bind(asking.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    if existing >= MAX_REQUEST_RULES as i64 {
        return Err(AppError::BadRequest(format!(
            "request_rule.limit: a unit has at most {MAX_REQUEST_RULES} request rules"
        )));
    }
    sqlx::query(
        "INSERT INTO unit_request_rules (company_id, asked_unit_id, asking_unit_id, max_level, \
           changed_by) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (company_id, asked_unit_id, asking_unit_id) DO UPDATE \
           SET max_level = EXCLUDED.max_level, changed_by = EXCLUDED.changed_by, \
               changed_at = clock_timestamp()",
    )
    .bind(scope.company.as_uuid())
    .bind(asked.as_uuid())
    .bind(asking.as_uuid())
    .bind(level.as_i16())
    .bind(scope.actor.user_id())
    .execute(&mut **tx)
    .await?;
    audit::record_on(
        tx,
        scope.company,
        scope.actor,
        acting,
        asked,
        AdministrationEvent::RequestRuleSet(asking, level),
    )
    .await
}

/// Remove the rule; management of the asked unit is all it needs. A missing rule is not found.
pub(crate) async fn remove_request_rule_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: DepartmentScope,
    asked: DepartmentId,
    asking: DepartmentId,
) -> AppResult<()> {
    let acting = require_department_management_on(tx, scope, Some(asked)).await?;
    let removed = sqlx::query(
        "DELETE FROM unit_request_rules WHERE company_id = $1 AND asked_unit_id = $2 \
           AND asking_unit_id = $3",
    )
    .bind(scope.company.as_uuid())
    .bind(asked.as_uuid())
    .bind(asking.as_uuid())
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if removed != 1 {
        return Err(department_not_found());
    }
    audit::record_on(
        tx,
        scope.company,
        scope.actor,
        acting,
        asked,
        AdministrationEvent::RequestRuleRemoved(asking),
    )
    .await
}

#[derive(sqlx::FromRow)]
struct RuleRow {
    asking_unit_id: Uuid,
    name: String,
    slug: String,
    archived: bool,
    max_level: i16,
}

/// The asked unit's rules, by the asking unit's name.
pub(crate) async fn request_rules_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    asked: DepartmentId,
) -> AppResult<Vec<UnitRequestRule>> {
    let rows: Vec<RuleRow> = sqlx::query_as(
        "SELECT rule.asking_unit_id, unit.name, unit.slug::text AS slug, \
           unit.archived_at IS NOT NULL AS archived, rule.max_level::smallint AS max_level \
         FROM unit_request_rules AS rule \
         JOIN departments AS unit ON unit.company_id = rule.company_id AND unit.id = rule.asking_unit_id \
         WHERE rule.company_id = $1 AND rule.asked_unit_id = $2 ORDER BY unit.name, unit.id",
    )
    .bind(company.as_uuid())
    .bind(asked.as_uuid())
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(UnitRequestRule {
                asking: DepartmentId::new(row.asking_unit_id),
                asking_name: row.name,
                asking_slug: row.slug,
                asking_archived: row.archived,
                max_level: AccessLevel::try_from(row.max_level)
                    .map_err(|_| AppError::Internal("request rule level out of range".into()))?,
            })
        })
        .collect()
}
