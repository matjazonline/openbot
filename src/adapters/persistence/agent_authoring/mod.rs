//! Company-authorized draft changes and scoped capability authoring projections.
use super::PostgresPersistence;
use crate::app_error::{AppError, AppResult};
use crate::application::agent::*;
use crate::entities::agent_capability::*;
use sqlx::PgConnection;
use uuid::Uuid;

mod catalog;
mod choices;
mod directory;
mod history;
mod reads;
mod state;
mod status;

fn invalid() -> AppError {
    AppError::Internal("Invalid stored agent authoring metadata".into())
}

async fn bounded<T>(operation: impl std::future::Future<Output = AppResult<T>>) -> AppResult<T> {
    tokio::time::timeout(std::time::Duration::from_secs(5),operation).await.map_err(|_|AppError::ServiceUnavailable(
        "Agent authoring timed out. Reload the draft to confirm its current state before retrying.".into()))?
}

#[async_trait::async_trait]
impl AgentDraftPersistence for PostgresPersistence {
    async fn delete_company_agent(&self, scope: AgentPublicationScope) -> AppResult<()> {
        bounded(async {
            let mut tx = super::agent_publication::begin_authorized(self, scope).await?;
            use super::agent_publication::{SetupToolProjection, check_setup_tool_projection};
            check_setup_tool_projection(&mut tx, scope, SetupToolProjection::Draft(&[])).await?;
            check_setup_tool_projection(&mut tx, scope, SetupToolProjection::ClearActive).await?;
            let locks = super::agent::lock_agent_delete_on(&mut tx, scope.agent.as_uuid())
                .await?
                .ok_or_else(crate::use_cases::agent::agent_not_found)?;
            super::agent::finish_agent_delete_on(&mut tx, locks).await?;
            tx.commit().await.map_err(super::agent::agent_delete_error)
        })
        .await
    }

    async fn save_company_agent(
        &self,
        mut request: SaveCompanyAgent,
    ) -> AppResult<crate::entities::agent::Agent> {
        bounded(async {
            let mut tx = super::agent_publication::begin_bounded(self).await?;
            let db = save_company_agent_on(&mut tx, &mut request).await?;
            tx.commit()
                .await
                .map_err(super::agent_capability::relationship_error)?;
            db.try_into()
        })
        .await
    }
}

/// Save a company agent's draft on the caller's transaction, for an actor who manages it: the
/// draft command and a blueprint apply (plan 10 03C.5) call this. Tool choices resolve against the
/// live bindings, so an unchanged choice keeps its binding row.
pub(in crate::adapters::persistence) async fn save_company_agent_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    request: &mut SaveCompanyAgent,
) -> AppResult<super::agent::AgentDb> {
    super::agent_publication::LockedAgentPublication::lock(tx, request.scope).await?;
    save_locked_draft_on(tx, request, false).await
}

pub(in crate::adapters::persistence) async fn save_setup_agent_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    setup: &super::company_agent::SetupAgent<'_>,
    request: &mut SaveCompanyAgent,
) -> AppResult<super::agent::AgentDb> {
    setup.lock_on(tx, request.scope).await?;
    save_locked_draft_on(tx, request, true).await
}

async fn save_locked_draft_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    request: &mut SaveCompanyAgent,
    creating: bool,
) -> AppResult<super::agent::AgentDb> {
    let revision: i64 =
        sqlx::query_scalar("SELECT draft_revision FROM agents WHERE company_id=$1 AND id=$2")
            .bind(request.scope.company.as_uuid())
            .bind(request.scope.agent.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
    if u64::try_from(revision).ok() != Some(request.expected_revision.get()) {
        return Err(AppError::Conflict(
            "This agent draft changed. Reload it before saving your changes.".into(),
        ));
    }
    if request.write.tool_bindings.is_some() {
        return Err(AppError::BadRequest(
            "Company draft commands require explicit tool choices".into(),
        ));
    }
    if let Some(assignments) = &request.tools {
        let previous = super::agent_capability::bindings_on(
            tx,
            Some(request.scope.company.as_uuid()),
            request.scope.agent.as_uuid(),
        )
        .await?;
        let bindings = choices::resolve(
            tx,
            request.scope.company.as_uuid(),
            request.scope.agent.as_uuid(),
            &previous,
            assignments,
        )
        .await?;
        if !creating {
            use super::agent_publication::{SetupToolProjection, check_setup_tool_projection};
            let workflows: Vec<_> = bindings
                .iter()
                .filter(|binding| matches!(binding.source, AgentBindingSource::Workflow { .. }))
                .map(|binding| binding.id.as_uuid())
                .collect();
            check_setup_tool_projection(tx, request.scope, SetupToolProjection::Draft(&workflows))
                .await?;
        }
        request.write.tool_bindings = Some(bindings);
    }
    super::agent::update_agent_on(
        tx,
        Some(request.scope.company.as_uuid()),
        request.scope.agent.as_uuid(),
        &request.write,
    )
    .await
}
