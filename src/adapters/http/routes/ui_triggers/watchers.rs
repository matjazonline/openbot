//! Change-watcher handlers: create, detail, pause and resume, delete, dry run, reset skipped.

use super::*;

pub(super) async fn new_watcher_form(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let bindings = admin.list_eligible_bindings(&scope).await?;
    let operations = admin.list_read_only_operations(&scope).await?;
    Ok(Html(pages::watcher_create_form_pane(
        &WatcherCreateFormProps {
            company_id: access.company.id,
            bindings: &bindings,
            operations: &operations,
            error: None,
        },
    )))
}

pub(super) async fn create_watcher(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<CreateWatcherForm>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();

    let parsed = (|| -> AppResult<CreateChangeWatcherInput> {
        let slug = TriggerSlug::parse(form.slug.trim())
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let mut parts = form.operation_ref.splitn(3, '|');
        let kind_raw = parts
            .next()
            .ok_or_else(|| AppError::BadRequest("Missing operation source kind".into()))?;
        let conn_raw = parts
            .next()
            .ok_or_else(|| AppError::BadRequest("Missing connection slug".into()))?;
        let op_raw = parts
            .next()
            .ok_or_else(|| AppError::BadRequest("Missing operation name".into()))?;
        let source_kind: ChangeWatchSourceKind = kind_raw
            .parse()
            .map_err(|_| AppError::BadRequest("Invalid source_kind".into()))?;
        let connection_slug = TriggerConnectionSlug::parse(conn_raw)
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let operation_name = TriggerOperationName::parse(op_raw)
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let timezone: ScheduleTimezone = form
            .timezone
            .trim()
            .parse()
            .map_err(|err: String| AppError::BadRequest(err))?;
        let diff_mode: ChangeWatchDiffModeKind = form
            .diff_mode
            .trim()
            .parse()
            .map_err(|_| AppError::BadRequest("Invalid diff_mode".into()))?;
        let query_template_json: Value = serde_json::from_str(&form.query_template_json)
            .map_err(|err| AppError::BadRequest(format!("Invalid query_template JSON: {err}")))?;
        let diff_config: Value = serde_json::from_str(&form.diff_config)
            .map_err(|err| AppError::BadRequest(format!("Invalid diff_config JSON: {err}")))?;

        Ok(CreateChangeWatcherInput {
            workflow_binding_id: WorkflowBindingId::new(form.workflow_binding_id),
            slug,
            source_kind,
            connection_slug,
            operation_name,
            query_template_json,
            timezone,
            check_interval_seconds: form.check_interval_seconds,
            diff_mode,
            diff_config,
            seed_without_firing: form.seed_without_firing.is_some(),
            emit_on_no_change: form.emit_on_no_change.is_some(),
            max_runs_per_poll: form.max_runs_per_poll,
        })
    })();

    let input = match parsed {
        Ok(input) => input,
        Err(err) => {
            let bindings = admin.list_eligible_bindings(&scope).await?;
            let operations = admin.list_read_only_operations(&scope).await?;
            return Ok(Html(pages::watcher_create_form_pane(
                &WatcherCreateFormProps {
                    company_id: access.company.id,
                    bindings: &bindings,
                    operations: &operations,
                    error: Some(&err.to_string()),
                },
            )));
        }
    };

    let created = admin.create_watcher(&scope, input).await?;
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &created,
        polls: &[],
        seen_items: &[],
        notice: Some("Change-watcher created."),
        error: None,
    })))
}

pub(super) async fn watcher_detail(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let Some(watcher) = admin.get_watcher(&scope, ChangeWatcherId::new(id)).await? else {
        return Err(AppError::NotFound("Change-watcher not found".into()));
    };
    let polls = admin
        .list_recent_watcher_polls(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let seen_items = admin
        .list_watcher_seen_items(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &watcher,
        polls: &polls,
        seen_items: &seen_items,
        notice: None,
        error: None,
    })))
}

pub(super) async fn toggle_watcher(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ToggleTriggerForm>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let activate = match form.action.as_str() {
        "activate" => true,
        "pause" => false,
        _ => return Err(AppError::BadRequest("Invalid toggle action".into())),
    };
    let admin = ws.workflow.triggers_admin();
    let watcher = if activate {
        admin
            .resume_watcher(&scope, ChangeWatcherId::new(id))
            .await?
    } else {
        admin
            .pause_watcher(&scope, ChangeWatcherId::new(id))
            .await?
    };
    let polls = admin
        .list_recent_watcher_polls(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let seen_items = admin
        .list_watcher_seen_items(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let notice = if activate {
        "Change-watcher resumed."
    } else {
        "Change-watcher paused."
    };
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &watcher,
        polls: &polls,
        seen_items: &seen_items,
        notice: Some(notice),
        error: None,
    })))
}

pub(super) async fn delete_watcher(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    ws.workflow
        .triggers_admin()
        .delete_watcher(&scope, ChangeWatcherId::new(id))
        .await?;
    Ok(Html(pages::triggers_empty_detail(access.company.id)))
}

pub(super) async fn dry_run_watcher(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, _, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let cancel = CancellationToken::new();
    match ws
        .workflow
        .dry_run_watcher(&scope, ChangeWatcherId::new(id), &cancel)
        .await
    {
        Ok(result) => Ok(Html(pages::watcher_dry_run_fragment(&result))),
        // Finding 03 #17: only author-facing refusals are rendered; anything else (database,
        // cipher, internal) propagates as the sanitized error response.
        Err(AppError::BadRequest(message)) => {
            Ok(Html(pages::trigger_dry_run_error_fragment(&message)))
        }
        Err(err) => Err(err),
    }
}

pub(super) async fn reset_watcher_skipped_items(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ResetSkippedForm>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let watcher_id = ChangeWatcherId::new(id);
    let reset_count = admin
        .reset_watcher_skipped_items(&scope, watcher_id, form.item_key.as_deref())
        .await?;
    let Some(watcher) = admin.get_watcher(&scope, watcher_id).await? else {
        return Err(AppError::NotFound("Change-watcher not found".into()));
    };
    let polls = admin
        .list_recent_watcher_polls(&scope, watcher_id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let seen_items = admin
        .list_watcher_seen_items(&scope, watcher_id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let notice = format!("Reset {reset_count} skipped item(s).");
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &watcher,
        polls: &polls,
        seen_items: &seen_items,
        notice: Some(&notice),
        error: None,
    })))
}
