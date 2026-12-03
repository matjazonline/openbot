use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

/// Continuation data is never authority: every page still resolves current visibility.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceCursor {
    scope: String,
    position: CursorPosition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CursorPosition {
    Attention {
        cursor: String,
    },
    Department {
        id: Uuid,
    },
    Roster(RosterPosition),
    Work {
        at: DateTime<Utc>,
        id: Uuid,
    },
    Activity {
        at: DateTime<Utc>,
        run: Uuid,
        sequence: i64,
    },
}

impl WorkspaceCursor {
    pub fn token(&self) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).expect("cursor serialization"))
    }
    pub fn encode(scope: &str, position: CursorPosition) -> String {
        URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&Self {
                scope: scope.into(),
                position,
            })
            .expect("cursor serialization"),
        )
    }
    pub fn parse(token: &str) -> AppResult<Self> {
        if token.len() > 2048 {
            return Err(invalid_cursor());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|_| invalid_cursor())?;
        let value: Self = serde_json::from_slice(&bytes).map_err(|_| invalid_cursor())?;
        if value.scope.len() != 64 {
            return Err(invalid_cursor());
        }
        if matches!(&value.position, CursorPosition::Roster(position) if position.name.len() > 1024)
        {
            return Err(invalid_cursor());
        }
        Ok(value)
    }
    pub fn position(&self, scope: &str) -> AppResult<&CursorPosition> {
        if self.scope != scope {
            return Err(invalid_cursor());
        }
        Ok(&self.position)
    }
}

pub fn invalid_cursor() -> AppError {
    AppError::BadRequest(
        "This page cursor is invalid for the current view. Start from the first page.".into(),
    )
}

impl WorkspaceScope {
    pub fn cursor_scope(&self, resource: &str) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!(
                "{}:{}:{}:{resource}",
                self.company(),
                self.principal().as_uuid(),
                self.window().as_str()
            ))
        )
    }
}
