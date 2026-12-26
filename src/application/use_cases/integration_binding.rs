//! Host consent commands contain host IDs; the reusable integrations core does not.
use crate::{
    app_error::AppResult,
    application::integrations::VerifiedOwner,
    domain::integrations::{authority::*, *},
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BindingKind {
    Http,
    Mcp,
}
impl BindingKind {
    /// The unit-owned resource a binding configures (Plan07).
    pub fn unit_resource(self) -> crate::application::ports::unit_resources::UnitResourceKind {
        use crate::application::ports::unit_resources::UnitResourceKind;
        match self {
            Self::Http => UnitResourceKind::HttpConnection,
            Self::Mcp => UnitResourceKind::McpConnection,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Mcp => "mcp",
        }
    }
    pub fn purpose(self) -> InvocationKind {
        match self {
            Self::Http => InvocationKind::DeterministicHttp,
            Self::Mcp => InvocationKind::DeterministicMcp,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoogleSetupPhase {
    Pending,
    Discovering,
    Discovered,
    Reviewed,
    Active,
}

impl GoogleSetupPhase {
    pub(crate) fn parse(value: &str) -> AppResult<Self> {
        match value {
            "pending" => Ok(Self::Pending),
            "discovering" => Ok(Self::Discovering),
            "discovered" => Ok(Self::Discovered),
            "reviewed" => Ok(Self::Reviewed),
            "active" => Ok(Self::Active),
            _ => Err(crate::app_error::AppError::Internal(
                "Invalid Google MCP setup phase".into(),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GoogleConsent {
    Discover,
    Activate,
}

impl GoogleConsent {
    pub(crate) fn parse(value: &str) -> AppResult<Self> {
        match value {
            "discover" => Ok(Self::Discover),
            "activate" => Ok(Self::Activate),
            _ => Err(crate::app_error::AppError::Internal(
                "Invalid Google MCP consent purpose".into(),
            )),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Discover => "discover",
            Self::Activate => "activate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedGoogleTool {
    pub name: crate::entities::mcp::McpToolName,
    pub version: Uuid,
    pub policy_revision: u64,
    pub approval_required: bool,
}

#[derive(Clone, Serialize)]
pub struct BindingProposal {
    pub id: Uuid,
    pub company: Uuid,
    pub company_name: String,
    pub connection: Uuid,
    pub kind: BindingKind,
    pub destination: ApprovedDestination,
    pub app: AppId,
    pub app_policy: AppPolicyDigest,
    pub connection_revision: i64,
    pub google_consent: Option<GoogleConsent>,
    pub unit_name: Option<String>,
    pub reviewed_tools: Vec<ReviewedGoogleTool>,
    pub reviewed_sheets: Vec<crate::application::integrations::sheets::GoogleSheetGrant>,
    pub policy_digest: Option<AppPolicyDigest>,
    pub eligible_account: Option<AccountId>,
}

/// Owner-visible summary of a company grant across connections (no ungranted files or secrets).
#[derive(Debug, Clone, Serialize)]
pub struct OwnerGrantSummary {
    pub company_name: String,
    pub connection_slug: String,
    pub unit_name: Option<String>,
    pub reviewed_sheets: Vec<crate::application::integrations::sheets::GoogleSheetGrant>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposeBinding {
    pub company: Uuid,
    pub connection: Uuid,
    pub kind: BindingKind,
    pub app: AppId,
    pub expected_revision: i64,
}
pub struct GoogleCardConfirmation {
    pub owner: VerifiedOwner,
    pub company: Uuid,
    pub run: Uuid,
    pub correlation: String,
    pub proposal: Uuid,
    pub card_session: Uuid,
    pub app: AppId,
    pub destination: ApprovedDestination,
    pub account: AccountId,
    pub authorization: AuthorizationRevision,
    pub screening_acceptance: Option<AppPolicyDigest>,
}

#[async_trait]
pub trait IntegrationBindings: Send + Sync {
    async fn source_info(&self, actor: Uuid, target: BindingTarget)
    -> AppResult<BindingSourceInfo>;
    async fn propose(&self, actor: Uuid, command: ProposeBinding) -> AppResult<BindingProposal>;
    async fn proposal(&self, owner: &VerifiedOwner, id: Uuid) -> AppResult<BindingProposal>;
    async fn confirm(
        &self,
        owner: VerifiedOwner,
        proposal: Uuid,
        account: AccountId,
        authorization: AuthorizationRevision,
    ) -> AppResult<UseGrant>;
    async fn confirm_screened(
        &self,
        owner: VerifiedOwner,
        proposal: Uuid,
        account: AccountId,
        authorization: AuthorizationRevision,
        screening_accepted: Option<AppPolicyDigest>,
    ) -> AppResult<UseGrant>;
    async fn confirm_screened_with_digest(
        &self,
        owner: VerifiedOwner,
        proposal: Uuid,
        account: AccountId,
        authorization: AuthorizationRevision,
        screening_accepted: Option<AppPolicyDigest>,
        policy_digest: Option<AppPolicyDigest>,
    ) -> AppResult<UseGrant>;
    async fn owner_grant_summaries(
        &self,
        owner: &VerifiedOwner,
        grants: &[UseGrant],
    ) -> AppResult<std::collections::BTreeMap<UseGrantId, OwnerGrantSummary>>;
    async fn reset_google(
        &self,
        actor: Uuid,
        company: Uuid,
        connection: Uuid,
        expected_revision: i64,
    ) -> AppResult<()>;
    async fn confirm_google_card(
        &self,
        command: GoogleCardConfirmation,
        notices: &crate::application::workflow::decisions::DecisionNotices,
        app_domain: &str,
    ) -> AppResult<bool>;
    /// Company-administrator revocation of all active vault use grants bound to a company
    /// connection, allowing any company admin to disable & revoke a connection without inspecting
    /// another user's private vault accounts.
    async fn revoke_company_binding_grants(
        &self,
        company: Uuid,
        actor: Uuid,
        target: BindingTarget,
    ) -> AppResult<u64>;
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingTarget {
    pub company: Uuid,
    pub connection: Uuid,
    pub kind: BindingKind,
}
pub struct BindingSourceInfo {
    pub target: BindingTarget,
    pub destination: ApprovedDestination,
    pub revision: i64,
    pub source: CurrentCredentialSource,
    pub google_setup: Option<GoogleSetupInfo>,
}
pub struct GoogleSetupInfo {
    pub app: AppId,
    pub phase: GoogleSetupPhase,
    pub reconfirm_pending: bool,
    pub reviewed_sheets: Vec<crate::application::integrations::sheets::GoogleSheetGrant>,
}
pub enum CurrentCredentialSource {
    Owned,
    Vault {
        account: AccountId,
        status: Option<crate::application::integrations::AccountUseStatus>,
    },
}
