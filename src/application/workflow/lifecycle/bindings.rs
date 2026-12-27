use super::*;

impl<A: WorkflowAuthorization, P: BindingLifecycle, V: WorkflowDefinitions, R: ResourceDirectory>
    BindingService<A, P, V, R>
{
    pub async fn configure(&self, request: ConfigureBinding) -> LifecycleResult<BindingState> {
        self.authorize(request.target, request.association).await?;
        let current = self
            .persistence
            .binding(request.target.company, request.target.binding)
            .await?;
        let (configuration_revision, active, stored_run_as) = match (&current, request.expected) {
            (None, None) => (1, false, None),
            (Some(state), Some(expected)) => {
                check_state(state, request.target, expected)?;
                if state.association != request.association {
                    return Err(conflict().into());
                }
                (
                    next(state.configuration.revision().get())?,
                    state.active,
                    Some(state.configuration.run_as()),
                )
            }
            _ => return Err(conflict().into()),
        };
        // Leaving a stored attribution alone is not a change; persistence enforces who may
        // name somebody else and that the run-as is a current owner/admin (p08 D1.1).
        let run_as = request
            .run_as
            .map(crate::application::workflow::binding::BindingRunAs::from)
            .or(stored_run_as)
            .unwrap_or_else(|| request.target.actor.into());
        let bundle = self
            .versions
            .selectable_version(request.target.company, request.version)
            .await?
            .ok_or_else(missing)?;
        if bundle.company_id() != request.target.company
            || bundle.compiled().graph().definition().version_id != request.version
        {
            return Err(missing().into());
        }
        let configuration = Arc::new(ConfiguredBinding::new(
            BindingConfiguration {
                escalation: request.escalation,
                id: request.target.binding,
                revision: BindingRevision::new(configuration_revision).unwrap(),
                company_id: request.target.company,
                params: request.params,
                resources: request.resources,
                run_as,
                message_trigger: request.message_trigger,
            },
            bundle,
        )?);
        configuration.check_message_trigger(request.association)?;
        // Configuration cannot retain foreign/revoked resources even while inactive; automatic
        // runs use them with the run-as authority.
        if let Some(user) = run_as.user() {
            configuration.check_readiness(user, &self.resources).await?;
        }
        let state = BindingState {
            configuration,
            association: request.association,
            revision: BindingStateRevision::new(next(
                request.expected.map_or(0, BindingStateRevision::get),
            )?)
            .unwrap(),
            active,
        };
        self.persistence
            .save_binding(PreparedBinding {
                actor: request.target.actor,
                expected: request.expected,
                state: state.clone(),
                room_member: None,
            })
            .await?;
        Ok(state)
    }

    pub async fn activate(&self, request: SetBindingActivity) -> LifecycleResult<BindingState> {
        let mut state = self.load(request).await?;
        let bundle = state.configuration.bundle();
        let version = bundle.compiled().graph().definition().version_id;
        let selectable = self
            .versions
            .selectable_version(request.target.company, version)
            .await?
            .ok_or_else(missing)?;
        definitions::check_bundle(
            &selectable,
            request.target.company,
            bundle.compiled().graph().definition().workflow_id,
            version,
        )?;
        if selectable.content_hash() != bundle.content_hash() {
            return Err(conflict().into());
        }
        state
            .configuration
            .check_message_trigger(state.association)?;
        let run_as = state.configuration.run_as();
        if let Some(user) = run_as.user() {
            state
                .configuration
                .check_readiness(user, &self.resources)
                .await?;
        }
        state.active = true;
        self.persist_activity(request, state).await
    }

    pub async fn deactivate(&self, request: SetBindingActivity) -> LifecycleResult<BindingState> {
        let mut state = self.load(request).await?;
        state.active = false;
        self.persist_activity(request, state).await
    }

    async fn load(&self, request: SetBindingActivity) -> LifecycleResult<BindingState> {
        let state = self
            .persistence
            .binding(request.target.company, request.target.binding)
            .await?
            .ok_or_else(missing)?;
        self.authorize(request.target, state.association).await?;
        check_state(&state, request.target, request.expected)?;
        Ok(state)
    }

    async fn persist_activity(
        &self,
        request: SetBindingActivity,
        mut state: BindingState,
    ) -> LifecycleResult<BindingState> {
        state.revision = BindingStateRevision::new(next(request.expected.get())?).unwrap();
        self.persistence
            .save_binding(PreparedBinding {
                actor: request.target.actor,
                expected: Some(request.expected),
                state: state.clone(),
                room_member: None,
            })
            .await?;
        Ok(state)
    }

    async fn authorize(
        &self,
        target: BindingTarget,
        association: RelatedAssociation,
    ) -> AppResult<()> {
        if target.company.as_uuid().is_nil() || target.binding.as_uuid().is_nil() {
            return Err(AppError::BadRequest(
                "Non-nil company and binding identities required".into(),
            ));
        }
        self.authorization
            .authorize(
                target.company,
                target.actor,
                association,
                WorkflowOperation::ManageBinding,
            )
            .await
    }
}

fn check_state(
    state: &BindingState,
    target: BindingTarget,
    expected: BindingStateRevision,
) -> AppResult<()> {
    if state.configuration.company_id() != target.company
        || state.configuration.id() != target.binding
    {
        return Err(missing());
    }
    if state.revision != expected {
        return Err(conflict());
    }
    Ok(())
}
