use super::*;
use crate::{
    adapters::persistence::integrations::PostgresVault,
    application::integrations::{
        renewal::{CredentialResolver, ExecutionCredentials, ResolutionResult, ResolvedCredential},
        *,
    },
    domain::integrations::*,
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct CountedCredentials {
    pub(super) vault: PostgresVault,
    pub(super) resolutions: Arc<AtomicUsize>,
}
#[async_trait]
impl CredentialResolver for CountedCredentials {
    async fn resolve(
        &self,
        i: &AuthorizedInvocation,
        c: &ExecutionContext,
    ) -> ResolutionResult<ResolvedCredential> {
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        self.vault.resolve(i, c).await
    }
}
#[async_trait]
impl ExecutionCredentials for CountedCredentials {
    async fn resolve_configuration(
        &self,
        c: &OwnerDiscoveryContext,
    ) -> ResolutionResult<ResolvedCredential> {
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        self.vault.resolve_configuration(c).await
    }
    async fn check_configuration(
        &self,
        c: &OwnerDiscoveryContext,
        g: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.vault.check_configuration(c, g).await
    }
    async fn calendar_owner_drift(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        generation: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.vault
            .calendar_owner_drift(invocation, context, generation)
            .await
    }

    async fn check_generation(
        &self,
        i: &AuthorizedInvocation,
        c: &ExecutionContext,
        g: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.vault.check_generation(i, c, g).await
    }
    async fn resolve_owner_sheets_credential(
        &self,
        owner: &VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        work: &ConnectWork,
    ) -> ResolutionResult<crate::application::integrations::private::ResolvedOwnerCredential> {
        self.resolutions.fetch_add(1, Ordering::SeqCst);
        self.vault
            .resolve_owner_sheets_credential(owner, account, expected, work)
            .await
    }
    async fn check_owner_sheets_generation(
        &self,
        owner: &VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        generation: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.vault
            .check_owner_sheets_generation(owner, account, expected, generation)
            .await
    }
    async fn save_verified_spreadsheets(
        &self,
        owner: &VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        generation: CredentialGeneration,
        verified: &[VerifiedSpreadsheet],
    ) -> IntegrationResult<Vec<VerifiedSpreadsheet>> {
        self.vault
            .save_verified_spreadsheets(owner, account, expected, generation, verified)
            .await
    }
}
