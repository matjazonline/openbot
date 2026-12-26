//! One renewal protocol, with separate genuine business, configuration, and owner-verification authorities.
use super::*;
use crate::application::integrations::{ConnectWork, OwnerDiscoveryContext, VerifiedOwner};
use crate::domain::integrations::authority::AuthorizationSnapshot;

pub(super) struct CredentialUse<'a> {
    pub deadline: DateTime<Utc>,
    authority: UseAuthority<'a>,
}
enum UseAuthority<'a> {
    Business(&'a AuthorizedInvocation, &'a ExecutionContext),
    Configuration(&'a OwnerDiscoveryContext),
    OwnerSheets {
        owner: &'a VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        work: &'a ConnectWork,
    },
}
impl<'a> CredentialUse<'a> {
    pub(super) fn business(i: &'a AuthorizedInvocation, c: &'a ExecutionContext) -> Self {
        Self {
            deadline: i.deadline,
            authority: UseAuthority::Business(i, c),
        }
    }
    pub(super) fn configuration(c: &'a OwnerDiscoveryContext) -> Self {
        Self {
            deadline: c.deadline,
            authority: UseAuthority::Configuration(c),
        }
    }
    pub(super) fn owner_sheets(
        owner: &'a VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        work: &'a ConnectWork,
    ) -> Self {
        Self {
            deadline: work.deadline,
            authority: UseAuthority::OwnerSheets {
                owner,
                account,
                expected,
                work,
            },
        }
    }
    pub(super) fn account(&self) -> AccountId {
        match self.authority {
            UseAuthority::Business(i, _) => i.authorization.account,
            UseAuthority::Configuration(c) => c.authorization.account,
            UseAuthority::OwnerSheets { account, .. } => account,
        }
    }
    pub(super) fn authorization(&self) -> Option<&'a AuthorizationSnapshot> {
        match self.authority {
            UseAuthority::Business(i, _) => Some(&i.authorization),
            UseAuthority::Configuration(c) => Some(&c.authorization),
            UseAuthority::OwnerSheets { .. } => None,
        }
    }
    pub(super) fn owner_sheets_target(
        &self,
    ) -> Option<(&'a AccountOwner, AccountId, AuthorizationRevision)> {
        match self.authority {
            UseAuthority::OwnerSheets {
                owner,
                account,
                expected,
                ..
            } => Some((owner.owner(), account, expected)),
            _ => None,
        }
    }
    pub(super) fn cancellation(&self) -> &tokio_util::sync::CancellationToken {
        match self.authority {
            UseAuthority::Business(_, c) => &c.cancellation,
            UseAuthority::Configuration(c) => &c.cancellation,
            UseAuthority::OwnerSheets { work, .. } => &work.cancellation,
        }
    }
    pub(super) fn configuration_owner(&self) -> Option<&AccountOwner> {
        match self.authority {
            UseAuthority::Business(_, _) | UseAuthority::OwnerSheets { .. } => None,
            UseAuthority::Configuration(c) => Some(c.owner.owner()),
        }
    }
    pub(super) async fn check(&self, vault: &PostgresVault) -> IntegrationResult<()> {
        match self.authority {
            UseAuthority::Business(i, c) => Box::pin(vault.final_dispatch_guard(i, c)).await,
            UseAuthority::Configuration(c) => vault.configuration_guard(c).await,
            UseAuthority::OwnerSheets {
                owner,
                account,
                expected,
                ..
            } => {
                vault
                    .owner_sheets_guard(owner.owner(), account, expected, None)
                    .await
            }
        }
    }
}
