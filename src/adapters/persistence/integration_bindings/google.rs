use super::*;
use crate::{
    adapters::persistence::{
        integration_connect_authority::browser_deadline_on,
        integrations::grants::GrantCommit,
        mcp::{self, google_setup},
        workflow::google_card,
    },
    application::integrations::{manifests::reserved_google_mcp, screening},
    entities::mcp::McpAuth,
};

impl PostgresIntegrationBindings {
    pub(super) async fn google_proposal_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        command: &ProposeBinding,
        current: &DestinationRow,
    ) -> AppResult<
        Option<(
            GoogleConsent,
            Vec<ReviewedGoogleTool>,
            Vec<crate::application::integrations::sheets::GoogleSheetGrant>,
            Option<AppPolicyDigest>,
        )>,
    > {
        let manifest = self
            .vault
            .registry
            .manifest(&command.app)
            .and_then(|manifest| manifest.mcp.as_ref());
        if !reserved_google_mcp(&current.destination) {
            return if manifest.is_some() {
                Err(denied())
            } else {
                Ok(None)
            };
        }
        let manifest = manifest.ok_or_else(denied)?;
        if command.kind != BindingKind::Mcp || manifest.endpoint()?.as_str() != current.destination
        {
            return Err(denied());
        }
        let setup = google_setup::on(tx, command.company, command.connection)
            .await?
            .ok_or_else(denied)?;
        if setup.app != command.app {
            return Err(denied());
        }
        let is_sheets = crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app);
        let consent = match setup.phase {
            GoogleSetupPhase::Pending => (GoogleConsent::Discover, Vec::new(), Vec::new(), None),
            GoogleSetupPhase::Reviewed => {
                let connection = mcp::connection_on(tx, command.company, command.connection)
                    .await?
                    .ok_or_else(denied)?;
                if setup.proposal.is_some() || !is_sheets {
                    google_setup::discovery_deadline_on(
                        tx,
                        command.company,
                        command.connection,
                        setup.proposal,
                    )
                    .await?;
                }
                if connection.tool_grants.is_empty() {
                    return Err(denied());
                }
                let reviewed_tools =
                    google_setup::review_summary_on(tx, &connection, &setup.app).await?;
                if is_sheets {
                    let reviewed_sheets =
                        google_setup::sheet_grants_on(tx, command.company, command.connection)
                            .await?;
                    if reviewed_sheets.is_empty() {
                        return Err(denied());
                    }
                    let unit_id = current.unit_id.ok_or_else(denied)?;
                    let app_policy = self.vault.registry.policy(&command.app)?;
                    let digest = crate::application::integrations::sheets::sheets_policy_digest(
                        command.company,
                        command.connection,
                        command.app.as_str(),
                        app_policy.as_str(),
                        &current.destination,
                        unit_id,
                        current.revision,
                        &reviewed_tools,
                        &reviewed_sheets,
                    )?;
                    (
                        GoogleConsent::Activate,
                        reviewed_tools,
                        reviewed_sheets,
                        Some(digest),
                    )
                } else {
                    (GoogleConsent::Activate, reviewed_tools, Vec::new(), None)
                }
            }
            _ => return Err(denied()),
        };
        Ok(Some(consent))
    }

    pub(super) async fn confirm_google(
        &self,
        owner: VerifiedOwner,
        proposal: BindingProposal,
        account: AccountId,
        authorization: AuthorizationRevision,
        acceptance: Option<AppPolicyDigest>,
        expected_policy_digest: Option<AppPolicyDigest>,
    ) -> AppResult<UseGrant> {
        let digest = screening::disclosure_digest();
        if acceptance.as_ref().map(AppPolicyDigest::as_str) != Some(digest.as_str()) {
            return Err(denied());
        }
        let consent = proposal.google_consent.ok_or_else(denied)?;
        let is_sheets_activate = consent == GoogleConsent::Activate
            && crate::application::integrations::manifests::is_sheets_mcp_app(&proposal.app);
        if is_sheets_activate {
            if proposal.policy_digest.is_none() || proposal.policy_digest != expected_policy_digest
            {
                return Err(denied());
            }
        } else if expected_policy_digest.is_some() {
            return Err(denied());
        }
        let command = OwnerConfirmation {
            owner,
            account,
            binding: match consent {
                GoogleConsent::Discover => {
                    google_discovery_binding(proposal.company, proposal.connection)
                }
                GoogleConsent::Activate => {
                    binding(proposal.company, proposal.connection, BindingKind::Mcp)
                }
            },
            host_scope: company_binding(proposal.company),
            purpose: BindingKind::Mcp.purpose(),
            expected_authorization: authorization,
            app: proposal.app.clone(),
            destination: proposal.destination.clone(),
            host_authority: HostAuthorityReference::parse(proposal.id.to_string())?,
        };
        let mut tx = self.persistence.pool().begin().await?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        let state = self
            .lock_google_consent_on(&mut tx, &proposal, &command, None)
            .await?;
        if state.consumed {
            return self
                .google_replay_on(&mut tx, &proposal, &command, &state, &digest)
                .await;
        }
        let grant = self.create_google_grant(&command).await?;
        let installed = async {
            self.vault
                .lock_confirmed_google_grant_on(&mut tx, &grant)
                .await?;
            install_on(&mut tx, &proposal, &command, consent, &grant, &digest, None).await
        }
        .await;
        self.finish_google_install(tx, installed, &proposal, &grant)
            .await?;
        Ok(grant)
    }

    pub(super) async fn settle_google_card(
        &self,
        card: GoogleCardConfirmation,
        notices: &crate::application::workflow::decisions::DecisionNotices,
        app_domain: &str,
    ) -> AppResult<bool> {
        let digest = screening::disclosure_digest();
        if card
            .screening_acceptance
            .as_ref()
            .map(AppPolicyDigest::as_str)
            != Some(digest.as_str())
            || !crate::application::integrations::manifests::is_google_mcp(
                card.destination.as_str(),
            )
        {
            return Err(denied());
        }
        let recipient = owner_id(&card.owner)?;
        let mut tx = self.persistence.pool().begin().await?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        if google_card::replay_on(&mut tx, &card, recipient).await? {
            return Ok(false);
        }
        let hint = proposal_on(&mut tx, card.proposal, Some(recipient)).await?;
        let proposal = hint.metadata()?;
        if proposal.google_consent != Some(GoogleConsent::Activate)
            || proposal.company != card.company
            || proposal.app != card.app
            || proposal.destination != card.destination
        {
            return Err(denied());
        }
        let locks = google_card::lock_on(&mut tx, &card, recipient, hint.administrator_id).await?;
        let command = OwnerConfirmation {
            owner: card.owner,
            account: card.account,
            binding: binding(proposal.company, proposal.connection, BindingKind::Mcp),
            host_scope: company_binding(proposal.company),
            purpose: BindingKind::Mcp.purpose(),
            expected_authorization: card.authorization,
            app: card.app,
            destination: card.destination,
            host_authority: HostAuthorityReference::parse(card.proposal.to_string())?,
        };
        let state = self
            .lock_google_consent_on(&mut tx, &proposal, &command, Some(locks.wait_id()))
            .await?;
        if state.consumed || locks.deadline() <= chrono::Utc::now() {
            return Err(denied());
        }
        let grant = self.create_google_grant(&command).await?;
        let card_deadline = locks.deadline();
        let installed = async {
            self.vault.lock_confirmed_google_grant_on(&mut tx, &grant).await?;
            install_on(&mut tx, &proposal, &command, GoogleConsent::Activate, &grant, &digest, Some(card_deadline)).await?;
            locks.settle(&mut tx, app_domain, notices).await?;
            let live: bool = sqlx::query_scalar(
                "SELECT expires_at>clock_timestamp() AND $2>clock_timestamp() FROM integration_binding_proposals WHERE id=$1",
            ).bind(proposal.id).bind(card_deadline).fetch_one(&mut *tx).await?;
            if !live {
                return Err(denied());
            }
            Ok(())
        }.await;
        self.finish_google_install(tx, installed, &proposal, &grant)
            .await
    }

    async fn finish_google_install(
        &self,
        tx: Transaction<'_, Postgres>,
        installed: AppResult<()>,
        proposal: &BindingProposal,
        grant: &UseGrant,
    ) -> AppResult<bool> {
        // Either transaction reply can be lost after the separate custody commit.
        let result = match installed {
            Ok(()) => tx.commit().await.map_err(AppError::from),
            Err(error) => tx.rollback().await.map_err(AppError::from).and(Err(error)),
        };
        if let Err(error) = result {
            if self.restore_google_grant(proposal, grant).await? {
                return Ok(false);
            }
            return Err(error);
        }
        Ok(true)
    }

    async fn lock_google_consent_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        proposal: &BindingProposal,
        command: &OwnerConfirmation,
        card_wait: Option<Uuid>,
    ) -> AppResult<ConsentState> {
        let user = owner_id(&command.owner)?;
        let hint = proposal_on(tx, proposal.id, Some(user)).await?;
        if card_wait.is_none() {
            users_on(tx, vec![user, hint.administrator_id]).await?;
            mcp::lock_company(tx, proposal.company).await?;
        }
        super::super::unit_resources::authorize_resource_on(
            tx,
            WorkflowActor::authenticated(hint.administrator_id)?,
            CompanyId::new(proposal.company),
            BindingKind::Mcp.unit_resource(),
            proposal.connection,
        )
        .await?;
        member_on(tx, proposal.company, user).await?;
        let current =
            destination_on(tx, proposal.company, proposal.connection, BindingKind::Mcp).await?;
        let setup = google_setup::on(tx, proposal.company, proposal.connection)
            .await?
            .ok_or_else(denied)?;
        let state = sqlx::query_as::<_, ConsentState>(
            "SELECT consumed,confirmed_by,confirmed_account_id,google_authorization,google_session_id,google_screening_digest,google_card_wait
             FROM integration_binding_proposals WHERE id=$1 AND expires_at>clock_timestamp() FOR UPDATE",
        ).bind(proposal.id).fetch_optional(&mut **tx).await?.ok_or_else(denied)?;
        browser_deadline_on(tx, &command.owner).await?;
        if state.google_card_wait != card_wait
            || self.vault.registry.policy(&proposal.app)? != proposal.app_policy
            || current.destination != proposal.destination.as_str()
            || current.unit_id != hint.google_unit_id
            || setup.app != proposal.app
        {
            return Err(denied());
        }
        if state.consumed {
            if current.revision != proposal.connection_revision + 1
                || setup.proposal != Some(proposal.id)
            {
                return Err(denied());
            }
            return Ok(state);
        }
        if current.revision != proposal.connection_revision || current.enabled {
            return Err(denied());
        }
        match (proposal.google_consent, setup.phase) {
            (Some(GoogleConsent::Discover), GoogleSetupPhase::Pending) => {}
            (Some(GoogleConsent::Activate), GoogleSetupPhase::Reviewed) => {
                let is_sheets =
                    crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app);
                let post_active_reconfirm = is_sheets && setup.proposal.is_none();
                if !post_active_reconfirm {
                    google_setup::discovery_deadline_on(
                        tx,
                        proposal.company,
                        proposal.connection,
                        setup.proposal,
                    )
                    .await?;
                }
                let current = mcp::connection_on(tx, proposal.company, proposal.connection)
                    .await?
                    .ok_or_else(denied)?;
                if google_setup::review_summary_on(tx, &current, &setup.app).await?
                    != proposal.reviewed_tools
                {
                    return Err(denied());
                }
                if post_active_reconfirm {
                    if !matches!(current.auth, McpAuth::None) {
                        return Err(denied());
                    }
                } else {
                    let McpAuth::Integration(reference) = &current.auth else {
                        return Err(denied());
                    };
                    if reference.account != command.account
                        || reference.authorization != command.expected_authorization
                    {
                        return Err(denied());
                    }
                    let discovery = PostgresVault::grant_metadata_on(tx, reference.grant).await?;
                    if !discovery.enabled
                        || discovery.revision != reference.grant_revision
                        || discovery.binding
                            != google_discovery_binding(proposal.company, proposal.connection)
                        || discovery.owner != *command.owner.owner()
                        || discovery.app_policy != proposal.app_policy
                    {
                        return Err(denied());
                    }
                }
                if is_sheets {
                    let live_sheets =
                        google_setup::sheet_grants_on(tx, proposal.company, proposal.connection)
                            .await?;
                    if live_sheets.is_empty() || live_sheets != proposal.reviewed_sheets {
                        return Err(denied());
                    }
                    let unit_id = current.unit_id.ok_or_else(denied)?;
                    let recomputed =
                        crate::application::integrations::sheets::sheets_policy_digest(
                            proposal.company,
                            proposal.connection,
                            proposal.app.as_str(),
                            proposal.app_policy.as_str(),
                            proposal.destination.as_str(),
                            unit_id,
                            proposal.connection_revision,
                            &proposal.reviewed_tools,
                            &proposal.reviewed_sheets,
                        )?;
                    if proposal.policy_digest.as_ref() != Some(&recomputed) {
                        return Err(denied());
                    }
                    let sheet_ids: Vec<_> = live_sheets
                        .iter()
                        .map(|grant| grant.spreadsheet_id.clone())
                        .collect();
                    if !PostgresVault::account_has_verified_sheets_on(
                        tx,
                        command.account,
                        command.expected_authorization,
                        &sheet_ids,
                    )
                    .await?
                    {
                        return Err(denied());
                    }
                }
            }
            _ => return Err(denied()),
        }
        Ok(state)
    }

    async fn google_replay_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        proposal: &BindingProposal,
        command: &OwnerConfirmation,
        state: &ConsentState,
        digest: &str,
    ) -> AppResult<UseGrant> {
        if state.confirmed_by != Some(owner_id(&command.owner)?)
            || state.confirmed_account_id != Some(command.account.as_uuid())
            || state.google_authorization != Some(command.expected_authorization.get())
            || state.google_session_id != Some(session_id(&command.owner)?)
            || state.google_screening_digest.as_deref() != Some(digest)
        {
            return Err(denied());
        }
        let connection = mcp::connection_on(tx, proposal.company, proposal.connection)
            .await?
            .ok_or_else(denied)?;
        let McpAuth::Integration(reference) = &connection.auth else {
            return Err(denied());
        };
        let grant = PostgresVault::grant_metadata_on(tx, reference.grant).await?;
        if !matches_reference(&connection.auth, &grant)
            || grant.owner != *command.owner.owner()
            || grant.account != command.account
            || grant.binding != command.binding
            || grant.account_authorization != command.expected_authorization
            || !grant.enabled
            || grant.app_policy != proposal.app_policy
        {
            return Err(denied());
        }
        Ok(grant)
    }

    /// The caller holds the host connection lock, so no peer can reuse the candidate revision
    /// between a failed custody commit and its cleanup. Host installation has not started yet.
    async fn create_google_grant(&self, command: &OwnerConfirmation) -> AppResult<UseGrant> {
        let GrantCommit { grant, outcome } = self
            .vault
            .create_confirmed_with_commit(
                command,
                GrantAuthorityFacts {
                    owner_is_member: true,
                    administrator_can_edit: true,
                    owner_confirmed: true,
                },
            )
            .await?;
        if let Err(error) = outcome {
            self.revoke_google_orphan(&grant).await?;
            return Err(error.into());
        }
        Ok(grant)
    }

    async fn restore_google_grant(
        &self,
        proposal: &BindingProposal,
        grant: &UseGrant,
    ) -> AppResult<bool> {
        let mut tx = self.persistence.pool().begin().await?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        mcp::lock_company(&mut tx, proposal.company).await?;
        sqlx::query(
            "SELECT id FROM company_mcp_connections WHERE company_id=$1 AND id=$2 FOR UPDATE",
        )
        .bind(proposal.company)
        .bind(proposal.connection)
        .fetch_optional(&mut *tx)
        .await?;
        let current = mcp::connection_on(&mut tx, proposal.company, proposal.connection).await?;
        if let Some(current) = current
            && matches_reference(&current.auth, grant)
        {
            let setup = google_setup::on(&mut tx, proposal.company, proposal.connection)
                .await?
                .ok_or_else(denied)?;
            return Ok(setup.proposal == Some(proposal.id)
                && current.revision == proposal.connection_revision + 1);
        }
        self.revoke_google_orphan(grant).await?;
        Ok(false)
    }

    async fn revoke_google_orphan(&self, grant: &UseGrant) -> AppResult<()> {
        match self.vault.revoke_confirmed_candidate(grant).await {
            Ok(()) | Err(IntegrationError::NotFound) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

fn matches_reference(auth: &McpAuth, grant: &UseGrant) -> bool {
    matches!(auth, McpAuth::Integration(reference) if reference.account == grant.account
        && reference.authorization == grant.account_authorization && reference.grant == grant.id
        && reference.grant_revision == grant.revision)
}

fn session_id(owner: &VerifiedOwner) -> AppResult<Uuid> {
    let browser = owner.browser.as_ref().ok_or_else(denied)?;
    Uuid::parse_str(browser.session.as_str()).map_err(|_| denied())
}

#[derive(sqlx::FromRow)]
struct ConsentState {
    consumed: bool,
    confirmed_by: Option<Uuid>,
    confirmed_account_id: Option<Uuid>,
    google_authorization: Option<i64>,
    google_session_id: Option<Uuid>,
    google_screening_digest: Option<String>,
    google_card_wait: Option<Uuid>,
}

async fn install_on(
    tx: &mut Transaction<'_, Postgres>,
    proposal: &BindingProposal,
    command: &OwnerConfirmation,
    consent: GoogleConsent,
    grant: &UseGrant,
    digest: &str,
    card_deadline: Option<chrono::DateTime<chrono::Utc>>,
) -> AppResult<()> {
    if grant.owner != *command.owner.owner()
        || grant.account != command.account
        || grant.account_authorization != command.expected_authorization
        || grant.app != command.app
        || grant.app_policy != proposal.app_policy
        || grant.destination != command.destination
        || grant.binding != command.binding
        || grant.host_scope != command.host_scope
        || grant.purpose != command.purpose
        || !grant.enabled
    {
        return Err(denied());
    }
    let session_deadline = browser_deadline_on(tx, &command.owner).await?;
    let mut deadline = card_deadline.map_or(session_deadline, |wait| wait.min(session_deadline));
    if consent == GoogleConsent::Activate {
        let setup = google_setup::on(tx, proposal.company, proposal.connection)
            .await?
            .ok_or_else(denied)?;
        let post_active_sheets =
            crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app)
                && setup.proposal.is_none();
        if !post_active_sheets {
            deadline = deadline.min(
                google_setup::discovery_deadline_on(
                    tx,
                    proposal.company,
                    proposal.connection,
                    setup.proposal,
                )
                .await?,
            );
        }
    }
    let (phase, enabled) = match consent {
        GoogleConsent::Discover => ("discovering", false),
        GoogleConsent::Activate => ("active", true),
    };
    let consumed = sqlx::query(
        "UPDATE integration_binding_proposals SET consumed=true,confirmed_by=$2,confirmed_account_id=$3,
             google_authorization=$4,google_session_id=$5,google_screening_digest=$6
         WHERE id=$1 AND NOT consumed AND expires_at>clock_timestamp() AND $7>clock_timestamp()",
    ).bind(proposal.id).bind(owner_id(&command.owner)?).bind(command.account.as_uuid())
        .bind(command.expected_authorization.get()).bind(session_id(&command.owner)?).bind(digest).bind(deadline)
        .execute(&mut **tx).await?;
    if consumed.rows_affected() != 1 {
        return Err(denied());
    }
    let installed = sqlx::query(
        "UPDATE company_mcp_connections SET google_setup_phase=$3,google_proposal_id=$4,
             enabled=$5,auth_type='integration',integration_account_id=$6,integration_grant_id=$7,
             integration_authorization=$8,integration_grant_revision=$9,revision=revision+1,
             credential_revision=credential_revision+1
         WHERE company_id=$1 AND id=$2 AND revision=$10 AND EXISTS (
             SELECT 1 FROM integration_binding_proposals WHERE id=$4 AND expires_at>clock_timestamp()
         ) AND $11>clock_timestamp()",
    ).bind(proposal.company).bind(proposal.connection).bind(phase).bind(proposal.id).bind(enabled)
        .bind(grant.account.as_uuid()).bind(grant.id.as_uuid()).bind(grant.account_authorization.get())
        .bind(grant.revision.get()).bind(proposal.connection_revision).bind(deadline).execute(&mut **tx).await?;
    if installed.rows_affected() != 1 {
        return Err(denied());
    }
    Ok(())
}
