//! Customer-record pages (plan 05C, gate B2 r2): server-rendered, read through the
//! same adapter functions as the JSON routes, so a page and the API agree by
//! construction. Every database read is its own transaction with its own tenant lock
//! and 2-second deadline; any failed read makes the whole page an error page, never
//! a partial set of numbers.
use super::{activities, enrollments, postgres, reports, segments};
use crate::{
    adapters::{
        catalog,
        html::escape,
        identity::http::session_token,
        management::Authorized,
        setup::http::{SetupHttp, uuid},
    },
    application::{
        analytics::midnight,
        catalog::{Resource as CatalogResource, automation_link_current},
        crm::{
            Error, Result, Status,
            profiles::{IdentifierKind, ProfileKind, ProfileQuery},
            reports::{AnalyticsQuery, FlowQuery},
        },
        identity::{CompanyId, Failure, Permission, TenantPrincipal},
        setup::{self, StoreId},
    },
};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use chrono::{Duration, NaiveDate, Utc};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

pub fn router() -> Router<SetupHttp> {
    Router::new()
        .route("/crm/profiles", get(profiles))
        .route("/crm/profiles/{id}", get(profile))
        .route("/crm/activity-types", get(types))
        .route("/crm/segments", get(segment_list))
        .route("/crm/segments/{id}", get(segment))
        .route("/crm/campaigns/{id}", get(campaign))
        .route("/crm/campaigns/{id}/flow", get(flow))
        .route("/crm/campaigns/{id}/flow/members", get(members))
        .route(
            "/assets/crm.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../../../assets/crm.js"),
                )
            }),
        )
        .route(
            "/assets/crm.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../../../assets/crm.css"),
                )
            }),
        )
}

/// The parts of a page request the handlers read (owned, so handler futures are `Send`).
struct Request {
    uri: Uri,
    headers: HeaderMap,
}

/// The query string as ordered pairs; a repeated field is refused.
fn pairs(request: &Request) -> Result<BTreeMap<String, String>> {
    let raw = request.uri.query().unwrap_or("");
    let list: Vec<(String, String)> =
        serde_urlencoded::from_str(raw).map_err(|_| Error::Failure(Failure::Invalid))?;
    let mut map = BTreeMap::new();
    for (k, v) in list {
        if map.insert(k, v).is_some() {
            return Err(Error::Failure(Failure::Invalid));
        }
    }
    Ok(map)
}

fn path_uuid(request: &Request, index: usize) -> Result<Uuid> {
    let segment = request
        .uri
        .path()
        .split('/')
        .nth(index)
        .ok_or(Error::Failure(Failure::NotFound))?;
    Uuid::parse_str(segment).map_err(|_| Error::Failure(Failure::NotFound))
}

fn opt_uuid(q: &BTreeMap<String, String>, key: &str) -> Result<Option<Uuid>> {
    match q.get(key).map(String::as_str) {
        None | Some("") => Ok(None),
        Some(v) => Ok(Some(uuid(v)?)),
    }
}

fn text(q: &BTreeMap<String, String>, key: &str) -> Option<String> {
    q.get(key).filter(|v| !v.is_empty()).cloned()
}

/// A signed-in reader of one company, with one of its stores chosen.
struct Page {
    principal: Authorized,
    company: CompanyId,
    store: StoreId,
    stores: Vec<(StoreId, String)>,
    q: BTreeMap<String, String>,
    _permit: crate::adapters::setup::admission::Permit,
}

impl Page {
    async fn open(state: &SetupHttp, request: &Request) -> Result<Self> {
        let token = session_token(&request.headers)?;
        let q = pairs(request)?;
        let company = CompanyId(uuid(q.get("company_id").map_or("", String::as_str))?);
        let p = state
            .identity
            .service
            .company(&token, company, Permission::Read)
            .await?;
        let permit = state.admission.enter(company)?;
        let listed = state
            .store
            .list(
                &p,
                setup::Resource::Stores,
                setup::ListQuery {
                    limit: Some(100),
                    cursor: None,
                    store_id: None,
                },
            )
            .await?;
        let stores: Vec<(StoreId, String)> = listed["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some((
                    StoreId(Uuid::parse_str(s["id"].as_str()?).ok()?),
                    s["name"].as_str().unwrap_or("").to_owned(),
                ))
            })
            .collect();
        let store = match opt_uuid(&q, "store_id")? {
            Some(id) => StoreId(id),
            None => stores
                .first()
                .map(|s| s.0)
                .ok_or(Error::Failure(Failure::NotFound))?,
        };
        if !stores.iter().any(|s| s.0 == store) {
            return Err(Error::Failure(Failure::NotFound));
        }
        Ok(Self {
            principal: Authorized::User(p),
            company,
            store,
            stores,
            q,
            _permit: permit,
        })
    }
    fn user(&self) -> &TenantPrincipal {
        match &self.principal {
            Authorized::User(p) => p,
            _ => unreachable!("pages are signed-in users only"),
        }
    }
    fn may_manage(&self) -> bool {
        self.user()
            .access
            .permissions
            .contains(&Permission::ManageLinks)
    }
    /// `company_id` and `store_id` for links.
    fn scope(&self) -> String {
        format!("company_id={}&store_id={}", self.company.0, self.store.0)
    }
    fn render(&self, state: &SetupHttp, path: &str, title: &str, body: &str) -> Response {
        let scope = self.scope();
        let mut stores = String::new();
        for (id, name) in &self.stores {
            stores += &format!(
                "<option value=\"{}\"{}>{}</option>",
                id.0,
                if *id == self.store { " selected" } else { "" },
                escape(name)
            );
        }
        let authority = &state.identity.config.openbot_origin;
        Html(format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title}</title><link rel=\"stylesheet\" href=\"/assets/app.css\"><link rel=\"stylesheet\" href=\"/assets/reports.css\"><link rel=\"stylesheet\" href=\"/assets/crm.css\"><script src=\"/assets/crm.js\" defer></script></head><body><a href=\"#main\">Skip to content</a><header><nav aria-label=\"Main\"><a href=\"/\">Choose company</a> <a href=\"/reports?company_id={company}\">Reports</a> <a href=\"/crm/profiles?{scope}\">Profiles</a> <a href=\"/crm/segments?{scope}\">Segments</a> <a href=\"/crm/activity-types?{scope}\">Activity types</a> <a href=\"{authority}ui/profile\" rel=\"noopener noreferrer\">Account in Openbot</a></nav><form method=\"get\" action=\"{path}\" class=\"crm-store\"><input type=\"hidden\" name=\"company_id\" value=\"{company}\"><label for=\"crm-store\">Store</label><select id=\"crm-store\" name=\"store_id\">{stores}</select><button type=\"submit\">Switch store</button></form></header><main id=\"main\" tabindex=\"-1\"><h1>{title}</h1><p>Company: {name}</p>{body}<p id=\"crm-status\" role=\"status\" aria-live=\"polite\"></p></main></body></html>",
            title = escape(title),
            company = self.company.0,
            path = escape(path),
            authority = escape(authority.as_str()),
            name = escape(&self.user().access.name),
        ))
        .into_response()
    }
}

/// Status, code and message of a failed read; a page names the read that failed.
fn failure(e: &Error) -> (StatusCode, String) {
    match e {
        Error::Rejected { status, code } => (
            match status {
                Status::Invalid => StatusCode::BAD_REQUEST,
                Status::Conflict => StatusCode::CONFLICT,
                Status::NotFound => StatusCode::NOT_FOUND,
                Status::Forbidden => StatusCode::FORBIDDEN,
                Status::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            },
            (*code).to_owned(),
        ),
        Error::Failure(f) => {
            let status = f.into_response().status();
            let code = match status {
                StatusCode::BAD_REQUEST => "invalid_request",
                StatusCode::UNAUTHORIZED => "unauthorized",
                StatusCode::FORBIDDEN => "forbidden",
                StatusCode::NOT_FOUND => "not_found",
                StatusCode::PAYLOAD_TOO_LARGE => "payload_too_large",
                StatusCode::TOO_MANY_REQUESTS => "rate_limited",
                _ => "unavailable",
            };
            (status, code.to_owned())
        }
        Error::IdentifierConflict(_) => (StatusCode::CONFLICT, "identifier_conflict".into()),
    }
}

fn error_page(what: &str, e: Error) -> Response {
    let (status, code) = failure(&e);
    let message = match (status, code.as_str()) {
        (_, "query_timeout") => format!(
            "{what} did not finish within the 2-second limit (query_timeout). Nothing on this page is shown, because a partial result would look complete. Narrow the period, the filters or the rule, then try again."
        ),
        (StatusCode::UNAUTHORIZED, _) => "Sign in again to view customer records.".into(),
        (StatusCode::FORBIDDEN, _) => "Your current permissions do not allow this page.".into(),
        (StatusCode::NOT_FOUND, _) => {
            "The selected company, store or record is not available.".into()
        }
        (StatusCode::BAD_REQUEST, _) => {
            format!("{what} was refused ({code}). Check the filters and dates.")
        }
        _ => format!("{what} is temporarily unavailable ({code}). Retry in a moment."),
    };
    crate::adapters::html::error(status, "Customer records unavailable", &message)
}

/// Runs one page handler, turning any failure into a whole-page error.
async fn respond<F>(what: &str, f: F) -> Response
where
    F: std::future::Future<Output = Result<Response>>,
{
    match f.await {
        Ok(r) => r,
        Err(e) => error_page(what, e),
    }
}

fn s(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => escape(s),
        other => escape(&other.to_string()),
    }
}

fn next_link(path: &str, page: &Page, extra: &str, cursor: &Value) -> String {
    match cursor.as_str() {
        Some(c) => format!(
            "<p><a href=\"{}?{}{}&amp;cursor={}\">Next page</a></p>",
            escape(path),
            page.scope(),
            extra,
            escape(&urlencode(c))
        ),
        None => String::new(),
    }
}

fn urlencode(v: &str) -> String {
    serde_urlencoded::to_string([("", v)])
        .unwrap_or_default()
        .trim_start_matches('=')
        .to_owned()
}

fn extra(fields: &[(&str, Option<String>)]) -> String {
    fields
        .iter()
        .filter_map(|(k, v)| {
            v.as_ref()
                .map(|v| format!("&amp;{}={}", k, escape(&urlencode(v))))
        })
        .collect()
}

// ---- Profiles ---------------------------------------------------------------

async fn profiles(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "The profile list",
        profiles_inner(state, Request { uri, headers }),
    )
    .await
}

async fn profiles_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let page = Page::open(&state, &request).await?;
    let q = &page.q;
    let tag = text(q, "tag");
    let identifier = text(q, "identifier");
    let identifier_kind = text(q, "identifier_kind");
    let segment = opt_uuid(q, "segment_id")?;
    let cursor = text(q, "cursor");
    let segment_list = segments::list(
        &state.store,
        &page.principal,
        segments::SegmentQuery {
            store_id: Some(page.store),
            limit: Some(100),
            cursor: None,
        },
    )
    .await?;
    let mut form = format!(
        "<form method=\"get\" action=\"/crm/profiles\" class=\"crm-filters\"><input type=\"hidden\" name=\"company_id\" value=\"{}\"><input type=\"hidden\" name=\"store_id\" value=\"{}\"><fieldset><legend>Find profiles</legend><label>Identifier<input name=\"identifier\" value=\"{}\"></label><label>Identifier kind<select name=\"identifier_kind\"><option value=\"\">Any</option>",
        page.company.0,
        page.store.0,
        escape(identifier.as_deref().unwrap_or(""))
    );
    for k in ["email", "phone", "domain", "external"] {
        form += &format!(
            "<option value=\"{k}\"{}>{k}</option>",
            if identifier_kind.as_deref() == Some(k) {
                " selected"
            } else {
                ""
            }
        );
    }
    form += &format!(
        "</select></label><label>Tag<input name=\"tag\" value=\"{}\"></label><label>Segment<select name=\"segment_id\"><option value=\"\">None</option>",
        escape(tag.as_deref().unwrap_or(""))
    );
    for item in segment_list["items"].as_array().into_iter().flatten() {
        let id = item["id"].as_str().unwrap_or("");
        form += &format!(
            "<option value=\"{}\"{}>{}</option>",
            escape(id),
            if segment.map(|s| s.to_string()).as_deref() == Some(id) {
                " selected"
            } else {
                ""
            },
            s(&item["name"])
        );
    }
    form += "</select></label><button type=\"submit\">Find profiles</button></fieldset></form>";
    // RA8: a segment is not combined with identifier or tag filters. The refusal is
    // a whole-page error, as every other failed read is.
    if segment.is_some() && (tag.is_some() || identifier.is_some()) {
        return Ok(crate::adapters::html::error(
            StatusCode::BAD_REQUEST,
            "Customer records unavailable",
            "A segment cannot be combined with an identifier or tag filter. Choose either the segment or the identifier and tag filters.",
        ));
    }
    let list = match segment {
        Some(id) => {
            segments::profiles(
                &state.store,
                &page.principal,
                id,
                segments::PageQuery {
                    limit: None,
                    cursor: cursor.clone(),
                },
            )
            .await?
        }
        None => {
            let kind = identifier_kind
                .as_deref()
                .map(|k| serde_json::from_value::<IdentifierKind>(json!(k)))
                .transpose()
                .map_err(|_| Error::Failure(Failure::Invalid))?;
            let profile_kind = text(q, "kind")
                .map(|k| serde_json::from_value::<ProfileKind>(json!(k)))
                .transpose()
                .map_err(|_| Error::Failure(Failure::Invalid))?;
            postgres::list(
                &state.store,
                &page.principal,
                ProfileQuery {
                    store_id: Some(page.store),
                    cursor: cursor.clone(),
                    tag: tag.clone(),
                    identifier: identifier.clone(),
                    identifier_kind: kind,
                    kind: profile_kind,
                    ..Default::default()
                },
            )
            .await?
        }
    };
    let items = list["items"].as_array().cloned().unwrap_or_default();
    let mut body = form;
    if items.is_empty() {
        body += "<p>No profiles match.</p>";
    } else {
        body += "<div class=\"report-scroll\"><table class=\"report-table\" id=\"crm-profiles\"><caption>Profiles</caption><thead><tr><th scope=\"col\">Name</th><th scope=\"col\">Kind</th><th scope=\"col\">Contact status</th><th scope=\"col\">Tags</th><th scope=\"col\">Identifiers</th></tr></thead><tbody>";
        for p in &items {
            let name = p["display_name"]
                .as_str()
                .filter(|n| !n.is_empty())
                .map(escape)
                .unwrap_or_else(|| "(no name)".into());
            let tags: Vec<String> = p["tags"].as_array().into_iter().flatten().map(s).collect();
            let ids: Vec<String> = p["identifiers"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|i| format!("{}: {}", s(&i["kind"]), s(&i["value"])))
                .collect();
            body += &format!(
                "<tr><th scope=\"row\"><a href=\"/crm/profiles/{}?{}\">{}</a></th><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                s(&p["id"]),
                page.scope(),
                name,
                s(&p["kind"]),
                s(&p["contact_status"]),
                tags.join(", "),
                ids.join("; ")
            );
        }
        body += "</tbody></table></div>";
    }
    body += &next_link(
        "/crm/profiles",
        &page,
        &extra(&[
            ("identifier", identifier),
            ("identifier_kind", identifier_kind),
            ("tag", tag),
            ("segment_id", segment.map(|s| s.to_string())),
        ]),
        &list["next_cursor"],
    );
    Ok(page.render(&state, "/crm/profiles", "Profiles", &body))
}

async fn profile(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "The profile",
        profile_inner(state, Request { uri, headers }),
    )
    .await
}

async fn profile_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let id = path_uuid(&request, 3)?;
    let page = Page::open(&state, &request).await?;
    let p = postgres::read(&state.store, &page.principal, id).await?;
    if p["store_id"].as_str() != Some(page.store.0.to_string().as_str()) {
        return Err(Error::Failure(Failure::NotFound));
    }
    let enrolled = enrollments::list(
        &state.store,
        &page.principal,
        enrollments::EnrollmentQuery {
            store_id: Some(page.store),
            profile_id: Some(id),
            limit: Some(100),
            ..Default::default()
        },
    )
    .await?;
    let timeline = activities::timeline(
        &state.store,
        &page.principal,
        id,
        activities::ActivityQuery {
            cursor: text(&page.q, "cursor"),
            ..Default::default()
        },
    )
    .await?;
    let campaigns = names(&state, &page, CatalogResource::Campaigns).await?;
    let ads = names(&state, &page, CatalogResource::Ads).await?;
    let mut body = String::from(
        "<section aria-labelledby=\"crm-attributes\"><h2 id=\"crm-attributes\">Attributes</h2>",
    );
    let attributes = p["attributes"].as_object().cloned().unwrap_or_default();
    if attributes.is_empty() {
        body += "<p>No attributes.</p>";
    } else {
        body += "<dl class=\"crm-attributes\">";
        for (k, v) in &attributes {
            body += &format!("<dt>{}</dt><dd>{}</dd>", escape(k), s(v));
        }
        body += "</dl>";
    }
    body += &format!(
        "<p>Kind: {} · Contact status: {}</p></section>",
        s(&p["kind"]),
        s(&p["contact_status"])
    );
    // Tags, with add/remove controls only for `links:manage` (gate B2 H2).
    body += "<section aria-labelledby=\"crm-tags\"><h2 id=\"crm-tags\">Tags</h2><ul class=\"crm-tags\">";
    let manage = page.may_manage();
    let control = |tag: &str| -> String {
        if manage {
            format!(
                " <button type=\"button\" class=\"crm-tag-remove\" data-tag=\"{}\" aria-label=\"Remove tag {}\">Remove</button>",
                escape(tag),
                escape(tag)
            )
        } else {
            String::new()
        }
    };
    let tags: Vec<String> = p["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_owned))
        .collect();
    for t in &tags {
        body += &format!("<li>{}{}</li>", escape(t), control(t));
    }
    if tags.is_empty() {
        body += "<li>No tags.</li>";
    }
    body += "</ul>";
    if manage {
        body += &format!(
            "<form class=\"crm-tag-add\" data-profile=\"{}\" data-company=\"{}\" data-csrf=\"{}\"><label>New tag<input name=\"tag\" required maxlength=\"64\"></label><button type=\"submit\">Add tag</button></form>",
            id,
            page.company.0,
            escape(&page.user().principal.session.csrf.0)
        );
    }
    body += "</section>";
    body +=
        "<section aria-labelledby=\"crm-enrollments\"><h2 id=\"crm-enrollments\">Enrollments</h2>";
    let enrolled = enrolled["items"].as_array().cloned().unwrap_or_default();
    if enrolled.is_empty() {
        body += "<p>Not enrolled in any campaign.</p>";
    } else {
        body += "<div class=\"report-scroll\"><table class=\"report-table\"><thead><tr><th scope=\"col\">Campaign</th><th scope=\"col\">Stage</th><th scope=\"col\">Variant</th><th scope=\"col\">Entered</th></tr></thead><tbody>";
        for e in &enrolled {
            let campaign = e["campaign_id"].as_str().unwrap_or("");
            body += &format!(
                "<tr><td><a href=\"/crm/campaigns/{}?{}\">{}</a></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape(campaign),
                page.scope(),
                escape(campaigns.get(campaign).map_or(campaign, String::as_str)),
                if e["stage"].is_null() {
                    "(none)".into()
                } else {
                    s(&e["stage"])
                },
                variant(&ads, &e["ad_id"]),
                s(&e["entered_at"])
            );
        }
        body += "</tbody></table></div>";
    }
    body += "</section><section aria-labelledby=\"crm-timeline\"><h2 id=\"crm-timeline\">Activity timeline</h2>";
    let items = timeline["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        body += "<p>No activities.</p>";
    } else {
        body += "<ol class=\"crm-timeline\">";
        for a in &items {
            let props = a["properties"].as_object().cloned().unwrap_or_default();
            let props: Vec<String> = props
                .iter()
                .map(|(k, v)| format!("{}: {}", escape(k), s(v)))
                .collect();
            body += &format!(
                "<li><time datetime=\"{}\">{}</time> <strong>{}</strong> ({}, {}){}{}</li>",
                s(&a["occurred_at"]),
                s(&a["occurred_at"]),
                s(&a["type"]),
                s(&a["channel"]),
                s(&a["direction"]),
                if a["campaign_name"].is_null() {
                    String::new()
                } else {
                    format!(" · {}", s(&a["campaign_name"]))
                },
                if props.is_empty() {
                    String::new()
                } else {
                    format!("<br><span class=\"crm-props\">{}</span>", props.join("; "))
                }
            );
        }
        body += "</ol>";
    }
    body += &next_link(
        &format!("/crm/profiles/{id}"),
        &page,
        "",
        &timeline["next_cursor"],
    );
    body += "</section>";
    let title = p["display_name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .unwrap_or("Profile")
        .to_owned();
    Ok(page.render(&state, &format!("/crm/profiles/{id}"), &title, &body))
}

/// Campaign or ad names of the chosen store, by id.
async fn names(
    state: &SetupHttp,
    page: &Page,
    resource: CatalogResource,
) -> Result<BTreeMap<String, String>> {
    let list = catalog::postgres::list(
        &state.store,
        &page.principal,
        resource,
        setup::ListQuery {
            limit: Some(100),
            cursor: None,
            store_id: Some(page.store),
        },
    )
    .await?;
    Ok(list["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some((i["id"].as_str()?.to_owned(), i["name"].as_str()?.to_owned())))
        .collect())
}

fn variant(ads: &BTreeMap<String, String>, id: &Value) -> String {
    match id.as_str() {
        None => "(none)".into(),
        Some(id) => escape(ads.get(id).map_or(id, String::as_str)),
    }
}

// ---- Activity types and segments --------------------------------------------

async fn types(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "The activity type list",
        types_inner(state, Request { uri, headers }),
    )
    .await
}

async fn types_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let page = Page::open(&state, &request).await?;
    let list = activities::list_types(
        &state.store,
        &page.principal,
        activities::TypeQuery {
            store_id: Some(page.store),
            cursor: text(&page.q, "cursor"),
            ..Default::default()
        },
    )
    .await?;
    let items = list["items"].as_array().cloned().unwrap_or_default();
    let mut body = String::new();
    if items.is_empty() {
        body += "<p>No activity types in this store.</p>";
    } else {
        body += "<div class=\"report-scroll\"><table class=\"report-table\"><thead><tr><th scope=\"col\">Name</th><th scope=\"col\">Channel</th><th scope=\"col\">Direction</th><th scope=\"col\">Advances to stage</th><th scope=\"col\">Enabled</th></tr></thead><tbody>";
        for t in &items {
            body += &format!(
                "<tr><th scope=\"row\">{}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                s(&t["name"]),
                s(&t["channel"]),
                s(&t["direction"]),
                s(&t["stage"]),
                if t["enabled"] == json!(true) {
                    "yes"
                } else {
                    "no"
                }
            );
        }
        body += "</tbody></table></div>";
    }
    body += &next_link("/crm/activity-types", &page, "", &list["next_cursor"]);
    Ok(page.render(&state, "/crm/activity-types", "Activity types", &body))
}

async fn segment_list(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "The segment list",
        segment_list_inner(state, Request { uri, headers }),
    )
    .await
}

async fn segment_list_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let page = Page::open(&state, &request).await?;
    let list = segments::list(
        &state.store,
        &page.principal,
        segments::SegmentQuery {
            store_id: Some(page.store),
            cursor: text(&page.q, "cursor"),
            limit: None,
        },
    )
    .await?;
    let items = list["items"].as_array().cloned().unwrap_or_default();
    // RA7: a count is a rule evaluation, so it is shown on each segment's own page.
    let mut body = String::from("<p>Open a segment to see how many profiles it matches now.</p>");
    if items.is_empty() {
        body += "<p>No segments in this store.</p>";
    } else {
        body += "<ul class=\"crm-segments\">";
        for g in &items {
            body += &format!(
                "<li><a href=\"/crm/segments/{}?{}\">{}</a></li>",
                s(&g["id"]),
                page.scope(),
                s(&g["name"])
            );
        }
        body += "</ul>";
    }
    body += &next_link("/crm/segments", &page, "", &list["next_cursor"]);
    Ok(page.render(&state, "/crm/segments", "Segments", &body))
}

/// A rule as nested lists of readable text.
fn describe(rule: &Value) -> String {
    let Some((node, value)) = rule.as_object().and_then(|o| o.iter().next()) else {
        return String::new();
    };
    match node.as_str() {
        "all" | "any" => {
            let mut out = format!("{}<ul>", if node == "all" { "All of:" } else { "Any of:" });
            for child in value.as_array().into_iter().flatten() {
                out += &format!("<li>{}</li>", describe(child));
            }
            out + "</ul>"
        }
        "not" => format!("Not:<ul><li>{}</li></ul>", describe(value)),
        leaf => format!(
            "{} <code>{}</code>",
            escape(leaf),
            escape(&serde_json::to_string(value).unwrap_or_default())
        ),
    }
}

async fn segment(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "The segment count",
        segment_inner(state, Request { uri, headers }),
    )
    .await
}

async fn segment_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let id = path_uuid(&request, 3)?;
    let page = Page::open(&state, &request).await?;
    let g = segments::read(&state.store, &page.principal, id).await?;
    if g["store_id"].as_str() != Some(page.store.0.to_string().as_str()) {
        return Err(Error::Failure(Failure::NotFound));
    }
    let count = segments::count(&state.store, &page.principal, id).await?;
    let body = format!(
        "<p class=\"crm-count\">Matches now: <strong id=\"crm-segment-count\">{}</strong> profiles (revision {}).</p><p><a href=\"/crm/profiles?{}&amp;segment_id={}\">List the matching profiles</a></p><section aria-labelledby=\"crm-rule\"><h2 id=\"crm-rule\">Rule</h2><div class=\"crm-rule\">{}</div></section>",
        s(&count["count"]),
        s(&count["revision"]),
        page.scope(),
        id,
        describe(&g["rule"])
    );
    let title = g["name"].as_str().unwrap_or("Segment").to_owned();
    Ok(page.render(&state, &format!("/crm/segments/{id}"), &title, &body))
}

// ---- Campaigns --------------------------------------------------------------

/// The entry or reporting period as RFC3339 bounds: `start_date` (inclusive) and
/// `end_date` (exclusive) in `timezone`, the last 30 days by default, as on the
/// reports page.
fn period(q: &BTreeMap<String, String>) -> Result<(String, String, String, String, String)> {
    let zone_name = text(q, "timezone").unwrap_or_else(|| "UTC".into());
    let zone = zone_name
        .parse::<chrono_tz::Tz>()
        .map_err(|_| Error::Failure(Failure::Invalid))?;
    let today = Utc::now().with_timezone(&zone).date_naive();
    let start_date =
        text(q, "start_date").unwrap_or_else(|| (today - Duration::days(29)).to_string());
    let end_date = text(q, "end_date").unwrap_or_else(|| (today + Duration::days(1)).to_string());
    for d in [&start_date, &end_date] {
        NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| Error::Failure(Failure::Invalid))?;
    }
    let start = midnight(&start_date, &zone_name)?.to_rfc3339();
    let end = midnight(&end_date, &zone_name)?.to_rfc3339();
    Ok((start, end, zone_name, start_date, end_date))
}

fn period_fields(start_date: &str, end_date: &str, zone: &str) -> String {
    format!(
        "<label>From date<input type=\"date\" name=\"start_date\" value=\"{}\"></label><label>Until date (exclusive)<input type=\"date\" name=\"end_date\" value=\"{}\"></label><label>Time zone<input name=\"timezone\" value=\"{}\"></label>",
        escape(start_date),
        escape(end_date),
        escape(zone)
    )
}

async fn campaign_value(state: &SetupHttp, page: &Page, id: Uuid) -> Result<Value> {
    let c = catalog::postgres::read(
        &state.store,
        &page.principal,
        CatalogResource::Campaigns,
        id,
    )
    .await?;
    if c["store_id"].as_str() != Some(page.store.0.to_string().as_str()) {
        return Err(Error::Failure(Failure::NotFound));
    }
    Ok(c)
}

async fn campaign(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "A campaign report",
        campaign_inner(state, Request { uri, headers }),
    )
    .await
}

async fn campaign_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let id = path_uuid(&request, 3)?;
    let page = Page::open(&state, &request).await?;
    let c = campaign_value(&state, &page, id).await?;
    let counts = reports::stage_counts(&state.store, &page.principal, id).await?;
    let (start, end, zone, start_date, end_date) = period(&page.q)?;
    let rate_numerator = text(&page.q, "rate_numerator");
    let rate_denominator = text(&page.q, "rate_denominator");
    let funnel = text(&page.q, "funnel");
    let mut fields = vec![
        ("start", start),
        ("end", end),
        ("timezone", zone.clone()),
        ("store_id", page.store.0.to_string()),
        ("campaign_id", id.to_string()),
        ("group_by", "variant".to_owned()),
    ];
    if let Some(v) = &rate_numerator {
        fields.push(("rate_numerator", v.clone()));
    }
    if let Some(v) = &rate_denominator {
        fields.push(("rate_denominator", v.clone()));
    }
    if let Some(v) = &funnel {
        fields.push(("funnel", v.clone()));
    }
    let encoded =
        serde_urlencoded::to_string(&fields).map_err(|_| Error::Failure(Failure::Invalid))?;
    let query: AnalyticsQuery =
        serde_urlencoded::from_str(&encoded).map_err(|_| Error::Failure(Failure::Invalid))?;
    let report =
        reports::activity_analytics(&state.store, &page.principal, query.validate(false)?, false)
            .await?;
    let report = serde_json::to_value(&report).map_err(|_| Error::Failure(Failure::Unavailable))?;
    let ads = names(&state, &page, CatalogResource::Ads).await?;
    let scope = page.scope();
    let mut body = String::new();
    // The automation link: a plain navigation link, shown only while its origin is
    // still the configured Openbot origin (gate B2 H3).
    if let Some(link) = c["automation_link"].as_str()
        && automation_link_current(link, &state.identity.config.openbot_origin)
    {
        body += &format!(
            "<p><a class=\"crm-automation\" href=\"{}\" rel=\"noreferrer\">Open this campaign's automation in Openbot</a></p>",
            escape(link)
        );
    }
    body += &format!(
        "<p><a href=\"/crm/campaigns/{id}/flow?{scope}\">Campaign flow</a></p><section aria-labelledby=\"crm-stage-counts\"><h2 id=\"crm-stage-counts\">Enrollments by current stage</h2><div class=\"report-scroll\"><table class=\"report-table\" id=\"crm-stage-table\"><thead><tr><th scope=\"col\">Stage</th><th scope=\"col\">Enrollments</th></tr></thead><tbody>"
    );
    for st in counts["stages"].as_array().into_iter().flatten() {
        body += &format!(
            "<tr><th scope=\"row\">{}{}</th><td>{}</td></tr>",
            s(&st["stage"]),
            stage_note(st),
            s(&st["enrollments"])
        );
    }
    body += &format!(
        "<tr><th scope=\"row\">(no stage)</th><td>{}</td></tr></tbody></table></div></section>",
        s(&counts["no_stage"])
    );
    body += &format!(
        "<section aria-labelledby=\"crm-variants\"><h2 id=\"crm-variants\">Activity by variant</h2><form method=\"get\" action=\"/crm/campaigns/{id}\" class=\"crm-filters\"><input type=\"hidden\" name=\"company_id\" value=\"{}\"><input type=\"hidden\" name=\"store_id\" value=\"{}\"><fieldset><legend>Period and measures</legend>{}<label>Rate numerator type<input name=\"rate_numerator\" value=\"{}\"></label><label>Rate denominator type<input name=\"rate_denominator\" value=\"{}\"></label><label>Funnel types (comma-separated)<input name=\"funnel\" value=\"{}\"></label><button type=\"submit\">Update report</button></fieldset></form>",
        page.company.0,
        page.store.0,
        period_fields(&start_date, &end_date, &zone),
        escape(rate_numerator.as_deref().unwrap_or("")),
        escape(rate_denominator.as_deref().unwrap_or("")),
        escape(funnel.as_deref().unwrap_or(""))
    );
    let groups = report["groups"].as_array().cloned().unwrap_or_default();
    if groups.is_empty() {
        body += "<p>No activity in this period.</p>";
    } else {
        body += "<div class=\"report-scroll\"><table class=\"report-table\" id=\"crm-variant-table\"><thead><tr><th scope=\"col\">Variant</th><th scope=\"col\">Activities</th><th scope=\"col\">Profiles</th><th scope=\"col\">Suppressed outbound</th><th scope=\"col\">Suspected clicks</th><th scope=\"col\">Rate</th><th scope=\"col\">Funnel</th></tr></thead><tbody>";
        for g in &groups {
            let rate = &g["rate"];
            let rate = if rate.is_null() {
                String::new()
            } else {
                format!(
                    "{} of {}{}",
                    s(&rate["numerator_profiles"]),
                    s(&rate["denominator_profiles"]),
                    rate["period_rate"]
                        .as_f64()
                        .map(|r| format!(" ({r:.2})"))
                        .unwrap_or_default()
                )
            };
            let funnel: Vec<String> = g["funnel"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|step| format!("{}: {}", s(&step["type"]), s(&step["profiles"])))
                .collect();
            body += &format!(
                "<tr><th scope=\"row\">{}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                variant(&ads, &g["group"]),
                s(&g["activities"]),
                s(&g["profiles"]),
                s(&g["suppressed_outbound"]),
                s(&g["suspected_clicks"]),
                rate,
                funnel.join(" → ")
            );
        }
        body += "</tbody></table></div>";
    }
    body += "</section>";
    let title = c["name"].as_str().unwrap_or("Campaign").to_owned();
    Ok(page.render(&state, &format!("/crm/campaigns/{id}"), &title, &body))
}

fn stage_note(st: &Value) -> &'static str {
    // `stopped` names itself; it is shown with the final stages' border.
    if st["stage"] == json!(reports_stopped()) {
        ""
    } else if st["final"] == json!(true) {
        " (final)"
    } else if st["listed"] == json!(false) {
        " (no longer listed)"
    } else {
        ""
    }
}

fn reports_stopped() -> &'static str {
    crate::application::crm::reports::STOPPED
}

// ---- Campaign flow ----------------------------------------------------------

fn flow_query(
    start: &str,
    end: &str,
    zone: &str,
    ad: Option<Uuid>,
    segment: Option<Uuid>,
) -> Result<crate::application::crm::reports::Flow> {
    FlowQuery {
        start: start.to_owned(),
        end: end.to_owned(),
        timezone: zone.to_owned(),
        ad_id: ad,
        segment_id: segment,
    }
    .validate()
}

async fn flow(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "The campaign flow",
        flow_inner(state, Request { uri, headers }),
    )
    .await
}

async fn flow_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let id = path_uuid(&request, 3)?;
    let page = Page::open(&state, &request).await?;
    let c = campaign_value(&state, &page, id).await?;
    let (start, end, zone, start_date, end_date) = period(&page.q)?;
    let ad = opt_uuid(&page.q, "ad_id")?;
    let compare = opt_uuid(&page.q, "compare_ad_id")?;
    let segment = opt_uuid(&page.q, "segment_id")?;
    // One flow, or two variants side by side; each is its own read.
    let mut flows = vec![(
        ad,
        reports::flow(
            &state.store,
            &page.principal,
            id,
            flow_query(&start, &end, &zone, ad, segment)?,
        )
        .await?,
    )];
    if let Some(other) = compare {
        flows.push((
            Some(other),
            reports::flow(
                &state.store,
                &page.principal,
                id,
                flow_query(&start, &end, &zone, Some(other), segment)?,
            )
            .await?,
        ));
    }
    let ads = names(&state, &page, CatalogResource::Ads).await?;
    let campaign_ads: Vec<(String, String)> = {
        let list = catalog::postgres::list(
            &state.store,
            &page.principal,
            CatalogResource::Ads,
            setup::ListQuery {
                limit: Some(100),
                cursor: None,
                store_id: Some(page.store),
            },
        )
        .await?;
        list["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["campaign_id"].as_str() == Some(id.to_string().as_str()))
            .filter_map(|a| Some((a["id"].as_str()?.to_owned(), a["name"].as_str()?.to_owned())))
            .collect()
    };
    let segment_list = segments::list(
        &state.store,
        &page.principal,
        segments::SegmentQuery {
            store_id: Some(page.store),
            limit: Some(100),
            cursor: None,
        },
    )
    .await?;
    let select = |name: &str,
                  label: &str,
                  current: Option<Uuid>,
                  choices: &[(String, String)],
                  none: &str| {
        let mut out = format!(
            "<label>{}<select name=\"{}\"><option value=\"\">{}</option>",
            escape(label),
            escape(name),
            escape(none)
        );
        for (value, text) in choices {
            out += &format!(
                "<option value=\"{}\"{}>{}</option>",
                escape(value),
                if current.map(|c| c.to_string()).as_deref() == Some(value.as_str()) {
                    " selected"
                } else {
                    ""
                },
                escape(text)
            );
        }
        out + "</select></label>"
    };
    let segment_choices: Vec<(String, String)> = segment_list["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| Some((g["id"].as_str()?.to_owned(), g["name"].as_str()?.to_owned())))
        .collect();
    let mut body = format!(
        "<form method=\"get\" action=\"/crm/campaigns/{id}/flow\" class=\"crm-filters\"><input type=\"hidden\" name=\"company_id\" value=\"{}\"><input type=\"hidden\" name=\"store_id\" value=\"{}\"><fieldset><legend>Entry period, variants and segment</legend>{}{}{}{}<button type=\"submit\">Update flow</button></fieldset></form><p><a href=\"/crm/campaigns/{id}?{}\">Back to the campaign</a></p>",
        page.company.0,
        page.store.0,
        period_fields(&start_date, &end_date, &zone),
        select("ad_id", "Variant", ad, &campaign_ads, "All variants"),
        select(
            "compare_ad_id",
            "Compare with variant",
            compare,
            &campaign_ads,
            "No comparison"
        ),
        select(
            "segment_id",
            "Segment",
            segment,
            &segment_choices,
            "All profiles"
        ),
        page.scope()
    );
    body += "<div class=\"crm-flows\">";
    for (index, (variant_id, f)) in flows.iter().enumerate() {
        let heading = match variant_id {
            Some(v) => format!(
                "Variant {}",
                escape(ads.get(&v.to_string()).map_or("(unknown)", String::as_str))
            ),
            None => "All variants".to_owned(),
        };
        let members = |stage: &str, mode: &str| {
            format!(
                "/crm/campaigns/{id}/flow/members?{}&amp;start_date={}&amp;end_date={}&amp;timezone={}{}{}&amp;stage={}&amp;mode={mode}",
                page.scope(),
                escape(&urlencode(&start_date)),
                escape(&urlencode(&end_date)),
                escape(&urlencode(&zone)),
                variant_id
                    .map(|v| format!("&amp;ad_id={v}"))
                    .unwrap_or_default(),
                segment
                    .map(|v| format!("&amp;segment_id={v}"))
                    .unwrap_or_default(),
                escape(&urlencode(stage))
            )
        };
        body += &format!(
            "<section class=\"crm-flow\" aria-labelledby=\"crm-flow-{index}\"><h2 id=\"crm-flow-{index}\">{heading}</h2><p>Cohort: <strong>{}</strong> enrollments entered in the period; {} with no stage.{}</p>",
            s(&f["cohort"]),
            s(&f["no_stage"]),
            if f["unlisted_truncated"] == json!(true) {
                " Only the first unlisted stages are shown."
            } else {
                ""
            }
        );
        let stages = f["stages"].as_array().cloned().unwrap_or_default();
        let moves = f["moves"].as_array().cloned().unwrap_or_default();
        let move_between = |a: &str, b: &str| {
            moves
                .iter()
                .find(|m| m["from"].as_str() == Some(a) && m["to"].as_str() == Some(b))
        };
        // The diagram: stage boxes are an accessible ordered list; only the
        // decorative arrows are hidden, and they hold nothing focusable (F1).
        body += &format!("<ol class=\"crm-stages\" aria-label=\"{heading} stages\">");
        for (i, st) in stages.iter().enumerate() {
            let name = st["stage"].as_str().unwrap_or("");
            if i > 0 {
                let prev = stages[i - 1]["stage"].as_str().unwrap_or("");
                let label = move_between(prev, name)
                    .map(|m| format!("{} · {}", s(&m["enrollments"]), share(&m["share"])))
                    .unwrap_or_default();
                body += &format!(
                    "<li class=\"crm-arrow\" aria-hidden=\"true\"><svg viewBox=\"0 0 40 16\" width=\"40\" height=\"16\" focusable=\"false\"><path d=\"M0 8h32m-6-6 8 6-8 6\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\"/></svg><span>{label}</span></li>"
                );
            }
            body += &format!(
                "<li class=\"crm-stage{}\"><h3>{}{}</h3><p>Entered: {}<br>Waiting now: {}<br>Median days (left): {}<br>Median days (waiting): {}</p><p><a href=\"{}\">Now here ({})</a> <a href=\"{}\">Ever entered ({})</a></p></li>",
                if st["final"] == json!(true) || name == reports_stopped() {
                    " crm-final"
                } else {
                    ""
                },
                escape(name),
                stage_note(st),
                s(&st["entered"]),
                s(&st["now"]),
                days(&st["median_days_ended"]),
                days(&st["median_days_waiting"]),
                members(name, "now"),
                s(&st["now"]),
                members(name, "ever"),
                s(&st["entered"])
            );
        }
        body += "</ol>";
        // The table view: the same numbers, for screen readers and narrow screens.
        body += &format!(
            "<div class=\"report-scroll\"><table class=\"report-table crm-flow-stages\"><caption>{heading}: stages</caption><thead><tr><th scope=\"col\">Stage</th><th scope=\"col\">Entered</th><th scope=\"col\">Waiting now</th><th scope=\"col\">Median days (left)</th><th scope=\"col\">Median days (waiting)</th></tr></thead><tbody>"
        );
        for st in &stages {
            body += &format!(
                "<tr><th scope=\"row\">{}{}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                s(&st["stage"]),
                stage_note(st),
                s(&st["entered"]),
                s(&st["now"]),
                days(&st["median_days_ended"]),
                days(&st["median_days_waiting"])
            );
        }
        body += &format!(
            "</tbody></table></div><div class=\"report-scroll\"><table class=\"report-table crm-flow-moves\"><caption>{heading}: moves</caption><thead><tr><th scope=\"col\">From</th><th scope=\"col\">To</th><th scope=\"col\">Enrollments</th><th scope=\"col\">Share of entered</th></tr></thead><tbody>"
        );
        if moves.is_empty() {
            body += "<tr><td colspan=\"4\">No moves between stages.</td></tr>";
        }
        for m in &moves {
            body += &format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                s(&m["from"]),
                s(&m["to"]),
                s(&m["enrollments"]),
                share(&m["share"])
            );
        }
        body += "</tbody></table></div></section>";
    }
    body += "</div>";
    let title = format!("{} — flow", c["name"].as_str().unwrap_or("Campaign"));
    Ok(page.render(&state, &format!("/crm/campaigns/{id}/flow"), &title, &body))
}

fn days(v: &Value) -> String {
    v.as_f64()
        .map_or_else(|| "–".to_owned(), |d| format!("{d:.1}"))
}

fn share(v: &Value) -> String {
    v.as_f64()
        .map_or_else(String::new, |r| format!("{:.0}%", r * 100.0))
}

async fn members(State(state): State<SetupHttp>, uri: Uri, headers: HeaderMap) -> Response {
    respond(
        "The stage's enrollment list",
        members_inner(state, Request { uri, headers }),
    )
    .await
}

async fn members_inner(state: SetupHttp, request: Request) -> Result<Response> {
    let id = path_uuid(&request, 3)?;
    let page = Page::open(&state, &request).await?;
    let c = campaign_value(&state, &page, id).await?;
    let (start, end, zone, start_date, end_date) = period(&page.q)?;
    let ad = opt_uuid(&page.q, "ad_id")?;
    let segment = opt_uuid(&page.q, "segment_id")?;
    let stage = text(&page.q, "stage").ok_or(Error::Failure(Failure::Invalid))?;
    let now = match page.q.get("mode").map(String::as_str) {
        Some("now") => true,
        Some("ever") => false,
        _ => return Err(Error::Failure(Failure::Invalid)),
    };
    let list = reports::flow_members(
        &state.store,
        &page.principal,
        id,
        flow_query(&start, &end, &zone, ad, segment)?,
        &stage,
        now,
        text(&page.q, "cursor").as_deref(),
    )
    .await?;
    let ads = names(&state, &page, CatalogResource::Ads).await?;
    let items = list["items"].as_array().cloned().unwrap_or_default();
    let mut body = format!(
        "<p>Enrollments of the flow's cohort (entered {} to {}, {}{}{}) {} stage <strong>{}</strong>.</p>",
        escape(&start_date),
        escape(&end_date),
        escape(&zone),
        ad.map(|a| format!(
            ", variant {}",
            escape(ads.get(&a.to_string()).map_or("(unknown)", String::as_str))
        ))
        .unwrap_or_default(),
        if segment.is_some() {
            ", in the segment now"
        } else {
            ""
        },
        if now { "now in" } else { "that ever entered" },
        escape(&stage)
    );
    if items.is_empty() {
        body += "<p>No enrollments.</p>";
    } else {
        body += "<div class=\"report-scroll\"><table class=\"report-table\" id=\"crm-members\"><thead><tr><th scope=\"col\">Profile</th><th scope=\"col\">Current stage</th><th scope=\"col\">Variant</th><th scope=\"col\">Entered</th></tr></thead><tbody>";
        for e in &items {
            body += &format!(
                "<tr><th scope=\"row\"><a href=\"/crm/profiles/{}?{}#crm-timeline\">Profile {}</a></th><td>{}</td><td>{}</td><td>{}</td></tr>",
                s(&e["profile_id"]),
                page.scope(),
                s(&e["profile_id"]),
                if e["stage"].is_null() {
                    "(none)".into()
                } else {
                    s(&e["stage"])
                },
                variant(&ads, &e["ad_id"]),
                s(&e["entered_at"])
            );
        }
        body += "</tbody></table></div>";
    }
    body += &next_link(
        &format!("/crm/campaigns/{id}/flow/members"),
        &page,
        &extra(&[
            ("start_date", Some(start_date)),
            ("end_date", Some(end_date)),
            ("timezone", Some(zone)),
            ("ad_id", ad.map(|a| a.to_string())),
            ("segment_id", segment.map(|g| g.to_string())),
            ("stage", Some(stage.clone())),
            ("mode", Some(if now { "now" } else { "ever" }.to_owned())),
        ]),
        &list["next_cursor"],
    );
    let title = format!("{} — {}", c["name"].as_str().unwrap_or("Campaign"), stage);
    Ok(page.render(
        &state,
        &format!("/crm/campaigns/{id}/flow/members"),
        &title,
        &body,
    ))
}
