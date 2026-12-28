use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    application::transport::lease::{ExecutionId, ExecutionLease, WorkerId},
    domain::workflow::CompanyId,
};

#[derive(sqlx::FromRow)]
pub(super) struct LeaseColumns {
    pub id: Uuid,
    pub company_id: Uuid,
    pub lease_owner: Uuid,
    pub lease_execution: Uuid,
    pub lease_expires_at: DateTime<Utc>,
}

impl LeaseColumns {
    pub fn lease<T>(&self, id: impl FnOnce(Uuid) -> T) -> ExecutionLease<T> {
        ExecutionLease {
            row: id(self.id),
            owner: WorkerId::new(self.lease_owner),
            execution: ExecutionId::new(self.lease_execution),
            expires_at: self.lease_expires_at,
        }
    }
}

pub(super) async fn database_now(tx: &mut PgConnection) -> AppResult<DateTime<Utc>> {
    Ok(sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(tx)
        .await?)
}

pub(super) fn retry_delay(attempt: i32, id: Uuid, min_seconds: i64) -> i64 {
    let jitter = i64::from(id.as_bytes()[15] % 7);
    (1i64 << attempt.clamp(1, 7))
        .saturating_add(jitter)
        .max(min_seconds)
        .min(180)
}

// The teardown owner locks companies before settings and child rows. Ingress and
// configuration take the parent key first as well.
pub(super) async fn lock_company_custody(
    tx: &mut PgConnection,
    company: CompanyId,
) -> AppResult<bool> {
    let found: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM companies WHERE id=$1 FOR KEY SHARE")
            .bind(company.as_uuid())
            .fetch_optional(tx)
            .await?;
    Ok(found.is_some())
}
