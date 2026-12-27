//! Shared transaction boundary for bounded, sandbox-owned effect records.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::app_error::{AppError, AppResult, SandboxFailure};

pub(super) async fn lock_owner_on(db: &mut PgConnection, company: Uuid) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO sandbox_effect_owners (company_id, company_kind)
         SELECT id, kind FROM companies WHERE id=$1 AND kind IN ('eval_sandbox','eval_attempt')
         ON CONFLICT DO NOTHING",
    )
    .bind(company)
    .execute(&mut *db)
    .await?;
    let owner = sqlx::query_scalar::<_, Uuid>(
        "SELECT company_id FROM sandbox_effect_owners WHERE company_id=$1 FOR UPDATE",
    )
    .bind(company)
    .fetch_optional(&mut *db)
    .await?;
    owner
        .map(|_| ())
        .ok_or_else(|| SandboxFailure::UnsupportedEffect.into())
}

pub(super) async fn at_capacity_on(db: &mut PgConnection, company: Uuid) -> AppResult<bool> {
    sqlx::query_scalar(
        "SELECT count(*) >= 10000 FROM sandbox_intercepted_effects WHERE company_id=$1",
    )
    .bind(company)
    .fetch_one(&mut *db)
    .await
    .map_err(AppError::from)
}
