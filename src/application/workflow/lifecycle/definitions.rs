use super::*;

impl<
    A: WorkflowAuthorization,
    P: WorkflowDefinitions,
    D: compiler::SourceDecoder,
    C: PublicationDirectory,
> DefinitionService<A, P, D, C>
{
    pub async fn save(&self, request: SaveDraft) -> LifecycleResult<CompanyWorkflowDraft> {
        let operation = if request.expected.is_none() {
            WorkflowOperation::CreateDefinition(request.target.workflow)
        } else {
            WorkflowOperation::ManageDefinition(request.target.workflow)
        };
        self.authorize(request.target, operation).await?;
        request.content.check()?;
        let current = self
            .persistence
            .draft(request.target.company, request.target.workflow)
            .await?;
        let origin = match (&current, request.expected) {
            (None, None) => None,
            (Some(state), Some(expected)) => {
                check_draft(state, request.target, expected)?;
                state.draft.origin().cloned()
            }
            _ => return Err(conflict().into()),
        };
        let revision =
            DraftRevision::new(next(request.expected.map_or(0, DraftRevision::get))?).unwrap();
        let draft = CompanyWorkflowDraft::saved(
            request.target.company,
            request.target.workflow,
            revision,
            request.content,
            origin,
        );
        self.persistence
            .save_draft(PreparedDraft {
                actor: request.target.actor,
                expected: request.expected,
                state: DraftState {
                    draft: draft.clone(),
                    archived: false,
                },
            })
            .await?;
        Ok(draft)
    }

    pub async fn validate(
        &self,
        target: DefinitionTarget,
        expected: DraftRevision,
    ) -> LifecycleResult<Arc<PublishedBundle>> {
        self.authorize(target, WorkflowOperation::ManageDefinition(target.workflow))
            .await?;
        let state = self
            .persistence
            .draft(target.company, target.workflow)
            .await?
            .ok_or_else(missing)?;
        check_draft(&state, target, expected)?;
        // This identity is a preview only and is never persisted or selectable.
        let (bundle, _) = self
            .compile(
                &state.draft,
                target.actor,
                VersionId::new(uuid::Uuid::nil()),
            )
            .await?;
        Ok(bundle)
    }

    pub async fn publish(&self, request: PublishDraft) -> LifecycleResult<Arc<PublishedBundle>> {
        self.publish_checked(request, std::future::ready(Ok(())))
            .await
    }

    /// Check dependencies needed for a new publication after resolving exact replays.
    pub(crate) async fn publish_checked(
        &self,
        request: PublishDraft,
        check: impl Future<Output = AppResult<()>>,
    ) -> LifecycleResult<Arc<PublishedBundle>> {
        self.authorize(
            request.target,
            WorkflowOperation::ManageDefinition(request.target.workflow),
        )
        .await?;
        if request.version.as_uuid().is_nil() {
            return Err(
                AppError::BadRequest("A publication version identity is required".into()).into(),
            );
        }
        if let Some(existing) = self
            .persistence
            .publication(request.target.company, &request.key)
            .await?
        {
            if !request.equivalent(&existing.request) {
                return Err(conflict().into());
            }
            check_bundle(
                &existing.bundle,
                request.target.company,
                request.target.workflow,
                request.version,
            )?;
            let result = self
                .persistence
                .publish(PreparedPublication {
                    command: PublishedCommand {
                        request: request.clone(),
                        draft: existing.draft,
                        bundle: existing.bundle,
                        selections: existing.selections,
                    },
                })
                .await?;
            check_bundle(
                &result,
                request.target.company,
                request.target.workflow,
                request.version,
            )?;
            return Ok(result);
        }
        let state = self
            .persistence
            .draft(request.target.company, request.target.workflow)
            .await?
            .ok_or_else(missing)?;
        check_draft(&state, request.target, request.expected)?;
        check.await?;
        let (bundle, selections) = self
            .compile(&state.draft, request.target.actor, request.version)
            .await?;
        let result = self
            .persistence
            .publish(PreparedPublication {
                command: PublishedCommand {
                    request: request.clone(),
                    draft: state.draft,
                    bundle,
                    selections,
                },
            })
            .await?;
        check_bundle(
            &result,
            request.target.company,
            request.target.workflow,
            request.version,
        )?;
        Ok(result)
    }

    pub async fn archive(
        &self,
        target: DefinitionTarget,
        expected: DraftRevision,
    ) -> LifecycleResult<()> {
        self.authorize(target, WorkflowOperation::ManageDefinition(target.workflow))
            .await?;
        let state = self
            .persistence
            .draft(target.company, target.workflow)
            .await?
            .ok_or_else(missing)?;
        check_draft(&state, target, expected)?;
        let draft = &state.draft;
        let archived = CompanyWorkflowDraft::saved(
            target.company,
            target.workflow,
            DraftRevision::new(next(expected.get())?).unwrap(),
            DraftContent {
                title: draft.title().into(),
                description: draft.description().into(),
                source: draft.source().into(),
            },
            draft.origin().cloned(),
        );
        self.persistence
            .save_draft(PreparedDraft {
                actor: target.actor,
                expected: Some(expected),
                state: DraftState {
                    draft: archived,
                    archived: true,
                },
            })
            .await?;
        Ok(())
    }

    async fn authorize(
        &self,
        target: DefinitionTarget,
        operation: WorkflowOperation,
    ) -> AppResult<()> {
        if target.company.as_uuid().is_nil() || target.workflow.as_uuid().is_nil() {
            return Err(AppError::BadRequest(
                "Non-nil company and workflow identities required".into(),
            ));
        }
        self.authorization
            .authorize(
                target.company,
                target.actor,
                RelatedAssociation::Company,
                operation,
            )
            .await
    }

    async fn compile(
        &self,
        draft: &CompanyWorkflowDraft,
        actor: WorkflowActor,
        version: VersionId,
    ) -> LifecycleResult<(Arc<PublishedBundle>, PublicationSelections)> {
        let decoded = self.decoder.decode(draft.source())?;
        let captured = self.directory.capture(actor, draft).await?;
        let selections = captured.selections.clone();
        let local = match &self.memory_gate {
            Some(gate) => gate.uses_local_memory(draft.company()).await?,
            None => false,
        };
        let bundle = compile_bundle_with_policy(
            decoded,
            draft,
            version,
            captured,
            RefusedStepKinds {
                allow_local_memory: local,
                ..RefusedStepKinds::deployment(self.refused_kinds)
            },
        )?;
        if let Some(gate) = &self.memory_gate
            && let Some(path) = memory_step_path(&bundle)
            && !local
            && !gate.memory_enabled(draft.company()).await?
        {
            return Err(compiler::Diagnostic::at(
                "memory.not_enabled",
                "Memory is not enabled for this company; an owner or admin enables it in company settings",
                &path,
                compiler::input_span(bundle.compiled().source_map(), &path),
            )
            .into());
        }
        Ok((Arc::new(bundle), selections))
    }
}

/// The first memory step of a bundle, as a diagnostic path.
fn memory_step_path(bundle: &PublishedBundle) -> Option<String> {
    bundle
        .compiled()
        .graph()
        .definition()
        .steps
        .iter()
        .find(|(_, step)| step.step_type.as_str().starts_with("memory."))
        .map(|(id, _)| format!("/steps/{id}/type"))
}

/// A memory step's agent scope names an agent this bundle captured (E4): the key resolves to
/// that agent at runtime, and nothing else can be named.
fn memory_scopes_resolve(bundle: &PublishedBundle) -> LifecycleResult<()> {
    for (id, step) in &bundle.compiled().graph().definition().steps {
        if !step.step_type.as_str().starts_with("memory.") {
            continue;
        }
        let Some(crate::domain::workflow::Binding::Literal(scope)) = step.inputs.get("scope")
        else {
            continue;
        };
        let Some(key) = scope.get("agent").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if !bundle
            .snapshots()
            .agents
            .iter()
            .any(|agent| agent.key.as_str() == key)
        {
            let path = format!("/steps/{id}/with/scope/agent");
            return Err(compiler::Diagnostic::at(
                "memory.unknown_agent",
                "A memory scope agent must be an agent this workflow runs",
                &path,
                compiler::input_span(bundle.compiled().source_map(), &path),
            )
            .into());
        }
    }
    Ok(())
}

/// Step kinds refused when compiling a workflow bundle: deployment-wide refusals keep the
/// deployment message, while agent-only refusals (`local_agent.run`) emit the agent-blueprint
/// reason and are also checked across transitive `workflow.call` / `flow.repeat` children.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefusedStepKinds {
    pub deployment: &'static [&'static str],
    pub agent_only: &'static [&'static str],
    allow_local_memory: bool,
}

impl RefusedStepKinds {
    pub const fn deployment(kinds: &'static [&'static str]) -> Self {
        Self {
            deployment: kinds,
            agent_only: &[],
            allow_local_memory: false,
        }
    }

    pub(crate) const fn sandbox_setup(deployment: &'static [&'static str]) -> Self {
        Self {
            deployment,
            agent_only: &[],
            allow_local_memory: true,
        }
    }

    pub const fn for_agent(deployment: &'static [&'static str]) -> Self {
        Self {
            deployment,
            agent_only: &["local_agent.run"],
            allow_local_memory: false,
        }
    }
}

/// Freeze a decoded draft with its captured dependencies, then hold it to the workflow identity
/// and the deployment's refused step kinds. `DefinitionService::compile` and assistant
/// provisioning (p08 D2.3) both compile through here.
pub fn compile_bundle(
    decoded: compiler::DecodedSource,
    draft: &CompanyWorkflowDraft,
    version: VersionId,
    captured: PublicationDependencies,
    refused_kinds: &'static [&'static str],
) -> LifecycleResult<PublishedBundle> {
    compile_bundle_with_policy(
        decoded,
        draft,
        version,
        captured,
        RefusedStepKinds::deployment(refused_kinds),
    )
}

/// [`compile_bundle`] with distinct deployment-wide and agent-blueprint-only refused step kinds.
pub fn compile_bundle_with_policy(
    decoded: compiler::DecodedSource,
    draft: &CompanyWorkflowDraft,
    version: VersionId,
    captured: PublicationDependencies,
    refused: RefusedStepKinds,
) -> LifecycleResult<PublishedBundle> {
    let identity_span = workflow_identity_span(&decoded);
    let mut snapshots = captured.snapshots;
    snapshots.google_tools = captured
        .selections
        .mcp
        .iter()
        .filter_map(|selection| {
            let evidence = selection.google_evidence.as_ref()?;
            Some(super::super::gmail::PublishedTool {
                app: evidence.authorization.app.clone(),
                slot: selection.slot.clone(),
                name: selection.tool_name.clone(),
            })
        })
        .collect();
    let bundle = publication::freeze(
        decoded,
        draft.company(),
        version,
        snapshots,
        captured.children,
    )?;
    super::super::calendar::validate_graph(&bundle, &captured.selections.mcp)?;
    super::super::gmail::validate_graph(&bundle, &captured.selections.mcp)?;
    if bundle.compiled().graph().definition().workflow_id != draft.workflow() {
        return Err(compiler::Diagnostic::at(
            "workflow.identity",
            "workflow_id must match the workflow draft being edited",
            "/workflow_id",
            identity_span,
        )
        .into());
    }
    if let Some((id, step)) =
        bundle
            .compiled()
            .graph()
            .definition()
            .steps
            .iter()
            .find(|(_, step)| {
                let kind = step.step_type.as_str();
                let local =
                    refused.allow_local_memory && matches!(kind, "memory.load" | "memory.save");
                (refused.deployment.contains(&kind) && !local) || refused.agent_only.contains(&kind)
            })
    {
        let kind = step.step_type.as_str();
        let path = format!("/steps/{id}/type");
        let message = if refused.deployment.contains(&kind) {
            format!("Step kind {kind} is not available in this deployment")
        } else {
            format!("Step kind {kind} is not available to an agent's blueprint")
        };
        return Err(compiler::Diagnostic::at(
            "workflow.unsupported_step",
            &message,
            &path,
            compiler::input_span(bundle.compiled().source_map(), &path),
        )
        .into());
    }
    if !refused.agent_only.is_empty() {
        check_child_agent_refused_kinds(&bundle, refused.agent_only)?;
    }
    memory_scopes_resolve(&bundle)?;
    Ok(bundle)
}

fn check_child_agent_refused_kinds(
    root: &PublishedBundle,
    agent_only: &[&str],
) -> LifecycleResult<()> {
    let mut visited = std::collections::HashSet::new();
    let mut stack: Vec<&PublishedBundle> = root.children().values().map(AsRef::as_ref).collect();
    while let Some(child) = stack.pop() {
        let def = child.compiled().graph().definition();
        if !visited.insert(def.version_id) {
            continue;
        }
        if let Some((_, step)) = def
            .steps
            .iter()
            .find(|(_, step)| agent_only.contains(&step.step_type.as_str()))
        {
            let kind = step.step_type.as_str();
            let calling_path = root
                .compiled()
                .graph()
                .definition()
                .steps
                .iter()
                .find(|(_, s)| matches!(s.step_type.as_str(), "workflow.call" | "flow.repeat"))
                .map(|(id, _)| format!("/steps/{id}/type"))
                .unwrap_or_else(|| "/steps".to_owned());
            return Err(compiler::Diagnostic::at(
                "workflow.unsupported_step",
                &format!(
                    "Step kind {kind} in child workflow {} is not available to an agent's blueprint",
                    def.workflow_id
                ),
                &calling_path,
                compiler::input_span(root.compiled().source_map(), &calling_path),
            )
            .into());
        }
        stack.extend(child.children().values().map(AsRef::as_ref));
    }
    Ok(())
}

fn workflow_identity_span(decoded: &compiler::DecodedSource) -> compiler::SourceSpan {
    if let compiler::NodeValue::Mapping(fields) = &decoded.root.value {
        for (key, value) in fields {
            if matches!(&key.value, compiler::NodeValue::Scalar(key) if key.as_str() == Some("workflow_id"))
            {
                return value.span;
            }
        }
    }
    decoded.root.span
}

pub(crate) fn check_draft(
    state: &DraftState,
    target: DefinitionTarget,
    revision: DraftRevision,
) -> AppResult<()> {
    if state.draft.company() != target.company || state.draft.workflow() != target.workflow {
        return Err(missing());
    }
    if state.archived || state.draft.revision() != revision {
        return Err(conflict());
    }
    Ok(())
}

pub(super) fn check_bundle(
    bundle: &PublishedBundle,
    company: CompanyId,
    workflow: WorkflowId,
    version: VersionId,
) -> AppResult<()> {
    let definition = bundle.compiled().graph().definition();
    if bundle.company_id() != company
        || definition.workflow_id != workflow
        || definition.version_id != version
    {
        return Err(missing());
    }
    Ok(())
}
