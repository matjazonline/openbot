use super::*;

impl Closure {
    pub(super) async fn workflow_edges(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        workflow: WorkflowId,
        version: VersionId,
    ) -> AppResult<Vec<Node>> {
        if let Some(prior) = self.workflows.insert(version, workflow)
            && prior != workflow
        {
            return Err(refused());
        }
        self.within_bound()?;
        // Exact immutable pins remain usable after archive or same-workflow registration repin.
        let bytes: Vec<u8> = sqlx::query_scalar(
            "SELECT bundle FROM workflow_versions WHERE company_id=$1 AND workflow_id=$2 AND id=$3 AND octet_length(bundle)<=$4 FOR SHARE"
        ).bind(self.company.as_uuid()).bind(workflow.as_uuid()).bind(version.as_uuid())
            .bind(MAX_BUNDLE_BYTES as i32).fetch_optional(&mut **tx).await?.ok_or_else(refused)?;
        let bundle = restore_bundle(
            &bytes,
            &crate::adapters::workflow_source::WorkflowSourceDecoder,
        )?;
        let definition = bundle.compiled().graph().definition();
        if bundle.company_id() != self.company
            || definition.workflow_id != workflow
            || definition.version_id != version
        {
            return Err(invalid());
        }
        // A local agent reserves no model tokens, so no room discussion can bound it (D1.6).
        if self.room.is_some()
            && definition.steps.values().any(|step| {
                step.step_type.as_str() == crate::application::local_agents::workflow::KIND
            })
        {
            return Err(AppError::RoomStepUnsupported);
        }
        // Agent workflow tools add workflows beyond PublishedBundle.children.
        // Check every selected workflow against the same admitted base context.
        if self.context_department_id.is_none()
            && crate::application::workflow::memory::needs_local_unit(&bundle)
        {
            return Err(super::super::role_binding::memory_needs_department());
        }
        if crate::application::workflow::meta_review::applies(&bundle)
            && version != self.root_version
        {
            return Err(refused());
        }
        // Every reachable workflow uses the root's explicitly bound STEP resources.
        // Validate its current contracts before any root/run/provider can exist.
        super::super::resources::check_readiness(
            tx,
            super::super::resources::ReadinessSelection {
                company: self.company,
                bundle: &bundle,
                resources: &self.resources,
                params: &self.params,
                // The same admitted base context as the root (learning 2026-11-17).
                reach: self.context_department_id,
                stage: crate::app_error::UnitCheckStage::Admission,
            },
        )
        .await?;
        let mut edges = crate::application::agent::dependency::workflow_edges(&bundle);
        edges.extend(self.role_edges_on(tx, &bundle).await?);
        Ok(edges)
    }

    pub(super) async fn agent_edges(
        &mut self,
        tx: &mut Transaction<'_, Postgres>,
        agent: AgentId,
        mode: AgentUseMode,
    ) -> AppResult<Vec<Node>> {
        let revision = match self.agents.get(&agent) {
            Some(revision) => *revision,
            None => {
                let revision: Uuid = sqlx::query_scalar(
                    "SELECT revision_id FROM agent_active_revisions WHERE company_id=$1 AND agent_id=$2
                     AND NOT EXISTS (SELECT 1 FROM principals AS target
                       WHERE target.company_id=$1 AND target.agent_id=$2 AND target.selected_users_only
                         AND target.id IS DISTINCT FROM $3) FOR SHARE"
                ).bind(self.company.as_uuid()).bind(agent.as_uuid()).bind(self.direct_message_target)
                    .fetch_optional(&mut **tx).await?.ok_or_else(refused)?;
                let revision = AgentRevisionId::new(revision);
                self.agents.insert(agent, revision);
                self.within_bound()?;
                revision
            }
        };
        let scope = AgentPublicationScope {
            company: self.company,
            actor: self.actor,
            agent,
        };
        let revision = crate::adapters::persistence::agent_publication::storage::revision_on(
            tx, scope, revision,
        )
        .await?
        .ok_or_else(refused)?;
        super::super::agent_authority::check_definition_on(tx, &revision.definition, mode).await?;
        use crate::adapters::persistence::unit_resources::ReachFrom;
        // Plan07 decision d judges from the agent's placements; a room turn's agent must also be
        // reachable from the room's unit, so joining a room lends it nothing (09R-P04-D1 D1.2).
        let mut starts = vec![ReachFrom::Agent(agent.as_uuid())];
        if self.room == Some(super::RoomCapture::Turn) {
            let room = self.context_department_id.ok_or_else(invalid)?;
            starts.push(ReachFrom::Unit(room.as_uuid()));
        }
        for from in starts.iter().copied() {
            crate::adapters::persistence::unit_resources::check_agent_model_reach_on(
                tx,
                self.company,
                from,
                revision.definition.model.as_ref(),
                crate::app_error::UnitCheckStage::Admission,
            )
            .await?;
        }
        // An agent's own tools and skills must be in its own reach now (Plan07 decision d), for
        // the use mode that runs them: model-only uses expose neither.
        if mode == AgentUseMode::Tools {
            for from in starts {
                crate::adapters::persistence::unit_resources::check_agent_reach_on(
                    tx,
                    self.company,
                    from,
                    &revision.definition.tools,
                    &revision.definition.skills,
                    crate::app_error::UnitCheckStage::Admission,
                )
                .await?;
            }
        }
        Ok(crate::application::agent::dependency::agent_edges(
            &revision.definition,
            mode,
        ))
    }
}
