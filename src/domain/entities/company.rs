use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::workflow::CompanyId;
use crate::entities::{
    access_level::AccessLevel,
    company_member::CompanyMembership,
    value_objects::{AvatarUrl, CompanySlug, ModelName, ModelProvider},
};

pub const SANDBOX_SLUG_PREFIX: &str = "sbx-";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanyKind {
    Production,
    EvalSandbox,
    EvalAttempt,
}

impl CompanyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::EvalSandbox => "eval_sandbox",
            Self::EvalAttempt => "eval_attempt",
        }
    }

    pub fn is_production(self) -> bool {
        self == Self::Production
    }
}

impl std::str::FromStr for CompanyKind {
    type Err = &'static str;

    fn from_str(kind: &str) -> Result<Self, Self::Err> {
        match kind {
            "production" => Ok(Self::Production),
            "eval_sandbox" => Ok(Self::EvalSandbox),
            "eval_attempt" => Ok(Self::EvalAttempt),
            _ => Err("Invalid company kind"),
        }
    }
}

/// Defaults copied into each new assistant channel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyChannelDefaults {
    pub add_3rd_party: bool,
}

impl Default for CompanyChannelDefaults {
    fn default() -> Self {
        Self {
            add_3rd_party: true,
        }
    }
}

/// Non-secret company model configuration suitable for settings and agent-selection views.
/// Credentials are deliberately loaded through the narrow persistence method only at execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompanyModelConnection {
    pub id: Uuid,
    /// The unit that owns it (Plan07 02A); the root by default.
    pub unit_id: Uuid,
    /// That unit's name, for labelling choices.
    pub unit_name: String,
    /// Whether that unit is the root: the root's default is the company default.
    pub in_root: bool,
    pub provider: ModelProvider,
    pub models: Vec<ModelName>,
    /// The default of its own unit; the root's default is the company default.
    pub is_default: bool,
    pub has_api_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Company {
    pub id: Uuid,
    pub user_id: Uuid,
    pub kind: CompanyKind,
    pub source_company_id: Option<CompanyId>,
    /// Lifecycle details for a company reached through the current interactive operator gate.
    #[serde(skip)]
    pub sandbox_display: Option<SandboxDisplay>,
    pub name: String,
    pub slug: CompanySlug,
    #[serde(default)]
    pub channel_defaults: CompanyChannelDefaults,
    /// Owner-controlled opt-in allowing Agent Builder to author YAML procedures in blueprints.
    #[serde(default)]
    pub allow_agent_procedures: bool,
    /// The company's picture; `None` falls back to the letter bubble.
    pub avatar_url: Option<AvatarUrl>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxDisplay {
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub base_blueprint_digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxKind {
    Interactive,
    Attempt,
}

impl SandboxKind {
    pub fn company_kind(self) -> CompanyKind {
        match self {
            Self::Interactive => CompanyKind::EvalSandbox,
            Self::Attempt => CompanyKind::EvalAttempt,
        }
    }

    pub fn per_source_limit(self) -> i64 {
        match self {
            Self::Interactive => 10,
            Self::Attempt => 8,
        }
    }

    pub fn max_ttl(self) -> chrono::Duration {
        match self {
            Self::Interactive => chrono::Duration::days(7),
            Self::Attempt => chrono::Duration::hours(1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxStatus {
    Creating,
    Ready,
    Deleting,
}

impl std::str::FromStr for SandboxStatus {
    type Err = &'static str;

    fn from_str(status: &str) -> Result<Self, Self::Err> {
        match status {
            "creating" => Ok(Self::Creating),
            "ready" => Ok(Self::Ready),
            "deleting" => Ok(Self::Deleting),
            _ => Err("Invalid sandbox status"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxCompany {
    pub company_id: CompanyId,
    pub source_company_id: CompanyId,
    pub created_by_user_id: Uuid,
    pub kind: CompanyKind,
    pub label: String,
    pub base_blueprint_digest: Option<String>,
    pub setup_snapshot_digest: Option<String>,
    pub access_level_ceiling: AccessLevel,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub locked_by_eval_run_id: Option<Uuid>,
    pub status: SandboxStatus,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// A company a signed-in account can reach, and what they are to it.
///
/// The two travel together because every read guard needs both: the company scopes the query, and
/// the membership decides which of its channels the caller may actually see.
#[derive(Debug, Clone, PartialEq)]
pub struct CompanyAccess {
    pub company: Company,
    pub membership: CompanyMembership,
    pub access_level: crate::entities::access_level::AccessLevel,
    /// Whether the person manages at least one unit (`any_unit_management_role`). A rendering
    /// hint for navigation only; every management action checks its own target.
    pub administers_units: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_defaults_match_database_defaults() {
        let defaults = CompanyChannelDefaults::default();
        assert!(defaults.add_3rd_party);
    }
}
