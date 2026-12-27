//! Capture only portable connection metadata and register keyless local counterparts.
use std::collections::HashMap;

use sqlx::{PgConnection, Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        company::sandbox::BindingSetupAuthority,
        mcp,
        workflow::{http, integration_authority},
    },
    app_error::AppResult,
    application::{
        integrations::manifests::reserved_google_mcp,
        workflow::{
            WorkflowActor,
            http::{HttpOperation, HttpOrigin},
            mcp::McpOperation,
            publication::ToolSnapshot,
        },
    },
    domain::workflow::CompanyId,
    entities::{
        department::DepartmentId,
        mcp::{McpAuth, McpEndpoint},
        value_objects::{DepartmentSlug, HttpConnectionSlug, McpConnectionSlug},
    },
};

use super::document::{self, Connection, Operation, Stub};

pub(super) async fn capture(
    db: &mut PgConnection,
    company: CompanyId,
    units: &HashMap<Uuid, DepartmentSlug>,
    production: bool,
    lock: bool,
) -> AppResult<Vec<Stub>> {
    let ids: Vec<_> = units.keys().copied().collect();
    let models: Vec<(Uuid, Uuid, String, Vec<String>, bool)> = sqlx::query_as(
        "SELECT id,unit_id,provider,models,default_for_unit FROM company_model_connections
         WHERE company_id=$1 AND unit_id=ANY($2) ORDER BY provider LIMIT $3",
    )
    .bind(company.as_uuid())
    .bind(&ids)
    .bind(document::MAX_STUBS + 1)
    .fetch_all(&mut *db)
    .await?;
    let http_ids: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id,unit_id FROM workflow_http_connections WHERE company_id=$1 AND unit_id=ANY($2)
         ORDER BY id LIMIT $3",
    )
    .bind(company.as_uuid())
    .bind(&ids)
    .bind(document::MAX_STUBS + 1)
    .fetch_all(&mut *db)
    .await?;
    let mcp_ids: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id,unit_id FROM company_mcp_connections WHERE company_id=$1 AND unit_id=ANY($2)
         AND deleted_at IS NULL ORDER BY id LIMIT $3",
    )
    .bind(company.as_uuid())
    .bind(&ids)
    .bind(document::MAX_STUBS + 1)
    .fetch_all(&mut *db)
    .await?;
    if models.len() + http_ids.len() + mcp_ids.len() > document::MAX_STUBS as usize {
        return Err(document::bound(
            "connection stubs",
            document::MAX_STUBS as usize,
        ));
    }
    let mut stubs = Vec::new();
    for (original, unit, provider, models, is_default) in models {
        stubs.push(Stub {
            original,
            unit: unit_slug(units, unit)?,
            connection: Connection::Model {
                provider,
                models,
                is_default,
            },
        });
    }
    for (original, unit) in http_ids {
        let source = http::connection_for_setup_on(db, company, original, lock)
            .await?
            .ok_or_else(super::capture::missing)?;
        let integration = if production {
            integration_authority::http_snapshot(db, &source)
                .await?
                .is_some()
        } else {
            sqlx::query_scalar("SELECT sandbox_integration_stub FROM workflow_http_connections WHERE company_id=$1 AND id=$2")
                .bind(company.as_uuid()).bind(original).fetch_one(&mut *db).await?
        };
        let enabled = source.enabled
            && (!production
                || !matches!(
                    source.credential_source,
                    crate::domain::integrations::authority::CredentialSource::ConnectionBearer
                )
                || source.secret_set);
        let operations = operations(db, company, original, "http").await?;
        for entry in &operations {
            HttpOperation {
                tool: entry.snapshot(company),
                approval_required: entry.approval,
            }
            .validate(company)?;
        }
        stubs.push(Stub {
            original,
            unit: unit_slug(units, unit)?,
            connection: Connection::Http {
                slug: source.slug.to_string(),
                origin: source.origin.as_str().to_owned(),
                enabled,
                level: source.access_level.as_i16(),
                integration,
                operations,
            },
        });
    }
    for (original, unit) in mcp_ids {
        let source = mcp::setup_connection_on(db, company.as_uuid(), original, lock)
            .await?
            .ok_or_else(super::capture::missing)?;
        let reserved = reserved_google_mcp(source.endpoint.as_str());
        let integration = if !production {
            sqlx::query_scalar("SELECT sandbox_integration_stub FROM company_mcp_connections WHERE company_id=$1 AND id=$2")
                .bind(company.as_uuid()).bind(original).fetch_one(&mut *db).await?
        } else {
            match (reserved, source.enabled, &source.auth) {
                (true, false, _) => true,
                (_, _, McpAuth::Integration(_)) => integration_authority::mcp_snapshot(db, &source)
                    .await?
                    .is_some(),
                (true, true, _) => {
                    return Err(document::invalid(
                        "reserved MCP connection lacks current authority",
                    ));
                }
                _ => false,
            }
        };
        let enabled =
            source.enabled && (!production || source.auth != McpAuth::Bearer || source.secret_set);
        let operations = if reserved && !enabled {
            Vec::new()
        } else {
            operations(db, company, original, "mcp").await?
        };
        for entry in &operations {
            let discovered = source
                .discovered_tools
                .iter()
                .find(|tool| tool.name.as_str() == entry.contract.name.as_str());
            let granted = source
                .tool_grants
                .iter()
                .any(|name| name.as_str() == entry.contract.name.as_str());
            McpOperation {
                tool: entry.snapshot(company),
                approval_required: entry.approval,
            }
            .validate(company, discovered, granted)?;
        }
        stubs.push(Stub {
            original,
            unit: unit_slug(units, unit)?,
            connection: Connection::Mcp {
                slug: source.slug.to_string(),
                endpoint: source.endpoint.as_str().to_owned(),
                enabled,
                level: source.access_level.as_i16(),
                integration,
                discovery: source.discovered_tools,
                grants: source.tool_grants,
                operations,
            },
        });
    }
    if !production {
        let originals: HashMap<(String, Uuid), Uuid> = sqlx::query_as::<_, (String, Uuid, Uuid)>(
            "SELECT kind,connection_id,source_connection_id FROM sandbox_connection_stubs WHERE company_id=$1",
        ).bind(company.as_uuid()).fetch_all(db).await?.into_iter().map(|(kind, id, original)| ((kind,id),original)).collect();
        for stub in &mut stubs {
            stub.original = originals
                .get(&(stub.connection.kind().to_owned(), stub.original))
                .copied()
                .ok_or_else(|| {
                    document::invalid("a sandbox connection has no source provenance")
                })?;
        }
    }
    Ok(stubs)
}

fn unit_slug(units: &HashMap<Uuid, DepartmentSlug>, unit: Uuid) -> AppResult<DepartmentSlug> {
    units
        .get(&unit)
        .cloned()
        .ok_or_else(|| document::invalid("missing stub unit"))
}

async fn operations(
    db: &mut PgConnection,
    company: CompanyId,
    connection: Uuid,
    kind: &str,
) -> AppResult<Vec<Operation>> {
    let sql = match kind {
        "http" => {
            "SELECT snapshot,approval_required FROM workflow_http_operations WHERE company_id=$1 AND connection_id=$2 AND revoked_at IS NULL ORDER BY name LIMIT $3"
        }
        "mcp" => {
            "SELECT snapshot,approval_required FROM workflow_mcp_operations WHERE company_id=$1 AND connection_id=$2 AND revoked_at IS NULL ORDER BY name LIMIT $3"
        }
        _ => return Err(document::invalid("unknown stub operation class")),
    };
    let ops: Vec<(Json<ToolSnapshot>, bool)> = sqlx::query_as(sql)
        .bind(company.as_uuid())
        .bind(connection)
        .bind(document::MAX_OPERATIONS + 1)
        .fetch_all(db)
        .await?;
    if ops.len() > document::MAX_OPERATIONS as usize {
        return Err(document::bound(
            "cached stub operations",
            document::MAX_OPERATIONS as usize,
        ));
    }
    ops.into_iter()
        .map(|(Json(snapshot), approval)| Operation::from_snapshot(company, snapshot, approval))
        .collect()
}

pub(super) async fn install(
    tx: &mut Transaction<'_, Postgres>,
    authority: &BindingSetupAuthority,
    company: CompanyId,
    actor: WorkflowActor,
    unit: DepartmentId,
    stub: &Stub,
) -> AppResult<()> {
    let source = authority.verify_on(tx, company, actor.user_id()).await?;
    let id = Uuid::new_v4();
    let unit = unit.as_uuid();
    let company_id = company.as_uuid();
    let ids = match &stub.connection {
        Connection::Model {
            provider,
            models,
            is_default,
        } => {
            sqlx::query("INSERT INTO company_model_connections(company_id,id,unit_id,provider,sandbox_stub,models,default_for_unit)
                         VALUES ($1,$2,$3,$4,true,$5,$6)")
                .bind(company_id).bind(id).bind(unit).bind(provider).bind(models).bind(is_default)
                .execute(&mut **tx).await?;
            (Some(id), None, None)
        }
        Connection::Http {
            slug,
            origin,
            enabled,
            level,
            integration,
            operations,
        } => {
            let slug =
                HttpConnectionSlug::parse(slug).map_err(crate::app_error::AppError::BadRequest)?;
            let origin = HttpOrigin::parse(origin)?;
            sqlx::query("INSERT INTO workflow_http_connections(company_id,id,unit_id,slug,origin,enabled,access_level,bearer,sandbox_integration_stub)
                         VALUES ($1,$2,$3,$4,$5,$6,$7,false,$8)")
                .bind(company_id).bind(id).bind(unit).bind(slug.as_str()).bind(origin.as_str()).bind(enabled).bind(level).bind(integration)
                .execute(&mut **tx).await?;
            for entry in operations {
                http::save_registered_operation_on(
                    tx,
                    company,
                    id,
                    &HttpOperation {
                        tool: entry.snapshot(company),
                        approval_required: entry.approval,
                    },
                )
                .await?;
            }
            (None, Some(id), None)
        }
        Connection::Mcp {
            slug,
            endpoint,
            enabled,
            level,
            integration,
            discovery,
            grants,
            operations,
        } => {
            crate::use_cases::channel::validate_slug(
                slug,
                crate::use_cases::channel::SlugKind::AgentSlug,
            )?;
            crate::use_cases::mcp::validate_catalog(discovery, grants)?;
            let slug = McpConnectionSlug::new(slug);
            let endpoint = McpEndpoint::try_from(endpoint.clone())
                .map_err(crate::app_error::AppError::BadRequest)?;
            sqlx::query("INSERT INTO company_mcp_connections(company_id,id,unit_id,slug,endpoint_url,enabled,access_level,auth_type,discovery_json,sandbox_integration_stub)
                         VALUES ($1,$2,$3,$4,$5,$6,$7,'none',$8,$9)")
                .bind(company_id).bind(id).bind(unit).bind(slug.as_str()).bind(endpoint.as_str()).bind(enabled).bind(level)
                .bind(Json(discovery)).bind(integration).execute(&mut **tx).await?;
            mcp::replace_grants(tx, company_id, id, grants).await?;
            for entry in operations {
                let discovered = discovery
                    .iter()
                    .find(|tool| tool.name.as_str() == entry.contract.name.as_str());
                let granted = grants
                    .iter()
                    .any(|name| name.as_str() == entry.contract.name.as_str());
                let operation = McpOperation {
                    tool: entry.snapshot(company),
                    approval_required: entry.approval,
                };
                operation.validate(company, discovered, granted)?;
                crate::adapters::persistence::workflow::mcp::register_on(
                    tx, company, id, operation, None,
                )
                .await?;
            }
            (None, None, Some(id))
        }
    };
    sqlx::query("INSERT INTO sandbox_connection_stubs(company_id,source_company_id,source_connection_id,unit_id,model_id,http_id,mcp_id)
                 VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(company_id).bind(source).bind(stub.original).bind(unit).bind(ids.0).bind(ids.1).bind(ids.2)
        .execute(&mut **tx).await?;
    Ok(())
}
