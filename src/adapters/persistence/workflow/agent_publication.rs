//! Workflow publication captures only durable agent identities and their source uses.
use super::*;
use crate::application::agent::AgentKey;
use crate::application::workflow::lifecycle::{PublicationDependencies, PublicationDirectory};
use crate::application::workflow::publication::{
    AgentReference, AgentReferenceUse, agent_reference_uses,
};
use crate::application::workflow::templates::CompanyWorkflowDraft;
use crate::entities::agent_capability::AgentId;
use std::collections::{BTreeMap, BTreeSet};

pub struct AgentPublicationDirectory<D> {
    pub persistence: PostgresPersistence,
    pub inner: D,
}

#[async_trait]
impl<D: PublicationDirectory> PublicationDirectory for AgentPublicationDirectory<D> {
    async fn capture(
        &self,
        actor: WorkflowActor,
        draft: &CompanyWorkflowDraft,
    ) -> AppResult<PublicationDependencies> {
        let mut captured = self.inner.capture(actor, draft).await?;
        let Some(selection) = agent_selection(draft)? else {
            return Ok(captured);
        };
        let mut tx = management::begin(&self.persistence, draft.company(), actor).await?;
        management::authorize_publication_on(&mut tx, draft.company(), actor, draft.workflow())
            .await?;
        capture_agents_on(
            &mut tx,
            draft.company(),
            &selection,
            &BTreeSet::new(),
            &mut captured,
        )
        .await?;
        if captured
            .selections
            .mcp
            .iter()
            .any(|entry| entry.google_evidence.is_some())
        {
            require_google_agent_on(&mut tx, draft.company(), actor, &captured.snapshots.agents)
                .await?;
        }
        tx.commit().await?;
        Ok(captured)
    }
}

pub(super) async fn require_google_agent_on(
    db: &mut PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    agents: &[AgentReference],
) -> AppResult<()> {
    use crate::adapters::persistence::agent_publication::storage;
    for reference in agents {
        let scope = crate::application::agent::AgentPublicationScope {
            company,
            actor,
            agent: reference.agent_id,
        };
        let active = storage::active_on(db, scope).await?.ok_or_else(missing)?;
        let revision = storage::revision_on(db, scope, active)
            .await?
            .ok_or_else(missing)?;
        if !revision.definition.tools.is_empty() || !revision.definition.skills.is_empty() {
            return Err(AppError::BadRequest(
                "Google MCP workflows require a tool-free agent without skills".into(),
            ));
        }
    }
    Ok(())
}

pub(super) struct AgentSelection {
    references: BTreeMap<AgentKey, Vec<AgentReferenceUse>>,
}

pub(super) fn agent_selection(draft: &CompanyWorkflowDraft) -> AppResult<Option<AgentSelection>> {
    let decoded = crate::adapters::workflow_source::decode(draft.source())
        .map_err(|diagnostic| AppError::BadRequest(diagnostic.message.into()))?;
    let references = agent_reference_uses(&decoded).map_err(AppError::BadRequest)?;
    Ok((!references.is_empty()).then_some(AgentSelection { references }))
}

impl AgentSelection {
    /// The agents the source names.
    pub(super) fn keys(&self) -> impl Iterator<Item = &AgentKey> {
        self.references.keys()
    }
}

/// The identity a preview captures for an agent it assumes: preflight refuses a nil one, and
/// no publication stores it.
const ASSUMED_AGENT: Uuid = Uuid::from_u128(u128::MAX);

pub(super) async fn capture_agents_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    selection: &AgentSelection,
    assumed: &BTreeSet<AgentKey>,
    captured: &mut PublicationDependencies,
) -> AppResult<()> {
    for (key, uses) in &selection.references {
        let found: Option<(Uuid, bool)> = sqlx::query_as(
            "SELECT agent.id, EXISTS(SELECT 1 FROM agent_revisions AS revision \
                        WHERE revision.company_id=agent.company_id AND revision.agent_id=agent.id) \
             FROM agents AS agent WHERE agent.company_id=$1 AND agent.slug=$2",
        )
        .bind(company.as_uuid())
        .bind(key.as_str())
        .fetch_optional(&mut *db)
        .await?;
        // A blueprint preview assumes an agent its document creates (plan 10 p04 B2-F2); apply
        // creates and publishes it before it compiles.
        let id = match found {
            Some((id, true)) => id,
            None if assumed.contains(key) => ASSUMED_AGENT,
            _ => {
                return Err(AppError::BadRequest(format!(
                    "Agent {} must be published in this company before a workflow can reference it",
                    key.as_str()
                )));
            }
        };
        captured.snapshots.agents.push(AgentReference {
            company_id: company,
            agent_id: AgentId::new(id),
            key: key.clone(),
            uses: uses.clone(),
        });
    }
    Ok(())
}

pub(super) async fn verify_on(
    tx: &mut Transaction<'_, Postgres>,
    bundle: &PublishedBundle,
    actor: WorkflowActor,
) -> AppResult<()> {
    for reference in &bundle.snapshots().agents {
        let current: Option<Uuid> = sqlx::query_scalar(
            "SELECT agent.id FROM agents AS agent WHERE agent.company_id=$1 AND agent.id=$2 AND agent.slug=$3 \
             AND EXISTS(SELECT 1 FROM agent_revisions AS revision \
                        WHERE revision.company_id=agent.company_id AND revision.agent_id=agent.id) FOR SHARE OF agent"
        ).bind(bundle.company_id().as_uuid()).bind(reference.agent_id.as_uuid()).bind(reference.key.as_str())
            .fetch_optional(&mut **tx).await?;
        if reference.company_id != bundle.company_id()
            || current != Some(reference.agent_id.as_uuid())
        {
            return Err(AppError::Conflict(format!(
                "Agent reference {} changed during publication",
                reference.key.as_str()
            )));
        }
    }
    if !bundle.snapshots().google_tools.is_empty() {
        require_google_agent_on(tx, bundle.company_id(), actor, &bundle.snapshots().agents).await?;
    }
    Ok(())
}

/// Sample-only references never become a publication eligibility token.
pub(super) async fn capture_sample_agents_on(
    tx: &mut Transaction<'_, Postgres>,
    draft: &CompanyWorkflowDraft,
    captured: &mut PublicationDependencies,
) -> AppResult<()> {
    let Some(selection) = agent_selection(draft)? else {
        return Ok(());
    };
    for (key, uses) in selection.references {
        let id: Uuid =
            sqlx::query_scalar("SELECT id FROM agents WHERE company_id=$1 AND slug=$2 AND NOT agent_is_restricted($1,id) FOR SHARE")
                .bind(draft.company().as_uuid())
                .bind(key.as_str())
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(missing)?;
        captured.snapshots.agents.push(AgentReference {
            company_id: draft.company(),
            agent_id: AgentId::new(id),
            key,
            uses,
        });
    }
    Ok(())
}
