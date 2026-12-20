//! Company-owned and operator-owned skill libraries.

use std::sync::Arc;

use axum::{
    Form, Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    adapters::http::{auth::AuthenticatedUser, pages},
    app_error::{AppError, AppResult},
    application::learning::LearningUseCases,
    domain::{
        entities::{
            skill::{MAX_SKILL_INSTRUCTIONS_BYTES, Skill, SkillSummary},
            user::Caller,
            value_objects::EmailAddress,
        },
        workflow::CompanyId,
    },
    infra::config::AppConfig,
    use_cases::{
        skill::{
            MAX_SKILL_PAGE_SIZE, SkillCursor, SkillPage, SkillPageRequest, SkillUseCases,
            SkillWrite,
        },
        user::UserUseCases,
    },
};

use super::ui::{load_account, workspace_user};

mod archive;
mod bundles;
mod json;

#[cfg(test)]
mod http_tests;

/// Room for the largest valid skill in its widest encoding (JSON's `\uXXXX` spends six bytes on
/// one), plus the short fields.
const SKILL_FORM_BODY_LIMIT: usize = 6 * MAX_SKILL_INSTRUCTIONS_BYTES + 64 * 1024;
// Assets add a separate encoded-body budget. A maximum-valid-payload CI guard must keep 25%
// headroom here, and the real JSON routes reject limit+1 with 413.
const SKILL_JSON_BODY_LIMIT: usize = 2 * 1024 * 1024;

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<SkillUseCases>: axum::extract::FromRef<S>,
    Arc<LearningUseCases>: axum::extract::FromRef<S>,
    Arc<UserUseCases>: axum::extract::FromRef<S>,
    Arc<AppConfig>: axum::extract::FromRef<S>,
{
    Router::new()
        .route(
            "/ui/companies/{company_id}/skills",
            get(company_section).post(create_company_skill),
        )
        .route(
            "/ui/companies/{company_id}/skills/library",
            get(company_library_browser),
        )
        .route(
            "/ui/companies/{company_id}/skills/from-library",
            post(copy_company_skill),
        )
        .route(
            "/ui/companies/{company_id}/skills/{skill_id}",
            get(company_skill)
                .put(update_company_skill)
                .delete(delete_company_skill),
        )
        .route(
            "/ui/companies/{company_id}/skills/{skill_id}/move",
            post(move_company_skill),
        )
        .route(
            "/ui/companies/{company_id}/skills/{skill_id}/diff",
            get(diff_company_skill),
        )
        .route(
            "/ui/companies/{company_id}/skills/{skill_id}/revisions/{revision_id}/restore",
            post(restore_company_skill),
        )
        .route(
            "/ui/skill-library",
            get(library_workspace).post(create_library_skill),
        )
        .route(
            "/ui/skill-library/{skill_id}",
            get(library_skill)
                .put(update_library_skill)
                .delete(delete_library_skill),
        )
        .layer(DefaultBodyLimit::max(SKILL_FORM_BODY_LIMIT))
        .merge(json::router().layer(DefaultBodyLimit::max(SKILL_JSON_BODY_LIMIT)))
        .merge(bundles::router())
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PageQuery {
    #[serde(default)]
    revision_before: Option<i32>,
    pub before_at: Option<DateTime<Utc>>,
    pub before_id: Option<Uuid>,
    #[serde(default)]
    pub trail: String,
}

fn page_request(query: &PageQuery) -> AppResult<SkillPageRequest> {
    let before = match (query.before_at, query.before_id) {
        (None, None) => None,
        (Some(updated_at), Some(id)) => Some(SkillCursor { updated_at, id }),
        _ => return Err(AppError::BadRequest("A skill cursor is incomplete.".into())),
    };
    if query.trail.len() > 8 * 1024 || query.trail.split(',').count() > 32 {
        return Err(AppError::BadRequest(
            "The skill page trail is too long.".into(),
        ));
    }
    Ok(SkillPageRequest {
        before,
        limit: MAX_SKILL_PAGE_SIZE,
    })
}

fn encode_cursor(cursor: SkillCursor) -> String {
    format!("{}~{}", cursor.updated_at.to_rfc3339(), cursor.id)
}

fn query_value(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn decode_cursor(value: &str) -> Option<SkillCursor> {
    let (at, id) = value.split_once('~')?;
    Some(SkillCursor {
        updated_at: DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc),
        id: Uuid::parse_str(id).ok()?,
    })
}

fn page_urls(base: &str, query: &PageQuery, page: &SkillPage) -> (Option<String>, Option<String>) {
    let mut trail = query
        .trail
        .split(',')
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    let previous = if query.before_at.is_some() {
        let prior = trail.pop();
        Some(match prior.as_deref().and_then(decode_cursor) {
            Some(cursor) => format!(
                "{base}&before_at={}&before_id={}&trail={}",
                query_value(&cursor.updated_at.to_rfc3339()),
                cursor.id,
                query_value(&trail.join(",")),
            ),
            None => format!("{base}&trail="),
        })
    } else {
        None
    };
    let next = page.next.map(|cursor| {
        if let (Some(at), Some(id)) = (query.before_at, query.before_id) {
            trail.push(encode_cursor(SkillCursor { updated_at: at, id }));
        } else {
            trail.push("first".to_string());
        }
        format!(
            "{base}&before_at={}&before_id={}&trail={}",
            query_value(&cursor.updated_at.to_rfc3339()),
            cursor.id,
            query_value(&trail.join(",")),
        )
    });
    (previous, next)
}

#[derive(Debug, Clone, Default, Deserialize)]
struct SkillForm {
    #[serde(default)]
    access_level: Option<i16>,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    instructions: String,
    /// The unit of a new company skill (Plan07); ignored on update, which keeps the unit.
    #[serde(default)]
    unit_id: Option<String>,
    /// Optimistic concurrency guard required on company skill edits (`plan/.archive/feedback-learning` 04 A2).
    #[serde(default)]
    expected_revision_id: Option<String>,
}

/// An optional unit id from a form; an empty value means none was chosen.
pub(super) fn form_unit(value: Option<&str>) -> AppResult<Option<Uuid>> {
    value
        .filter(|value| !value.is_empty())
        .map(|value| {
            Uuid::parse_str(value).map_err(|_| AppError::BadRequest("Choose a unit.".into()))
        })
        .transpose()
}

fn form_revision(value: Option<&str>) -> AppResult<Option<Uuid>> {
    value
        .filter(|value| !value.is_empty())
        .map(|value| {
            Uuid::parse_str(value)
                .map_err(|_| AppError::BadRequest("Invalid expected skill revision.".into()))
        })
        .transpose()
}

impl SkillForm {
    fn into_draft(self, id: Option<Uuid>) -> AppResult<pages::SkillDraft> {
        Ok(pages::SkillDraft {
            unit_id: form_unit(self.unit_id.as_deref())?,
            id,
            current_revision_id: form_revision(self.expected_revision_id.as_deref())?,
            revision_number: None,
            access_level: self
                .access_level
                .map(crate::entities::access_level::AccessLevel::try_from)
                .transpose()
                .map_err(|error| AppError::BadRequest(error.into()))?,
            slug: self.slug,
            name: self.name,
            description: self.description,
            instructions: self.instructions,
        })
    }
}

fn write_from_draft(draft: &pages::SkillDraft) -> SkillWrite {
    SkillWrite {
        access_level: draft.access_level,
        files: None,
        required_tools: None,
        slug: draft.slug.clone(),
        name: draft.name.clone(),
        description: draft.description.clone(),
        instructions: draft.instructions.clone(),
        created_by: None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn company_page(
    skills: &SkillUseCases,
    learning: &LearningUseCases,
    user_id: Uuid,
    company_id: Uuid,
    query: &PageQuery,
    draft: Option<&pages::SkillDraft>,
    error: Option<&str>,
    notice: Option<&str>,
) -> AppResult<String> {
    let page = skills
        .list_company_page(user_id, company_id, page_request(query)?)
        .await?;
    let (units, default_unit) = skills.unit_choices(user_id, company_id).await?;
    let (revisions, where_used, revision_usage) = match draft.and_then(|d| d.id) {
        Some(skill_id) => {
            let revisions = skills
                .list_revisions(user_id, company_id, skill_id, query.revision_before)
                .await?;
            let where_used = skills.where_used(user_id, company_id, skill_id).await?;
            let rev_ids: Vec<Uuid> = revisions
                .entries
                .iter()
                .filter(|r| r.readable)
                .map(|r| r.id)
                .collect();
            let usage = if rev_ids.is_empty() {
                None
            } else {
                Some(
                    learning
                        .skill_revision_recent_use(
                            user_id,
                            CompanyId::new(company_id),
                            skill_id,
                            &rev_ids,
                        )
                        .await?,
                )
            };
            (revisions, Some(where_used), usage)
        }
        None => (
            crate::entities::skill::SkillRevisionPage::default(),
            None,
            None,
        ),
    };
    let base = format!("/ui/companies?company_id={company_id}&tab=skills");
    let (previous, next) = page_urls(&base, query, &page);
    Ok(pages::company_skills_section(&pages::SkillSection {
        company_id: Some(company_id),
        skills: &page.items,
        next_url: next.as_deref(),
        previous_url: previous.as_deref(),
        draft,
        error,
        notice,
        editable: true,
        units: &units,
        default_unit,
        detail: pages::SkillDetailPanels {
            revisions: &revisions.entries,
            revision_next_before: revisions.next_before,
            where_used: where_used.as_ref(),
            revision_usage: revision_usage.as_ref(),
        },
    }))
}

async fn library_page(
    caller: &Caller,
    skills: &SkillUseCases,
    query: &PageQuery,
    draft: Option<&pages::SkillDraft>,
    error: Option<&str>,
    notice: Option<&str>,
) -> AppResult<String> {
    let page = skills
        .library_page_for(caller, page_request(query)?)
        .await?;
    let (previous, next) = page_urls("/ui/skill-library?view=skills", query, &page);
    Ok(pages::company_skills_section(&pages::SkillSection {
        company_id: None,
        skills: &page.items,
        next_url: next.as_deref(),
        previous_url: previous.as_deref(),
        draft,
        error,
        notice,
        editable: true,
        units: &[],
        default_unit: None,
        detail: pages::SkillDetailPanels::default(),
    }))
}

async fn company_section(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Query(query): Query<PageQuery>,
) -> AppResult<Html<String>> {
    skills.verify_skill_manager(user.id, company_id).await?;
    Ok(Html(
        company_page(
            &skills, &learning, user.id, company_id, &query, None, None, None,
        )
        .await?,
    ))
}

async fn company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, skill_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<PageQuery>,
) -> AppResult<Html<String>> {
    let skill = skills
        .get_company(user.id, company_id, skill_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Skill not found in this company.".into()))?;
    let draft = pages::SkillDraft::stored(&skill);
    Ok(Html(
        company_page(
            &skills,
            &learning,
            user.id,
            company_id,
            &query,
            Some(&draft),
            None,
            None,
        )
        .await?,
    ))
}

async fn create_company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Form(form): Form<SkillForm>,
) -> AppResult<Response> {
    save_company(&skills, &learning, user.id, company_id, None, form).await
}

async fn update_company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, skill_id)): Path<(Uuid, Uuid)>,
    Form(form): Form<SkillForm>,
) -> AppResult<Response> {
    // Scope before parsing a potentially invalid draft, so another tenant's id is never reflected
    // back as an editable form.
    skills
        .get_company(user.id, company_id, skill_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Skill not found in this company.".into()))?;
    save_company(
        &skills,
        &learning,
        user.id,
        company_id,
        Some(skill_id),
        form,
    )
    .await
}

async fn save_company(
    skills: &SkillUseCases,
    learning: &LearningUseCases,
    user_id: Uuid,
    company_id: Uuid,
    skill_id: Option<Uuid>,
    form: SkillForm,
) -> AppResult<Response> {
    let draft = form.into_draft(skill_id)?;
    let write = write_from_draft(&draft);
    let saved = match skill_id {
        Some(id) => {
            let expected = draft.current_revision_id.ok_or_else(|| {
                AppError::BadRequest("Expected skill revision is required to save edits.".into())
            })?;
            skills
                .update_company(user_id, company_id, id, expected, write)
                .await
        }
        None => {
            skills
                .create_company(user_id, company_id, draft.unit_id, write)
                .await
        }
    };
    match saved {
        Ok(skill) => {
            let stored = pages::SkillDraft::stored(&skill);
            Ok(Html(
                company_page(
                    skills,
                    learning,
                    user_id,
                    company_id,
                    &PageQuery::default(),
                    Some(&stored),
                    None,
                    Some("Skill saved."),
                )
                .await?,
            )
            .into_response())
        }
        Err(AppError::BadRequest(message) | AppError::Conflict(message)) => Ok(Html(
            company_page(
                skills,
                learning,
                user_id,
                company_id,
                &PageQuery::default(),
                Some(&draft),
                Some(&message),
                None,
            )
            .await?,
        )
        .into_response()),
        Err(error) => Err(error),
    }
}

async fn delete_company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, skill_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Html<String>> {
    skills.delete_company(user.id, company_id, skill_id).await?;
    Ok(Html(
        company_page(
            &skills,
            &learning,
            user.id,
            company_id,
            &PageQuery::default(),
            None,
            None,
            Some("Skill deleted."),
        )
        .await?,
    ))
}

#[derive(Deserialize)]
struct LibraryPick {
    skill_id: Uuid,
    #[serde(default)]
    unit_id: Option<String>,
}

#[derive(Deserialize)]
struct UnitPick {
    unit_id: Uuid,
}

/// Move a company skill to another unit the person manages (Plan07 01B.4).
async fn move_company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, skill_id)): Path<(Uuid, Uuid)>,
    Form(pick): Form<UnitPick>,
) -> AppResult<Html<String>> {
    let moved = skills
        .move_company(user.id, company_id, skill_id, pick.unit_id)
        .await?;
    let skill = skills
        .get_company(user.id, company_id, skill_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Skill not found in this company.".into()))?;
    let draft = pages::SkillDraft::stored(&skill);
    let notice = pages::moved_notice(&moved);
    Ok(Html(
        company_page(
            &skills,
            &learning,
            user.id,
            company_id,
            &PageQuery::default(),
            Some(&draft),
            None,
            Some(&notice),
        )
        .await?,
    ))
}

async fn copy_company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Form(pick): Form<LibraryPick>,
) -> AppResult<Html<String>> {
    skills
        .create_skill_from_library(
            user.id,
            company_id,
            form_unit(pick.unit_id.as_deref())?,
            pick.skill_id,
        )
        .await?;
    Ok(Html(
        company_page(
            &skills,
            &learning,
            user.id,
            company_id,
            &PageQuery::default(),
            None,
            None,
            Some("Library skill copied into this company."),
        )
        .await?,
    ))
}

async fn company_library_browser(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
) -> AppResult<Html<String>> {
    // The unit choices are the authorization check (any unit manager); the global projection
    // itself carries no operator-only edit controls.
    let (units, default_unit) = skills.unit_choices(user.id, company_id).await?;
    let page = skills
        .list_library_page(SkillPageRequest {
            before: None,
            limit: MAX_SKILL_PAGE_SIZE,
        })
        .await?;
    Ok(Html(pages::library_skill_browser(
        company_id,
        &page.items,
        &units,
        default_unit,
    )))
}

#[derive(Deserialize)]
struct DiffQuery {
    from: Uuid,
    to: Uuid,
}

async fn diff_company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, skill_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<DiffQuery>,
) -> AppResult<Html<String>> {
    let from = skills
        .get_revision(user.id, company_id, skill_id, query.from)
        .await?;
    let to = skills
        .get_revision(user.id, company_id, skill_id, query.to)
        .await?;
    Ok(Html(pages::skill_revision_diff_fragment(&from, &to)))
}

#[derive(Deserialize)]
struct RestoreForm {
    expected_revision_id: Uuid,
}

async fn restore_company_skill(
    State(skills): State<Arc<SkillUseCases>>,
    State(learning): State<Arc<LearningUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, skill_id, revision_id)): Path<(Uuid, Uuid, Uuid)>,
    Form(form): Form<RestoreForm>,
) -> AppResult<Response> {
    let existing = skills
        .get_company(user.id, company_id, skill_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Skill not found in this company.".into()))?;
    match skills
        .restore_company(
            user.id,
            company_id,
            skill_id,
            form.expected_revision_id,
            revision_id,
        )
        .await
    {
        Ok(restored) => {
            let draft = pages::SkillDraft::stored(&restored);
            Ok(Html(
                company_page(
                    &skills,
                    &learning,
                    user.id,
                    company_id,
                    &PageQuery::default(),
                    Some(&draft),
                    None,
                    Some("Skill revision restored."),
                )
                .await?,
            )
            .into_response())
        }
        Err(AppError::BadRequest(message) | AppError::Conflict(message)) => {
            let draft = pages::SkillDraft::stored(&existing);
            Ok(Html(
                company_page(
                    &skills,
                    &learning,
                    user.id,
                    company_id,
                    &PageQuery::default(),
                    Some(&draft),
                    Some(&message),
                    None,
                )
                .await?,
            )
            .into_response())
        }
        Err(error) => Err(error),
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct SkillPayload {
    #[serde(default)]
    access_level: Option<crate::entities::access_level::AccessLevel>,
    slug: String,
    name: String,
    description: String,
    instructions: String,
    files: Option<Vec<crate::entities::skill_bundle::SkillFile>>,
    /// The unit of a new company skill (Plan07); updates keep the skill's unit.
    #[serde(default)]
    unit_id: Option<Uuid>,
    /// Optimistic concurrency guard required on company skill updates (`plan/.archive/feedback-learning` 04 A2).
    #[serde(default)]
    expected_revision_id: Option<Uuid>,
}

impl From<SkillPayload> for SkillWrite {
    fn from(payload: SkillPayload) -> Self {
        Self {
            access_level: payload.access_level,
            slug: payload.slug,
            name: payload.name,
            description: payload.description,
            instructions: payload.instructions,
            files: payload.files,
            // Required workflow tools are edited in phase 09; keep the stored list.
            required_tools: None,
            created_by: None,
        }
    }
}

async fn list_library_json(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Query(query): Query<PageQuery>,
) -> AppResult<Json<SkillPageResponse>> {
    Ok(Json(SkillPageResponse::from(
        skills
            .library_page_for(&caller, page_request(&query)?)
            .await?,
    )))
}

#[derive(Serialize)]
struct SkillPageResponse {
    items: Vec<SkillSummary>,
    next: Option<SkillCursorResponse>,
}
#[derive(Serialize)]
struct SkillCursorResponse {
    updated_at: DateTime<Utc>,
    id: Uuid,
}
impl From<SkillPage> for SkillPageResponse {
    fn from(page: SkillPage) -> Self {
        Self {
            items: page.items,
            next: page.next.map(|cursor| SkillCursorResponse {
                updated_at: cursor.updated_at,
                id: cursor.id,
            }),
        }
    }
}

async fn get_library_json(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(skill_id): Path<Uuid>,
) -> AppResult<Json<Skill>> {
    skills
        .library_skill_for(&caller, skill_id)
        .await?
        .map(Json)
        .ok_or_else(|| AppError::NotFound("Library skill not found.".into()))
}

async fn create_library_json(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Json(payload): Json<SkillPayload>,
) -> AppResult<(StatusCode, Json<Skill>)> {
    Ok((
        StatusCode::CREATED,
        Json(skills.create_library(&caller, payload.into()).await?),
    ))
}

async fn update_library_json(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(skill_id): Path<Uuid>,
    Json(payload): Json<SkillPayload>,
) -> AppResult<Json<Skill>> {
    skills.verify_library_operator(&caller)?;
    let expected = require_revision(payload.expected_revision_id)?;
    Ok(Json(
        skills
            .update_library(&caller, skill_id, expected, payload.into())
            .await?,
    ))
}

fn require_revision(expected: Option<Uuid>) -> AppResult<Uuid> {
    expected.ok_or_else(|| {
        AppError::BadRequest(
            "expected_revision_id is required when replacing a skill revision.".into(),
        )
    })
}

async fn delete_library_json(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(skill_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    skills.delete_library(&caller, skill_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn library_workspace(
    State(skills): State<Arc<SkillUseCases>>,
    State(users): State<Arc<UserUseCases>>,
    State(config): State<Arc<AppConfig>>,
    caller: Caller,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> AppResult<Html<String>> {
    let section = library_page(&caller, &skills, &query, None, None, None).await?;
    let account = load_account(&users, caller.user_id).await?;
    let email = EmailAddress::from(account.email.as_str());
    let shell_user = workspace_user(&account, &email, &config);
    if crate::adapters::http::auth::is_htmx_request(&headers) {
        return Ok(Html(section));
    }
    let content = format!(
        r#"<main class="flex-1 overflow-auto p-6"><div class="mx-auto max-w-6xl"><div class="mb-5"><h1 class="text-2xl font-bold">Skill library</h1><p class="text-sm opacity-70">Global definitions companies can copy and adapt.</p></div>{section}</div></main>"#
    );
    Ok(Html(pages::ui_shell(&pages::UiShell {
        title: "Skill library",
        user: &shell_user,
        company: None,
        section: pages::UiSection::Dashboard,
        content: &content,
    })))
}

async fn library_skill(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(skill_id): Path<Uuid>,
) -> AppResult<Html<String>> {
    let skill = skills
        .library_skill_for(&caller, skill_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library skill not found.".into()))?;
    let draft = pages::SkillDraft::stored(&skill);
    Ok(Html(
        library_page(
            &caller,
            &skills,
            &PageQuery::default(),
            Some(&draft),
            None,
            None,
        )
        .await?,
    ))
}

async fn create_library_skill(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Form(form): Form<SkillForm>,
) -> AppResult<Response> {
    save_library(&caller, &skills, None, form).await
}

async fn update_library_skill(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(skill_id): Path<Uuid>,
    Form(form): Form<SkillForm>,
) -> AppResult<Response> {
    skills
        .library_skill_for(&caller, skill_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library skill not found.".into()))?;
    save_library(&caller, &skills, Some(skill_id), form).await
}

async fn save_library(
    caller: &Caller,
    skills: &SkillUseCases,
    skill_id: Option<Uuid>,
    form: SkillForm,
) -> AppResult<Response> {
    let draft = form.into_draft(skill_id)?;
    let write = write_from_draft(&draft);
    let saved = match skill_id {
        Some(id) => match require_revision(draft.current_revision_id) {
            Ok(expected) => skills.update_library(caller, id, expected, write).await,
            Err(error) => Err(error),
        },
        None => skills.create_library(caller, write).await,
    };
    match saved {
        Ok(_) => Ok(Html(
            library_page(
                caller,
                skills,
                &PageQuery::default(),
                None,
                None,
                Some("Skill saved."),
            )
            .await?,
        )
        .into_response()),
        Err(AppError::BadRequest(message) | AppError::Conflict(message)) => Ok(Html(
            library_page(
                caller,
                skills,
                &PageQuery::default(),
                Some(&draft),
                Some(&message),
                None,
            )
            .await?,
        )
        .into_response()),
        Err(error) => Err(error),
    }
}

async fn delete_library_skill(
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(skill_id): Path<Uuid>,
) -> AppResult<Html<String>> {
    skills.delete_library(&caller, skill_id).await?;
    Ok(Html(
        library_page(
            &caller,
            &skills,
            &PageQuery::default(),
            None,
            None,
            Some("Skill deleted."),
        )
        .await?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The body limit must admit every skill validation accepts, in its widest encoding.
    #[test]
    fn the_body_limit_admits_the_largest_valid_skill_as_json() {
        let payload = SkillPayload {
            access_level: None,
            unit_id: None,
            expected_revision_id: None,
            slug: "s".repeat(120),
            name: "\u{1}".repeat(120),
            description: "\u{1}".repeat(500),
            instructions: "\u{1}".repeat(MAX_SKILL_INSTRUCTIONS_BYTES),
            files: None,
        };
        let body = serde_json::to_vec(&payload).unwrap();
        assert!(body.len() <= SKILL_FORM_BODY_LIMIT, "{} bytes", body.len());
    }

    #[test]
    fn skill_bundle_json_capacity_retains_twenty_five_percent_headroom() {
        use crate::entities::skill_bundle::{
            MAX_SKILL_ASSET_BYTES, MAX_SKILL_FILES, MAX_SKILL_PATH_BYTES, SkillFile,
        };
        let files = (0..MAX_SKILL_FILES)
            .map(|n| {
                SkillFile::from_bytes(
                    format!("{n:02}{}", "a".repeat(MAX_SKILL_PATH_BYTES - 2)),
                    &vec![0xff; MAX_SKILL_ASSET_BYTES / MAX_SKILL_FILES],
                    true,
                )
                .unwrap()
            })
            .collect();
        let payload = SkillPayload {
            access_level: None,
            unit_id: None,
            expected_revision_id: None,
            slug: "s".repeat(120),
            name: "\u{1}".repeat(120),
            description: "\u{1}".repeat(500),
            instructions: "\u{1}".repeat(MAX_SKILL_INSTRUCTIONS_BYTES),
            files: Some(files),
        };
        let body = serde_json::to_vec(&payload).unwrap();
        let mut write: SkillWrite = payload.into();
        write.normalize().unwrap();
        assert!(
            body.len() <= SKILL_JSON_BODY_LIMIT * 3 / 4,
            "JSON capacity is approaching its bound: {} bytes",
            body.len()
        );
    }
}
