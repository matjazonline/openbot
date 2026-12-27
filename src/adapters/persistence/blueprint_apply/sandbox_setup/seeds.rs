//! Explicit synthetic setup for a sandbox memory-load fixture.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        company::sandbox::BindingSetupAuthority,
        sandbox_control::{Controller, lock_controller_on, require_controller_level_on},
    },
    app_error::{AppError, AppResult, SandboxFailure},
    application::{
        ports::sandbox_setup::{DeclareSandboxMemorySeed, SetupClass},
        workflow::{
            IdempotencyKey, WorkflowActor,
            memory::{carried_level, load_output},
        },
    },
    domain::workflow::CompanyId,
    entities::value_objects::DepartmentSlug,
};

use super::{CloneManifest, document, mapping};

const MAX_DECLARATIONS: i64 = 16;
const MAX_RESULT_BYTES: usize = 65_536;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seed {
    key: String,
    unit: DepartmentSlug,
    level: i16,
    digest: String,
    result: Vec<u8>,
}

#[derive(sqlx::FromRow)]
struct StoredSeed {
    key: String,
    unit_id: Uuid,
    content_level: i16,
    digest: String,
    result: Vec<u8>,
}

pub(super) async fn declare(
    tx: &mut Transaction<'_, Postgres>,
    command: DeclareSandboxMemorySeed,
) -> AppResult<String> {
    let controller = Controller::Operator(command.actor.user_id());
    let source = lock_controller_on(tx, command.sandbox, controller).await?;
    if source != command.source.as_uuid() {
        return Err(super::capture::missing());
    }
    let allowed = super::capture::source_level(tx, command.source, command.actor).await?;
    require_controller_level_on(tx, command.sandbox, controller, command.level).await?;
    if command.level > allowed {
        return Err(AppError::RequestAboveLevel {
            content: command.level,
            limit: allowed,
        });
    }
    let unit: Uuid = sqlx::query_scalar(
        "SELECT unit.id FROM departments AS unit
         JOIN sandbox_setup_installs AS install ON install.company_id=unit.company_id
         WHERE unit.company_id=$1 AND unit.id=$2 AND unit.archived_at IS NULL
           AND install.source_company_id=$3 AND install.kind='eval_sandbox' FOR SHARE OF unit",
    )
    .bind(command.sandbox.as_uuid())
    .bind(command.unit.as_uuid())
    .bind(source)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(super::capture::missing)?;
    if command.items.len() > 64 {
        return Err(document::bound("memory seed items", 64));
    }
    let carried = carried_level(command.exposed_level, &command.items)
        .ok_or(SandboxFailure::UnexpectedFixture)?;
    if carried > command.level {
        return Err(AppError::RequestAboveLevel {
            content: carried,
            limit: command.level,
        });
    }
    let value = load_output("unit", &command.items, carried, MAX_RESULT_BYTES);
    if value["omitted"].as_u64() != Some(0) {
        return Err(document::bound(
            "memory seed result bytes",
            MAX_RESULT_BYTES,
        ));
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| SandboxFailure::UnexpectedFixture)?;
    let digest = document::asset_digest(&bytes);
    let key = command.key.as_str();
    let prior = sqlx::query_as::<_, StoredSeed>(
        "SELECT key,unit_id,content_level::smallint,digest,result FROM sandbox_setup_memory_seeds
         WHERE company_id=$1 AND key=$2",
    )
    .bind(command.sandbox.as_uuid())
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(prior) = prior {
        if (
            prior.unit_id,
            prior.content_level,
            prior.digest.as_str(),
            prior.result,
        ) == (unit, command.level.as_i16(), digest.as_str(), bytes)
        {
            return Ok(digest);
        }
        return Err(AppError::Conflict(
            "A different synthetic seed uses that key".into(),
        ));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sandbox_setup_memory_seeds WHERE company_id=$1")
            .bind(command.sandbox.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
    if count >= MAX_DECLARATIONS {
        return Err(document::bound(
            "declared memory seeds",
            MAX_DECLARATIONS as usize,
        ));
    }
    sqlx::query(
        "INSERT INTO sandbox_setup_memory_seeds
        (company_id,source_company_id,unit_id,key,content_level,digest,result,declared_by)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(command.sandbox.as_uuid())
    .bind(source)
    .bind(unit)
    .bind(key)
    .bind(command.level.as_i16())
    .bind(&digest)
    .bind(bytes)
    .bind(command.actor.user_id())
    .execute(&mut **tx)
    .await?;
    Ok(digest)
}

pub(super) async fn capture(
    db: &mut PgConnection,
    company: CompanyId,
    units: &HashMap<Uuid, DepartmentSlug>,
    ceiling: i16,
) -> AppResult<Option<Vec<u8>>> {
    let rows = sqlx::query_as::<_, StoredSeed>(
        "SELECT key,unit_id,content_level::smallint,digest,result FROM sandbox_setup_memory_seeds
         WHERE company_id=$1 ORDER BY key COLLATE \"C\" LIMIT $2",
    )
    .bind(company.as_uuid())
    .bind(MAX_DECLARATIONS + 1)
    .fetch_all(db)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    if rows.len() > MAX_DECLARATIONS as usize {
        return Err(document::bound(
            "declared memory seeds",
            MAX_DECLARATIONS as usize,
        ));
    }
    let checked = rows
        .into_iter()
        .map(|seed| {
            verify(
                &seed.key,
                seed.content_level,
                ceiling,
                &seed.digest,
                &seed.result,
            )?;
            Ok(Seed {
                key: seed.key,
                unit: units
                    .get(&seed.unit_id)
                    .cloned()
                    .ok_or_else(super::capture::missing)?,
                level: seed.content_level,
                digest: seed.digest,
                result: seed.result,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    serde_json::to_vec(&checked)
        .map(Some)
        .map_err(|_| SandboxFailure::UnexpectedFixture.into())
}

pub(super) async fn restore(
    tx: &mut Transaction<'_, Postgres>,
    proof: &BindingSetupAuthority,
    company: CompanyId,
    actor: WorkflowActor,
    captured: &document::Capture,
    roots: (&DepartmentSlug, &DepartmentSlug),
    manifest: &mut CloneManifest,
) -> AppResult<()> {
    let Some(bytes) = captured.assets.get("memory_seed") else {
        return Ok(());
    };
    let (original_root, local_root) = roots;
    let units = mapping::units_on(tx, company).await?;
    let seeds: Vec<Seed> =
        serde_json::from_slice(bytes).map_err(|_| SandboxFailure::UnexpectedFixture)?;
    if seeds.len() > MAX_DECLARATIONS as usize
        || seeds.windows(2).any(|pair| pair[0].key >= pair[1].key)
    {
        return Err(SandboxFailure::UnexpectedFixture.into());
    }
    let digest: String = sqlx::query_scalar(
        "SELECT setup_snapshot_digest FROM sandbox_companies
         WHERE company_id=$1 AND source_company_id=$2 AND kind='eval_attempt'
           AND locked_by_eval_run_id IS NOT NULL AND setup_snapshot_digest IS NOT NULL",
    )
    .bind(company.as_uuid())
    .bind(captured.document.source.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(super::capture::missing)?;
    for seed in seeds {
        verify(
            &seed.key,
            seed.level,
            captured.document.ceiling,
            &seed.digest,
            &seed.result,
        )?;
        let slug = if &seed.unit == original_root {
            local_root
        } else {
            &seed.unit
        };
        let unit = units
            .get(slug.as_str())
            .copied()
            .ok_or_else(super::capture::missing)?;
        proof.verify_unit_on(tx, company, actor, unit).await?;
        sqlx::query("INSERT INTO sandbox_setup_memory_seeds
            (company_id,source_company_id,unit_id,key,content_level,digest,result,restored_snapshot_digest)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(company.as_uuid()).bind(captured.document.source.as_uuid()).bind(unit.as_uuid())
            .bind(&seed.key).bind(seed.level).bind(seed.digest).bind(seed.result).bind(&digest)
            .execute(&mut **tx).await?;
        mapping::add_object(
            manifest,
            "synthetic memory seed",
            &seed.key,
            SetupClass::CloneOnly,
        );
    }
    Ok(())
}

pub(in crate::adapters::persistence) fn verify(
    key: &str,
    level: i16,
    ceiling: i16,
    digest: &str,
    bytes: &[u8],
) -> AppResult<Value> {
    IdempotencyKey::parse(key)?;
    if bytes.len() > MAX_RESULT_BYTES
        || !(0..=ceiling).contains(&level)
        || document::asset_digest(bytes) != digest
    {
        return Err(SandboxFailure::UnexpectedFixture.into());
    }
    let result: Value =
        serde_json::from_slice(bytes).map_err(|_| SandboxFailure::UnexpectedFixture)?;
    crate::adapters::persistence::workflow::validate_sandbox_memory_result(
        "memory.load",
        &result,
        level,
    )?;
    if result["omitted"].as_u64() != Some(0) {
        return Err(SandboxFailure::UnexpectedFixture.into());
    }
    Ok(result)
}
