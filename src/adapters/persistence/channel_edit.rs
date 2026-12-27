//! Saving a channel edit under the channel's gate.
//!
//! One transaction, in this order, so a failure anywhere leaves the channel exactly as it was:
//!
//! 1. the actor account, then company and applicable desk ownership locks;
//! 2. the channel's gate, exclusively ([`crate::adapters::persistence::channel_gate`]), so no
//!    inbound commit admits a message against settings this edit is replacing;
//! 3. the channel row, re-checked against the tenant;
//! 4. the channel settings, slugs, email binding and allowlist grants, moving the settings
//!    revision on so a message routed against the old ones is refused at its commit;
//! 5. current followed reviewer assignments, preserving the proposal and original context.
//!
//! The whole operation runs under an explicit time budget, so an edit that cannot take its locks
//! is refused with nothing changed rather than left waiting.

use std::time::{Duration, Instant};

use sqlx::{PgPool, Postgres, Transaction};
use tracing::warn;
use uuid::Uuid;

use super::{
    channel::write_channel_settings_on,
    channel_gate::{ChannelGateAccess, ChannelGateKey, acquire_channel_gate_on},
    department_desks::{prelock_ownership_on, sync_desk_grants_on},
};
use crate::app_error::AppError;
use crate::app_error::AppResult;
use crate::application::ports::channel::ChannelUpdate;
use crate::domain::workflow::CompanyId;
use crate::use_cases::channel::channel_not_found;

/// The bounds one channel edit must finish inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditBudget {
    pub(crate) lock_timeout: Duration,
    /// For the whole transaction, not per statement: a long series of individually quick
    /// statements must not be able to run on indefinitely.
    pub(crate) deadline: Duration,
}

impl EditBudget {
    pub(crate) const DEFAULT: Self = Self {
        lock_timeout: Duration::from_secs(2),
        deadline: Duration::from_secs(30),
    };

    /// This budget, ending within `remaining` (a blueprint apply's hold).
    pub(crate) fn within(self, remaining: Duration) -> Self {
        let remaining = remaining.max(Duration::from_millis(1));
        Self {
            lock_timeout: self.lock_timeout.min(remaining),
            deadline: self.deadline.min(remaining),
        }
    }
}

/// Save the edit, inside `budget`.
pub(crate) async fn update_channel_within(
    pool: &PgPool,
    request: ChannelUpdate,
    budget: EditBudget,
) -> AppResult<i64> {
    let started = Instant::now();
    let (company_id, channel_id) = (request.company_id, request.channel_id);
    let mut tx = pool.begin().await.map_err(AppError::from)?;
    let applied = tokio::time::timeout(
        budget.deadline,
        update_channel_on(&mut tx, &request, budget),
    )
    .await;
    let duration_ms = started.elapsed().as_millis() as u64;

    let error = match applied {
        Ok(Ok(count)) => {
            tx.commit().await?;
            return Ok(count);
        }

        // A statement or lock wait reaching the bounds `bound_statements_on` set.
        Ok(Err(AppError::DatabaseTimeout(detail))) => AppError::Timeout(format!(
            "Saving this channel waited too long for work already in progress, so nothing was \
             changed. Try again shortly. ({detail})"
        )),
        Ok(Err(error)) => error,
        Err(_elapsed) => AppError::Timeout(format!(
            "Saving this channel took longer than {} seconds, so nothing was changed. \
             Try again shortly.",
            budget.deadline.as_secs()
        )),
    };
    // Explicit, rather than left to the drop: the caller is told the edit did not happen, and a
    // rollback that itself fails is worth knowing about.
    if let Err(rollback) = tx.rollback().await {
        warn!(%company_id, %channel_id, error = %rollback, "Could not roll back a failed channel edit");
    }
    warn!(
        %company_id,
        %channel_id,
        outcome = edit_failure_kind(&error),
        duration_ms,
        "A channel edit was refused and rolled back"
    );
    Err(error)
}

/// The log label for a refused edit.
fn edit_failure_kind(error: &AppError) -> &'static str {
    match error {
        AppError::Timeout(_) => "timeout",
        AppError::Conflict(_) => "refused",
        AppError::NotFound(_) => "not_found",
        _ => "error",
    }
}

/// The edit itself, on the caller's transaction. Commits nothing.
pub(crate) async fn update_channel_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ChannelUpdate,
    budget: EditBudget,
) -> AppResult<i64> {
    edit_on(tx, request, budget, None).await
}

pub(in crate::adapters::persistence) async fn update_setup_channel_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ChannelUpdate,
    budget: EditBudget,
    proof: &super::company::sandbox::BindingSetupAuthority,
) -> AppResult<i64> {
    edit_on(tx, request, budget, Some(proof)).await
}

async fn edit_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ChannelUpdate,
    budget: EditBudget,
    proof: Option<&super::company::sandbox::BindingSetupAuthority>,
) -> AppResult<i64> {
    bound_statements_on(tx, budget).await?;
    let company = CompanyId::new(request.company_id);
    if proof.is_none() {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id=$1 FOR SHARE")
            .bind(request.actor.user_id())
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(channel_not_found)?;
        super::workflow::authority::authorize_person_with_locks(
            tx,
            company,
            request.actor,
            super::workflow::row_locks::RowLocks::Wait,
        )
        .await?;
    }
    // Company serialization stabilizes ownership. Do not lock the desk row before
    // its gate: an ingress holding a read gate may still need to update that row.
    let current = super::department_desks::desk_ownership_on(tx, company, request.channel_id)
        .await?
        .ok_or_else(channel_not_found)?;
    let destination = request.write.department_id.filter(|unit| *unit != current);
    for unit in std::iter::once(current).chain(destination) {
        if let Some(proof) = proof {
            proof
                .verify_unit_on(tx, company, request.actor, unit)
                .await?;
        } else {
            super::administration::management_role_on(
                tx,
                request.actor.user_id(),
                company,
                crate::application::ports::administration::ManagementTarget::Unit(unit),
            )
            .await?
            .ok_or_else(channel_not_found)?;
        }
    }
    let department = prelock_ownership_on(
        tx,
        company,
        Some(request.channel_id),
        request.write.department_id,
    )
    .await?;
    acquire_channel_gate_on(
        tx,
        ChannelGateKey::new(request.company_id, request.channel_id),
        ChannelGateAccess::ChangeSettings,
    )
    .await?;
    lock_channel_on(tx, request).await?;
    let room =
        super::room::room_management_on(tx, company, request.actor, request.channel_id).await?;
    // The binding audit names who changed the desk, so its acting role is theirs (Plan06 02B).
    let write = crate::application::ports::channel::ChannelWrite {
        created_by: Some(crate::entities::creation::CreationProvenance::user(
            request.actor.user_id(),
        )),
        ..request.write.clone()
    };
    write_channel_settings_on(
        tx,
        request.company_id,
        request.channel_id,
        &write,
        department,
    )
    .await?;
    sync_desk_grants_on(tx, company, request.channel_id).await?;
    // A room's settings edit is unit administration (plan 09 01B.2); it snapshots the new name.
    let is_desk = room.is_none();
    if let Some(room) = room {
        super::room::record_room_on(
            tx,
            company,
            request.actor,
            room,
            super::department::AdministrationEvent::RoomUpdated(request.channel_id),
        )
        .await?;
    }
    Box::pin(super::workflow::follow_reviewers::refresh_on(tx, company)).await?;
    if !is_desk || department == current {
        return Ok(0);
    }
    sqlx::query_scalar(
        "SELECT count(*) FROM layer_skills AS layer
           JOIN skills AS skill ON skill.company_id=layer.company_id AND skill.id=layer.skill_id
          WHERE layer.company_id=$1 AND NOT public.unit_reaches($1, $3, skill.unit_id)
            AND (layer.channel_id=$2 OR public.unit_reaches($1, $3, layer.department_id)
              OR EXISTS (
                SELECT 1 FROM workflow_bindings AS binding
                JOIN workflow_binding_revisions AS config ON config.company_id=binding.company_id
                  AND config.binding_id=binding.id AND config.revision=binding.configuration_revision
                JOIN workflow_versions AS version ON version.company_id=config.company_id AND version.id=config.version_id
                WHERE binding.company_id=$1 AND binding.channel_id=$2 AND binding.active
                  AND version.workflow_id=layer.workflow_id))",
    )
    .bind(company.as_uuid())
    .bind(request.channel_id)
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)
}

/// Bound every statement and lock wait in this transaction.
///
/// `set_config(.., true)` is `SET LOCAL`, so the bounds end with the transaction. The statement
/// bound is the whole deadline: the transaction-wide deadline is enforced around the future, and
/// this makes the server stop a statement that outlives it rather than finish it for nobody.
async fn bound_statements_on(
    tx: &mut Transaction<'_, Postgres>,
    budget: EditBudget,
) -> AppResult<()> {
    sqlx::query(
        "SELECT set_config('lock_timeout', $1, true), set_config('statement_timeout', $2, true)",
    )
    .bind(format!("{}ms", budget.lock_timeout.as_millis()))
    .bind(format!("{}ms", budget.deadline.as_millis()))
    .execute(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

/// Lock the channel row within its tenant.
async fn lock_channel_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ChannelUpdate,
) -> AppResult<()> {
    sqlx::query_scalar::<_, i32>(
        "SELECT 1 FROM channels WHERE company_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(request.company_id)
    .bind(request.channel_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?
    .map(|_| ())
    .ok_or_else(channel_not_found)
}

#[cfg(test)]
#[path = "channel_edit_tests.rs"]
mod tests;
