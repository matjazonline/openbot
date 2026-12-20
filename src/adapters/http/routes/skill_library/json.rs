use super::*;

pub(super) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<SkillUseCases>: axum::extract::FromRef<S>,
    Arc<UserUseCases>: axum::extract::FromRef<S>,
    Arc<AppConfig>: axum::extract::FromRef<S>,
{
    Router::new()
        .route(
            "/api/skill-library",
            get(list_library_json).post(create_library_json),
        )
        .route(
            "/api/skill-library/{skill_id}",
            get(get_library_json)
                .put(update_library_json)
                .delete(delete_library_json),
        )
        .route(
            "/api/companies/{company_id}/skills",
            get(company_list).post(company_create),
        )
        .route(
            "/api/companies/{company_id}/skills/{skill_id}",
            get(company_get).put(company_update).delete(company_delete),
        )
        .route(
            "/api/companies/{company_id}/skills/{skill_id}/move",
            post(company_move),
        )
        .route(
            "/api/companies/{company_id}/skills/{skill_id}/revisions",
            get(company_revisions),
        )
        .route(
            "/api/companies/{company_id}/skills/{skill_id}/revisions/{revision_id}/restore",
            post(company_restore),
        )
        .route(
            "/api/companies/{company_id}/skills/{skill_id}/where-used",
            get(company_where_used),
        )
}

async fn company_move(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company, id)): Path<(Uuid, Uuid)>,
    Json(target): Json<crate::adapters::http::routes::unit_resources::UnitTarget>,
) -> AppResult<Json<serde_json::Value>> {
    let moved = skills
        .move_company(user.id, company, id, target.unit_id)
        .await?;
    Ok(Json(
        crate::adapters::http::routes::unit_resources::moved_json(&moved),
    ))
}

async fn company_list(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path(company): Path<Uuid>,
    Query(query): Query<PageQuery>,
) -> AppResult<Json<SkillPageResponse>> {
    Ok(Json(
        skills
            .list_company_page(user.id, company, page_request(&query)?)
            .await?
            .into(),
    ))
}

async fn company_get(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Skill>> {
    Ok(Json(
        skills
            .get_company(user.id, company, id)
            .await?
            .ok_or_else(missing)?,
    ))
}

async fn company_create(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path(company): Path<Uuid>,
    Json(payload): Json<SkillPayload>,
) -> AppResult<(StatusCode, Json<Skill>)> {
    let unit = payload.unit_id;
    Ok((
        StatusCode::CREATED,
        Json(
            skills
                .create_company(user.id, company, unit, payload.into())
                .await?,
        ),
    ))
}

async fn company_update(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company, id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<SkillPayload>,
) -> AppResult<Json<Skill>> {
    let expected = payload.expected_revision_id.ok_or_else(|| {
        AppError::BadRequest(
            "expected_revision_id is required when updating a company skill.".into(),
        )
    })?;
    Ok(Json(
        skills
            .update_company(user.id, company, id, expected, payload.into())
            .await?,
    ))
}

#[derive(Deserialize)]
struct RestorePayload {
    expected_revision_id: Uuid,
}

async fn company_revisions(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company, id)): Path<(Uuid, Uuid)>,
    Query(query): Query<PageQuery>,
) -> AppResult<Json<crate::entities::skill::SkillRevisionPage>> {
    Ok(Json(
        skills
            .list_revisions(user.id, company, id, query.revision_before)
            .await?,
    ))
}

async fn company_restore(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company, id, revision_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(payload): Json<RestorePayload>,
) -> AppResult<Json<Skill>> {
    Ok(Json(
        skills
            .restore_company(
                user.id,
                company,
                id,
                payload.expected_revision_id,
                revision_id,
            )
            .await?,
    ))
}

async fn company_where_used(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<crate::entities::skill::SkillWhereUsed>> {
    Ok(Json(skills.where_used(user.id, company, id).await?))
}

async fn company_delete(
    State(skills): State<Arc<SkillUseCases>>,
    user: AuthenticatedUser,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    skills.delete_company(user.id, company, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn missing() -> AppError {
    AppError::NotFound("Skill not found in this company.".into())
}
