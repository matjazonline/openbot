//! External trigger Blueprint apply steps (plan/.archive/07-external-event-triggers 01B):
//! creates and updates `workflow_webhook_triggers` and `workflow_change_watchers` inside the
//! blueprint apply savepoint. Newly imported webhook triggers always start `paused` with `NULL`
//! signing secrets and a freshly generated high-entropy `endpoint_key`; updates preserve existing
//! secrets, `endpoint_key`, and status.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context, unbound};
use crate::adapters::persistence::department::require_active_desk_on;
use crate::adapters::persistence::workflow;
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::operation::{
    BindingRef, ChangeWatcherChanges, NewChangeWatcher, NewWebhookTrigger, WebhookTriggerChanges,
};
use crate::application::workflow::{RelatedAssociation, RelatedChannelId};

async fn authorize_desk_trigger(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    desk_id: Uuid,
) -> AppResult<()> {
    if let Some(setup) = context.setup {
        let unit: Uuid =
            sqlx::query_scalar("SELECT department_id FROM channels WHERE company_id=$1 AND id=$2")
                .bind(context.company().as_uuid())
                .bind(desk_id)
                .fetch_one(&mut **tx)
                .await?;
        setup
            .authority
            .verify_unit_on(
                tx,
                context.company(),
                context.actor(),
                crate::entities::department::DepartmentId::new(unit),
            )
            .await?;
    } else {
        let association = RelatedAssociation::Channel(RelatedChannelId::new(desk_id));
        workflow::management::authorize_association_on(
            tx,
            context.company(),
            context.actor(),
            association,
        )
        .await?;
        workflow::association::authorize_association(
            tx,
            context.company(),
            context.actor(),
            association,
        )
        .await?;
    }
    require_active_desk_on(tx, context.company(), desk_id).await?;
    Ok(())
}

fn resolve_binding(
    context: &Context<'_>,
    bound: &Bound,
    binding: BindingRef,
) -> AppResult<(Uuid, Uuid)> {
    match binding {
        BindingRef::Existing(id) => {
            let live = context
                .inputs
                .bindings
                .iter()
                .find(|candidate| candidate.id == id)
                .ok_or_else(unbound)?;
            Ok((id, live.desk))
        }
        BindingRef::New(index) => bound
            .bindings
            .get(index as usize)
            .copied()
            .ok_or_else(unbound),
    }
}

fn generate_endpoint_key() -> AppResult<String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| AppError::Internal("Failed to generate webhook endpoint key".into()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(super) async fn create_webhook(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    binding: BindingRef,
    webhook: &NewWebhookTrigger,
) -> AppResult<()> {
    let (binding_id, desk_id) = resolve_binding(context, bound, binding)?;
    authorize_desk_trigger(tx, context, desk_id).await?;
    let endpoint_key = generate_endpoint_key()?;
    let filter_rules = serde_json::Value::Array(webhook.filter_rules.clone());
    sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
          verifier_config, encrypted_primary_secret, encrypted_secondary_secret, \
          secondary_expires_at, filter_rules, input_mapping, idempotency_key_path, \
          max_payload_bytes, status, max_runs_per_minute, retention_days, max_dedup_rows) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NULL, NULL, NULL, $9, $10, $11, $12, 'paused', \
                 $13, $14, $15)",
    )
    .bind(Uuid::new_v4())
    .bind(context.company().as_uuid())
    .bind(desk_id)
    .bind(binding_id)
    .bind(webhook.slug.as_str())
    .bind(endpoint_key)
    .bind(webhook.verifier.as_str())
    .bind(&webhook.verifier_config)
    .bind(filter_rules)
    .bind(&webhook.input_mapping)
    .bind(webhook.idempotency_key_path.as_deref())
    .bind(i32::try_from(webhook.max_payload_bytes).map_err(|_| unbound())?)
    .bind(i32::try_from(webhook.max_runs_per_minute).map_err(|_| unbound())?)
    .bind(i32::try_from(webhook.retention_days).map_err(|_| unbound())?)
    .bind(i32::try_from(webhook.max_dedup_rows).map_err(|_| unbound())?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Update portable fields only; preserves existing `endpoint_key`, encrypted secrets, and `status`.
pub(super) async fn update_webhook(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    webhook_id: Uuid,
    changes: &WebhookTriggerChanges,
) -> AppResult<()> {
    let live = context
        .inputs
        .webhooks
        .iter()
        .find(|candidate| candidate.id == webhook_id)
        .ok_or_else(unbound)?;
    authorize_desk_trigger(tx, context, live.desk).await?;
    let verifier = changes
        .verifier
        .as_ref()
        .map_or(live.verifier, |change| change.to);
    let verifier_config = changes
        .verifier_config
        .as_ref()
        .map_or(&live.verifier_config, |change| &change.to);
    let filter_rules = serde_json::Value::Array(
        changes
            .filter_rules
            .as_ref()
            .map_or_else(|| live.filter_rules.clone(), |change| change.to.clone()),
    );
    let input_mapping = changes
        .input_mapping
        .as_ref()
        .map_or(&live.input_mapping, |change| &change.to);
    let idempotency_key_path = changes
        .idempotency_key_path
        .as_ref()
        .map_or(live.idempotency_key_path.as_deref(), |change| {
            change.to.as_deref()
        });
    let max_payload_bytes = changes
        .max_payload_bytes
        .as_ref()
        .map_or(live.max_payload_bytes, |change| change.to);
    let max_runs_per_minute = changes
        .max_runs_per_minute
        .as_ref()
        .map_or(live.max_runs_per_minute, |change| change.to);
    let retention_days = changes
        .retention_days
        .as_ref()
        .map_or(live.retention_days, |change| change.to);
    let max_dedup_rows = changes
        .max_dedup_rows
        .as_ref()
        .map_or(live.max_dedup_rows, |change| change.to);

    let updated = sqlx::query(
        "UPDATE workflow_webhook_triggers \
         SET verifier_kind = $3, verifier_config = $4, filter_rules = $5, input_mapping = $6, \
             idempotency_key_path = $7, max_payload_bytes = $8, max_runs_per_minute = $9, \
             retention_days = $10, max_dedup_rows = $11, updated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(context.company().as_uuid())
    .bind(webhook_id)
    .bind(verifier.as_str())
    .bind(verifier_config)
    .bind(filter_rules)
    .bind(input_mapping)
    .bind(idempotency_key_path)
    .bind(i32::try_from(max_payload_bytes).map_err(|_| unbound())?)
    .bind(i32::try_from(max_runs_per_minute).map_err(|_| unbound())?)
    .bind(i32::try_from(retention_days).map_err(|_| unbound())?)
    .bind(i32::try_from(max_dedup_rows).map_err(|_| unbound())?)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(unbound());
    }
    Ok(())
}

pub(super) async fn create_watcher(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    binding: BindingRef,
    watcher: &NewChangeWatcher,
) -> AppResult<()> {
    let (binding_id, desk_id) = resolve_binding(context, bound, binding)?;
    authorize_desk_trigger(tx, context, desk_id).await?;
    let status = if watcher.enabled { "active" } else { "paused" };
    sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, query_template_json, timezone, check_interval_seconds, diff_mode, \
          diff_config, seed_without_firing, emit_on_no_change, max_runs_per_poll, status, \
          max_runs_per_minute, retention_days, max_seen_items) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, \
                 $18, $19, $20)",
    )
    .bind(Uuid::new_v4())
    .bind(context.company().as_uuid())
    .bind(desk_id)
    .bind(binding_id)
    .bind(watcher.slug.as_str())
    .bind(watcher.source_kind.as_str())
    .bind(watcher.connection_slug.as_str())
    .bind(watcher.operation_name.as_str())
    .bind(&watcher.query_template)
    .bind(watcher.timezone.to_string())
    .bind(i32::try_from(watcher.check_interval_seconds).map_err(|_| unbound())?)
    .bind(watcher.diff_mode.as_str())
    .bind(&watcher.diff_config)
    .bind(watcher.seed_without_firing)
    .bind(watcher.emit_on_no_change)
    .bind(i32::try_from(watcher.max_runs_per_poll).map_err(|_| unbound())?)
    .bind(status)
    .bind(i32::try_from(watcher.max_runs_per_minute).map_err(|_| unbound())?)
    .bind(i32::try_from(watcher.retention_days).map_err(|_| unbound())?)
    .bind(i32::try_from(watcher.max_seen_items).map_err(|_| unbound())?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn update_watcher(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    watcher_id: Uuid,
    changes: &ChangeWatcherChanges,
) -> AppResult<()> {
    let live = context
        .inputs
        .watchers
        .iter()
        .find(|candidate| candidate.id == watcher_id)
        .ok_or_else(unbound)?;
    authorize_desk_trigger(tx, context, live.desk).await?;
    let source_kind = changes
        .source_kind
        .as_ref()
        .map_or(live.source_kind, |change| change.to);
    let connection_slug = changes
        .connection_slug
        .as_ref()
        .map_or(live.connection_slug.as_str(), |change| change.to.as_str());
    let operation_name = changes
        .operation_name
        .as_ref()
        .map_or(live.operation_name.as_str(), |change| change.to.as_str());
    let query_template = changes
        .query_template
        .as_ref()
        .map_or(&live.query_template, |change| &change.to);
    let timezone = changes
        .timezone
        .as_ref()
        .map_or(live.timezone, |change| change.to);
    let check_interval_seconds = changes
        .check_interval_seconds
        .as_ref()
        .map_or(live.check_interval_seconds, |change| change.to);
    let diff_mode = changes
        .diff_mode
        .as_ref()
        .map_or(live.diff_mode, |change| change.to);
    let diff_config = changes
        .diff_config
        .as_ref()
        .map_or(&live.diff_config, |change| &change.to);
    let seed_without_firing = changes
        .seed_without_firing
        .as_ref()
        .map_or(live.seed_without_firing, |change| change.to);
    let emit_on_no_change = changes
        .emit_on_no_change
        .as_ref()
        .map_or(live.emit_on_no_change, |change| change.to);
    let max_runs_per_poll = changes
        .max_runs_per_poll
        .as_ref()
        .map_or(live.max_runs_per_poll, |change| change.to);
    let max_runs_per_minute = changes
        .max_runs_per_minute
        .as_ref()
        .map_or(live.max_runs_per_minute, |change| change.to);
    let retention_days = changes
        .retention_days
        .as_ref()
        .map_or(live.retention_days, |change| change.to);
    let max_seen_items = changes
        .max_seen_items
        .as_ref()
        .map_or(live.max_seen_items, |change| change.to);

    // Finding 03 #9: a watcher reading another source, or comparing it differently, starts again
    // as if new. The update takes the row lock first and clears the lease, so a poll in flight
    // fails its fenced commit; the seen items are deleted after, which also removes any that a
    // commit holding the row ahead of this update wrote.
    let reseed = changes.redefines_source();
    let updated = sqlx::query(
        "UPDATE workflow_change_watchers \
         SET source_kind = $3, connection_slug = $4, operation_name = $5, \
             query_template_json = $6, timezone = $7, check_interval_seconds = $8, \
             diff_mode = $9, diff_config = $10, seed_without_firing = $11, \
             emit_on_no_change = $12, max_runs_per_poll = $13, max_runs_per_minute = $14, \
             retention_days = $15, max_seen_items = $16, \
             baseline_seeded_at = CASE WHEN $17 THEN NULL ELSE baseline_seeded_at END, \
             last_snapshot_digest = CASE WHEN $17 THEN NULL ELSE last_snapshot_digest END, \
             cursor_value = CASE WHEN $17 THEN NULL ELSE cursor_value END, \
             source_watermark_at = CASE WHEN $17 THEN NULL ELSE source_watermark_at END, \
             lease_owner_worker_id = CASE WHEN $17 THEN NULL ELSE lease_owner_worker_id END, \
             lease_generation = CASE WHEN $17 THEN NULL ELSE lease_generation END, \
             lease_expires_at = CASE WHEN $17 THEN NULL ELSE lease_expires_at END, \
             next_check_at = CASE WHEN $17 THEN clock_timestamp() ELSE next_check_at END, \
             updated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(context.company().as_uuid())
    .bind(watcher_id)
    .bind(source_kind.as_str())
    .bind(connection_slug)
    .bind(operation_name)
    .bind(query_template)
    .bind(timezone.to_string())
    .bind(i32::try_from(check_interval_seconds).map_err(|_| unbound())?)
    .bind(diff_mode.as_str())
    .bind(diff_config)
    .bind(seed_without_firing)
    .bind(emit_on_no_change)
    .bind(i32::try_from(max_runs_per_poll).map_err(|_| unbound())?)
    .bind(i32::try_from(max_runs_per_minute).map_err(|_| unbound())?)
    .bind(i32::try_from(retention_days).map_err(|_| unbound())?)
    .bind(i32::try_from(max_seen_items).map_err(|_| unbound())?)
    .bind(reseed)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(unbound());
    }
    if reseed {
        sqlx::query("DELETE FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2")
            .bind(context.company().as_uuid())
            .bind(watcher_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

pub(super) async fn set_watcher_enabled(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    watcher_id: Uuid,
    enabled: bool,
) -> AppResult<()> {
    let live = context
        .inputs
        .watchers
        .iter()
        .find(|candidate| candidate.id == watcher_id)
        .ok_or_else(unbound)?;
    authorize_desk_trigger(tx, context, live.desk).await?;
    let status = if enabled { "active" } else { "paused" };
    let updated = sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = $3, backoff_until = NULL, lease_owner_worker_id = NULL, \
             lease_generation = NULL, lease_expires_at = NULL, updated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(context.company().as_uuid())
    .bind(watcher_id)
    .bind(status)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(unbound());
    }
    Ok(())
}

/// The first watcher the plan starts whose operation is not one it may poll, with the index of
/// the step that started it (finding 03 #10, D11 r2).
///
/// A watcher is started by the plan when it is created enabled, enabled, or redefined
/// (`redefines_source`). Each is read back after every step has run and checked only if it is
/// active then, so the check sees the connections and operations the same document created.
pub(super) async fn verify_started_watchers(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    steps: &[crate::application::blueprint::operation::Step],
) -> AppResult<Option<(usize, AppError)>> {
    use crate::application::blueprint::operation::Operation;
    for (index, step) in steps.iter().enumerate() {
        let (id, slug) = match &step.operation {
            Operation::CreateChangeWatcher { watcher, .. } if watcher.enabled => {
                (None, Some(watcher.slug.as_str()))
            }
            Operation::SetChangeWatcherEnabled {
                watcher,
                enabled: true,
            } => (Some(*watcher), None),
            Operation::UpdateChangeWatcher { watcher, changes } if changes.redefines_source() => {
                (Some(*watcher), None)
            }
            _ => continue,
        };
        let row: Option<(Option<Uuid>, String, String, String, String, String)> = sqlx::query_as(
            "SELECT channel_id, slug, status, source_kind, connection_slug, operation_name \
             FROM workflow_change_watchers \
             WHERE company_id = $1 AND (id = $2 OR slug = $3)",
        )
        .bind(context.company().as_uuid())
        .bind(id)
        .bind(slug)
        .fetch_optional(&mut **tx)
        .await?;
        let Some((channel, slug, status, source_kind, connection, operation)) = row else {
            continue;
        };
        let status: crate::domain::workflow::ExternalTriggerStatus = status
            .parse()
            .map_err(|_| AppError::Database("Invalid watcher status".into()))?;
        if status != crate::domain::workflow::ExternalTriggerStatus::Active {
            continue;
        }
        let source_kind = source_kind
            .parse()
            .map_err(|_| AppError::Database("Invalid watcher source_kind".into()))?;
        match crate::adapters::persistence::PostgresPersistence::verify_read_only_operation_on(
            tx,
            context.company(),
            channel,
            source_kind,
            &connection,
            &operation,
        )
        .await
        {
            Ok(()) => {}
            Err(AppError::BadRequest(reason) | AppError::Forbidden(reason)) => {
                return Ok(Some((
                    index,
                    AppError::BadRequest(format!("Change-watcher `{slug}` cannot start: {reason}")),
                )));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}
