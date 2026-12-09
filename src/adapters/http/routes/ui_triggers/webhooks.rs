//! Webhook trigger handlers: create, signing secrets, detail, pause and resume, delete, dry run.

use super::*;

pub(super) async fn new_webhook_form(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let bindings = ws
        .workflow
        .triggers_admin()
        .list_eligible_bindings(&scope)
        .await?;
    Ok(Html(pages::webhook_create_form_pane(
        &WebhookCreateFormProps {
            company_id: access.company.id,
            bindings: &bindings,
            error: None,
        },
    )))
}

pub(super) async fn create_webhook(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<CreateWebhookForm>,
) -> AppResult<Response> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();

    let parsed = (|| -> AppResult<CreateWebhookTriggerInput> {
        let slug = TriggerSlug::parse(form.slug.trim())
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let verifier_kind: WebhookVerifierKind = form
            .verifier_kind
            .trim()
            .parse()
            .map_err(|_| AppError::BadRequest("Unknown verifier preset".into()))?;
        let filter_rules: Value = if form.filter_rules.trim().is_empty() {
            json!([])
        } else {
            serde_json::from_str(&form.filter_rules)
                .map_err(|err| AppError::BadRequest(format!("Invalid filter_rules JSON: {err}")))?
        };
        let input_projection: Value = if form.input_projection.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&form.input_projection).map_err(|err| {
                AppError::BadRequest(format!("Invalid input_projection JSON: {err}"))
            })?
        };
        let idempotency_key_path = form
            .idempotency_key_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let verifier_config = if verifier_kind == WebhookVerifierKind::GenericHmacSha256 {
            generic_verifier_config(&form)?
        } else {
            json!({})
        };
        Ok(CreateWebhookTriggerInput {
            workflow_binding_id: WorkflowBindingId::new(form.workflow_binding_id),
            slug,
            verifier_kind,
            verifier_config,
            filter_rules,
            input_projection,
            idempotency_key_path,
            max_runs_per_minute: form.max_runs_per_minute,
        })
    })();

    let input = match parsed {
        Ok(input) => input,
        Err(err) => {
            let bindings = admin.list_eligible_bindings(&scope).await?;
            return Ok(
                Html(pages::webhook_create_form_pane(&WebhookCreateFormProps {
                    company_id: access.company.id,
                    bindings: &bindings,
                    error: Some(&err.to_string()),
                }))
                .into_response(),
            );
        }
    };

    let created = admin.create_webhook(&scope, input).await?;
    let base = ws.public_base_url();
    let endpoint_url = format!(
        "{base}/hooks/{}/{}",
        access.company.slug, created.trigger.endpoint_key
    );
    let html = pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &base,
        webhook: &created.trigger,
        deliveries: &[],
        reveal: created
            .plaintext_secret
            .as_ref()
            .map(|secret| OneTimeSecretReveal {
                title: "Webhook created — save your signing secret",
                plaintext_secret: secret.expose_secret(),
                webhook_url: &endpoint_url,
                grace_note: None,
            }),
        notice: created.plaintext_secret.is_none().then_some(
            "Webhook created and paused. Add the endpoint URL at the provider, set the signing \
             secret it shows, then activate the trigger.",
        ),
        error: None,
    });
    Ok(no_store_html(html))
}

/// Sets a signing secret the provider issued (finding 03 #4). A refused secret re-renders the
/// pane with the reason; the secret itself is never echoed.
pub(super) async fn set_webhook_secret(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<SetWebhookSecretForm>,
) -> AppResult<Response> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let grace = Duration::from_secs(form.grace_hours.min(168) * 3600);
    let secret = SecretString::from(form.secret);
    let admin = ws.workflow.triggers_admin();
    let trigger_id = WebhookTriggerId::new(id);
    let (webhook, notice, error) = match admin
        .import_webhook_secret(&scope, trigger_id, secret, grace)
        .await
    {
        Ok(webhook) => {
            let notice = if webhook.status == ExternalTriggerStatus::Active {
                "Signing secret saved."
            } else {
                "Signing secret saved. Activate the trigger to start receiving deliveries."
            };
            (webhook, Some(notice), None)
        }
        Err(AppError::BadRequest(reason)) => {
            let Some(webhook) = admin.get_webhook(&scope, trigger_id).await? else {
                return Err(AppError::NotFound("Webhook trigger not found".into()));
            };
            (webhook, None, Some(reason))
        }
        Err(other) => return Err(other),
    };
    let deliveries = admin
        .list_recent_webhook_deliveries(&scope, webhook.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let html = pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &ws.public_base_url(),
        webhook: &webhook,
        deliveries: &deliveries,
        reveal: None,
        notice,
        error: error.as_deref(),
    });
    Ok(no_store_html(html))
}

pub(super) async fn webhook_detail(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let Some(webhook) = admin.get_webhook(&scope, WebhookTriggerId::new(id)).await? else {
        return Err(AppError::NotFound("Webhook trigger not found".into()));
    };
    let deliveries = admin
        .list_recent_webhook_deliveries(&scope, webhook.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    Ok(Html(pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &ws.public_base_url(),
        webhook: &webhook,
        deliveries: &deliveries,
        reveal: None,
        notice: None,
        error: None,
    })))
}

pub(super) async fn rotate_webhook(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<RotateWebhookForm>,
) -> AppResult<Response> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let grace_hours = form.grace_hours.min(168);
    let grace = Duration::from_secs(grace_hours * 3600);
    let admin = ws.workflow.triggers_admin();
    let rotated = admin
        .rotate_webhook_secret(&scope, WebhookTriggerId::new(id), grace)
        .await?;
    let deliveries = admin
        .list_recent_webhook_deliveries(&scope, rotated.trigger.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let base = ws.public_base_url();
    let endpoint_url = format!(
        "{base}/hooks/{}/{}",
        access.company.slug, rotated.trigger.endpoint_key
    );
    let grace_note = if grace_hours > 0 {
        format!(
            "Previous secret remains valid as secondary for {grace_hours}h while you update your provider."
        )
    } else {
        "Previous secret was revoked immediately (0h grace window).".to_owned()
    };
    let html = pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &base,
        webhook: &rotated.trigger,
        deliveries: &deliveries,
        reveal: Some(OneTimeSecretReveal {
            title: "Signing secret rotated — save your new secret",
            plaintext_secret: rotated.plaintext_secret.expose_secret(),
            webhook_url: &endpoint_url,
            grace_note: Some(&grace_note),
        }),
        notice: None,
        error: None,
    });
    Ok(no_store_html(html))
}

pub(super) async fn toggle_webhook(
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
    let webhook = if activate {
        admin
            .resume_webhook(&scope, WebhookTriggerId::new(id))
            .await?
    } else {
        admin
            .pause_webhook(&scope, WebhookTriggerId::new(id))
            .await?
    };
    let deliveries = admin
        .list_recent_webhook_deliveries(&scope, webhook.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let notice = if activate {
        "Webhook trigger activated."
    } else {
        "Webhook trigger paused."
    };
    Ok(Html(pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &ws.public_base_url(),
        webhook: &webhook,
        deliveries: &deliveries,
        reveal: None,
        notice: Some(notice),
        error: None,
    })))
}

pub(super) async fn delete_webhook(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    ws.workflow
        .triggers_admin()
        .delete_webhook(&scope, WebhookTriggerId::new(id))
        .await?;
    Ok(Html(pages::triggers_empty_detail(access.company.id)))
}

pub(super) async fn dry_run_webhook(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<WebhookDryRunForm>,
) -> AppResult<Html<String>> {
    let (_, _, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    if form.sample_payload.len() > MAX_DRY_RUN_PAYLOAD_BYTES {
        return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
            "Sample payload exceeds maximum size of {MAX_DRY_RUN_PAYLOAD_BYTES} bytes"
        ))));
    }
    let trimmed_headers = form
        .sample_headers
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(raw) = trimmed_headers
        && raw.len() > MAX_DRY_RUN_HEADERS_BYTES
    {
        return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
            "Sample headers exceed maximum size of {MAX_DRY_RUN_HEADERS_BYTES} bytes"
        ))));
    }
    let sample_payload: Value = match serde_json::from_str(&form.sample_payload) {
        Ok(val) => val,
        Err(err) => {
            return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
                "Invalid JSON payload: {err}"
            ))));
        }
    };
    let sample_headers: Value = match trimmed_headers {
        None => json!({}),
        Some(raw) => match serde_json::from_str(raw) {
            Ok(val) => val,
            Err(err) => {
                return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
                    "Invalid JSON headers: {err}"
                ))));
            }
        },
    };
    let result = ws
        .workflow
        .triggers_admin()
        .dry_run_webhook(
            &scope,
            WebhookTriggerId::new(id),
            &sample_payload,
            &sample_headers,
        )
        .await?;
    Ok(Html(pages::webhook_dry_run_fragment(&result)))
}
