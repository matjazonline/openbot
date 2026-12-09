//! Postgres connect-card sessions (`connect_card_sessions`).
use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    application::ports::connect_card_sessions::{
        CONNECT_CARD_SESSION_MINUTES, ConnectCardSession, ConnectCardSessions,
        MAX_OPEN_CONNECT_CARD_SESSIONS,
    },
};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Identifies a consent context, so reopening it finds the same row.
fn session_key(session: &ConnectCardSession) -> String {
    let context = serde_json::json!([
        session.company_id,
        session.app_id,
        session.destination,
        session.proposal_id,
        session.run_id,
        session.correlation,
    ]);
    format!("{:x}", Sha256::digest(context.to_string().as_bytes()))
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    company_id: Uuid,
    app_id: String,
    destination: String,
    proposal_id: Option<Uuid>,
    run_id: Option<Uuid>,
    correlation: Option<String>,
}

#[async_trait]
impl ConnectCardSessions for PostgresPersistence {
    async fn open(&self, user: Uuid, session: &ConnectCardSession) -> AppResult<Uuid> {
        let key = session_key(session);
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "DELETE FROM connect_card_sessions \
             WHERE user_id = $1 AND expires_at <= clock_timestamp()",
        )
        .bind(user)
        .execute(&mut *tx)
        .await?;
        let (others, reopened): (i64, bool) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE session_key <> $2), \
                    coalesce(bool_or(session_key = $2), false) \
             FROM connect_card_sessions WHERE user_id = $1",
        )
        .bind(user)
        .bind(&key)
        .fetch_one(&mut *tx)
        .await?;
        if !reopened && others >= MAX_OPEN_CONNECT_CARD_SESSIONS {
            return Err(AppError::BadRequest(
                "Too many connect pages are open; finish one or wait for it to expire".into(),
            ));
        }
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO connect_card_sessions \
                (id, user_id, session_key, company_id, app_id, destination, proposal_id, run_id, \
                 correlation, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, \
                     clock_timestamp() + make_interval(mins => $10)) \
             ON CONFLICT (user_id, session_key) \
               DO UPDATE SET expires_at = EXCLUDED.expires_at \
             RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(user)
        .bind(&key)
        .bind(session.company_id)
        .bind(&session.app_id)
        .bind(&session.destination)
        .bind(session.proposal_id)
        .bind(session.run_id)
        .bind(&session.correlation)
        .bind(CONNECT_CARD_SESSION_MINUTES)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    async fn get(&self, user: Uuid, id: Uuid) -> AppResult<Option<ConnectCardSession>> {
        let row = sqlx::query_as::<_, SessionRow>(
            "SELECT company_id, app_id, destination, proposal_id, run_id, correlation \
             FROM connect_card_sessions \
             WHERE id = $1 AND user_id = $2 AND expires_at > clock_timestamp()",
        )
        .bind(id)
        .bind(user)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| ConnectCardSession {
            company_id: row.company_id,
            app_id: row.app_id,
            destination: row.destination,
            proposal_id: row.proposal_id,
            run_id: row.run_id,
            correlation: row.correlation,
        }))
    }
}
