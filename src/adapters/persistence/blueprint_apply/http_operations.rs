//! Apply portable generated HTTP connection operations without ever carrying credentials.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context};
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::document::HttpConnectionOperationSpec;
use crate::application::blueprint::operation::{HttpConnectionTarget, UnitRef};
use crate::application::ports::administration::ManagementTarget;
use crate::application::workflow::http::HttpOrigin;
use crate::entities::value_objects::HttpConnectionSlug;

pub(super) async fn ensure_unbound(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    unit: &UnitRef,
    slug: &HttpConnectionSlug,
    origin: &str,
) -> AppResult<()> {
    if context.setup.is_some() {
        return Err(AppError::BadRequest(
            "Sandbox HTTP operations require a mapped stub".into(),
        ));
    }
    let unit_id = bound.unit(unit)?;
    let company = context.company();
    crate::adapters::persistence::administration::management_role_on(
        tx,
        context.actor().user_id(),
        company,
        ManagementTarget::Unit(unit_id),
    )
    .await?
    .ok_or_else(|| {
        AppError::Forbidden("Manage the unit to create an HTTP connection slot".into())
    })?;

    let parsed_origin = HttpOrigin::parse(origin)?;
    // The same cap and lock as every other creator, so an apply cannot push the company past
    // what `list_http` can list (finding 02 #11).
    crate::adapters::persistence::workflow::http::ensure_http_connection_capacity(tx, company)
        .await?;
    let id = Uuid::new_v4();
    // Created with `bearer = true` and zero stored credentials (`workflow_http_credentials` empty,
    // `integration_grant_id = NULL`), so the slot stays unbound and refuses execution until a
    // target-company admin attaches a vault account or bearer secret.
    sqlx::query(
        "INSERT INTO workflow_http_connections \
            (company_id, id, unit_id, slug, origin, bearer, enabled, revision) \
         VALUES ($1, $2, $3, $4, $5, true, true, 1)",
    )
    .bind(company.as_uuid())
    .bind(id)
    .bind(unit_id.as_uuid())
    .bind(slug.as_str())
    .bind(parsed_origin.as_str())
    .execute(&mut **tx)
    .await?;

    bound.http_connections.insert(slug.as_str().to_owned(), id);
    Ok(())
}

pub(super) async fn upsert_operation(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    unit: &UnitRef,
    connection: &HttpConnectionTarget,
    spec: &HttpConnectionOperationSpec,
) -> AppResult<()> {
    let unit_id = bound.unit(unit)?;
    let company = context.company();
    if let Some(setup) = context.setup {
        setup
            .authority
            .verify_unit_on(tx, company, context.actor(), unit_id)
            .await?;
    } else {
        crate::adapters::persistence::administration::management_role_on(
            tx,
            context.actor().user_id(),
            company,
            ManagementTarget::Unit(unit_id),
        )
        .await?
        .ok_or_else(|| {
            AppError::Forbidden("Manage the unit to update HTTP connection operations".into())
        })?;
    }

    let connection_id = match connection {
        HttpConnectionTarget::Existing(id) => *id,
        HttpConnectionTarget::New(slug) => *bound
            .http_connections
            .get(slug.as_str())
            .ok_or_else(|| AppError::Internal("unbound HTTP connection target".into()))?,
    };
    let verified: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workflow_http_connections \
          WHERE company_id = $1 AND id = $2 AND unit_id = $3 AND origin = $4 AND enabled = true \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(connection_id)
    .bind(unit_id.as_uuid())
    .bind(spec.origin.as_str())
    .fetch_optional(&mut **tx)
    .await?;
    if verified.is_none() {
        return Err(AppError::Forbidden(
            "HTTP connection is missing, disabled, owned by another unit, or pinned to a different origin"
                .into(),
        ));
    }
    if context.setup.is_some() {
        let mapped: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sandbox_connection_stubs WHERE company_id=$1 AND http_id=$2 AND unit_id=$3)")
            .bind(company.as_uuid()).bind(connection_id).bind(unit_id.as_uuid()).fetch_one(&mut **tx).await?;
        if !mapped {
            return Err(AppError::BadRequest(
                "The HTTP operation is outside the mapped stub".into(),
            ));
        }
    }
    let generated = spec.to_generated()?;
    crate::adapters::persistence::workflow::http::upsert_spec_operation_on(
        tx,
        company,
        connection_id,
        &generated,
    )
    .await?;
    sqlx::query(
        "UPDATE workflow_http_connections SET revision = revision + 1 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(connection_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
