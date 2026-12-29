//! An agent's memory privacy (plan 11 p02 gate D2): an owner or admin keeps the agent's memory
//! outside a desk or room in its own memory, revision-checked, each change recording who, why
//! and when. Lock order (tenants.rs): users → company → membership → agent → `memory_tenants`
//! FOR SHARE → `memory_agent_privacy` FOR UPDATE. Admission reads the row without a lock while it
//! holds the company row, so a change and an admission serialize on the company row.
use super::*;
use crate::application::memory::{
    MemoryAgentCapture, MemoryAgentPrivacy, MemoryCaptureChangeRecord, MemoryPrivacyChange,
};
use crate::application::workflow::{CompanyId, WorkflowActor};
use chrono::{DateTime, Utc};
use sqlx::PgConnection;

#[derive(sqlx::FromRow)]
struct PrivacyRow {
    agent_id: Uuid,
    private: bool,
    revision: i64,
    changed_by: Uuid,
    reason: String,
    changed_at: DateTime<Utc>,
}

/// Fills each listed agent's privacy; an agent with no row stays [`MemoryAgentPrivacy::UNSET`].
pub(super) async fn privacy_view_on(
    db: &mut PgConnection,
    company: Uuid,
    agents: &mut [MemoryAgentCapture],
) -> AppResult<()> {
    let ids: Vec<Uuid> = agents.iter().map(|agent| agent.agent).collect();
    let rows = sqlx::query_as::<_, PrivacyRow>(
        "SELECT privacy.agent_id, privacy.private, privacy.revision, privacy.changed_by, \
           privacy.reason, privacy.changed_at \
         FROM memory_agent_privacy AS privacy \
         WHERE privacy.company_id = $1 AND privacy.agent_id = ANY($2)",
    )
    .bind(company)
    .bind(&ids)
    .fetch_all(&mut *db)
    .await?;
    for row in rows {
        if let Some(agent) = agents.iter_mut().find(|agent| agent.agent == row.agent_id) {
            agent.privacy = MemoryAgentPrivacy {
                private: row.private,
                revision: row.revision,
                changed: Some(MemoryCaptureChangeRecord {
                    by: row.changed_by,
                    reason: row.reason,
                    at: row.changed_at,
                }),
            };
        }
    }
    Ok(())
}

/// One privacy change under the owner/admin authority locks (concealed `NotFound` otherwise).
pub(super) async fn set_privacy_on(
    db: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    change: &MemoryPrivacyChange,
) -> AppResult<()> {
    let id = company.as_uuid();
    super::tenants::lock_authority(db, company, actor).await?;
    sqlx::query("SELECT agent.id FROM agents AS agent WHERE agent.company_id = $1 AND agent.id = $2 AND NOT agent_is_restricted($1,$2) FOR SHARE")
        .bind(id)
        .bind(change.agent)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(|| AppError::NotFound("Agent not found".into()))?;
    sqlx::query("SELECT tenant.company_id FROM memory_tenants AS tenant WHERE tenant.company_id = $1 FOR SHARE")
        .bind(id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(|| AppError::BadRequest("Memory is not enabled".into()))?;
    let current: Option<i64> = sqlx::query_scalar(
        "SELECT privacy.revision FROM memory_agent_privacy AS privacy \
         WHERE privacy.company_id = $1 AND privacy.agent_id = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(change.agent)
    .fetch_optional(&mut *db)
    .await?;
    if current.unwrap_or(0) != change.expected_revision {
        return Err(AppError::Conflict(
            "Memory settings changed; reload and retry".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO memory_agent_privacy AS privacy (company_id, agent_id, private, revision, \
           changed_by, reason, changed_at) \
         VALUES ($1, $2, $3, 1, $4, $5, clock_timestamp()) \
         ON CONFLICT (company_id, agent_id) DO UPDATE SET private = EXCLUDED.private, \
           revision = privacy.revision + 1, changed_by = EXCLUDED.changed_by, \
           reason = EXCLUDED.reason, changed_at = EXCLUDED.changed_at",
    )
    .bind(id)
    .bind(change.agent)
    .bind(change.private)
    .bind(actor.user_id())
    .bind(&change.reason)
    .execute(&mut *db)
    .await?;
    tracing::info!(company_id = %id, agent_id = %change.agent, private = change.private,
        changed_by = %actor.user_id(), "Memory privacy changed");
    Ok(())
}

/// Whether `agent`'s memory outside a desk or room stays in its own memory. The caller holds the
/// company row (admission does), which orders this read against `set_privacy_on`.
pub(crate) async fn agent_memory_private_on(
    db: &mut PgConnection,
    company: CompanyId,
    agent: Uuid,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT agent_is_restricted($1,$2) OR EXISTS(SELECT 1 FROM memory_agent_privacy AS privacy \
         WHERE privacy.company_id = $1 AND privacy.agent_id = $2 AND privacy.private)",
    )
    .bind(company.as_uuid())
    .bind(agent)
    .fetch_one(db)
    .await?)
}
