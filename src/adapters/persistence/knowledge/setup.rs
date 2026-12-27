//! Capture and install exact indexed knowledge through the knowledge owner.
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::company::sandbox::BindingSetupAuthority,
    application::workflow::WorkflowActor,
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel, company_member::CompanyMembership, department::DepartmentId,
    },
};

use super::*;

#[derive(Serialize, Deserialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupChunk {
    ordinal: i32,
    heading: Option<String>,
    body: String,
    level: i16,
    model: String,
    embedding: Vec<f32>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetupKnowledge {
    pub name: String,
    pub level: i16,
    text: String,
    digest: Vec<u8>,
    chunks: Vec<SetupChunk>,
}

fn hidden() -> AppError {
    AppError::NotFound("Selected knowledge document was not found".into())
}

fn invalid() -> AppError {
    AppError::BadRequest("The selected knowledge cannot be copied as indexed setup".into())
}

pub(in crate::adapters::persistence) async fn capture(
    tx: &mut Transaction<'_, Postgres>,
    scope: KnowledgeScope,
    ids: &[Uuid],
    units: &[Uuid],
) -> AppResult<Vec<(Uuid, SetupKnowledge)>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let (role, level): (String, i16) = sqlx::query_as(
        "SELECT role,content_access_level::smallint FROM membership_of($1,$2)
         WHERE role IN ('owner','admin') AND public.company_is_production($2)",
    )
    .bind(scope.actor_id)
    .bind(scope.company.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(hidden)?;
    let actor = LevelActor {
        membership: if role == "owner" {
            CompanyMembership::Owner
        } else {
            CompanyMembership::Admin
        },
        access_level: AccessLevel::try_from(level).map_err(|_| invalid())?,
    };
    let permissions = permissions::load_for_actor(tx, scope, actor).await?;
    let selection = selected_rows(tx, scope.company, ids, units, level).await?;
    if selection.len() != ids.len() {
        return Err(hidden());
    }
    for row in &selection {
        permissions
            .require_read(tx, scope, DepartmentId::new(row.unit_id))
            .await?;
    }
    capture_rows(tx, scope.company, selection).await
}

/// The caller has already checked the owning production source and fixed sandbox ceiling. The
/// immutable installation markers select only the handpicked documents originally copied here.
pub(in crate::adapters::persistence) async fn capture_installed(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    units: &[Uuid],
    ceiling: i16,
) -> AppResult<Vec<(Uuid, SetupKnowledge)>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT object_id FROM sandbox_setup_protections WHERE company_id=$1 AND kind='knowledge' ORDER BY object_id LIMIT 65",
    ).bind(company.as_uuid()).fetch_all(&mut **tx).await?;
    if ids.len() > 64 {
        return Err(invalid());
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = selected_rows(tx, company, &ids, units, ceiling).await?;
    if rows.len() != ids.len() {
        return Err(invalid());
    }
    capture_rows(tx, company, rows).await
}

#[derive(sqlx::FromRow)]
struct CapturedDocument {
    id: Uuid,
    unit_id: Uuid,
    name: String,
    level: i16,
    content: String,
    content_sha256: Vec<u8>,
}

async fn selected_rows(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    ids: &[Uuid],
    units: &[Uuid],
    ceiling: i16,
) -> AppResult<Vec<CapturedDocument>> {
    let rows: Vec<CapturedDocument> = sqlx::query_as(
        "SELECT document.id, document.unit_id, document.name, document.access_level::smallint AS level,
                document.content, document.content_sha256
         FROM knowledge_documents AS document
         JOIN departments AS unit ON (unit.company_id,unit.id)=(document.company_id,document.unit_id)
         WHERE document.company_id=$1 AND document.id=ANY($2) AND document.unit_id=ANY($3)
           AND document.access_level<=$4 AND unit.archived_at IS NULL ORDER BY document.id",
    ).bind(company.as_uuid()).bind(ids).bind(units).bind(ceiling).fetch_all(&mut **tx).await?;
    Ok(rows)
}

async fn capture_rows(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    rows: Vec<CapturedDocument>,
) -> AppResult<Vec<(Uuid, SetupKnowledge)>> {
    let mut total_bytes = 0usize;
    let mut total_chunks = 0usize;
    let mut result = Vec::new();
    for CapturedDocument {
        id,
        unit_id: unit,
        name,
        level,
        content: text,
        content_sha256: digest,
    } in rows
    {
        let chunks: Vec<SetupChunk> = sqlx::query_as(
            "SELECT ordinal,heading,body,access_level::smallint AS level,embedding_model AS model,embedding
             FROM knowledge_chunks WHERE company_id=$1 AND document_id=$2 AND unit_id=$3
             ORDER BY ordinal LIMIT $4",
        ).bind(company.as_uuid()).bind(id).bind(unit).bind((MAX_CHUNKS_PER_FILE + 1) as i64)
            .fetch_all(&mut **tx).await?;
        total_bytes += text.len();
        total_chunks += chunks.len();
        if chunks.len() > MAX_CHUNKS_PER_FILE
            || total_bytes > MAX_COMPANY_KNOWLEDGE_BYTES
            || total_chunks > MAX_COMPANY_KNOWLEDGE_CHUNKS
        {
            return Err(invalid());
        }
        result.push((
            unit,
            SetupKnowledge {
                name,
                level,
                text,
                digest,
                chunks,
            },
        ));
    }
    Ok(result)
}

pub(in crate::adapters::persistence) async fn install(
    tx: &mut Transaction<'_, Postgres>,
    authority: &BindingSetupAuthority,
    company: CompanyId,
    actor: WorkflowActor,
    unit: DepartmentId,
    document: SetupKnowledge,
) -> AppResult<Uuid> {
    authority.verify_on(tx, company, actor.user_id()).await?;
    let file = KnowledgeUploadFile::from_upload(
        &format!("{}_{}", document.level, document.name),
        document.text.as_bytes().to_vec(),
    )?;
    if &file.sha256()[..] != document.digest || file.text() != document.text {
        return Err(invalid());
    }
    let model = document.chunks.first().ok_or_else(invalid)?.model.clone();
    let chunks = document
        .chunks
        .into_iter()
        .enumerate()
        .map(|(index, source)| {
            if source.ordinal != index as i32
                || source.level != document.level
                || source.model != model
                || source.embedding.iter().any(|value| !value.is_finite())
            {
                return Err(invalid());
            }
            Ok(EmbeddedKnowledgeChunk {
                chunk: KnowledgeChunk {
                    heading: source.heading,
                    body: source.body,
                },
                embedding: source.embedding.try_into().map_err(|_| invalid())?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    let prepared = PreparedKnowledgeDocument {
        file,
        embedding_model: model.into(),
        chunks,
    };
    writes::validate(std::slice::from_ref(&prepared))?;
    writes::replace(
        tx,
        KnowledgeUploadTarget {
            scope: KnowledgeScope {
                company,
                actor_id: actor.user_id(),
            },
            unit,
        },
        &prepared,
    )
    .await
}
