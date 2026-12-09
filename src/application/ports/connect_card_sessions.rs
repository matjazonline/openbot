//! Connect-card sessions: the consent context a person returns to after an OAuth redirect.
use crate::app_error::AppResult;
use async_trait::async_trait;
use uuid::Uuid;

/// How long a session stays open after the consent page was last shown.
pub const CONNECT_CARD_SESSION_MINUTES: i32 = 30;
/// The most sessions one person may hold open at once; past it, opening another is refused.
pub const MAX_OPEN_CONNECT_CARD_SESSIONS: i64 = 64;

/// The consent context the page was opened with; a session reopens the page with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectCardSession {
    pub company_id: Uuid,
    pub app_id: String,
    pub destination: String,
    pub proposal_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub correlation: Option<String>,
}

#[async_trait]
pub trait ConnectCardSessions: Send + Sync {
    /// The person's open session for this consent context, opened if there is none. Showing
    /// the same consent page again returns the same session and renews its expiry, so a page
    /// view writes at most one row per context (finding 02 #12).
    async fn open(&self, user: Uuid, session: &ConnectCardSession) -> AppResult<Uuid>;
    /// The person's own unexpired session.
    async fn get(&self, user: Uuid, id: Uuid) -> AppResult<Option<ConnectCardSession>>;
}
