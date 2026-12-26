//! First-party Google MCP transport and tool policy.
//! https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server
//! https://developers.google.com/workspace/gmail/api/reference/mcp
//! https://developers.google.com/workspace/calendar/api/v3/reference/mcp
use super::*;

pub(crate) const GOOGLE_MCP_PREFIX: &str = "GOOGLE_MCP";
pub(crate) const GMAIL_MCP_ENDPOINT: &str = "https://gmailmcp.googleapis.com/mcp/v1self";
pub(crate) const CALENDAR_MCP_ENDPOINT: &str = "https://calendarmcp.googleapis.com/mcp/v1self";
pub(crate) const SHEETS_MCP_ENDPOINT: &str = "https://sheetsmcp.googleapis.com/mcp/v1self";
pub(crate) const GOOGLE_USERINFO_ENDPOINT: &str =
    "https://openidconnect.googleapis.com/v1/userinfo";
pub(crate) const GOOGLE_MCP_ARGUMENT_POLICY_VERSION: u8 = 2;

pub(crate) const GMAIL_SEARCH_QUERY_MAX_SCALARS: usize = 256;

pub(crate) struct GmailSearchArguments<'a> {
    query: &'a str,
    page_token: Option<&'a str>,
}

impl<'a> GmailSearchArguments<'a> {
    pub(crate) fn new(query: &'a str, page_token: Option<&'a str>) -> IntegrationResult<Self> {
        if query.trim().is_empty()
            || query.chars().count() > GMAIL_SEARCH_QUERY_MAX_SCALARS
            || page_token.is_some_and(|token| token.trim().is_empty() || token.len() > 4096)
        {
            return Err(IntegrationError::Denied);
        }
        Ok(Self { query, page_token })
    }

    pub(crate) fn wire(&self) -> Value {
        let mut arguments = serde_json::json!({
            "query": self.query,
            "pageSize": 10,
            "includeTrash": false,
            "view": "THREAD_VIEW_MINIMAL"
        });
        if let Some(token) = self.page_token {
            arguments["pageToken"] = Value::String(token.to_owned());
        }
        arguments
    }

    fn validate(arguments: &'a Value) -> IntegrationResult<()> {
        let query = arguments["query"]
            .as_str()
            .ok_or(IntegrationError::Denied)?;
        let page_token = match arguments.get("pageToken") {
            Some(token) => Some(token.as_str().ok_or(IntegrationError::Denied)?),
            None => None,
        };
        if Self::new(query, page_token)?.wire() != *arguments {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }
}

pub(crate) fn reply_subject(mut subject: &str) -> String {
    subject = subject.trim();
    while let Some((prefix, remaining)) = subject.split_once(':') {
        if !prefix.trim_end().eq_ignore_ascii_case("re") {
            break;
        }
        subject = remaining.trim_start();
    }
    format!("Re: {subject}")
}

pub(crate) fn is_google_mcp(endpoint: &str) -> bool {
    matches!(
        endpoint,
        GMAIL_MCP_ENDPOINT | CALENDAR_MCP_ENDPOINT | SHEETS_MCP_ENDPOINT
    )
}

pub(crate) fn is_google_mcp_app(app: &AppId) -> bool {
    matches!(
        app.as_str(),
        "gmail_mcp-read_only"
            | "gmail_mcp-reply_draft"
            | "calendar_mcp-read_only"
            | "calendar_mcp-create_event"
            | "sheets_mcp"
    )
}

pub(crate) fn is_sheets_mcp_app(app: &AppId) -> bool {
    app.as_str() == "sheets_mcp"
}

/// These hosts serve the first-party Google MCP products. Reserve the host so aliases
/// cannot opt out by changing the port, path, case or terminal DNS dot.
pub(crate) fn reserved_google_mcp(raw: &str) -> bool {
    url::Url::parse(raw)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_end_matches('.').to_owned())
        })
        .is_some_and(|host| {
            matches!(
                host.as_str(),
                "gmailmcp.googleapis.com"
                    | "calendarmcp.googleapis.com"
                    | "sheetsmcp.googleapis.com"
            )
        })
}

/// A plain Google mailbox address for participant equality. Keep local-part case.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct GoogleMailboxAddress(String);

impl GoogleMailboxAddress {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn parse(address: &str) -> IntegrationResult<Self> {
        let (local, domain) = address
            .split_once('@')
            .ok_or(IntegrationError::Credential)?;
        if address.len() > 254
            || local.len() > 64
            || !domain
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
            || local.split('.').any(|part| {
                part.is_empty()
                    || !part.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&byte)
                    })
            })
        {
            return Err(IntegrationError::Credential);
        }
        let url::Host::Domain(domain) =
            url::Host::parse(domain).map_err(|_| IntegrationError::Credential)?
        else {
            return Err(IntegrationError::Credential);
        };
        if !domain.contains('.')
            || domain.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            })
        {
            return Err(IntegrationError::Credential);
        }
        Ok(Self(format!("{local}@{domain}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GoogleMcpTool {
    SearchThreads,
    GetThread,
    GetMessage,
    CreateDraft,
    ListEvents,
    GetEvent,
    SuggestTime,
    CreateEvent,
    GetSpreadsheet,
    GetValues,
    AppendValues,
    UpdateValues,
}

impl GoogleMcpTool {
    pub(crate) fn for_app(app: &AppId, name: &str) -> IntegrationResult<Self> {
        use GoogleMcpTool::*;
        match (app.as_str(), name) {
            ("gmail_mcp-read_only" | "gmail_mcp-reply_draft", "search_threads") => {
                Ok(SearchThreads)
            }
            ("gmail_mcp-read_only" | "gmail_mcp-reply_draft", "get_thread") => Ok(GetThread),
            ("gmail_mcp-read_only" | "gmail_mcp-reply_draft", "get_message") => Ok(GetMessage),
            ("gmail_mcp-reply_draft", "create_draft") => Ok(CreateDraft),
            ("calendar_mcp-read_only" | "calendar_mcp-create_event", "list_events") => {
                Ok(ListEvents)
            }
            ("calendar_mcp-read_only" | "calendar_mcp-create_event", "get_event") => Ok(GetEvent),
            ("calendar_mcp-read_only" | "calendar_mcp-create_event", "suggest_time") => {
                Ok(SuggestTime)
            }
            ("calendar_mcp-create_event", "create_event") => Ok(CreateEvent),
            ("sheets_mcp", "get_spreadsheet") => Ok(GetSpreadsheet),
            ("sheets_mcp", "get_values") => Ok(GetValues),
            ("sheets_mcp", "append_values") => Ok(AppendValues),
            ("sheets_mcp", "update_values") => Ok(UpdateValues),
            _ => Err(IntegrationError::Denied),
        }
    }

    pub(crate) fn permits_approval(self, approval: bool) -> bool {
        matches!(
            self,
            Self::CreateDraft | Self::AppendValues | Self::UpdateValues
        ) || approval == self.approval_required()
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::SearchThreads => "search_threads",
            Self::GetThread => "get_thread",
            Self::GetMessage => "get_message",
            Self::CreateDraft => "create_draft",
            Self::ListEvents => "list_events",
            Self::GetEvent => "get_event",
            Self::SuggestTime => "suggest_time",
            Self::CreateEvent => "create_event",
            Self::GetSpreadsheet => "get_spreadsheet",
            Self::GetValues => "get_values",
            Self::AppendValues => "append_values",
            Self::UpdateValues => "update_values",
        }
    }

    pub(crate) fn capability(self) -> &'static str {
        match self {
            Self::CreateDraft => "gmail.draft",
            Self::SearchThreads | Self::GetThread | Self::GetMessage => "gmail.read",
            Self::ListEvents | Self::GetEvent | Self::SuggestTime => "calendar.read",
            Self::CreateEvent => "calendar.create",
            Self::GetSpreadsheet | Self::GetValues => "sheets.read",
            Self::AppendValues | Self::UpdateValues => "sheets.write",
        }
    }

    pub(crate) fn endpoint(self) -> &'static str {
        match self {
            Self::SearchThreads | Self::GetThread | Self::GetMessage | Self::CreateDraft => {
                GMAIL_MCP_ENDPOINT
            }
            Self::ListEvents | Self::GetEvent | Self::SuggestTime | Self::CreateEvent => {
                CALENDAR_MCP_ENDPOINT
            }
            Self::GetSpreadsheet | Self::GetValues | Self::AppendValues | Self::UpdateValues => {
                SHEETS_MCP_ENDPOINT
            }
        }
    }

    pub(crate) fn read_only(self) -> bool {
        !matches!(
            self,
            Self::CreateDraft | Self::CreateEvent | Self::AppendValues | Self::UpdateValues
        )
    }

    pub(crate) fn approval_required(self) -> bool {
        !self.read_only()
    }
    pub(crate) fn validate_arguments(self, arguments: &Value) -> IntegrationResult<()> {
        if matches!(
            self,
            Self::ListEvents | Self::GetEvent | Self::SuggestTime | Self::CreateEvent
        ) {
            return crate::application::integrations::calendar::validate_arguments(self, arguments);
        }
        if matches!(
            self,
            Self::GetSpreadsheet | Self::GetValues | Self::AppendValues | Self::UpdateValues
        ) {
            return crate::application::integrations::sheets::validate_arguments(self, arguments);
        }
        if self == Self::SearchThreads {
            return GmailSearchArguments::validate(arguments);
        }
        let arguments = arguments.as_object().ok_or(IntegrationError::Denied)?;
        let text = |value: &Value, max: usize| {
            value
                .as_str()
                .is_some_and(|text| !text.trim().is_empty() && text.len() <= max)
        };
        let identifier = |value: &Value| {
            text(value, 128)
                && value.as_str().is_some_and(|id| {
                    id.bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
        };
        let valid = match self {
            Self::GetThread | Self::GetMessage => {
                let (id, format) = if self == Self::GetThread {
                    ("threadId", "MINIMAL")
                } else {
                    ("messageId", "PLAIN_TEXT")
                };
                arguments.len() == 2
                    && arguments.get(id).is_some_and(identifier)
                    && arguments.get("messageFormat").and_then(Value::as_str) == Some(format)
            }
            Self::CreateDraft => {
                let plain_address = |value: &Value| {
                    value
                        .as_str()
                        .is_some_and(|address| GoogleMailboxAddress::parse(address).is_ok())
                };
                arguments.len() == 4
                    && arguments.get("replyToMessageId").is_some_and(identifier)
                    && arguments
                        .get("to")
                        .and_then(Value::as_array)
                        .is_some_and(|to| to.len() == 1 && plain_address(&to[0]))
                    && arguments.get("subject").is_some_and(|value| {
                        value.as_str().is_some_and(|subject| {
                            subject.len() <= 1024
                                && subject == reply_subject(subject)
                                && !subject.chars().any(char::is_control)
                        })
                    })
                    && arguments.get("body").is_some_and(|value| text(value, 4096))
            }
            Self::SearchThreads
            | Self::ListEvents
            | Self::GetEvent
            | Self::SuggestTime
            | Self::CreateEvent
            | Self::GetSpreadsheet
            | Self::GetValues
            | Self::AppendValues
            | Self::UpdateValues => false,
        };
        if !valid {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GoogleMcpManifest {
    endpoint: String,
    pub(crate) tools: Vec<GoogleMcpTool>,
}

impl GoogleMcpManifest {
    pub(crate) fn endpoint(&self) -> IntegrationResult<crate::domain::entities::mcp::McpEndpoint> {
        // Compare code-owned raw URLs before the generic endpoint type normalizes aliases.
        if !is_google_mcp(&self.endpoint) {
            return Err(IntegrationError::Invalid);
        }
        crate::domain::entities::mcp::McpEndpoint::try_from(self.endpoint.clone())
            .map_err(|_| IntegrationError::Invalid)
    }

    fn validate_app_tool(app: &str, tool: GoogleMcpTool) -> IntegrationResult<()> {
        GoogleMcpTool::for_app(&AppId::parse(app)?, tool.name()).map(|_| ())
    }

    pub(super) fn validate(&self, manifest: &ConnectorManifest) -> IntegrationResult<()> {
        self.endpoint()?;
        let app_id = manifest.id.as_str();
        let correct_product = match self.endpoint.as_str() {
            GMAIL_MCP_ENDPOINT => matches!(
                app_id,
                "gmail_mcp" | "gmail_mcp-read_only" | "gmail_mcp-reply_draft"
            ),
            CALENDAR_MCP_ENDPOINT => {
                self.validate_calendar_bundle(manifest)?;
                true
            }
            SHEETS_MCP_ENDPOINT => {
                self.validate_sheets_bundle(manifest)?;
                true
            }
            _ => false,
        };
        if self.endpoint == GMAIL_MCP_ENDPOINT {
            self.validate_gmail_bundle(manifest)?;
        }
        let oauth = manifest.oauth.as_ref().ok_or(IntegrationError::Invalid)?;
        if !correct_product
            || self.tools.is_empty()
            || self.tools.iter().collect::<BTreeSet<_>>().len() != self.tools.len()
            || is_google_mcp_app(&AppId::parse(&manifest.id)?)
                && self
                    .tools
                    .iter()
                    .any(|tool| Self::validate_app_tool(&manifest.id, *tool).is_err())
            || self.tools.iter().any(|tool| {
                !manifest
                    .capabilities
                    .iter()
                    .any(|cap| cap == tool.capability())
            })
            || manifest
                .capabilities
                .iter()
                .any(|cap| !self.tools.iter().any(|tool| cap == tool.capability()))
            || oauth.env_prefix != GOOGLE_MCP_PREFIX
            || oauth.provider_id != "google"
            || oauth.config_id != manifest.id
            || oauth.credential_schema != "google-v1"
            || oauth.authorize_url != "https://accounts.google.com/o/oauth2/v2/auth"
            || oauth.token_url != "https://oauth2.googleapis.com/token"
            || oauth.revoke_url.as_deref() != Some("https://oauth2.googleapis.com/revoke")
            || oauth.identity_endpoint.as_deref() != Some(GOOGLE_USERINFO_ENDPOINT)
            || oauth.identity_extractor != IdentityExtractor::OidcEmailVerified
            || oauth.default_scopes != ["openid", "email"]
            || !oauth.granted_scope_prefixes.is_empty()
            || !oauth.scope_aliases.is_empty()
            || oauth.scope_delimiter != " "
            || !oauth.pkce_required
            || !oauth.require_refresh_token
            || oauth.refresh_policy != OAuthRefreshPolicy::Reusable
            || oauth.token_auth_method != OAuthTokenAuthMethod::BodyParams
            || oauth.extra_auth_params.len() != 2
            || oauth
                .extra_auth_params
                .get("access_type")
                .is_none_or(|value| value != "offline")
            || oauth
                .extra_auth_params
                .get("prompt")
                .is_none_or(|value| value != "consent")
        {
            return Err(IntegrationError::Invalid);
        }
        let scheduling = manifest
            .capabilities
            .iter()
            .any(|cap| cap == "calendar.create");
        for capability in &manifest.capabilities {
            let expected: &[&str] = match (self.endpoint.as_str(), capability.as_str()) {
                (GMAIL_MCP_ENDPOINT, "gmail.read") => {
                    &["https://www.googleapis.com/auth/gmail.messages.readonly"]
                }
                (GMAIL_MCP_ENDPOINT, "gmail.draft") => {
                    &["https://www.googleapis.com/auth/gmail.drafts.create"]
                }
                (CALENDAR_MCP_ENDPOINT, "calendar.read") if !scheduling => &[
                    "https://www.googleapis.com/auth/calendar.events.readonly",
                    "https://www.googleapis.com/auth/calendar.events.freebusy",
                ],
                (CALENDAR_MCP_ENDPOINT, "calendar.read" | "calendar.create") => {
                    &["https://www.googleapis.com/auth/calendar.events"]
                }
                (SHEETS_MCP_ENDPOINT, "sheets.read" | "sheets.write") => {
                    &["https://www.googleapis.com/auth/drive.file"]
                }
                _ => return Err(IntegrationError::Invalid),
            };
            if oauth
                .capability_scopes
                .get(capability)
                .is_none_or(|scopes| scopes != expected)
            {
                return Err(IntegrationError::Invalid);
            }
        }
        Ok(())
    }

    fn validate_gmail_bundle(&self, manifest: &ConnectorManifest) -> IntegrationResult<()> {
        let read = vec!["gmail.read".to_owned()];
        let draft = vec!["gmail.read".to_owned(), "gmail.draft".to_owned()];
        let mut tools = vec![
            GoogleMcpTool::SearchThreads,
            GoogleMcpTool::GetThread,
            GoogleMcpTool::GetMessage,
        ];
        let valid = match manifest.id.as_str() {
            "gmail_mcp" => {
                tools.push(GoogleMcpTool::CreateDraft);
                manifest.capabilities == draft
                    && manifest.capability_bundles
                        == BTreeMap::from([
                            ("read_only".to_owned(), read),
                            ("reply_draft".to_owned(), draft),
                        ])
            }
            "gmail_mcp-read_only" => {
                manifest.capabilities == read && manifest.capability_bundles.is_empty()
            }
            "gmail_mcp-reply_draft" => {
                tools.push(GoogleMcpTool::CreateDraft);
                manifest.capabilities == draft && manifest.capability_bundles.is_empty()
            }
            _ => false,
        };
        if !valid
            || self.tools.iter().copied().collect::<BTreeSet<_>>() != tools.into_iter().collect()
        {
            return Err(IntegrationError::Invalid);
        }
        Ok(())
    }

    fn validate_calendar_bundle(&self, manifest: &ConnectorManifest) -> IntegrationResult<()> {
        use GoogleMcpTool::*;
        let mut tools = BTreeSet::from([ListEvents, GetEvent, SuggestTime]);
        let capabilities = match manifest.id.as_str() {
            "calendar_mcp-read_only" => &["calendar.read"][..],
            "calendar_mcp-create_event" => {
                tools.insert(CreateEvent);
                &["calendar.read", "calendar.create"][..]
            }
            _ => return Err(IntegrationError::Invalid),
        };
        if manifest.capabilities != capabilities
            || !manifest.capability_bundles.is_empty()
            || self.tools.iter().copied().collect::<BTreeSet<_>>() != tools
        {
            return Err(IntegrationError::Invalid);
        }
        Ok(())
    }

    fn validate_sheets_bundle(&self, manifest: &ConnectorManifest) -> IntegrationResult<()> {
        use GoogleMcpTool::*;
        let tools = BTreeSet::from([GetSpreadsheet, GetValues, AppendValues, UpdateValues]);
        if manifest.id != "sheets_mcp"
            || manifest.capabilities != ["sheets.read", "sheets.write"]
            || !manifest.capability_bundles.is_empty()
            || self.tools.iter().copied().collect::<BTreeSet<_>>() != tools
        {
            return Err(IntegrationError::Invalid);
        }
        Ok(())
    }

    pub(crate) fn tool(&self, name: &str) -> IntegrationResult<GoogleMcpTool> {
        self.tools
            .iter()
            .copied()
            .find(|tool| tool.name() == name)
            .ok_or(IntegrationError::Denied)
    }
}
