//! Webhook triggers: listing, creation, signing secrets, pause and resume, deletion.

use super::*;

pub(super) async fn list_webhooks(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
) -> AppResult<Vec<WebhookTriggerView>> {
    let sql = format!(
        "{SELECT_WEBHOOK_SQL} \
         WHERE webhook.company_id = $1 \
           AND (($3 AND webhook.channel_id IS NULL) OR webhook.channel_id = ANY($2)) \
         ORDER BY webhook.created_at DESC, webhook.id DESC \
         LIMIT 200"
    );
    let rows: Vec<WebhookRow> = sqlx::query_as(&sql)
        .bind(scope.company_id.as_uuid())
        .bind(&scope.authorized_desk_ids)
        .bind(scope.allow_company_wide)
        .fetch_all(&p.pool)
        .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub(super) async fn get_webhook(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
) -> AppResult<Option<WebhookTriggerView>> {
    match p.fetch_authorized_webhook(scope, trigger_id).await {
        Ok(view) => Ok(Some(view)),
        Err(AppError::NotFound(_)) => Ok(None),
        Err(err) => Err(err),
    }
}

pub(super) async fn create_webhook(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    input: CreateWebhookTriggerInput,
) -> AppResult<CreatedWebhookTrigger> {
    // Finding 03 #10: the checks Blueprint runs on the same fields.
    let verifier_config = validate_webhook_spec(WebhookSpec {
        verifier_kind: input.verifier_kind,
        verifier_config: &input.verifier_config,
        filter_rules: &input.filter_rules,
        input_mapping: &input.input_projection,
        idempotency_key_path: input.idempotency_key_path.as_deref(),
        max_payload_bytes: DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES,
        max_runs_per_minute: u32::try_from(input.max_runs_per_minute).unwrap_or(0),
    })
    .map_err(|err| AppError::BadRequest(format!("Invalid webhook trigger: {err}")))?;

    let cipher = p.credential_cipher()?;
    let trigger_id = WebhookTriggerId::new(Uuid::new_v4());
    let endpoint_key = generate_endpoint_key()?;
    // A provider-issued scheme mints nothing and starts paused: it cannot verify until the
    // operator sets the provider's secret, and resuming requires one.
    let (plaintext_secret, primary_envelope, status) =
        if input.verifier_kind.provider_issues_secret() {
            (None, None, ExternalTriggerStatus::Paused)
        } else {
            let plaintext = generate_webhook_secret()?;
            let ctx = CredentialContext::workflow_webhook_trigger_secret(
                scope.company_id.as_uuid(),
                trigger_id.as_uuid(),
                WebhookSecretSlot::Primary,
            );
            let envelope = cipher.seal_envelope(&ctx, &plaintext)?;
            (
                Some(plaintext),
                Some(envelope),
                ExternalTriggerStatus::Active,
            )
        };

    let mut tx = p.pool.begin().await?;
    let channel_id = PostgresPersistence::resolve_authorized_binding_channel_on(
        &mut tx,
        scope,
        input.workflow_binding_id,
    )
    .await?;

    sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
          verifier_config, encrypted_primary_secret, filter_rules, input_mapping, \
          idempotency_key_path, status, max_runs_per_minute) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $14, $13)",
    )
    .bind(trigger_id.as_uuid())
    .bind(scope.company_id.as_uuid())
    .bind(channel_id)
    .bind(input.workflow_binding_id.as_uuid())
    .bind(input.slug.as_str())
    .bind(&endpoint_key)
    .bind(input.verifier_kind.as_str())
    .bind(&verifier_config)
    .bind(&primary_envelope)
    .bind(&input.filter_rules)
    .bind(&input.input_projection)
    .bind(input.idempotency_key_path.as_deref())
    .bind(input.max_runs_per_minute)
    .bind(status.as_str())
    .execute(&mut *tx)
    .await
    .map_err(|err| match &err {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            AppError::Conflict("A webhook trigger with that slug already exists".into())
        }
        _ => AppError::from(err),
    })?;
    tx.commit().await?;

    let trigger = p.fetch_authorized_webhook(scope, trigger_id).await?;
    Ok(CreatedWebhookTrigger {
        trigger,
        plaintext_secret,
    })
}

pub(super) async fn rotate_webhook_secret(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
    grace_window: Duration,
) -> AppResult<RotatedWebhookSecret> {
    // Authorize per-unit scope BEFORE rotating secret!
    let _ = p.fetch_authorized_webhook(scope, trigger_id).await?;
    let plaintext_secret = p
        .mint_or_rotate_secret(scope.company_id, trigger_id, grace_window)
        .await?;
    let trigger = p.fetch_authorized_webhook(scope, trigger_id).await?;
    Ok(RotatedWebhookSecret {
        trigger,
        plaintext_secret,
    })
}

pub(super) async fn import_webhook_secret(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
    secret: SecretString,
    grace_window: Duration,
) -> AppResult<WebhookTriggerView> {
    // Authorize per-unit scope before touching the secret, as rotation does.
    let _ = p.fetch_authorized_webhook(scope, trigger_id).await?;
    p.import_secret(scope.company_id, trigger_id, secret, grace_window)
        .await?;
    p.fetch_authorized_webhook(scope, trigger_id).await
}

pub(super) async fn resume_webhook(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
) -> AppResult<WebhookTriggerView> {
    let existing = p.fetch_authorized_webhook(scope, trigger_id).await?;
    if !existing.has_primary_secret {
        return Err(AppError::BadRequest(
            "Set or generate a signing secret before activating this webhook".into(),
        ));
    }
    sqlx::query(
        "UPDATE workflow_webhook_triggers \
         SET status = 'active', \
             backoff_until = NULL, \
             consecutive_failures = 0, \
             last_error = NULL, \
             updated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2 \
           AND encrypted_primary_secret IS NOT NULL",
    )
    .bind(scope.company_id.as_uuid())
    .bind(trigger_id.as_uuid())
    .execute(&p.pool)
    .await?;
    p.fetch_authorized_webhook(scope, trigger_id).await
}

pub(super) async fn pause_webhook(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
) -> AppResult<WebhookTriggerView> {
    let _ = p.fetch_authorized_webhook(scope, trigger_id).await?;
    sqlx::query(
        "UPDATE workflow_webhook_triggers \
         SET status = 'paused', \
             backoff_until = NULL, \
             updated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company_id.as_uuid())
    .bind(trigger_id.as_uuid())
    .execute(&p.pool)
    .await?;
    p.fetch_authorized_webhook(scope, trigger_id).await
}

pub(super) async fn delete_webhook(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
) -> AppResult<()> {
    let _ = p.fetch_authorized_webhook(scope, trigger_id).await?;
    sqlx::query("DELETE FROM workflow_webhook_triggers WHERE company_id = $1 AND id = $2")
        .bind(scope.company_id.as_uuid())
        .bind(trigger_id.as_uuid())
        .execute(&p.pool)
        .await?;
    Ok(())
}
