//! Connected-account contracts. No host, persistence, or transport dependencies.
pub mod account;
pub mod authority;
pub mod ids;
pub use account::*;
pub use ids::*;

pub const MAX_CREDENTIAL_BYTES: usize = 16 * 1024;
pub const MAX_METADATA_BYTES: usize = 4096;
pub const MAX_SCOPES: usize = 64;
pub const MAX_ACCOUNTS: usize = 128;
pub const MAX_GRANTS: usize = 128;
pub const MAX_PAGE_SIZE: usize = 50;
pub const MAX_VERIFIED_SPREADSHEETS_PER_ACCOUNT: usize = 256;
pub const MAX_VERIFY_SPREADSHEETS_PER_REQUEST: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IntegrationError {
    #[error("Invalid integration value")]
    Invalid,
    #[error("Integration resource not found")]
    NotFound,
    #[error("Integration authority denied")]
    Denied,
    #[error("Integration revision conflict")]
    Conflict,
    #[error("Integration limit reached")]
    Limit,
    #[error("Integration method is unavailable")]
    Unavailable,
    #[error("Integration storage unavailable")]
    Storage,
    #[error("Integration credential unavailable")]
    Credential,
    #[error("Integration provider rejected the credential")]
    Authentication,
    #[error("Integration operation requires interactive confirmation")]
    InteractionRequired,
    #[error("Integration provider quota exceeded")]
    QuotaExceeded,
    #[error("Integration upstream HTTP status {status}")]
    UpstreamHttp {
        status: u16,
        retry_after_secs: Option<u64>,
    },
}
pub type IntegrationResult<T> = Result<T, IntegrationError>;
