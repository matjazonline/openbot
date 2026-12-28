use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::{Host, Url};
use uuid::Uuid;

use super::{access_level::AccessLevel, transport::uuid_id};
use crate::domain::workflow::CompanyId;

uuid_id!(MeetingSessionId);
uuid_id!(MeetingProviderAccountId);
uuid_id!(MeetingRequestId);
uuid_id!(MeetingReceiptId);
uuid_id!(MeetingJobId);
uuid_id!(MeetingManifestId);

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingPlatform {
    Zoom,
    GoogleMeet,
    MicrosoftTeams,
}

impl MeetingPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zoom => "zoom",
            Self::GoogleMeet => "google_meet",
            Self::MicrosoftTeams => "microsoft_teams",
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingSource {
    RemoteBot,
    InPerson,
}

impl MeetingSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RemoteBot => "remote_bot",
            Self::InPerson => "in_person",
        }
    }

    pub const fn initial_status(self) -> MeetingSessionStatus {
        match self {
            Self::RemoteBot => MeetingSessionStatus::Scheduled,
            Self::InPerson => MeetingSessionStatus::Recording,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingSessionStatus {
    Scheduled,
    Dispatching,
    WaitingRoom,
    InCall,
    Recording,
    Transcribing,
    Completed,
    DeniedPermission,
    Cancelled,
    Failed,
    Deleted,
}

impl MeetingSessionStatus {
    pub const ALL: [Self; 11] = [
        Self::Scheduled,
        Self::Dispatching,
        Self::WaitingRoom,
        Self::InCall,
        Self::Recording,
        Self::Transcribing,
        Self::Completed,
        Self::DeniedPermission,
        Self::Cancelled,
        Self::Failed,
        Self::Deleted,
    ];

    pub fn from_code(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == value)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Dispatching => "dispatching",
            Self::WaitingRoom => "waiting_room",
            Self::InCall => "in_call",
            Self::Recording => "recording",
            Self::Transcribing => "transcribing",
            Self::Completed => "completed",
            Self::DeniedPermission => "denied_permission",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
            Self::Deleted => "deleted",
        }
    }

    pub const fn terminal(self) -> bool {
        matches!(
            self,
            Self::Completed
                | Self::DeniedPermission
                | Self::Cancelled
                | Self::Failed
                | Self::Deleted
        )
    }

    pub const fn for_source(self, source: MeetingSource) -> bool {
        use MeetingSource::*;
        matches!(
            (self, source),
            (
                Self::Scheduled
                    | Self::Dispatching
                    | Self::WaitingRoom
                    | Self::InCall
                    | Self::DeniedPermission,
                RemoteBot
            ) | (Self::Recording, InPerson)
                | (
                    Self::Transcribing
                        | Self::Completed
                        | Self::Cancelled
                        | Self::Failed
                        | Self::Deleted,
                    _
                )
        )
    }

    /// The graph for ordinary progress. Deletion uses an independent fence and finalizer.
    pub const fn allows(self, next: Self, source: MeetingSource) -> bool {
        use MeetingSessionStatus::*;
        if !self.for_source(source) || !next.for_source(source) || self.terminal() {
            return false;
        }
        matches!(
            (self, next),
            (Scheduled, Dispatching)
                | (
                    Dispatching,
                    WaitingRoom | InCall | Transcribing | DeniedPermission
                )
                | (WaitingRoom, InCall | Transcribing | DeniedPermission)
                | (InCall, Transcribing | DeniedPermission)
                | (Recording, Transcribing)
                | (Transcribing, Completed)
                | (_, Cancelled | Failed)
        )
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ScopedMeeting {
    pub company: CompanyId,
    pub session: MeetingSessionId,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum MeetingVisibility {
    PrivateRequester,
    ChannelShared {
        channel_id: Uuid,
        thread_id: Option<Uuid>,
    },
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct MeetingConsent {
    pub confirmed_at: DateTime<Utc>,
    pub user_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct MeetingSession {
    pub id: ScopedMeeting,
    pub source: MeetingSource,
    pub status: MeetingSessionStatus,
    pub visibility: MeetingVisibility,
    pub access_level: AccessLevel,
    pub consent: Option<MeetingConsent>,
    pub generation: i64,
    pub deletion_requested_at: Option<DateTime<Utc>>,
}

/// Invite URLs contain access credentials. Only the provider request and credential vault
/// need the full value.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingJoinUrl {
    platform: MeetingPlatform,
    url: Url,
}

impl fmt::Debug for MeetingJoinUrl {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("MeetingJoinUrl")
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Use a supported HTTPS meeting invite link")]
pub struct InvalidMeetingUrl;

impl MeetingJoinUrl {
    pub fn parse(raw: &str) -> Result<Self, InvalidMeetingUrl> {
        let path = raw_target_path(raw).ok_or(InvalidMeetingUrl)?;
        let mut url = Url::parse(raw).map_err(|_| InvalidMeetingUrl)?;
        let Some(Host::Domain(host)) = url.host() else {
            return Err(InvalidMeetingUrl);
        };
        if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
            return Err(InvalidMeetingUrl);
        }
        let (platform, sensitive) = platform_and_params(host, path).ok_or(InvalidMeetingUrl)?;
        let mut keep = Vec::new();
        for (key, value) in url.query_pairs() {
            if sensitive.contains(&key.as_ref()) {
                if value.is_empty()
                    || value.contains('\u{fffd}')
                    || value.chars().any(char::is_control)
                    || keep.iter().any(|(saved, _)| saved == &key)
                {
                    return Err(InvalidMeetingUrl);
                }
                keep.push((key.into_owned(), value.into_owned()));
            }
        }
        url.set_query(None);
        if !keep.is_empty() {
            url.query_pairs_mut().extend_pairs(keep);
        }
        Ok(Self { platform, url })
    }

    pub const fn platform(&self) -> MeetingPlatform {
        self.platform
    }

    pub fn provider_value(&self) -> &str {
        self.url.as_str()
    }
}

fn raw_target_path(raw: &str) -> Option<&str> {
    if raw.len() > 4096
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        || raw.contains(['\\', '#'])
        || !valid_escapes(raw)
    {
        return None;
    }
    let (scheme, address) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let (authority, path) = address.split_once('/')?;
    if authority.contains(['@', '?', '%']) {
        return None;
    }
    Some(path.split('?').next()?)
}

fn valid_escapes(raw: &str) -> bool {
    let chars = raw.as_bytes();
    chars.iter().enumerate().all(|(index, ch)| {
        *ch != b'%'
            || chars
                .get(index + 1..index + 3)
                .is_some_and(|escape| escape.iter().all(u8::is_ascii_hexdigit))
    })
}

fn platform_and_params(
    host: &str,
    path: &str,
) -> Option<(MeetingPlatform, &'static [&'static str])> {
    let mut parts = path.split('/');
    match (host, parts.next(), parts.next(), parts.next(), parts.next()) {
        (host, Some("j"), Some(id), None, None)
            if (host == "zoom.us" || zoom_subdomain(host)) && numeric_id(id) =>
        {
            Some((MeetingPlatform::Zoom, &["pwd"]))
        }
        ("meet.google.com", Some(code), None, None, None) if meets_code(code) => {
            Some((MeetingPlatform::GoogleMeet, &[]))
        }
        ("teams.microsoft.com", Some("l"), Some("meetup-join"), Some(id), Some(message))
            if parts.next().is_none() && teams_component(id) && teams_component(message) =>
        {
            Some((MeetingPlatform::MicrosoftTeams, &["context"]))
        }
        ("teams.microsoft.com" | "teams.live.com", Some("meet"), Some(id), None, None)
            if numeric_id(id) =>
        {
            Some((MeetingPlatform::MicrosoftTeams, &["p"]))
        }
        _ => None,
    }
}

fn zoom_subdomain(host: &str) -> bool {
    host.strip_suffix(".zoom.us").is_some_and(|prefix| {
        prefix.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
        })
    })
}

fn numeric_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|ch| ch.is_ascii_digit())
}

fn meets_code(code: &str) -> bool {
    code.len() == 12
        && code.bytes().enumerate().all(|(index, ch)| {
            if matches!(index, 3 | 8) {
                ch == b'-'
            } else {
                ch.is_ascii_lowercase()
            }
        })
}

fn teams_component(raw: &str) -> bool {
    let mut bytes = raw.bytes();
    let mut decoded = Vec::with_capacity(raw.len());
    while let Some(ch) = bytes.next() {
        let ch = if ch == b'%' {
            let digit = |byte: u8| char::from(byte).to_digit(16).unwrap_or_default() as u8;
            let (Some(high), Some(low)) = (bytes.next(), bytes.next()) else {
                return false;
            };
            16 * digit(high) + digit(low)
        } else {
            ch
        };
        if !(ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.' | b':' | b'@' | b'~')) {
            return false;
        }
        decoded.push(ch);
    }
    !decoded.is_empty() && decoded != b"." && decoded != b".."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_domain_and_schema_url_targets_and_redacted_round_trip() {
        let zoom = MeetingJoinUrl::parse("https://acme.zoom.us:443/j/123?utm=ad&pwd=secret%2Btest")
            .unwrap();
        assert_eq!(
            zoom.provider_value(),
            "https://acme.zoom.us/j/123?pwd=secret%2Btest"
        );
        assert!(!format!("{zoom:?}").contains("secret"));
        assert_eq!(MeetingJoinUrl::parse(zoom.provider_value()).unwrap(), zoom);
        let meet = MeetingJoinUrl::parse("https://meet.google.com/abc-defg-hij?utm=ad").unwrap();
        assert_eq!(
            meet.provider_value(),
            "https://meet.google.com/abc-defg-hij"
        );
        for teams in [
            "https://teams.microsoft.com/l/meetup-join/19%3ameeting_opaque%40thread.v2/0?context=%7B%7D",
            "https://teams.live.com/meet/123?p=abc",
        ] {
            assert_eq!(
                MeetingJoinUrl::parse(teams).unwrap().provider_value(),
                teams
            );
        }
        for bad in [
            "file:///j/123",
            "http://zoom.us/j/123",
            "https://localhost/j/123",
            "https://127.0.0.1/j/123",
            "https://zoom.us.example/j/123",
            "https://evilzoom.us/j/123",
            "https://zoom.us:444/j/123",
            "https://@zoom.us/j/123",
            "https://zoom.us/j/123#x",
            "https://zoom.us/j/123?pwd=%4",
            "https://zoom.us/j/123?pwd=abc&p%77d=def",
            "https://meet.google.com/xyz/abc-defg-hij",
            "https://teams.microsoft.com/l/meetup-join/%2e%2e/0",
            "https://teams.live.com/l/invite/abc",
        ] {
            assert!(MeetingJoinUrl::parse(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod state_matrix_tests {
    use super::{MeetingSessionStatus as Status, MeetingSource as Source};

    #[test]
    fn meeting_domain_and_schema_state_graph_is_monotone_and_source_specific() {
        for (source, initial, allowed) in [
            (
                Source::RemoteBot,
                Status::Scheduled,
                &[
                    (Status::Scheduled, Status::Dispatching),
                    (Status::Dispatching, Status::WaitingRoom),
                    (Status::Dispatching, Status::InCall),
                    (Status::Dispatching, Status::Transcribing),
                    (Status::WaitingRoom, Status::InCall),
                    (Status::WaitingRoom, Status::Transcribing),
                    (Status::InCall, Status::Transcribing),
                    (Status::Dispatching, Status::DeniedPermission),
                    (Status::WaitingRoom, Status::DeniedPermission),
                    (Status::InCall, Status::DeniedPermission),
                    (Status::Transcribing, Status::Completed),
                ][..],
            ),
            (
                Source::InPerson,
                Status::Recording,
                &[
                    (Status::Recording, Status::Transcribing),
                    (Status::Transcribing, Status::Completed),
                ][..],
            ),
        ] {
            assert_eq!(source.initial_status(), initial);
            for current in Status::ALL {
                for next in Status::ALL {
                    let exit = current.for_source(source)
                        && !current.terminal()
                        && matches!(next, Status::Cancelled | Status::Failed);
                    assert_eq!(
                        current.allows(next, source),
                        allowed.contains(&(current, next)) || exit,
                        "{source:?} {current:?} → {next:?}"
                    );
                }
            }
        }
    }
}
