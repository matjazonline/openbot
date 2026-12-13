//! Customer records: profiles, identifiers, tags and do-not-contact entries.
//! Pure validation, normalization and wire types; SQL and HTTP live in adapters.
pub mod activities;
pub mod enrollments;
pub mod outreach;
pub mod profiles;
pub mod reports;
pub mod segments;

use super::identity::Failure;
use uuid::Uuid;

/// The HTTP class of a specific refusal. Codes are stable wire identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Invalid,
    Conflict,
    NotFound,
    Forbidden,
    /// 503: retryable class; `query_timeout` says repeating the same read will not help.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Failure(Failure),
    Rejected {
        status: Status,
        code: &'static str,
    },
    /// The submitted identifiers belong to more than one existing profile.
    IdentifierConflict(Vec<Uuid>),
}
impl From<Failure> for Error {
    fn from(value: Failure) -> Self {
        Self::Failure(value)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

pub fn invalid(code: &'static str) -> Error {
    Error::Rejected {
        status: Status::Invalid,
        code,
    }
}
pub fn conflict(code: &'static str) -> Error {
    Error::Rejected {
        status: Status::Conflict,
        code,
    }
}
