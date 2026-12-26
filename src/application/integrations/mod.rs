//! Application-owned gateway. Credential-bearing ports are crate-private.
pub mod catalog;
pub mod choices;
pub mod destinations;
pub use choices::{AccountUseStatus, BindingApp};
pub(crate) mod calendar;
pub mod discovery;
pub mod dispatch;
pub(crate) mod execute;
pub(crate) mod preparation;
pub(crate) mod sheets;
pub use discovery::*;
pub mod execution;
pub mod gateway;
pub mod manifests;
pub mod operation;
pub(crate) mod private;
pub(crate) mod registry;
pub(crate) mod screening;
pub mod spec_import;
pub mod wire;
pub use dispatch::{BusinessDispatch, PreparedBusinessCall};
pub use execution::*;
pub use gateway::*;
pub use operation::{OperationTarget, PreDispatchFailure};

#[cfg(test)]
mod tests;
pub use registry::{AppDefinition, AuthConfig, AuthProvider};
pub(crate) mod lifecycle;
pub mod management;
pub(crate) mod unavailable;

impl From<crate::domain::integrations::IntegrationError> for crate::app_error::AppError {
    fn from(error: crate::domain::integrations::IntegrationError) -> Self {
        use crate::domain::integrations::IntegrationError as E;
        match error {
            E::NotFound => Self::NotFound("Vault account not found".into()),
            E::Denied => Self::Forbidden("Vault access denied".into()),
            E::Conflict => {
                Self::Conflict("Vault account changed; reload before trying again".into())
            }
            E::Invalid => Self::BadRequest("Invalid vault input".into()),
            E::Limit => Self::BadRequest("Vault limit reached".into()),
            E::Unavailable => Self::ServiceUnavailable("Integration feature unavailable".into()),
            E::Credential => Self::ServiceUnavailable("Vault credential unavailable".into()),
            E::Storage => Self::ServiceUnavailable("Vault storage unavailable".into()),
            E::UpstreamHttp { status, .. } => {
                Self::ServiceUnavailable(format!("Integration upstream returned HTTP {status}"))
            }
            E::Authentication => Self::McpAuthentication,
            E::InteractionRequired => Self::McpInteractionRequired,
            E::QuotaExceeded => Self::McpQuotaExceeded,
        }
    }
}

pub(crate) mod grants;

pub(crate) mod connect;

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Private credential resolution is consumed by authenticated business transports in phase06"
    )
)]
pub(crate) mod renewal;
